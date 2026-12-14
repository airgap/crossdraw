//! Wayland presentation smoke test. Opens its own XDG toplevel on the system
//! libwayland-client connection, presents through `crossdraw_gpu::Presenter` and
//! exits. It reads no files and never substitutes CPU pixels for a wgpu frame.
//!
//! Stages, each followed by a `READY` line on stdout and a 2 s pause for an
//! external screenshot:
//! 1. `quadrants` at 640 × 480: red top left, green top right, blue bottom left
//!    and yellow bottom right, split at width / 2 and height / 2.
//! 2. `drawing`: deterministic pressure strokes composited by `Renderer::render`.
//! 3. `resize`: the window is pinned to 960 × 540 and the drawing is rebuilt.
//! 4. `resume`: after `suspend` on both the presenter and renderer, `resume`
//!    reactivates the presenter's device, the renderer opens a new one, and one
//!    more stroke is presented.
//!
//! Sizes are surface-local. Frames are rendered at that size times the integer
//! buffer scale the compositor prefers for the surface, and `set_buffer_scale`
//! tells it so, so one frame pixel covers one output pixel. A scale other than
//! 1 is appended to the `READY` line, whose `size` is then the buffer size.
//!
//! A stage is ready once the compositor answers a `wl_surface.frame` callback
//! attached to the presented commit and no other scale is preferred. `DONE`
//! follows the last pause. Any failure, including a CPU frame source or a scale
//! change during a pause, prints the reason to stderr and exits with 1.

