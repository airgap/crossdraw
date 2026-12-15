#[macro_use]
mod locale;

mod accessible;
mod adjustments;
mod brush_tip;
mod clipboard;
mod curves;
mod formats;
mod frames;
mod geometry;
mod lasso;
mod layer_copy;
mod layers;
mod lettering;
mod mask;
mod mixer;
mod point_drag;
mod preferences;
mod raster;
mod smart;
mod tablet;
mod transform;
mod viewport;
mod wet_mix;
mod workspace;

use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
};

use crossdraw_engine::{Drawing, Recovery};
use gravitas_ui::{
    app::{App, WindowOptions},
    element::{Element, IntoElement, Prop},
    event::{Event, Key, KeyEvent, MouseButton, NamedKey},
    geometry::{Color, Point, Rect, Size},
    paint::PaintCx,
    portal::{FileChooser, FileFilter, OpenOptions, PortalError, SaveOptions},
    reactive::{Signal, signal},
    widget::{EventCx, Widget},
    widgets::{button, canvas as swatch, column, dynamic, label, row, slider, text_field, toggle},
};
use tiny_skia::PixmapRef;
use wayland_client::Connection;

// The usable area of a decorated 1280 × 800 desktop at 2× scale.
const MIN_WINDOW: Size = Size { w: 624., h: 352. };

#[derive(Clone, Copy, Debug, PartialEq)]
enum Input {
    Middle,
    Pinch,
    Pointer,
    Pen(u32),
    Eraser(u32),
}

#[derive(Clone, Copy, PartialEq)]
enum Discard {
    Open,
    Requested,
    Close,
}

#[derive(Clone, Copy, PartialEq)]
enum FileAction {
    Open,
    OpenLettering,
    SaveLettering,
    OpenLayers,
    SaveLayers,
    SavePanel,
    OpenMask,
    SaveMask,
    OpenCurve,
    SaveCurve,
    SplitCurve,
    OpenSmart,
    OpenLinked,
    ReplacePng,
    SaveSmart,
    Write(Format),
}

use accessible::{Spoken, SpokenField};
use formats::Format;
use raster::Tool;

const APP_ID: &str = "app.crossdraw.inkpreview";
const APP_NAME: &str = "Crossdraw Ink Preview";

fn state_dir() -> Result<PathBuf, String> {
    let root = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|home| home.join(".local/state"))
        })
        .ok_or(tr!(
            "Set XDG_STATE_HOME or HOME to an absolute path for recovery"
        ))?;
    Ok(root.join(APP_ID))
}

