use crossdraw_engine::{
    linked_png_rgba, list_cubic_segments, list_linked_pngs, list_mask_layers, list_smart_objects,
    list_text_layers, list_visibility_layers, refresh_linked_png, Adjustment, Blend, CubicHandles,
    Drawing, Dynamics, FloodOptions, Handle, LayerVisibility, Lettering, MaskCopy, MixerBrush,
    PaintOptions, Recovery, SelectionTransform, SmartPng, SnapOptions, VisibilityLayerInfo,
};
use jni::objects::{JByteBuffer, JClass, JObject, JString};
use jni::sys::{
    jboolean, jbyteArray, jdouble, jdoubleArray, jfloat, jfloatArray, jint, jlong, jobjectArray,
    jsize, jstring,
};
use jni::JNIEnv;
use std::error::Error;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn with_drawing<T: Default>(
    env: &JNIEnv,
    owner: JObject,
    operation: impl FnOnce(&mut Drawing) -> Result<T>,
) -> T {
    with_editor(env, owner, |editor| operation(&mut editor.drawing))
}

// Keep the cut and its clipboard under one lock. A second JNI field would
// reacquire the Java monitor while the drawing mutex is held.
struct Editor {
    drawing: Drawing,
    clipboard: Option<LassoClip>,
}

fn with_editor<T: Default>(
    env: &JNIEnv,
    owner: JObject,
    operation: impl FnOnce(&mut Editor) -> Result<T>,
) -> T {
    let result = match env.get_rust_field::<_, _, Editor>(owner, "handle") {
        Ok(mut editor) => operation(&mut editor),
        Err(error) => Err(error.into()),
    };
    report(env, result)
}

fn report<T: Default>(env: &JNIEnv, result: Result<T>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => {
            // JNI allocation failures can already have raised OutOfMemoryError.
            if !env
                .exception_check()
                .expect("cannot inspect pending exception")
            {
                env.throw_new("java/io/IOException", error.to_string())
                    .expect("cannot report engine error to Android");
            }
            T::default()
        }
    }
}

struct LassoClip {
    rect: [u32; 4],
    canvas: [u32; 2],
    rgba: Vec<u8>,
}