#[cfg(target_os = "linux")]
fn main() {
    if let Err(error) = wayland::run() {
        eprintln!("wayland_surface: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("wayland_surface: requires Linux with a Wayland compositor");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
mod wayland {
    use std::{
        borrow::Cow,
        f32::consts::{PI, TAU},
        ffi::c_void,
        io::{ErrorKind, Write},
        ptr::NonNull,
        thread,
        time::{Duration, Instant},
    };

    use crossdraw_engine::{Blend, Drawing};
    use crossdraw_gpu::{Frame, Presenter, Renderer, Source};
    use raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
    };
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle,
        backend::{ObjectId, WaylandError},
        delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_callback, wl_compositor, wl_output, wl_registry, wl_surface},
    };
    use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

    /// Window sizes in surface-local (logical) units. Buffers are these times the scale.
    const INITIAL: (u32, u32) = (640, 480);
    const RESIZED: (u32, u32) = (960, 540);
    const SCREENSHOT: Duration = Duration::from_secs(2);
    const TIMEOUT: Duration = Duration::from_secs(5);
    const TICK: Duration = Duration::from_millis(10);
    /// Presents per stage before a changing output scale fails the run.
    const SCALE_ATTEMPTS: u32 = 3;
    /// `wl_surface.preferred_buffer_scale` needs version 6.
    const PREFERRED_SCALE_SINCE: u32 = 6;
    /// `wl_surface.set_buffer_scale` needs version 3.
    const BUFFER_SCALE_SINCE: u32 = 3;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const YELLOW: [u8; 4] = [255, 255, 0, 255];

    pub fn run() -> Result<(), String> {
        let mut window = Window::open(INITIAL)?;
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let outcome = window.gpu_surface(&instance).and_then(|surface| {
            let mut presenter = Presenter::new(&instance, surface)?;
            smoke(&mut window, &mut presenter)
            // The presenter, and with it the wgpu surface, drops here.
        });
        // Protocol objects go only after the surface that references them.
        let closed = window.close();
        outcome.and(closed)
    }

    fn smoke(window: &mut Window, presenter: &mut Presenter) -> Result<(), String> {
        stage(window, presenter, 1, "quadrants", |(width, height)| {
            let pattern = Frame {
                rgba: Cow::Owned(quadrants(width, height)),
                // A synthetic CPU frame. No wgpu composition is claimed for it.
                source: Source::CpuPreview,
            };
            Ok((pattern, "source=pattern".into()))
        })?;

        let mut renderer = Renderer::new();
        stage(window, presenter, 2, "drawing", |(width, height)| {
            shown(&mut renderer, &draw(width, height)?, "drawing")
        })?;

        let before = window.size;
        if window.resize(RESIZED)? == before {
            return Err(format!(
                "The compositor kept the window at {}x{} after a request for {}x{}",
                before.0, before.1, RESIZED.0, RESIZED.1
            ));
        }
        stage(window, presenter, 3, "resize", |(width, height)| {
            shown(&mut renderer, &draw(width, height)?, "resize")
        })?;

        presenter.suspend();
        renderer.suspend();
        let (width, height) = window.buffer_size(window.scale)?;
        let idle = renderer.render(&draw(width, height)?).source;
        if idle != Source::Suspended {
            return Err(format!("Suspended renderer reported {idle:?}"));
        }
        // Pings must still be answered while nothing is presented.
        window.pump()?;
        presenter.resume()?;
        renderer.resume();
        stage(window, presenter, 4, "resume", |(width, height)| {
            let mut drawing = draw(width, height)?;
            resume_stroke(&mut drawing)?;
            shown(&mut renderer, &drawing, "resume")
        })?;

        let mut out = std::io::stdout().lock();
        writeln!(out, "DONE")
            .and_then(|()| out.flush())
            .map_err(|e| format!("stdout: {e}"))
    }

    /// Shows the frame that `build` makes for the buffer size in physical
    /// pixels, then holds it for the screenshot. The compositor may only report
    /// the output scale once the surface is mapped, so the stage is rebuilt
    /// until the buffer scale that was presented is the one it prefers.
    fn stage(
        window: &mut Window,
        presenter: &mut Presenter,
        number: u32,
        name: &str,
        mut build: impl FnMut((u32, u32)) -> Result<(Frame<'static>, String), String>,
    ) -> Result<(), String> {
        for _ in 0..SCALE_ATTEMPTS {
            let scale = window.preferred_scale()?;
            let (width, height) = window.buffer_size(scale)?;
            let (frame, detail) = build((width, height))?;
            window.show(number, scale, || presenter.present(width, height, &frame))?;
            window.settle()?;
            if window.preferred_scale()? == scale {
                return window.ready(name, &detail);
            }
        }
        Err(format!(
            "Stage {number}: the output scale changed on each of {SCALE_ATTEMPTS} presents"
        ))
    }

    /// A verified composite that outlives its drawing, with its `READY` detail.
    fn shown(
        renderer: &mut Renderer,
        drawing: &Drawing,
        stage: &str,
    ) -> Result<(Frame<'static>, String), String> {
        let frame = composite(renderer, drawing, stage)?;
        let detail = describe(&frame.source, drawing);
        let frame = Frame {
            rgba: Cow::Owned(frame.rgba.into_owned()),
            source: frame.source,
        };
        Ok((frame, detail))
    }

    /// Rejects CPU sources and any byte that differs from the engine.
    fn composite<'a>(
        renderer: &mut Renderer,
        drawing: &'a Drawing,
        stage: &str,
    ) -> Result<Frame<'a>, String> {
        let frame = renderer.render(drawing);
        if !matches!(frame.source, Source::Wgpu { .. }) {
            return Err(format!(
                "{stage}: wgpu composition is required, got {:?}",
                frame.source
            ));
        }
        let (rendered, engine) = (frame.rgba.as_ref(), drawing.pixels());
        if rendered != engine {
            let differing = if rendered.len() == engine.len() {
                rendered.iter().zip(engine).filter(|(a, b)| a != b).count()
            } else {
                rendered.len().abs_diff(engine.len())
            };
            return Err(format!(
                "{stage}: {differing} bytes differ from the engine ({} vs {} bytes)",
                rendered.len(),
                engine.len()
            ));
        }
        Ok(frame)
    }

    fn describe(source: &Source, drawing: &Drawing) -> String {
        match source {
            Source::Wgpu { adapter, software } => format!(
                "source=wgpu software={software} layers={} adapter={adapter:?}",
                drawing.layer_count()
            ),
            other => format!("source={other:?}"),
        }
    }

    fn quadrants(width: u32, height: u32) -> Vec<u8> {
        let (cx, cy) = (width / 2, height / 2);
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(match (x < cx, y < cy) {
                    (true, true) => &RED,
                    (false, true) => &GREEN,
                    (true, false) => &BLUE,
                    (false, false) => &YELLOW,
                });
            }
        }
        rgba
    }

    fn pressure(t: f32) -> f32 {
        0.2 + 0.8 * (PI * t).sin()
    }

    /// Strokes scale with the page so a resize visibly regenerates every tile.
    fn draw(width: u32, height: u32) -> Result<Drawing, String> {
        let mut d = Drawing::new(width, height)?;
        let (w, h) = (width as f32, height as f32);
        let m = w.min(h);
        stroke(&mut d, 0x1f5fbf, 24., 96, |t| {
            (
                w * (0.08 + 0.84 * t),
                h * (0.5 + 0.3 * (t * TAU * 1.5).sin()),
            )
        })?;
        stroke(&mut d, 0xd0402a, 12., 160, |t| {
            let (angle, radius) = (t * TAU * 3., m * (0.05 + 0.3 * t));
            (
                w * 0.5 + radius * angle.cos(),
                h * 0.5 + radius * angle.sin(),
            )
        })?;
        let band = stroke(&mut d, 0xf2c200, 64., 48, |t| {
            (w * (0.15 + 0.7 * t), h * (0.85 - 0.7 * t))
        })?;
        d.set_layer_style(band, 0.7, Blend::Multiply)?;
        Ok(d)
    }

    /// Distinguishes the recreated frame from the resize screenshot.
    fn resume_stroke(d: &mut Drawing) -> Result<(), String> {
        let (w, h) = (d.width() as f32, d.height() as f32);
        stroke(d, 0x22a34a, 32., 80, |t| {
            (w * (0.1 + 0.8 * t), h * (0.2 + 0.1 * (t * TAU * 2.).cos()))
        })?;
        Ok(())
    }

    /// Commits one pressure stroke of `samples + 1` events and returns its layer.
    fn stroke(
        d: &mut Drawing,
        rgb: u32,
        diameter: f32,
        samples: u32,
        at: impl Fn(f32) -> (f32, f32),
    ) -> Result<usize, String> {
        d.set_brush(rgb, diameter)?;
        for i in 0..=samples {
            let t = i as f32 / samples as f32;
            let (x, y) = at(t);
            if i == 0 {
                d.begin(x, y, pressure(t));
            } else {
                d.push(x, y, pressure(t));
            }
        }
        if !d.end() {
            return Err(format!("The engine rejected the {diameter} px stroke"));
        }
        Ok(d.layer_count() - 1)
    }

    #[derive(Default)]
    struct State {
        /// Count of acknowledged `xdg_surface.configure` events.
        configured: u32,
        /// Latest toplevel size. Zero lets the client choose.
        suggested: (i32, i32),
        /// Stage whose frame callback completed.
        shown: Option<u32>,
        closed: bool,
        /// Latest `wl_surface.preferred_buffer_scale`, for surfaces of version 6 or later.
        preferred: Option<i32>,
        /// Bound outputs with their latest `wl_output.scale`, for older surfaces.
        outputs: Vec<(ObjectId, i32)>,
        /// Outputs the surface is on.
        entered: Vec<ObjectId>,
    }

    struct Window {
        conn: Connection,
        queue: EventQueue<State>,
        state: State,
        wm_base: xdg_wm_base::XdgWmBase,
        surface: wl_surface::WlSurface,
        xdg: xdg_surface::XdgSurface,
        toplevel: xdg_toplevel::XdgToplevel,
        outputs: Vec<wl_output::WlOutput>,
        /// Surface-local size from the latest toplevel configure.
        size: (u32, u32),
        /// Buffer scale set on the surface.
        scale: u32,
    }

    impl Window {
        fn open(size: (u32, u32)) -> Result<Self, String> {
            let conn = Connection::connect_to_env()
                .map_err(|e| format!("Connect to the Wayland compositor: {e}"))?;
            let (globals, queue) = registry_queue_init::<State>(&conn)
                .map_err(|e| format!("Wayland registry: {e}"))?;
            let qh = queue.handle();
            let compositor: wl_compositor::WlCompositor = globals
                .bind(&qh, 1..=PREFERRED_SCALE_SINCE, ())
                .map_err(|e| format!("wl_compositor: {e}"))?;
            let wm_base: xdg_wm_base::XdgWmBase = globals
                .bind(&qh, 1..=1, ())
                .map_err(|e| format!("xdg_wm_base: {e}"))?;
            let mut state = State::default();
            // Without preferred_buffer_scale, the scale comes from the outputs
            // the surface enters. Outputs added later are not tracked.
            let outputs: Vec<wl_output::WlOutput> = if compositor.version() < PREFERRED_SCALE_SINCE
            {
                let name = wl_output::WlOutput::interface().name;
                globals
                    .contents()
                    .clone_list()
                    .into_iter()
                    // `wl_output.scale` needs version 2.
                    .filter(|g| g.interface == name && g.version >= 2)
                    .map(|g| globals.registry().bind(g.name, g.version.min(3), &qh, ()))
                    .collect()
            } else {
                Vec::new()
            };
            state.outputs = outputs.iter().map(|o| (o.id(), 1)).collect();
            let surface = compositor.create_surface(&qh, ());
            let xdg = wm_base.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg.get_toplevel(&qh, ());
            toplevel.set_title("CrossDraw Wayland presentation smoke test".into());
            toplevel.set_app_id("crossdraw-wayland-surface".into());
            pin(&toplevel, size);
            // The initial commit carries no buffer and asks for a configure.
            surface.commit();
            let mut window = Self {
                conn,
                queue,
                state,
                wm_base,
                surface,
                xdg,
                toplevel,
                outputs,
                size,
                // A new surface has buffer scale 1.
                scale: 1,
            };
            window.wait_until("the first xdg_surface.configure", |s| s.configured > 0)?;
            window.size = window.state.size_for(size)?;
            Ok(window)
        }

        fn gpu_surface(&self, instance: &wgpu::Instance) -> Result<wgpu::Surface<'static>, String> {
            let display = NonNull::new(self.conn.backend().display_ptr().cast::<c_void>())
                .ok_or("libwayland-client returned no wl_display")?;
            let surface = NonNull::new(self.surface.id().as_ptr().cast::<c_void>())
                .ok_or("The wl_surface was already destroyed")?;
            let target = wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                    display,
                ))),
                raw_window_handle: RawWindowHandle::Wayland(WaylandWindowHandle::new(surface)),
            };
            // SAFETY: Both pointers belong to this window's live libwayland
            // connection. `run` drops the Presenter, which owns the returned
            // surface, before `close` destroys the wl_surface and the
            // Connection disconnects.
            unsafe { instance.create_surface_unsafe(target) }
                .map_err(|e| format!("Create the wgpu surface: {e}"))
        }

        /// Pins the toplevel to `requested`, unless the compositor dictates a size.
        fn resize(&mut self, requested: (u32, u32)) -> Result<(u32, u32), String> {
            pin(&self.toplevel, requested);
            self.surface.commit();
            self.queue
                .roundtrip(&mut self.state)
                .map_err(|e| format!("Wayland roundtrip: {e}"))?;
            self.check_open()?;
            self.size = self.state.size_for(requested)?;
            Ok(self.size)
        }

        /// The integer buffer scale that maps one buffer pixel to one pixel of
        /// the output the surface is on. 1 until the compositor says otherwise.
        fn preferred_scale(&self) -> Result<u32, String> {
            let version = self.surface.version();
            let factor = if version >= PREFERRED_SCALE_SINCE {
                self.state.preferred.unwrap_or(1)
            } else {
                // Outputs of different scales: the largest keeps full detail.
                self.state
                    .outputs
                    .iter()
                    .filter(|(id, _)| self.state.entered.contains(id))
                    .map(|&(_, scale)| scale)
                    .max()
                    .unwrap_or(1)
            };
            let scale = u32::try_from(factor)
                .ok()
                .filter(|&scale| scale > 0)
                .ok_or_else(|| format!("The compositor reported buffer scale {factor}"))?;
            if scale > 1 && version < BUFFER_SCALE_SINCE {
                return Err(format!(
                    "wl_surface version {version} cannot set buffer scale {scale}, so the compositor would resample every frame"
                ));
            }
            Ok(scale)
        }

        /// Buffer size in physical pixels for the window at `scale`.
        fn buffer_size(&self, scale: u32) -> Result<(u32, u32), String> {
            let (width, height) = self.size;
            match (width.checked_mul(scale), height.checked_mul(scale)) {
                (Some(w), Some(h)) => Ok((w, h)),
                _ => Err(format!("{width}x{height} at scale {scale} overflows")),
            }
        }

        /// Sets the buffer scale of the commit that `present` makes. `present`
        /// must commit the surface. The stage is shown once the compositor
        /// completes the frame callback attached to that commit.
        fn show(
            &mut self,
            stage: u32,
            scale: u32,
            present: impl FnOnce() -> Result<(), String>,
        ) -> Result<(), String> {
            if scale != self.scale {
                // Double-buffered, so it applies with the buffer of the same size.
                self.surface.set_buffer_scale(scale as i32);
                self.scale = scale;
            }
            self.state.shown = None;
            let _callback = self.surface.frame(&self.queue.handle(), stage);
            present().map_err(|e| format!("Present stage {stage}: {e}"))?;
            self.wait_until(&format!("the stage {stage} frame callback"), |s| {
                s.shown == Some(stage)
            })
        }

        /// Receives every event the compositor sent before now, such as the
        /// output scale of a newly mapped surface.
        fn settle(&mut self) -> Result<(), String> {
            self.queue
                .roundtrip(&mut self.state)
                .map_err(|e| format!("Wayland roundtrip: {e}"))?;
            self.check_open()
        }

        fn ready(&mut self, stage: &str, detail: &str) -> Result<(), String> {
            let (width, height) = self.buffer_size(self.scale)?;
            // Scale 1 keeps the line it always had.
            let scale = match self.scale {
                1 => String::new(),
                scale => format!(" scale={scale}"),
            };
            let mut out = std::io::stdout().lock();
            writeln!(
                out,
                "READY stage={stage} size={width}x{height}{scale} {detail}"
            )
            .and_then(|()| out.flush())
            .map_err(|e| format!("stdout: {e}"))?;
            drop(out);
            let until = Instant::now() + SCREENSHOT;
            while Instant::now() < until {
                self.pump()?;
                thread::sleep(TICK);
            }
            // A screenshot taken after a scale change shows resampled pixels.
            let now = self.preferred_scale()?;
            if now != self.scale {
                return Err(format!(
                    "The output scale changed from {} to {now} while stage {stage} was held",
                    self.scale
                ));
            }
            Ok(())
        }

        fn wait_until(&mut self, what: &str, done: impl Fn(&State) -> bool) -> Result<(), String> {
            let until = Instant::now() + TIMEOUT;
            loop {
                self.pump()?;
                if done(&self.state) {
                    return Ok(());
                }
                if Instant::now() >= until {
                    return Err(format!("No {what} within {} s", TIMEOUT.as_secs()));
                }
                thread::sleep(TICK);
            }
        }

        /// Dispatches whatever has arrived without blocking.
        fn pump(&mut self) -> Result<(), String> {
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(|e| format!("Wayland dispatch: {e}"))?;
            match self.queue.flush() {
                Err(WaylandError::Io(e)) if e.kind() != ErrorKind::WouldBlock => {
                    return Err(format!("Wayland flush: {e}"));
                }
                Err(WaylandError::Protocol(e)) => return Err(format!("Wayland flush: {e}")),
                _ => {}
            }
            if let Some(guard) = self.queue.prepare_read() {
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(e) => return Err(format!("Wayland read: {e}")),
                }
            }
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(|e| format!("Wayland dispatch: {e}"))?;
            self.check_open()
        }

        fn check_open(&self) -> Result<(), String> {
            if self.state.closed {
                return Err(
                    "The compositor closed the window before the smoke test finished".into(),
                );
            }
            Ok(())
        }

        fn close(self) -> Result<(), String> {
            self.toplevel.destroy();
            self.xdg.destroy();
            self.surface.destroy();
            for output in self.outputs {
                // `release` needs version 3. Older outputs live until disconnect.
                if output.version() >= 3 {
                    output.release();
                }
            }
            self.wm_base.destroy();
            self.conn
                .flush()
                .map_err(|e| format!("Wayland flush on close: {e}"))
        }
    }

    fn pin(toplevel: &xdg_toplevel::XdgToplevel, (width, height): (u32, u32)) {
        let (width, height) = (width as i32, height as i32);
        toplevel.set_min_size(width, height);
        toplevel.set_max_size(width, height);
    }

    impl State {
        fn size_for(&self, requested: (u32, u32)) -> Result<(u32, u32), String> {
            match self.suggested {
                (0, 0) => Ok(requested),
                (w, h) if w > 0 && h > 0 => Ok((w as u32, h as u32)),
                (w, h) => Err(format!(
                    "The compositor configured an unusable {w}x{h} size"
                )),
            }
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    delegate_noop!(State: ignore wl_compositor::WlCompositor);

    impl Dispatch<wl_surface::WlSurface, ()> for State {
        fn event(
            state: &mut Self,
            _: &wl_surface::WlSurface,
            event: wl_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_surface::Event::PreferredBufferScale { factor } => {
                    state.preferred = Some(factor);
                }
                wl_surface::Event::Enter { output } => {
                    if !state.entered.contains(&output.id()) {
                        state.entered.push(output.id());
                    }
                }
                wl_surface::Event::Leave { output } => {
                    state.entered.retain(|id| *id != output.id());
                }
                _ => {}
            }
        }
    }

    impl Dispatch<wl_output::WlOutput, ()> for State {
        fn event(
            state: &mut Self,
            output: &wl_output::WlOutput,
            event: wl_output::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_output::Event::Scale { factor } = event {
                let id = output.id();
                if let Some(entry) = state.outputs.iter_mut().find(|(o, _)| *o == id) {
                    entry.1 = factor;
                }
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, u32> for State {
        fn event(
            state: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            stage: &u32,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { .. } = event {
                state.shown = Some(*stage);
            }
        }
    }

    impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
        fn event(
            _: &mut Self,
            wm_base: &xdg_wm_base::XdgWmBase,
            event: xdg_wm_base::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm_base.pong(serial);
            }
        }
    }

    impl Dispatch<xdg_surface::XdgSurface, ()> for State {
        fn event(
            state: &mut Self,
            xdg: &xdg_surface::XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                xdg.ack_configure(serial);
                state.configured += 1;
            }
        }
    }

    impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
        fn event(
            state: &mut Self,
            _: &xdg_toplevel::XdgToplevel,
            event: xdg_toplevel::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                xdg_toplevel::Event::Configure { width, height, .. } => {
                    state.suggested = (width, height);
                }
                xdg_toplevel::Event::Close => state.closed = true,
                _ => {}
            }
        }
    }
}