fn parse_color(text: &str) -> Option<u32> {
    let hex = text.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

struct Editor {
    drawing: RefCell<Drawing>,
    recovery: RefCell<Recovery>,
    layers: layers::Layers,
    lettering: Signal<Option<Rc<lettering::Session>>>,
    mask: Signal<Option<Rc<mask::Session>>>,
    curve: Signal<Option<Rc<curves::Session>>>,
    smart: Signal<Option<Rc<smart::Session>>>,
    layer_copy: Signal<Option<Rc<layer_copy::Session>>>,
    clipboard: clipboard::Images,
    preferences: preferences::Preferences,
    geometry: geometry::Geometry,
    lasso: lasso::Lasso,
    viewport: viewport::Viewport,
    workspace: workspace::Workspace,
    tools: Signal<Option<transform::Mode>>,
    frame_duration: Signal<String>,
    adjustments: adjustments::Settings,
    requested: Signal<Option<PathBuf>>,
    color: Signal<String>,
    diameter: Signal<f64>,
    // Live vector ink smoothing, 0–90%. Session only: never saved or recovered.
    smoothing: Signal<f64>,
    owner: Cell<Option<Input>>,
    point_drag: Signal<Option<point_drag::Drag>>,
    focus_paper: Signal<bool>,
    paper: Cell<Rect>,
    origin: Cell<Point>,
    revision: Signal<u64>,
    message: Signal<String>,
    dirty: Cell<bool>,
    busy: Signal<bool>,
    eraser: Signal<bool>,
    paint: raster::Paint,
    discard: Signal<Option<Discard>>,
}

impl Editor {
    fn launch(dir: &Path, requested: Option<&Path>) -> Result<Rc<Self>, String> {
        let location = |error: String| {
            translated!(
                "{error} Recovery folder is {}",
                "{error} La carpeta de recuperación es {}",
                dir.display()
            )
        };
        let recovery = Recovery::open(dir).map_err(&location)?;
        if let Some(drawing) = recovery.restore().map_err(location)? {
            let editor = Self::new(drawing, recovery, dir);
            editor.dirty.set(true);
            editor.requested.set(requested.map(Path::to_path_buf));
            editor.message.set(if requested.is_some() {
                tr!("Recovered unsaved work. Save or discard it before opening the requested drawing.")
                    .into()
            } else {
                tr!("Recovered unsaved work. Save a copy to keep it.").into()
            });
            match editor.viewport.restore(&editor.drawing.borrow()) {
                Ok(Some(layers)) => editor.layers.open.set(layers),
                Ok(None) => {}
                Err(error) => editor.message.update(|s| {
                    translated!(
                        "{s} · View reset · {error}",
                        "{s} · Vista restablecida · {error}"
                    )
                }),
            }
            return Ok(editor);
        }
        let drawing = match requested {
            Some(path) => open(path)?,
            None => Drawing::new(1024, 768)?,
        };
        Ok(Self::new(drawing, recovery, dir))
    }

    fn new(drawing: Drawing, recovery: Recovery, dir: &Path) -> Rc<Self> {
        let message = format!("{} × {}", drawing.width(), drawing.height());
        let (rgb, diameter) = drawing.brush();
        Rc::new(Self {
            layers: layers::Layers::new(&drawing),
            lettering: signal(None),
            mask: signal(None),
            curve: signal(None),
            smart: signal(None),
            layer_copy: signal(None),
            clipboard: clipboard::Images::default(),
            preferences: preferences::Preferences::new(dir),
            geometry: geometry::Geometry::new(),
            lasso: lasso::Lasso::new(),
            viewport: viewport::Viewport::new(dir),
            workspace: workspace::Workspace::new(dir),
            tools: signal(None),
            frame_duration: signal("100".into()),
            adjustments: adjustments::Settings::new(),
            drawing: RefCell::new(drawing),
            recovery: RefCell::new(recovery),
            requested: signal(None),
            color: signal(format!("#{rgb:06x}")),
            diameter: signal(f64::from(diameter)),
            smoothing: signal(0.),
            owner: Cell::new(None),
            point_drag: signal(None),
            focus_paper: signal(false),
            paper: Cell::default(),
            origin: Cell::default(),
            revision: signal(0),
            message: signal(message),
            dirty: Cell::new(false),
            busy: signal(false),
            eraser: signal(false),
            paint: raster::Paint::new(),
            discard: signal(None),
        })
    }

    fn notice(&self, text: &str) {
        self.message.set(if self.dirty.get() {
            translated!("Unsaved edits · {text}", "Cambios sin guardar · {text}")
        } else {
            text.into()
        });
    }

    fn refresh(&self) {
        self.discard.set(None);
        self.revision.update(|n| n + 1);
    }

    fn editing_copy(&self) -> bool {
        self.lettering.peek().is_some()
            || self.mask.peek().is_some()
            || self.curve.peek().is_some()
            || self.smart.peek().is_some()
            || self.layer_copy.peek().is_some()
    }

    fn sample(&self, source: Input, p: Point, pressure: f32, start: bool) {
        self.sample_tilt(source, p, pressure, Point::default(), start);
    }

    fn sample_tilt(&self, source: Input, p: Point, pressure: f32, tilt: Point, start: bool) {
        if let Some(s) = self.curve.peek() {
            if !self.busy.peek() && pressure > 0. {
                s.sample(source, p, start);
            }
            return;
        }
        if self.busy.peek() || self.editing_copy() || pressure <= 0.0 {
            return;
        }
        if matches!(self.tools.peek(), Some(transform::Mode::Point(_))) {
            self.drag_point(source, p, start);
            return;
        }
        if self.tools.peek() == Some(transform::Mode::Hand) {
            if start && self.viewport.contains(p) {
                self.begin_pan(source, p);
            } else if self.owner.get() == Some(source) {
                self.pan(p);
            }
            return;
        }
        if !self.viewport.contains(p) {
            self.finish(source, false);
            return;
        }
        if self.tools.peek() == Some(transform::Mode::Lasso) {
            if start && self.owner.get().is_none() {
                self.lasso_point(p);
            }
            return;
        }
        if matches!(
            self.tools.peek(),
            Some(transform::Mode::Shape | transform::Mode::Area)
        ) {
            self.drag_corners(source, p, start);
            return;
        }
        let rect = self.paper.get();
        let erase = self.eraser.peek() || matches!(source, Input::Eraser(_));
        if start {
            if self.owner.get().is_some() || !rect.contains(p) {
                return;
            }
            if self.tools.peek().is_some() {
                return;
            }
            self.paint.hover.set(None);
            let tool = self.paint.tool.peek();
            let custom = tool == Tool::Brush && self.paint.dynamics.peek().is_some();
            if !erase
                && (custom
                    || matches!(
                        tool,
                        Tool::Fill
                            | Tool::FillVisible
                            | Tool::Smudge
                            | Tool::WebSmudge
                            | Tool::Mixer
                    ))
            {
                let d = self.drawing.borrow();
                if !self.layers.index(&d).is_some_and(|i| d.is_raster(i)) {
                    self.notice(if custom {
                        tr!("Select a paint layer or press V for vector ink")
                    } else {
                        tr!("Select a visible paint layer or press B for the brush")
                    });
                    return;
                }
            }
            let rgb = if erase || matches!(tool, Tool::Smudge | Tool::WebSmudge) {
                self.drawing.borrow().brush().0
            } else if let Some(rgb) = parse_color(&self.color.peek()) {
                rgb
            } else {
                self.message
                    .set(tr!("Enter a six-digit ink color such as #1b273d").into());
                return;
            };
            if let Err(error) = self
                .drawing
                .borrow_mut()
                .set_brush(rgb, self.diameter.peek().round() as f32)
            {
                self.message.set(error);
                return;
            }
            if self.discard.peek().is_some() {
                self.message.set(tr!("Unsaved edits").into());
            }
            self.owner.set(Some(source));
            if source != Input::Pointer {
                self.focus_paper.set(true);
            }
        } else if self.owner.get() != Some(source) {
            return;
        }
        if !rect.contains(p) {
            self.finish(source, false);
            return;
        }
        let mut d = self.drawing.borrow_mut();
        let x = ((p.x - rect.x) * d.width() as f32 / rect.w).clamp(0., (d.width() - 1) as f32);
        let y = ((p.y - rect.y) * d.height() as f32 / rect.h).clamp(0., (d.height() - 1) as f32);
        if start {
            let tool = self.paint.tool.peek();
            if tool != Tool::Vector
                && let Some(i) = self.layers.index(&d)
                && d.is_raster(i)
            {
                let opts = self.paint.options(erase);
                if matches!(tool, Tool::Fill | Tool::FillVisible) && !erase {
                    self.owner.set(None);
                    drop(d);
                    let flood = crossdraw_engine::FloodOptions {
                        tolerance: self.paint.tolerance.peek(),
                        gap: self.paint.gap.peek(),
                        expand: self.paint.expand.peek(),
                    };
                    self.transform(|drawing, index| {
                        let (x, y) = (x as u32, y as u32);
                        let visible = tool == Tool::FillVisible;
                        let revision = drawing.revision();
                        // Preserve the original white-paper sampling for an exact visible fill.
                        if flood != crossdraw_engine::FloodOptions::default() {
                            drawing.fill_region(index, x, y, visible, flood, opts)?;
                        } else if visible {
                            drawing.fill_visible(index, x, y, opts)?;
                        } else {
                            drawing.fill_raster(index, x, y, opts)?;
                        }
                        if drawing.revision() == revision {
                            return Err(tr!("Fill left the pixels unchanged").into());
                        }
                        Ok(())
                    });
                    return;
                }
                let result = if tool == Tool::Smudge && !erase {
                    d.begin_smudge(i, x, y, pressure, opts)
                } else if tool == Tool::WebSmudge && !erase {
                    d.begin_web_smudge(i, x, y, opts, 0.25)
                } else if tool == Tool::Mixer && !erase {
                    d.begin_mixer(i, x, y, opts.alpha_lock, self.paint.mixer.peek())
                } else if tool == Tool::Brush
                    && !erase
                    && let Some(dynamics) = self.paint.dynamics.peek()
                {
                    d.begin_preset(i, [x, y, pressure, tilt.x, tilt.y], opts, dynamics)
                } else {
                    d.begin_raster(i, x, y, pressure, opts)
                };
                if let Err(error) = result {
                    self.owner.set(None);
                    self.message.set(error);
                    return;
                }
            } else if erase {
                d.begin_erase(x, y);
            } else {
                let smoothing = self.smoothing.peek().round().clamp(0., 90.) as u8;
                d.begin_smoothed(x, y, pressure, smoothing);
            }
        } else {
            d.push_pen(x, y, pressure, tilt.x, tilt.y);
        }
        drop(d);
        self.refresh();
    }

    fn finish(&self, source: Input, cancel: bool) {
        if let Some(s) = self.curve.peek() {
            s.finish(source, cancel);
            return;
        }
        if self.owner.get() != Some(source) {
            return;
        }
        self.owner.set(None);
        if let Some(drag) = self.point_drag.peek() {
            self.point_drag.set(None);
            if !cancel {
                self.release_point(drag);
            }
            return;
        }
        if source == Input::Pinch || self.viewport.panning() {
            if source == Input::Pinch {
                self.viewport.finish_pinch(cancel);
            } else {
                self.viewport.finish(cancel);
            }
            self.sync_view();
            if !cancel {
                self.remember_view();
            }
            self.refresh();
            return;
        }
        if self
            .geometry
            .finish(cancel, self.tools.peek() == Some(transform::Mode::Area))
        {
            self.refresh();
            return;
        }
        if cancel {
            self.drawing.borrow_mut().cancel();
        } else {
            let mut drawing = self.drawing.borrow_mut();
            let before = drawing.revision();
            let count = drawing.layer_count();
            let selected = self.layers.selected_id(&drawing);
            if !drawing.end() {
                self.message
                    .set(tr!("Drawing limit reached. Stroke discarded.").into());
            } else if drawing.revision() != before {
                let keep = if drawing.layer_count() > count {
                    None
                } else {
                    selected
                };
                drop(drawing);
                self.checkpoint(keep);
            }
        }
        self.refresh();
    }

    fn cancel(&self) {
        if let Some(s) = self.curve.peek() {
            s.cancel();
            self.paint.hover.set(None);
            return;
        }
        if let Some(source) = self.owner.get() {
            self.finish(source, true)
        }
    }

    fn history(&self, redo: bool) {
        if self.busy.peek() {
            return;
        }
        if self.owner.get().is_some() {
            if !redo {
                self.cancel();
            }
            return;
        }
        let selected = self.layers.selected_id(&self.drawing.borrow());
        let changed = if redo {
            self.drawing.borrow_mut().redo()
        } else {
            self.drawing.borrow_mut().undo()
        };
        if changed {
            let selected = if matches!(
                self.tools.peek(),
                Some(transform::Mode::Area | transform::Mode::Lasso)
            ) {
                self.geometry
                    .restore(&self.drawing.borrow(), redo, &self.lasso)
                    .or(selected)
            } else {
                selected
            };
            self.persist(selected);
            self.refresh();
        }
    }

    fn checkpoint(&self, selected: Option<String>) {
        self.record_other_edit();
        self.persist(selected);
    }

    fn persist(&self, selected: Option<String>) {
        // A signal update can immediately re-read the drawing through the mounted list.
        let drawing = self.drawing.borrow();
        if matches!(
            self.tools.peek(),
            Some(transform::Mode::Frames(Some(_)) | transform::Mode::RemoveFrames(_))
        ) || (drawing.frame_count() == 0
            && self.tools.peek() == Some(transform::Mode::FrameSettings))
        {
            self.tools.set(Some(transform::Mode::Frames(None)));
        }
        self.layers.sync(&drawing, selected);
        if drawing.layer_count() == 0
            && !matches!(
                self.tools.peek(),
                Some(
                    transform::Mode::Frames(_)
                        | transform::Mode::FrameSettings
                        | transform::Mode::Preferences
                        | transform::Mode::Shape
                )
            )
        {
            self.tools.set(None);
        }
        self.dirty.set(true);
        let status = match self.recovery.borrow_mut().checkpoint(&drawing) {
            Ok(()) => {
                self.message.set(tr!("Unsaved edits").into());
                self.remember_view();
                return;
            }
            Err(e) => translated!(
                "Recovery failed. Save a copy now — {e}",
                "Falló la recuperación. Guarda una copia ahora — {e}"
            ),
        };
        self.message.set(status);
    }

    fn close(&self, button: bool) -> bool {
        if self.lettering.peek().is_some() {
            self.leave_lettering(false);
            return false;
        }
        if self.layer_copy.peek().is_some() {
            self.leave_layers(false);
            return false;
        }
        if self.mask.peek().is_some() {
            self.leave_mask(false);
            return false;
        }
        if self.curve.peek().is_some() {
            self.leave_curve(false);
            return false;
        }
        if self.smart.peek().is_some() {
            self.leave_smart(false);
            return false;
        }
        if !self.may_discard(Discard::Close, button) {
            return false;
        }
        if self.dirty.get()
            && let Err(error) = self.recovery.borrow_mut().clear()
        {
            self.message.set(translated!(
                "Could not discard recovery — {error}",
                "No se pudo descartar la recuperación — {error}"
            ));
            return false;
        }
        true
    }

    fn may_discard(&self, intent: Discard, button: bool) -> bool {
        if self.busy.peek() {
            self.message.set(
                if self.clipboard.reading() {
                    tr!("Wait for the clipboard or press Escape to cancel")
                } else {
                    tr!("Finish the file dialog first")
                }
                .into(),
            );
            return false;
        }
        if self.owner.get().is_some() {
            self.message
                .set(tr!("Finish the stroke or press Escape first").into());
            return false;
        }
        if !self.dirty.get() || (button && self.discard.peek() == Some(intent)) {
            return true;
        }
        let confirm = match intent {
            Discard::Close => tr!("Discard & Close"),
            Discard::Open => tr!("Discard & Open…"),
            Discard::Requested => tr!("Discard & Load"),
        };
        self.message.set(translated!(
            "Choose Save Copy or {confirm}. Esc cancels.",
            "Elige Guardar copia o {confirm}. Esc cancela."
        ));
        self.discard.set(Some(intent));
        false
    }

    fn choose(&self, action: FileAction, button: bool, show: &dyn Fn(FileAction)) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        if self.lettering.peek().is_some() != (action == FileAction::SaveLettering)
            || self.mask.peek().is_some() != (action == FileAction::SaveMask)
            || self.layer_copy.peek().is_some()
                != matches!(action, FileAction::SaveLayers | FileAction::SavePanel)
            || self.smart.peek().is_some()
                != matches!(action, FileAction::ReplacePng | FileAction::SaveSmart)
            || self
                .smart
                .peek()
                .is_some_and(|s| action == FileAction::SaveSmart && !s.modified())
            || self.curve.peek().is_some()
                != matches!(action, FileAction::SaveCurve | FileAction::SplitCurve)
            || self.curve.peek().is_some_and(|s| !s.can_write(action))
            || self.layer_copy.peek().is_some_and(|s| !s.can_save(action))
        {
            return;
        }
        if action == FileAction::Open && !self.may_discard(Discard::Open, button) {
            return;
        }
        self.discard.set(None);
        self.busy.set(true);
        show(action);
    }

    fn chosen(&self, action: FileAction, result: Result<Option<PathBuf>, PortalError>) {
        self.busy.set(false);
        let verb = match action {
            FileAction::Open => tr!("Open"),
            FileAction::OpenLettering => tr!("Open lettering"),
            FileAction::SaveLettering => tr!("Save lettering"),
            FileAction::OpenLayers => tr!("Open layers"),
            FileAction::SaveLayers => tr!("Save layers"),
            FileAction::SavePanel => tr!("Save panel"),
            FileAction::OpenMask => tr!("Open masks"),
            FileAction::OpenCurve => tr!("Open curves"),
            FileAction::SaveCurve | FileAction::SplitCurve => tr!("Save curve"),
            FileAction::OpenLinked => tr!("Open linked images"),
            FileAction::OpenSmart => tr!("Open embedded images"),
            FileAction::ReplacePng => tr!("Replace PNG"),
            FileAction::SaveSmart => tr!("Save images"),
            FileAction::SaveMask => tr!("Save mask"),
            FileAction::Write(Format::Crow) => tr!("Save"),
            FileAction::Write(_) => tr!("Export"),
        };
        let result = result.map_err(|e| e.to_string()).and_then(|path| {
            let Some(path) = path else {
                return Ok(translated!("{verb} cancelled", "{verb}: cancelado"));
            };
            let message = match action {
                FileAction::OpenLettering => return self.start_lettering(&path),
                FileAction::SaveLettering => return self.save_lettering(&path),
                FileAction::OpenLayers => return self.start_layers(&path),
                FileAction::SaveLayers | FileAction::SavePanel => {
                    return self.save_layers(&path, action);
                }
                FileAction::OpenMask => return self.start_mask(&path),
                FileAction::OpenCurve => return self.start_curve(&path),
                FileAction::SaveCurve | FileAction::SplitCurve => {
                    return self.save_curve(&path, action);
                }
                FileAction::OpenSmart | FileAction::OpenLinked => {
                    return self.start_smart(&path, action == FileAction::OpenLinked);
                }
                FileAction::ReplacePng => return self.replace_png(&path),
                FileAction::SaveSmart => return self.save_smart(&path),
                FileAction::SaveMask => return self.save_mask(&path),
                FileAction::Open => {
                    let drawing = open(&path)?;
                    let message = translated!(
                        "Opened {} × {}",
                        "Abierto {} × {}",
                        drawing.width(),
                        drawing.height()
                    );
                    if self.dirty.get() {
                        self.recovery.borrow_mut().clear()?;
                    }
                    let (rgb, diameter) = drawing.brush();
                    self.color.set(format!("#{rgb:06x}"));
                    self.diameter.set(f64::from(diameter));
                    self.tools.set(None);
                    self.paint.tool.set(Tool::Brush);
                    self.paint.dynamics.set(None);
                    self.paint
                        .mixer
                        .set(crossdraw_engine::MixerBrush::default());
                    self.drawing.replace(drawing);
                    self.layers.sync(&self.drawing.borrow(), None);
                    self.requested.set(None);
                    // Ignore contact until paint has computed bounds for the new page.
                    self.viewport.reset();
                    self.paper.set(Rect::default());
                    self.refresh();
                    message
                }
                FileAction::Write(format) => {
                    let path = if path.extension().is_none_or(|ext| ext.is_empty()) {
                        path.with_extension(format.extension())
                    } else {
                        path
                    };
                    write_copy(&path, &self.drawing.borrow(), format)?;
                    if format != Format::Crow {
                        return Ok(translated!("{} exported", "{} exportado", format.label()));
                    }
                    self.recovery.borrow_mut().clear().map_err(|e| {
                        translated!(
                            "Copy verified, but recovery cleanup failed — {e}",
                            "Copia verificada, pero falló la limpieza de recuperación — {e}"
                        )
                    })?;
                    tr!("Copy saved and verified").into()
                }
            };
            self.dirty.set(false);
            Ok(message)
        });
        let status =
            result.unwrap_or_else(|e| translated!("{verb} failed — {e}", "{verb} falló — {e}"));
        self.message
            .set(if self.dirty.get() && !self.editing_copy() {
                translated!("Unsaved edits · {status}", "Cambios sin guardar · {status}")
            } else {
                status
            });
    }
}

struct Paper(Rc<Editor>, Signal<bool>);

