#[cfg(not(panic = "unwind"))]
compile_error!("panics must unwind so they can be reported as AssertionError");

use std::error::Error;
use std::f32::consts::PI;
use std::panic::{self, AssertUnwindSafe};
use std::ptr::{self, NonNull};

use crossdraw_engine::Drawing;
use crossdraw_gpu::{Renderer, Source};
use jni::JNIEnv;
use jni::objects::{JObject, JThrowable, JValue};
use jni::sys::{JNI_FALSE, jboolean};
use ndk_sys::{ANativeWindow, ANativeWindow_Buffer, ANativeWindow_LegacyFormat};

const PRESSURE: &[u8] = include_bytes!("../../../fixtures/pressure.crow");
const LAYERS: &[u8] = include_bytes!("../../../fixtures/layers.crow");
const CAPTURE_SIG: &str = "(Ljava/lang/String;Ljava/lang/String;[B)V";

type Fail = Box<dyn Error>;

/// Owns the strong reference from ANativeWindow_fromSurface, so every exit releases it.
struct WindowRef(NonNull<ANativeWindow>);
impl Drop for WindowRef {
    fn drop(&mut self) {
        // SAFETY: we own exactly one strong reference, taken in `exercise`.
        unsafe { ndk_sys::ANativeWindow_release(self.0.as_ptr()) };
    }
}

/// The window's single outstanding lock. Drop only runs while unwinding, and that
/// panic is already reported, so an unlock status there has nowhere better to go.
struct Locked<'a>(&'a WindowRef);
impl Locked<'_> {
    fn post(self) -> Result<(), String> {
        let window = self.0;
        std::mem::forget(self);
        // SAFETY: this guard held the lock, and forgetting it prevents a second unlock.
        let status = unsafe { ndk_sys::ANativeWindow_unlockAndPost(window.0.as_ptr()) };
        if status < 0 {
            Err(format!("ANativeWindow_unlockAndPost failed: {status}"))
        } else {
            Ok(())
        }
    }
}
impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: still locked by this guard. NDK has no unlock without posting.
        unsafe { ndk_sys::ANativeWindow_unlockAndPost(self.0.0.as_ptr()) };
    }
}

/// # Safety
/// The NDK must have granted exclusive write access to this buffer until the
/// loop finishes. Its row count, stride and pixel format come from that lock.
unsafe fn copy_rows(
    b: &ANativeWindow_Buffer,
    w: u16,
    h: u16,
    format: i32,
    rgba: &[u8],
) -> Result<(), String> {
    if (b.width, b.height, b.format) != (i32::from(w), i32::from(h), format) {
        return Err(format!(
            "locked {}x{} format {}, need {w}x{h} format {format}",
            b.width, b.height, b.format
        ));
    }
    let stride = usize::try_from(b.stride).map_err(|_| format!("negative stride {}", b.stride))?;
    let row = usize::from(w) * 4;
    if stride < usize::from(w) || b.bits.is_null() || rgba.len() != row * usize::from(h) {
        return Err(format!(
            "bad lock: stride {stride}, bits {:?}, {} source bytes",
            b.bits,
            rgba.len()
        ));
    }
    stride
        .checked_mul(usize::from(h) * 4)
        .filter(|n| *n <= isize::MAX as usize)
        .ok_or("window dimensions overflow")?;
    let bits = b.bits.cast::<u8>();
    for (y, src) in rgba.chunks_exact(row).enumerate() {
        // SAFETY: the lock maps `h` rows of `stride * 4` bytes until unlock. y < h and row <= stride * 4.
        unsafe { std::slice::from_raw_parts_mut(bits.add(y * stride * 4), row) }
            .copy_from_slice(src);
    }
    Ok(())
}

struct Session<'a, 'e> {
    env: &'a JNIEnv<'e>,
    probe: JObject<'e>,
    window: WindowRef,
    renderer: Renderer,
    width: u16,
    height: u16,
    format: i32,
}