fn lasso_points(env: &JNIEnv, xy: jfloatArray) -> Result<Vec<[f32; 2]>> {
    let len = env.get_array_length(xy)?;
    if len % 2 != 0 || !(6..=4096).contains(&len) {
        return Err("A lasso needs 3 to 2048 points".into());
    }
    let mut flat = vec![0.0; len as usize];
    env.get_float_array_region(xy, 0, &mut flat)?;
    Ok(flat.chunks_exact(2).map(|p| [p[0], p[1]]).collect())
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_copyLasso(
    env: JNIEnv,
    owner: JObject,
    layer: jint,
    xy: jfloatArray,
    cut: jboolean,
    alpha_lock: jboolean,
) {
    with_editor(&env, owner, |editor| {
        let d = &mut editor.drawing;
        let points = lasso_points(&env, xy)?;
        let index = layer as usize;
        let (rect, rgba) = if cut != 0 {
            d.cut_lasso(index, &points, alpha_lock != 0)?
        } else if d.is_raster(index) && d.layer_visible(index) == Some(true) {
            d.copy_lasso(index, &points)?
        } else {
            return Err("Select a visible paint layer".into());
        };
        editor.clipboard = Some(LassoClip {
            rect,
            canvas: [d.width(), d.height()],
            rgba,
        });
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_moveLasso(
    env: JNIEnv,
    owner: JObject,
    layer: jint,
    xy: jfloatArray,
    dx: jint,
    dy: jint,
    alpha_lock: jboolean,
) {
    with_drawing(&env, owner, |d| {
        let points = lasso_points(&env, xy)?;
        Ok(d.move_lasso(layer as usize, &points, dx, dy, alpha_lock != 0)?)
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_pasteLasso(
    env: JNIEnv,
    owner: JObject,
    name: JString,
) -> jint {
    with_editor(&env, owner, |editor| {
        let d = &mut editor.drawing;
        let name: String = env.get_string(name)?.into();
        let clip = editor
            .clipboard
            .as_ref()
            .ok_or("Copy a lasso selection first")?;
        if clip.canvas != [d.width(), d.height()] {
            return Err("The canvas size changed since the lasso was copied".into());
        }
        let width = d.width() as usize;
        let mut rgba = vec![0; width * d.height() as usize * 4];
        let [x, y, w, h] = clip.rect.map(|v| v as usize);
        let row = w * 4;
        for r in 0..h {
            let start = ((y + r) * width + x) * 4;
            rgba[start..start + row].copy_from_slice(&clip.rgba[r * row..][..row]);
        }
        Ok(d.add_raster(name, rgba)? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_hasLasso(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_editor(&env, owner, |editor| Ok(editor.clipboard.is_some().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_create(
    env: JNIEnv,
    owner: JObject,
    width: jint,
    height: jint,
) {
    let drawing = Drawing::new(width as u32, height as u32).expect("invalid preview dimensions");
    env.set_rust_field(
        owner,
        "handle",
        Editor {
            drawing,
            clipboard: None,
        },
    )
    .expect("cannot attach drawing");
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_closeRecovery(
    env: JNIEnv,
    owner: JObject,
) {
    env.take_rust_field::<_, _, Recovery>(owner, "recovery")
        .expect("cannot release draft lock");
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_close(env: JNIEnv, owner: JObject) {
    if env
        .get_field(owner, "recovery", "J")
        .and_then(|v| v.j())
        .expect("missing recovery field")
        != 0
    {
        Java_app_crossdraw_inkpreview_InkEngine_closeRecovery(env, owner);
    }
    env.take_rust_field::<_, _, Editor>(owner, "handle")
        .expect("cannot release drawing");
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_begin(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
    smoothing: jint,
) {
    // The control offers 0 to 90 percent; anything else is a caller bug, not an engine failure.
    let Some(smoothing) = u8::try_from(smoothing).ok().filter(|s| *s <= 90) else {
        env.throw_new(
            "java/lang/IllegalArgumentException",
            "Ink smoothing must be 0 to 90 percent",
        )
        .expect("cannot report invalid ink smoothing to Android");
        return;
    };
    with_drawing(&env, owner, |d| {
        d.begin_smoothed(x, y, pressure, smoothing);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginErase(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.begin_erase(x, y);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_revision(
    env: JNIEnv,
    owner: JObject,
) -> jlong {
    with_drawing(&env, owner, |d| Ok(d.revision() as jlong))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_push(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.push(x, y, pressure);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_end(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.end().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_cancel(env: JNIEnv, owner: JObject) {
    with_drawing(&env, owner, |d| {
        d.cancel();
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_undo(env: JNIEnv, owner: JObject) {
    with_drawing(&env, owner, |d| {
        d.undo();
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_redo(env: JNIEnv, owner: JObject) {
    with_drawing(&env, owner, |d| {
        d.redo();
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_canUndo(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.can_undo().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_canRedo(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.can_redo().into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_render(
    env: JNIEnv,
    owner: JObject,
    rgba: JByteBuffer,
) {
    with_drawing(&env, owner, |d| {
        let buffer = env.get_direct_buffer_address(rgba)?;
        if buffer.len() != d.pixels().len() {
            return Err("Bitmap dimensions differ from the drawing".into());
        }
        buffer.copy_from_slice(d.pixels());
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_encode(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_drawing(&env, owner, |d| {
        let bytes = d.encode()?;
        if !d.matches_project(&Drawing::decode(&bytes)?) {
            return Err("Saved copy does not match all ink layers".into());
        }
        Ok(env.byte_array_from_slice(&bytes)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_decode(
    env: JNIEnv,
    owner: JObject,
    bytes: jbyteArray,
) {
    with_editor(&env, owner, |editor| {
        let d = &mut editor.drawing;
        let data = env.convert_byte_array(bytes)?;
        let next = if data.starts_with(b"8BPS") {
            Drawing::decode_psd(&data)?
        } else {
            Drawing::decode(&data)?
        };
        editor.clipboard = None;
        *d = next;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_setBrush(
    env: JNIEnv,
    owner: JObject,
    rgb: jint,
    diameter: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.set_brush(rgb as u32, diameter)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_png(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_drawing(&env, owner, |d| Ok(env.byte_array_from_slice(&d.png()?)?))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_svg(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_drawing(&env, owner, |d| Ok(env.byte_array_from_slice(&d.svg()?)?))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openRecovery<'a>(
    env: JNIEnv<'a>,
    owner: JObject<'a>,
    directory: JString<'a>,
) -> jboolean {
    with_editor(&env, owner, |editor| {
        let d = &mut editor.drawing;
        let path: String = env.get_string(directory)?.into();
        let store = Recovery::open(Path::new(&path))?;
        let draft = store.restore()?;
        env.set_rust_field(owner, "recovery", store)?;
        if let Some(next) = draft {
            editor.clipboard = None;
            *d = next;
            return Ok(true.into());
        }
        Ok(false.into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_checkpoint(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |d| {
        env.get_rust_field::<_, _, Recovery>(owner, "recovery")?
            .checkpoint(d)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_clearRecovery(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |_| {
        env.get_rust_field::<_, _, Recovery>(owner, "recovery")?
            .clear()?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_brushColor(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.brush().0 as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_brushSize(
    env: JNIEnv,
    owner: JObject,
) -> jfloat {
    with_drawing(&env, owner, |d| Ok(d.brush().1))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerCount(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.layer_count() as jint))
}

fn visible_ink(d: &Drawing, index: jint) -> Result<usize> {
    let i = index.try_into()?;
    if d.layer_visible(i) != Some(true) || d.is_raster(i) || d.layer_point_count(i) == 0 {
        return Err("Select a visible ink path".into());
    }
    Ok(i)
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerPoints(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jfloatArray {
    with_drawing(&env, owner, |d| {
        let i = visible_ink(d, index)?;
        let count = d.layer_point_count(i);
        let mut points = Vec::with_capacity(count * 3);
        for n in 0..count {
            let (x, y, pressure) = d.layer_point(i, n).ok_or("Missing ink point")?;
            points.extend([x, y, pressure]);
        }
        let array = env.new_float_array(points.len().try_into()?)?;
        env.set_float_array_region(array, 0, &points)?;
        Ok(array)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_movePointXY(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    point: jint,
    x: jfloat,
    y: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.move_point_xy(visible_ink(d, index)?, point.try_into()?, x, y)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_movePoint(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    point: jint,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.move_point(visible_ink(d, index)?, point.try_into()?, x, y, pressure)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_insertPoint(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    point: jint,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.insert_point(visible_ink(d, index)?, point.try_into()?, x, y, pressure)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_deletePoint(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    point: jint,
) {
    with_drawing(&env, owner, |d| {
        d.delete_point(visible_ink(d, index)?, point.try_into()?)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerId(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jstring {
    with_drawing(&env, owner, |d| {
        let id = d.layer_id(index as usize).ok_or("No such ink layer")?;
        Ok(env.new_string(id)?.into_inner())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerIndex(
    env: JNIEnv,
    owner: JObject,
    id: JString,
) -> jint {
    with_drawing(&env, owner, |d| {
        let id: String = env.get_string(id)?.into();
        Ok((0..d.layer_count())
            .find(|&i| d.layer_id(i) == Some(&id))
            .map_or(-1, |i| i as jint))
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerName(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jstring {
    with_drawing(&env, owner, |d| {
        let name = d.layer_name(index as usize).ok_or("No such ink layer")?;
        Ok(env.new_string(name)?.into_inner())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerVisible(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jboolean {
    with_drawing(&env, owner, |d| {
        Ok(d.layer_visible(index as usize)
            .ok_or("No such ink layer")?
            .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_toggleLayer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        d.toggle_layer(index as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_moveLayer(
    env: JNIEnv,
    owner: JObject,
    from: jint,
    to: jint,
) {
    with_drawing(&env, owner, |d| {
        d.move_layer(from as usize, to as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_deleteLayer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        d.delete_layer(index as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerRgb(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.layer_rgb(index as usize).ok_or("No such ink layer")? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_width(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.width() as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_height(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.height() as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_isRaster(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jboolean {
    with_drawing(&env, owner, |d| Ok(d.is_raster(index as usize).into()))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_newRaster(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.new_raster()? as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerOpacity(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jfloat {
    with_drawing(&env, owner, |d| {
        Ok(d.layer_opacity(index as usize).ok_or("No such layer")?)
    })
}

const BLENDS: [Blend; 5] = [
    Blend::Normal,
    Blend::Multiply,
    Blend::Screen,
    Blend::Darken,
    Blend::Lighten,
];

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_layerBlend(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        let mode = d.layer_blend(index as usize).ok_or("No such layer")?;
        Ok(BLENDS
            .iter()
            .position(|&value| value == mode)
            .ok_or("Unsupported blend mode")? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_setLayerStyle(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    opacity: jfloat,
    blend: jint,
) {
    with_drawing(&env, owner, |d| {
        d.set_layer_style(
            index as usize,
            opacity,
            *BLENDS.get(blend as usize).ok_or("Unsupported blend mode")?,
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginRaster(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
    erase: jboolean,
    softness: jfloat,
    opacity: jfloat,
    alpha_lock: jboolean,
) {
    with_drawing(&env, owner, |d| {
        d.begin_raster(
            index as usize,
            x,
            y,
            pressure,
            PaintOptions {
                erase: erase != 0,
                softness,
                opacity,
                alpha_lock: alpha_lock != 0,
            },
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginTexture(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
    tilt_x: jfloat,
    tilt_y: jfloat,
    softness: jfloat,
    opacity: jfloat,
    alpha_lock: jboolean,
    settings: JString,
) {
    with_drawing(&env, owner, |d| {
        let parameters = String::from(env.get_string(settings)?);
        d.begin_preset(
            index.try_into()?,
            [x, y, pressure, tilt_x, tilt_y],
            PaintOptions {
                erase: false,
                softness,
                opacity,
                alpha_lock: alpha_lock != 0,
            },
            Dynamics::parse(&parameters)?,
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_pushPen(
    env: JNIEnv,
    owner: JObject,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
    tilt_x: jfloat,
    tilt_y: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.push_pen(x, y, pressure, tilt_x, tilt_y);
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginMixer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jfloat,
    y: jfloat,
    alpha_lock: jboolean,
    settings: JString,
) {
    with_drawing(&env, owner, |d| {
        let parameters = String::from(env.get_string(settings)?);
        d.begin_mixer(
            index.try_into()?,
            x,
            y,
            alpha_lock != 0,
            MixerBrush::parse(&parameters)?,
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginSmudge(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jfloat,
    y: jfloat,
    pressure: jfloat,
    softness: jfloat,
    strength: jfloat,
    alpha_lock: jboolean,
) {
    with_drawing(&env, owner, |d| {
        d.begin_smudge(
            index.try_into()?,
            x,
            y,
            pressure,
            PaintOptions {
                erase: false,
                softness,
                opacity: strength,
                alpha_lock: alpha_lock != 0,
            },
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_beginWebSmudge(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jfloat,
    y: jfloat,
    softness: jfloat,
    strength: jfloat,
    alpha_lock: jboolean,
    spacing: jdouble,
) {
    with_drawing(&env, owner, |d| {
        d.begin_web_smudge(
            index.try_into()?,
            x,
            y,
            PaintOptions {
                erase: false,
                softness,
                opacity: strength,
                alpha_lock: alpha_lock != 0,
            },
            spacing,
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_fillRaster(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    opacity: jfloat,
    alpha_lock: jboolean,
) {
    with_drawing(&env, owner, |d| {
        d.fill_raster(
            index as usize,
            x as u32,
            y as u32,
            PaintOptions {
                opacity,
                alpha_lock: alpha_lock != 0,
                ..PaintOptions::default()
            },
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_fillVisible(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    opacity: jfloat,
    alpha_lock: jboolean,
) {
    with_drawing(&env, owner, |d| {
        d.fill_visible(
            index as usize,
            x as u32,
            y as u32,
            PaintOptions {
                opacity,
                alpha_lock: alpha_lock != 0,
                ..PaintOptions::default()
            },
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_fillWithin(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    tolerance: jint,
    gap: jint,
    expand: jint,
    visible: jboolean,
    opacity: jfloat,
    alpha_lock: jboolean,
) {
    with_drawing(&env, owner, |d| {
        let flood = FloodOptions {
            tolerance: u8::try_from(tolerance)?,
            gap: u8::try_from(gap)?,
            expand: u8::try_from(expand)?,
        };
        d.fill_region(
            index as usize,
            x as u32,
            y as u32,
            visible != 0,
            flood,
            PaintOptions {
                opacity,
                alpha_lock: alpha_lock != 0,
                ..PaintOptions::default()
            },
        )?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_exportImage(
    env: JNIEnv,
    owner: JObject,
    format: JString,
) -> jbyteArray {
    with_drawing(&env, owner, |d| {
        let name: String = env.get_string(format)?.into();
        let bytes = match name.as_str() {
            "alpha" => d.transparent_png()?,
            "jpg" => d.jpeg()?,
            "gif" => d.gif()?,
            "animation" => d.animated_gif()?,
            "apng" => d.animated_png()?,
            "webp" => d.webp()?,
            "tiff" => d.tiff()?,
            "psd" => d.encode_psd()?,
            "pdf" => d.pdf()?,
            "pages" => d.animation_pdf()?,
            _ => return Err("Unsupported export format".into()),
        };
        Ok(env.byte_array_from_slice(&bytes)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_pastePng(
    env: JNIEnv,
    owner: JObject,
    bytes: jbyteArray,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.paste_png(&env.convert_byte_array(bytes)?)? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_adjustmentCount(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.adjustment_count(index as usize) as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_addAdjustment(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    kind: jint,
    value: jint,
    contrast: jint,
) {
    with_drawing(&env, owner, |d| {
        let adjustment = match kind {
            0 => Adjustment::Invert,
            1 => Adjustment::Desaturate,
            2 => Adjustment::Threshold {
                value: value.into(),
            },
            3 => Adjustment::Posterize {
                levels: value.try_into()?,
            },
            4 => Adjustment::BrightnessContrast {
                brightness: value.into(),
                contrast: contrast.into(),
            },
            5 => Adjustment::Vibrance {
                amount: value.into(),
                saturation: 0.,
            },
            6 => Adjustment::Exposure {
                exposure: value.into(),
                offset: 0.,
                gamma: 1.,
            },
            7 => Adjustment::ShadowHighlight {
                shadows: value.into(),
                highlights: contrast.into(),
            },
            8 => Adjustment::PhotoFilter {
                color: u32::try_from(value).map_err(|_| {
                    "Choose a photo filter color from #000000 to #ffffff and density from 0 to 100"
                })?,
                density: contrast.into(),
                preserve_luminosity: true,
            },
            _ => return Err("Unsupported adjustment".into()),
        };
        d.add_adjustment(index as usize, adjustment)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_clearAdjustments(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        d.clear_adjustments(index as usize)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_frameCount(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| Ok(d.frame_count() as jint))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_frameLooping(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| {
        Ok(d.animation().ok_or("No frames")?.looping().into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_captureFrame(
    env: JNIEnv,
    owner: JObject,
    duration: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.capture_frame(duration as u32)? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_clearFrames(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |d| {
        d.clear_frames()?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_framePixels(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    rgba: JByteBuffer,
) {
    with_drawing(&env, owner, |d| {
        let pixels = d.frame_pixels(index as usize)?;
        let buffer = env.get_direct_buffer_address(rgba)?;
        if buffer.len() != pixels.len() {
            return Err("Bitmap dimensions differ from the frame".into());
        }
        buffer.copy_from_slice(&pixels);
        Ok(())
    });
}

fn region(x: jint, y: jint, width: jint, height: jint) -> Result<[u32; 4]> {
    Ok([
        x.try_into()?,
        y.try_into()?,
        width.try_into()?,
        height.try_into()?,
    ])
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_moveRegion(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    width: jint,
    height: jint,
    dx: jint,
    dy: jint,
) {
    with_drawing(&env, owner, |d| {
        d.move_selection(index as usize, region(x, y, width, height)?, dx, dy)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_clearRegion(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    width: jint,
    height: jint,
) {
    with_drawing(&env, owner, |d| {
        d.cut_selection(index as usize, region(x, y, width, height)?)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_transformRegion(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    width: jint,
    height: jint,
    op: jint,
) {
    with_drawing(&env, owner, |d| {
        let transform = match op {
            0 => SelectionTransform::FlipHorizontal,
            1 => SelectionTransform::FlipVertical,
            2 => SelectionTransform::RotateClockwise,
            3 => SelectionTransform::RotateCounterclockwise,
            _ => return Err("Invalid selection transform".into()),
        };
        d.transform_selection(index.try_into()?, region(x, y, width, height)?, transform)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_duplicateRegion(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jint,
    y: jint,
    width: jint,
    height: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(
            d.duplicate_selection(index.try_into()?, region(x, y, width, height)?)?
                .try_into()?,
        )
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_renameLayer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    name: JString,
) {
    with_drawing(&env, owner, |d| {
        d.rename_layer(index as usize, env.get_string(name)?.into())?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_duplicateLayer(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.duplicate_layer(index as usize)? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_addShape(
    env: JNIEnv,
    owner: JObject,
    kind: jint,
    x0: jfloat,
    y0: jfloat,
    x1: jfloat,
    y1: jfloat,
) {
    with_drawing(&env, owner, |d| {
        match kind {
            0 => d.add_line(x0, y0, x1, y1)?,
            1 => d.add_rectangle(x0, y0, x1, y1)?,
            2 => d.add_ellipse(
                (x0 + x1) * 0.5,
                (y0 + y1) * 0.5,
                (x1 - x0).abs() * 0.5,
                (y1 - y0).abs() * 0.5,
            )?,
            _ => return Err("Unknown shape".into()),
        };
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_addBezier(
    env: JNIEnv,
    owner: JObject,
    x0: jfloat,
    y0: jfloat,
    x1: jfloat,
    y1: jfloat,
    x2: jfloat,
    y2: jfloat,
    x3: jfloat,
    y3: jfloat,
) {
    with_drawing(&env, owner, |d| {
        d.add_bezier((x0, y0), (x1, y1), (x2, y2), (x3, y3))?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_documentId(
    env: JNIEnv,
    owner: JObject,
) -> jstring {
    with_drawing(&env, owner, |d| {
        Ok(env.new_string(d.document_id())?.into_inner())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_currentFrame(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_drawing(&env, owner, |d| {
        Ok(d.animation().map_or(-1, |t| t.current() as jint))
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_activeCel(
    env: JNIEnv,
    owner: JObject,
) -> jstring {
    with_drawing(&env, owner, |d| {
        let id = d
            .animation()
            .and_then(|t| t.cel_id(t.current()))
            .unwrap_or("");
        Ok(env.new_string(id)?.into_inner())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_frameSource(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(&env, owner, |d| {
        let t = d.animation().ok_or("No frames")?;
        let frame = usize::try_from(index)?;
        if frame >= t.frame_count() {
            return Err("Invalid frame".into());
        }
        let first = (0..=frame)
            .find(|&i| t.cel_id(i) == t.cel_id(frame))
            .ok_or("Missing drawing")?;
        Ok(first as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_hasRaster(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_drawing(&env, owner, |d| {
        Ok((0..d.layer_count()).any(|i| d.is_raster(i)).into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_selectFrame(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        d.select_frame(index.try_into()?)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_copyFrame(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jint {
    with_drawing(
        &env,
        owner,
        |d| Ok(d.copy_frame(index.try_into()?)? as jint),
    )
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_frameDuration(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) -> jni::sys::jdouble {
    with_drawing(&env, owner, |d| {
        let t = d.animation().ok_or("No frames")?;
        Ok(t.duration(index.try_into()?).ok_or("Invalid frame")?)
    })
}

fn edit_timeline(
    drawing: &mut Drawing,
    edit: impl FnOnce(&mut crossdraw_engine::Timeline, &Drawing) -> Result<()>,
) -> Result<()> {
    let mut timeline = drawing.animation().ok_or("No frames")?.clone();
    edit(&mut timeline, drawing)?;
    drawing.set_animation(Some(timeline))?;
    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_setFrameDuration(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    duration: jint,
) {
    with_drawing(&env, owner, |d| {
        if !(20..=600_000).contains(&duration) {
            return Err("Choose a duration from 20 to 600000 ms".into());
        }
        edit_timeline(d, |t, _| {
            Ok(t.set_duration(index.try_into()?, duration.into())?)
        })
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_recaptureFrame(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        edit_timeline(d, |t, source| Ok(t.capture(index.try_into()?, source)?))
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_moveFrame(
    env: JNIEnv,
    owner: JObject,
    from: jint,
    to: jint,
) {
    with_drawing(&env, owner, |d| {
        edit_timeline(d, |t, _| Ok(t.reorder(from.try_into()?, to.try_into()?)?))
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_deleteFrame(
    env: JNIEnv,
    owner: JObject,
    index: jint,
) {
    with_drawing(&env, owner, |d| {
        let index = usize::try_from(index)?;
        edit_timeline(d, |t, _| {
            // Android can delete a scrubbed preview without switching the drawing being edited.
            let current = t.current();
            t.delete(index)?;
            if index < current {
                t.set_current(current - 1)?;
            }
            Ok(())
        })
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_checkAnimatedGif(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |d| Ok(d.check_animated_gif()?));
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_checkAnimatedPng(
    env: JNIEnv,
    owner: JObject,
) {
    with_drawing(&env, owner, |d| Ok(d.check_animated_png()?));
}

fn text_layers(env: &JNIEnv, source: jbyteArray) -> Result<jobjectArray> {
    let layers = list_text_layers(&env.convert_byte_array(source)?)?;
    layer_fields(
        env,
        layers.iter().map(|layer| {
            [
                layer.board_id.as_str(),
                layer.layer_id.as_str(),
                layer.board_name.as_str(),
                layer.name.as_str(),
                layer.text.as_str(),
            ]
        }),
    )
}

fn mask_layers(env: &JNIEnv, source: jbyteArray) -> Result<jobjectArray> {
    let layers = list_mask_layers(&env.convert_byte_array(source)?)?;
    layer_fields(
        env,
        layers.iter().map(|layer| {
            [
                layer.board_id.as_str(),
                layer.layer_id.as_str(),
                layer.board_name.as_str(),
                layer.name.as_str(),
                if layer.enabled { "true" } else { "false" },
            ]
        }),
    )
}

fn layer_fields<'a>(
    env: &JNIEnv,
    fields: impl ExactSizeIterator<Item = [&'a str; 5]>,
) -> Result<jobjectArray> {
    let array = env.new_object_array(
        jsize::try_from(fields.len() * 5)?,
        "java/lang/String",
        JObject::null(),
    )?;
    for (index, field) in (0..).zip(fields.flatten()) {
        let value = env.new_string(field)?;
        let stored = env.set_object_array_element(array, index, value);
        env.delete_local_ref(value.into())?;
        stored?;
    }
    Ok(array)
}

fn edit_lettering<'a>(
    env: &JNIEnv<'a>,
    source: jbyteArray,
    board_id: JString<'a>,
    layer_id: JString<'a>,
    text: JString<'a>,
) -> Result<jbyteArray> {
    let source = env.convert_byte_array(source)?;
    let board_id = String::from(env.get_string(board_id)?);
    let layer_id = String::from(env.get_string(layer_id)?);
    let text = String::from(env.get_string(text)?);
    let mut lettering = Lettering::open(&source, &board_id, &layer_id)?;
    lettering.select(0..lettering.text().len())?;
    lettering.replace_selection(&text)?;
    Ok(env.byte_array_from_slice(&lettering.export()?)?)
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_textLayers(
    env: JNIEnv,
    _owner: JClass,
    source: jbyteArray,
) -> jobjectArray {
    report(&env, text_layers(&env, source))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_editLettering<'a>(
    env: JNIEnv<'a>,
    _owner: JClass<'a>,
    source: jbyteArray,
    board_id: JString<'a>,
    layer_id: JString<'a>,
    text: JString<'a>,
) -> jbyteArray {
    report(&env, edit_lettering(&env, source, board_id, layer_id, text))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_maskLayers(
    env: JNIEnv,
    _owner: JClass,
    source: jbyteArray,
) -> jobjectArray {
    report(&env, mask_layers(&env, source))
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_imageLayers(
    env: JNIEnv,
    _owner: JClass,
    source: jbyteArray,
) -> jobjectArray {
    let collect = || -> Result<jobjectArray> {
        let layers = list_smart_objects(&env.convert_byte_array(source)?)?;
        let sizes: Vec<_> = layers
            .iter()
            .map(|layer| (layer.width.to_string(), layer.height.to_string()))
            .collect();
        layer_fields(
            &env,
            layers.iter().zip(&sizes).map(|(layer, (w, h))| {
                [
                    w.as_str(),
                    h.as_str(),
                    layer.board_name.as_str(),
                    layer.name.as_str(),
                    layer.layer_id.as_str(),
                ]
            }),
        )
    };
    report(&env, collect())
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openImage(
    env: JNIEnv,
    _owner: JClass,
    target: JObject,
    source: jbyteArray,
    layer: JString,
) {
    let open = || -> Result<()> {
        let id = String::from(env.get_string(layer)?);
        let doc = SmartPng::open(&env.convert_byte_array(source)?, &id)?;
        Ok(env.set_rust_field(target, "handle", LayerEdit::Image(doc))?)
    };
    report(&env, open());
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_imageRgba(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_layer_edit(&env, owner, |edit| {
        let rgba = match edit {
            LayerEdit::Link(doc) => linked_png_rgba(doc.project()?, &doc.layer)?,
            LayerEdit::Image(doc) => doc.rgba()?,
            _ => return Err("Choose an image first".into()),
        };
        Ok(env.byte_array_from_slice(&rgba)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_replacePng(
    env: JNIEnv,
    owner: JObject,
    png: jbyteArray,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        let png = env.convert_byte_array(png)?;
        match edit {
            LayerEdit::Link(doc) => {
                if doc.active {
                    return Err("Undo the current refresh first".into());
                }
                let bytes = refresh_linked_png(&doc.source, &doc.layer, &doc.name, &png)?;
                if bytes == doc.source {
                    return Ok(false.into());
                }
                doc.replacement = Some(bytes);
                doc.active = true;
                Ok(true.into())
            }
            LayerEdit::Image(doc) => Ok(doc.replace_png(&png)?.into()),
            _ => Err("Choose an image first".into()),
        }
    })
}

const CURVE_POINTS: [Handle; 3] = [Handle::Control1, Handle::Control2, Handle::Anchor];

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_curveLayers(
    env: JNIEnv,
    _owner: JClass,
    source: jbyteArray,
) -> jobjectArray {
    let collect = || -> Result<jobjectArray> {
        let curves = list_cubic_segments(&env.convert_byte_array(source)?)?;
        let ids: Vec<_> = curves.iter().map(|c| (c.segment + 1).to_string()).collect();
        layer_fields(
            &env,
            curves.iter().zip(&ids).map(|(c, id)| {
                [
                    c.board_id.as_str(),
                    c.path_id.as_str(),
                    c.board_name.as_str(),
                    c.name.as_str(),
                    id.as_str(),
                ]
            }),
        )
    };
    report(&env, collect())
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openCurve(
    env: JNIEnv,
    _owner: JClass,
    target: JObject,
    source: jbyteArray,
    index: jint,
) {
    let open = || -> Result<()> {
        let source = env.convert_byte_array(source)?;
        let list = list_cubic_segments(&source)?;
        let c = list
            .get(usize::try_from(index)?)
            .ok_or("Unknown cubic segment")?;
        let doc = CubicHandles::open(&source, &c.board_id, &c.layer_id, &c.path_id, c.segment)?;
        let start = doc.start()?;
        Ok(env.set_rust_field(target, "handle", LayerEdit::Curve(Box::new(doc), start))?)
    };
    report(&env, open());
}

fn doubles(env: &JNIEnv, values: &[f64]) -> Result<jdoubleArray> {
    let array = env.new_double_array(jsize::try_from(values.len())?)?;
    env.set_double_array_region(array, 0, values)?;
    Ok(array)
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_curvePoints(
    env: JNIEnv,
    owner: JObject,
) -> jdoubleArray {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Curve(doc, start) = edit else {
            return Err("Choose a cubic segment first".into());
        };
        let [a, b, c] = CURVE_POINTS.map(|h| doc.point(h));
        doubles(
            &env,
            &[a[0], a[1], b[0], b[1], c[0], c[1], start[0], start[1]],
        )
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_curveMove(
    env: JNIEnv,
    owner: JObject,
    index: jint,
    x: jdouble,
    y: jdouble,
) {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Curve(doc, _) = edit else {
            return Err("Choose a cubic segment first".into());
        };
        let handle = CURVE_POINTS
            .get(usize::try_from(index)?)
            .ok_or("Unknown control point")?;
        doc.set(*handle, x, y)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_snapLines(
    env: JNIEnv,
    owner: JObject,
    guides: jboolean,
) -> jdoubleArray {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Curve(doc, _) = edit else {
            return Err("Choose a cubic segment first".into());
        };
        let [vertical, horizontal] = doc.snap_lines(guides != 0)?;
        let mut lines = Vec::with_capacity(1 + vertical.len() + horizontal.len());
        lines.push(vertical.len() as f64);
        lines.extend(vertical);
        lines.extend(horizontal);
        doubles(&env, &lines)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_curveSnap(
    env: JNIEnv,
    owner: JObject,
    x: jdouble,
    y: jdouble,
    flags: jint,
    zoom: jdouble,
    threshold: jdouble,
    grid_size: jdouble,
) -> jdoubleArray {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Curve(doc, _) = edit else {
            return Err("Choose a cubic segment first".into());
        };
        let grid = flags & 4 != 0;
        let options = SnapOptions {
            enabled: flags != 0,
            guides: flags & 1 != 0,
            artboard: flags & 2 != 0,
            grid,
            show_grid: grid,
            pixel: flags & 8 != 0,
            grid_size,
            threshold,
            zoom,
        };
        let (pos, lines) = doc.preview_snap(x, y, &options)?;
        let origin = if grid { doc.grid_origin()? } else { [0.; 2] };
        doubles(
            &env,
            &[
                pos[0],
                pos[1],
                f64::from(lines[0].is_some()),
                f64::from(lines[1].is_some()),
                origin[0],
                origin[1],
            ],
        )
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_splitCurve(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Curve(doc, _) = edit else {
            return Err("Choose a cubic segment first".into());
        };
        Ok(env.byte_array_from_slice(&doc.subdivide()?)?)
    })
}

struct LinkedImage {
    source: Vec<u8>,
    layer: String,
    name: String,
    replacement: Option<Vec<u8>>,
    active: bool,
}

impl LinkedImage {
    fn project(&self) -> Result<&[u8]> {
        if self.active {
            self.replacement
                .as_deref()
                .ok_or_else(|| "Missing linked refresh".into())
        } else {
            Ok(&self.source)
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_linkedLayers(
    env: JNIEnv,
    _owner: JClass,
    source: jbyteArray,
) -> jobjectArray {
    let collect = || -> Result<jobjectArray> {
        let layers = list_linked_pngs(&env.convert_byte_array(source)?)?;
        let sizes: Vec<_> = layers
            .iter()
            .map(|(c, _)| (c.width.to_string(), c.height.to_string()))
            .collect();
        layer_fields(
            &env,
            layers.iter().zip(&sizes).map(|((c, name), (w, h))| {
                [
                    w.as_str(),
                    h.as_str(),
                    c.board_name.as_str(),
                    c.name.as_str(),
                    name.as_str(),
                ]
            }),
        )
    };
    report(&env, collect())
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openLinked(
    env: JNIEnv,
    _owner: JClass,
    target: JObject,
    source: jbyteArray,
    index: jint,
    expected: JString,
) {
    let open = || -> Result<()> {
        let source = env.convert_byte_array(source)?;
        let (c, name) = list_linked_pngs(&source)?
            .into_iter()
            .nth(usize::try_from(index)?)
            .ok_or("Unknown linked source")?;
        if name != String::from(env.get_string(expected)?) {
            return Err("Linked source name changed".into());
        }
        let doc = LinkedImage {
            source,
            layer: c.layer_id,
            name,
            replacement: None,
            active: false,
        };
        Ok(env.set_rust_field(target, "handle", LayerEdit::Link(doc))?)
    };
    report(&env, open());
}

enum LayerEdit {
    Link(LinkedImage),
    Curve(Box<CubicHandles>, [f64; 2]),
    Image(SmartPng),
    Mask(MaskCopy),
    Layer(LayerVisibility, Vec<VisibilityLayerInfo>, usize),
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_visibilityLayers(
    env: JNIEnv,
    _owner: JClass,
    source: jbyteArray,
) -> jobjectArray {
    let collect = || -> Result<jobjectArray> {
        let layers = list_visibility_layers(&env.convert_byte_array(source)?)?;
        layer_fields(
            &env,
            layers.iter().map(|layer| {
                [
                    if layer.kind == "group" {
                        "group"
                    } else {
                        "layer"
                    },
                    if layer.path.len() > 1 {
                        "nested"
                    } else {
                        "top"
                    },
                    layer.board_name.as_str(),
                    layer.name.as_str(),
                    if layer.visible { "true" } else { "false" },
                ]
            }),
        )
    };
    report(&env, collect())
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openLayer(
    env: JNIEnv,
    _owner: JClass,
    target: JObject,
    source: jbyteArray,
    index: jint,
) {
    let open = || -> Result<()> {
        let doc = LayerVisibility::open(&env.convert_byte_array(source)?)?;
        // Resolve the chooser position against the same immutable bytes. Names can repeat.
        let layers = doc.layers();
        let index = usize::try_from(index)?;
        if index >= layers.len() {
            return Err("No such layer".into());
        }
        Ok(env.set_rust_field(target, "handle", LayerEdit::Layer(doc, layers, index))?)
    };
    report(&env, open());
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_openMask<'a>(
    env: JNIEnv<'a>,
    _owner: JClass<'a>,
    target: JObject<'a>,
    source: jbyteArray,
    board: JString<'a>,
    layer: JString<'a>,
) {
    let open = || -> Result<()> {
        let source = env.convert_byte_array(source)?;
        let board = String::from(env.get_string(board)?);
        let layer = String::from(env.get_string(layer)?);
        let mask = MaskCopy::open(&source, &board, &layer)?;
        Ok(env.set_rust_field(target, "handle", LayerEdit::Mask(mask))?)
    };
    report(&env, open());
}

fn with_layer_edit<T: Default>(
    env: &JNIEnv,
    owner: JObject,
    operation: impl FnOnce(&mut LayerEdit) -> Result<T>,
) -> T {
    let result = match env.get_rust_field::<_, _, LayerEdit>(owner, "handle") {
        Ok(mut edit) => operation(&mut edit),
        Err(error) => Err(error.into()),
    };
    report(env, result)
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_enabled(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        Ok(match edit {
            LayerEdit::Curve(_, _) => return Err("Curve has no visibility control".into()),
            LayerEdit::Link(_) | LayerEdit::Image(_) => {
                return Err("Image has no visibility control".into())
            }
            LayerEdit::Mask(mask) => mask.enabled(),
            LayerEdit::Layer(doc, layers, index) => {
                let target = &layers[*index];
                doc.visible(&target.board_id, &target.path)?
            }
        }
        .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_modified(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        Ok(match edit {
            LayerEdit::Link(doc) => doc.active,
            LayerEdit::Image(doc) => doc.is_modified(),
            LayerEdit::Curve(doc, _) => doc.is_modified(),
            LayerEdit::Mask(mask) => mask.is_modified(),
            LayerEdit::Layer(doc, _, _) => doc.is_modified(),
        }
        .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_canUndo(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        Ok(match edit {
            LayerEdit::Link(doc) => doc.active,
            LayerEdit::Image(doc) => doc.can_undo(),
            LayerEdit::Curve(doc, _) => doc.can_undo(),
            LayerEdit::Mask(mask) => mask.can_undo(),
            LayerEdit::Layer(doc, _, _) => doc.can_undo(),
        }
        .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_canRedo(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        Ok(match edit {
            LayerEdit::Link(doc) => !doc.active && doc.replacement.is_some(),
            LayerEdit::Image(doc) => doc.can_redo(),
            LayerEdit::Curve(doc, _) => doc.can_redo(),
            LayerEdit::Mask(mask) => mask.can_redo(),
            LayerEdit::Layer(doc, _, _) => doc.can_redo(),
        }
        .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_select(
    env: JNIEnv,
    owner: JObject,
    row: jint,
) {
    with_layer_edit(&env, owner, |edit| {
        if let LayerEdit::Image(doc) = edit {
            return Ok(doc.select(usize::try_from(row)?)?);
        }
        let LayerEdit::Layer(_, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let row = usize::try_from(row)?;
        if row >= layers.len() {
            return Err("No such layer".into());
        }
        *index = row;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_step(
    env: JNIEnv,
    owner: JObject,
    forward: jboolean,
) -> jint {
    with_layer_edit(&env, owner, |edit| {
        let redo = forward != 0;
        match edit {
            LayerEdit::Curve(doc, _) => {
                let before = CURVE_POINTS.map(|h| doc.point(h));
                if redo {
                    doc.redo();
                } else {
                    doc.undo();
                }
                for (index, handle) in CURVE_POINTS.iter().enumerate() {
                    if doc.point(*handle) != before[index] {
                        return Ok(jint::try_from(index)?);
                    }
                }
                Ok(-1)
            }
            LayerEdit::Link(doc) => {
                doc.active = redo && doc.replacement.is_some();
                Ok(-1)
            }
            LayerEdit::Image(doc) => {
                if redo {
                    doc.redo();
                } else {
                    doc.undo();
                }
                Ok(-1)
            }
            LayerEdit::Mask(mask) => {
                if redo {
                    mask.redo();
                } else {
                    mask.undo();
                }
                Ok(-1)
            }
            LayerEdit::Layer(doc, layers, index) => {
                if let Some(target) = doc.history_target(redo) {
                    *index = layers
                        .iter()
                        .position(|layer| {
                            layer.board_id == target.board_id && layer.path == target.path
                        })
                        .ok_or("Missing history target")?;
                    if redo {
                        doc.redo();
                    } else {
                        doc.undo();
                    }
                }
                Ok(jint::try_from(*index)?)
            }
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_setEnabled(
    env: JNIEnv,
    owner: JObject,
    enabled: jboolean,
) {
    with_layer_edit(&env, owner, |edit| {
        match edit {
            LayerEdit::Curve(_, _) => return Err("Curve has no visibility control".into()),
            LayerEdit::Link(_) | LayerEdit::Image(_) => {
                return Err("Image has no visibility control".into())
            }
            LayerEdit::Mask(mask) => mask.set_enabled(enabled != 0),
            LayerEdit::Layer(doc, layers, index) => {
                let target = &layers[*index];
                doc.set_visible(&target.board_id, &target.path, enabled != 0)?
            }
        };
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_position(
    env: JNIEnv,
    owner: JObject,
) -> jdoubleArray {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let target = &layers[*index];
        match doc.position(&target.board_id, &target.path)? {
            Some(position) => doubles(&env, &position),
            None => doubles(&env, &[]),
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_canTranslate(
    env: JNIEnv,
    owner: JObject,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let target = &layers[*index];
        Ok(doc.can_translate(&target.board_id, &target.path)?.into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_translate(
    env: JNIEnv,
    owner: JObject,
    dx: jint,
    dy: jint,
) -> jboolean {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let target = &layers[*index];
        Ok(doc
            .translate(&target.board_id, &target.path, f64::from(dx), f64::from(dy))?
            .into())
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_blendMode(
    env: JNIEnv,
    owner: JObject,
) -> jint {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let target = &layers[*index];
        let Some(mode) = doc.blend_mode(&target.board_id, &target.path)? else {
            return Ok(-1);
        };
        Ok(BLENDS
            .iter()
            .position(|&b| b == mode)
            .ok_or("Unsupported blend mode")? as jint)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_setBlendMode(
    env: JNIEnv,
    owner: JObject,
    mode: jint,
) {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let target = &layers[*index];
        let blend = BLENDS
            .get(usize::try_from(mode)?)
            .ok_or("Unsupported blend mode")?;
        doc.set_blend_mode(&target.board_id, &target.path, *blend)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_opacity(
    env: JNIEnv,
    owner: JObject,
) -> f64 {
    with_layer_edit(&env, owner, |edit| match edit {
        LayerEdit::Curve(_, _) | LayerEdit::Link(_) | LayerEdit::Image(_) | LayerEdit::Mask(_) => {
            Err("Choose a layer first".into())
        }
        LayerEdit::Layer(doc, layers, index) => {
            let target = &layers[*index];
            Ok(doc.opacity(&target.board_id, &target.path)?.unwrap_or(-1.))
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_setOpacity(
    env: JNIEnv,
    owner: JObject,
    opacity: f64,
) {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let target = &layers[*index];
        doc.set_opacity(&target.board_id, &target.path, opacity)?;
        Ok(())
    });
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_panelCopy(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_layer_edit(&env, owner, |edit| {
        let LayerEdit::Layer(doc, layers, index) = edit else {
            return Err("Choose a layer first".into());
        };
        let bytes = doc.panel_copy(&layers[*index].board_id)?;
        Ok(env.byte_array_from_slice(&bytes)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_save(
    env: JNIEnv,
    owner: JObject,
) -> jbyteArray {
    with_layer_edit(&env, owner, |edit| {
        let bytes = match edit {
            LayerEdit::Link(doc) => doc.project()?.to_vec(),
            LayerEdit::Image(doc) => doc.export()?,
            LayerEdit::Curve(doc, _) => doc.save()?,
            LayerEdit::Mask(mask) => mask.save()?,
            LayerEdit::Layer(doc, _, _) => doc.save()?,
        };
        Ok(env.byte_array_from_slice(&bytes)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_app_crossdraw_inkpreview_InkEngine_00024LayerEdit_release(
    env: JNIEnv,
    owner: JObject,
) {
    report(
        &env,
        env.take_rust_field::<_, _, LayerEdit>(owner, "handle")
            .map(drop)
            .map_err(Into::into),
    );
}