impl Widget for Paper {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::Canvas
    }
    fn focusable(&self) -> bool {
        true
    }
    fn access(&self, node: &mut accesskit::Node) {
        node.set_label(tr!("Drawing"))
    }
    fn paint(&mut self, cx: &mut PaintCx<'_>) {
        self.0.revision.get();
        let d = self.0.drawing.borrow();
        let Size { w, h } = cx.size();
        let bounds = self.0.viewport.bounds(&d, Size { w, h });
        let ph = bounds.h;
        self.0.paper.set(bounds);
        cx.fill_rect(Rect { x: 0., y: 0., w, h }, cx.skin().colors.background);
        if ph > 0. {
            let tool = self.0.tools.get();
            let shown;
            let rgba = match tool {
                Some(transform::Mode::Frames(Some(ref frame))) => {
                    shown = frame.frame.get();
                    &shown.pixels[..]
                }
                _ => d.pixels(),
            };
            let pixels =
                PixmapRef::from_bytes(rgba, d.width(), d.height()).expect("engine RGBA dimensions");
            cx.push_clip(Rect { x: 0., y: 0., w, h });
            cx.draw_pixmap(pixels, bounds);
            if matches!(tool, Some(transform::Mode::Shape | transform::Mode::Area)) {
                self.0
                    .geometry
                    .marker(cx, &d, bounds, tool == Some(transform::Mode::Shape));
            } else if tool == Some(transform::Mode::Lasso) {
                self.0.lasso.marker(cx, &d, bounds);
            } else {
                self.0.marker(cx, &d, bounds);
            }
            self.0.hover_ring(cx, bounds, ph / d.height() as f32);
            cx.pop_clip();
        }
    }
    fn paint_over(&mut self, cx: &mut PaintCx<'_>) {
        // Moving between the canvas and the layer scroller otherwise paints no frame
        // for Gravitas to publish the new focus to assistive technology.
        let Paper(editor, focused) = self;
        if editor.layers.open.get() && focused.get() {
            let Size { w, h } = cx.size();
            cx.stroke_rounded_rect(
                Rect {
                    x: 1.,
                    y: 1.,
                    w: w - 2.,
                    h: h - 2.,
                },
                0.,
                2.,
                cx.skin().colors.accent,
            );
        }
    }
    fn geometry_changed(&mut self, rectangle: Option<Rect>) {
        // Tablet coordinates are surface-relative even before the next pointer event.
        if let Some(position) = rectangle {
            self.0.origin.set(Point {
                x: position.x,
                y: position.y,
            });
        }
    }
    fn event(&mut self, cx: &mut EventCx<'_>, event: &Event) {
        match *event {
            Event::FocusIn => {
                self.1.set(true);
                self.0.clipboard.handle.get_or_init(|| cx.clipboard());
            }
            Event::PinchBegin { pos, fingers: 2 } => {
                if self.0.begin_pinch(pos) {
                    cx.request_focus();
                }
            }
            Event::PinchUpdate { delta, scale, .. } if self.0.owner.get() == Some(Input::Pinch) => {
                self.0.pinch(delta, scale)
            }
            Event::PinchEnd { cancelled } => self.0.finish(Input::Pinch, cancelled),
            Event::Scroll { pos, delta, .. } if delta.y != 0. => self
                .0
                .zoom(2f32.powf((-delta.y / 120.).clamp(-4., 4.)), Some(pos)),
            Event::PointerButton {
                pos,
                button: MouseButton::Middle,
                pressed: true,
            } => {
                if self.0.begin_pan(Input::Middle, pos) {
                    cx.capture_pointer();
                    cx.request_focus();
                }
            }
            Event::PointerButton {
                pos,
                button: MouseButton::Middle,
                pressed: false,
            } => {
                if self.0.owner.get() == Some(Input::Middle) {
                    self.0.pan(pos);
                    self.0.finish(Input::Middle, false);
                }
                if self.0.owner.get().is_none() {
                    cx.release_pointer();
                }
            }
            Event::PointerMove { pos } if self.0.owner.get() == Some(Input::Middle) => {
                self.0.pan(pos)
            }
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: true,
            } => {
                self.0.sample(Input::Pointer, pos, 0.5, true);
                if self.0.tools.peek() == Some(transform::Mode::Lasso) {
                    cx.request_focus();
                } else if self.0.owner.get() == Some(Input::Pointer) {
                    cx.request_focus();
                    cx.capture_pointer();
                }
            }
            Event::PointerMove { pos } if self.0.owner.get().is_none() => {
                self.0.paint.hover.set(Some(raster::Hover {
                    source: Input::Pointer,
                    at: pos,
                    tilt: Point::default(),
                }))
            }
            Event::PointerMove { pos } => self.0.sample(Input::Pointer, pos, 0.5, false),
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: false,
            } if self.0.owner.get() != Some(Input::Middle) => {
                self.0.sample(Input::Pointer, pos, 0.5, false);
                self.0.finish(Input::Pointer, false);
                cx.release_pointer();
            }
            Event::PointerLeave => {
                if self
                    .0
                    .paint
                    .hover
                    .peek()
                    .is_some_and(|h| h.source == Input::Pointer)
                {
                    self.0.paint.hover.set(None);
                }
                self.0.finish(Input::Pointer, true);
                self.0.finish(Input::Middle, true);
                self.0.finish(Input::Pinch, true);
                cx.release_pointer();
            }
            Event::FocusOut => {
                self.1.set(false);
                self.0.paint.hover.set(None);
                self.0.focus_paper.set(false);
                self.0.cancel();
                cx.release_pointer();
            }
            _ => {}
        }
    }
}

struct Shortcuts {
    editor: Rc<Editor>,
    choose: Rc<dyn Fn(FileAction)>,
}

impl Widget for Shortcuts {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::GenericContainer
    }
    fn key_capture(&mut self, e: &KeyEvent, focus: accesskit::Role) -> bool {
        if !e.pressed {
            return false;
        }
        let m = e.modifiers;
        if let Some(session) = self.editor.curve.peek() {
            return session.key(self, e, focus);
        }
        if let Some(session) = self.editor.layer_copy.peek() {
            if self.editor.busy.peek() || m.alt || m.logo {
                return false;
            }
            match e.key {
                Key::Named(NamedKey::Escape) if !e.repeat => self.editor.leave_layers(false),
                Key::Char('z' | 'Z' | 'y' | 'Y')
                    if m.ctrl && focus != accesskit::Role::TextInput =>
                {
                    session.history(m.shift || matches!(e.key, Key::Char('y' | 'Y')))
                }
                Key::Char('s' | 'S') if m.ctrl && !e.repeat => {
                    if session.pending() {
                        self.editor
                            .message
                            .set(tr!("Finish or reset the opacity input before saving").into());
                    } else if !session.can_save(FileAction::SaveLayers) {
                        self.editor
                            .message
                            .set(tr!("Apply a layer change before saving").into());
                    } else {
                        self.editor
                            .choose(FileAction::SaveLayers, false, &*self.choose)
                    }
                }
                _ => return false,
            }
            return true;
        }
        if let Some(session) = self.editor.smart.peek() {
            if self.editor.busy.peek() || m.alt || m.logo {
                return false;
            }
            match e.key {
                Key::Named(NamedKey::Escape) if !e.repeat => self.editor.leave_smart(false),
                Key::Named(NamedKey::PageDown | NamedKey::PageUp) if !m.ctrl => {
                    session.step(e.key == Key::Named(NamedKey::PageDown));
                }
                Key::Char('z' | 'Z' | 'y' | 'Y') if m.ctrl => {
                    session.history(m.shift || matches!(e.key, Key::Char('y' | 'Y')));
                }
                Key::Char('s' | 'S') if m.ctrl && !e.repeat => {
                    if session.modified() {
                        self.editor
                            .choose(FileAction::SaveSmart, false, &*self.choose)
                    } else {
                        self.editor
                            .message
                            .set(tr!("No image changes to save.").into());
                    }
                }
                Key::Char('o' | 'O') if m.ctrl && !e.repeat => {
                    self.editor
                        .choose(FileAction::ReplacePng, false, &*self.choose)
                }
                _ => return false,
            }
            return true;
        }
        if let Some(session) = self.editor.mask.peek() {
            if self.editor.busy.peek() || m.alt || m.logo {
                return false;
            }
            match e.key {
                Key::Named(NamedKey::Escape) if !e.repeat => self.editor.leave_mask(false),
                Key::Char('z' | 'Z' | 'y' | 'Y') if m.ctrl => {
                    session.history(m.shift || matches!(e.key, Key::Char('y' | 'Y')));
                }
                Key::Char('s' | 'S') if m.ctrl && !e.repeat && session.modified() => self
                    .editor
                    .choose(FileAction::SaveMask, false, &*self.choose),
                _ => return false,
            }
            return true;
        }
        if let Some(session) = self.editor.lettering.peek() {
            if self.editor.busy.peek() || m.alt || m.logo {
                return false;
            }
            let field = focus == accesskit::Role::MultilineTextInput;
            let controls = field
                && !e.repeat
                && (e.key == Key::Named(NamedKey::Escape)
                    || (e.key == Key::Named(NamedKey::Tab) && m.ctrl));
            session.focus_back.set(controls);
            if controls {
                return true;
            }
            match e.key {
                Key::Named(NamedKey::Escape) if !e.repeat => self.editor.leave_lettering(false),
                Key::Char('z' | 'Z' | 'y' | 'Y') if m.ctrl && !field => {
                    if m.shift || matches!(e.key, Key::Char('y' | 'Y')) {
                        session.doc.redo();
                    } else {
                        session.doc.undo();
                    }
                }
                Key::Char('s' | 'S') if m.ctrl && !e.repeat && session.doc.modified().peek() => {
                    self.editor
                        .choose(FileAction::SaveLettering, false, &*self.choose)
                }
                _ => return false,
            }
            return true;
        }
        if e.key == Key::Named(NamedKey::Escape) {
            if self.editor.cancel_clipboard() {
                return true;
            }
            let cancelled = self.editor.owner.get().is_some();
            self.editor.cancel();
            if self.editor.discard.peek().is_some() {
                self.editor.discard.set(None);
                self.editor.message.set(tr!("Unsaved edits").into());
                return true;
            }
            if !cancelled
                && !self.editor.busy.peek()
                && self.editor.tools.peek() == Some(transform::Mode::Mixer)
            {
                self.editor.tools.set(Some(transform::Mode::Adjustments));
                self.editor.focus_paper.set(true);
                return true;
            }
            if !cancelled
                && !self.editor.busy.peek()
                && matches!(
                    self.editor.tools.peek(),
                    Some(transform::Mode::RemoveFrames(_) | transform::Mode::FrameSettings)
                )
            {
                self.editor.tools.set(Some(transform::Mode::Frames(None)));
                self.editor.focus_paper.set(true);
                return true;
            }
            if !cancelled
                && !self.editor.busy.peek()
                && matches!(
                    self.editor.tools.peek(),
                    Some(
                        transform::Mode::Frames(Some(_))
                            | transform::Mode::Workspace
                            | transform::Mode::Rename
                            | transform::Mode::WetMix
                            | transform::Mode::BrushTip
                            | transform::Mode::Hand
                    )
                )
            {
                self.editor.tools.set(None);
                self.editor.focus_paper.set(true);
                return true;
            }
            if !cancelled
                && !self.editor.busy.peek()
                && self.editor.tools.peek() == Some(transform::Mode::Lasso)
            {
                self.editor.tools.set(None);
                self.editor.focus_paper.set(true);
                return true;
            }
            return cancelled;
        }
        if self.editor.busy.peek()
            || m.alt
            || m.logo
            || (focus == accesskit::Role::TextInput
                && (!m.ctrl || matches!(e.key, Key::Char('z' | 'Z' | 'y' | 'Y'))))
        {
            return false;
        }
        if m.ctrl
            && let Key::Char(c) = e.key
            && let Some(redo) = self.editor.preferences.history(c, m.shift)
        {
            if focus == accesskit::Role::TextInput {
                return false;
            }
            self.editor.history(redo);
            return true;
        }
        if !m.ctrl {
            match e.key {
                Key::Char('h' | 'H') if !m.shift && !e.repeat => self.editor.toggle_hand(),
                Key::Named(
                    key @ (NamedKey::Left | NamedKey::Right | NamedKey::Up | NamedKey::Down),
                ) if focus == accesskit::Role::Canvas
                    && self.editor.tools.peek() == Some(transform::Mode::Hand) =>
                {
                    self.editor.pan_key(key)
                }
                Key::Char('l' | 'L') if m.shift && !e.repeat => self.editor.start_lasso(),
                Key::Named(NamedKey::Backspace)
                    if focus == accesskit::Role::Canvas
                        && self.editor.tools.peek() == Some(transform::Mode::Lasso) =>
                {
                    self.editor.undo_vertex()
                }
                Key::Char('l' | 'L') if !e.repeat => self.editor.toggle_layers(),
                Key::Char('p' | 'P') if !e.repeat => self.editor.set_paint_tool(Tool::Brush),
                Key::Char('g' | 'G') if !e.repeat => self.editor.set_paint_tool(Tool::Fill),
                Key::Char('w' | 'W') if !e.repeat => self.editor.set_paint_tool(Tool::Mixer),
                Key::Char('m' | 'M') if m.shift && !e.repeat => {
                    self.editor.set_paint_tool(Tool::WebSmudge)
                }
                Key::Char('m' | 'M') if !e.repeat => self.editor.set_paint_tool(Tool::Smudge),
                Key::Char('v' | 'V') if !e.repeat => self.editor.set_paint_tool(Tool::Vector),
                Key::Char('e' | 'E') => self.editor.eraser.set(true),
                Key::Char('b' | 'B') if self.editor.owner.get().is_none() => {
                    self.editor.eraser.set(false);
                    if self.editor.paint.tool.peek() != Tool::Vector {
                        self.editor.paint.tool.set(Tool::Brush);
                    }
                }
                Key::Char('[' | ']') => {
                    let step = if e.key == Key::Char('[') { -1. } else { 1. };
                    self.editor
                        .diameter
                        .update(|v| (v.round() + step).clamp(1., 64.));
                }
                _ => return false,
            }
            return true;
        }
        match e.key {
            Key::Char('x' | 'X')
                if !m.shift
                    && !e.repeat
                    && focus != accesskit::Role::TextInput
                    && self.editor.tools.peek() == Some(transform::Mode::Lasso) =>
            {
                self.editor.cut_lasso()
            }
            Key::Char('c' | 'C' | 'v' | 'V')
                if !m.shift && !e.repeat && focus != accesskit::Role::TextInput =>
            {
                if matches!(e.key, Key::Char('c' | 'C')) {
                    self.editor.copy_png();
                } else {
                    self.editor.paste_png();
                }
            }
            Key::Char('0' | ')' | '1' | '!') if m.shift && focus != accesskit::Role::TextInput => {
                self.editor.zoom_selection()
            }
            Key::Char(c @ ('=' | '+' | '-' | '0')) if focus != accesskit::Role::TextInput => {
                self.editor.zoom(
                    match c {
                        '0' => 0.,
                        '-' => 0.8,
                        _ => 1.25,
                    },
                    None,
                )
            }
            Key::Char('n' | 'N') if m.shift && !e.repeat => self.editor.add_paint(),
            Key::Char('z' | 'Z') => self.editor.history(m.shift),
            Key::Char('y' | 'Y') => self.editor.history(true),
            Key::Char('p' | 'P' | 'v' | 'V')
                if m.shift && !e.repeat && focus != accesskit::Role::TextInput =>
            {
                let format = if matches!(e.key, Key::Char('p' | 'P')) {
                    Format::Png
                } else {
                    Format::Svg
                };
                self.editor
                    .choose(FileAction::Write(format), false, &*self.choose);
            }
            Key::Char('s' | 'S') if !e.repeat => {
                self.editor
                    .choose(FileAction::Write(Format::Crow), false, &*self.choose)
            }
            Key::Char('o' | 'O') if !e.repeat => {
                self.editor.choose(FileAction::Open, false, &*self.choose)
            }
            _ => return false,
        }
        true
    }
}

