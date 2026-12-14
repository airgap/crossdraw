//! CROW-261: presents through `Presenter` into a visible Win32 window owned by the
//! current, unelevated user. Each phase is held for two seconds while events are
//! pumped, after a `CROW-261 READY phase=...` line on stdout for external screenshots:
//!
//! 1. `quadrants`: CPU test pattern, top-left red, top-right green, bottom-left blue,
//!    bottom-right yellow.
//! 2. `drawing`: deterministic engine strokes composited by `Renderer::render`.
//! 3. `resized`: the same strokes on a larger client area.
//! 4. `suspended`: window minimized, presenter and renderer suspended.
//! 5. `resumed`: window restored, presenter and renderer resumed and redrawn. The
//!    presenter keeps its device while suspended.
//!
//! The process is per-monitor DPI aware, so sizes are physical pixels at any
//! display scale. A frame is only presented into a client area of its own size.
//!
//! Engine frames must come from wgpu and match the engine's pixels byte for byte.
//! A CPU fallback, closed window, timeout, client area resized by the user or
//! presentation error ends the run with `CROW-261 FAILED` and exit code 1. Set
//! `CROSSDRAW_REQUIRE_HARDWARE=1` to also reject software adapters. On other platforms the example only reports a skip.

#[cfg(not(windows))]
fn main() {
    println!("CROW-261 SKIPPED windows_surface requires Windows");
}

#[cfg(windows)]
fn main() {
    if let Err(error) = win::run() {
        eprintln!("CROW-261 FAILED {error}");
        std::process::exit(1);
    }
    println!("CROW-261 DONE");
}

#[cfg(windows)]
mod win {
    use std::{
        borrow::Cow,
        cell::Cell,
        f32::consts::{PI, TAU},
        io::Write,
        num::NonZeroIsize,
        ptr::{null, null_mut},
        thread,
        time::{Duration, Instant},
    };

    use crossdraw_engine::Drawing;
    use crossdraw_gpu::{Frame, Presenter, Renderer, Source};
    use wgpu::rwh::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
    use windows_sys::Win32::{
        Foundation::{FALSE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{UpdateWindow, ValidateRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                DPI_AWARENESS_PER_MONITOR_AWARE, GetAwarenessFromDpiAwarenessContext,
                GetDpiForSystem, GetDpiForWindow, GetThreadDpiAwarenessContext,
                SetProcessDpiAwarenessContext,
            },
            WindowsAndMessaging::{
                CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
                DestroyWindow, DispatchMessageW, GetClientRect, IDC_ARROW, IsIconic, LoadCursorW,
                MSG, PM_REMOVE, PeekMessageW, RegisterClassExW, SHOW_WINDOW_CMD, SW_MINIMIZE,
                SW_RESTORE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
                ShowWindow, TranslateMessage, UnregisterClassW, WINDOW_STYLE, WM_CLOSE,
                WM_ERASEBKGND, WM_PAINT, WM_QUIT, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
            },
        },
    };

    const HOLD: Duration = Duration::from_secs(2);
    const TIMEOUT: Duration = Duration::from_secs(5);
    const FIRST: (u32, u32) = (640, 480);
    const RESIZED: (u32, u32) = (960, 600);
    const STYLE: WINDOW_STYLE = WS_OVERLAPPEDWINDOW;
    const CLASS: &str = "CrossdrawCrow261Surface";
    const TITLE: &str = "CROW-261 crossdraw native surface";
    // Top-left, top-right, bottom-left, bottom-right.
    const QUADRANTS: [[u8; 4]; 4] = [
        [0xdc, 0x26, 0x26, 0xff],
        [0x16, 0xa3, 0x4a, 0xff],
        [0x25, 0x63, 0xeb, 0xff],
        [0xfa, 0xcc, 0x15, 0xff],
    ];