impl Session<'_, '_> {
    fn show(&mut self, stage: &str, drawing: &Drawing) -> Result<(), Fail> {
        if (drawing.width(), drawing.height()) != (u32::from(self.width), u32::from(self.height)) {
            return Err(format!(
                "{stage}: drawing is {}x{}",
                drawing.width(),
                drawing.height()
            )
            .into());
        }
        let frame = self.renderer.render(drawing);
        if !matches!(&frame.source, Source::Wgpu {adapter, ..} if adapter.ends_with("(Gl)")) {
            return Err(format!("{stage}: GLES wgpu required, got {:?}", frame.source).into());
        }
        if frame.rgba.as_ref() != drawing.pixels() {
            return Err(format!("{stage}: wgpu pixels differ from drawing.pixels()").into());
        }
        let mut buffer = ANativeWindow_Buffer {
            width: 0,
            height: 0,
            stride: 0,
            format: 0,
            bits: ptr::null_mut(),
            reserved: [0; 6],
        };
        // SAFETY: the window is live. A null dirty rect locks the whole buffer.
        let status = unsafe {
            ndk_sys::ANativeWindow_lock(self.window.0.as_ptr(), &mut buffer, ptr::null_mut())
        };
        if status < 0 {
            return Err(format!("{stage}: ANativeWindow_lock failed: {status}").into());
        }
        let lock = Locked(&self.window);
        // SAFETY: the successful lock stays held until post, including on unwind.
        let copied =
            unsafe { copy_rows(&buffer, self.width, self.height, self.format, &frame.rgba) };
        let posted = lock.post();
        copied.and(posted).map_err(|e| format!("{stage}: {e}"))?;

        let env = self.env;
        let stage_j = JObject::from(env.new_string(stage)?);
        let source_j = JObject::from(env.new_string(format!("{:?}", frame.source))?);
        let pixels_j = JObject::from(env.byte_array_from_slice(drawing.pixels())?);
        let args = [
            JValue::Object(stage_j),
            JValue::Object(source_j),
            JValue::Object(pixels_j),
        ];
        env.call_method(self.probe, "capture", CAPTURE_SIG, &args)?;
        for local in [stage_j, source_j, pixels_j] {
            env.delete_local_ref(local)?;
        }
        Ok(())
    }
}

fn pressure_stroke(
    d: &mut Drawing,
    rgb: u32,
    diameter: f32,
    from: (f32, f32),
    to: (f32, f32),
) -> Result<(), Fail> {
    const SAMPLES: u16 = 64;
    let pressure = |t: f32| 0.2 + 0.8 * (PI * t).sin();
    d.set_brush(rgb, diameter)?;
    d.begin(from.0, from.1, pressure(0.));
    for i in 1..=SAMPLES {
        let t = f32::from(i) / f32::from(SAMPLES);
        d.push(
            from.0 + (to.0 - from.0) * t,
            from.1 + (to.1 - from.1) * t,
            pressure(t),
        );
    }
    if d.end() {
        Ok(())
    } else {
        Err(format!("stroke {rgb:06x} did not commit").into())
    }
}