fn toolbar_style(s: &mut taffy::Style) {
    s.gap = taffy::Size::length(8.);
    s.padding = taffy::Rect::length(8.);
    s.align_items = taffy::AlignItems::CENTER;
    s.flex_shrink = 0.;
}

fn history_button(editor: &Rc<Editor>, redo: bool) -> Element {
    let inspect = editor.clone();
    let action = editor.clone();
    button(if redo { tr!("Redo") } else { tr!("Undo") })
        .disabled(Prop::compute(move || {
            inspect.revision.get();
            let d = inspect.drawing.borrow();
            inspect.busy.get() || if redo { !d.can_redo() } else { !d.can_undo() }
        }))
        .on_click(move || action.history(redo))
        .into_element()
}

// Tracked. Mirrors the choice between raster and vector ink when a stroke begins.
fn vector_ink(editor: &Editor) -> bool {
    editor.layers.changed.get();
    let tool = editor.paint.tool.get();
    let d = editor.drawing.borrow();
    tool == Tool::Vector || !editor.layers.index(&d).is_some_and(|i| d.is_raster(i))
}

fn smoothing_control(editor: &Rc<Editor>) -> Element {
    // Rebuild only when the answer changes so keyboard focus survives each stroke.
    let vector = {
        let editor = editor.clone();
        gravitas_ui::reactive::derived(move || vector_ink(&editor))
    };
    let editor = editor.clone();
    dynamic(move || {
        if !vector.get() {
            return vec![];
        }
        vec![
            row((
                label(tr!("Smooth")).small(),
                slider(
                    tr!("Vector ink smoothing"),
                    editor.smoothing.clone(),
                    0.0..=90.0,
                )
                .step(1.)
                .reset_to(0.)
                .value_text(|v| format!("{}%", v.round() as u32))
                .into_element()
                .style(|s| {
                    s.size.width = taffy::Dimension::length(56.);
                    s.min_size.width = taffy::LengthPercentageAuto::length(28.);
                })
                .tooltip(tr!(
                    "Steady new vector ink strokes while drawing. 0% draws unsmoothed. Not saved."
                )),
            ))
            .style(|s| {
                s.align_items = taffy::AlignItems::CENTER;
                s.gap = taffy::Size::length(3.);
                s.padding.left = taffy::LengthPercentage::length(3.);
            }),
        ]
    })
}

fn brush_controls(editor: &Rc<Editor>) -> Element {
    let color = editor.color.clone();
    let diameter = editor.diameter.clone();
    row((
        SpokenField(text_field(editor.color.clone()).label(tr!("Ink hex color")))
            .into_element()
            .style(|s| s.size.width = taffy::Dimension::length(88.)),
        swatch(tr!("Ink color preview"), move |cx| {
            let Some(rgb) = parse_color(&color.get()) else {
                return;
            };
            let [_, r, g, b] = rgb.to_be_bytes();
            cx.fill_circle(
                Point { x: 12., y: 12. },
                11.,
                Color::from_rgba8(r, g, b, 255),
            );
        })
        .style(|s| {
            s.size = taffy::Size::length(24.);
            s.flex_shrink = 0.;
        }),
        slider(tr!("Brush diameter"), editor.diameter.clone(), 1.0..=64.0)
            .step(1.)
            .reset_to(12.)
            .value_text(|v| format!("{} px", v.round() as u32))
            .into_element()
            .style(|s| {
                s.size.width = taffy::Dimension::length(76.);
                s.min_size.width = taffy::LengthPercentageAuto::length(46.);
            }),
        // Grouped so the hidden control adds no gap on paint layers.
        row((
            label(Prop::compute(move || {
                format!("{} px", diameter.get().round() as u32)
            }))
            .small()
            .into_element()
            .style(|s| s.size.width = taffy::Dimension::length(40.)),
            smoothing_control(editor),
        ))
        .style(|s| s.align_items = taffy::AlignItems::CENTER),
        label(tr!("Eraser")),
        toggle(tr!("Erase whole strokes"), editor.eraser.clone())
            .into_element()
            .tooltip(tr!(
                "Erase pixels on a paint layer or whole strokes in vector mode (E)"
            )),
        history_button(editor, false),
        history_button(editor, true),
    ))
    .style(toolbar_style)
    .style(|s| {
        s.gap.width = taffy::LengthPercentage::percent(4. / 1024.);
    })
}

fn view(editor: Rc<Editor>, choose: Rc<dyn Fn(FileAction)>, quit: impl Fn() + 'static) -> Element {
    let quit = Rc::new(quit);
    let content = dynamic({
        let editor = editor.clone();
        let choose = choose.clone();
        move || {
            let lettering = editor.lettering.get();
            let mask = editor.mask.get();
            let curve = editor.curve.get();
            let smart = editor.smart.get();
            let layers = editor.layer_copy.get();
            // Each view owns its shortcuts, focus and native input fields.
            vec![gravitas_ui::reactive::untrack(|| {
                if let Some(session) = curve {
                    return curves::panel(editor.clone(), session, choose.clone());
                }
                if let Some(session) = smart {
                    return smart::panel(editor.clone(), session, choose.clone());
                }
                match (lettering, mask, layers) {
                    (Some(session), _, _) => {
                        lettering::panel(editor.clone(), session, choose.clone())
                    }
                    (_, Some(session), _) => mask::panel(editor.clone(), session, choose.clone()),
                    (_, _, Some(session)) => {
                        layer_copy::panel(editor.clone(), session, choose.clone())
                    }
                    _ => drawing_view(editor.clone(), choose.clone(), quit.clone()),
                }
            })]
        }
    })
    .style(|s| {
        s.flex_grow = 1.;
        s.min_size = taffy::Size::length(0.);
    });
    Element::new(Shortcuts { editor, choose }).children((content,))
}