    thread_local! {
        static CLOSED: Cell<bool> = const { Cell::new(false) };
        static DIRTY: Cell<bool> = const { Cell::new(false) };
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            // The swap chain covers the client area, so GDI must not clear it first.
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                unsafe { ValidateRect(hwnd, null()) };
                DIRTY.set(true);
                0
            }
            // The window is destroyed only after the surface, during teardown.
            WM_CLOSE => {
                CLOSED.set(true);
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn last_error(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    /// Makes window and client sizes physical pixels, so Windows never scales
    /// the window and one frame pixel covers one screen pixel at any display
    /// scale. Must run before the first window is created.
    fn dpi_aware() -> Result<(), String> {
        // Fails if a manifest or an earlier call already chose an awareness.
        // Only the awareness in effect matters.
        let set =
            if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
                == FALSE
            {
                Err(last_error("SetProcessDpiAwarenessContext"))
            } else {
                Ok(())
            };
        let awareness =
            unsafe { GetAwarenessFromDpiAwarenessContext(GetThreadDpiAwarenessContext()) };
        if awareness != DPI_AWARENESS_PER_MONITOR_AWARE {
            let reason = set.err().map(|e| format!(". {e}")).unwrap_or_default();
            return Err(format!(
                "The process is not per-monitor DPI aware (awareness {awareness}){reason}"
            ));
        }
        Ok(())
    }

    fn outer_size((width, height): (u32, u32), dpi: u32) -> Result<(i32, i32), String> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        if unsafe { AdjustWindowRectExForDpi(&mut rect, STYLE, FALSE, 0, dpi) } == FALSE {
            return Err(last_error("AdjustWindowRectExForDpi"));
        }
        Ok((rect.right - rect.left, rect.bottom - rect.top))
    }

    /// Dispatches all queued messages. Returns whether `WM_QUIT` was among them.
    fn drain() -> bool {
        let mut msg = MSG::default();
        let mut quit = false;
        while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != FALSE {
            if msg.message == WM_QUIT {
                quit = true;
                continue;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        quit
    }

    fn pump() -> Result<(), String> {
        if drain() {
            return Err("WM_QUIT arrived before the run finished".into());
        }
        if CLOSED.get() {
            return Err("The window was closed before the run finished".into());
        }
        Ok(())
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
        let start = Instant::now();
        loop {
            pump()?;
            if done()? {
                return Ok(());
            }
            if start.elapsed() > TIMEOUT {
                return Err(format!("Timed out after {TIMEOUT:?} waiting for {what}"));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    struct Window {
        hwnd: HWND,
        hinstance: HINSTANCE,
        class: Vec<u16>,
        registered: bool,
    }

    impl Window {
        fn open(size: (u32, u32)) -> Result<Self, String> {
            let hinstance = unsafe { GetModuleHandleW(null()) };
            if hinstance.is_null() {
                return Err(last_error("GetModuleHandleW"));
            }
            let cursor = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
            if cursor.is_null() {
                return Err(last_error("LoadCursorW"));
            }
            let mut window = Self {
                hwnd: null_mut(),
                hinstance,
                class: wide(CLASS),
                registered: false,
            };
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(window_proc),
                hInstance: hinstance,
                hCursor: cursor,
                lpszClassName: window.class.as_ptr(),
                ..Default::default()
            };
            if unsafe { RegisterClassExW(&class) } == 0 {
                return Err(last_error("RegisterClassExW"));
            }
            window.registered = true;
            // The window's monitor, and so its DPI, is known only once it exists.
            let system_dpi = unsafe { GetDpiForSystem() };
            let (width, height) = outer_size(size, system_dpi)?;
            let title = wide(TITLE);
            window.hwnd = unsafe {
                CreateWindowExW(
                    0,
                    window.class.as_ptr(),
                    title.as_ptr(),
                    STYLE,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    width,
                    height,
                    null_mut(),
                    null_mut(),
                    hinstance,
                    null(),
                )
            };
            if window.hwnd.is_null() {
                return Err(last_error("CreateWindowExW"));
            }
            if window.dpi()? != system_dpi {
                window.set_client(size)?;
            }
            // The return value is the previous visibility, not a failure.
            unsafe { ShowWindow(window.hwnd, SW_SHOWNORMAL) };
            if unsafe { UpdateWindow(window.hwnd) } == FALSE {
                return Err(last_error("UpdateWindow"));
            }
            window.expect_client(size, "the new window")?;
            Ok(window)
        }

        /// # Safety
        ///
        /// The surface created from this target must be dropped before the window.
        unsafe fn target(&self) -> Result<wgpu::SurfaceTargetUnsafe, String> {
            let hwnd = NonZeroIsize::new(self.hwnd as isize).ok_or("Null HWND")?;
            let mut handle = Win32WindowHandle::new(hwnd);
            handle.hinstance = NonZeroIsize::new(self.hinstance as isize);
            Ok(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::Win32(handle),
            })
        }

        fn client_size(&self) -> Result<(u32, u32), String> {
            let mut rect = RECT::default();
            if unsafe { GetClientRect(self.hwnd, &mut rect) } == FALSE {
                return Err(last_error("GetClientRect"));
            }
            let width = u32::try_from(rect.right - rect.left).map_err(|e| e.to_string())?;
            let height = u32::try_from(rect.bottom - rect.top).map_err(|e| e.to_string())?;
            Ok((width, height))
        }

        fn expect_client(&self, size: (u32, u32), what: &str) -> Result<(), String> {
            let mut actual = (0, 0);
            wait_for(&format!("a {size:?} client area on {what}"), || {
                actual = self.client_size()?;
                Ok(actual == size)
            })
            .map_err(|e| format!("{e}. Last client area {actual:?}"))
        }

        fn dpi(&self) -> Result<u32, String> {
            match unsafe { GetDpiForWindow(self.hwnd) } {
                0 => Err("GetDpiForWindow returned 0".into()),
                dpi => Ok(dpi),
            }
        }

        /// Sizes the window so its client area is `size` physical pixels at its current DPI.
        fn set_client(&self, size: (u32, u32)) -> Result<(), String> {
            let (width, height) = outer_size(size, self.dpi()?)?;
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            if unsafe { SetWindowPos(self.hwnd, null_mut(), 0, 0, width, height, flags) } == FALSE {
                return Err(last_error("SetWindowPos"));
            }
            Ok(())
        }

        fn resize(&self, size: (u32, u32)) -> Result<(), String> {
            self.set_client(size)?;
            self.expect_client(size, "resize")
        }

        fn show(&self, command: SHOW_WINDOW_CMD, minimized: bool) -> Result<(), String> {
            unsafe { ShowWindow(self.hwnd, command) };
            let what = if minimized { "minimize" } else { "restore" };
            wait_for(what, || {
                Ok((unsafe { IsIconic(self.hwnd) } != FALSE) == minimized)
            })
        }

        fn destroy(&mut self) -> Result<(), String> {
            let mut result = Ok(());
            if !self.hwnd.is_null() {
                if unsafe { DestroyWindow(self.hwnd) } == FALSE {
                    result = Err(last_error("DestroyWindow"));
                }
                self.hwnd = null_mut();
                drain();
            }
            if self.registered {
                self.registered = false;
                let unregistered = unsafe { UnregisterClassW(self.class.as_ptr(), self.hinstance) };
                if unregistered == FALSE && result.is_ok() {
                    result = Err(last_error("UnregisterClassW"));
                }
            }
            result
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            if let Err(error) = self.destroy() {
                eprintln!("CROW-261 TEARDOWN {error}");
            }
        }
    }

    /// The image on screen, kept so `WM_PAINT` can present it again.
    struct Shown {
        size: (u32, u32),
        rgba: Vec<u8>,
        source: Source,
    }

    impl Shown {
        fn quadrants((width, height): (u32, u32)) -> Self {
            let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
            for y in 0..height {
                for x in 0..width {
                    let quadrant = usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2);
                    rgba.extend(QUADRANTS[quadrant]);
                }
            }
            Self {
                size: (width, height),
                rgba,
                // CPU-generated pixels, not an engine composite.
                source: Source::CpuPreview,
            }
        }

        fn frame(&self) -> Frame<'_> {
            Frame {
                rgba: Cow::Borrowed(&self.rgba),
                source: self.source.clone(),
            }
        }
    }

    fn sketch((width, height): (u32, u32)) -> Result<Drawing, String> {
        let mut d = Drawing::new(width, height)
            .map_err(|e| format!("Drawing::new({width}, {height}): {e:?}"))?;
        let (w, h) = (width as f32, height as f32);
        let m = w.min(h);
        let diagonal = (0..=32).map(|i| {
            let t = i as f32 / 32.;
            (w * (0.1 + 0.8 * t), h * (0.15 + 0.7 * t))
        });
        let wave = (0..=48).map(|i| {
            let t = i as f32 / 48.;
            (
                w * (0.08 + 0.84 * t),
                h * (0.5 + 0.25 * (2. * TAU * t).sin()),
            )
        });
        let ring = (0..=64).map(|i| {
            let a = i as f32 / 64. * TAU;
            (w / 2. + 0.3 * m * a.cos(), h / 2. + 0.3 * m * a.sin())
        });
        let strokes = [
            (0xd62828, 14., diagonal.collect::<Vec<_>>()),
            (0x1d4ed8, 9., wave.collect()),
            (0x15803d, 20., ring.collect()),
        ];
        for (rgb, diameter, points) in strokes {
            d.set_brush(rgb, diameter)
                .map_err(|e| format!("set_brush({rgb:06x}, {diameter}): {e:?}"))?;
            let n = points.len() as f32;
            for (i, &(x, y)) in points.iter().enumerate() {
                let pressure = 0.3 + 0.7 * (PI * (i as f32 + 0.5) / n).sin();
                if i == 0 {
                    d.begin(x, y, pressure);
                } else {
                    d.push(x, y, pressure);
                }
            }
            if !d.end() {
                return Err(format!("The engine rejected stroke {rgb:06x}"));
            }
        }
        Ok(d)
    }

    fn composite(renderer: &mut Renderer, d: &Drawing, what: &str) -> Result<Shown, String> {
        let frame = renderer.render(d);
        let software = match &frame.source {
            Source::Wgpu { software, .. } => *software,
            other => return Err(format!("{what}: expected a wgpu frame, got {other:?}")),
        };
        if software && std::env::var_os("CROSSDRAW_REQUIRE_HARDWARE").is_some_and(|v| v == "1") {
            return Err(format!("{what}: software adapter {:?}", frame.source));
        }
        let (rendered, engine) = (frame.rgba.as_ref(), d.pixels());
        if rendered != engine {
            let differing = rendered.iter().zip(engine).filter(|(a, b)| a != b).count();
            return Err(format!(
                "{what}: frame of {} bytes differs from the engine's {} bytes in {differing} bytes",
                rendered.len(),
                engine.len()
            ));
        }
        Ok(Shown {
            size: (d.width(), d.height()),
            rgba: frame.rgba.into_owned(),
            source: frame.source,
        })
    }

    /// Presents `shown` only into a client area of exactly its size. DX12 would
    /// otherwise stretch it to a client area resized by the user, and Vulkan
    /// would keep rebuilding a swap chain of the stale size.
    fn present(
        window: &Window,
        presenter: &mut Presenter<'_>,
        shown: &Shown,
    ) -> Result<(), String> {
        let (width, height) = window.client_size()?;
        if (width, height) != shown.size {
            return Err(format!(
                "The client area is {width}x{height} but the frame is {}x{}. Do not resize the window during the run",
                shown.size.0, shown.size.1
            ));
        }
        presenter.present(width, height, &shown.frame())
    }

    /// Announces a phase and keeps the window responsive for `HOLD`.
    fn ready(
        phase: &str,
        window: &Window,
        shown: Option<&Shown>,
        repaint: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String> {
        pump()?;
        DIRTY.set(false);
        let (width, height) = window.client_size()?;
        let detail = match shown {
            Some(shown) => format!(
                "frame={}x{} source={:?}",
                shown.size.0, shown.size.1, shown.source
            ),
            None => "frame=none".into(),
        };
        let mut out = std::io::stdout().lock();
        writeln!(
            out,
            "CROW-261 READY phase={phase} hwnd={:#x} client={width}x{height} {detail}",
            window.hwnd as usize
        )
        .and_then(|()| out.flush())
        .map_err(|e| format!("stdout: {e}"))?;
        drop(out);
        let end = Instant::now() + HOLD;
        while Instant::now() < end {
            pump()?;
            if DIRTY.replace(false) {
                repaint()?;
            }
            thread::sleep(Duration::from_millis(15));
        }
        Ok(())
    }

    pub fn run() -> Result<(), String> {
        dpi_aware()?;
        // Declaration order is teardown order in reverse: the surface goes before the window.
        let window = Window::open(FIRST)?;
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        // SAFETY: `presenter` owns the surface and is dropped before `window`.
        let surface = unsafe { instance.create_surface_unsafe(window.target()?) }
            .map_err(|e| format!("create_surface_unsafe: {e}"))?;
        let mut presenter = Presenter::new(&instance, surface)?;

        let shown = Shown::quadrants(FIRST);
        present(&window, &mut presenter, &shown)?;
        ready("quadrants", &window, Some(&shown), &mut || {
            present(&window, &mut presenter, &shown)
        })?;

        let mut renderer = Renderer::new();
        let drawing = sketch(FIRST)?;
        let shown = composite(&mut renderer, &drawing, "Initial drawing")?;
        present(&window, &mut presenter, &shown)?;
        ready("drawing", &window, Some(&shown), &mut || {
            present(&window, &mut presenter, &shown)
        })?;

        window.resize(RESIZED)?;
        let drawing = sketch(RESIZED)?;
        let shown = composite(&mut renderer, &drawing, "Resized drawing")?;
        present(&window, &mut presenter, &shown)?;
        ready("resized", &window, Some(&shown), &mut || {
            present(&window, &mut presenter, &shown)
        })?;

        window.show(SW_MINIMIZE, true)?;
        presenter.suspend();
        renderer.suspend();
        let source = renderer.render(&drawing).source;
        if source != Source::Suspended {
            return Err(format!("Suspended renderer reported {source:?}"));
        }
        ready("suspended", &window, None, &mut || Ok(()))?;

        window.show(SW_RESTORE, false)?;
        window.expect_client(RESIZED, "restore")?;
        presenter.resume()?;
        renderer.resume();
        let shown = composite(&mut renderer, &drawing, "Resumed drawing")?;
        present(&window, &mut presenter, &shown)?;
        ready("resumed", &window, Some(&shown), &mut || {
            present(&window, &mut presenter, &shown)
        })?;

        drop(renderer);
        drop(presenter);
        drop(instance);
        let mut window = window;
        window.destroy()?;
        println!("CROW-261 TEARDOWN ok");
        Ok(())
    }
}