fn exercise<'e>(
    env: &JNIEnv<'e>,
    probe: JObject<'e>,
    surface: JObject,
    large: bool,
) -> Result<(), Fail> {
    let (width, height) = if large { (1301, 1031) } else { (1024, 768) };
    if surface.is_null() {
        return Err("surface is null".into());
    }
    // SAFETY: env is this thread's JNIEnv, and surface is a live android.view.Surface local ref.
    let raw = unsafe {
        ndk_sys::ANativeWindow_fromSurface(env.get_native_interface(), surface.into_inner())
    };
    let window = WindowRef(NonNull::new(raw).ok_or("ANativeWindow_fromSurface returned null")?);
    let format = i32::try_from(ANativeWindow_LegacyFormat::WINDOW_FORMAT_RGBA_8888.0)
        .map_err(|e| e.to_string())?;
    // SAFETY: window owns the reference and the SurfaceView has a matching layout.
    let status = unsafe {
        ndk_sys::ANativeWindow_setBuffersGeometry(
            window.0.as_ptr(),
            i32::from(width),
            i32::from(height),
            format,
        )
    };
    // SAFETY: the window is live.
    let actual = unsafe { ndk_sys::ANativeWindow_getFormat(window.0.as_ptr()) };
    if status < 0 || actual != format {
        return Err(
            format!("setBuffersGeometry status {status}, format {actual}, need {format}").into(),
        );
    }
    let mut s = Session {
        env,
        probe,
        window,
        renderer: Renderer::new(),
        width,
        height,
        format,
    };
    if large {
        let mut d = Drawing::new(u32::from(width), u32::from(height))?;
        pressure_stroke(&mut d, 0x000000, 16., (10., 20.), (1290., 1010.))?;
        s.show("black", &d)?;
        pressure_stroke(&mut d, 0x0000ff, 30., (10., 1010.), (1290., 20.))?;
        s.show("blue", &d)?;
        if !d.undo() {
            return Err("undo refused".into());
        }
        s.show("undo", &d)?;
        if !d.redo() {
            return Err("redo refused".into());
        }
        s.show("redo", &d)?;
        s.show("warm", &d)?;
        s.show("warm-again", &d)?;

        // Independent cels retain layer IDs, so geometry must invalidate cached tiles.
        let id = d.layer_id(0).ok_or("missing black layer")?.to_owned();
        d.capture_frame(75)?;
        let copy = d.copy_frame(0)?;
        d.move_point_xy(0, 32, 650., 40.)?;
        s.show("moved", &d)?;
        s.show("moved-warm", &d)?;
        d.select_frame(0)?;
        s.show("original", &d)?;
        d.select_frame(copy)?;
        if d.layer_id(0) != Some(&id) {
            return Err("copied cel changed the black layer ID".into());
        }
        s.show("moved-again", &d)
    } else {
        s.show("pressure", &Drawing::decode(PRESSURE)?)?;
        s.show("layers", &Drawing::decode(LAYERS)?)?;
        let reopened = Drawing::decode(PRESSURE)?;
        s.show("reopen", &reopened)?;
        s.renderer.suspend();
        if s.renderer.render(&reopened).source != Source::Suspended {
            return Err("Renderer kept running after suspend".into());
        }
        s.renderer.resume();
        s.show("resume", &Drawing::decode(LAYERS)?)
    }
}

fn throw_assertion(env: &JNIEnv, message: &str) -> jni::errors::Result<()> {
    // AssertionError has no (String) constructor, so ThrowNew cannot build one.
    let text = JObject::from(env.new_string(message)?);
    let error = env.new_object(
        "java/lang/AssertionError",
        "(Ljava/lang/Object;)V",
        &[JValue::Object(text)],
    )?;
    env.throw(JThrowable::from(error))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_crossdraw_gpuprobe_SurfaceProbe_exercise<'e>(
    env: JNIEnv<'e>,
    probe: JObject<'e>,
    surface: JObject,
    large: jboolean,
) {
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        exercise(&env, probe, surface, large != JNI_FALSE)
    }));
    let message = match outcome {
        Ok(Ok(())) => return,
        Ok(Err(e)) => e.to_string(),
        Err(payload) => format!(
            "Native panic: {}",
            payload
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("non-text payload")
        ),
    };
    match env.exception_check() {
        // An earlier Java exception explains the failure better than a new AssertionError would.
        Ok(true) => {}
        Ok(false) => {
            if throw_assertion(&env, &message).is_err()
                && !matches!(env.exception_check(), Ok(true))
            {
                env.fatal_error(format!("could not throw AssertionError: {message}"));
            }
        }
        Err(error) => env.fatal_error(format!("ExceptionCheck failed ({error}) after: {message}")),
    }
}