fn drawing_view(editor: Rc<Editor>, choose: Rc<dyn Fn(FileAction)>, quit: Rc<dyn Fn()>) -> Element {
    let disabled = || {
        let state = editor.clone();
        Prop::compute(move || {
            state.revision.get();
            state.busy.get() || state.owner.get().is_some()
        })
    };
    let file_button = |action| {
        let state = editor.clone();
        let choose = choose.clone();
        move || state.choose(action, true, &*choose)
    };
    let closing = editor.clone();
    let opening = editor.discard.clone();
    let discard = editor.discard.clone();
    use gravitas_ui::widgets::{MenuItem, menu};
    let open = signal(false);
    let trigger = open.clone();
    let rename = editor.clone();
    let duplicate = editor.clone();
    let docking = editor.clone();
    let presets = editor.tools.clone();
    let shapes = editor.clone();
    let area = editor.clone();
    let lasso = editor.clone();
    let brush = {
        let editor = editor.clone();
        let tools = editor.tools.clone();
        let area = gravitas_ui::reactive::derived(move || {
            matches!(
                tools.get(),
                Some(
                    transform::Mode::Area
                        | transform::Mode::Lasso
                        | transform::Mode::Hand
                        | transform::Mode::Mixer
                        | transform::Mode::WetMix
                        | transform::Mode::BrushTip
                )
            )
        });
        dynamic(move || {
            if area.get() {
                vec![]
            } else {
                // Layer and tool changes update the row in place instead of rebuilding it.
                vec![gravitas_ui::reactive::untrack(|| brush_controls(&editor))]
            }
        })
    };
    let requested = editor.clone();
    let add = editor.clone();
    let copy = editor.clone();
    let paste = editor.clone();
    let frames = editor.tools.clone();
    let effects = editor.tools.clone();
    let layers = editor.clone();
    let expanded = editor.layers.open.clone();
    let copies = signal(false);
    let open_copies = copies.clone();
    let hand = editor.clone();
    let toolbar = row((
        button(Prop::compute(move || {
            if opening.get() == Some(Discard::Open) {
                tr!("Discard & Open…")
            } else {
                tr!("Open…")
            }
            .to_owned()
        }))
        .disabled(disabled())
        .on_click(file_button(FileAction::Open)),
        button(tr!("Save Copy…"))
            .disabled(disabled())
            .on_click(file_button(FileAction::Write(Format::Crow))),
        formats::exports(editor.clone(), choose.clone(), disabled()),
        transform::trigger(editor.clone()),
        button(tr!("+ Paint"))
            .disabled(disabled())
            .on_click(move || add.add_paint()),
        button(Prop::compute(move || {
            if discard.get() == Some(Discard::Close) {
                tr!("Discard & Close").to_owned()
            } else {
                tr!("Close").to_owned()
            }
        }))
        .disabled(disabled())
        .on_click(move || {
            if closing.close(true) {
                quit()
            }
        }),
        button(Prop::compute(move || {
            if expanded.get() {
                tr!("Hide Layers")
            } else {
                tr!("Layers")
            }
            .to_owned()
        }))
        .disabled(disabled())
        .on_click(move || layers.toggle_layers())
        .into_element()
        .tooltip(tr!("Show or hide layers (L)")),
        button(tr!("Copy PNG"))
            .disabled(disabled())
            .on_click(move || copy.copy_png())
            .into_element()
            .tooltip(tr!("Copy visible artwork with transparency (Ctrl+C)")),
        button(tr!("Paste"))
            .disabled(disabled())
            .on_click(move || paste.paste_png())
            .into_element()
            .tooltip(tr!("Paste a PNG as a new paint layer (Ctrl+V)")),
        row((
            button("FX")
                .disabled({
                    let state = editor.clone();
                    Prop::compute(move || {
                        state.revision.get();
                        state.busy.get()
                            || state.owner.get().is_some()
                            || state.drawing.borrow().layer_count() == 0
                    })
                })
                .on_click(move || effects.set(Some(transform::Mode::Adjustments)))
                .into_element()
                .tooltip(tr!("Adjust colors on the selected layer")),
            button(tr!("Frames"))
                .disabled(disabled())
                .on_click(move || frames.set(Some(transform::Mode::Frames(None)))),
        ))
        .style(|s| s.gap = taffy::Size::length(8.)),
        row((
            column((
                button(tr!("Tools"))
                    .disabled(disabled())
                    .on_click(move || trigger.set(true)),
                menu(
                    open,
                    vec![
                        MenuItem::new(tr!("Presets & shortcuts"), move || {
                            presets.set(Some(transform::Mode::Preferences))
                        }),
                        MenuItem::new(tr!("Shapes"), move || {
                            shapes.geometry_mode(transform::Mode::Shape)
                        }),
                        MenuItem::new(tr!("Select area"), move || {
                            if area.drawing.borrow().layer_count() == 0 {
                                area.notice(tr!("Select a layer first"));
                                return;
                            }
                            area.geometry_mode(transform::Mode::Area);
                        }),
                        MenuItem::new(tr!("Rename layer"), move || {
                            if rename.drawing.borrow().layer_count() == 0 {
                                rename.notice(tr!("Select a layer first"));
                                return;
                            }
                            rename.tools.set(Some(transform::Mode::Rename));
                        }),
                        MenuItem::new(tr!("Duplicate layer"), move || {
                            duplicate.insert_layer(|d| {
                                d.duplicate_layer(
                                    duplicate.layers.index(d).ok_or(tr!("Select a layer"))?,
                                )
                            })
                        }),
                        MenuItem::new(tr!("Polygon lasso"), move || lasso.start_lasso()),
                        MenuItem::new(tr!("Hand and zoom (H)"), move || hand.toggle_hand()),
                        MenuItem::new(tr!("Workspace"), move || docking.open_workspace()),
                    ],
                ),
            )),
            column((
                button(tr!("Edit copy"))
                    .disabled(disabled())
                    .on_click(move || open_copies.set(true)),
                menu(
                    copies,
                    vec![
                        MenuItem::new(
                            tr!("Edit lettering in copy…"),
                            file_button(FileAction::OpenLettering),
                        ),
                        MenuItem::new(tr!("Edit mask in copy…"), file_button(FileAction::OpenMask)),
                        MenuItem::new(
                            tr!("Edit layers in copy…"),
                            file_button(FileAction::OpenLayers),
                        ),
                        MenuItem::new(
                            tr!("Replace embedded PNGs…"),
                            file_button(FileAction::OpenSmart),
                        ),
                        MenuItem::new(
                            tr!("Edit curve in copy…"),
                            file_button(FileAction::OpenCurve),
                        ),
                        MenuItem::new(
                            tr!("Refresh linked PNGs…"),
                            file_button(FileAction::OpenLinked),
                        ),
                    ],
                ),
            )),
        ))
        .style(|s| s.gap = taffy::Size::length(8.)),
        dynamic(move || {
            let Some(path) = requested.requested.get() else {
                return vec![];
            };
            let title = path.display().to_string();
            let discard = requested.discard.clone();
            let editor = requested.clone();
            vec![
                button(Prop::compute(move || {
                    if discard.get() == Some(Discard::Requested) {
                        tr!("Discard & Load").to_owned()
                    } else {
                        tr!("Open requested").to_owned()
                    }
                }))
                .disabled(requested.busy.clone())
                .on_click(move || {
                    if editor.may_discard(Discard::Requested, true) {
                        editor.discard.set(None);
                        editor.chosen(FileAction::Open, Ok(Some(path.clone())));
                    }
                })
                .into_element()
                .tooltip(title),
            ]
        }),
    ))
    .style(toolbar_style)
    .style(|s| {
        s.flex_wrap = taffy::FlexWrap::Wrap;
        s.gap = taffy::Size::length(5.);
    });
    let status_message = editor.message.clone();
    let tools = editor.tools.clone();
    let viewport = editor.viewport.current.clone();
    let active_frame = editor.clone();
    let status = label(Prop::compute(move || {
        let mut message = status_message.get();
        let mode = tools.get();
        if matches!(mode, Some(transform::Mode::Frames(Some(_)))) {
            message = translated!("{message} · Frame preview · Esc returns to active artwork · Still exports use active artwork", "{message} · Vista previa de cuadro · Esc vuelve a la obra activa · Las exportaciones fijas usan la obra activa");
        } else {
            message = format!("{}{}", active_frame.frame_status(), message);
        }
        let zoom = viewport.get().zoom;
        if mode == Some(transform::Mode::Hand) {
            let percent = zoom * 100.;
            return translated!("{percent:.2}% · Drag or use arrow keys to pan · Esc returns to drawing · {message}", "{percent:.2}% · Arrastra o usa las flechas para desplazar · Esc vuelve al dibujo · {message}");
        }
        if zoom > 1. {
            message = translated!("{zoom:.2}× · Middle drag pans · Ctrl+0 fits · {message}", "{zoom:.2}× · Arrastrar con botón central desplaza · Ctrl+0 ajusta · {message}");
        }
        if matches!(mode, Some(transform::Mode::Frames(Some(_)) | transform::Mode::RemoveFrames(_))) {
            message
        } else if mode == Some(transform::Mode::Frames(None)) {
            translated!("{message} · Preview uses captured visibility and opacity · Editing uses the original layers", "{message} · La vista previa usa la visibilidad y opacidad capturadas · La edición usa las capas originales")
        } else if mode == Some(transform::Mode::Lasso) {
            translated!("{message} · Click corners · Backspace removes the last · Ctrl+C copies · Ctrl+X cuts · Esc exits", "{message} · Haz clic en las esquinas · Retroceso quita la última · Ctrl+C copia · Ctrl+X corta · Esc sale")
        } else if mode == Some(transform::Mode::Area) {
            translated!("{message} · Drag a box on visible paint · Move keeps the box fixed · Rotate keeps its top-left corner", "{message} · Arrastra un recuadro sobre la pintura visible · Mover mantiene fijo el recuadro · Girar mantiene su esquina superior izquierda")
        } else if matches!(mode, Some(transform::Mode::Point(_))) {
            translated!("{message} · Drag an ink point to move it · Esc cancels the drag", "{message} · Arrastra un punto para moverlo · Esc cancela el arrastre")
        } else if mode == Some(transform::Mode::Shape) {
            translated!("{message} · Drag a box then choose a shape to add an ink layer", "{message} · Arrastra un recuadro y elige una forma para añadir una capa de tinta")
        } else if mode.is_some() {
            translated!("{message} · Choose Done to resume drawing", "{message} · Elige Listo para seguir dibujando")
        } else {
            message
        }
    }))
    .small()
    .single_line(true)
    .live(accesskit::Live::Polite);
    // Window decorations can change the surface-relative origin at focus time.
    let paper = Element::new(Paper(editor.clone(), signal(false)))
        .autofocus()
        .focus_when(editor.focus_paper.clone())
        .style(|s| s.flex_grow = 1.);
    let layout = editor.workspace.layout.clone();
    let panels = row((paper, layers::panel(editor.clone()))).style(move |s| {
        s.flex_grow = 1.;
        s.min_size = taffy::Size::length(0.);
        if layout.get().layers_left {
            s.flex_direction = taffy::FlexDirection::RowReverse;
        }
    });
    let layout = editor.workspace.layout.clone();
    let workspace = row((panels, workspace::rail(editor.clone()))).style(move |s| {
        s.flex_grow = 1.;
        s.min_size = taffy::Size::length(0.);
        if layout.get().rail == workspace::Rail::Left {
            s.flex_direction = taffy::FlexDirection::RowReverse;
        }
    });
    let raster = raster::controls(editor.clone());
    let transforms = transform::controls(editor.clone(), choose.clone());
    let layout = editor.workspace.layout.clone();
    let bars = column((raster, transforms, brush, toolbar)).style(|s| s.flex_shrink = 0.);
    let body = column((workspace, bars)).style(move |s| {
        s.flex_grow = 1.;
        s.min_size = taffy::Size::length(0.);
        if layout.get().tools_top {
            s.flex_direction = taffy::FlexDirection::ColumnReverse;
        }
    });
    column((body, Spoken(status)))
        .style(|s| {
            s.flex_grow = 1.;
            s.min_size = taffy::Size::length(0.);
        })
        .into_element()
}

fn write_copy(path: &Path, d: &Drawing, format: Format) -> Result<(), String> {
    let bytes = match format {
        Format::Crow => d.encode()?,
        Format::Png => d.png()?,
        Format::Svg => d.svg()?,
        Format::TransparentPng => d.transparent_png()?,
        Format::Psd => d.encode_psd()?,
        Format::Pdf => d.pdf()?,
        Format::TimelinePdf => d.animation_pdf()?,
        Format::Jpeg => d.jpeg()?,
        Format::Gif => d.gif()?,
        Format::AnimatedGif => d.animated_gif()?,
        Format::AnimatedPng => d.animated_png()?,
        Format::WebP => d.webp()?,
        Format::Tiff => d.tiff()?,
    };
    publish_copy(path, &bytes, |staged| {
        // Publish only a complete, reopenable drawing. Never unlink a path another writer could own.
        if format == Format::Crow {
            let saved = open(staged)?;
            if !saved.matches_project(d) {
                return Err(tr!("Reopened copy did not match the drawing").into());
            }
        }
        if format == Format::Psd {
            let saved = open(staged)?;
            if saved.width() != d.width()
                || saved.height() != d.height()
                || saved.layer_count() != d.layer_count()
                || (0..d.layer_count()).any(|i| {
                    saved.layer_name(i) != d.layer_name(i)
                        || saved.layer_visible(i) != d.layer_visible(i)
                        || saved.layer_blend(i) != d.layer_blend(i)
                        || saved.layer_opacity(i)
                            != d.layer_opacity(i).map(|a| (a * 255.).round() / 255.)
                        || saved.layer_pixels(i) != d.layer_pixels(i)
                })
            {
                return Err(tr!("Reopened PSD did not match the exported layers").into());
            }
        }
        Ok(())
    })
}

fn save_project_copy(
    path: &Path,
    export: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("crow"))
    {
        return Err(tr!("Choose a new filename ending in .crow").into());
    }
    let bytes = export()?;
    publish_copy(path, &bytes, |temp| {
        if read_project(temp)? != bytes {
            return Err(tr!("Project copy failed verification").into());
        }
        Ok(())
    })
}

fn publish_copy(
    path: &Path,
    bytes: &[u8],
    verify: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let parent = path.parent().ok_or(tr!("Missing destination folder"))?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    verify(file.path())?;
    file.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            tr!("File already exists. Choose a new filename.").to_owned()
        } else {
            e.error.to_string()
        }
    })?;
    let mut saved = regular_file(path)?;
    let mut block = [0; 8192];
    for part in bytes.chunks(block.len()) {
        saved
            .read_exact(&mut block[..part.len()])
            .map_err(|e| e.to_string())?;
        if &block[..part.len()] != part {
            return Err(tr!("Saved copy differs from the encoded project").into());
        }
    }
    if saved.read(&mut block).map_err(|e| e.to_string())? != 0 {
        return Err(tr!("Saved copy differs from the encoded project").into());
    }
    // A successful project save can retire the only recovery copy.
    File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(|error| error.to_string())
}

fn regular_file(path: &Path) -> Result<File, String> {
    // Opening a named pipe must not block the UI before the type check.
    let source = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| e.to_string())?;
    let metadata = source.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err(tr!("Select a regular file").into());
    }
    Ok(source)
}

