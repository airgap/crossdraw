use crate::lasso::Lasso;
use crate::view::View;
use crossdraw_engine::{
    Adjustment, Blend, Drawing, Dynamics, FloodOptions, Lettering, MaskCopy, MixerBrush,
    PaintOptions, Recovery, SelectionTransform, TextLayerInfo,
};
use std::fs::File;
use std::io::{self, Read, Seek, Write};
#[cfg(windows)]
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE},
    Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    },
};

// Host tests need to exercise the same preset values as the Windows menu.
pub const WARM_PHOTO_FILTER: Adjustment = Adjustment::PhotoFilter {
    color: 0xec8a00,
    density: 25.,
    preserve_luminosity: true,
};
pub const SHADOW_HIGHLIGHT: Adjustment = Adjustment::ShadowHighlight {
    shadows: 25.,
    highlights: 25.,
};
// The web mixer's BT.709 luminance is neutral with all six hue offsets at zero.
pub const BLACK_WHITE_DEFAULTS: &str = "0 0 0 0 0 0";
pub const BLACK_WHITE_ERROR: &str =
    "Enter six numbers from -200 to 300 for red, yellow, green, cyan, blue and magenta.";

/// Red, yellow, green, cyan, blue and magenta sliders separated by whitespace.
pub fn parse_black_white(input: &str) -> Result<Adjustment, String> {
    let mut values = input.split_whitespace();
    let mut sliders = [0.; 6];
    for slider in &mut sliders {
        *slider = values
            .next()
            // Plain decimals only: `f64::from_str` also takes `inf`, `NaN` and exponents.
            .filter(|s| {
                s.bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'+' | b'-'))
            })
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && (-200.0..=300.).contains(v))
            .ok_or(BLACK_WHITE_ERROR)?;
    }
    if values.next().is_some() {
        return Err(BLACK_WHITE_ERROR.into());
    }
    let [reds, yellows, greens, cyans, blues, magentas] = sliders;
    Ok(Adjustment::BlackWhite {
        reds,
        yellows,
        greens,
        cyans,
        blues,
        magentas,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub client: [i32; 2],
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub struct Sample {
    pub x: i32,
    pub y: i32,
    pub pressure: Option<u32>,
    pub tilt: [i32; 2],
    pub canceled: bool,
    pub contact: bool,
    pub pen_eraser: bool,
}

pub struct Session {
    pub editor: Editor,
    pub recovered: bool,
    recovery: Recovery,
    view_path: PathBuf,
    pub view_warning: Option<String>,
}

impl Session {
    pub fn launch(
        dir: &Path,
        mut paths: impl Iterator<Item = PathBuf>,
    ) -> Result<(Self, Option<PathBuf>), String> {
        let path = paths.next();
        if paths.next().is_some() {
            return Err("Open one .crow or .psd drawing at a time.".into());
        }
        let recovery_error = |error: String| {
            format!(
            "{error}\n\nRecovery folder\n{}\n\nClose other preview windows before retrying. If the draft is damaged, move the entire folder to a safe location to preserve it before starting fresh.",
            dir.display()
        )
        };
        let recovery = Recovery::open(dir).map_err(&recovery_error)?;
        let view_path = dir.join("view.json");
        if let Some(drawing) = recovery.restore().map_err(recovery_error)? {
            let mut editor = Editor::new(drawing);
            editor.dirty = true;
            let view_warning = match View::restore(&view_path, &editor.drawing) {
                Ok(view) => {
                    editor.view = view;
                    None
                }
                Err(e) => Some(format!(
                    "The drawing was recovered. Its view was reset to fit. {e}"
                )),
            };
            // A shell launch must not replace recovered work without asking first.
            return Ok((
                Self {
                    editor,
                    recovered: true,
                    view_path,
                    view_warning,
                    recovery,
                },
                path,
            ));
        }
        let editor = match path {
            Some(path) => Editor::read(&path)?,
            None => Editor::new(Drawing::new(1024, 768)?),
        };
        Ok((
            Self {
                editor,
                recovered: false,
                view_path,
                view_warning: None,
                recovery,
            },
            None,
        ))
    }

    pub fn edit(
        &mut self,
        change: impl FnOnce(&mut Editor) -> Result<(), String>,
    ) -> Result<(), String> {
        let was_dirty = self.editor.dirty;
        let before = self.editor.drawing.revision();
        change(&mut self.editor)?;
        if self.editor.drawing.revision() != before {
            self.recovery
                .checkpoint(&self.editor.drawing)
                .map_err(|e| format!("Recovery update failed. Save a copy before leaving. {e}"))?;
            if !was_dirty {
                self.save_view()?;
            }
        }
        Ok(())
    }

    pub fn save_view(&self) -> Result<(), String> {
        if self.editor.dirty {
            self.editor
                .view
                .save(&self.view_path, &self.editor.drawing)
                .map_err(|e| {
                    format!("Drawing recovery succeeded. The view could not be saved. {e}")
                })?;
        }
        Ok(())
    }

    pub fn save_copy(&mut self, path: &Path) -> Result<(), String> {
        self.editor.save_copy(path)?;
        if let Err(e) = self.discard() {
            self.editor.dirty = true;
            return Err(format!(
                "Copy saved, but recovery could not be cleared. {e}"
            ));
        }
        Ok(())
    }

    pub fn discard(&mut self) -> Result<(), String> {
        View::clear(&self.view_path)?;
        self.recovery.clear()?;
        self.recovered = false;
        Ok(())
    }

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let mut next = Editor::read(path)?;
        let (rgb, size) = self.editor.drawing.brush();
        next.brush(rgb, size)?;
        next.options = self.editor.options;
        next.tolerance = self.editor.tolerance;
        next.gap = self.editor.gap;
        next.expand = self.editor.expand;
        next.smoothing = self.editor.smoothing;
        if self.editor.tool == Tool::StrokeEraser {
            next.tool = Tool::StrokeEraser;
        }
        self.discard()?;
        self.editor = next;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Project,
    Png,
    Svg,
    TransparentPng,
    Jpeg,
    Gif,
    AnimatedGif,
    AnimatedPng,
    SelectionPng([u32; 4]),
    Webp,
    Tiff,
    Pdf,
    TimelinePdf,
    Psd,
}

pub enum FrameAction {
    Capture(u32),
    Copy,
    Select(usize),
    Duration(f64),
    Recapture,
    Move(usize),
    Delete,
    Clear,
}

#[derive(Clone, Copy)]
pub enum LayerAction {
    Pick(usize),
    Duplicate,
    Above,
    Below,
    Toggle,
    Raise,
    Lower,
    Delete,
}

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Tool {
    Brush,
    StrokeEraser,
    Paint,
    DynamicPaint(Dynamics),
    Mixer(MixerBrush),
    PixelEraser,
    Fill,
    Smudge,
    WebSmudge,
    FillVisible,
}

#[derive(Clone, Copy)]
pub enum Shape {
    Line,
    Rectangle,
    Ellipse,
    Bezier,
}

#[derive(Clone, Copy)]
pub enum SelectionAction {
    Transform(SelectionTransform),
    Copy,
}

pub struct Region {
    pub rect: [u32; 4],
    offset: Option<[i32; 2]>,
}

impl Region {
    pub fn parse(input: &str, moving: bool) -> Result<Self, String> {
        let mut values = input.split(',').map(str::trim);
        let mut rect = [0; 4];
        for value in &mut rect {
            *value = values
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or("Enter x, y, width and height as nonnegative integers.")?;
        }
        let offset = if moving {
            let mut delta = [0; 2];
            for value in &mut delta {
                *value = values
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or("Add horizontal and vertical offsets as signed integers.")?;
            }
            Some(delta)
        } else {
            None
        };
        if values.next().is_some() {
            return Err("Too many coordinates.".into());
        }
        Ok(Self { rect, offset })
    }
}

pub struct Editor {
    pub drawing: Drawing,
    pub view: View,
    pub dirty: bool,
    pub tool: Tool,
    pub options: PaintOptions,
    pub tolerance: u8,
    pub gap: u8,
    pub expand: u8,
    // Live vector ink smoothing, 0 to 90 percent. Session only: never saved
    // to projects, presets or recovery, so it starts at zero on every launch.
    pub smoothing: u8,
    selected_id: Option<String>,
    pub(super) point: Option<(String, usize)>,
    // Kept apart from `tool` so lasso picking never reaches saved brush presets.
    pub(super) lasso: Option<Lasso>,
    pub(super) point_drag: Option<crate::transform::PointDrag>,
    active: Option<u32>,
    started: bool,
}

impl Editor {
    pub fn new(drawing: Drawing) -> Self {
        let selected_id = drawing
            .layer_count()
            .checked_sub(1)
            .and_then(|i| drawing.layer_id(i))
            .map(str::to_owned);
        Self {
            drawing,
            view: View::default(),
            selected_id,
            point: None,
            lasso: None,
            dirty: false,
            tool: Tool::Brush,
            options: PaintOptions::default(),
            tolerance: 0,
            gap: 0,
            expand: 0,
            smoothing: 0,
            point_drag: None,
            active: None,
            started: false,
        }
    }

    pub fn set_tolerance(&mut self, tolerance: u8) {
        if !self.in_contact() {
            self.tolerance = tolerance;
        }
    }

    pub fn set_gap(&mut self, gap: u8) {
        if !self.in_contact() {
            self.gap = gap;
        }
    }

    pub fn set_expand(&mut self, expand: u8) {
        if !self.in_contact() {
            self.expand = expand;
        }
    }

    pub fn set_smoothing(&mut self, smoothing: u8) {
        if !self.in_contact() {
            self.smoothing = smoothing.min(90);
        }
    }

    pub fn selected_layer(&self) -> Option<usize> {
        // An erased selection can return through Undo. Keep its ID until the
        // user actually picks another stroke, showing the top layer meanwhile.
        let count = self.drawing.layer_count();
        (0..count)
            .rev()
            .find(|&i| self.drawing.layer_id(i) == self.selected_id.as_deref())
            .or_else(|| count.checked_sub(1))
    }

    pub fn paint_target(&self) -> Option<usize> {
        self.selected_layer()
            .filter(|&i| self.drawing.is_raster(i) && self.drawing.layer_visible(i) == Some(true))
    }

    pub fn new_raster(&mut self) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let i = self.drawing.new_raster()?;
        self.select_paint(i);
        Ok(())
    }

    pub fn paste(&mut self, png: &[u8]) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let i = self.drawing.paste_png(png)?;
        self.select_paint(i);
        Ok(())
    }

    fn select_paint(&mut self, i: usize) {
        self.lasso = None;
        self.point = None;
        self.selected_id = self.drawing.layer_id(i).map(str::to_owned);
        self.dirty = true;
        self.tool = Tool::Paint;
    }

    pub fn adjustment(&mut self, effect: Option<Adjustment>) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let Some(i) = self.selected_layer() else {
            return Ok(());
        };
        let before = self.drawing.revision();
        match effect {
            Some(effect) => self.drawing.add_adjustment(i, effect)?,
            None => self.drawing.clear_adjustments(i)?,
        }
        self.dirty |= self.drawing.revision() != before;
        Ok(())
    }

    pub fn frame_label(&self, tr: fn(&str) -> &str) -> Option<String> {
        let timeline = self.drawing.animation()?;
        let current = timeline.current();
        let count = timeline.frame_count();
        let id = timeline.cel_id(current);
        let shared = (0..count).filter(|&i| timeline.cel_id(i) == id).count();
        let drawing = if shared > 1 {
            format!("{} {shared} {}", tr("Shared by"), tr("frames"))
        } else if id.is_some() {
            tr("Independent cel").to_owned()
        } else {
            tr("Base drawing").to_owned()
        };
        let ms = timeline.duration(current)?;
        Some(format!(
            "{} {}/{count} · {drawing} · {ms:.1} ms",
            tr("Frame"),
            current + 1
        ))
    }

    pub fn frame(&mut self, action: FrameAction) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let before = self.drawing.revision();
        match action {
            FrameAction::Capture(duration) => {
                self.drawing.capture_frame(duration)?;
            }
            FrameAction::Copy => {
                let current = self
                    .drawing
                    .animation()
                    .ok_or("Capture a frame before copying it.")?
                    .current();
                self.drawing.copy_frame(current)?;
            }
            FrameAction::Select(index) => self.drawing.select_frame(index)?,
            FrameAction::Clear => self.drawing.clear_frames()?,
            change => {
                let mut timeline = self
                    .drawing
                    .animation()
                    .ok_or("Select an existing frame.")?
                    .clone();
                let i = timeline.current();
                match change {
                    FrameAction::Duration(ms) => timeline.set_duration(i, ms)?,
                    FrameAction::Recapture => timeline.capture(i, &self.drawing)?,
                    FrameAction::Move(to) => timeline.reorder(i, to)?,
                    FrameAction::Delete => timeline.delete(i)?,
                    _ => unreachable!(),
                }
                self.drawing.set_animation(Some(timeline))?;
            }
        }
        if self.drawing.revision() != before {
            // Copied paths keep their IDs, but the same point can belong to a different cel.
            self.point = None;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn style(&mut self, delta: i8, blend: Option<Blend>) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let Some(i) = self.selected_layer() else {
            return Ok(());
        };
        let before = self.drawing.revision();
        let alpha = self.drawing.layer_opacity(i).unwrap();
        // A blend-only edit must preserve the exact fraction from an imported PSD.
        let alpha = if delta == 0 {
            alpha
        } else {
            ((alpha * 100.).round() + f32::from(delta)).clamp(0., 100.) / 100.
        };
        self.drawing.set_layer_style(
            i,
            alpha,
            blend.unwrap_or_else(|| self.drawing.layer_blend(i).unwrap()),
        )?;
        self.dirty |= self.drawing.revision() != before;
        Ok(())
    }

    pub fn construct(&mut self, kind: Shape, input: &str) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let values = input
            .split(',')
            .map(|n| n.trim().parse::<f32>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Enter numeric coordinates separated by commas.")?;
        let index = match (kind, values.as_slice()) {
            (Shape::Line, &[x0, y0, x1, y1]) => self.drawing.add_line(x0, y0, x1, y1)?,
            (Shape::Rectangle, &[x0, y0, x1, y1]) => self.drawing.add_rectangle(x0, y0, x1, y1)?,
            (Shape::Ellipse, &[cx, cy, rx, ry]) => self.drawing.add_ellipse(cx, cy, rx, ry)?,
            (Shape::Bezier, &[x0, y0, x1, y1, x2, y2, x3, y3]) => {
                self.drawing
                    .add_bezier((x0, y0), (x1, y1), (x2, y2), (x3, y3))?
            }
            _ => return Err("Enter the requested number of coordinates.".into()),
        };
        self.selected_id = self.drawing.layer_id(index).map(str::to_owned);
        self.point = None;
        self.tool = Tool::Brush;
        self.dirty = true;
        Ok(())
    }

    pub fn rename(&mut self, name: String) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let i = self.selected_layer().ok_or("Select a layer to rename.")?;
        let before = self.drawing.revision();
        self.drawing.rename_layer(i, name)?;
        self.dirty |= before != self.drawing.revision();
        Ok(())
    }

    pub fn edit_region(&mut self, region: Region) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        let i = self.paint_target().ok_or("Select a visible paint layer.")?;
        let before = self.drawing.revision();
        if let Some([dx, dy]) = region.offset {
            self.drawing.move_selection(i, region.rect, dx, dy)?;
        } else {
            self.drawing.cut_selection(i, region.rect)?;
        }
        self.dirty |= before != self.drawing.revision();
        Ok(())
    }

    pub fn edit_selection(
        &mut self,
        rect: [u32; 4],
        action: SelectionAction,
    ) -> Result<(), String> {
        if self.in_contact() {
            return Err("Finish the current stroke first.".into());
        }
        let i = self.paint_target().ok_or("Select a visible paint layer.")?;
        match action {
            SelectionAction::Transform(op) => {
                let before = self.drawing.revision();
                self.drawing.transform_selection(i, rect, op)?;
                self.dirty |= self.drawing.revision() != before;
            }
            SelectionAction::Copy => {
                let copy = self.drawing.duplicate_selection(i, rect)?;
                self.select_paint(copy);
            }
        }
        Ok(())
    }

    pub fn layer_enabled(&self, action: LayerAction) -> bool {
        if self.in_contact() {
            return false;
        }
        let Some(i) = self.selected_layer() else {
            return false;
        };
        let count = self.drawing.layer_count();
        match action {
            LayerAction::Pick(target) => target < count,
            LayerAction::Above | LayerAction::Raise => i + 1 < count,
            LayerAction::Below | LayerAction::Lower => i > 0,
            LayerAction::Toggle | LayerAction::Delete | LayerAction::Duplicate => true,
        }
    }

    pub fn layer(&mut self, action: LayerAction) -> Result<(), String> {
        if !self.layer_enabled(action) {
            return Ok(());
        }
        let i = self.selected_layer().unwrap();
        let revision = self.drawing.revision();
        let next = match action {
            LayerAction::Pick(target) => target,
            LayerAction::Duplicate => self.drawing.duplicate_layer(i)?,
            LayerAction::Above => i + 1,
            LayerAction::Below => i - 1,
            LayerAction::Toggle => {
                self.drawing.toggle_layer(i)?;
                i
            }
            LayerAction::Raise => {
                self.drawing.move_layer(i, i + 1)?;
                i + 1
            }
            LayerAction::Lower => {
                self.drawing.move_layer(i, i - 1)?;
                i - 1
            }
            LayerAction::Delete => {
                self.drawing.delete_layer(i)?;
                i.saturating_sub(1)
            }
        };
        self.selected_id = self.drawing.layer_id(next).map(str::to_owned);
        // Picking does not change the revision, so returning to a layer would revive its outline.
        if self.lasso.is_some() {
            self.lasso = Some(Lasso::default());
        }
        if self.selected_point().is_none() {
            self.point = None;
        }
        self.dirty |= self.drawing.revision() != revision;
        Ok(())
    }

    pub fn layer_label(&self, index: usize, tr: fn(&str) -> &str) -> String {
        let kind = if self.drawing.is_raster(index) {
            tr("Raster").to_owned()
        } else {
            format!("#{:06X}", self.drawing.layer_rgb(index).unwrap())
        };
        // A project name must not reorder the state or hide it beyond the menu edge.
        let mut chars = self.drawing.layer_name(index).unwrap().chars();
        let mut name: String = chars.by_ref().take(48).map(|c| {
            if c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
                ' '
            } else {
                c
            }
        }).collect();
        if chars.next().is_some() {
            name.push('…');
        }
        let state = if self.drawing.layer_visible(index) == Some(true) {
            "Visible"
        } else {
            "Hidden"
        };
        let mut label = format!(
            "{} {} {} {} · {name} · {kind} · {}",
            tr("Layer"),
            index + 1,
            tr("of"),
            self.drawing.layer_count(),
            tr(state)
        );
        let opacity = self.drawing.layer_opacity(index).unwrap();
        let blend = self.drawing.layer_blend(index).unwrap();
        if self.drawing.is_raster(index) || opacity != 1. || blend != Blend::Normal {
            label.push_str(&format!(
                " · {} {:.0}%",
                tr(&format!("{blend:?}")),
                opacity * 100.
            ));
        }
        let effects = self.drawing.adjustment_count(index);
        if effects > 0 {
            label.push_str(&format!(" · {} {effects}", tr("Effects")));
        }
        label
    }

    pub fn in_contact(&self) -> bool {
        self.active.is_some()
    }
    pub fn owns(&self, id: u32) -> bool {
        self.active == Some(id)
    }
    pub fn cancel(&mut self) {
        self.active = None;
        self.started = false;
        self.point_drag = None;
        self.drawing.cancel();
    }
    pub fn pointer(
        &mut self,
        id: u32,
        down: bool,
        up: bool,
        page: &Page,
        newest_first: &[Sample],
    ) -> Result<(), String> {
        if self.active.is_none() && down {
            if self.selected_point().is_some() {
                // Missing a handle must never start a new brush or eraser stroke.
                self.point_drag = newest_first
                    .iter()
                    .rev()
                    .find(|p| p.contact)
                    .and_then(|p| self.pick_point(page, p.x, p.y));
                if self.point_drag.is_none() {
                    return Ok(());
                }
            } else {
                self.point = None;
            }
            self.active = Some(id);
        }
        if !self.owns(id) {
            return Ok(());
        }
        if newest_first.iter().any(|p| p.canceled) {
            self.cancel();
            return Ok(());
        }
        if let Some(drag) = self.point_drag.take() {
            // Release packets can carry zero pressure and no contact. Only the
            // location belongs to the edit. Width belongs to the original path.
            let Some(p) = newest_first.first() else {
                self.cancel();
                return Ok(());
            };
            if drag.page != *page
                || (!up && !p.contact)
                || newest_first.iter().any(|p| p.pen_eraser)
            {
                self.cancel();
                return Ok(());
            }
            if up {
                self.active = None;
            }
            return self.drag_point(drag, page, p, up);
        }
        // Windows coalesces pen updates in reverse time order and includes the latest sample.
        for p in newest_first.iter().rev() {
            if !p.contact || p.pressure == Some(0) {
                continue;
            }
            // Capture continues over the hidden portion of a zoomed page.
            if !(0..page.client[0]).contains(&p.x) || !(0..page.client[1]).contains(&p.y) {
                return self.finish();
            }
            let x = p.x - page.x;
            let y = p.y - page.y;
            if !(0..page.width).contains(&x) || !(0..page.height).contains(&y) {
                // Stop at the page boundary so returning from the margin cannot draw a chord.
                return self.finish();
            }
            let x = x as f32 * self.drawing.width() as f32 / page.width as f32;
            let y = y as f32 * self.drawing.height() as f32 / page.height as f32;
            let pressure = p.pressure.map_or(0.5, |v| v.min(1024) as f32 / 1024.);
            if self.started {
                self.drawing
                    .push_pen(x, y, pressure, p.tilt[0] as f32, p.tilt[1] as f32);
            } else {
                match self.tool {
                    Tool::StrokeEraser => self.drawing.begin_erase(x, y),
                    Tool::Brush if p.pen_eraser => self.drawing.begin_erase(x, y),
                    Tool::Brush => self.drawing.begin_smoothed(x, y, pressure, self.smoothing),
                    mode => {
                        let Some(i) = self.paint_target() else {
                            self.cancel();
                            return Err(
                                "Select a visible raster layer or add one with Ctrl+N.".into()
                            );
                        };
                        let options = PaintOptions {
                            erase: mode == Tool::PixelEraser || p.pen_eraser,
                            ..self.options
                        };
                        if matches!(mode, Tool::Fill | Tool::FillVisible) && !p.pen_eraser {
                            // A fill is a single edit. Ignore all later samples until the next down.
                            self.active = None;
                            let before = self.drawing.revision();
                            let (x, y) = (x as u32, y as u32);
                            let visible = mode == Tool::FillVisible;
                            let flood = FloodOptions {
                                tolerance: self.tolerance,
                                gap: self.gap,
                                expand: self.expand,
                            };
                            match (visible, flood == FloodOptions::default()) {
                                (true, true) => self.drawing.fill_visible(i, x, y, options)?,
                                (false, true) => self.drawing.fill_raster(i, x, y, options)?,
                                _ => self.drawing.fill_region(i, x, y, visible, flood, options)?,
                            }
                            self.dirty |= self.drawing.revision() != before;
                            return Ok(());
                        }
                        let result = match mode {
                            Tool::Mixer(settings) if !p.pen_eraser => {
                                self.drawing
                                    .begin_mixer(i, x, y, options.alpha_lock, settings)
                            }
                            Tool::Smudge if !p.pen_eraser => {
                                self.drawing.begin_smudge(i, x, y, pressure, options)
                            }
                            Tool::WebSmudge if !p.pen_eraser => {
                                self.drawing.begin_web_smudge(i, x, y, options, 0.25)
                            }
                            Tool::DynamicPaint(dynamics) if !p.pen_eraser => {
                                self.drawing.begin_preset(
                                    i,
                                    [x, y, pressure, p.tilt[0] as f32, p.tilt[1] as f32],
                                    options,
                                    dynamics,
                                )
                            }
                            _ => self.drawing.begin_raster(i, x, y, pressure, options),
                        };
                        if let Err(error) = result {
                            self.cancel();
                            return Err(error);
                        }
                    }
                }
                self.started = true;
            }
        }
        if up {
            self.finish()?;
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Result<(), String> {
        // Only the owning pointer's release may commit a dragged handle.
        self.point_drag = None;
        self.active = None;
        if self.started {
            self.started = false;
            let revision = self.drawing.revision();
            let before = self.drawing.layer_count();
            if !self.drawing.end() {
                return Err(
                    "Preview limit reached. The stroke was discarded. Undo or erase ink to free space, or try a shorter stroke."
                        .into(),
                );
            }
            if self.drawing.layer_count() > before {
                self.selected_id = self.drawing.layer_id(before).map(str::to_owned);
            }
            self.dirty |= revision != self.drawing.revision();
        }
        Ok(())
    }
    pub fn history(&mut self, redo: bool) {
        if self.in_contact() {
            if !redo {
                self.cancel();
            }
            return;
        }
        // Deleting a frame can replace its cel without moving the selected index.
        let frame = |drawing: &Drawing| drawing.animation().map(|t| (t.current(), t.frame_count()));
        let before = frame(&self.drawing);
        self.dirty |= if redo {
            self.drawing.redo()
        } else {
            self.drawing.undo()
        };
        if before != frame(&self.drawing) {
            self.point = None;
        }
    }
    pub fn read_input(path: &Path) -> Result<Vec<u8>, String> {
        const LIMIT: u64 = 16 * 1024 * 1024;
        let mut data = Vec::new();
        File::open(path)
            .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut data))
            .map_err(|e| format!("Cannot open {}. {e}", path.display()))?;
        if data.len() as u64 > LIMIT {
            return Err("Choose a file no larger than 16 MiB.".into());
        }
        Ok(data)
    }
    fn read(path: &Path) -> Result<Self, String> {
        let data = Self::read_input(path)?;
        let drawing = if data.starts_with(b"8BPS") {
            Drawing::decode_psd(&data)
        } else {
            Drawing::decode(&data)
        }
        .map_err(|e| format!("Cannot open {}. {e}", path.display()))?;
        Ok(Self::new(drawing))
    }
    pub fn brush(&mut self, rgb: u32, size: f32) -> Result<(), String> {
        self.drawing.set_brush(rgb, size)?;
        if self.tool == Tool::StrokeEraser {
            self.tool = Tool::Brush;
        }
        Ok(())
    }
    fn read_back(file: &mut File, data: &[u8]) -> io::Result<Vec<u8>> {
        file.rewind()?;
        let mut saved = Vec::with_capacity(data.len());
        file.take(data.len() as u64 + 1).read_to_end(&mut saved)?;
        if saved != data {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Copy differs from the written bytes",
            ));
        }
        Ok(saved)
    }
    fn verify_copy(&self, file: &mut File, data: &[u8], format: Format) -> io::Result<()> {
        let saved = Self::read_back(file, data)?;
        if format == Format::Psd {
            let copy = Drawing::decode_psd(&saved)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            let original = &self.drawing;
            if (original.width(), original.height(), original.layer_count())
                != (copy.width(), copy.height(), copy.layer_count())
                || (0..original.layer_count()).any(|i| {
                    original.layer_name(i) != copy.layer_name(i)
                        || original.layer_visible(i) != copy.layer_visible(i)
                        || original.layer_blend(i) != copy.layer_blend(i)
                        || original.layer_opacity(i).map(|a| (a * 255.).round() / 255.)
                            != copy.layer_opacity(i)
                        || original.layer_pixels(i) != copy.layer_pixels(i)
                })
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Reopened PSD layers differ from the drawing",
                ));
            }
        }
        if format != Format::Project {
            return Ok(());
        }
        let reopened =
            Drawing::decode(&saved).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if !self.drawing.matches_project(&reopened) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Reopened copy differs from this drawing",
            ));
        }
        Ok(())
    }
    pub fn save_copy(&mut self, path: &Path) -> Result<(), String> {
        self.write(path, Format::Project)?;
        self.dirty = false;
        Ok(())
    }
    pub fn write(&self, path: &Path, format: Format) -> Result<(), String> {
        let data = match format {
            Format::Project => {
                Self::crow_path(path, "drawing")?;
                self.drawing.encode()?
            }
            Format::Png => self.drawing.png()?,
            Format::Svg => self.drawing.svg()?,
            Format::TransparentPng => self.drawing.transparent_png()?,
            Format::Jpeg => self.drawing.jpeg()?,
            Format::Gif => self.drawing.gif()?,
            Format::AnimatedGif => self.drawing.animated_gif()?,
            Format::AnimatedPng => self.drawing.animated_png()?,
            Format::SelectionPng(rect) => self
                .drawing
                .copy_selection_png(self.selected_layer().ok_or("Select a layer.")?, rect)?,
            Format::Webp => self.drawing.webp()?,
            Format::Tiff => self.drawing.tiff()?,
            Format::Pdf => self.drawing.pdf()?,
            Format::TimelinePdf => self.drawing.animation_pdf()?,
            Format::Psd => self.drawing.encode_psd()?,
        };
        Self::write_new(path, &data, |file| self.verify_copy(file, &data, format))
    }

    pub fn lettering_input(units: &[u16]) -> Result<String, String> {
        // Rich Edit returns paragraph breaks as CR or CRLF. The web editor uses LF.
        let text = String::from_utf16(units).map_err(|e| e.to_string())?;
        Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
    }

    pub fn lettering_copy(
        path: &Path,
        source: &[u8],
        layer: &TextLayerInfo,
        input: &str,
    ) -> Result<(), String> {
        Self::crow_path(path, "lettering")?;
        let mut lettering = Lettering::open(source, &layer.board_id, &layer.layer_id)?;
        lettering.select(0..lettering.text().len())?;
        lettering.replace_selection(input)?;
        let data = lettering.export()?;
        Self::write_new(path, &data, |file| Self::read_back(file, &data).map(drop))
    }

    pub fn smart_copy(path: &Path, copy: &crossdraw_engine::SmartPng) -> Result<(), String> {
        Self::crow_path(path, "embedded PNG")?;
        let data = copy.export()?;
        Self::write_new(path, &data, |file| Self::read_back(file, &data).map(drop))
    }

    pub fn visibility_copy(
        path: &Path,
        copy: &crossdraw_engine::LayerVisibility,
    ) -> Result<(), String> {
        Self::crow_path(path, "layer")?;
        let data = copy.save()?;
        Self::write_new(path, &data, |file| Self::read_back(file, &data).map(drop))
    }

    pub fn mask_copy(path: &Path, mask: &MaskCopy) -> Result<(), String> {
        Self::crow_path(path, "mask")?;
        let data = mask.save()?;
        Self::write_new(path, &data, |file| Self::read_back(file, &data).map(drop))
    }

    pub fn project_copy(path: &Path, kind: &str, data: &[u8]) -> Result<(), String> {
        Self::crow_path(path, kind)?;
        Self::write_new(path, data, |file| Self::read_back(file, data).map(drop))
    }

    fn crow_path(path: &Path, copy: &str) -> Result<(), String> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("crow"))
        {
            return Err(format!("Choose a new .crow file for the {copy} copy."));
        }
        Ok(())
    }

    fn write_new(
        path: &Path,
        data: &[u8],
        verify: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> Result<(), String> {
        // On NTFS, CREATE_NEW can create a stream on an existing file.
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().contains(':'))
        {
            return Err("Choose a new file name without a colon.".into());
        }
        // A failed save must never truncate a previous drawing.
        let mut options = File::options();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        options
            .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
            .share_mode(0);
        let mut file = options.open(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "Choose a new file name for the copy.".to_owned()
            } else {
                e.to_string()
            }
        })?;
        // An interrupted process cannot clean up a half-written copy. Let the
        // exclusive handle delete it on close until readback has succeeded.
        #[cfg(windows)]
        let disposition = |file: &File, delete: bool| -> io::Result<()> {
            let info = FILE_DISPOSITION_INFO { DeleteFile: delete };
            let ok = unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileDispositionInfo,
                    std::ptr::from_ref(&info).cast(),
                    std::mem::size_of_val(&info) as u32,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        };
        #[cfg(windows)]
        disposition(&file, true).map_err(|e| {
            format!(
                "Save stopped before writing. Cannot protect empty copy at {} ({e}).",
                path.display()
            )
        })?;
        if let Err(error) = file
            .write_all(data)
            .and_then(|()| file.sync_all())
            .and_then(|()| verify(&mut file))
        {
            drop(file);
            #[cfg(not(windows))]
            if let Err(cleanup) = std::fs::remove_file(path) {
                return Err(format!(
                    "Save failed ({error}). Could not remove incomplete copy at {} ({cleanup}).",
                    path.display()
                ));
            }
            return Err(format!(
                "Save failed ({error}). The incomplete copy was removed."
            ));
        }
        #[cfg(windows)]
        disposition(&file, false).map_err(|e| format!("Cannot keep the verified copy. {e}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "ink-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn session(&self) -> Session {
            Session {
                editor: editor(),
                recovered: false,
                recovery: Recovery::open(&self.0).unwrap(),
                view_path: self.0.join("view.json"),
                view_warning: None,
            }
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn sample(x: i32, p: u32) -> Sample {
        Sample {
            x,
            y: 40,
            pressure: Some(p),
            tilt: [0, 0],
            contact: true,
            pen_eraser: false,
            canceled: false,
        }
    }
    fn editor() -> Editor {
        Editor::new(Drawing::new(64, 32).unwrap())
    }

    #[test]
    fn linked_refresh_needs_an_explicit_matching_file_and_keeps_undo_on_rejection(
    ) -> Result<(), String> {
        use crate::linked::Linked;
        let dir = Sandbox::new();
        let source = include_bytes!("../../fixtures/linked.crow");
        let png = include_bytes!("../../fixtures/harbor.png");
        let mut linked = Linked::open(source)?;
        assert_eq!(linked.layers.len(), 1);
        assert_eq!(linked.layers[0].1, "harbor.png");
        assert!(!linked.modified());
        assert!(linked.select(1).is_err());
        linked.select(0)?;
        let old = linked.rgba()?;
        let path = dir.0.join("harbor.png");
        let wrong = dir.0.join("Harbor.png");
        assert_eq!(
            linked.replace(&wrong).unwrap_err(),
            "Select the named PNG source"
        );
        std::fs::write(&path, png).unwrap();
        assert!(linked.replace(&path)?);
        let current = linked.rgba()?;
        assert_ne!(old, current);
        assert!(!linked.replace(&path)?);
        assert_eq!(linked.history(), (1, 0));
        assert_eq!(linked.step(false), Some(0));
        assert_eq!(linked.rgba()?, old);
        std::fs::write(&path, Drawing::new(12, 64)?.png()?).unwrap();
        assert!(linked.replace(&path).is_err());
        std::fs::write(&path, b"broken").unwrap();
        assert!(linked.replace(&path).is_err());
        assert_eq!(linked.history(), (0, 1));
        assert!(!linked.modified());
        assert_eq!(linked.step(true), Some(0));
        // Saving uses the validated cache even if the external file is gone.
        std::fs::remove_file(&path).unwrap();
        let output = dir.0.join("refreshed.crow");
        assert!(linked.save(&path).is_err());
        linked.save(&output)?;
        assert!(linked.save(&output).is_err());
        let saved = Editor::read_input(&output)?;
        assert_eq!(Linked::open(&saved)?.rgba()?, current);
        let expected = crossdraw_engine::refresh_linked_png(
            source,
            &linked.layers[0].0.layer_id,
            "harbor.png",
            png,
        )?;
        assert_eq!(saved, expected);
        assert!(Linked::open(include_bytes!("../../fixtures/embedded.crow")).is_err());
        Ok(())
    }

    #[test]
    fn split_copy_keeps_the_original_curve_editable_and_refuses_overwrite() -> Result<(), String> {
        use crossdraw_engine::{list_cubic_segments, CubicHandles, Handle};
        let dir = Sandbox::new();
        let source = include_bytes!("../../fixtures/curves.crow");
        let original = dir.0.join("original.crow");
        let regular = dir.0.join("regular.crow");
        let split = dir.0.join("split.crow");
        std::fs::write(&original, source).unwrap();
        let segments = list_cubic_segments(source)?;
        let s = &segments[0];
        let mut handles =
            CubicHandles::open(source, &s.board_id, &s.layer_id, &s.path_id, s.segment)?;
        handles.set(Handle::Control1, 240., 160.)?;
        assert!(Editor::project_copy(&original, "curve", &handles.subdivide()?).is_err());
        assert!(
            Editor::project_copy(&split.with_extension("txt"), "curve", &handles.subdivide()?)
                .is_err()
        );
        Editor::project_copy(&split, "curve", &handles.subdivide()?)?;
        assert!(handles.undo());
        assert_eq!(handles.save()?, source);
        assert!(handles.redo());
        Editor::project_copy(&regular, "curve", &handles.save()?)?;
        assert_eq!(Editor::read_input(&original)?, source);
        assert_eq!(Editor::read_input(&regular)?, handles.save()?);
        let parts = list_cubic_segments(&Editor::read_input(&split)?)?;
        assert_eq!(parts.len(), segments.len() + 1);
        let [a, b, c] = [handles.point(Handle::Control1), s.points[1], s.points[2]];
        let start = handles.start()?;
        let half = std::array::from_fn(|i| (start[i] + 3. * a[i] + 3. * b[i] + c[i]) / 8.);
        assert_eq!(parts[0].points[2], half);
        assert_eq!(parts[1].points[2], c);
        assert_eq!(parts[2].points, segments[1].points);
        Ok(())
    }

    #[test]
    fn embedded_png_copy_saves_both_boards_without_changing_the_session() -> Result<(), String> {
        use crossdraw_engine::{list_smart_objects, SmartPng};
        let dir = Sandbox::new();
        let mut session = dir.session();
        session.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(8, 400)]))?;
        let active = session.editor.drawing.pixels().to_vec();
        let source = include_bytes!("../../fixtures/embedded.crow");
        let layers = list_smart_objects(source)?;
        assert_eq!(layers.len(), 2);
        assert_ne!(layers[0].board_id, layers[1].board_id);
        assert_eq!(layers[0].name, layers[1].name);
        let mut copy = SmartPng::open(source, &layers[0].layer_id)?;
        let first = Drawing::new(2, 2)?.png()?;
        let second = Drawing::new(2, 2)?.transparent_png()?;
        assert!(copy.replace_png(&first)?);
        let white = copy.rgba()?;
        copy.select(1)?;
        assert!(copy.replace_png(&second)?);
        let clear = copy.rgba()?;
        assert_ne!(white, clear);
        copy.select(0)?;
        assert!(copy.undo());
        assert!(copy.replace_png(&Drawing::new(3, 2)?.png()?).is_err());
        copy.select(1)?;
        assert!(copy.undo());
        assert_eq!(copy.export()?, source);
        for index in [1, 0] {
            copy.select(index)?;
            assert!(copy.redo());
        }
        let file = dir.0.join("source.crow");
        std::fs::write(&file, source).unwrap();
        assert!(Editor::smart_copy(&file, &copy).is_err());
        assert_eq!(Editor::read_input(&file)?, source);
        assert!(Editor::smart_copy(&file.with_extension("png"), &copy).is_err());
        let saved = dir.0.join("edited.crow");
        Editor::smart_copy(&saved, &copy)?;
        let bytes = Editor::read_input(&saved)?;
        let mut reopened = SmartPng::open(&bytes, &layers[1].layer_id)?;
        assert_eq!(reopened.rgba()?, clear);
        reopened.select(0)?;
        assert_eq!(reopened.rgba()?, white);
        assert!(!reopened.can_undo() && !reopened.can_redo());
        assert!(session.editor.dirty);
        assert_eq!(session.recovery.restore()?.unwrap().pixels(), active);
        Ok(())
    }

    #[test]
    fn png_paste_and_adjustments_preserve_source_and_recover_edits() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let mut source = Drawing::new(2, 1)?;
        source.set_brush(0x123456, 12.)?;
        source.begin(0., 0., 1.);
        assert!(source.end());
        let png = source.transparent_png()?;
        assert!(s.edit(|e| e.paste(&png[..png.len() / 2])).is_err());
        assert!(!s.editor.dirty);
        s.edit(|e| e.paste(&png))?;
        assert_eq!(s.editor.paint_target(), Some(0));
        assert_eq!(s.editor.tool, Tool::Paint);
        let base = s.editor.drawing.pixels().to_vec();
        assert_eq!(&base[..8], source.pixels());
        s.editor.history(false);
        assert_eq!(s.editor.drawing.layer_count(), 0);
        s.editor.history(true);
        assert_eq!(s.editor.drawing.pixels(), base);
        s.save_copy(&dir.0.join("placed.crow"))?;
        s.edit(|e| e.adjustment(Some(Adjustment::Invert)))?;
        assert!(s.editor.dirty);
        assert_eq!(s.editor.drawing.adjustment_count(0), 1);
        let edited = s.editor.drawing.pixels().to_vec();
        assert_ne!(edited, base);
        assert_eq!(s.recovery.restore()?.unwrap().pixels(), edited);
        s.editor.history(false);
        assert_eq!(s.editor.drawing.pixels(), base);
        s.editor.history(true);
        assert_eq!(s.editor.drawing.pixels(), edited);
        s.edit(|e| e.adjustment(None))?;
        for effect in [
            Adjustment::Desaturate,
            Adjustment::Threshold { value: 128. },
            Adjustment::Posterize { levels: 4 },
            Adjustment::BrightnessContrast {
                brightness: 10.,
                contrast: -10.,
            },
        ] {
            s.edit(|e| e.adjustment(Some(effect)))?;
        }
        let full = s.editor.drawing.pixels().to_vec();
        let rev = s.editor.drawing.revision();
        assert!(s.edit(|e| e.adjustment(Some(Adjustment::Invert))).is_err());
        assert_eq!(s.editor.drawing.revision(), rev);
        assert_eq!(s.editor.drawing.pixels(), full);
        let copy = dir.0.join("adjusted.crow");
        s.save_copy(&copy)?;
        let reopened = Editor::read(&copy)?;
        assert_eq!(reopened.drawing.adjustment_count(0), 4);
        assert!(reopened.drawing.matches_project(&s.editor.drawing));
        s.edit(|e| e.adjustment(None))?;
        assert_eq!(s.editor.drawing.pixels(), base);
        s.editor.history(false);
        assert_eq!(s.editor.drawing.adjustment_count(0), 4);
        assert_eq!(source.transparent_png()?, png);
        Ok(())
    }

    #[test]
    fn vibrance_and_exposure_undo_redo_recover_and_reopen() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let mut source = Drawing::new(2, 1)?;
        source.set_brush(0x2a6b9c, 12.)?;
        source.begin(0., 0., 1.);
        assert!(source.end());
        let png = source.transparent_png()?;
        s.edit(|e| e.paste(&png))?;
        s.save_copy(&dir.0.join("base.crow"))?;
        let base = s.editor.drawing.pixels().to_vec();
        let mut results = Vec::new();
        for (name, effect) in [
            (
                "vibrance",
                Adjustment::Vibrance {
                    amount: 50.,
                    saturation: 0.,
                },
            ),
            (
                "exposure-up",
                Adjustment::Exposure {
                    exposure: 1.,
                    offset: 0.,
                    gamma: 1.,
                },
            ),
            (
                "exposure-down",
                Adjustment::Exposure {
                    exposure: -1.,
                    offset: 0.,
                    gamma: 1.,
                },
            ),
        ] {
            assert!(!s.editor.dirty, "{name}");
            assert_eq!(s.editor.drawing.adjustment_count(0), 0, "{name}");
            assert_eq!(s.editor.drawing.pixels(), base, "{name}");
            s.edit(|e| e.adjustment(Some(effect)))?;
            assert!(s.editor.dirty, "{name}");
            assert_eq!(s.editor.drawing.adjustment_count(0), 1, "{name}");
            let edited = s.editor.drawing.pixels().to_vec();
            assert_ne!(edited, base, "{name}");
            assert_eq!(s.recovery.restore()?.unwrap().pixels(), edited, "{name}");
            s.editor.history(false);
            assert_eq!(s.editor.drawing.adjustment_count(0), 0, "{name}");
            assert_eq!(s.editor.drawing.pixels(), base, "{name}");
            s.editor.history(true);
            assert_eq!(s.editor.drawing.adjustment_count(0), 1, "{name}");
            assert_eq!(s.editor.drawing.pixels(), edited, "{name}");
            let copy = dir.0.join(format!("{name}.crow"));
            s.save_copy(&copy)?;
            let reopened = Editor::read(&copy)?;
            assert_eq!(reopened.drawing.adjustment_count(0), 1, "{name}");
            assert!(
                reopened.drawing.matches_project(&s.editor.drawing),
                "{name}"
            );
            assert_eq!(reopened.drawing.pixels(), edited, "{name}");
            s.edit(|e| e.adjustment(None))?;
            s.save_copy(&dir.0.join(format!("{name}-cleared.crow")))?;
            results.push(edited);
        }
        // Each choice must reach the engine with its own parameters.
        assert_ne!(results[0], results[1]);
        assert_ne!(results[0], results[2]);
        assert_ne!(results[1], results[2]);
        Ok(())
    }

    #[test]
    fn photo_filter_and_shadow_highlight_presets_edit_undo_recover_and_reopen() -> Result<(), String>
    {
        let dir = Sandbox::new();
        let mut s = dir.session();
        // One dark and one light pixel, so both shadow and highlight weights are exercised.
        let mut source = Drawing::new(2, 1)?;
        source.add_raster("Tones".into(), vec![20, 30, 40, 255, 230, 220, 200, 255])?;
        let png = source.transparent_png()?;
        s.edit(|e| e.paste(&png))?;
        assert!(s.editor.drawing.is_raster(0));
        s.save_copy(&dir.0.join("tones.crow"))?;
        let base = s.editor.drawing.pixels().to_vec();
        assert_eq!(&base[..8], [20u8, 30, 40, 255, 230, 220, 200, 255]);
        // Expected values follow color-adjust.ts. Photo Filter mixes 25% toward #ec8a00 then
        // rescales to the source luminance; shadow/highlight lifts by up to 80 * 25%.
        for (name, effect, expected) in [
            (
                "photo-filter",
                WARM_PHOTO_FILTER,
                [36u8, 28, 15, 255, 252, 217, 163, 255],
            ),
            (
                "shadow-highlight",
                SHADOW_HIGHLIGHT,
                [34u8, 44, 54, 255, 217, 207, 187, 255],
            ),
        ] {
            assert!(!s.editor.dirty, "{name}");
            assert_eq!(s.editor.drawing.adjustment_count(0), 0, "{name}");
            s.edit(|e| e.adjustment(Some(effect)))?;
            assert!(s.editor.dirty, "{name}");
            assert_eq!(s.editor.drawing.adjustment_count(0), 1, "{name}");
            let edited = s.editor.drawing.pixels().to_vec();
            assert_eq!(&edited[..8], expected, "{name}");
            assert_eq!(s.recovery.restore()?.unwrap().pixels(), edited, "{name}");
            s.editor.history(false);
            assert_eq!(s.editor.drawing.adjustment_count(0), 0, "{name}");
            assert_eq!(s.editor.drawing.pixels(), base, "{name}");
            s.editor.history(true);
            assert_eq!(s.editor.drawing.adjustment_count(0), 1, "{name}");
            assert_eq!(s.editor.drawing.pixels(), edited, "{name}");
            let copy = dir.0.join(format!("{name}.crow"));
            s.save_copy(&copy)?;
            let reopened = Editor::read(&copy)?;
            assert_eq!(reopened.drawing.adjustment_count(0), 1, "{name}");
            assert!(
                reopened.drawing.matches_project(&s.editor.drawing),
                "{name}"
            );
            assert_eq!(reopened.drawing.pixels(), edited, "{name}");
            s.edit(|e| e.adjustment(None))?;
            assert_eq!(s.editor.drawing.pixels(), base, "{name}");
            s.save_copy(&dir.0.join(format!("{name}-cleared.crow")))?;
        }
        s.edit(|e| e.adjustment(Some(Adjustment::Invert)))?;
        let inverted = s.editor.drawing.pixels().to_vec();
        s.edit(|e| e.adjustment(Some(WARM_PHOTO_FILTER)))?;
        s.edit(|e| e.adjustment(Some(SHADOW_HIGHLIGHT)))?;
        assert_eq!(s.editor.drawing.adjustment_count(0), 3);
        let stacked = s.editor.drawing.pixels().to_vec();
        assert_eq!(s.recovery.restore()?.unwrap().pixels(), stacked);
        let copy = dir.0.join("stacked.crow");
        s.save_copy(&copy)?;
        let reopened = Editor::read(&copy)?;
        assert_eq!(reopened.drawing.adjustment_count(0), 3);
        assert_eq!(reopened.drawing.pixels(), stacked);
        s.editor.history(false);
        s.editor.history(false);
        assert_eq!(s.editor.drawing.adjustment_count(0), 1);
        assert_eq!(s.editor.drawing.pixels(), inverted);
        s.editor.history(true);
        s.editor.history(true);
        assert_eq!(s.editor.drawing.pixels(), stacked);
        s.edit(|e| e.adjustment(Some(WARM_PHOTO_FILTER)))?;
        let revision = s.editor.drawing.revision();
        assert!(s.edit(|e| e.adjustment(Some(SHADOW_HIGHLIGHT))).is_err());
        assert_eq!(s.editor.drawing.revision(), revision);
        assert!(s.save_copy(&copy).is_err());
        assert_eq!(Editor::read(&copy)?.drawing.pixels(), stacked);
        Ok(())
    }

    #[test]
    fn black_white_prompt_parses_strictly_and_starts_neutral() {
        let bw = |v: [f64; 6]| Adjustment::BlackWhite {
            reds: v[0],
            yellows: v[1],
            greens: v[2],
            cyans: v[3],
            blues: v[4],
            magentas: v[5],
        };
        assert_eq!(parse_black_white(BLACK_WHITE_DEFAULTS), Ok(bw([0.; 6])));
        assert_eq!(
            parse_black_white("40 60 40 60 20 80"),
            Ok(bw([40., 60., 40., 60., 20., 80.]))
        );
        assert_eq!(
            parse_black_white(" -200\t300\n0 +12.5 .5 -0.25 "),
            Ok(bw([-200., 300., 0., 12.5, 0.5, -0.25]))
        );
        for bad in [
            "",
            "40 60 40 60 20",
            "40 60 40 60 20 80 0",
            "40,60,40,60,20,80",
            "300.001 0 0 0 0 0",
            "0 0 0 0 0 -200.5",
            "inf 0 0 0 0 0",
            "NaN 0 0 0 0 0",
            "1e2 0 0 0 0 0",
            "0x10 0 0 0 0 0",
            "-- 0 0 0 0 0",
            "1-2 0 0 0 0 0",
        ] {
            assert_eq!(
                parse_black_white(bad),
                Err(BLACK_WHITE_ERROR.into()),
                "{bad}"
            );
        }
    }

    #[test]
    fn custom_black_white_undo_recover_and_reopen_exactly() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let mut source = Drawing::new(2, 1)?;
        source.add_raster("Tones".into(), vec![20, 30, 40, 255, 230, 220, 200, 255])?;
        let png = source.transparent_png()?;
        s.edit(|e| e.paste(&png))?;
        s.save_copy(&dir.0.join("tones.crow"))?;
        let base = s.editor.drawing.pixels().to_vec();
        // Expected greys follow applyBlackWhiteMixer: the dark pixel sits halfway between
        // cyan and blue, the light one two thirds of the way from red to yellow.
        for (name, input, expected) in [
            (
                "neutral",
                BLACK_WHITE_DEFAULTS,
                [29u8, 29, 29, 255, 221, 221, 221, 255],
            ),
            (
                "positive",
                "40 60 40 60 20 80",
                [33u8, 33, 33, 255, 229, 229, 229, 255],
            ),
            (
                "custom",
                "300 -200 300 -200 300 -200",
                [34u8, 34, 34, 255, 216, 216, 216, 255],
            ),
        ] {
            let effect = parse_black_white(input)?;
            assert!(!s.editor.dirty, "{name}");
            s.edit(|e| e.adjustment(Some(effect)))?;
            assert!(s.editor.dirty, "{name}");
            assert_eq!(s.editor.drawing.adjustment(0, 0), Some(effect), "{name}");
            let edited = s.editor.drawing.pixels().to_vec();
            assert_eq!(&edited[..8], expected, "{name}");
            assert_eq!(s.recovery.restore()?.unwrap().pixels(), edited, "{name}");
            s.editor.history(false);
            assert_eq!(s.editor.drawing.adjustment_count(0), 0, "{name}");
            assert_eq!(s.editor.drawing.pixels(), base, "{name}");
            s.editor.history(true);
            assert_eq!(s.editor.drawing.adjustment(0, 0), Some(effect), "{name}");
            assert_eq!(s.editor.drawing.pixels(), edited, "{name}");
            let copy = dir.0.join(format!("{name}.crow"));
            s.save_copy(&copy)?;
            let reopened = Editor::read(&copy)?;
            assert_eq!(reopened.drawing.adjustment_count(0), 1, "{name}");
            assert_eq!(reopened.drawing.adjustment(0, 0), Some(effect), "{name}");
            assert!(
                reopened.drawing.matches_project(&s.editor.drawing),
                "{name}"
            );
            assert_eq!(reopened.drawing.pixels(), edited, "{name}");
            s.edit(|e| e.adjustment(None))?;
            assert_eq!(s.editor.drawing.pixels(), base, "{name}");
            s.save_copy(&dir.0.join(format!("{name}-cleared.crow")))?;
        }
        Ok(())
    }

    #[test]
    fn independent_cels_and_current_frame_survive_restart_history_and_reopen() -> Result<(), String>
    {
        use FrameAction::*;
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(10, 1024)]))?;
        let first = s.editor.drawing.pixels().to_vec();
        s.edit(|e| e.frame(Capture(250)))?;
        s.edit(|e| e.frame(Copy))?;
        assert_eq!(s.editor.drawing.animation().unwrap().current(), 1);
        assert_eq!(s.editor.drawing.frame_pixels(1)?, first);
        assert_eq!(
            s.editor.frame_label(|s| s).as_deref(),
            Some("Frame 2/2 · Independent cel · 250.0 ms")
        );
        s.edit(|e| e.pointer(2, true, true, &e.page(64, 64), &[sample(46, 1024)]))?;
        let second = s.editor.drawing.pixels().to_vec();
        assert_ne!(first, second);
        assert_eq!(s.editor.drawing.frame_pixels(0)?, first);
        s.edit(|e| e.frame(Select(0)))?;
        assert_eq!(s.editor.drawing.pixels(), first);
        drop(s);
        let (mut s, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert!(s.recovered && s.editor.dirty);
        assert_eq!(s.editor.drawing.pixels(), first);
        assert_eq!(s.editor.drawing.frame_pixels(1)?, second);
        for (redo, index, count, pixels) in [
            (false, 1, 2, &second),
            (false, 1, 2, &first),
            (false, 0, 1, &first),
            (true, 1, 2, &first),
            (true, 1, 2, &second),
            (true, 0, 2, &first),
        ] {
            s.edit(|e| {
                e.history(redo);
                Ok(())
            })?;
            let t = s.editor.drawing.animation().unwrap();
            assert_eq!((t.current(), t.frame_count()), (index, count));
            assert_eq!(s.editor.drawing.pixels(), pixels);
        }
        s.edit(|e| e.frame(Clear))?;
        assert_eq!(s.editor.frame_label(|s| s), None);
        assert_eq!(s.editor.drawing.pixels(), first);
        s.edit(|e| {
            e.history(false);
            Ok(())
        })?;
        assert_eq!(s.editor.drawing.frame_pixels(1)?, second);
        let project = dir.0.join("cels.crow");
        s.save_copy(&project)?;
        assert!(!s.editor.dirty);
        let mut opened = Editor::read(&project)?;
        assert!(opened.drawing.matches_project(&s.editor.drawing));
        assert_eq!(opened.drawing.frame_pixels(0)?, first);
        assert_eq!(opened.drawing.frame_pixels(1)?, second);
        opened.frame(Select(0))?;
        assert!(!opened.dirty);
        opened.frame(Select(1))?;
        assert!(opened.dirty);
        assert_eq!(opened.drawing.pixels(), second);
        opened.frame(Capture(100))?;
        assert_eq!(
            opened.frame_label(|s| s).as_deref(),
            Some("Frame 3/3 · Shared by 2 frames · 100.0 ms")
        );
        assert_eq!(opened.selected_layer(), Some(0));
        opened.layer(LayerAction::Pick(1))?;
        opened.layer(LayerAction::Toggle)?;
        assert_eq!(opened.drawing.pixels(), first);
        assert_eq!(opened.drawing.frame_pixels(2)?, second);
        Ok(())
    }

    #[test]
    fn timing_recapture_reorder_and_delete_follow_the_selected_cel() -> Result<(), String> {
        use FrameAction::*;
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(14, 1024)]))?;
        let first = s.editor.drawing.pixels().to_vec();
        s.edit(|e| e.frame(Capture(250)))?;
        assert!(s.edit(|e| e.frame(Delete)).is_err());
        s.edit(|e| e.frame(Copy))?;
        s.edit(|e| e.frame(Duration(540.)))?;
        assert!(s.edit(|e| e.frame(Duration(f64::NAN))).is_err());
        assert!(s.edit(|e| e.frame(Move(2))).is_err());
        assert_eq!(
            s.editor.drawing.animation().unwrap().duration(1),
            Some(540.)
        );
        s.edit(|e| e.style(-10, None))?;
        let faded = s.editor.drawing.pixels().to_vec();
        assert_ne!(first, faded);
        assert_eq!(s.editor.drawing.frame_pixels(1)?, first);
        s.edit(|e| e.frame(Recapture))?;
        assert_eq!(s.editor.drawing.frame_pixels(1)?, faded);
        s.edit(|e| e.layer(LayerAction::Toggle))?;
        let blank = s.editor.drawing.pixels().to_vec();
        assert_ne!(faded, blank);
        s.edit(|e| e.frame(Recapture))?;
        assert_eq!(s.editor.drawing.frame_pixels(1)?, blank);
        s.edit(|e| {
            e.history(false);
            Ok(())
        })?;
        assert_eq!(s.editor.drawing.frame_pixels(1)?, faded);
        s.edit(|e| e.frame(Move(0)))?;
        assert_eq!(s.editor.drawing.frame_pixels(0)?, faded);
        assert_eq!(s.editor.drawing.frame_pixels(1)?, first);
        assert_eq!(s.editor.drawing.animation().unwrap().current(), 0);
        s.edit(|e| e.frame(Delete))?;
        assert_eq!(s.editor.drawing.pixels(), first);
        drop(s);
        let (mut s, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert_eq!(s.editor.drawing.frame_count(), 1);
        s.edit(|e| {
            e.history(false);
            Ok(())
        })?;
        assert_eq!(s.editor.drawing.pixels(), blank);
        assert_eq!(s.editor.drawing.frame_pixels(0)?, faded);
        s.edit(|e| {
            e.history(false);
            Ok(())
        })?;
        assert_eq!(s.editor.drawing.animation().unwrap().current(), 1);
        s.edit(|e| {
            e.history(true);
            Ok(())
        })?;
        let project = dir.0.join("timed.crow");
        s.save_copy(&project)?;
        let reopened = Editor::read(&project)?;
        let t = reopened.drawing.animation().unwrap();
        assert_eq!(
            (t.current(), t.duration(0), t.duration(1)),
            (0, Some(540.), Some(250.))
        );
        assert_eq!(reopened.drawing.frame_pixels(0)?, faded);
        assert_eq!(reopened.drawing.frame_pixels(1)?, first);
        Ok(())
    }

    #[test]
    fn history_does_not_target_another_cels_same_path_point() -> Result<(), String> {
        use crate::transform::Transform::Points;
        let mut e = editor();
        e.pointer(1, true, true, &e.page(64, 64), &[sample(15, 1024)])?;
        e.frame(FrameAction::Capture(100))?;
        e.frame(FrameAction::Copy)?;
        for redo in [false, true] {
            e.transform(Points)?;
            assert_eq!(e.selected_point(), Some(0));
            e.history(redo);
            assert_eq!(e.selected_point(), None);
        }
        e.frame(FrameAction::Select(0))?;
        e.frame(FrameAction::Delete)?;
        for redo in [false, true] {
            e.transform(Points)?;
            assert_eq!(e.selected_point(), Some(0));
            e.history(redo);
            assert_eq!(e.drawing.animation().unwrap().current(), 0);
            assert_eq!(e.selected_point(), None);
        }
        Ok(())
    }

    #[test]
    fn cel_commands_preserve_contact_and_copy_mixed_layers() -> Result<(), String> {
        use FrameAction::*;
        let mut e = editor();
        e.frame(Capture(100))?;
        e.frame(Capture(100))?;
        let before = e.drawing.revision();
        assert!(e.frame(Select(2)).is_err());
        e.pointer(1, true, false, &e.page(64, 64), &[sample(26, 1024)])?;
        for action in [
            Select(0),
            Copy,
            Duration(500.),
            Recapture,
            Move(0),
            Delete,
            Clear,
        ] {
            e.frame(action)?;
            assert!(e.in_contact());
            assert_eq!(e.drawing.revision(), before);
        }
        e.finish()?;
        assert_eq!(e.drawing.layer_count(), 1);
        assert_eq!(e.drawing.animation().unwrap().current(), 1);
        e.new_raster()?;
        e.frame(Copy)?;
        assert_eq!(e.drawing.frame_count(), 3);
        assert_eq!(e.paint_target(), Some(1));
        e.pointer(2, true, true, &e.page(64, 64), &[sample(34, 1024)])?;
        let painted = e.drawing.frame_pixels(2)?;
        assert_ne!(painted, e.drawing.frame_pixels(1)?);
        assert_eq!(e.drawing.frame_pixels(0)?, e.drawing.frame_pixels(1)?);
        assert!(e
            .drawing
            .matches_project(&Drawing::decode(&e.drawing.encode()?)?));
        Ok(())
    }

    #[test]
    fn refusing_an_over_budget_copy_preserves_all_raster_cels_and_history() -> Result<(), String> {
        use FrameAction::*;
        let mut e = Editor::new(Drawing::new(1024, 1024)?);
        e.new_raster()?;
        e.frame(Capture(100))?;
        e.frame(Copy)?;
        let before = e.drawing.revision();
        let history = e.drawing.undo_len();
        e.dirty = false;
        assert_eq!(
            e.frame(Copy).unwrap_err(),
            "Copying this cel would exceed the 8 MiB pixel budget"
        );
        assert_eq!(e.drawing.revision(), before);
        assert_eq!(e.drawing.frame_count(), 2);
        assert_eq!(e.drawing.undo_len(), history);
        assert!(!e.dirty);
        assert!(e
            .drawing
            .matches_project(&Drawing::decode(&e.drawing.encode()?)?));
        e.history(false);
        assert_eq!(e.drawing.frame_count(), 1);
        e.history(true);
        assert_eq!(e.drawing.frame_count(), 2);
        Ok(())
    }

    #[test]
    fn raster_copy_keeps_independent_paint_through_recovery_and_save_copy() -> Result<(), String> {
        use FrameAction::*;
        let dir = Sandbox::new();
        let original = dir.0.join("first.crow");
        let saved = dir.0.join("painted.crow");
        let bytes = include_bytes!("../../fixtures/raster-cels.crow");
        std::fs::write(&original, bytes).unwrap();
        let (mut s, _) = Session::launch(&dir.0, [original.clone()].into_iter())?;
        let first = s.editor.drawing.frame_pixels(0)?;
        let second = s.editor.drawing.frame_pixels(1)?;
        assert_ne!(first, second);
        s.edit(|e| e.frame(Copy))?;
        assert_eq!(s.editor.drawing.frame_pixels(2)?, second);
        s.editor.tool = Tool::Paint;
        s.editor.brush(0xff9900, 4.)?;
        s.edit(|e| e.pointer(1, true, true, &e.page(192, 128), &[sample(72, 1024)]))?;
        let painted = s.editor.drawing.frame_pixels(2)?;
        assert_ne!(painted, second);
        drop(s);
        let (mut recovered, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert!(recovered.recovered);
        assert_eq!(recovered.editor.drawing.pixels(), painted);
        recovered.editor.history(false);
        assert_eq!(recovered.editor.drawing.pixels(), second);
        recovered.editor.history(false);
        assert_eq!(recovered.editor.drawing.frame_count(), 2);
        recovered.editor.history(true);
        recovered.editor.history(true);
        assert_eq!(recovered.editor.drawing.pixels(), painted);
        recovered.save_copy(&saved)?;
        assert_eq!(Editor::read_input(&original)?, bytes);
        let mut cold = Editor::read(&saved)?;
        for (i, expected) in [first, second, painted].into_iter().enumerate() {
            cold.frame(Select(i))?;
            assert_eq!(cold.drawing.pixels(), expected);
            assert_eq!(cold.drawing.frame_pixels(i)?, expected);
        }
        Ok(())
    }

    #[test]
    fn timeline_pdf_keeps_every_cel_and_never_replaces_an_existing_file() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let pdf = dir.0.join("frames.pdf");
        assert!(s.editor.write(&pdf, Format::TimelinePdf).is_err());
        assert!(!pdf.exists());
        s.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(14, 1024)]))?;
        s.edit(|e| e.frame(FrameAction::Capture(100)))?;
        s.edit(|e| e.frame(FrameAction::Copy))?;
        s.edit(|e| e.pointer(2, true, true, &e.page(64, 64), &[sample(42, 1024)]))?;
        s.edit(|e| e.frame(FrameAction::Select(0)))?;
        let revision = s.editor.drawing.revision();
        s.editor.write(&pdf, Format::TimelinePdf)?;
        let bytes = std::fs::read(&pdf).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert_eq!(bytes, s.editor.drawing.animation_pdf()?);
        assert_ne!(bytes, s.editor.drawing.pdf()?);
        let page = b"/Type /Page ";
        assert_eq!(bytes.windows(page.len()).filter(|w| *w == page).count(), 2);
        assert_eq!(s.editor.drawing.revision(), revision);
        assert!(s.editor.dirty);
        assert!(s
            .recovery
            .restore()?
            .unwrap()
            .matches_project(&s.editor.drawing));
        let project = dir.0.join("frames.crow");
        s.save_copy(&project)?;
        let reopened = Editor::read(&project)?;
        assert_eq!(reopened.drawing.animation_pdf()?, bytes);
        let copy = dir.0.join("copy.pdf");
        reopened.write(&copy, Format::TimelinePdf)?;
        assert_eq!(std::fs::read(copy).unwrap(), bytes);
        assert!(!reopened.dirty);
        assert!(!s.editor.dirty);
        assert!(s.recovery.restore()?.is_none());
        s.edit(|e| e.frame(FrameAction::Delete))?;
        assert!(s.editor.write(&pdf, Format::TimelinePdf).is_err());
        assert_eq!(std::fs::read(pdf).unwrap(), bytes);
        assert!(s.editor.dirty);
        assert_eq!(s.recovery.restore()?.unwrap().frame_count(), 1);
        Ok(())
    }

    #[test]
    fn captured_frames_remain_separate_from_base_page_and_recover() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let gif = dir.0.join("motion.gif");
        assert!(s.editor.write(&gif, Format::AnimatedGif).is_err());
        assert!(!gif.exists());
        s.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(24, 1024)]))?;
        let ink = s.editor.drawing.pixels().to_vec();
        s.edit(|e| e.frame(FrameAction::Capture(100)))?;
        s.edit(|e| e.layer(LayerAction::Toggle))?;
        let paper = s.editor.drawing.pixels().to_vec();
        assert_ne!(ink, paper);
        s.edit(|e| e.frame(FrameAction::Capture(250)))?;
        let mut recovered = s.recovery.restore()?.unwrap();
        assert_eq!(recovered.frame_pixels(0)?, ink);
        assert_eq!(recovered.frame_pixels(1)?, paper);
        assert!(recovered.undo());
        assert_eq!(recovered.frame_count(), 1);
        assert!(recovered.redo());
        assert_eq!(recovered.frame_count(), 2);
        s.editor.write(&gif, Format::AnimatedGif)?;
        assert_eq!(std::fs::read(gif).unwrap(), recovered.animated_gif()?);
        assert!(s.editor.dirty);
        assert!(s.recovery.restore()?.is_some());
        let project = dir.0.join("motion.crow");
        s.save_copy(&project)?;
        let reopened = Editor::read(&project)?;
        assert_eq!(reopened.drawing.frame_count(), 2);
        assert_eq!(reopened.drawing.frame_pixels(0)?, ink);
        assert_eq!(reopened.drawing.pixels(), paper);
        s.edit(|e| e.frame(FrameAction::Clear))?;
        assert_eq!(s.editor.drawing.frame_count(), 0);
        s.editor.history(false);
        assert_eq!(s.editor.drawing.frame_count(), 2);
        Ok(())
    }

    #[test]
    fn animated_png_keeps_every_cel_and_never_replaces_an_existing_file() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let apng = dir.0.join("motion.png");
        let revision = s.editor.drawing.revision();
        assert!(s.editor.write(&apng, Format::AnimatedPng).is_err());
        assert!(!apng.exists());
        assert!(!s.editor.dirty);
        assert_eq!(s.editor.drawing.revision(), revision);
        assert!(s.recovery.restore()?.is_none());
        s.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(14, 1024)]))?;
        s.edit(|e| e.frame(FrameAction::Capture(100)))?;
        s.edit(|e| e.frame(FrameAction::Copy))?;
        s.edit(|e| e.pointer(2, true, true, &e.page(64, 64), &[sample(42, 1024)]))?;
        s.edit(|e| e.frame(FrameAction::Select(0)))?;
        let d = &s.editor.drawing;
        let before = (
            d.revision(),
            d.undo_len(),
            d.can_redo(),
            d.frame_count(),
            d.animation().unwrap().current(),
        );
        let pixels = d.pixels().to_vec();
        let frames = [d.frame_pixels(0)?, d.frame_pixels(1)?];
        assert_ne!(frames[0], frames[1]);
        s.editor.write(&apng, Format::AnimatedPng)?;
        let bytes = std::fs::read(&apng).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(bytes.windows(4).any(|w| w == b"acTL"));
        assert_eq!(bytes, s.editor.drawing.animated_png()?);
        assert_ne!(bytes, s.editor.drawing.png()?);
        let d = &s.editor.drawing;
        assert_eq!(
            (
                d.revision(),
                d.undo_len(),
                d.can_redo(),
                d.frame_count(),
                d.animation().unwrap().current(),
            ),
            before
        );
        assert_eq!(d.pixels(), pixels);
        assert_eq!([d.frame_pixels(0)?, d.frame_pixels(1)?], frames);
        assert!(s.editor.dirty);
        assert!(s
            .recovery
            .restore()?
            .unwrap()
            .matches_project(&s.editor.drawing));
        let still = dir.0.join("still.png");
        s.editor.write(&still, Format::Png)?;
        let still_bytes = std::fs::read(&still).unwrap();
        assert_eq!(still_bytes, s.editor.drawing.png()?);
        let gif = dir.0.join("motion.gif");
        s.editor.write(&gif, Format::AnimatedGif)?;
        assert_eq!(
            std::fs::read(gif).unwrap(),
            s.editor.drawing.animated_gif()?
        );
        assert!(s.editor.write(&apng, Format::AnimatedPng).is_err());
        assert_eq!(std::fs::read(&apng).unwrap(), bytes);
        assert!(s.editor.write(&still, Format::AnimatedPng).is_err());
        assert_eq!(std::fs::read(&still).unwrap(), still_bytes);
        assert_eq!(s.editor.drawing.revision(), before.0);
        let project = dir.0.join("motion.crow");
        s.save_copy(&project)?;
        let reopened = Editor::read(&project)?;
        assert_eq!(reopened.drawing.animated_png()?, bytes);
        let copy = dir.0.join("copy.png");
        reopened.write(&copy, Format::AnimatedPng)?;
        assert_eq!(std::fs::read(copy).unwrap(), bytes);
        assert!(!reopened.dirty);
        assert!(!s.editor.dirty);
        assert!(s.recovery.restore()?.is_none());
        s.edit(|e| e.frame(FrameAction::Delete))?;
        assert_eq!(s.editor.drawing.frame_count(), 1);
        assert_ne!(s.editor.drawing.animated_png()?, bytes);
        assert!(s.editor.dirty);
        s.editor.history(false);
        assert_eq!(s.editor.drawing.frame_count(), 2);
        assert_eq!(s.editor.drawing.animated_png()?, bytes);
        Ok(())
    }

    #[test]
    fn oversized_inputs_are_rejected_without_dropping_the_checkpoint() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.edit(Editor::new_raster)?;
        s.edit(|e| e.frame(FrameAction::Capture(100)))?;
        for (name, magic) in [("oversize.crow", b"CROW"), ("oversize.psd", b"8BPS")] {
            let path = dir.0.join(name);
            let mut file = File::create_new(&path).unwrap();
            file.write_all(magic).unwrap();
            file.set_len(16 * 1024 * 1024 + 1).unwrap();
            drop(file);
            assert_eq!(
                Editor::read_input(&path).unwrap_err(),
                "Choose a file no larger than 16 MiB."
            );
            assert!(s.open(&path).unwrap_err().contains("16 MiB"));
            assert!(s.editor.dirty);
            assert!(s
                .editor
                .drawing
                .matches_project(&s.recovery.restore()?.unwrap()));
        }
        Ok(())
    }

    #[test]
    fn contact_blocks_effects_capture_and_paste() -> Result<(), String> {
        let mut e = editor();
        e.new_raster()?;
        let png = e.drawing.transparent_png()?;
        e.pointer(3, true, false, &e.page(64, 64), &[sample(24, 1024)])?;
        e.frame(FrameAction::Capture(100))?;
        e.adjustment(Some(Adjustment::Invert))?;
        e.paste(&png)?;
        assert!(e.in_contact());
        assert_eq!(e.drawing.layer_count(), 1);
        assert_eq!(e.drawing.frame_count(), 0);
        assert_eq!(e.drawing.adjustment_count(0), 0);
        e.finish()?;
        Ok(())
    }

    #[test]
    fn presets_roundtrip_reapply_rename_and_delete_without_document_edits() -> Result<(), String> {
        use crate::preferences::{Preferences, Preset};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        let mut prefs = Preferences::load(&path)?;
        let mut e = editor();
        e.new_raster()?;
        e.brush(0xe52a91, 23.)?;
        e.options.softness = 0.8;
        e.options.opacity = 0.3;
        e.options.alpha_lock = true;
        for tool in [
            Tool::Brush,
            Tool::Paint,
            Tool::Fill,
            Tool::PixelEraser,
            Tool::StrokeEraser,
            Tool::Smudge,
            Tool::WebSmudge,
            Tool::FillVisible,
        ] {
            e.tool = tool;
            prefs
                .presets
                .push(Preset::capture(format!("筆 & {tool:?}"), &e));
        }
        prefs.save(&path)?;
        let mut loaded = Preferences::load(&path)?;
        assert_eq!(prefs, loaded);
        for preset in &loaded.presets {
            let mut target = editor();
            target.new_raster()?;
            target.save_copy(&dir.0.join(format!("{:?}.crow", preset.tool)))?;
            let before = target.drawing.revision();
            let color = target.drawing.brush().0;
            preset.apply(&mut target)?;
            let mut expected = preset.clone();
            if matches!(preset.tool, Tool::Smudge | Tool::WebSmudge) {
                expected.rgb = color;
            }
            assert_eq!(Preset::capture(preset.name.clone(), &target), expected);
            assert_eq!(target.drawing.revision(), before);
            assert!(!target.dirty);
        }
        let mut empty = editor();
        let before = empty.drawing.brush();
        assert!(loaded.presets[1].apply(&mut empty).is_err());
        assert_eq!(empty.drawing.brush(), before);
        empty.pointer(1, true, false, &empty.page(64, 64), &[sample(24, 1024)])?;
        loaded.presets[0].apply(&mut empty)?;
        assert_eq!(empty.drawing.brush(), before);
        assert!(empty.in_contact());
        empty.finish()?;
        loaded.presets[0].name = "Graphite".into();
        loaded.presets[0].diameter = 6.;
        loaded.presets.remove(4);
        loaded.save(&path)?;
        assert_eq!(Preferences::load(&path)?, loaded);
        Ok(())
    }

    #[test]
    fn fill_presets_restore_boundaries_independently_and_keep_legacy_defaults() -> Result<(), String>
    {
        use crate::preferences::{Preferences, Preset};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        let mut s = dir.session();
        let e = &mut s.editor;
        let page = e.page(64, 64);
        let old = br#"{"presets":[{"name":"Exact","tool":"FillVisible","rgb":65280,"diameter":12.0,"opacity":1.0,"softness":0.0,"alpha_lock":false}],"undo":null,"redo":null}"#;
        std::fs::write(&path, old).unwrap();
        let mut prefs = Preferences::load(&path)?;
        prefs.save(&path)?;
        assert_eq!(std::fs::read(&path).unwrap(), old);

        let ink: Vec<_> = (0..64 * 32)
            .flat_map(|i| match (i % 64, i / 64) {
                (20 | 21, y) if y != 10 => [0, 0, 0, 255],
                _ => [0; 4],
            })
            .collect();
        e.drawing.add_raster("Ink".into(), ink.clone())?;
        e.new_raster()?;
        let blank = e.drawing.layer_pixels(1);
        e.brush(0x00ff00, 12.)?;
        for (tool, tolerance, gap, expand) in [
            (Tool::Fill, 24, 1, 1),
            (Tool::FillVisible, 64, 3, 2),
            (Tool::Paint, 64, 3, 2),
        ] {
            e.tool = tool;
            e.set_tolerance(tolerance);
            e.set_gap(gap);
            e.set_expand(expand);
            prefs.presets.push(Preset::capture(format!("{tool:?}"), e));
        }
        prefs.save(&path)?;
        let saved = Preferences::load(&path)?;
        assert_eq!(prefs, saved);
        let paint = &saved.presets[3];
        assert_eq!((paint.tolerance, paint.gap, paint.expand), (0, 0, 0));
        for (id, tool, settings, end) in [
            (1, Tool::Fill, (24, 1, 1), 21),
            (2, Tool::FillVisible, (64, 3, 2), 22),
            (0, Tool::FillVisible, (0, 0, 0), 64),
        ] {
            let layer = usize::from(tool == Tool::FillVisible);
            e.layer(LayerAction::Pick(layer))?;
            let before = e.drawing.revision();
            let apply = |editor: &mut Editor| saved.presets[id].apply(editor);
            apply(e)?;
            assert_eq!(e.tool, tool);
            assert_eq!((e.tolerance, e.gap, e.expand), settings);
            paint.apply(e)?;
            assert_eq!((e.tolerance, e.gap, e.expand), settings);
            apply(e)?;
            assert_eq!(e.drawing.revision(), before);
            e.pointer(1, true, true, &page, &[sample(8, 1024)])?;
            let pristine = [&ink, &blank];
            // With no expansion the exact fill leaks through the gap but leaves the wall untouched.
            let filled = if settings == (0, 0, 0) {
                ink.chunks_exact(4)
                    .flat_map(|p| if p[3] == 0 { [0, 255, 0, 255] } else { [0; 4] })
                    .collect()
            } else {
                green_left_of(end, pristine[layer])
            };
            assert_eq!(e.drawing.layer_pixels(layer), filled);
            assert_eq!(&e.drawing.layer_pixels(1 - layer), pristine[1 - layer]);
            e.history(false);
            assert_eq!(&e.drawing.layer_pixels(layer), pristine[layer]);
            e.history(true);
            assert_eq!(e.drawing.layer_pixels(layer), filled);
            e.history(false);
        }
        Ok(())
    }

    #[test]
    fn each_fill_boundary_round_trips_without_the_others() -> Result<(), String> {
        use crate::preferences::{Preferences, Preset};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        let mut e = editor();
        e.new_raster()?;
        for tool in [Tool::Fill, Tool::FillVisible] {
            e.tool = tool;
            for (tolerance, gap, expand) in [(24, 0, 0), (0, 3, 0), (0, 0, 1)] {
                e.set_tolerance(tolerance);
                e.set_gap(gap);
                e.set_expand(expand);
                let mut prefs = Preferences::default();
                prefs.presets.push(Preset::capture("Bucket".into(), &e));
                prefs.save(&path)?;
                e.set_tolerance(64);
                e.set_gap(1);
                e.set_expand(2);
                Preferences::load(&path)?.presets[0].apply(&mut e)?;
                assert_eq!((e.tolerance, e.gap, e.expand), (tolerance, gap, expand));
            }
        }
        Ok(())
    }

    #[test]
    fn invalid_fill_presets_cannot_change_tools_or_replace_preferences() -> Result<(), String> {
        use crate::preferences::{Preferences, Preset};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        let mut e = editor();
        e.new_raster()?;
        e.tool = Tool::Fill;
        let valid = Preset::capture("Exact".into(), &e);
        e.tool = Tool::Paint;
        e.brush(0xf03271, 13.)?;
        e.set_gap(1);
        let current = Preset::capture("Paint".into(), &e);
        let mut prefs = Preferences::default();
        prefs.presets.push(valid.clone());
        for (tool, tolerance, gap, expand) in [
            (Tool::Fill, 1, 0, 0),
            (Tool::FillVisible, 0, 2, 0),
            (Tool::Fill, 0, 0, 3),
            (Tool::Paint, 24, 0, 0),
            (Tool::Brush, 0, 1, 0),
            (Tool::Smudge, 0, 0, 1),
            (Tool::WebSmudge, 0, 0, 1),
        ] {
            prefs.presets[0] = valid.clone();
            prefs.save(&path)?;
            let previous = std::fs::read(&path).unwrap();
            let invalid = Preset {
                tool,
                tolerance,
                gap,
                expand,
                ..valid.clone()
            };
            assert!(invalid.apply(&mut e).is_err());
            assert_eq!(Preset::capture("Paint".into(), &e), current);
            assert_eq!((e.tolerance, e.gap, e.expand), (0, 1, 0));
            prefs.presets[0] = invalid;
            assert!(prefs.save(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), previous);
            let malformed = serde_json::to_vec(&prefs).unwrap();
            std::fs::write(&path, &malformed).unwrap();
            assert!(Preferences::load(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), malformed);
        }
        Ok(())
    }

    #[test]
    fn preferences_fail_closed_on_invalid_values_and_failed_replacement() -> Result<(), String> {
        use crate::preferences::{Preferences, Preset, MAX_PRESETS};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        let valid = Preferences::default();
        valid.save(&path)?;
        let stale = path.with_extension("json.pending");
        std::fs::write(&stale, b"incomplete").unwrap();
        assert_eq!(Preferences::load(&path)?, valid);
        valid.save(&path)?;
        assert!(!stale.exists());
        let mut prefs = Preferences::default();
        let saved = Preset::capture("Ink".into(), &editor());
        for bad in ["", " leading", "tab\tname", "\u{202e}abc", &"x".repeat(49)] {
            prefs.presets = vec![Preset {
                name: bad.into(),
                ..saved.clone()
            }];
            assert!(prefs.save(&path).is_err());
        }
        prefs.presets = vec![
            saved.clone(),
            Preset {
                name: "INK".into(),
                ..saved.clone()
            },
        ];
        assert!(prefs.save(&path).is_err());
        std::fs::write(&path, serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert!(Preferences::load(&path).is_err());
        valid.save(&path)?;
        prefs.presets = vec![Preset {
            softness: f32::NAN,
            ..saved.clone()
        }];
        assert!(prefs.save(&path).is_err());
        prefs.presets = (0..=MAX_PRESETS)
            .map(|i| Preset {
                name: i.to_string(),
                ..saved.clone()
            })
            .collect();
        assert!(prefs.save(&path).is_err());
        assert_eq!(Preferences::load(&path)?, valid);
        let broken = dir.0.join("existing");
        std::fs::create_dir(&broken).unwrap();
        assert!(valid.save(&broken).is_err());
        assert!(broken.is_dir());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
        for bytes in [b"invalid".as_slice(), &vec![b' '; 32769]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(Preferences::load(&path).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        Ok(())
    }

    #[test]
    fn workspace_settings_survive_reload_and_preserve_existing_bindings() -> Result<(), String> {
        use crate::preferences::{Backdrop, Dock, Preferences, Workspace};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        std::fs::write(
            &path,
            br#"{"presets":[],"undo":{"shift":false,"key":74},"redo":null}"#,
        )
        .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let settings = Preferences::load(&path)?;
        let workspace = dir.0.join("workspace.json");
        assert_eq!(Workspace::load(&workspace)?, Workspace::default());
        assert_eq!(
            settings.history(b'J'.into(), true, false, false),
            Some(false)
        );
        let layout = Workspace {
            dock: Dock::Bottom,
            backdrop: Backdrop::Dark,
            spanish: true,
        };
        let rail = Workspace {
            dock: Dock::Thumb,
            ..layout
        };
        rail.save(&workspace)?;
        assert_eq!(Workspace::load(&workspace)?, rail);
        layout.save(&workspace)?;
        assert_eq!(Workspace::load(&workspace)?, layout);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        settings.save(&path)?;
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(Workspace::load(&workspace)?, layout);
        let bad = std::fs::read_to_string(&workspace)
            .unwrap()
            .replace("Bottom", "Bad");
        std::fs::write(&workspace, bad).unwrap();
        assert!(Workspace::load(&workspace).is_err());
        std::fs::write(&workspace, vec![b' '; 1025]).unwrap();
        assert!(Workspace::load(&workspace).is_err());
        assert_eq!(Preferences::load(&path)?, settings);
        std::fs::write(&path, br#"{"presets":[],"invalid":true}"#).unwrap();
        assert!(Preferences::load(&path).is_err());
        Ok(())
    }

    #[test]
    fn history_bindings_prevent_conflicts_and_survive_restart() -> Result<(), String> {
        use crate::preferences::{Binding, Preferences};
        let dir = Sandbox::new();
        let path = dir.0.join("preferences.json");
        let mut settings = Preferences {
            undo: Some(Binding::parse("ctrl+j")?),
            redo: Some(Binding::parse("Ctrl+Shift+J")?),
            ..Preferences::default()
        };
        settings.save(&path)?;
        let loaded = Preferences::load(&path)?;
        assert_eq!(loaded.undo.unwrap().label(), "Ctrl+J");
        assert_eq!(loaded.redo.unwrap().label(), "Ctrl+Shift+J");
        assert_eq!(loaded.history(b'J'.into(), true, false, false), Some(false));
        assert_eq!(loaded.history(b'J'.into(), true, true, false), Some(true));
        assert_eq!(loaded.history(b'J'.into(), false, false, false), None);
        assert_eq!(loaded.history(b'J'.into(), true, false, true), None);
        for bad in [
            "Ctrl+Shift+B",
            "Ctrl+H",
            "Ctrl+J+M",
            "Ctrl+Z",
            "Ctrl+Y",
            "Ctrl+Shift+Z",
            "Ctrl+Shift+O",
            "Ctrl+Shift+V",
            "Ctrl+I",
            "Alt+J",
            "Ctrl+1",
            "Ctrl+K",
            "J",
        ] {
            assert!(Binding::parse(bad).is_err(), "{bad}");
        }
        for letter in "ACHIKNOPSVXYZ".chars() {
            for modifier in ["Ctrl+", "Ctrl+Shift+"] {
                assert!(Binding::parse(&format!("{modifier}{letter}")).is_err());
            }
        }
        settings.redo = settings.undo;
        assert!(settings.save(&path).is_err());
        assert_eq!(Preferences::load(&path)?, loaded);
        Preferences::default().save(&path)?;
        assert_eq!(
            Preferences::load(&path)?.history(b'J'.into(), true, false, false),
            None
        );
        Ok(())
    }
    #[test]
    fn regions_and_layer_copies_are_independently_editable_and_recoverable() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let mut source = Drawing::new(3, 2)?;
        source.set_brush(0xd04783, 12.)?;
        source.begin(0., 0., 1.);
        assert!(source.end());
        s.edit(|e| e.paste(&source.transparent_png()?))?;
        s.edit(|e| e.rename("色".into()))?;
        let original = s.editor.drawing.layer_pixels(0);
        s.edit(|e| e.layer(LayerAction::Duplicate))?;
        assert_eq!(s.editor.selected_layer(), Some(1));
        assert_ne!(s.editor.drawing.layer_id(0), s.editor.drawing.layer_id(1));
        assert_eq!(s.editor.drawing.layer_name(1), Some("色 copy"));
        assert_eq!(s.editor.drawing.layer_pixels(1), original);
        s.edit(|e| e.edit_region(Region::parse("0,0, 3,2, 10,5", true)?))?;
        let shifted = s.editor.drawing.layer_pixels(1);
        assert_eq!(s.editor.drawing.layer_pixels(0), original);
        assert_ne!(shifted, original);
        assert_eq!(&shifted[0..12], &[0; 12]);
        let path = dir.0.join("piece.png");
        s.editor.write(&path, Format::SelectionPng([10, 5, 3, 2]))?;
        let mut check = Drawing::new(3, 2)?;
        check.paste_png(&std::fs::read(path).unwrap())?;
        assert_eq!(check.pixels(), source.pixels());
        s.edit(|e| e.edit_region(Region::parse("10,5,3,2", false)?))?;
        assert!(s.editor.drawing.layer_pixels(1).iter().all(|&v| v == 0));
        let mut restored = s.recovery.restore()?.unwrap();
        assert!(restored.matches_project(&s.editor.drawing));
        assert!(restored.undo());
        assert_eq!(restored.layer_pixels(1), shifted);
        assert!(restored.undo());
        assert_eq!(restored.layer_pixels(1), original);
        assert!(restored.undo());
        assert_eq!(restored.layer_count(), 1);
        assert!(restored.undo());
        assert_ne!(restored.layer_name(0), Some("色"));
        for _ in 0..4 {
            assert!(restored.redo());
        }
        assert!(restored.matches_project(&s.editor.drawing));
        let copy = dir.0.join("layers.crow");
        s.save_copy(&copy)?;
        assert!(Editor::read(&copy)?.drawing.matches_project(&restored));
        Ok(())
    }

    #[test]
    fn selection_transforms_move_exact_pixels_clear_old_area_and_undo() -> Result<(), String> {
        use SelectionAction::Transform;
        use SelectionTransform::*;
        let mut e = editor();
        assert!(e
            .edit_selection([0, 0, 3, 2], Transform(FlipHorizontal))
            .is_err());
        assert!(!e.dirty);
        let original: Vec<u8> = (0..64 * 32u32)
            .flat_map(|i| {
                [
                    (i % 64 * 3) as u8,
                    (i / 64 * 7) as u8,
                    90,
                    (i % 64 + 100) as u8,
                ]
            })
            .collect();
        e.drawing.add_raster("Grid".into(), original.clone())?;
        fn at(p: &[u8], x: u32, y: u32) -> [u8; 4] {
            p[(y * 64 + x) as usize * 4..][..4].try_into().unwrap()
        }
        // The extra rows of a quarter turn land over existing ink.
        fn over(src: [u8; 4], dst: [u8; 4]) -> [u8; 4] {
            let s = u32::from(src[3]) * 255;
            let d = u32::from(dst[3]) * (255 - u32::from(src[3]));
            let a = s + d;
            let channel =
                |i: usize| ((u32::from(src[i]) * s + u32::from(dst[i]) * d + a / 2) / a) as u8;
            [channel(0), channel(1), channel(2), ((a + 127) / 255) as u8]
        }
        type Source = fn(u32, u32) -> (u32, u32);
        let cases: [(_, [u32; 2], Source); 4] = [
            (FlipHorizontal, [4, 2], |c, r| (3 - c, r)),
            (FlipVertical, [4, 2], |c, r| (c, 1 - r)),
            (RotateClockwise, [2, 4], |c, r| (r, 1 - c)),
            (RotateCounterclockwise, [2, 4], |c, r| (3 - r, c)),
        ];
        for (t, [w, h], source) in cases {
            e.edit_selection([2, 3, 4, 2], Transform(t))?;
            assert!(e.dirty);
            let out = e.drawing.layer_pixels(0);
            for y in 0..32 {
                for x in 0..64 {
                    let expected = if (2..2 + w).contains(&x) && (3..3 + h).contains(&y) {
                        let (sx, sy) = source(x - 2, y - 3);
                        let moved = at(&original, 2 + sx, 3 + sy);
                        if y >= 5 {
                            over(moved, at(&original, x, y))
                        } else {
                            moved
                        }
                    } else if (2..6).contains(&x) && (3..5).contains(&y) {
                        [0; 4]
                    } else {
                        at(&original, x, y)
                    };
                    assert_eq!(at(&out, x, y), expected, "{x},{y}");
                }
            }
            e.history(false);
            assert_eq!(e.drawing.layer_pixels(0), original);
            e.history(true);
            assert_eq!(e.drawing.layer_pixels(0), out);
            e.history(false);
        }
        let revision = e.drawing.revision();
        assert!(e
            .edit_selection([0, 28, 8, 2], Transform(RotateClockwise))
            .is_err());
        assert!(e
            .edit_selection([60, 0, 2, 8], Transform(RotateCounterclockwise))
            .is_err());
        assert!(e
            .edit_selection([62, 0, 4, 1], Transform(FlipHorizontal))
            .is_err());
        assert_eq!(e.drawing.revision(), revision);
        assert_eq!(e.drawing.layer_pixels(0), original);
        assert!(e.drawing.can_redo());
        Ok(())
    }

    #[test]
    fn selection_checkpoint_skips_identical_and_interrupted_edits() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let mut original = vec![0; 64 * 32 * 4];
        original[..4].copy_from_slice(&[20, 40, 90, 255]);
        s.editor
            .drawing
            .add_raster("Dot".into(), original.clone())?;
        s.save_copy(&dir.0.join("dot.crow"))?;
        let rotate = SelectionAction::Transform(SelectionTransform::RotateClockwise);
        let before = s.editor.drawing.revision();
        s.edit(|e| e.edit_selection([0, 0, 1, 1], rotate))?;
        let page = s.editor.page(64, 64);
        s.editor
            .pointer(1, true, false, &page, &[sample(20, 1024)])?;
        for action in [rotate, SelectionAction::Copy] {
            assert!(s.edit(|e| e.edit_selection([0, 0, 1, 2], action)).is_err());
        }
        assert!(s.editor.in_contact());
        s.editor.cancel();
        assert_eq!(s.editor.drawing.revision(), before);
        assert!(!s.editor.dirty && s.recovery.restore()?.is_none());
        s.edit(|e| e.edit_selection([0, 0, 1, 2], rotate))?;
        drop(s);
        let (mut restored, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert!(restored.recovered);
        let rotated = restored.editor.drawing.layer_pixels(0);
        assert_eq!(&rotated[..8], &[0, 0, 0, 0, 20, 40, 90, 255]);
        restored.editor.history(false);
        assert_eq!(restored.editor.drawing.layer_pixels(0), original);
        restored.editor.history(true);
        let path = dir.0.join("rotated.crow");
        restored.save_copy(&path)?;
        assert_eq!(Editor::read(&path)?.drawing.layer_pixels(0), rotated);
        Ok(())
    }

    #[test]
    fn copied_selection_becomes_transparent_layer_that_recovers_and_saves() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let source: Vec<u8> = (0..64 * 32u32)
            .flat_map(|i| {
                [
                    (i % 64 * 3) as u8,
                    40,
                    (i / 64 * 7) as u8,
                    (i % 64 + 100) as u8,
                ]
            })
            .collect();
        s.editor
            .drawing
            .add_raster("Source".into(), source.clone())?;
        s.save_copy(&dir.0.join("source.crow"))?;
        for bad in [[62, 0, 3, 1], [0, 0, 0, 4], [0, 31, 1, 2]] {
            assert!(s
                .edit(|e| e.edit_selection(bad, SelectionAction::Copy))
                .is_err());
        }
        assert_eq!(s.editor.drawing.layer_count(), 1);
        assert!(!s.editor.dirty && s.recovery.restore()?.is_none());
        s.edit(|e| e.edit_selection([5, 7, 3, 2], SelectionAction::Copy))?;
        assert_eq!(s.editor.drawing.layer_count(), 2);
        assert_eq!(
            (s.editor.selected_layer(), s.editor.tool),
            (Some(1), Tool::Paint)
        );
        assert!(s.editor.dirty);
        assert_eq!(s.editor.drawing.layer_pixels(0), source);
        let copy = s.editor.drawing.layer_pixels(1);
        assert_eq!(copy[(7 * 64 + 5) * 4 + 3], 105);
        for (i, (a, b)) in copy.chunks_exact(4).zip(source.chunks_exact(4)).enumerate() {
            let inside = (5..8).contains(&(i % 64)) && (7..9).contains(&(i / 64));
            assert_eq!(a, if inside { b } else { &[0; 4][..] }, "{i}");
        }
        let mut restored = s.recovery.restore()?.unwrap();
        assert!(restored.matches_project(&s.editor.drawing));
        assert!(restored.undo());
        assert_eq!(restored.layer_count(), 1);
        assert!(restored.redo());
        assert_eq!(restored.layer_pixels(1), copy);
        for (redo, count) in [(false, 1), (true, 2)] {
            s.edit(|e| {
                e.history(redo);
                Ok(())
            })?;
            assert_eq!(s.editor.drawing.layer_count(), count);
            assert_eq!(s.editor.drawing.layer_pixels(0), source);
        }
        assert_eq!(s.editor.drawing.layer_pixels(1), copy);
        assert_eq!(s.editor.selected_layer(), Some(1));
        s.edit(|e| e.layer(LayerAction::Pick(0)))?;
        s.edit(|e| e.layer(LayerAction::Toggle))?;
        let revision = s.editor.drawing.revision();
        assert!(s
            .edit(|e| e.edit_selection([5, 7, 3, 2], SelectionAction::Copy))
            .is_err());
        assert!(s
            .edit(|e| e.edit_selection(
                [5, 7, 3, 2],
                SelectionAction::Transform(SelectionTransform::FlipVertical)
            ))
            .is_err());
        assert_eq!(s.editor.drawing.revision(), revision);
        assert_eq!(s.editor.drawing.layer_count(), 2);
        let path = dir.0.join("copied.crow");
        s.save_copy(&path)?;
        assert!(!s.editor.dirty && s.recovery.restore()?.is_none());
        let reopened = Editor::read(&path)?;
        assert!(reopened.drawing.matches_project(&s.editor.drawing));
        assert_eq!(reopened.drawing.layer_pixels(1), copy);
        assert_eq!(reopened.drawing.layer_visible(0), Some(false));
        Ok(())
    }

    // Opaque, position-coded pixels make any misplaced or partially moved pixel visible.
    fn lasso_session(dir: &Sandbox) -> Result<(Session, Vec<u8>), String> {
        let mut s = dir.session();
        let pattern: Vec<u8> = (0..64 * 32u32)
            .flat_map(|i| [(i % 64 * 3) as u8, (i / 64 * 7) as u8, 90, 255])
            .collect();
        s.editor
            .drawing
            .add_raster("Pattern".into(), pattern.clone())?;
        s.save_copy(&dir.0.join("pattern.crow"))?;
        Ok((s, pattern))
    }

    fn undo_redo(s: &mut Session, redo: bool) -> Result<(), String> {
        s.edit(|e| {
            e.history(redo);
            Ok(())
        })
    }

    #[test]
    fn lasso_points_follow_the_view_and_move_exact_pixels_atomically() -> Result<(), String> {
        let dir = Sandbox::new();
        let (mut s, pattern) = lasso_session(&dir)?;
        // The canvas is letterboxed at twice its size, 16 client pixels from the left.
        let page = s.editor.page(160, 64);
        assert_eq!((page.x, page.y, page.width, page.height), (16, 0, 128, 64));
        s.editor.lasso_click(&page, 20, 4)?;
        assert_eq!(s.editor.lasso_outline(), None);
        s.editor.toggle_lasso()?;
        // A repeated press and a margin click add nothing.
        for [x, y] in [[20, 4], [36, 4], [36, 12], [36, 12], [8, 10], [20, 12]] {
            s.editor.lasso_click(&page, x, y)?;
        }
        assert_eq!(
            s.editor.lasso_outline(),
            Some(&[[2f32, 2.], [10., 2.], [10., 6.], [2., 6.]][..])
        );
        let revision = s.editor.drawing.revision();
        s.editor.options.alpha_lock = true;
        assert!(s.edit(|e| e.move_lasso("3, -1")).is_err());
        s.editor.options.alpha_lock = false;
        for bad in ["3", "3, -1, 0", "x, 1", "-3, 0", "0, 27"] {
            assert!(s.edit(|e| e.move_lasso(bad)).is_err(), "{bad}");
        }
        assert_eq!(s.editor.drawing.revision(), revision);
        assert!(!s.editor.dirty && s.recovery.restore()?.is_none());

        s.edit(|e| e.move_lasso(" 3, -1 "))?;
        let mut expected = pattern.clone();
        for y in 2..6 {
            expected[(y * 64 + 2) * 4..(y * 64 + 10) * 4].fill(0);
        }
        for y in 2..6 {
            let from = (y * 64 + 2) * 4;
            let to = ((y - 1) * 64 + 5) * 4;
            expected[to..to + 32].copy_from_slice(&pattern[from..from + 32]);
        }
        let moved = s.editor.drawing.layer_pixels(0);
        assert_eq!(moved, expected);
        assert!(s.editor.dirty);
        assert_eq!(s.editor.drawing.revision(), revision + 1);
        assert_eq!(
            s.editor.lasso_outline(),
            Some(&[[5f32, 1.], [13., 1.], [13., 5.], [5., 5.]][..])
        );
        let mut restored = s.recovery.restore()?.unwrap();
        assert!(restored.matches_project(&s.editor.drawing));
        assert!(restored.undo());
        assert_eq!(restored.layer_pixels(0), pattern);

        undo_redo(&mut s, false)?;
        assert_eq!(s.editor.drawing.layer_pixels(0), pattern);
        assert_eq!(s.editor.lasso_outline(), Some(&[][..]));
        undo_redo(&mut s, true)?;
        assert_eq!(s.editor.drawing.layer_pixels(0), moved);
        assert_eq!(s.editor.lasso_outline(), Some(&[][..]));
        assert!(s.edit(|e| e.move_lasso("1, 1")).is_err());
        assert_eq!(s.editor.drawing.layer_pixels(0), moved);
        Ok(())
    }

    #[test]
    fn lasso_copy_and_cut_take_only_enclosed_pixels_and_revalidate() -> Result<(), String> {
        let dir = Sandbox::new();
        let (mut s, pattern) = lasso_session(&dir)?;
        let page = s.editor.page(64, 32);
        s.editor.toggle_lasso()?;
        for [x, y] in [[1, 1], [9, 1], [1, 9]] {
            s.editor.lasso_click(&page, x, y)?;
        }
        let points = s.editor.lasso_outline().unwrap().to_vec();
        // Pixel centers strictly inside the triangle satisfy x + y <= 8.
        let inside = |x: usize, y: usize| x >= 1 && y >= 1 && x + y <= 8;
        let (rect, rgba) = s.editor.drawing.copy_lasso(0, &points)?;
        assert_eq!(rect, [1, 1, 7, 7]);
        for (i, px) in rgba.chunks_exact(4).enumerate() {
            let (x, y) = (1 + i % 7, 1 + i / 7);
            let o = (y * 64 + x) * 4;
            let expected = if inside(x, y) {
                &pattern[o..o + 4]
            } else {
                &[0; 4][..]
            };
            assert_eq!(px, expected, "{x},{y}");
        }
        let revision = s.editor.drawing.revision();
        let (png, _) = s.editor.lasso_clip(false)?;
        let mut decoded = Drawing::new(7, 7)?;
        decoded.paste_png(&png)?;
        assert_eq!(decoded.layer_pixels(0), rgba);
        assert_eq!(s.editor.drawing.revision(), revision);
        assert!(!s.editor.dirty);

        s.editor.options.alpha_lock = true;
        assert!(s.editor.lasso_clip(true).is_err());
        assert!(s.editor.lasso_clip(false).is_ok());
        s.editor.options.alpha_lock = false;

        let (_, copied) = s.editor.lasso_clip(true)?;
        // A vertex added after copying means the clipboard holds other pixels.
        s.editor.lasso_click(&page, 20, 20)?;
        assert!(s.edit(|e| e.cut_lasso(&copied)).is_err());
        s.editor.remove_lasso_point();
        let contact = s.editor.page(64, 64);
        s.editor
            .pointer(1, true, false, &contact, &[sample(20, 1024)])?;
        assert!(s.editor.in_contact());
        assert!(s.edit(|e| e.cut_lasso(&copied)).is_err());
        assert!(s.editor.lasso_clip(false).is_err());
        s.editor.cancel();
        assert_eq!(s.editor.drawing.revision(), revision);
        assert!(!s.editor.dirty && s.recovery.restore()?.is_none());

        s.edit(|e| e.cut_lasso(&copied))?;
        let cut = s.editor.drawing.layer_pixels(0);
        for y in 0..32 {
            for x in 0..64 {
                let o = (y * 64 + x) * 4;
                let expected = if inside(x, y) {
                    &[0; 4][..]
                } else {
                    &pattern[o..o + 4]
                };
                assert_eq!(&cut[o..o + 4], expected, "{x},{y}");
            }
        }
        assert!(s.editor.dirty);
        assert_eq!(s.editor.drawing.revision(), revision + 1);
        assert_eq!(s.editor.lasso_outline(), Some(&points[..]));
        assert!(s.edit(|e| e.cut_lasso(&copied)).is_err());
        assert_eq!(s.editor.drawing.revision(), revision + 1);
        let mut restored = s.recovery.restore()?.unwrap();
        assert!(restored.matches_project(&s.editor.drawing));
        assert!(restored.undo());
        assert_eq!(restored.layer_pixels(0), pattern);

        undo_redo(&mut s, false)?;
        assert_eq!(s.editor.drawing.layer_pixels(0), pattern);
        assert_eq!(s.editor.lasso_outline(), Some(&[][..]));
        assert!(s.editor.lasso_clip(false).is_err());
        undo_redo(&mut s, true)?;
        assert_eq!(s.editor.drawing.layer_pixels(0), cut);
        Ok(())
    }

    #[test]
    fn full_lasso_reaches_all_four_canvas_edges_even_when_scaled_down() -> Result<(), String> {
        let dir = Sandbox::new();
        let (mut s, pattern) = lasso_session(&dir)?;
        let e = &mut s.editor;
        for size in [32, 64, 96] {
            let page = e.page(size, size);
            e.toggle_lasso()?;
            let right = page.x + page.width - 1;
            let bottom = page.y + page.height - 1;
            for [x, y] in [
                [page.x, page.y],
                [right, page.y],
                [right, bottom],
                [page.x, bottom],
            ] {
                e.lasso_click(&page, x, y)?;
            }
            let (png, _) = e.lasso_clip(false)?;
            let mut decoded = Drawing::new(64, 32)?;
            decoded.paste_png(&png)?;
            assert_eq!(decoded.layer_pixels(0), pattern);
            e.toggle_lasso()?;
        }
        Ok(())
    }

    #[test]
    fn moving_pixel_centers_to_the_edge_does_not_clamp_and_distort_the_lasso() -> Result<(), String>
    {
        let dir = Sandbox::new();
        let (mut s, _) = lasso_session(&dir)?;
        let e = &mut s.editor;
        let page = e.page(256, 128);
        e.toggle_lasso()?;
        for [x, y] in [[3, 4], [19, 4], [19, 24], [3, 24]] {
            e.lasso_click(&page, x, y)?;
        }
        let (png, _) = e.lasso_clip(false)?;
        e.move_lasso("-1,0")?;
        assert_eq!(e.lasso_outline(), Some(&[][..]));
        e.lasso_click(&page, 40, 40)?;
        e.paste(&png)?;
        assert!(e.lasso_outline().is_none());
        assert_eq!(e.tool, Tool::Paint);
        Ok(())
    }

    #[test]
    fn lasso_dismissal_and_layer_changes_never_leave_a_stale_outline() -> Result<(), String> {
        let mut e = editor();
        let page = e.page(64, 32);
        assert!(e.toggle_lasso().is_err());
        assert_eq!(e.lasso_outline(), None);
        e.new_raster()?;
        e.new_raster()?;
        let revision = e.drawing.revision();
        e.toggle_lasso()?;
        for [x, y] in [[2, 2], [12, 2], [12, 12]] {
            e.lasso_click(&page, x, y)?;
        }
        e.remove_lasso_point();
        assert_eq!(e.lasso_outline(), Some(&[[2f32, 2.], [12., 2.]][..]));
        assert!(e.lasso_target().is_err());
        e.lasso_click(&page, 12, 12)?;
        assert_eq!(e.lasso_target()?.1.len(), 3);
        assert_eq!(e.drawing.revision(), revision);
        // Returning to the layer must not revive the outline picked on it.
        e.layer(LayerAction::Below)?;
        assert_eq!(e.lasso_outline(), Some(&[][..]));
        e.layer(LayerAction::Above)?;
        assert_eq!(e.lasso_outline(), Some(&[][..]));
        e.lasso_click(&page, 5, 5)?;
        assert_eq!(e.lasso_outline(), Some(&[[5f32, 5.]][..]));
        e.layer(LayerAction::Toggle)?;
        assert_eq!(e.lasso_outline(), Some(&[][..]));
        assert!(e.lasso_click(&page, 6, 6).is_err());
        e.history(false);
        e.lasso_click(&page, 6, 6)?;
        assert_eq!(e.lasso_outline(), Some(&[[6f32, 6.]][..]));
        e.toggle_lasso()?;
        assert_eq!(e.lasso_outline(), None);
        e.lasso_click(&page, 7, 7)?;
        assert_eq!(e.lasso_outline(), None);
        assert!(e.lasso_target().is_err());
        assert_eq!(e.tool, Tool::Paint);
        Ok(())
    }

    #[test]
    fn invalid_regions_do_not_mutate_or_drop_history() -> Result<(), String> {
        let mut e = editor();
        e.new_raster()?;
        for text in [
            "",
            "0,0,1",
            "1,1,2,2,1",
            "1,-1,2,2",
            "0,0,f,3",
            "0,0,1,1,2,3,4",
        ] {
            assert!(Region::parse(text, false).is_err());
            assert!(Region::parse(text, true).is_err());
        }
        let before = e.drawing.revision();
        assert!(e.edit_region(Region::parse("0,0,1,1,-1,1", true)?).is_err());
        assert!(e.edit_region(Region::parse("0,0,0,32", false)?).is_err());
        assert!(e.rename(" ".into()).is_err());
        assert_eq!(before, e.drawing.revision());
        e.history(false);
        assert_eq!(e.drawing.layer_count(), 0);
        Ok(())
    }

    #[test]
    fn each_constructed_outline_is_editable_after_history_and_save() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.editor.brush(0x305080, 2.)?;
        assert!(s.editor.construct(Shape::Ellipse, "0,0,2,2").is_err());
        assert!(s.editor.construct(Shape::Line, "NaN,2,3,4").is_err());
        assert!(s.editor.construct(Shape::Bezier, "0,0,1,2").is_err());
        assert!(!s.editor.dirty);
        for (kind, args) in [
            (Shape::Line, "1,2,10,5"),
            (Shape::Rectangle, "22,3,38,14"),
            (Shape::Ellipse, "51,17,10,9"),
            (Shape::Bezier, "2,22,13,29,27,15,44,29"),
        ] {
            let index = s.editor.drawing.layer_count();
            let before = s.editor.drawing.pixels().to_vec();
            s.edit(|e| e.construct(kind, args))?;
            assert_eq!(s.editor.selected_layer(), Some(index));
            assert!(s.editor.drawing.layer_point_count(index) >= 2);
            assert!(!s.editor.drawing.is_raster(index));
            assert_eq!(s.editor.drawing.layer_rgb(index), Some(0x305080));
            let after = s.editor.drawing.pixels().to_vec();
            assert_ne!(after, before);
            let mut checkpoint = s.recovery.restore()?.unwrap();
            assert!(checkpoint.undo());
            assert_eq!(checkpoint.pixels(), before);
            assert!(checkpoint.redo());
            assert_eq!(checkpoint.pixels(), after);
        }
        let path = dir.0.join("outlines.crow");
        s.save_copy(&path)?;
        let mut loaded = Editor::read(&path)?;
        assert!(loaded.drawing.matches_project(&s.editor.drawing));
        let before = loaded.drawing.pixels().to_vec();
        loaded.transform(crate::transform::Transform::Nudge(1, 0))?;
        assert_ne!(loaded.drawing.pixels(), before);
        loaded.history(false);
        assert_eq!(loaded.drawing.pixels(), before);
        Ok(())
    }
    #[test]
    fn zoomed_capture_ends_at_client_edges_for_ink_and_eraser() -> Result<(), String> {
        let mut e = editor();
        e.zoom([128, 64], 2., None);
        let page = e.page(128, 64);
        e.pointer(
            1,
            true,
            false,
            &page,
            &[sample(20, 1024), sample(130, 1024), sample(10, 1024)],
        )?;
        assert!(!e.in_contact());
        let mut visible = Drawing::new(64, 32)?;
        visible.begin(18.5, 18., 1.);
        assert!(visible.end());
        assert_eq!(e.drawing.pixels(), visible.pixels());
        e.drawing.begin(52., 18., 1.);
        assert!(e.drawing.end());
        let before = e.drawing.pixels().to_vec();
        e.tool = Tool::StrokeEraser;
        e.pointer(
            2,
            true,
            false,
            &page,
            &[sample(144, 1024), sample(130, 1024), sample(72, 1024)],
        )?;
        assert!(!e.in_contact());
        assert_eq!(e.drawing.pixels(), before);
        Ok(())
    }

    #[test]
    fn fractional_scroll_back_to_fit_clears_saved_view() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.edit(|e| e.pointer(1, true, true, &e.page(128, 64), &[sample(32, 1024)]))?;
        for delta in 1..=120 {
            let ticks = f64::from(delta) / 120.;
            s.editor.zoom([128, 64], 2f64.powf(ticks), Some([40, 30]));
            if delta == 1 {
                s.save_view()?;
                assert!(s.view_path.is_file());
            }
            s.editor.zoom([128, 64], 2f64.powf(-ticks), Some([40, 30]));
            assert_eq!(s.editor.view, View::default());
        }
        s.save_view()?;
        assert!(!s.view_path.exists());
        Ok(())
    }

    #[test]
    fn zoom_keeps_anchor_and_bounds_and_blocks_contact_changes() -> Result<(), String> {
        let mut e = editor();
        let size = [128, 64];
        e.zoom(size, 2., Some([48, 20]));
        let page = e.page(128, 64);
        assert_eq!(
            (page.x, page.y, page.width, page.height),
            (-48, -20, 256, 128)
        );
        e.pan(size, -12, 8);
        let page = e.page(128, 64);
        assert_eq!((page.x, page.y), (-60, -12));
        assert!(!e.dirty && !e.drawing.can_undo());
        let snapshot = e.view;
        e.pointer(7, true, false, &page, &[sample(35, 1024)])?;
        e.pan(size, 10, 10);
        e.zoom(size, 3., None);
        assert_eq!(e.view, snapshot);
        e.cancel();
        e.pan(size, i32::MAX, i32::MIN);
        let page = e.page(128, 64);
        assert_eq!((page.x, page.y), (0, -64));
        e.zoom(size, 1024., None);
        assert_eq!(e.view.zoom, crate::view::MAX);
        e.zoom(size, 0.0001, None);
        assert_eq!(e.view.zoom, crate::view::MIN);
        let page = e.page(128, 64);
        assert_eq!((page.x, page.y, page.width, page.height), (48, 24, 32, 16));
        assert!(!e.dirty);
        Ok(())
    }

    #[test]
    fn zoomed_pen_history_matches_canvas_coordinates_after_save_and_recovery() -> Result<(), String>
    {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let mut expected = Drawing::new(64, 32)?;
        let view_path = dir.0.join("view.json");
        s.editor.zoom([128, 64], 2., None);
        s.editor.pan([128, 64], 16, 8);
        s.save_view()?;
        assert!(!view_path.exists());
        let view = s.editor.view;
        let page = s.editor.page(128, 64);
        assert_eq!((page.x, page.y), (-48, -24));
        s.edit(|e| {
            e.pointer(
                8,
                true,
                true,
                &page,
                &[sample(96, 0), sample(80, 768), sample(16, 256)],
            )
        })?;
        expected.begin(16., 16., 0.25);
        expected.push(32., 16., 0.75);
        assert!(expected.end());
        assert_eq!(s.editor.drawing.pixels(), expected.pixels());
        assert!(view_path.exists());
        assert_eq!(View::restore(&view_path, &expected)?, View::default());
        drop(s);
        let (mut s, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert!(s.recovered && s.view_warning.is_none());
        assert_eq!(s.editor.view, view);
        assert_eq!(s.editor.drawing.pixels(), expected.pixels());
        s.edit(|e| {
            e.history(false);
            Ok(())
        })?;
        assert_eq!(s.editor.view, view);
        assert_eq!(s.editor.drawing.layer_count(), 0);
        s.edit(|e| {
            e.history(true);
            Ok(())
        })?;
        assert_eq!(s.editor.drawing.pixels(), expected.pixels());
        let copy = dir.0.join("zoomed.crow");
        s.save_copy(&copy)?;
        assert_eq!(s.editor.view, view);
        assert!(!view_path.exists());
        s.open(&copy)?;
        assert_eq!(s.editor.view, View::default());
        assert_eq!(s.editor.drawing.pixels(), expected.pixels());
        assert!(!s.editor.dirty);
        Ok(())
    }

    #[test]
    fn invalid_or_stale_views_cannot_hide_recovered_ink() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.edit(|e| e.construct(Shape::Line, "1,1,31,13"))?;
        let ink = s.editor.drawing.pixels().to_vec();
        let path = &dir.0.join("view.json");
        s.editor.zoom([64, 32], 2., None);
        s.save_view()?;
        let mut encoded: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        encoded["dimensions"][0] = 123.into();
        std::fs::write(path, serde_json::to_vec(&encoded).unwrap()).unwrap();
        assert_eq!(View::restore(path, &s.editor.drawing)?, View::default());
        std::fs::write(path, b"{broken").unwrap();
        drop(s);
        let (s, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert!(s.recovered && s.view_warning.is_some());
        assert_eq!(s.editor.view, View::default());
        assert_eq!(s.editor.drawing.pixels(), ink);
        Ok(())
    }
    #[test]
    fn disabled_layer_commands_leave_history_and_edits_alone() {
        use LayerAction::*;
        let mut e = editor();
        for action in [Pick(0), Above, Below, Raise, Lower, Toggle, Delete] {
            assert!(!e.layer_enabled(action));
            e.layer(action).unwrap();
        }
        assert_eq!(e.selected_layer(), None);
        assert!(!e.dirty);
        assert_eq!(e.drawing.revision(), 0);
        let page = e.page(64, 64);
        e.pointer(1, true, true, &page, &[sample(15, 1024)])
            .unwrap();
        let revision = e.drawing.revision();
        for action in [Above, Below, Raise, Lower, Pick(1)] {
            assert!(!e.layer_enabled(action));
            e.layer(action).unwrap();
        }
        assert_eq!(e.drawing.revision(), revision);
        e.pointer(2, true, false, &page, &[sample(55, 1024)])
            .unwrap();
        for action in [Pick(0), Above, Below, Raise, Lower, Toggle, Delete] {
            assert!(!e.layer_enabled(action));
            e.layer(action).unwrap();
        }
        assert!(e.in_contact());
        assert_eq!(e.drawing.revision(), revision);
        assert_eq!(e.drawing.layer_visible(0), Some(true));
        e.pointer(2, false, true, &page, &[sample(54, 1024)])
            .unwrap();
        assert_eq!(e.drawing.layer_count(), 2);
        assert_eq!(e.selected_layer(), Some(1));
        e.history(false);
        e.layer(Toggle).unwrap();
        assert_eq!(e.drawing.layer_count(), 1);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.layer(Delete).unwrap();
        assert_eq!(e.selected_layer(), None);
        e.history(false);
        assert_eq!(e.selected_layer(), Some(0));
        assert_eq!(e.drawing.layer_visible(0), Some(false));
        e.history(false);
        assert!(e.drawing.pixels().iter().any(|v| *v != 255));
    }

    #[test]
    fn selection_tracks_surviving_layer_after_erasing_below_it() {
        use LayerAction::*;
        let mut e = editor();
        let page = e.page(64, 64);
        for x in [6, 31, 57] {
            e.pointer(1, true, true, &page, &[sample(x, 512)]).unwrap();
        }
        assert_eq!(e.selected_layer(), Some(2));
        e.layer(Below).unwrap();
        let selected = e.drawing.layer_id(1).unwrap().to_owned();
        e.tool = Tool::StrokeEraser;
        e.pointer(2, true, true, &page, &[sample(6, 1024)]).unwrap();
        assert_eq!(e.selected_layer(), Some(0));
        assert_eq!(e.drawing.layer_id(0), Some(selected.as_str()));
        e.history(false);
        assert_eq!(e.selected_layer(), Some(1));
        e.layer(Above).unwrap();
        assert_eq!(e.selected_layer(), Some(2));
        e.layer(Pick(0)).unwrap();
        assert!(!e.layer_enabled(Lower));
        assert!(e.layer_enabled(Raise));
        e.layer(Above).unwrap();
        let below = e.drawing.layer_id(0).unwrap().to_owned();
        e.layer(Delete).unwrap();
        assert_eq!(e.selected_layer(), Some(0));
        assert_eq!(e.drawing.layer_id(0), Some(below.as_str()));
    }

    #[test]
    fn layer_edits_round_trip_pixels_visibility_ids_and_recovery_history() {
        use LayerAction::*;
        let dir = Sandbox::new();
        let mut s = dir.session();
        for rgb in [0xff0000, 0x0000ff] {
            s.editor.brush(rgb, 12.).unwrap();
            s.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(24, 1024)]))
                .unwrap();
        }
        let mut blue_only = editor();
        blue_only.brush(0x0000ff, 12.).unwrap();
        blue_only
            .pointer(1, true, true, &blue_only.page(64, 64), &[sample(24, 1024)])
            .unwrap();
        let blue = s.editor.drawing.pixels().to_vec();
        let red_id = s.editor.drawing.layer_id(0).unwrap().to_owned();
        s.save_copy(&dir.0.join("before.crow")).unwrap();
        s.edit(|e| e.layer(Pick(0))).unwrap();
        assert!(!s.editor.dirty);
        assert!(s.recovery.restore().unwrap().is_none());
        s.edit(|e| e.layer(Raise)).unwrap();
        assert!(s.editor.dirty);
        let red = s.editor.drawing.pixels().to_vec();
        assert_ne!(blue, red);
        assert_eq!(s.editor.selected_layer(), Some(1));
        assert_eq!(s.editor.drawing.layer_id(1), Some(red_id.as_str()));
        assert_eq!(s.recovery.restore().unwrap().unwrap().pixels(), red);
        s.edit(|e| {
            e.history(false);
            Ok(())
        })
        .unwrap();
        assert_eq!(s.editor.selected_layer(), Some(0));
        assert_eq!(s.editor.drawing.pixels(), blue);
        s.edit(|e| {
            e.history(true);
            Ok(())
        })
        .unwrap();
        assert_eq!(s.editor.selected_layer(), Some(1));
        assert_eq!(s.editor.drawing.pixels(), red);
        s.edit(|e| e.layer(Lower)).unwrap();
        assert_eq!(s.editor.drawing.pixels(), blue);
        s.edit(|e| e.layer(Raise)).unwrap();
        s.edit(|e| e.layer(Toggle)).unwrap();
        assert_eq!(s.editor.drawing.pixels(), blue_only.drawing.pixels());
        assert_eq!(
            s.editor.layer_label(1, |s| s),
            "Layer 2 of 2 · Ink 1 · #FF0000 · Hidden"
        );
        let path = dir.0.join("hidden.crow");
        s.save_copy(&path).unwrap();
        drop(s);
        let (mut reopened, _) = Session::launch(&dir.0, [path].into_iter()).unwrap();
        assert_eq!(reopened.editor.drawing.layer_id(1), Some(red_id.as_str()));
        assert_eq!(reopened.editor.drawing.layer_visible(1), Some(false));
        assert_eq!(reopened.editor.drawing.pixels(), blue_only.drawing.pixels());
        reopened.edit(|e| e.layer(Toggle)).unwrap();
        assert_eq!(reopened.editor.drawing.pixels(), red);
        reopened.edit(|e| e.layer(Delete)).unwrap();
        assert_eq!(reopened.editor.drawing.pixels(), blue_only.drawing.pixels());
        drop(reopened);
        let (mut restored, _) = Session::launch(&dir.0, std::iter::empty()).unwrap();
        assert!(restored.recovered);
        assert_eq!(restored.editor.drawing.layer_count(), 1);
        restored
            .edit(|e| {
                e.history(false);
                Ok(())
            })
            .unwrap();
        assert_eq!(restored.editor.drawing.layer_id(1), Some(red_id.as_str()));
        assert_eq!(restored.editor.drawing.pixels(), red);
        restored
            .edit(|e| {
                e.history(false);
                Ok(())
            })
            .unwrap();
        assert_eq!(restored.editor.drawing.layer_visible(1), Some(false));
        assert_eq!(restored.editor.drawing.pixels(), blue_only.drawing.pixels());
        for _ in 0..2 {
            restored
                .edit(|e| {
                    e.history(true);
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(restored.editor.drawing.layer_count(), 1);
        assert_eq!(restored.editor.drawing.pixels(), blue_only.drawing.pixels());
    }

    #[test]
    fn dragging_a_point_previews_then_checkpoints_one_exact_edit() -> Result<(), String> {
        use crate::transform::Transform::Points;
        let dir = Sandbox::new();
        let mut s = dir.session();
        let e = &mut s.editor;
        e.drawing.begin(3., 12., 1.);
        e.drawing.push(31.25, 16., 0.35);
        e.drawing.push(63., 29., 0.);
        assert!(e.drawing.end());
        e.transform(Points)?;
        e.zoom([128, 80], 2., None);
        e.pan([128, 80], 12, 8);
        let page = e.page(128, 80);
        assert_eq!(
            (page.x, page.y, page.width, page.height),
            (-52, -16, 256, 128)
        );
        let old = e.drawing.layer_point(0, 1).unwrap();
        let before = e.drawing.pixels().to_vec();
        let history = e.drawing.undo_len();
        let view = e.view;
        let pen = |x, y, pressure| Sample {
            y,
            ..sample(x, pressure)
        };
        assert!(e.pick_point(&page, 84, 48).is_none());
        s.edit(|e| e.pointer(5, true, false, &page, &[pen(76, 46, 0)]))?;
        s.edit(|e| {
            e.pointer(
                5,
                false,
                false,
                &page,
                &[pen(100, 30, 1024), pen(92, 38, 302)],
            )
        })?;
        assert_eq!(s.editor.point_drag.as_ref().unwrap().position, [37.25, 12.]);
        s.edit(|e| e.pointer(4, false, true, &page, &[pen(82, 48, 20)]))?;
        s.editor.pan(page.client, 10, 20);
        s.editor.zoom(page.client, 0.5, None);
        assert_eq!(s.editor.view, view);
        assert!(s.editor.owns(5));
        assert_eq!(s.editor.drawing.layer_point(0, 1), Some(old));
        assert_eq!(s.editor.drawing.pixels(), before);
        assert!(!s.editor.dirty);
        assert!(s.recovery.restore()?.is_none());
        s.edit(|e| {
            e.pointer(
                5,
                false,
                true,
                &page,
                &[Sample {
                    contact: false,
                    ..pen(104, 26, 0)
                }],
            )
        })?;
        assert_eq!(s.editor.selected_point(), Some(1));
        assert!(!s.editor.in_contact());
        assert!(s.editor.dirty);
        assert_eq!(s.editor.drawing.undo_len(), history + 1);
        let after = s.editor.drawing.pixels().to_vec();
        assert_ne!(after, before);
        let mut saved = s.recovery.restore()?.unwrap();
        assert_eq!(saved.layer_point(0, 1), Some((38.25, 11., old.2)));
        assert_eq!(saved.pixels(), after);
        assert!(saved.undo());
        assert_eq!(saved.layer_point(0, 1), Some(old));
        assert_eq!(saved.pixels(), before);
        assert!(saved.redo());
        assert_eq!(saved.pixels(), after);
        let copy = dir.0.join("points.crow");
        s.save_copy(&copy)?;
        assert!(saved.matches_project(&Editor::read(&copy)?.drawing));
        Ok(())
    }

    #[test]
    fn point_drag_misses_cancellation_and_rejections_preserve_redo() -> Result<(), String> {
        use crate::transform::Transform::*;
        let mut e = editor();
        e.drawing.begin(8., 16., 1.);
        e.drawing.push(36., 16., 0.35);
        assert!(e.drawing.end());
        e.transform(Points)?;
        e.transform(Nudge(1, 0))?;
        e.history(false);
        e.dirty = false;
        let rev = e.drawing.revision();
        let page = e.page(64, 80);
        e.pointer(1, true, true, &page, &[sample(60, 1024)])?;
        assert_eq!(e.selected_point(), Some(0));
        e.pointer(1, true, false, &page, &[sample(36, 512)])?;
        e.pointer(1, false, true, &page, &[sample(37, 0)])?;
        assert_eq!(e.selected_point(), Some(1));
        for action in 0..7 {
            e.pointer(1, true, false, &page, &[sample(8, 512)])?;
            e.pointer(1, false, false, &page, &[sample(18, 1)])?;
            match action {
                0 => e.cancel(),
                1 => e.history(false),
                2 => e.finish()?,
                3 => e.pointer(1, false, true, &page, &[sample(64, 512)])?,
                6 => e.pointer(1, false, true, &e.page(64, 90), &[sample(20, 512)])?,
                4 => e.pointer(
                    1,
                    false,
                    true,
                    &page,
                    &[Sample {
                        pen_eraser: true,
                        ..sample(21, 512)
                    }],
                )?,
                _ => e.pointer(
                    1,
                    false,
                    true,
                    &page,
                    &[
                        sample(21, 512),
                        Sample {
                            canceled: true,
                            ..sample(20, 512)
                        },
                    ],
                )?,
            }
            assert!(!e.in_contact() && e.point_drag.is_none());
            e.pointer(1, false, true, &page, &[sample(21, 512)])?;
            assert_eq!(e.selected_point(), Some(1));
        }
        e.pointer(1, true, false, &page, &[sample(8, 512)])?;
        assert!(e
            .pointer(1, false, true, &page, &[sample(36, 512)])
            .is_err());
        assert!(!e.in_contact() && e.point_drag.is_none() && !e.dirty);
        assert_eq!(e.drawing.revision(), rev);
        assert_eq!(e.drawing.layer_count(), 1);
        e.history(true);
        assert_eq!(e.drawing.layer_point(0, 0).unwrap().0, 9.);
        Ok(())
    }

    #[test]
    fn zoomed_out_point_ties_follow_keyboard_selection_and_exclude_lasso() -> Result<(), String> {
        use crate::transform::Transform::*;
        let mut e = editor();
        e.drawing.begin(8., 16., 1.);
        e.drawing.push(9., 16., 0.1);
        assert!(e.drawing.end());
        e.new_raster()?;
        e.toggle_lasso()?;
        e.layer(LayerAction::Pick(0))?;
        e.transform(Points)?;
        assert!(e.lasso.is_none());
        e.transform(Next)?;
        let page = e.page(16, 80);
        let mouse = |x| Sample {
            pressure: None,
            ..sample(x, 0)
        };
        e.pointer(1, true, false, &page, &[mouse(2)])?;
        e.pointer(1, false, true, &page, &[mouse(3)])?;
        assert_eq!(e.drawing.layer_point(0, 0).unwrap().0, 8.);
        assert_eq!(e.drawing.layer_point(0, 1).unwrap().0, 13.);
        e.layer(LayerAction::Toggle)?;
        assert!(e.pick_point(&page, 3, 40).is_none());
        Ok(())
    }

    #[test]
    fn history_matches_direct_stroke_with_letterbox_and_pressure() {
        let mut e = editor();
        let page = e.page(128, 128);
        assert_eq!((page.x, page.y, page.width, page.height), (0, 32, 128, 64));
        e.pointer(7, true, false, &page, &[sample(4, 0)]).unwrap();
        e.pointer(
            7,
            false,
            false,
            &page,
            &[sample(112, 1024), sample(36, 512), sample(10, 128)],
        )
        .unwrap();
        e.pointer(9, false, true, &page, &[sample(90, 1024)])
            .unwrap();
        assert!(e.owns(7));
        e.pointer(7, false, true, &page, &[sample(126, 0)]).unwrap();
        let mut oracle = Drawing::new(64, 32).unwrap();
        oracle.begin(5., 4., 0.125);
        oracle.push(18., 4., 0.5);
        oracle.push(56., 4., 1.);
        assert!(oracle.end());
        assert_eq!(e.drawing.pixels(), oracle.pixels());
        e.history(false);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.history(true);
        assert_eq!(e.drawing.pixels(), oracle.pixels());
    }
    #[test]
    fn cancellation_and_margin_do_not_replace_redo() {
        let mut e = editor();
        let page = e.page(64, 64);
        e.pointer(1, true, true, &page, &[sample(24, 700)]).unwrap();
        e.history(false);
        e.pointer(2, true, false, &page, &[sample(44, 512)])
            .unwrap();
        assert!(e.drawing.pixels().contains(&27));
        e.pointer(
            2,
            false,
            true,
            &page,
            &[Sample {
                canceled: true,
                ..sample(12, 512)
            }],
        )
        .unwrap();
        e.pointer(3, true, false, &page, &[sample(-2, 1024)])
            .unwrap();
        e.pointer(3, false, true, &page, &[sample(8, 1024)])
            .unwrap();
        assert!(e.drawing.can_redo());
        assert!(!e.drawing.can_undo());
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
    }
    #[test]
    fn pen_eraser_is_temporary_and_misses_leave_redo_intact() {
        let mut e = editor();
        let page = e.page(64, 64);
        let erase = |x| Sample {
            pen_eraser: true,
            ..sample(x, 512)
        };
        e.pointer(1, true, true, &page, &[erase(5)]).unwrap();
        assert!(!e.dirty);
        e.pointer(2, true, true, &page, &[sample(32, 512), sample(15, 512)])
            .unwrap();
        let ink = e.drawing.pixels().to_vec();
        e.pointer(3, true, false, &page, &[erase(25)]).unwrap();
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.cancel();
        assert_eq!(e.drawing.pixels(), ink);
        e.pointer(4, true, true, &page, &[erase(25)]).unwrap();
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.history(false);
        assert_eq!(e.drawing.pixels(), ink);
        e.tool = Tool::StrokeEraser;
        e.pointer(5, true, true, &page, &[sample(60, 512)]).unwrap();
        assert!(e.drawing.can_redo());
        e.history(true);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.history(false);
        e.pointer(6, true, true, &page, &[sample(25, 512)]).unwrap();
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        assert!(!e.drawing.can_redo());
    }

    #[test]
    fn changing_brush_during_contact_only_affects_the_next_stroke() {
        let mut e = editor();
        let page = e.page(64, 64);
        e.pointer(1, true, false, &page, &[sample(10, 512)])
            .unwrap();
        e.brush(0xb5247a, 16.).unwrap();
        assert!(e.in_contact());
        e.pointer(1, false, true, &page, &[sample(42, 512)])
            .unwrap();
        let mut oracle = Drawing::new(64, 32).unwrap();
        oracle.begin(10., 24., 0.5);
        oracle.push(42., 24., 0.5);
        assert!(oracle.end());
        assert_eq!(e.drawing.pixels(), oracle.pixels());
        e.pointer(2, true, true, &page, &[sample(60, 512)]).unwrap();
        oracle.set_brush(0xb5247a, 16.).unwrap();
        oracle.begin(60., 24., 0.5);
        assert!(oracle.end());
        assert_eq!(e.drawing.pixels(), oracle.pixels());
    }

    // Sharp turns, so a smoothed path cannot coincide with the raw samples.
    // Client y 30 and 46 land on document y 14 and 30.
    fn zigzag() -> Vec<Sample> {
        (0..12)
            .map(|i| Sample {
                y: if i % 2 == 0 { 30 } else { 46 },
                ..sample(4 + 5 * i, 512)
            })
            .collect()
    }

    // One pointer message per sample, as Windows delivers an uncoalesced stroke.
    fn stroke(e: &mut Editor, id: u32, samples: &[Sample]) -> Result<(), String> {
        let page = e.page(64, 64);
        let last = samples.len() - 1;
        for (i, p) in samples.iter().enumerate() {
            e.pointer(id, i == 0, i == last, &page, std::slice::from_ref(p))?;
        }
        Ok(())
    }

    #[test]
    fn ink_smoothing_starts_vector_brush_strokes_through_the_engine() -> Result<(), String> {
        let points = zigzag();
        let oracle = |smoothing: Option<u8>| {
            let mut d = Drawing::new(64, 32).unwrap();
            for (i, p) in points.iter().enumerate() {
                let (x, y) = (p.x as f32, (p.y - 16) as f32);
                match (i, smoothing) {
                    (0, Some(s)) => d.begin_smoothed(x, y, 0.5, s),
                    (0, None) => d.begin(x, y, 0.5),
                    _ => d.push_pen(x, y, 0.5, 0., 0.),
                }
            }
            assert!(d.end());
            d.pixels().to_vec()
        };
        let raw = oracle(None);
        assert_eq!(oracle(Some(0)), raw);
        // The default reproduces the existing brush exactly.
        let mut e = editor();
        assert_eq!(e.smoothing, 0);
        stroke(&mut e, 1, &points)?;
        assert_eq!(e.drawing.pixels(), raw);
        for smoothing in [45, 90] {
            let mut e = editor();
            e.set_smoothing(smoothing);
            stroke(&mut e, 1, &points)?;
            let smoothed = oracle(Some(smoothing));
            assert_ne!(smoothed, raw, "{smoothing}");
            assert_eq!(e.drawing.pixels(), smoothed, "{smoothing}");
            assert!(e.dirty);
            // The smoothed stroke is a single Undo step.
            e.history(false);
            assert!(e.drawing.pixels().iter().all(|v| *v == 255));
            e.history(true);
            assert_eq!(e.drawing.pixels(), smoothed, "{smoothing}");
        }
        // Out-of-range input is clamped, and a change during contact waits.
        let mut e = editor();
        e.set_smoothing(200);
        assert_eq!(e.smoothing, 90);
        e.set_smoothing(30);
        let page = e.page(64, 64);
        e.pointer(2, true, false, &page, &[sample(10, 512)])?;
        e.set_smoothing(0);
        assert_eq!(e.smoothing, 30);
        e.cancel();
        e.set_smoothing(0);
        assert_eq!(e.smoothing, 0);
        Ok(())
    }

    #[test]
    fn ink_smoothing_leaves_erasers_and_raster_tools_unchanged() -> Result<(), String> {
        let tools = [
            Tool::StrokeEraser,
            Tool::Brush,
            Tool::Paint,
            Tool::PixelEraser,
            Tool::Smudge,
        ];
        let run = |smoothing: u8| -> Result<Vec<(usize, Vec<u8>)>, String> {
            let mut results = Vec::new();
            for (case, tool) in tools.into_iter().enumerate() {
                let mut e = editor();
                e.drawing.begin(4., 22., 1.);
                e.drawing.push(60., 22., 1.);
                assert!(e.drawing.end());
                if tool != Tool::StrokeEraser && tool != Tool::Brush {
                    e.new_raster()?;
                    e.tool = Tool::Paint;
                    let line: Vec<Sample> = (0..8).map(|i| sample(4 + 8 * i, 512)).collect();
                    stroke(&mut e, 1, &line)?;
                }
                let before = (e.drawing.layer_count(), e.drawing.pixels().to_vec());
                e.tool = tool;
                e.set_smoothing(smoothing);
                let mut points = zigzag();
                for p in &mut points {
                    // The Brush case is a pen's eraser end, which must stay unsmoothed.
                    p.pen_eraser = tool == Tool::Brush;
                }
                stroke(&mut e, 2, &points)?;
                let after = (e.drawing.layer_count(), e.drawing.pixels().to_vec());
                assert_ne!(after, before, "{case}");
                results.push(after);
            }
            Ok(results)
        };
        let plain = run(0)?;
        // Both stroke erasers removed the crossed ink layer.
        assert_eq!((plain[0].0, plain[1].0), (0, 0));
        assert_eq!(run(90)?, plain);
        Ok(())
    }

    #[test]
    fn ink_smoothing_is_session_only_and_survives_open() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        assert_eq!(s.editor.smoothing, 0);
        s.editor.set_smoothing(60);
        stroke(&mut s.editor, 1, &zigzag())?;
        let path = dir.0.join("smoothed.crow");
        s.save_copy(&path)?;
        // The project stores only the drawing, so a cold open starts at zero.
        assert_eq!(Editor::read(&path)?.smoothing, 0);
        s.open(&path)?;
        assert_eq!(s.editor.smoothing, 60);
        Ok(())
    }

    #[test]
    fn undo_during_stroke_preserves_previous_ink() {
        let mut e = editor();
        let page = e.page(64, 64);
        e.pointer(1, true, true, &page, &[sample(16, 512)]).unwrap();
        let first = e.drawing.pixels().to_vec();
        e.pointer(2, true, false, &page, &[sample(48, 512)])
            .unwrap();
        e.history(true);
        assert!(e.owns(2));
        assert_ne!(e.drawing.pixels(), first);
        e.history(false);
        e.pointer(2, false, true, &page, &[sample(40, 512)])
            .unwrap();
        assert_eq!(e.drawing.pixels(), first);
        e.history(false);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
    }

    #[test]
    fn rejected_stroke_preserves_saved_pixels_and_dirty_state() {
        let mut drawing = Drawing::new(64, 32).unwrap();
        for _ in 0..1024 {
            drawing.begin(5., 5., 0.5);
            assert!(drawing.end());
        }
        let saved = drawing.pixels().to_vec();
        let mut e = Editor::new(drawing);
        let page = e.page(64, 64);
        assert!(e.pointer(1, true, true, &page, &[sample(50, 512)]).is_err());
        assert!(!e.dirty);
        assert!(!e.owns(1));
        assert_eq!(e.drawing.pixels(), saved);
        e.history(false);
        e.pointer(2, true, true, &page, &[sample(50, 512)]).unwrap();
        assert_ne!(e.drawing.pixels(), saved);
        assert!(e.dirty);
        assert!(e.pointer(3, true, true, &page, &[sample(32, 512)]).is_err());
        assert!(e.dirty);
    }

    #[test]
    fn failed_open_keeps_unsaved_stroke_and_history() {
        let dir = Sandbox::new();
        let mut session = dir.session();
        session
            .editor
            .pointer(
                1,
                true,
                true,
                &session.editor.page(64, 64),
                &[sample(28, 816)],
            )
            .unwrap();
        let ink = session.editor.drawing.pixels().to_vec();
        let mut truncated = session.editor.drawing.encode().unwrap();
        truncated.pop();
        let path =
            std::env::temp_dir().join(format!("crossdraw-{}-truncated.crow", std::process::id()));
        let mut file = File::create_new(&path).unwrap();
        file.write_all(&truncated).unwrap();
        drop(file);
        assert!(session.open(&path).is_err());
        assert_eq!(session.editor.drawing.pixels(), ink);
        assert!(session.editor.dirty);
        session.editor.history(false);
        assert!(session.editor.drawing.pixels().iter().all(|v| *v == 255));
        session.editor.history(true);
        assert_eq!(session.editor.drawing.pixels(), ink);
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn interrupted_save_drops_the_unverified_copy() {
        const OUTPUT: &str = "CROSSDRAW_INTERRUPTED_SAVE";
        if let Some(path) = std::env::var_os(OUTPUT) {
            // Exit during readback, before any Rust destructor or error handler can run.
            Editor::write_new(Path::new(&path), b"partial", |_| std::process::exit(77)).unwrap();
            unreachable!()
        }
        let dir = Sandbox::new();
        let path = dir.0.join("interrupted.crow");
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(OUTPUT, &path)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(77), "{child:?}");
        assert!(!path.try_exists().unwrap());
        let mut e = editor();
        e.save_copy(&path).unwrap();
        assert!(Editor::read(&path).is_ok());
        let original = std::fs::read(&path).unwrap();
        assert!(e.save_copy(&path).is_err());
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_write_removes_only_the_new_copy() {
        const OUTPUT: &str = "CROSSDRAW_LIMITED_SAVE";
        if let Some(path) = std::env::var_os(OUTPUT) {
            let mut e = editor();
            for x in 5..15 {
                e.pointer(1, true, true, &e.page(64, 64), &[sample(x, 512)])
                    .unwrap();
            }
            assert!(e.drawing.encode().unwrap().len() > 1024);
            let error = e.save_copy(Path::new(&path)).unwrap_err();
            assert!(error.contains("incomplete copy was removed"), "{error}");
            assert!(e.dirty);
            return;
        }
        // Bound the output size in a child so this test causes a real short write
        // without changing other tests' signal dispositions or resource limits.
        let path =
            std::env::temp_dir().join(format!("crossdraw-{}-limited.crow", std::process::id()));
        let child = std::process::Command::new("sh")
            .args([
                "-c",
                r#"trap '' XFSZ && ulimit -f 1 && exec "$@""#,
                "save-copy",
            ])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(OUTPUT, &path)
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        assert!(
            String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        assert!(!path.try_exists().unwrap());
    }

    #[test]
    fn save_copy_and_exports_refuse_streams_without_clearing_recovery() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut session = dir.session();
        session.edit(|e| e.pointer(7, true, true, &e.page(64, 64), &[sample(17, 768)]))?;
        let original = dir.0.join("original.crow");
        let data = include_bytes!("../../fixtures/masks.crow");
        std::fs::write(&original, data).unwrap();
        let stream = dir.0.join("original.crow:second.crow");
        assert!(session.save_copy(&stream).is_err());
        assert!(!stream.exists());
        let export = dir.0.join("original.crow:export.png");
        assert!(session.editor.write(&export, Format::Png).is_err());
        assert!(!export.exists());
        let wrong = dir.0.join("project.png");
        assert!(session.save_copy(&wrong).is_err());
        assert!(!wrong.exists());
        assert_eq!(std::fs::read(original).unwrap(), data);
        assert!(session.editor.dirty);
        let draft = session.recovery.restore()?.unwrap();
        assert!(session.editor.drawing.matches_project(&draft));
        session.save_copy(&dir.0.join("second.CROW"))?;
        assert!(!session.editor.dirty && session.recovery.restore()?.is_none());
        Ok(())
    }

    #[test]
    fn launch_with_long_unicode_path_matches_save_copy() {
        let mut e = editor();
        e.pointer(7, true, true, &e.page(64, 64), &[sample(8, 1024)])
            .unwrap();
        let dir = std::env::temp_dir().join(format!("crossdraw-{}-unicode", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let subdir = dir.join("forest".repeat(30));
        std::fs::create_dir(&subdir).unwrap();
        let path = subdir.join(format!("Étoile 星の絵 ✒ {}.crow", "art".repeat(35)));
        assert!(path.to_str().unwrap().encode_utf16().count() > 260);
        e.save_copy(&path).unwrap();
        let sandbox = Sandbox::new();
        let mut opened = Session::launch(&sandbox.0, [path.clone()].into_iter())
            .unwrap()
            .0
            .editor;
        assert_eq!(opened.drawing.pixels(), e.drawing.pixels());
        assert!(!opened.dirty);
        opened.history(false);
        assert_ne!(opened.drawing.pixels(), e.drawing.pixels());
        opened.history(true);
        assert_eq!(opened.drawing.pixels(), e.drawing.pixels());
        assert!(Session::launch(&sandbox.0, [path.clone(), path.clone()].into_iter()).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(Session::launch(&sandbox.0, [path].into_iter()).is_err());
        std::fs::remove_dir(subdir).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn corrupt_drafts_remain_intact_and_launch_reports_the_folder() {
        let dir = Sandbox::new();
        let path = dir.0.join("draft-a");
        std::fs::write(&path, b"interrupted").unwrap();
        let Err(error) = Session::launch(&dir.0, std::iter::empty()) else {
            panic!("Unexpected blank drawing after a damaged recovery file");
        };
        assert!(error.contains(&dir.0.display().to_string()));
        assert_eq!(std::fs::read(&path).unwrap(), b"interrupted");
    }

    #[test]
    fn restart_keeps_unsaved_history_and_defers_requested_file() {
        let dir = Sandbox::new();
        let mut session = dir.session();
        let requested = dir.0.join("other.crow");
        session.save_copy(&requested).unwrap();
        assert!(Session::launch(&dir.0, std::iter::empty()).is_err());
        session.editor.brush(0xea2710, 18.).unwrap();
        session
            .edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(12, 1024)]))
            .unwrap();
        let ink = session.editor.drawing.pixels().to_vec();
        session
            .edit(|e| {
                e.history(false);
                Ok(())
            })
            .unwrap();
        drop(session);
        let (mut restored, waiting) =
            Session::launch(&dir.0, [requested.clone()].into_iter()).unwrap();
        assert_eq!(waiting.as_ref(), Some(&requested));
        assert!(restored.editor.dirty);
        assert!(restored.recovered);
        assert_eq!(restored.editor.drawing.brush(), (0xea2710, 18.));
        assert_ne!(restored.editor.drawing.pixels(), ink);
        restored
            .edit(|e| {
                e.history(true);
                Ok(())
            })
            .unwrap();
        assert_eq!(restored.editor.drawing.pixels(), ink);
        assert!(restored.save_copy(&requested).is_err());
        assert!(restored.open(&dir.0.join("missing.crow")).is_err());
        drop(restored);
        let (mut again, _) = Session::launch(&dir.0, std::iter::empty()).unwrap();
        assert_eq!(again.editor.drawing.pixels(), ink);
        again.open(&requested).unwrap();
        assert!(again.recovery.restore().unwrap().is_none());
        assert!(!again.editor.dirty);
        assert!(!again.recovered);
        assert_ne!(again.editor.drawing.pixels(), ink);
    }

    #[test]
    fn image_exports_keep_recovery_until_verified_project_save() {
        let dir = Sandbox::new();
        let mut session = dir.session();
        session.editor.brush(0xa9342b, 30.).unwrap();
        assert!(session.editor.brush(0xa9342b, 65.).is_err());
        session
            .edit(|e| e.pointer(4, true, false, &e.page(64, 64), &[sample(10, 1024)]))
            .unwrap();
        assert!(session.recovery.restore().unwrap().is_none());
        session.edit(Editor::finish).unwrap();
        let png = dir.0.join("ink.png");
        let svg = dir.0.join("ink.svg");
        session.editor.write(&png, Format::Png).unwrap();
        session.editor.write(&svg, Format::Svg).unwrap();
        assert!(session.editor.write(&png, Format::Svg).is_err());
        let bytes = std::fs::read(png).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 64);
        let xml = std::fs::read_to_string(svg).unwrap();
        assert!(xml.contains("#a9342b"));
        assert!(session.editor.dirty);
        let original = session.editor.drawing.pixels().to_vec();
        assert_eq!(
            session.recovery.restore().unwrap().unwrap().pixels(),
            original
        );
        let project = dir.0.join("saved.crow");
        session.save_copy(&project).unwrap();
        assert!(session.recovery.restore().unwrap().is_none());
        assert!(!session.editor.dirty);
        assert_eq!(Editor::read(&project).unwrap().drawing.pixels(), original);
    }

    #[test]
    fn repeated_style_steps_preserve_endpoints_and_blend_edits_preserve_imported_alpha() {
        let mut e = editor();
        e.new_raster().unwrap();
        for _ in 0..10 {
            e.style(-10, None).unwrap();
        }
        assert_eq!(e.drawing.layer_opacity(0), Some(0.));
        for _ in 0..10 {
            e.style(10, None).unwrap();
        }
        assert_eq!(e.drawing.layer_opacity(0), Some(1.));
        let alpha = 129. / 255.;
        e.drawing.set_layer_style(0, alpha, Blend::Normal).unwrap();
        e.style(0, Some(Blend::Screen)).unwrap();
        assert_eq!(e.drawing.layer_opacity(0), Some(alpha));
        assert!(e.layer_label(0, |s| s).contains("Screen 51%"));
    }

    #[test]
    fn visible_fill_respects_another_layers_boundary_and_only_edits_the_paint_layer(
    ) -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let page = s.editor.page(64, 64);
        s.editor.drawing.add_line(32., 0., 32., 32.)?;
        let separator = s.editor.drawing.layer_pixels(0);
        s.edit(Editor::new_raster)?;
        let blank = s.editor.drawing.layer_pixels(1);
        s.editor.tool = Tool::FillVisible;
        s.editor.brush(0xfc2266, 12.)?;
        s.edit(|e| e.pointer(1, true, false, &page, &[sample(46, 1024), sample(14, 1024)]))?;
        assert!(!s.editor.in_contact());
        let result = s.editor.drawing.layer_pixels(1);
        assert_eq!(&result[..4], &[252, 34, 102, 255]);
        assert_eq!(&result[result.len() - 4..], &[0, 0, 0, 0]);
        assert_eq!(s.editor.drawing.layer_pixels(0), separator);
        assert!(s
            .recovery
            .restore()?
            .unwrap()
            .matches_project(&s.editor.drawing));
        for (redo, expected) in [(false, &blank), (true, &result)] {
            s.edit(|e| {
                e.history(redo);
                Ok(())
            })?;
            assert_eq!(&s.editor.drawing.layer_pixels(1), expected);
            assert_eq!(s.editor.drawing.layer_pixels(0), separator);
        }
        let path = dir.0.join("filled.crow");
        s.save_copy(&path)?;
        let copy = Editor::read(&path)?;
        assert_eq!(copy.drawing.layer_pixels(0), separator);
        assert_eq!(copy.drawing.layer_pixels(1), result);
        s.editor.history(false);
        s.editor.tool = Tool::Fill;
        s.editor
            .pointer(2, true, true, &page, &[sample(14, 1024)])?;
        let all = s.editor.drawing.layer_pixels(1);
        assert_eq!(&all[all.len() - 4..], &[252, 34, 102, 255]);
        Ok(())
    }

    // Repeating the seed behind a color boundary catches non-contiguous fills.
    fn bands() -> Vec<u8> {
        (0..64 * 32)
            .flat_map(|i| match i % 64 {
                16..=31 => [110, 92, 100, 255],
                32..=39 => [150, 150, 150, 255],
                40..=43 => [0, 0, 0, 255],
                _ => [100, 100, 100, 255],
            })
            .collect()
    }

    fn green_left_of(end: usize, base: &[u8]) -> Vec<u8> {
        base.chunks_exact(4)
            .enumerate()
            .flat_map(|(i, p)| {
                if i % 64 < end {
                    [0, 255, 0, 255]
                } else {
                    [p[0], p[1], p[2], p[3]]
                }
            })
            .collect()
    }

    #[test]
    fn fill_tolerance_is_shared_bounded_and_undoable() -> Result<(), String> {
        let mut e = editor();
        let page = e.page(64, 64);
        let source = bands();
        e.drawing.add_raster("Flats".into(), source.clone())?;
        e.new_raster()?;
        let blank = e.drawing.layer_pixels(1);
        let pristine = [&source, &blank];
        e.brush(0x00ff00, 12.)?;
        for (id, (tool, tolerance, end)) in [
            (Tool::Fill, 24, 32),
            (Tool::Fill, 64, 40),
            (Tool::FillVisible, 24, 32),
            (Tool::FillVisible, 64, 40),
        ]
        .into_iter()
        .enumerate()
        {
            let layer = usize::from(tool == Tool::FillVisible);
            e.layer(LayerAction::Pick(layer))?;
            e.tool = tool;
            e.set_tolerance(tolerance);
            let undo = e.drawing.undo_len();
            e.pointer(id as u32 + 1, true, true, &page, &[sample(8, 1024)])?;
            assert!(!e.in_contact());
            let filled = green_left_of(end, pristine[layer]);
            assert_eq!(
                e.drawing.layer_pixels(layer),
                filled,
                "{tool:?} {tolerance}"
            );
            assert_eq!(&e.drawing.layer_pixels(1 - layer), pristine[1 - layer]);
            assert_eq!(e.drawing.undo_len(), undo + 1);
            e.history(false);
            assert_eq!(&e.drawing.layer_pixels(layer), pristine[layer]);
            e.history(true);
            assert_eq!(e.drawing.layer_pixels(layer), filled);
            e.history(false);
        }
        e.tool = Tool::Paint;
        e.pointer(9, true, false, &page, &[sample(50, 1024)])?;
        assert!(e.in_contact());
        e.set_tolerance(0);
        assert_eq!(e.tolerance, 64);
        e.cancel();
        e.set_tolerance(0);
        assert_eq!(e.tolerance, 0);
        Ok(())
    }

    #[test]
    fn visible_fill_distinguishes_white_ink_from_transparency_with_tolerance() -> Result<(), String>
    {
        let mut e = editor();
        let page = e.page(64, 64);
        let paper: Vec<_> = (0..64 * 32)
            .flat_map(|i| if i % 64 < 32 { [0; 4] } else { [255; 4] })
            .collect();
        e.drawing.add_raster("White ink".into(), paper.clone())?;
        e.new_raster()?;
        let blank = e.drawing.layer_pixels(1);
        e.brush(0x00ff00, 12.)?;
        e.tool = Tool::FillVisible;
        for (tolerance, end) in [(0, 64), (24, 32), (64, 32)] {
            e.set_tolerance(tolerance);
            e.pointer(1, true, true, &page, &[sample(8, 1024)])?;
            assert_eq!(e.drawing.layer_pixels(1), green_left_of(end, &blank));
            assert_eq!(e.drawing.layer_pixels(0), paper);
            e.history(false);
            assert_eq!(e.drawing.layer_pixels(1), blank);
        }
        Ok(())
    }

    #[test]
    fn zero_tolerance_fills_exactly_like_the_existing_bucket() -> Result<(), String> {
        let source = bands();
        let mut e = editor();
        assert_eq!(e.tolerance, 0);
        let mut oracle = Drawing::new(64, 32)?;
        for d in [&mut e.drawing, &mut oracle] {
            d.add_raster("Flats".into(), source.clone())?;
            d.set_brush(0x00ff00, 12.)?;
        }
        let half = PaintOptions {
            opacity: 0.5,
            ..Default::default()
        };
        e.options = half;
        e.set_tolerance(64);
        e.set_tolerance(0);
        let page = e.page(64, 64);
        e.tool = Tool::Fill;
        e.pointer(1, true, true, &page, &[sample(8, 1024)])?;
        oracle.fill_raster(0, 8, 24, half)?;
        let exact = e.drawing.layer_pixels(0);
        assert_eq!(exact, oracle.layer_pixels(0));
        assert!(exact
            .chunks_exact(4)
            .zip(source.chunks_exact(4))
            .enumerate()
            .all(|(i, (a, b))| (i % 64 < 16) == (a != b)));
        e.tool = Tool::FillVisible;
        e.pointer(2, true, true, &page, &[sample(20, 1024)])?;
        oracle.fill_visible(0, 20, 24, half)?;
        assert_eq!(e.drawing.pixels(), oracle.pixels());
        assert_eq!(e.drawing.layer_pixels(0), oracle.layer_pixels(0));
        assert_eq!(e.drawing.undo_len(), oracle.undo_len());
        Ok(())
    }

    #[test]
    fn fill_gap_and_expand_are_shared_undoable_and_kept_across_open() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut s = dir.session();
        let page = s.editor.page(64, 64);
        // The break at row 10 leaks unless a gap of at least 1 px is closed.
        let ink: Vec<_> = (0..64 * 32)
            .flat_map(|i| match (i % 64, i / 64) {
                (20 | 21, y) if y != 10 => [0, 0, 0, 255],
                _ => [0; 4],
            })
            .collect();
        let e = &mut s.editor;
        assert_eq!((e.gap, e.expand), (0, 0));
        e.drawing.add_raster("Ink".into(), ink.clone())?;
        e.new_raster()?;
        let blank = e.drawing.layer_pixels(1);
        let pristine = [&ink, &blank];
        e.brush(0x00ff00, 12.)?;
        for (id, (tool, gap, expand, end)) in [
            (Tool::Fill, 0, 1, 64),
            (Tool::Fill, 1, 0, 20),
            (Tool::Fill, 1, 1, 21),
            (Tool::Fill, 3, 2, 22),
            (Tool::FillVisible, 0, 2, 64),
            (Tool::FillVisible, 1, 0, 20),
            (Tool::FillVisible, 3, 1, 21),
            (Tool::FillVisible, 1, 2, 22),
        ]
        .into_iter()
        .enumerate()
        {
            let layer = usize::from(tool == Tool::FillVisible);
            e.layer(LayerAction::Pick(layer))?;
            e.tool = tool;
            e.set_gap(gap);
            e.set_expand(expand);
            let undo = e.drawing.undo_len();
            e.pointer(id as u32 + 1, true, true, &page, &[sample(8, 1024)])?;
            let filled = green_left_of(end, pristine[layer]);
            assert_eq!(
                e.drawing.layer_pixels(layer),
                filled,
                "{tool:?} {gap} {expand}"
            );
            assert_eq!(&e.drawing.layer_pixels(1 - layer), pristine[1 - layer]);
            assert_eq!(e.drawing.undo_len(), undo + 1);
            e.history(false);
            assert_eq!(&e.drawing.layer_pixels(layer), pristine[layer]);
            e.history(true);
            assert_eq!(e.drawing.layer_pixels(layer), filled);
            e.history(false);
        }
        e.tool = Tool::Paint;
        e.pointer(20, true, false, &page, &[sample(50, 1024)])?;
        assert!(e.in_contact());
        e.set_gap(0);
        e.set_expand(0);
        assert_eq!((e.gap, e.expand), (1, 2));
        e.cancel();
        assert_eq!(e.drawing.layer_pixels(1), blank);
        e.set_gap(3);
        e.set_expand(1);
        let path = dir.0.join("gaps.crow");
        s.save_copy(&path)?;
        s.open(&path)?;
        assert_eq!(
            (s.editor.tolerance, s.editor.gap, s.editor.expand),
            (0, 3, 1)
        );
        Ok(())
    }

    #[test]
    fn dynamic_paint_uses_history_tilt_and_restores_presets() -> Result<(), String> {
        use crate::preferences::{Preferences, Preset};
        use crossdraw_engine::{Calibration, Texture};
        let dir = Sandbox::new();
        let mut s = dir.session();
        let page = s.editor.page(64, 64);
        let settings = Dynamics {
            spacing: 0.375,
            smoothing: 35.,
            calibration: Calibration::Light,
            tilt_boost: 75.,
            texture: Some(Texture::Burlap),
            texture_scale: 150.,
            texture_depth: 95.,
        };
        s.editor.brush(0x845301, 22.)?;
        s.editor.tool = Tool::DynamicPaint(settings);
        s.editor.options.opacity = 0.63;
        s.editor.options.softness = 0.37;
        let saved = Preset::capture("Lino".into(), &s.editor);
        let path = dir.0.join("preferences.json");
        let mut prefs = Preferences::default();
        prefs.presets.push(saved.clone());
        prefs.save(&path)?;
        let loaded = Preferences::load(&path)?;
        assert_eq!(loaded.presets, [saved]);
        let preset = &loaded.presets[0];
        assert!(!preset.available(&s.editor));
        assert!(preset.apply(&mut s.editor).is_err());
        s.editor.new_raster()?;
        preset.apply(&mut s.editor)?;
        assert_eq!(s.editor.tool, Tool::DynamicPaint(settings));
        prefs.presets[0].tool = Tool::DynamicPaint(Dynamics {
            smoothing: 91.,
            ..settings
        });
        assert!(prefs.save(&path).is_err());
        assert_eq!(Preferences::load(&path)?, loaded);

        let stroke = |tilt| {
            [
                sample(54, 384),
                Sample {
                    tilt,
                    ..sample(30, 512)
                },
                Sample {
                    tilt: [24, -32],
                    ..sample(9, 384)
                },
            ]
        };
        let start = s.editor.drawing.layer_pixels(0);
        s.edit(|e| e.pointer(1, true, true, &page, &stroke([0, 0])))?;
        let upright = s.editor.drawing.layer_pixels(0);
        assert_ne!(upright, start);
        assert!(s.editor.drawing.undo());
        let angled = stroke([36, -48]);
        s.edit(|e| e.pointer(2, true, false, &page, &angled))?;
        s.editor.cancel();
        assert_eq!(s.editor.drawing.layer_pixels(0), start);
        s.edit(|e| e.pointer(3, true, true, &page, &angled))?;
        let tilted = s.editor.drawing.layer_pixels(0);
        assert_ne!(tilted, upright);
        let mut expected = Drawing::new(64, 32)?;
        expected.new_raster()?;
        expected.set_brush(0x845301, 22.)?;
        expected.begin_preset(0, [9., 24., 0.375, 24., -32.], s.editor.options, settings)?;
        expected.push_pen(30., 24., 0.5, 36., -48.);
        expected.push_pen(54., 24., 0.375, 0., 0.);
        assert!(expected.end());
        assert_eq!(tilted, expected.layer_pixels(0));
        s.editor.history(false);
        assert_eq!(s.editor.drawing.layer_pixels(0), start);
        s.editor.history(true);
        assert_eq!(s.editor.drawing.layer_pixels(0), tilted);
        let path = dir.0.join("tilt.crow");
        s.save_copy(&path)?;
        let mut copy = Editor::read(&path)?;
        assert_eq!(copy.drawing.layer_pixels(0), tilted);
        preset.apply(&mut copy)?;
        copy.pointer(
            4,
            true,
            true,
            &page,
            &[Sample {
                pen_eraser: true,
                ..sample(30, 1024)
            }],
        )?;
        assert_ne!(copy.drawing.layer_pixels(0), tilted);
        assert_eq!(copy.tool, Tool::DynamicPaint(settings));
        copy.history(false);
        assert_eq!(copy.drawing.layer_pixels(0), tilted);
        Ok(())
    }

    #[test]
    fn mixer_preserves_settings_and_replays_without_pressure() -> Result<(), String> {
        use crate::preferences::{Preferences, Preset};
        let dir = Sandbox::new();
        let mut s = dir.session();
        let page = s.editor.page(64, 64);
        let settings = MixerBrush {
            wet: 37.,
            load: 84.,
            mix: 62.,
            flow: 75.,
            hardness: 0.75,
            spacing: 0.375,
        };
        s.editor.tool = Tool::Mixer(settings);
        s.editor.brush(0x335d01, 16.)?;
        s.editor.options.alpha_lock = true;
        let saved = Preset::capture("Glaze".into(), &s.editor);
        let path = dir.0.join("preferences.json");
        let mut prefs = Preferences::default();
        prefs.presets.push(saved.clone());
        prefs.save(&path)?;
        prefs.presets[0].tool = Tool::Mixer(MixerBrush {
            spacing: 0.,
            ..settings
        });
        assert!(prefs.save(&path).is_err());
        let loaded = Preferences::load(&path)?;
        assert_eq!(loaded.presets, [saved]);
        let preset = &loaded.presets[0];
        assert!(preset.apply(&mut s.editor).is_err());
        let source: Vec<u8> = (0..64 * 32)
            .flat_map(|i| {
                if i % 64 < 35 {
                    [180, 0, 33, 144]
                } else {
                    [0, 0, 0, 0]
                }
            })
            .collect();
        s.editor.drawing.add_raster("Red".into(), source.clone())?;
        s.editor.tool = Tool::Paint;
        s.editor.brush(0xa01100, 8.)?;
        s.editor.options.alpha_lock = false;
        s.editor.options.opacity = 0.3;
        preset.apply(&mut s.editor)?;
        assert_eq!(s.editor.tool, Tool::Mixer(settings));
        assert_eq!(s.editor.drawing.brush(), (0x335d01, 16.));
        assert_eq!(s.editor.options.opacity, 0.3);
        assert!(s.editor.options.alpha_lock);
        let stroke = |pressure| {
            [
                sample(48, pressure),
                sample(22, pressure),
                sample(12, pressure),
            ]
        };
        s.edit(|e| e.pointer(1, true, false, &page, &stroke(128)))?;
        s.editor.cancel();
        assert_eq!(s.editor.drawing.layer_pixels(0), source);
        s.edit(|e| e.pointer(2, true, true, &page, &stroke(128)))?;
        let mixed = s.editor.drawing.layer_pixels(0);
        assert_ne!(source, mixed);
        assert!(source
            .chunks_exact(4)
            .zip(mixed.chunks_exact(4))
            .all(|(a, b)| a[3] == b[3]));
        s.editor.history(false);
        assert_eq!(s.editor.drawing.layer_pixels(0), source);
        s.editor.history(true);
        assert_eq!(s.editor.drawing.layer_pixels(0), mixed);
        s.editor.history(false);
        s.edit(|e| e.pointer(3, true, true, &page, &stroke(1024)))?;
        assert_eq!(s.editor.drawing.layer_pixels(0), mixed);
        let path = dir.0.join("mixed.crow");
        s.save_copy(&path)?;
        let mut copy = Editor::read(&path)?;
        assert_eq!(copy.drawing.layer_pixels(0), mixed);
        preset.apply(&mut copy)?;
        copy.options.alpha_lock = false;
        copy.pointer(
            4,
            true,
            true,
            &page,
            &[Sample {
                pen_eraser: true,
                ..sample(22, 1024)
            }],
        )?;
        assert_ne!(copy.drawing.layer_pixels(0), mixed);
        assert_eq!(copy.tool, Tool::Mixer(settings));
        copy.history(false);
        assert_eq!(copy.drawing.layer_pixels(0), mixed);
        Ok(())
    }

    #[test]
    fn web_smudge_picks_up_once_and_ignores_pressure() -> Result<(), String> {
        use crate::preferences::Preset;
        let dir = Sandbox::new();
        let mut s = dir.session();
        let e = &mut s.editor;
        e.tool = Tool::WebSmudge;
        e.brush(0x00ff00, 16.)?;
        e.options = PaintOptions {
            opacity: 0.75,
            softness: 0.5,
            alpha_lock: true,
            erase: false,
        };
        let preset = Preset::capture("Blur edge".into(), e);
        assert!(preset.apply(e).is_err());
        let source: Vec<_> = (0..64 * 32)
            .flat_map(|i| match i % 64 {
                0..=26 => [255, 0, 0, 255],
                27..=40 => [0, 0, 255, 96],
                _ => [0; 4],
            })
            .collect();
        e.drawing.add_raster("Edge".into(), source.clone())?;
        let page = e.page(64, 64);
        e.layer(LayerAction::Toggle)?;
        assert!(!preset.available(e));
        assert!(e.pointer(1, true, true, &page, &[sample(15, 200)]).is_err());
        assert!(!e.in_contact());
        e.layer(LayerAction::Toggle)?;
        e.save_copy(&dir.0.join("original.crow"))?;

        let stroke = |pressure| {
            [
                sample(48, pressure),
                sample(34, pressure),
                sample(15, pressure),
            ]
        };
        let revision = e.drawing.revision();
        e.pointer(2, true, true, &page, &[sample(15, 512)])?;
        assert_eq!(e.drawing.revision(), revision);
        assert!(!e.dirty);
        e.pointer(3, true, false, &page, &stroke(128))?;
        assert_ne!(e.drawing.layer_pixels(0), source);
        e.cancel();
        assert_eq!(e.drawing.layer_pixels(0), source);
        assert!(!e.dirty);

        let before = e.drawing.undo_len();
        e.pointer(4, true, true, &page, &stroke(128))?;
        let pixels = e.drawing.layer_pixels(0);
        assert_eq!(e.drawing.undo_len(), before + 1);
        assert!(pixels.chunks_exact(4).any(|p| p[0] > 0 && p[2] > 0));
        for (a, b) in pixels.chunks_exact(4).zip(source.chunks_exact(4)) {
            assert_eq!(a[3], b[3]);
            assert_eq!(a[1], 0);
            if b[3] == 0 {
                assert_eq!(a, b);
            }
        }
        e.history(false);
        assert_eq!(e.drawing.layer_pixels(0), source);
        e.history(true);
        assert_eq!(e.drawing.layer_pixels(0), pixels);
        e.history(false);
        e.pointer(5, true, true, &page, &stroke(1024))?;
        assert_eq!(e.drawing.layer_pixels(0), pixels);
        e.history(false);
        e.options.alpha_lock = false;
        e.pointer(6, true, true, &page, &stroke(128))?;
        assert!(e
            .drawing
            .layer_pixels(0)
            .chunks_exact(4)
            .enumerate()
            .any(|(i, p)| i % 64 > 40 && p[3] > 0));
        e.history(false);
        e.pointer(
            7,
            true,
            true,
            &page,
            &[Sample {
                pen_eraser: true,
                ..sample(15, 1024)
            }],
        )?;
        assert!(e
            .drawing
            .layer_pixels(0)
            .chunks_exact(4)
            .enumerate()
            .any(|(i, p)| i % 64 <= 26 && p[3] < 255));
        assert_eq!(e.tool, Tool::WebSmudge);
        e.history(false);
        assert_eq!(e.drawing.layer_pixels(0), source);
        Ok(())
    }

    #[test]
    fn smudge_preserves_locked_alpha_and_recovers_as_one_gesture() -> Result<(), String> {
        use crate::preferences::Preset;
        let dir = Sandbox::new();
        let mut s = dir.session();
        let page = s.editor.page(64, 64);
        let original: Vec<_> = (0..64 * 32)
            .flat_map(|i| {
                if i % 64 < 30 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 160]
                }
            })
            .collect();
        s.editor.tool = Tool::Smudge;
        s.editor.brush(0x00ff00, 14.)?;
        s.editor.options = PaintOptions {
            alpha_lock: true,
            opacity: 0.65,
            softness: 0.25,
            erase: false,
        };
        let preset = Preset::capture("Blend".into(), &s.editor);
        assert!(!preset.available(&s.editor));
        s.editor
            .drawing
            .add_raster("Bands".into(), original.clone())?;
        assert!(preset.available(&s.editor));
        s.editor.layer(LayerAction::Toggle)?;
        assert!(!preset.available(&s.editor));
        assert!(s
            .editor
            .pointer(3, true, true, &page, &[sample(24, 1024)])
            .is_err());
        assert!(!s.editor.in_contact());
        s.editor.layer(LayerAction::Toggle)?;
        s.save_copy(&dir.0.join("original.crow"))?;
        let input = [
            sample(42, 780),
            sample(35, 1024),
            sample(30, 900),
            sample(24, 960),
        ];
        s.edit(|e| e.pointer(3, true, false, &page, &input))?;
        assert_ne!(s.editor.drawing.layer_pixels(0), original);
        s.edit(|e| {
            e.pointer(
                3,
                false,
                true,
                &page,
                &[Sample {
                    canceled: true,
                    ..sample(44, 900)
                }],
            )
        })?;
        assert_eq!(s.editor.drawing.layer_pixels(0), original);
        assert!(!s.editor.dirty);
        assert!(s.recovery.restore()?.is_none());
        s.edit(|e| e.pointer(4, true, true, &page, &input))?;
        let mixed = s.editor.drawing.layer_pixels(0);
        assert_ne!(mixed, original);
        assert!(mixed.chunks_exact(4).any(|p| p[0] > 0 && p[2] > 0));
        for (a, b) in mixed.chunks_exact(4).zip(original.chunks_exact(4)) {
            assert_eq!(a[3], b[3]);
            assert_eq!(a[1], 0);
        }
        assert!(s.editor.dirty);
        drop(s);
        let (mut s, _) = Session::launch(&dir.0, std::iter::empty())?;
        assert_eq!(s.editor.drawing.layer_pixels(0), mixed);
        for (redo, pixels) in [(false, &original), (true, &mixed)] {
            s.edit(|e| {
                e.history(redo);
                Ok(())
            })?;
            assert_eq!(&s.editor.drawing.layer_pixels(0), pixels);
        }
        let path = dir.0.join("mixed.crow");
        s.save_copy(&path)?;
        let mut reopened = Editor::read(&path)?;
        assert_eq!(reopened.drawing.layer_pixels(0), mixed);
        preset.apply(&mut reopened)?;
        reopened.options.alpha_lock = false;
        reopened.pointer(
            5,
            true,
            true,
            &page,
            &[Sample {
                pen_eraser: true,
                ..sample(24, 1024)
            }],
        )?;
        assert_eq!(reopened.tool, Tool::Smudge);
        let erased = reopened.drawing.layer_pixels(0);
        assert!(erased
            .chunks_exact(4)
            .zip(mixed.chunks_exact(4))
            .any(|(a, b)| a[3] < b[3]));
        reopened.history(false);
        assert_eq!(reopened.drawing.layer_pixels(0), mixed);
        Ok(())
    }

    #[test]
    fn raster_contact_cancellation_fill_styling_and_recovery() {
        let dir = Sandbox::new();
        let mut s = dir.session();
        s.edit(Editor::new_raster).unwrap();
        let page = s.editor.page(64, 64);
        assert_eq!(s.editor.paint_target(), Some(0));
        assert_eq!(s.editor.tool, Tool::Paint);
        let clear = s.editor.drawing.layer_pixels(0);
        s.edit(|e| e.pointer(2, true, false, &page, &[sample(25, 1024)]))
            .unwrap();
        assert_ne!(s.editor.drawing.layer_pixels(0), clear);
        s.editor.cancel();
        assert_eq!(s.editor.drawing.layer_pixels(0), clear);
        s.edit(|e| e.pointer(2, true, true, &page, &[sample(25, 1024)]))
            .unwrap();
        let ink = s.editor.drawing.layer_pixels(0);
        s.edit(|e| {
            e.pointer(
                2,
                true,
                true,
                &page,
                &[Sample {
                    pen_eraser: true,
                    ..sample(25, 1024)
                }],
            )
        })
        .unwrap();
        assert_ne!(s.editor.drawing.layer_pixels(0), ink);
        assert_eq!(s.editor.tool, Tool::Paint);
        s.editor.history(false);
        assert_eq!(s.editor.drawing.layer_pixels(0), ink);
        s.editor.tool = Tool::Fill;
        s.editor.brush(0xff2244, 12.).unwrap();
        s.edit(|e| e.pointer(4, true, false, &page, &[sample(3, 800)]))
            .unwrap();
        assert!(!s.editor.in_contact());
        assert_eq!(&s.editor.drawing.layer_pixels(0)[..4], &[255, 34, 68, 255]);
        s.edit(|e| e.style(-10, Some(Blend::Multiply))).unwrap();
        assert_eq!(s.editor.drawing.layer_opacity(0), Some(0.9));
        assert_eq!(s.editor.drawing.layer_blend(0), Some(Blend::Multiply));
        assert!(s
            .editor
            .drawing
            .matches_project(&s.recovery.restore().unwrap().unwrap()));
        s.editor.history(false);
        assert_eq!(s.editor.drawing.layer_blend(0), Some(Blend::Normal));
        s.editor.history(false);
        assert_eq!(s.editor.drawing.layer_pixels(0), ink);
        s.editor.tool = Tool::PixelEraser;
        s.editor.layer(LayerAction::Toggle).unwrap();
        assert!(s
            .editor
            .pointer(5, true, false, &page, &[sample(25, 900)])
            .is_err());
        assert!(!s.editor.in_contact());
        assert_eq!(s.editor.drawing.layer_pixels(0), ink);
    }

    #[test]
    fn panel_copy_retains_nested_edits_and_redo_then_reopens_in_lettering() -> Result<(), String> {
        let dir = Sandbox::new();
        let original = include_bytes!("../../fixtures/masks.crow");
        let mut copy = crossdraw_engine::LayerVisibility::open(original)?;
        let layers = copy.layers();
        let selected = &layers[1];
        assert_eq!(selected.path.len(), 2);
        let (board, path) = (&selected.board_id, &selected.path);
        copy.set_blend_mode(board, path, Blend::Screen)?;
        copy.set_opacity(board, path, 0.375)?;
        copy.set_visible(board, path, false)?;
        assert!(copy.undo());
        let before = copy.save()?;
        let output = dir.0.join("Panel.crow");
        let data = copy.panel_copy(board)?;
        Editor::project_copy(&output, "comic panel", &data)?;
        assert!(Editor::project_copy(&output, "comic panel", &data).is_err());
        assert_eq!(copy.save()?, before);
        assert!(copy.redo());
        assert!(!copy.visible(board, path)?);
        assert!(copy.undo() && copy.undo() && copy.undo());
        assert_eq!(copy.save()?, original);
        let saved = Editor::read_input(&output)?;
        assert_eq!(saved, data);
        let cold = crossdraw_engine::LayerVisibility::open(&saved)?;
        assert_eq!(cold.blend_mode(board, path)?, Some(Blend::Screen));
        assert_eq!(cold.opacity(board, path)?, Some(0.375));
        assert!(cold.visible(board, path)?);
        let text = crossdraw_engine::list_text_layers(&saved)?;
        assert_eq!(text.len(), 1);
        assert_eq!(&text[0].board_id, board);
        assert!(text[0].text.is_empty());
        let caption = dir.0.join("Lettered.crow");
        Editor::lettering_copy(&caption, &saved, &text[0], "¡Marea alta!")?;
        let reopen = Editor::read_input(&caption)?;
        assert_eq!(
            crossdraw_engine::list_text_layers(&reopen)?[0].text,
            "¡Marea alta!"
        );
        assert_eq!(Editor::read_input(&output)?, saved);
        Ok(())
    }

    #[test]
    fn layer_copy_is_exclusive_and_reopens_with_nested_opacity_and_blend() -> Result<(), String> {
        let dir = Sandbox::new();
        let source = include_bytes!("../../fixtures/masks.crow");
        let mut copy = crossdraw_engine::LayerVisibility::open(source)?;
        let layers = copy.layers();
        let target = &layers[1];
        assert_eq!(target.path.len(), 2);
        copy.set_visible(&target.board_id, &target.path, false)?;
        copy.set_opacity(&target.board_id, &target.path, 0.375)?;
        assert_eq!(
            copy.blend_mode(&target.board_id, &target.path)?,
            Some(Blend::Normal)
        );
        assert!(copy.set_blend_mode(&target.board_id, &target.path, Blend::Multiply)?);
        let path = dir.0.join("Étude 層.crow");
        Editor::visibility_copy(&path, &copy)?;
        let data = std::fs::read(&path).unwrap();
        let cold = crossdraw_engine::LayerVisibility::open(&data)?;
        assert!(!cold.visible(&target.board_id, &target.path)?);
        assert_eq!(cold.opacity(&target.board_id, &target.path)?, Some(0.375));
        assert_eq!(
            cold.blend_mode(&target.board_id, &target.path)?,
            Some(Blend::Multiply)
        );
        assert!(copy.undo() && copy.undo() && copy.undo());
        assert_eq!(copy.save()?, source);
        for name in ["Étude 層.crow", "original.png", "name:stream.crow"] {
            assert!(Editor::visibility_copy(&dir.0.join(name), &copy).is_err());
        }
        assert_eq!(std::fs::read(&path).unwrap(), data);
        Ok(())
    }

    #[test]
    fn mask_copy_only_changes_the_chosen_visibility_flag() -> Result<(), String> {
        let dir = Sandbox::new();
        let original = include_bytes!("../../fixtures/masks.crow");
        let input = dir.0.join("source.crow");
        std::fs::write(&input, original).unwrap();
        let source = Editor::read_input(&input)?;
        let layers = crossdraw_engine::list_mask_layers(&source)?;
        assert_eq!(layers.len(), 2);
        for (index, target) in layers.iter().enumerate() {
            let mut mask = MaskCopy::open(&source, &target.board_id, &target.layer_id)?;
            assert!(mask.set_enabled(!target.enabled));
            assert!(mask.undo());
            assert_eq!(mask.save()?, source);
            assert!(mask.redo());
            let path = dir.0.join(format!("Masqué {index}.CROW"));
            assert!(Editor::mask_copy(&input, &mask).is_err());
            Editor::mask_copy(&path, &mask)?;
            assert!(mask.undo());
            assert!(Editor::mask_copy(&path, &mask).is_err());
            let copied = Editor::read_input(&path)?;
            let mut expected = layers.clone();
            expected[index].enabled = !target.enabled;
            assert_eq!(crossdraw_engine::list_mask_layers(&copied)?, expected);
            assert_eq!(copied.len(), source.len());
            assert_eq!(
                copied.iter().zip(&source).filter(|(a, b)| a != b).count(),
                1
            );
        }
        assert_eq!(Editor::read_input(&input)?, source);
        Ok(())
    }

    #[test]
    fn mask_copy_rejects_wrong_extensions_and_streams() -> Result<(), String> {
        let dir = Sandbox::new();
        let source = include_bytes!("../../fixtures/masks.crow");
        let mask = MaskCopy::open(source, "cover", "panel")?;
        for name in ["copy", "copy.png", "copy.crow:extra.crow"] {
            let path = dir.0.join(name);
            assert!(Editor::mask_copy(&path, &mask).is_err());
            assert!(!path.exists());
        }
        Ok(())
    }

    #[test]
    fn lettering_copy_keeps_the_open_drawing_and_draft() -> Result<(), String> {
        let dir = Sandbox::new();
        let mut session = dir.session();
        session.edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(20, 700)]))?;
        let current = session.editor.drawing.revision();
        let draft = session.recovery.restore()?.unwrap();
        let stored = || {
            ["draft-a", "draft-b"].map(|name| {
                let path = dir.0.join(name);
                path.exists().then(|| std::fs::read(path).unwrap())
            })
        };
        let files = stored();
        assert!(files.iter().any(Option::is_some));
        let original = include_bytes!("../../fixtures/lettering.crow");
        let input = dir.0.join("source.crow");
        std::fs::write(&input, original).unwrap();
        let source = Editor::read_input(&input)?;
        let layers = crossdraw_engine::list_text_layers(&source)?;
        let layer = &layers[0];
        let text = "e\u{301} 👩‍🎨\r\n絵\rשָׁלוֹם\t!";
        let text_utf16 = text.encode_utf16().collect::<Vec<_>>();
        let text = &Editor::lettering_input(&text_utf16)?;
        let copy = dir.0.join("Étude.CROW");
        assert!(Editor::lettering_copy(&input, &source, layer, text).is_err());
        Editor::lettering_copy(&copy, &source, layer, text)?;
        assert!(Editor::lettering_copy(&copy, &source, layer, "other").is_err());
        let reopened = Editor::read_input(&copy)?;
        let editor = Lettering::open(&reopened, &layer.board_id, &layer.layer_id)?;
        assert_eq!(editor.text(), "e\u{301} 👩‍🎨\n絵\nשָׁלוֹם\t!");
        assert_eq!(Editor::read_input(&input)?, original);
        assert_eq!(session.editor.drawing.revision(), current);
        assert!(session.editor.dirty);
        assert!(session.editor.drawing.matches_project(&draft));
        assert!(session.recovery.restore()?.unwrap().matches_project(&draft));
        assert_eq!(stored(), files);
        Ok(())
    }

    #[test]
    fn lettering_rejects_unpaired_surrogates() {
        for units in [&[0xd800][..], &[0xdc00], &[0xd800, 65, 0xdc00]] {
            assert!(Editor::lettering_input(units).is_err());
        }
    }

    #[test]
    fn lettering_copy_never_publishes_invalid_or_truncated_text() -> Result<(), String> {
        let dir = Sandbox::new();
        let source = include_bytes!("../../fixtures/lettering.crow");
        let layers = crossdraw_engine::list_text_layers(source)?;
        let layer = &layers[0];
        for name in ["bad.png", "source.crow:stream.crow"] {
            assert!(Editor::lettering_copy(&dir.0.join(name), source, layer, "x").is_err());
        }
        let copy = dir.0.join("copy.crow");
        let limit = "星".repeat(21845) + "!";
        for text in ["bad\0value", &(limit.clone() + "!")] {
            assert!(Editor::lettering_copy(&copy, source, layer, text).is_err());
            assert!(!copy.exists());
        }
        assert!(Editor::lettering_copy(&copy, &source[..source.len() - 1], layer, "x").is_err());
        assert!(!copy.exists());
        Editor::lettering_copy(&copy, source, layer, &limit)?;
        assert_eq!(
            crossdraw_engine::list_text_layers(&Editor::read_input(&copy)?)?[0].text,
            limit
        );
        Ok(())
    }

    #[test]
    fn export_copies_leave_source_and_recovery_intact() {
        let dir = Sandbox::new();
        let mut session = dir.session();
        session
            .edit(|e| e.pointer(1, true, true, &e.page(64, 64), &[sample(20, 700)]))
            .unwrap();
        for (format, name, magic) in [
            (Format::TransparentPng, "alpha.png", &b"\x89PNG"[..]),
            (Format::Jpeg, "paper.jpg", b"\xff\xd8\xff"),
            (Format::Webp, "alpha.webp", b"RIFF"),
            (Format::Gif, "paper.gif", b"GIF8"),
            (Format::Tiff, "alpha.tiff", b"II*\0"),
            (Format::Pdf, "art.pdf", b"%PDF-"),
            (Format::Psd, "art.psd", b"8BPS"),
        ] {
            let path = dir.0.join(name);
            session.editor.write(&path, format).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.starts_with(magic), "{name}");
            assert!(session.editor.write(&path, format).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        let original = &session.editor.drawing;
        assert!(session.editor.dirty);
        assert!(!original.is_raster(0));
        assert!(original.matches_project(&session.recovery.restore().unwrap().unwrap()));
        let psd = dir.0.join("art.psd");
        let before = std::fs::read(&psd).unwrap();
        let expected = original.layer_pixels(0);
        session.open(&psd).unwrap();
        assert!(session.editor.drawing.is_raster(0));
        assert_eq!(session.editor.drawing.layer_pixels(0), expected);
        session.edit(|e| e.layer(LayerAction::Toggle)).unwrap();
        let project = dir.0.join("converted.crow");
        session.save_copy(&project).unwrap();
        let cold = Editor::read(&project).unwrap();
        assert_eq!(cold.drawing.layer_visible(0), Some(false));
        assert_eq!(cold.drawing.layer_pixels(0), expected);
        assert_eq!(std::fs::read(psd).unwrap(), before);
    }

    #[test]
    fn verification_rejects_missing_hidden_layer_even_with_identical_pixels() {
        let dir = Sandbox::new();
        let mut e = editor();
        let blank = e.drawing.encode().unwrap();
        let path = dir.0.join("missing-layer.crow");
        std::fs::write(&path, &blank).unwrap();
        let mut file = File::open(&path).unwrap();
        e.pointer(1, true, true, &e.page(64, 64), &[sample(5, 600)])
            .unwrap();
        e.layer(LayerAction::Toggle).unwrap();
        let original = Drawing::decode(&blank).unwrap();
        assert_eq!(e.drawing.pixels(), original.pixels());
        assert_eq!(
            e.verify_copy(&mut file, &blank, Format::Project)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn verification_rejects_changed_bytes_and_wrong_document() {
        let mut e = editor();
        let original = e.drawing.encode().unwrap();
        let path = std::env::temp_dir().join(format!(
            "crossdraw-{}-verification.crow",
            std::process::id()
        ));
        let mut file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(&original).unwrap();
        e.verify_copy(&mut file, &original, Format::Project)
            .unwrap();
        e.pointer(1, true, true, &e.page(64, 64), &[sample(5, 600)])
            .unwrap();
        assert!(e
            .verify_copy(&mut file, &original, Format::Project)
            .is_err());
        e.history(false);
        file.write_all(b"x").unwrap();
        assert!(e
            .verify_copy(&mut file, &original, Format::Project)
            .is_err());
        file.set_len(original.len() as u64 - 1).unwrap();
        assert!(e
            .verify_copy(&mut file, &original, Format::Project)
            .is_err());
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn locked_original_stays_intact() {
        let dir = Sandbox::new();
        let mut session = dir.session();
        let path =
            std::env::temp_dir().join(format!("crossdraw-{}-locked.crow", std::process::id()));
        session.save_copy(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut options = File::options();
        options.read(true).write(true);
        #[cfg(windows)]
        options.share_mode(0);
        let lock = options.open(&path).unwrap();
        #[cfg(unix)]
        lock.lock().unwrap();
        session
            .editor
            .pointer(
                1,
                true,
                true,
                &session.editor.page(64, 64),
                &[sample(25, 512)],
            )
            .unwrap();
        #[cfg(windows)]
        assert!(session.open(&path).is_err());
        assert!(session.save_copy(&path).is_err());
        assert!(session.editor.dirty);
        drop(lock);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn save_copy_reopens_without_replacing_original() {
        let dir = Sandbox::new();
        let mut session = dir.session();
        let path = std::env::temp_dir().join(format!("crossdraw-{}-copy.crow", std::process::id()));
        session
            .editor
            .pointer(
                1,
                true,
                true,
                &session.editor.page(128, 128),
                &[Sample {
                    pressure: None,
                    ..sample(40, 0)
                }],
            )
            .unwrap();
        session.save_copy(&path).unwrap();
        assert!(!session.editor.dirty);
        let expected = session.editor.drawing.pixels().to_vec();
        session.editor.history(false);
        assert!(session.save_copy(&path).is_err());
        assert!(session.editor.dirty);
        session.open(&path).unwrap();
        assert_eq!(session.editor.drawing.pixels(), expected);
        std::fs::remove_file(path).unwrap();
    }
}