fn read_project(path: &Path) -> Result<Vec<u8>, String> {
    let source = regular_file(path)?;
    let metadata = source.metadata().map_err(|e| e.to_string())?;
    const LIMIT: u64 = 16 * 1024 * 1024;
    if metadata.len() > LIMIT {
        return Err(tr!("File exceeds the 16 MiB limit").into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    source
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err(tr!("File exceeds the 16 MiB limit").into());
    }
    Ok(bytes)
}

fn open(path: &Path) -> Result<Drawing, String> {
    let bytes = read_project(path)?;
    if bytes.starts_with(b"8BPS") {
        Drawing::decode_psd(&bytes)
    } else {
        Drawing::decode(&bytes)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    locale::init();
    let mut args = std::env::args_os().skip(1);
    let requested = args.next();
    if args.next().is_some() {
        return Err(tr!("Usage: crossdraw-linux [drawing.crow | drawing.psd]").into());
    }
    let conn = Connection::connect_to_env()?;
    let mut app = App::with_connection(conn.clone())?;
    let ui = app.ui();
    let editor = match state_dir()
        .and_then(|dir| Editor::launch(&dir, requested.as_deref().map(Path::new)))
    {
        Ok(editor) => editor,
        Err(error) => {
            let message = translated!(
                "Could not start {APP_NAME}. {error}",
                "No se pudo iniciar {APP_NAME}. {error}"
            );
            let quit = ui.clone();
            ui.open_window(
                WindowOptions {
                    title: APP_NAME.into(),
                    app_id: APP_ID.into(),
                    size: Size { w: 540., h: 210. },
                    min_size: None,
                    placement: None,
                    fit: None,
                    resize_edges: true,
                },
                move || {
                    column((
                        label(message),
                        button(tr!("Close")).on_click(move || quit.quit()),
                    ))
                    .style(|s| {
                        s.padding = taffy::Rect::length(18.);
                        s.gap = taffy::Size::length(12.);
                    })
                },
            );
            app.run()?;
            return Err(error.into());
        }
    };
    let window = Rc::new(Cell::new(None));
    let choose = Rc::new({
        let state = editor.clone();
        let ui = ui.clone();
        let window = window.clone();
        move |action| {
            let state = state.clone();
            let (title, filter) = match action {
                FileAction::Open => (
                    tr!("Open a Crossdraw drawing or PSD"),
                    FileFilter {
                        name: "Crossdraw & Photoshop".into(),
                        globs: vec![Format::Crow.glob(), Format::Psd.glob()],
                        ..Default::default()
                    },
                ),
                FileAction::ReplacePng => (
                    tr!("Choose a replacement PNG"),
                    FileFilter {
                        name: "PNG".into(),
                        globs: vec![Format::Png.glob()],
                        ..Default::default()
                    },
                ),
                FileAction::OpenLettering
                | FileAction::OpenCurve
                | FileAction::SaveCurve
                | FileAction::SplitCurve
                | FileAction::OpenSmart
                | FileAction::OpenLinked
                | FileAction::SaveSmart
                | FileAction::OpenMask
                | FileAction::OpenLayers
                | FileAction::SavePanel
                | FileAction::SaveLayers
                | FileAction::SaveLettering
                | FileAction::SaveMask => (
                    match action {
                        FileAction::SaveLettering => tr!("Save lettering in a new Crossdraw copy"),
                        FileAction::SaveMask => tr!("Save a mask in a new Crossdraw copy"),
                        FileAction::SavePanel => tr!("Save a new panel in a Crossdraw copy"),
                        FileAction::SaveLayers => tr!("Save layers in a new Crossdraw copy"),
                        FileAction::SaveCurve => tr!("Save curve in a new Crossdraw copy"),
                        FileAction::SplitCurve => tr!("Save split curve in a new Crossdraw copy"),
                        FileAction::SaveSmart => tr!("Save images in a new Crossdraw copy"),
                        _ => tr!("Choose an uncompressed Crossdraw v3 file"),
                    },
                    FileFilter {
                        name: "Crossdraw".into(),
                        globs: vec![Format::Crow.glob()],
                        ..Default::default()
                    },
                ),
                FileAction::Write(format) => (
                    format.title(),
                    FileFilter {
                        name: format.label().into(),
                        globs: vec![format.glob()],
                        ..Default::default()
                    },
                ),
            };
            let filters = vec![filter];
            let window = window.get().expect("mounted window");
            let portal = FileChooser::session();
            match action {
                FileAction::Open
                | FileAction::OpenLettering
                | FileAction::OpenMask
                | FileAction::OpenCurve
                | FileAction::OpenSmart
                | FileAction::OpenLinked
                | FileAction::ReplacePng
                | FileAction::OpenLayers => {
                    let options = OpenOptions {
                        title: title.into(),
                        filters,
                        ..Default::default()
                    };
                    let receive = move |result: Result<Option<Vec<PathBuf>>, PortalError>| {
                        state.chosen(
                            action,
                            result.and_then(|paths| match paths {
                                Some(mut paths) if paths.len() == 1 => Ok(paths.pop()),
                                Some(_) => Err(PortalError::Failed),
                                None => Ok(None),
                            }),
                        );
                    };
                    if ui.window_export_available() {
                        portal.open_for_window(&ui, window, options, receive);
                    } else {
                        portal.open(&ui.loop_handle(), options, receive);
                    }
                }
                FileAction::Write(_)
                | FileAction::SaveLettering
                | FileAction::SaveMask
                | FileAction::SaveCurve
                | FileAction::SplitCurve
                | FileAction::SaveSmart
                | FileAction::SavePanel
                | FileAction::SaveLayers => {
                    let options = SaveOptions {
                        title: title.into(),
                        current_name: Some(if let FileAction::Write(format) = action {
                            format!("Drawing.{}", format.extension())
                        } else if action == FileAction::SavePanel {
                            "Panel.crow".into()
                        } else if action == FileAction::SaveLayers {
                            "Layers.crow".into()
                        } else if action == FileAction::SaveCurve {
                            "Curve.crow".into()
                        } else if action == FileAction::SplitCurve {
                            "Split.crow".into()
                        } else if action == FileAction::SaveSmart {
                            "Images.crow".into()
                        } else if action == FileAction::SaveMask {
                            "Mask.crow".into()
                        } else {
                            "Lettering.crow".into()
                        }),
                        filters,
                        ..Default::default()
                    };
                    let receive = move |result| state.chosen(action, result);
                    if ui.window_export_available() {
                        portal.save_for_window(&ui, window, options, receive);
                    } else {
                        portal.save(&ui.loop_handle(), options, receive);
                    }
                }
            }
        }
    });
    let id = ui.open_window(
        WindowOptions {
            title: APP_NAME.into(),
            app_id: APP_ID.into(),
            size: Size { w: 1040., h: 844. },
            min_size: Some(MIN_WINDOW),
            placement: None,
            fit: None,
            resize_edges: true,
        },
        {
            let state = editor.clone();
            let ui = ui.clone();
            move || view(state, choose, move || ui.quit())
        },
    );
    window.set(Some(id));
    ui.on_close_request(id, {
        let editor = editor.clone();
        move || editor.close(false)
    });
    let activity = ui.surface_activity(id);
    let mut focused = false;
    let mut queue = conn.new_event_queue();
    let mut tablets = tablet::Tablets::new(editor.clone());
    conn.display().get_registry(&queue.handle(), ());
    loop {
        // Dismissal and the tablet contact that caused it can arrive in the same batch.
        let had_popup = activity.peek().popup_count > 0;
        app.dispatch(None)?;
        if app.is_done() {
            break;
        }
        let current = activity.peek();
        tablets.popup = had_popup || current.popup_count > 0;
        queue.dispatch_pending(&mut tablets)?;
        let active = current.keyboard_focused;
        if focused && !active {
            editor.cancel()
        }
        focused = active;
    }
    Ok(())
}

#[cfg(test)]
fn test_editor(drawing: Drawing) -> (tempfile::TempDir, Rc<Editor>) {
    let dir = tempfile::tempdir().unwrap();
    let editor = Editor::new(drawing, Recovery::open(dir.path()).unwrap(), dir.path());
    (dir, editor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gravitas_ui::{event::Modifiers, testing::Harness};
    fn canvas() -> (tempfile::TempDir, Rc<Editor>, Harness) {
        let (dir, editor) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let mut ui = Harness::new(Size { w: 800., h: 540. }, 1., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        ui.frame();
        (dir, editor, ui)
    }

    #[test]
    fn double_scale_keeps_drawing_tools_and_focused_layer_actions_in_view() {
        let (_dir, editor) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let mut h = Harness::new(MIN_WINDOW, 2., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        h.frame();
        editor.add_paint();
        h.frame();
        assert_eq!(h.find("Ink color preview").w, 24.);
        for name in [
            "Drawing",
            "Brush diameter",
            "Redo",
            "Tools",
            "Edit copy",
            "Smudge",
        ] {
            let r = h.find(name);
            assert!(
                r.w > 0.
                    && r.h > 0.
                    && r.x >= 0.
                    && r.y >= 0.
                    && r.x + r.w <= h.size().w
                    && r.y + r.h <= h.size().h,
                "{name} {r:?}"
            );
        }
        h.key(Key::Char('l'), Modifiers::default());
        h.frame();
        let panel = h.find("Layer controls");
        assert!(h.find("Ink layers").h >= 34.);
        for name in ["Ink layers", "Hide", "Delete"] {
            assert_eq!(h.focused_name().as_deref(), Some(name));
            let r = h.find(name);
            assert!(
                r.y >= panel.y && r.y + r.h <= panel.y + panel.h,
                "{name} {r:?} {panel:?}"
            );
            h.key(Key::Named(NamedKey::Tab), Modifiers::default());
            h.frame();
        }
    }

    #[test]
    fn tab_between_canvas_and_layer_scroller_changes_visible_focus() {
        for (size, scale) in [(MIN_WINDOW, 2.), (Size { w: 1040., h: 844. }, 1.)] {
            let (_dir, editor) = test_editor(Drawing::new(320, 240).unwrap());
            let mount = editor.clone();
            let mut h = Harness::new(size, scale, move || {
                view(mount, Rc::new(|_| panic!("unexpected chooser")), || {
                    panic!("unexpected close")
                })
            });
            h.frame();
            editor.add_paint();
            h.frame();
            h.key(Key::Char('l'), Modifiers::default());
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some("Ink layers"));
            if scale == 1. {
                assert!(h.find("Ink layers").h > 200.);
            }
            let tab = |h: &mut Harness, shift, label| {
                h.key(
                    Key::Named(NamedKey::Tab),
                    Modifiers {
                        shift,
                        ..Modifiers::default()
                    },
                );
                h.frame();
                assert_eq!(h.focused_name().as_deref(), Some(label));
            };
            tab(&mut h, true, "Style");
            tab(&mut h, true, "Layer controls");
            let outside = h.frame().pixel(20, 1).unwrap();
            tab(&mut h, true, "Drawing");
            assert_ne!(outside, h.frame().pixel(20, 1).unwrap());
            tab(&mut h, false, "Layer controls");
            assert_eq!(outside, h.frame().pixel(20, 1).unwrap());
            tab(&mut h, false, "Style");
            tab(&mut h, false, "Ink layers");
        }
    }

    #[test]
    fn tablet_origin_uses_the_window_content_offset() {
        let (_dir, state) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = state.clone();
        let mut ui = Harness::new(Size { w: 800., h: 600. }, 1., move || {
            column((
                label("Window").single_line(true),
                view(mounted, Rc::new(|_| {}), || {}).style(|s| s.flex_grow = 1.),
            ))
        });
        ui.frame();
        let bounds = ui.find("Drawing");
        assert!(bounds.y > 0.);
        assert_eq!(state.origin.get().y, bounds.y);
    }

    #[test]
    fn pointer_history_keys_and_toolbar() {
        let (_dir, state, mut h) = canvas();
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        let start = Point { x: 175., y: 122. };
        h.pointer_move(start);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point { x: 543., y: 244. });
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        let ink = state.drawing.borrow().pixels().to_vec();
        assert!(ink.iter().any(|&c| c < 128));
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.key(Key::Char('z'), ctrl);
        h.frame();
        assert!(state.drawing.borrow().pixels().iter().all(|&c| c == 255));
        h.key(
            Key::Char('z'),
            Modifiers {
                shift: true,
                ..ctrl
            },
        );
        h.frame();
        assert_eq!(state.drawing.borrow().pixels(), ink);
        let undo = h.find("Undo");
        h.click(Point {
            x: undo.x + undo.w * 0.5,
            y: undo.y + undo.h * 0.5,
        });
        h.frame();
        assert!(state.drawing.borrow().can_redo());
        h.key(Key::Char('y'), ctrl);
        h.frame();
        assert_eq!(state.drawing.borrow().pixels(), ink);
    }

    #[test]
    fn undo_during_contact_cancels_only_the_live_stroke() {
        let (_dir, state, mut h) = canvas();
        h.click(Point { x: 175., y: 122. });
        h.frame();
        let previous = state.drawing.borrow().pixels().to_vec();
        assert!(state.drawing.borrow().can_undo());
        h.pointer_move(Point { x: 220., y: 245. });
        h.pointer_button(MouseButton::Left, true);
        assert_ne!(state.drawing.borrow().pixels(), previous);
        h.key(
            Key::Char('z'),
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        h.pointer_move(Point { x: 280., y: 270. });
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        assert_eq!(state.drawing.borrow().pixels(), previous);
        assert!(state.drawing.borrow().can_undo());
        assert!(!state.drawing.borrow().can_redo());
    }

    #[test]
    fn surface_leave_without_release_cancels_live_ink() {
        let (_dir, state, mut h) = canvas();
        h.pointer_move(Point { x: 175., y: 122. });
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point { x: 200., y: 220. });
        h.frame();
        assert!(state.drawing.borrow().pixels().iter().any(|&p| p < 255));
        h.pointer_leave();
        h.pointer_move(Point { x: 400., y: 300. });
        h.frame();
        assert!(state.owner.get().is_none());
        assert!(state.drawing.borrow().pixels().iter().all(|&p| p == 255));
        assert!(!state.dirty.get());
    }

    #[test]
    fn partial_write_never_publishes_an_incomplete_copy() {
        const BOUNDED: &str = "CROSSDRAW_TEST_FILE_LIMIT";
        if std::env::var_os(BOUNDED).is_none() {
            // Limit only the child test so other writers keep their normal file limits.
            let child = std::process::Command::new("bash")
                .args(["-ec", r#"trap '' XFSZ; ulimit -f 1; exec "$1" --exact tests::partial_write_never_publishes_an_incomplete_copy --nocapture"#, "test"])
                .arg(std::env::current_exe().unwrap())
                .env(BOUNDED, "1")
                .output().unwrap();
            std::io::stdout().write_all(&child.stdout).unwrap();
            std::io::stderr().write_all(&child.stderr).unwrap();
            assert!(child.status.success());
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("copy.crow");
        let mut drawing = Drawing::new(160, 80).unwrap();
        drawing.begin(10., 10., 0.5);
        for i in 11..140 {
            drawing.push(i as f32, 10., 0.5);
        }
        assert!(drawing.end());
        assert!(drawing.encode().unwrap().len() > 1024);
        let failure = write_copy(&path, &drawing, Format::Crow).unwrap_err();
        eprintln!("Bounded write failed as expected — {failure}");
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
        assert!(drawing.can_undo());
    }

    #[test]
    fn stroke_limit_keeps_saved_drawing_clean() {
        let mut drawing = Drawing::new(32, 32).unwrap();
        for _ in 0..1024 {
            drawing.begin(4., 5., 0.5);
            assert!(drawing.end());
        }
        let (_dir, editor) = test_editor(drawing);
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 32.,
            h: 32.,
        });
        let pixels = editor.drawing.borrow().pixels().to_vec();
        editor.sample(Input::Pointer, Point { x: 14., y: 17. }, 0.8, true);
        editor.finish(Input::Pointer, false);
        assert!(!editor.dirty.get());
        assert_eq!(editor.drawing.borrow().pixels(), pixels);
        assert!(editor.message.peek().contains("limit"));
    }

    #[test]
    fn save_copy_reopens_exact_ink_and_rejects_collisions() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("ink.crow");
        let mut ink = Drawing::new(320, 240).unwrap();
        ink.begin(90., 80., 0.25);
        ink.push(144., 103., 0.9);
        ink.end();
        write_copy(&path, &ink, Format::Crow).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut loaded = open(&path).unwrap();
        assert_eq!(ink.pixels(), loaded.pixels());
        assert!(loaded.undo());
        assert!(write_copy(&path, &loaded, Format::Crow).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn native_eraser_keys_toggle_and_misses_preserve_history() {
        let (_dir, state, mut h) = canvas();
        let start = Point { x: 220., y: 160. };
        let toggle = h.find("Erase whole strokes");
        h.click(Point {
            x: toggle.x + toggle.w / 2.,
            y: toggle.y + toggle.h / 2.,
        });
        assert!(state.eraser.peek());
        h.click(start);
        assert!(!state.dirty.get());
        assert!(!state.drawing.borrow().can_undo());

        h.key(Key::Char('b'), Modifiers::default());
        h.pointer_move(start);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point { x: 500., y: 160. });
        h.pointer_button(MouseButton::Left, false);
        let ink = state.drawing.borrow().pixels().to_vec();
        assert!(ink.iter().any(|&b| b < 128));
        h.key(Key::Char('e'), Modifiers::default());
        h.click(Point { x: 401., y: 160. });
        assert!(state.drawing.borrow().pixels().iter().all(|&b| b == 255));
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.key(Key::Char('z'), ctrl);
        assert_eq!(state.drawing.borrow().pixels(), ink);
        h.click(Point { x: 220., y: 250. });
        assert!(state.drawing.borrow().can_redo());
        h.key(Key::Char('y'), ctrl);
        assert!(state.drawing.borrow().pixels().iter().all(|&b| b == 255));
    }

    #[test]
    fn discard_requires_confirmation_for_the_requested_action() {
        let (_dir, state, mut h) = canvas();
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.click(Point { x: 220., y: 160. });
        h.key(Key::Char('o'), ctrl);
        h.frame();
        h.find("Discard & Open…");
        assert!(!state.may_discard(Discard::Close, true));
        assert!(state.message.peek().contains("Discard & Close"));
        h.frame();
        h.find("Discard & Close");
        h.key(Key::Char('o'), ctrl);
        h.key(Key::Char('o'), ctrl);
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.frame();
        h.find("Open…");
        assert!(state.dirty.get());
        assert!(state.discard.peek().is_none());
        assert!(state.drawing.borrow().can_undo());
    }

    #[test]
    fn cancelled_or_failed_chooser_keeps_ink_and_history_until_successful_open() {
        let (_dir, editor) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let request = Rc::new(Cell::new(None));
        let seen = request.clone();
        let mut h = Harness::new(Size { w: 640., h: 400. }, 1., move || {
            view(
                mounted,
                Rc::new(move |action| seen.set(Some(action))),
                || panic!("unexpected close"),
            )
        });
        h.frame();
        h.click(Point { x: 220., y: 160. });
        h.click(Point { x: 280., y: 170. });
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.key(Key::Char('z'), ctrl);
        let ink = editor.drawing.borrow().pixels().to_vec();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("input.crow");
        std::fs::write(&path, b"truncated").unwrap();
        for result in [Ok(None), Err(PortalError::Failed), Ok(Some(path.clone()))] {
            h.key(Key::Char('o'), ctrl);
            h.frame();
            let confirm = h.find("Discard & Open…");
            assert!(request.get().is_none());
            h.click(Point {
                x: confirm.x + confirm.w / 2.,
                y: confirm.y + confirm.h / 2.,
            });
            assert!(request.take() == Some(FileAction::Open));
            assert!(editor.busy.peek());
            h.key(Key::Char('s'), ctrl);
            h.key(Key::Char('z'), ctrl);
            h.pointer_move(Point { x: 290., y: 145. });
            h.pointer_button(MouseButton::Left, true);
            assert!(editor.owner.get().is_none());
            h.pointer_button(MouseButton::Left, false);
            assert!(!editor.may_discard(Discard::Close, true));
            assert!(request.get().is_none());
            editor.chosen(FileAction::Open, result);
            assert!(!editor.busy.peek());
            assert!(editor.dirty.get());
            assert_eq!(editor.drawing.borrow().pixels(), ink);
            assert!(editor.drawing.borrow().can_redo());
            assert!(editor.drawing.borrow().can_undo());
        }
        assert!(editor.message.peek().contains("Open failed"));
        for result in [Ok(None), Ok(Some(path.clone()))] {
            h.key(Key::Char('s'), ctrl);
            assert!(request.take() == Some(FileAction::Write(Format::Crow)));
            h.pointer_move(Point { x: 338., y: 96. });
            h.pointer_button(MouseButton::Left, true);
            assert!(editor.owner.get().is_none());
            h.pointer_button(MouseButton::Left, false);
            assert!(editor.drawing.borrow().pixels() == ink);
            assert!(!editor.close(false));
            editor.chosen(FileAction::Write(Format::Crow), result);
            assert!(editor.dirty.get());
            assert_eq!(std::fs::read(&path).unwrap(), b"truncated");
        }
        for (key, format) in [('p', Format::Png), ('v', Format::Svg)] {
            h.key(
                Key::Char(key),
                Modifiers {
                    shift: true,
                    ..ctrl
                },
            );
            assert!(request.take() == Some(FileAction::Write(format)));
            h.key(Key::Char('s'), ctrl);
            assert!(request.take().is_none());
            editor.chosen(FileAction::Write(format), Ok(None));
            assert!(editor.dirty.get());
        }
        let copy = tmp.path().join("copy.crow");
        h.key(Key::Char('s'), ctrl);
        assert!(request.take() == Some(FileAction::Write(Format::Crow)));
        editor.chosen(FileAction::Write(Format::Crow), Ok(Some(copy.clone())));
        assert!(!editor.dirty.get());
        assert!(editor.message.peek().contains("verified"));
        assert_eq!(open(&copy).unwrap().pixels(), ink);

        let other = Drawing::new(160, 100).unwrap();
        std::fs::write(&path, other.encode().unwrap()).unwrap();
        h.key(Key::Char('o'), ctrl);
        assert!(request.take() == Some(FileAction::Open));
        editor.chosen(FileAction::Open, Ok(Some(path)));
        h.frame();
        assert_eq!(editor.drawing.borrow().pixels(), other.pixels());
        assert!(!editor.drawing.borrow().can_undo());
        assert!(!editor.drawing.borrow().can_redo());
        assert!(!editor.dirty.get());
        assert_eq!(editor.paper.get().w / editor.paper.get().h, 1.6);
    }

    #[test]
    fn rejects_oversize_and_nonregular_input_before_decoding() {
        let tmp = tempfile::tempdir().unwrap();
        let huge = tmp.path().join("huge.crow");
        File::create(&huge)
            .unwrap()
            .set_len(16 * 1024 * 1024 + 1)
            .unwrap();
        assert!(read_project(&huge).unwrap_err().contains("16 MiB"));
        let pipe = tmp.path().join("pipe.crow");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(read_project(&pipe).unwrap_err().contains("regular"));
    }

    #[test]
    fn brush_controls_accept_hex_letters_and_preserve_their_own_stroke() {
        let (_dir, editor, mut h) = canvas();
        let field = h.find("Ink hex color");
        h.click(Point {
            x: field.x + 16.,
            y: field.y + 12.,
        });
        h.key(
            Key::Char('a'),
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        h.type_text("be2140");
        assert_eq!(editor.color.peek(), "be2140");
        assert!(!editor.eraser.peek());
        let size = h.find("Brush diameter");
        h.click(Point {
            x: size.x + size.w / 2.,
            y: size.y + 12.,
        });
        h.key(Key::Named(NamedKey::Tab), Modifiers::default());
        assert_eq!(h.focused_name().as_deref(), Some("Brush diameter"));
        h.key(Key::Named(NamedKey::End), Modifiers::default());
        assert_eq!(editor.diameter.peek(), 64.);
        h.type_text("[");
        assert_eq!(editor.diameter.peek(), 63.);
        h.type_text("]]");
        assert_eq!(editor.diameter.peek(), 64.);
        let contact = Point { x: 240., y: 140. };
        h.click(contact);
        let drawing = editor.drawing.borrow();
        assert_eq!(drawing.brush(), (0xbe2140, 64.));
        assert!(
            drawing
                .pixels()
                .chunks_exact(4)
                .any(|pixel| pixel == [0xbe, 0x21, 0x40, 255])
        );
        let before = drawing.pixels().to_vec();
        drop(drawing);
        editor.color.set("broken".into());
        h.click(Point { x: 300., y: 140. });
        assert!(editor.message.peek().contains("six-digit"));
        assert_eq!(editor.drawing.borrow().pixels(), before);
        assert!(editor.owner.get().is_none());
        editor.color.set("#0155bb".into());
        h.click(Point { x: 300., y: 140. });
        assert_ne!(editor.drawing.borrow().pixels(), before);
        editor.history(false);
        assert_eq!(editor.drawing.borrow().pixels(), before);
    }

    fn stroke(editor: &Editor, points: &[(f32, f32)]) {
        let d = editor.drawing.borrow();
        let (w, h) = (d.width() as f32, d.height() as f32);
        drop(d);
        // Paper pixels map one to one onto drawing coordinates.
        editor.paper.set(Rect { x: 0., y: 0., w, h });
        for (n, &(x, y)) in points.iter().enumerate() {
            editor.sample(Input::Pointer, Point { x, y }, 0.8, n == 0);
        }
        editor.finish(Input::Pointer, false);
    }

    fn shown(h: &mut Harness, name: &str) -> bool {
        h.frame();
        h.access_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some(name))
    }

    const ZIGZAG: [(f32, f32); 6] = [
        (30., 40.),
        (70., 110.),
        (110., 40.),
        (150., 110.),
        (190., 40.),
        (230., 110.),
    ];

    #[test]
    fn vector_smoothing_slider_reaches_new_vector_ink_by_keyboard_and_stays_session_only() {
        let (dir, editor, mut h) = canvas();
        assert_eq!(editor.smoothing.peek(), 0.);
        let r = h.find("Vector ink smoothing");
        assert!(r.w > 0. && r.x >= 0. && r.x + r.w <= h.size().w, "{r:?}");
        let field = h.find("Ink hex color");
        h.click(Point {
            x: field.x + 16.,
            y: field.y + 12.,
        });
        for name in ["Brush diameter", "Vector ink smoothing"] {
            h.key(Key::Named(NamedKey::Tab), Modifiers::default());
            assert_eq!(h.focused_name().as_deref(), Some(name));
        }
        let rgb = parse_color(&editor.color.peek()).unwrap();
        let size = editor.diameter.peek().round() as f32;
        let mut plain = Drawing::new(320, 240).unwrap();
        let mut smooth = Drawing::new(320, 240).unwrap();
        plain.set_brush(rgb, size).unwrap();
        smooth.set_brush(rgb, size).unwrap();
        let lower: Vec<_> = ZIGZAG.iter().map(|&(x, y)| (x, y + 110.)).collect();
        // The default draws exactly as before.
        stroke(&editor, &ZIGZAG);
        for d in [&mut plain, &mut smooth] {
            d.begin(ZIGZAG[0].0, ZIGZAG[0].1, 0.8);
            for &(x, y) in &ZIGZAG[1..] {
                d.push_pen(x, y, 0.8, 0., 0.);
            }
            assert!(d.end());
        }
        assert_eq!(editor.drawing.borrow().pixels(), plain.pixels());
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Vector ink smoothing"));
        h.key(Key::Named(NamedKey::End), Modifiers::default());
        assert_eq!(editor.smoothing.peek(), 90.);
        stroke(&editor, &lower);
        plain.begin(lower[0].0, lower[0].1, 0.8);
        smooth.begin_smoothed(lower[0].0, lower[0].1, 0.8, 90);
        for d in [&mut plain, &mut smooth] {
            for &(x, y) in &lower[1..] {
                d.push_pen(x, y, 0.8, 0., 0.);
            }
            assert!(d.end());
        }
        assert_eq!(editor.drawing.borrow().pixels(), smooth.pixels());
        assert_ne!(smooth.pixels(), plain.pixels());
        // Undo removes the smoothed stroke like any other.
        editor.history(false);
        assert_eq!(editor.drawing.borrow().layer_count(), 1);
        editor.history(true);
        assert_eq!(editor.drawing.borrow().pixels(), smooth.pixels());
        drop(h);
        drop(editor);
        let recovered = Editor::launch(dir.path(), None).unwrap();
        assert_eq!(recovered.drawing.borrow().pixels(), smooth.pixels());
        assert_eq!(recovered.smoothing.peek(), 0.);
    }

    #[test]
    fn vector_smoothing_leaves_paint_and_eraser_contacts_unchanged() {
        let (_dir, editor, mut h) = canvas();
        editor.smoothing.set(90.);
        editor.add_paint();
        assert!(!shown(&mut h, "Vector ink smoothing"));
        let mut expected = Drawing::new(320, 240).unwrap();
        expected.new_raster().unwrap();
        let rgb = parse_color(&editor.color.peek()).unwrap();
        expected
            .set_brush(rgb, editor.diameter.peek().round() as f32)
            .unwrap();
        stroke(&editor, &ZIGZAG);
        let opts = editor.paint.options(false);
        expected
            .begin_raster(0, ZIGZAG[0].0, ZIGZAG[0].1, 0.8, opts)
            .unwrap();
        for &(x, y) in &ZIGZAG[1..] {
            expected.push_pen(x, y, 0.8, 0., 0.);
        }
        assert!(expected.end());
        assert_eq!(editor.drawing.borrow().pixels(), expected.pixels());
        editor.set_paint_tool(Tool::Vector);
        assert!(shown(&mut h, "Vector ink smoothing"));
        assert_eq!(editor.smoothing.peek(), 90.);
        // Whole-stroke erasing ignores smoothing.
        editor.eraser.set(true);
        let before = editor.drawing.borrow().pixels().to_vec();
        stroke(&editor, &[(10., 220.), (300., 220.)]);
        assert_eq!(editor.drawing.borrow().pixels(), before);
        assert_eq!(editor.drawing.borrow().layer_count(), 1);
    }

    #[test]
    fn vector_smoothing_keeps_the_brush_row_reachable_in_the_smallest_window() {
        let (_dir, editor) = test_editor(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let mut h = Harness::new(MIN_WINDOW, 2., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        h.frame();
        for name in [
            "Ink hex color",
            "Brush diameter",
            "Vector ink smoothing",
            "Erase whole strokes",
            "Undo",
            "Redo",
            "Tools",
            "Drawing",
        ] {
            let r = h.find(name);
            assert!(
                r.w > 0.
                    && r.h > 0.
                    && r.x >= 0.
                    && r.y >= 0.
                    && r.x + r.w <= h.size().w
                    && r.y + r.h <= h.size().h,
                "{name} {r:?}"
            );
        }
        assert!(editor.paper.get().w > 40., "{:?}", editor.paper.get());
    }

    #[test]
    fn restored_drawing_owns_its_history_and_takes_priority_over_file_activation() {
        let (dir, editor, mut h) = canvas();
        editor.color.set("#e2b1df".into());
        editor.diameter.set(31.);
        h.click(Point { x: 175., y: 122. });
        let painted = editor.drawing.borrow().pixels().to_vec();
        editor.history(false);
        let blank = editor.drawing.borrow().pixels().to_vec();
        assert_ne!(painted, blank);
        assert!(Editor::launch(dir.path(), None).is_err());
        drop(h);
        drop(editor);
        let requested = dir.path().join("requested.crow");
        let other = Drawing::new(85, 117).unwrap();
        write_copy(&requested, &other, Format::Crow).unwrap();
        let recovered = Editor::launch(dir.path(), Some(&requested)).unwrap();
        assert_eq!(recovered.color.peek(), "#e2b1df");
        assert_eq!(recovered.diameter.peek(), 31.);
        assert_eq!(recovered.drawing.borrow().pixels(), blank);
        assert!(recovered.message.peek().contains("requested"));
        assert_eq!(recovered.requested.peek(), Some(requested.clone()));
        assert!(recovered.dirty.get());
        recovered.history(true);
        drop(recovered);
        let editor = Editor::launch(dir.path(), Some(&requested)).unwrap();
        assert_eq!(editor.drawing.borrow().pixels(), painted);
        editor.chosen(FileAction::Open, Ok(None));
        assert!(editor.recovery.borrow().restore().unwrap().is_some());
        let mounted = editor.clone();
        let mut ui = Harness::new(Size { w: 640., h: 400. }, 1., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        for name in ["Open requested", "Discard & Load"] {
            ui.frame();
            assert_eq!(editor.drawing.borrow().pixels(), painted);
            let target = ui.find(name);
            assert!(target.x >= 0. && target.x + target.w <= 640.);
            ui.click(Point {
                x: target.x + target.w * 0.5,
                y: target.y + target.h * 0.5,
            });
        }
        ui.frame();
        assert!(editor.requested.peek().is_none());
        assert_eq!(editor.drawing.borrow().pixels(), other.pixels());
        assert!(!editor.dirty.get());
        assert!(editor.recovery.borrow().restore().unwrap().is_none());
    }

    #[test]
    fn pen_reclaims_shortcuts_after_text_input_without_undoing_art() {
        let (_dir, editor, mut h) = canvas();
        h.click(Point { x: 250., y: 222. });
        let first = editor.drawing.borrow().pixels().to_vec();
        let color = h.find("Ink hex color");
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        for id in [2, 3] {
            h.click(Point {
                x: color.x + 10.,
                y: color.y + 10.,
            });
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some("Ink hex color"));
            h.key(Key::Char('z'), ctrl);
            h.key(Key::Char('a'), ctrl);
            h.type_text("be2140");
            h.frame();
            if id == 2 {
                assert_eq!(editor.drawing.borrow().pixels(), first);
            }
            assert_eq!(editor.color.peek(), "be2140");
            editor.sample(
                Input::Pen(id),
                Point {
                    x: 300.,
                    y: 80. * id as f32,
                },
                0.9,
                true,
            );
            editor.finish(Input::Pen(id), false);
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
            h.type_text("e");
            assert!(editor.eraser.peek());
            assert_eq!(editor.color.peek(), "be2140");
            h.type_text("b");
        }
    }

    #[test]
    fn damaged_recovery_reports_its_location_and_preserves_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("draft-b");
        std::fs::write(&file, b"broken checkpoint").unwrap();
        let error = Editor::launch(dir.path(), None).err().unwrap();
        assert!(error.contains(dir.path().to_str().unwrap()));
        assert_eq!(std::fs::read(&file).unwrap(), b"broken checkpoint");
    }

    #[test]
    fn checkpoint_failure_keeps_live_drawing_available_for_save() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("session");
        let offline = dir.path().join("offline");
        let editor = Editor::launch(&active, None).unwrap();
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 1024.,
            h: 768.,
        });
        editor.sample(Input::Pointer, Point { x: 100., y: 220. }, 0.7, true);
        editor.finish(Input::Pointer, false);
        let previous = editor.drawing.borrow().pixels().to_vec();
        std::fs::rename(&active, &offline).unwrap();
        editor.sample(Input::Pointer, Point { x: 150., y: 255. }, 0.7, true);
        editor.finish(Input::Pointer, false);
        assert!(editor.dirty.get());
        assert!(editor.message.peek().contains("Recovery failed"));
        let edited = editor.drawing.borrow().pixels().to_vec();
        assert_ne!(previous, edited);
        std::fs::rename(&offline, &active).unwrap();
        assert_eq!(
            editor
                .recovery
                .borrow()
                .restore()
                .unwrap()
                .unwrap()
                .pixels(),
            previous
        );
        let copy = dir.path().join("rescue.crow");
        editor.chosen(FileAction::Write(Format::Crow), Ok(Some(copy.clone())));
        assert_eq!(open(&copy).unwrap().pixels(), edited);
        assert!(editor.recovery.borrow().restore().unwrap().is_none());
        assert!(!editor.dirty.get());
    }

    #[test]
    fn mixed_layers_export_and_reopen_without_losing_the_original_ink() {
        let (dir, editor, mut h) = canvas();
        h.click(Point { x: 210., y: 180. });
        editor.add_paint();
        h.frame();
        h.click(Point { x: 300., y: 140. });
        editor.transform(|d, i| d.set_layer_style(i, 0.7, crossdraw_engine::Blend::Screen));
        let original = editor.drawing.borrow().encode().unwrap();
        let d = Drawing::decode(&original).unwrap();
        assert_eq!(d.layer_count(), 2);
        assert!(!d.is_raster(0) && d.is_raster(1));
        for format in [
            Format::TransparentPng,
            Format::Jpeg,
            Format::Gif,
            Format::WebP,
            Format::Tiff,
            Format::Pdf,
            Format::Psd,
        ] {
            let base = dir.path().join("Mixed");
            let path = base.with_extension(format.extension());
            editor.chosen(FileAction::Write(format), Ok(Some(base)));
            let bytes =
                std::fs::read(&path).unwrap_or_else(|e| panic!("{e} {}", editor.message.peek()));
            match format {
                Format::TransparentPng => {
                    let image = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
                    assert_eq!(image.data()[3], 0);
                    assert!(image.data().chunks_exact(4).any(|c| c[3] > 0));
                }
                Format::Jpeg => {
                    assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]))
                }
                Format::Gif => assert!(bytes.starts_with(b"GIF8")),
                Format::WebP => assert_eq!(&bytes[8..12], b"WEBP"),
                Format::Tiff => assert!(matches!(&bytes[..4], b"II*\0" | b"MM\0*")),
                Format::Pdf => {
                    assert!(bytes.starts_with(b"%PDF-") && bytes.windows(5).any(|s| s == b"%%EOF"))
                }
                Format::Psd => {
                    assert!(format.title().contains("Converts vector strokes to pixels"));
                    assert_eq!(format.glob(), "*.[pP][sS][dD]");
                    let reopened = open(&path).unwrap();
                    assert_eq!(reopened.layer_count(), d.layer_count());
                    for i in 0..d.layer_count() {
                        assert!(reopened.is_raster(i));
                        assert_eq!(reopened.layer_name(i), d.layer_name(i));
                        assert_eq!(reopened.layer_blend(i), d.layer_blend(i));
                        assert!(reopened.layer_pixels(i) == d.layer_pixels(i));
                    }
                }
                _ => unreachable!(),
            }
            editor.chosen(FileAction::Write(format), Ok(Some(path.clone())));
            assert!(editor.message.peek().contains("Choose a new filename"));
            assert!(std::fs::read(path).unwrap() == bytes);
            assert!(editor.dirty.get());
            assert!(editor.drawing.borrow().matches_project(&d));
            assert!(
                editor
                    .recovery
                    .borrow()
                    .restore()
                    .unwrap()
                    .unwrap()
                    .matches_project(&d)
            );
        }
        editor.chosen(
            FileAction::Write(Format::Crow),
            Ok(Some(dir.path().join("Session"))),
        );
        assert!(
            open(&dir.path().join("Session.crow"))
                .unwrap()
                .matches_project(&d)
        );
        editor.chosen(FileAction::Open, Ok(Some(dir.path().join("Mixed.psd"))));
        assert!(editor.drawing.borrow().is_raster(0));
        assert!(!editor.dirty.get());
    }

    #[test]
    fn exports_preserve_recovery_and_refuse_collisions() {
        let (dir, editor, mut h) = canvas();
        editor.color.set("#2bc67e".into());
        h.click(Point { x: 210., y: 180. });
        let before = editor.drawing.borrow().pixels().to_vec();
        for format in [Format::Png, Format::Svg] {
            let path = dir.path().join(format!("ink.{}", format.extension()));
            editor.chosen(FileAction::Write(format), Ok(Some(path.clone())));
            let contents = std::fs::read(&path).unwrap();
            if format == Format::Png {
                let decoded = tiny_skia::Pixmap::decode_png(&contents).unwrap();
                assert_eq!(decoded.data(), before);
            } else {
                let svg = String::from_utf8(contents.clone()).unwrap();
                assert!(svg.contains("#2bc67e") && svg.contains("<path"));
            }
            assert!(editor.dirty.get());
            assert!(editor.drawing.borrow().can_undo());
            assert_eq!(
                editor
                    .recovery
                    .borrow()
                    .restore()
                    .unwrap()
                    .unwrap()
                    .pixels(),
                before
            );
            editor.chosen(FileAction::Write(format), Ok(Some(path.clone())));
            assert!(editor.message.peek().contains("Export failed"));
            assert_eq!(std::fs::read(&path).unwrap(), contents);
            editor.chosen(FileAction::Write(format), Ok(None));
            assert!(editor.dirty.get());
        }
        let path = dir.path().join("copy.crow");
        editor.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
        assert_eq!(open(&path).unwrap().pixels(), before);
        assert!(editor.recovery.borrow().restore().unwrap().is_none());
        assert!(!editor.dirty.get());
        h.click(Point { x: 290., y: 180. });
        assert!(!editor.close(false));
        assert!(editor.recovery.borrow().restore().unwrap().is_some());
        assert!(editor.close(true));
        assert!(editor.recovery.borrow().restore().unwrap().is_none());
    }
}
