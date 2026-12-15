//! The same document, input and preview pixels back each native host.
mod boolean;
pub use boolean::{BooleanOp, VectorBoolean};
mod checked;
#[cfg(feature = "color")]
pub mod color;
mod construct;
mod crow;
mod dynamics;
pub use dynamics::{Calibration, Dynamics, Texture};
mod effects;
pub use effects::Adjustment;
use effects::Effect;
mod export;
mod handles;
pub use handles::{
    list_cubic_segments, CubicHandles, CubicSegmentInfo, Handle, SnapOptions, Snapped,
};
#[cfg(feature = "illustration")]
pub mod illustration;
mod images;
mod layers;
mod lettering;
pub use lettering::{list_text_layers, Lettering, TextLayerInfo};
mod mask_edit;
pub use mask_edit::{list_mask_layers, MaskCopy, MaskLayerInfo};
mod migrate;
pub use migrate::upgrade_project;
mod panel;
pub use panel::comic_panel;
mod pages;
pub use pages::Pages;
mod mixer_brush;
pub use mixer_brush::MixerBrush;
mod paint;
mod psd;
pub use paint::{FloodOptions, PaintOptions};
mod reconcile;
pub use reconcile::{reconcile, Reconciliation};
mod recovery;
mod selection;
mod smart;
pub use smart::{
    linked_assets, linked_png_rgba, list_linked_pngs, list_smart_objects, refresh_linked_png,
    SmartObjectInfo, SmartPng,
};
mod symbol;
mod tile_source;
mod timeline;
mod transform;
mod visibility;
pub use recovery::Recovery;
pub use selection::SelectionTransform;
pub use symbol::{list_symbol_fills, SymbolFill, SymbolFillInfo};
pub use timeline::Timeline;
pub use visibility::{list_visibility_layers, LayerVisibility, VisibilityLayerInfo};

use serde::{Deserialize, Serialize};

use std::collections::{BTreeMap, VecDeque};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Brush {
    rgb: u32,
    diameter: f32,
}

impl Brush {
    fn validate(self) -> Result<(), String> {
        if self.rgb > 0xffffff || !(1.0..=64.0).contains(&self.diameter) {
            return Err("Choose a 24-bit RGB color and diameter from 1 to 64 pixels".into());
        }
        Ok(())
    }

    fn padding(self) -> f32 {
        self.diameter * 0.5 + 2.
    }
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Point {
    x: f32,
    y: f32,
    width: f32,
}

impl Point {
    fn distance(self, other: Self) -> f64 {
        let dx = f64::from(self.x) - f64::from(other.x);
        let dy = f64::from(self.y) - f64::from(other.y);
        (dx * dx + dy * dy).sqrt()
    }
}

const DEFAULT_BRUSH: Brush = Brush {
    rgb: 0x1b273d,
    diameter: 12.,
};
const MAX_RASTER: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Darken,
    Lighten,
}

fn opaque() -> f32 {
    1.
}
fn default_title() -> String {
    "Native ink".into()
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Stroke {
    brush: Brush,
    id: String,
    path_id: String,
    name: String,
    points: Vec<Point>,
    length: f64,
    // Drafts written before the Layers panel only contained visible ink.
    #[serde(default)]
    hidden: bool,
    #[serde(default, with = "serde_bytes")]
    raster: Option<Vec<u8>>,
    #[serde(default = "opaque")]
    opacity: f32,
    #[serde(default)]
    blend: Blend,
    #[serde(default)]
    effects: Vec<Effect>,
    // Older drawings accumulate alpha at every sample. Retain those edges per
    // stroke, even when a new line is added to an existing board or cel.
    #[serde(default)]
    single_coverage: bool,
}

// Each stack holds the inverse operation. Replacement edits retain the previous contents.
#[derive(Serialize, Deserialize)]
enum Edit {
    Remove(Vec<usize>),
    Restore(Vec<(usize, Stroke)>),
    Toggle(usize),
    Rename(usize, String),
    Animation(Option<Box<Timeline>>),
    Move(usize, usize),
    Style(usize, f32, Blend),
    Effects(usize, Vec<Effect>),
    Replace(usize, Box<Stroke>),
    Pixels(usize, usize, usize, #[serde(with = "serde_bytes")] Vec<u8>),
    // A timeline change that also restores the inactive cels it removed.
    // Appended so earlier drafts keep their variant positions.
    Cels(Option<Box<Timeline>>, Vec<(String, Vec<Stroke>)>),
}

impl Edit {
    // A vertical line must not retain every unmodified pixel between its endpoints.
    fn pixels(index: usize, width: u32, source: &[u8], other: &[u8]) -> Self {
        let stride = width as usize * 4;
        let (mut left, mut top, mut right, mut bottom) = (stride, source.len() / stride, 0, 0);
        for (y, (a, b)) in source
            .chunks_exact(stride)
            .zip(other.chunks_exact(stride))
            .enumerate()
        {
            if a == b {
                continue;
            }
            top = top.min(y);
            bottom = y + 1;
            if left > 0 {
                left = left.min(a.iter().zip(b).position(|(a, b)| a != b).unwrap() & !3);
            }
            if right < stride {
                right = right.max((a.iter().zip(b).rposition(|(a, b)| a != b).unwrap() + 4) & !3);
            }
        }
        let span = right - left;
        let mut patch = Vec::with_capacity(span * (bottom - top));
        for row in source[top * stride..bottom * stride].chunks_exact(stride) {
            patch.extend_from_slice(&row[left..right]);
        }
        Self::Pixels(index, top * stride + left, span, patch)
    }

    fn apply(self, drawing: &mut Drawing) -> Self {
        let strokes = &mut drawing.strokes;
        let width = drawing.width;
        match self {
            Self::Pixels(index, start, span, mut patch) => {
                let rgba = strokes[index].raster.as_mut().unwrap();
                for (i, row) in patch.chunks_exact_mut(span).enumerate() {
                    let offset = start + i * width as usize * 4;
                    rgba[offset..offset + span].swap_with_slice(row);
                }
                Self::Pixels(index, start, span, patch)
            }
            Self::Animation(value) => drawing.retime(value, Vec::new()),
            Self::Cels(value, cels) => drawing.retime(value, cels),
            Self::Effects(index, effects) => Self::Effects(
                index,
                std::mem::replace(&mut strokes[index].effects, effects),
            ),
            Self::Style(index, opacity, blend) => {
                let s = &mut strokes[index];
                let inverse = Self::Style(index, s.opacity, s.blend);
                s.opacity = opacity;
                s.blend = blend;
                inverse
            }
            Self::Replace(index, mut stroke) => {
                std::mem::swap(&mut strokes[index], &mut *stroke);
                Self::Replace(index, stroke)
            }
            Self::Rename(index, name) => {
                Self::Rename(index, std::mem::replace(&mut strokes[index].name, name))
            }
            Self::Toggle(index) => {
                strokes[index].hidden = !strokes[index].hidden;
                Self::Toggle(index)
            }
            Self::Move(from, to) => {
                let stroke = strokes.remove(from);
                strokes.insert(to, stroke);
                Self::Move(to, from)
            }
            Self::Remove(indices) => Self::Restore(
                indices
                    .into_iter()
                    .rev()
                    .map(|i| (i, strokes.remove(i)))
                    .collect(),
            ),
            Self::Restore(paths) => Self::Remove(
                paths
                    .into_iter()
                    .rev()
                    .map(|(i, stroke)| {
                        strokes.insert(i, stroke);
                        i
                    })
                    .collect(),
            ),
        }
    }

    // Canvas area this edit or its inverse changes; None needs a full replay. Every
    // Remove pairs with a Restore holding the same layers, so the Restore side suffices.
    fn damage(&self, width: u32) -> Option<[usize; 4]> {
        let none = [usize::MAX, usize::MAX, 0, 0];
        match self {
            Self::Rename(..) | Self::Remove(_) => Some(none),
            Self::Pixels(_, start, span, patch) => {
                let stride = width as usize * 4;
                let (left, top) = (start % stride / 4, start / stride);
                Some([
                    left,
                    top,
                    left + span / 4,
                    top + patch.len().checked_div(*span)?,
                ])
            }
            Self::Restore(paths) => paths.iter().try_fold(none, |[l, t, r, b], (_, s)| {
                let [sl, st, sr, sb] = s.raster.is_none().then(|| s.bounds())?;
                Some([l.min(sl), t.min(st), r.max(sr), b.max(sb)])
            }),
            _ => None,
        }
    }

    fn raster_bytes(&self) -> usize {
        match self {
            Self::Pixels(_, _, _, patch) => patch.len(),
            Self::Replace(_, s) => s.raster_bytes(),
            Self::Restore(paths) => paths.iter().map(|(_, s)| s.raster_bytes()).sum(),
            Self::Cels(_, cels) => cels
                .iter()
                .flat_map(|(_, layers)| layers)
                .map(|s| s.raster_bytes())
                .sum(),
            _ => 0,
        }
    }
    fn timeline_bytes(&self) -> usize {
        match self {
            Self::Animation(Some(t)) => t.budget(),
            // Cel IDs are bounded text. Their layers count toward the point budget.
            Self::Cels(t, cels) => t.as_ref().map_or(0, |t| t.budget()) + cels.len() * 144,
            _ => 0,
        }
    }

    fn points(&self) -> usize {
        match self {
            Self::Remove(_)
            | Self::Toggle(_)
            | Self::Move(..)
            | Self::Rename(..)
            | Self::Effects(..)
            | Self::Style(..)
            | Self::Pixels(..)
            | Self::Animation(_) => 0,
            Self::Replace(_, s) => s.points.len(),
            Self::Restore(paths) => paths.iter().map(|(_, s)| s.points.len()).sum(),
            Self::Cels(_, cels) => cels
                .iter()
                .flat_map(|(_, layers)| layers)
                .map(|s| s.points.len())
                .sum(),
        }
    }
}

// Keep original RGB and accumulated layer coverage only in tiles touched by live ink.
const SIDE: usize = 64;
type PreviewTile = Box<[[u8; 4]]>;

enum RasterTip {
    Paint(Vec<u8>),
    Preset(Vec<u8>, dynamics::Stamps),
    Smudge(paint::Smudge),
    Mixer(mixer_brush::Reservoir),
}

enum Gesture {
    Ink {
        backdrop: Vec<Option<PreviewTile>>,
        stroke: Stroke,
        remaining: usize,
        travel: f64,
        // Pen stabilization percentage, 0 to MAX_SMOOTHING. Zero keeps raw samples.
        smoothing: u8,
        // The latest raw sample. Filtered points lag behind it until pen up.
        tip: Option<Point>,
        width_changed: bool,
    },
    Erase {
        last: Point,
        hits: Vec<bool>,
    },
    Raster {
        index: usize,
        original: Box<Stroke>,
        tip: RasterTip,
        last: Option<Point>,
        options: PaintOptions,
        brush: Brush,
    },
    Rejected,
}

const MAX_POINTS: usize = 32768;
const MAX_STROKES: usize = 1024;
const MAX_TRAVEL: f64 = 500_000.;
const MAX_SMOOTHING: u8 = 90;

// The web pencil's penStabilization filter: each sample moves toward the previous
// kept point by `level` percent. Pressure stays with the raw sample.
fn stabilize(raw: Point, prev: Point, level: u8) -> Point {
    let s = f64::from(level) / 100.;
    let lerp = |r: f32, p: f32| (f64::from(r) + (f64::from(p) - f64::from(r)) * s) as f32;
    Point {
        x: lerp(raw.x, prev.x),
        y: lerp(raw.y, prev.y),
        width: raw.width,
    }
}

#[derive(Serialize, Deserialize)]
pub struct Drawing {
    id: String,
    board: String,
    created: String,
    width: u32,
    height: u32,
    brush: Brush,
    #[serde(skip)]
    pixels: Vec<u8>,
    strokes: Vec<Stroke>,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    revision: u64,
    #[serde(skip)]
    pending: Option<Gesture>,
    #[serde(default = "default_title")]
    title: String,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    dpi: Option<f64>,
    #[serde(default)]
    animation: Option<Box<Timeline>>,
    // Inactive cels by ID. The current frame's cel is `strokes`, as the web editor
    // keeps it in board.layers so every tool edits one source of truth.
    #[serde(default)]
    cels: BTreeMap<String, Vec<Stroke>>,
}

impl Drawing {
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        let count = u64::from(width) * u64::from(height);
        if count == 0 || count > 4096 * 4096 || width > 8192 || height > 8192 {
            return Err("Preview requires 1–8192 pixels per side and at most 16 Mi pixels".into());
        }
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            board: Uuid::new_v4().to_string(),
            created: crow::now()?,
            width,
            height,
            brush: DEFAULT_BRUSH,
            title: default_title(),
            unit: None,
            dpi: None,
            animation: None,
            cels: BTreeMap::new(),
            pixels: vec![255; count as usize * 4],
            strokes: Vec::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            revision: 0,
            pending: None,
        })
    }

    pub fn document_id(&self) -> &str {
        &self.id
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Opaque RGBA, top left origin, no row padding. Includes the active stroke.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn set_brush(&mut self, rgb: u32, diameter: f32) -> Result<(), String> {
        let brush = Brush { rgb, diameter };
        brush.validate()?;
        self.brush = brush;
        Ok(())
    }

    pub fn brush(&self) -> (u32, f32) {
        (self.brush.rgb, self.brush.diameter)
    }

    /// Project saves omit session history and the active brush. Pixel comparison alone
    /// cannot detect lost hidden layers or changed path identities.
    pub fn matches_project(&self, other: &Drawing) -> bool {
        self.id == other.id
            && self.board == other.board
            && self.created == other.created
            && self.title == other.title
            && self.unit == other.unit
            && self.dpi == other.dpi
            && self.animation == other.animation
            && self.cels == other.cels
            && self.width == other.width
            && self.height == other.height
            && self.strokes == other.strokes
            && self.pixels == other.pixels
    }

    /// Layer zero is the bottom of the stack. IDs survive reordering and history.
    pub fn layer_count(&self) -> usize {
        self.strokes.len()
    }

    pub fn layer_id(&self, index: usize) -> Option<&str> {
        self.strokes.get(index).map(|s| s.id.as_str())
    }

    pub fn layer_name(&self, index: usize) -> Option<&str> {
        self.strokes.get(index).map(|s| s.name.as_str())
    }

    pub fn layer_rgb(&self, index: usize) -> Option<u32> {
        self.strokes.get(index).map(|s| s.brush.rgb)
    }

    pub fn layer_visible(&self, index: usize) -> Option<bool> {
        self.strokes.get(index).map(|s| !s.hidden)
    }

    pub fn toggle_layer(&mut self, index: usize) -> Result<(), String> {
        self.check_layer(index)?;
        self.apply_layer_edit(Edit::Toggle(index));
        Ok(())
    }

    pub fn move_layer(&mut self, from: usize, to: usize) -> Result<(), String> {
        self.check_layer(from)?;
        self.check_layer(to)?;
        if from != to {
            self.apply_layer_edit(Edit::Move(from, to));
        }
        Ok(())
    }

    pub fn delete_layer(&mut self, index: usize) -> Result<(), String> {
        self.check_layer(index)?;
        self.apply_layer_edit(Edit::Remove(vec![index]));
        Ok(())
    }

    fn check_layer(&self, index: usize) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Finish the current gesture before editing layers".into());
        }
        if index >= self.strokes.len() {
            return Err("Select an existing ink layer".into());
        }
        Ok(())
    }

    fn apply_layer_edit(&mut self, edit: Edit) {
        let inverse = edit.apply(self);
        self.record(inverse);
        self.replay();
    }

    pub fn begin(&mut self, x: f32, y: f32, pressure: f32) {
        self.begin_smoothed(x, y, pressure, 0);
    }

    /// Vector ink with live pen stabilization, `smoothing` percent from 0 to 90.
    /// Higher values clamp to 90. Each later sample is pulled toward the previous
    /// kept point, and `end` finishes at the last real sample and its pressure.
    pub fn begin_smoothed(&mut self, x: f32, y: f32, pressure: f32, smoothing: u8) {
        self.cancel();
        if !x.is_finite() || !y.is_finite() || !pressure.is_finite() {
            return;
        }
        // Inactive cels share the document's point and travel budgets.
        let (_, points, travel) =
            timeline::usage(self.strokes.iter().chain(self.cels.values().flatten()));
        let remaining = MAX_POINTS - points;
        let name = self.next_name("Ink");
        let stroke = Stroke {
            single_coverage: true,
            brush: self.brush,
            id: Uuid::new_v4().to_string(),
            path_id: Uuid::new_v4().to_string(),
            name,
            points: Vec::new(),
            length: 0.,
            hidden: false,
            raster: None,
            effects: Vec::new(),
            opacity: 1.,
            blend: Blend::Normal,
        };
        self.pending = Some(Gesture::Ink {
            backdrop: vec![
                None;
                (self.width as usize).div_ceil(SIDE)
                    * (self.height as usize).div_ceil(SIDE)
            ],
            stroke,
            remaining,
            travel,
            smoothing: smoothing.min(MAX_SMOOTHING),
            width_changed: false,
            tip: None,
        });
        self.push(x, y, pressure);
    }

    fn check_paint(&self, index: usize, options: PaintOptions) -> Result<(), String> {
        self.check_layer(index)?;
        if !self.is_raster(index) || self.strokes[index].hidden {
            return Err("Select a visible paint layer".into());
        }
        if !(0.0..=1.).contains(&options.softness) || !(0.0..=1.).contains(&options.opacity) {
            return Err("Choose softness and opacity from 0 to 1".into());
        }
        Ok(())
    }

    pub fn begin_raster(
        &mut self,
        index: usize,
        x: f32,
        y: f32,
        pressure: f32,
        options: PaintOptions,
    ) -> Result<(), String> {
        self.start_raster(index, [x, y, pressure], options, false)
    }

    pub fn begin_preset(
        &mut self,
        index: usize,
        [x, y, pressure, tx, ty]: [f32; 5],
        options: PaintOptions,
        dynamics: Dynamics,
    ) -> Result<(), String> {
        self.check_paint(index, options)?;
        dynamics.validate()?;
        if ![x, y, pressure, tx, ty].into_iter().all(f32::is_finite) {
            return Err("Invalid paint sample".into());
        }
        self.pending = Some(Gesture::Raster {
            index,
            original: Box::new(self.strokes[index].clone()),
            last: None,
            options,
            brush: self.brush,
            tip: RasterTip::Preset(
                vec![0; self.pixels.len() / 4],
                dynamics::Stamps::new(dynamics),
            ),
        });
        self.push_pen(x, y, pressure, tx, ty);
        Ok(())
    }

    pub fn begin_mixer(
        &mut self,
        index: usize,
        x: f32,
        y: f32,
        alpha_lock: bool,
        settings: MixerBrush,
    ) -> Result<(), String> {
        let options = PaintOptions {
            alpha_lock,
            ..PaintOptions::default()
        };
        settings.validate()?;
        self.start_reservoir(index, x, y, options, mixer_brush::Pigment::Mixer(settings))
    }

    pub fn begin_web_smudge(
        &mut self,
        index: usize,
        x: f32,
        y: f32,
        options: PaintOptions,
        spacing: f64,
    ) -> Result<(), String> {
        if options.erase || !(spacing > 0. && spacing <= 2.) {
            return Err("Web smudge requires positive spacing up to 2 and cannot erase".into());
        }
        // The host stores percentages as f32. Restore the browser's division
        // in double precision before rounding half-channel values at each dab.
        let web_fraction = |value: f32| {
            let percent = (value * 100.).round();
            if percent / 100. == value {
                f64::from(percent) / 100.
            } else {
                f64::from(value)
            }
        };
        self.start_reservoir(
            index,
            x,
            y,
            options,
            mixer_brush::Pigment::Smudge {
                hardness: 1. - web_fraction(options.softness),
                strength: web_fraction(options.opacity),
                spacing,
            },
        )
    }

    fn start_reservoir(
        &mut self,
        index: usize,
        x: f32,
        y: f32,
        options: PaintOptions,
        pigment: mixer_brush::Pigment,
    ) -> Result<(), String> {
        self.check_paint(index, options)?;
        if !x.is_finite() || !y.is_finite() {
            return Err("Invalid brush sample".into());
        }
        self.pending = Some(Gesture::Raster {
            index,
            original: Box::new(self.strokes[index].clone()),
            tip: RasterTip::Mixer(mixer_brush::Reservoir::new(self.brush, pigment)),
            last: None,
            options,
            brush: self.brush,
        });
        self.push(x, y, 1.);
        Ok(())
    }

    pub fn begin_smudge(
        &mut self,
        index: usize,
        x: f32,
        y: f32,
        pressure: f32,
        options: PaintOptions,
    ) -> Result<(), String> {
        if options.erase {
            return Err("Smudge cannot erase".into());
        }
        self.start_raster(index, [x, y, pressure], options, true)
    }

    fn start_raster(
        &mut self,
        index: usize,
        [x, y, pressure]: [f32; 3],
        options: PaintOptions,
        smudge: bool,
    ) -> Result<(), String> {
        self.check_paint(index, options)?;
        if !x.is_finite() || !y.is_finite() || !pressure.is_finite() {
            return Err("Invalid paint sample".into());
        }
        self.pending = Some(Gesture::Raster {
            index,
            original: Box::new(self.strokes[index].clone()),
            tip: if smudge {
                RasterTip::Smudge(paint::Smudge::new())
            } else {
                RasterTip::Paint(vec![0; self.pixels.len() / 4])
            },
            last: None,
            options,
            brush: self.brush,
        });
        self.push(x, y, pressure);
        Ok(())
    }

    pub fn fill_raster(
        &mut self,
        index: usize,
        x: u32,
        y: u32,
        options: PaintOptions,
    ) -> Result<(), String> {
        self.flood(index, x, y, options, false)
    }

    pub fn fill_visible(
        &mut self,
        index: usize,
        x: u32,
        y: u32,
        options: PaintOptions,
    ) -> Result<(), String> {
        self.flood(index, x, y, options, true)
    }

    fn flood(
        &mut self,
        index: usize,
        x: u32,
        y: u32,
        options: PaintOptions,
        visible: bool,
    ) -> Result<(), String> {
        self.check_paint(index, options)?;
        if x >= self.width || y >= self.height {
            return Err("Fill must start inside the canvas".into());
        }
        let mut updated = self.strokes[index].clone();
        paint::fill(
            updated.raster.as_mut().unwrap(),
            self.width,
            x,
            y,
            self.brush.rgb,
            options,
            visible.then_some(self.pixels.as_slice()),
        );
        self.replace_layer(index, updated)
    }

    /// Also fills neighbours whose alpha, and alpha-weighted color / 255, each lie
    /// within `tolerance` of the seed pixel. Zero matches `fill_raster`.
    pub fn fill_raster_within(
        &mut self,
        index: usize,
        x: u32,
        y: u32,
        tolerance: u8,
        options: PaintOptions,
    ) -> Result<(), String> {
        let flood = FloodOptions {
            tolerance,
            ..FloodOptions::default()
        };
        self.fill_region(index, x, y, false, flood, options)
    }

    /// Samples visible layers over a transparent board, as the web bucket does, so
    /// unpainted areas and white ink stay distinct.
    pub fn fill_visible_within(
        &mut self,
        index: usize,
        x: u32,
        y: u32,
        tolerance: u8,
        options: PaintOptions,
    ) -> Result<(), String> {
        let flood = FloodOptions {
            tolerance,
            ..FloodOptions::default()
        };
        self.fill_region(index, x, y, true, flood, options)
    }

    /// The web bucket's region rule, with gap closing and expansion. `visible` samples
    /// the visible layers over a transparent board; otherwise the layer samples itself.
    pub fn fill_region(
        &mut self,
        index: usize,
        x: u32,
        y: u32,
        visible: bool,
        flood: FloodOptions,
        options: PaintOptions,
    ) -> Result<(), String> {
        self.check_paint(index, options)?;
        if x >= self.width || y >= self.height {
            return Err("Fill must start inside the canvas".into());
        }
        let reference = visible.then(|| self.transparent_pixels());
        let mut updated = self.strokes[index].clone();
        paint::fill_within(
            updated.raster.as_mut().unwrap(),
            self.width,
            x,
            y,
            self.brush.rgb,
            options,
            (reference.as_deref(), flood),
        );
        self.replace_layer(index, updated)
    }

    pub fn begin_erase(&mut self, x: f32, y: f32) {
        self.cancel();
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.pending = Some(Gesture::Erase {
            last: Point {
                x: x.clamp(0., self.width as f32),
                y: y.clamp(0., self.height as f32),
                width: 1.,
            },
            hits: vec![false; self.strokes.len()],
        });
        self.push(x, y, 1.);
    }

    pub fn push(&mut self, x: f32, y: f32, pressure: f32) {
        self.push_pen(x, y, pressure, 0., 0.);
    }

    pub fn push_pen(&mut self, x: f32, y: f32, pressure: f32, tilt_x: f32, tilt_y: f32) {
        if ![x, y, pressure, tilt_x, tilt_y]
            .into_iter()
            .all(f32::is_finite)
        {
            return;
        }
        let point = Point {
            x: x.clamp(0., self.width as f32),
            y: y.clamp(0., self.height as f32),
            width: 0.15 + 0.85 * pressure.clamp(0., 1.),
        };
        let point = match &mut self.pending {
            Some(Gesture::Raster {
                tip: RasterTip::Preset(_, stamps),
                brush,
                ..
            }) => stamps.sample(point, pressure, [tilt_x, tilt_y], brush.diameter),
            Some(Gesture::Ink {
                stroke,
                smoothing,
                tip,
                ..
            }) if *smoothing > 0 => match stroke.points.last() {
                Some(&prev) => {
                    *tip = Some(point);
                    stabilize(point, prev, *smoothing)
                }
                None => point,
            },
            _ => point,
        };
        self.extend_gesture(point);
    }

    fn extend_gesture(&mut self, point: Point) {
        match self.pending.as_mut() {
            Some(Gesture::Ink {
                backdrop,
                stroke,
                remaining,
                travel,
                smoothing,
                width_changed,
                ..
            }) => {
                if let Some(last) = stroke.points.last_mut() {
                    if last.x == point.x && last.y == point.y {
                        if *smoothing > 0 && last.width != point.width {
                            last.width = point.width;
                            *width_changed = true;
                        }
                        return;
                    }
                }
                let last = stroke.points.last().copied().unwrap_or(point);
                stroke.length += point.distance(last);
                if self.strokes.len() + self.cels.values().map(Vec::len).sum::<usize>()
                    >= MAX_STROKES
                    || stroke.points.len() >= *remaining
                    || *travel + stroke.length > MAX_TRAVEL
                {
                    self.pending = Some(Gesture::Rejected);
                    self.replay();
                    return;
                }
                paint(
                    &mut self.pixels,
                    self.width,
                    last,
                    point,
                    stroke,
                    [0, 0, self.width as usize, self.height as usize],
                    Some(backdrop),
                );
                stroke.points.push(point);
            }
            Some(Gesture::Raster {
                index,
                last,
                options,
                brush,
                original,
                tip,
            }) => {
                let from = last.unwrap_or(point);
                if *last == Some(point) {
                    return;
                }
                let pixels = self.strokes[*index].raster.as_mut().unwrap();
                match tip {
                    RasterTip::Paint(coverage) => paint::dab(
                        pixels,
                        self.width,
                        from,
                        point,
                        *brush,
                        *options,
                        (original.raster.as_ref().unwrap(), coverage),
                    ),
                    RasterTip::Preset(coverage, stamps) => {
                        if !stamps.walk(|x, y, size, grain| {
                            paint::stamp(
                                pixels,
                                self.width,
                                (x, y, size * 0.5),
                                brush.rgb,
                                *options,
                                (original.raster.as_ref().unwrap(), coverage),
                                grain,
                            );
                        }) {
                            return;
                        }
                    }
                    RasterTip::Mixer(reservoir) => {
                        if !reservoir.drag(pixels, self.width, *last, point, options.alpha_lock) {
                            return;
                        }
                    }
                    RasterTip::Smudge(pigment) => {
                        pigment.drag(pixels, self.width, from, point, *brush, *options)
                    }
                }
                *last = Some(point);
                let pad = brush.padding();
                self.repaint(
                    (from.x.min(point.x) - pad) as usize,
                    (from.y.min(point.y) - pad) as usize,
                    ((from.x.max(point.x) + pad) as usize).min(self.width as usize),
                    ((from.y.max(point.y) + pad) as usize).min(self.height as usize),
                );
            }
            Some(Gesture::Erase { last, hits }) => {
                let mut left = self.width as usize;
                let mut top = self.height as usize;
                let mut right = 0;
                let mut bottom = 0;
                for (hit, stroke) in hits.iter_mut().zip(&self.strokes) {
                    if stroke.raster.is_none()
                        && !stroke.hidden
                        && stroke.opacity > 0.
                        && !*hit
                        && stroke.intersects(*last, point)
                    {
                        *hit = true;
                        for p in &stroke.points {
                            left = left.min((p.x - stroke.brush.padding()) as usize);
                            top = top.min((p.y - stroke.brush.padding()) as usize);
                            right = right.max((p.x + stroke.brush.padding()) as usize);
                            bottom = bottom.max((p.y + stroke.brush.padding()) as usize);
                        }
                    }
                }
                *last = point;
                if right > 0 {
                    self.repaint(
                        left,
                        top,
                        right.min(self.width as usize),
                        bottom.min(self.height as usize),
                    )
                }
            }
            _ => {}
        }
    }

    /// A miss succeeds without creating history or clearing the redo branch.
    pub fn end(&mut self) -> bool {
        // Flush the unfiltered pen tip through the same spacing accumulator.
        if let Some(Gesture::Raster {
            tip: RasterTip::Preset(_, stamps),
            ..
        }) = &mut self.pending
        {
            if let Some(point) = stamps.finish() {
                self.extend_gesture(point);
            }
        }
        // Stabilized ink lags the pen. Land on the real final sample, subject to the
        // same duplicate check and point, travel and layer budgets as any other sample.
        if let Some(Gesture::Ink { tip, .. }) = &mut self.pending {
            if let Some(point) = tip.take() {
                self.extend_gesture(point);
            }
        }
        let edit = match self.pending.take() {
            Some(Gesture::Ink {
                stroke,
                width_changed,
                ..
            }) => {
                let i = self.strokes.len();
                self.strokes.push(stroke);
                // A narrower stationary sample can uncover earlier layers. Rebuild once on release.
                if width_changed {
                    self.replay();
                }
                Edit::Remove(vec![i])
            }
            Some(Gesture::Raster {
                index, original, ..
            }) => {
                if self.strokes[index] == *original {
                    return true;
                }
                Edit::pixels(
                    index,
                    self.width,
                    original.raster.as_ref().unwrap(),
                    self.strokes[index].raster.as_ref().unwrap(),
                )
            }
            Some(Gesture::Erase { hits, .. }) => {
                let indices: Vec<_> = hits
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &hit)| hit.then_some(i))
                    .collect();
                if indices.is_empty() {
                    return true;
                }
                Edit::Remove(indices).apply(self)
            }
            _ => return false,
        };
        self.record(edit);
        true
    }

    fn record(&mut self, edit: Edit) {
        self.redo.clear();
        self.undo.push_back(edit);
        let mut retained: usize = self.undo.iter().map(Edit::points).sum();
        let mut bytes: usize = self.undo.iter().map(Edit::raster_bytes).sum();
        let mut animation: usize = self.undo.iter().map(Edit::timeline_bytes).sum();
        while animation > 2 * 1024 * 1024
            || self.undo.len() > MAX_STROKES
            || retained > MAX_POINTS * 2
            || bytes > MAX_RASTER * 2
        {
            let old = self.undo.pop_front().expect("over budget history");
            retained -= old.points();
            animation -= old.timeline_bytes();
            bytes -= old.raster_bytes();
        }
        self.revision += 1;
    }

    pub fn cancel(&mut self) {
        if let Some(gesture) = self.pending.take() {
            if let Gesture::Raster {
                index, original, ..
            } = gesture
            {
                self.strokes[index] = *original;
            }
            self.replay()
        }
    }

    /// Local change counter, valid only for the lifetime of this drawing.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn can_undo(&self) -> bool {
        self.pending.is_none() && !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        self.pending.is_none() && !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(edit) = self.undo.pop_back() else {
            return false;
        };
        let inverse = self.step(edit);
        self.redo.push(inverse);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        let inverse = self.step(edit);
        self.undo.push_back(inverse);
        true
    }

    // Compositing is per pixel and layer clips are fixed, so repainting the changed area
    // yields the same canvas as a full replay.
    fn step(&mut self, edit: Edit) -> Edit {
        let before = edit.damage(self.width);
        let inverse = edit.apply(self);
        self.revision += 1;
        match before.zip(inverse.damage(self.width)) {
            Some(([l, t, r, b], [l2, t2, r2, b2])) => {
                let right = r.max(r2).min(self.width as usize);
                let bottom = b.max(b2).min(self.height as usize);
                let (left, top) = (l.min(l2), t.min(t2));
                if left < right && top < bottom {
                    self.repaint(left, top, right, bottom);
                }
            }
            None => self.replay(),
        }
        inverse
    }

    fn replay(&mut self) {
        self.repaint(0, 0, self.width as usize, self.height as usize);
    }

    fn repaint(&mut self, left: usize, top: usize, right: usize, bottom: usize) {
        let stride = self.width as usize * 4;
        for row in self.pixels[top * stride..bottom * stride].chunks_exact_mut(stride) {
            row[left * 4..right * 4].fill(255);
        }
        for (index, stroke) in self.strokes.iter().enumerate() {
            if stroke.hidden
                || matches!(&self.pending, Some(Gesture::Erase {hits,..}) if hits[index])
            {
                continue;
            }
            stroke.composite(
                &mut self.pixels,
                self.width,
                [left, top, right, bottom],
                stroke.opacity,
            );
        }
    }
}

impl Stroke {
    fn intersects(&self, from: Point, to: Point) -> bool {
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let len2 = dx * dx + dy * dy;
        let reach = self.brush.diameter * 0.5 + ERASER_RADIUS;
        let mut previous = self.points[0];
        for &point in &self.points {
            let start = previous;
            previous = point;
            if start.x.min(point.x) > from.x.max(to.x) + reach
                || start.x.max(point.x) < from.x.min(to.x) - reach
                || start.y.min(point.y) > from.y.max(to.y) + reach
                || start.y.max(point.y) < from.y.min(to.y) - reach
            {
                continue;
            }
            if dabs(start, point, self.brush.diameter).any(|(x, y, radius)| {
                let t = if len2 > 0. {
                    (((x - from.x) * dx + (y - from.y) * dy) / len2).clamp(0., 1.)
                } else {
                    0.
                };
                (x - from.x - t * dx).powi(2) + (y - from.y - t * dy).powi(2)
                    <= (radius + ERASER_RADIUS).powi(2)
            }) {
                return true;
            }
        }
        false
    }
}

const ERASER_RADIUS: f32 = 6.;

// Hit testing and painting share the same pressure-dependent footprint.
fn dabs(a: Point, b: Point, diameter: f32) -> impl Iterator<Item = (f32, f32, f32)> {
    let spacing = (diameter * a.width.min(b.width) * 0.08).max(1.);
    let steps = ((a.distance(b) / f64::from(spacing)).ceil() as usize).max(1);
    (1..=steps).map(move |i| {
        let t = i as f32 / steps as f32;
        (
            a.x + (b.x - a.x) * t,
            a.y + (b.y - a.y) * t,
            (a.width + (b.width - a.width) * t) * diameter * 0.5,
        )
    })
}

fn paint(
    pixels: &mut [u8],
    width: u32,
    a: Point,
    b: Point,
    stroke: &Stroke,
    clip: [usize; 4],
    mut backdrop: Option<&mut [Option<PreviewTile>]>,
) {
    let brush = stroke.brush;
    let accumulate = |previous: u8, coverage: f32| {
        if stroke.single_coverage {
            previous.max((coverage * 255.).round() as u8)
        } else {
            let alpha = f32::from(previous);
            (alpha + coverage * (255. - alpha)).round() as u8
        }
    };
    let [left, top, right, bottom] = clip;
    let [_, red, green, blue] = brush.rgb.to_be_bytes();
    for (x, y, radius) in dabs(a, b, brush.diameter) {
        for row in top.max((y - radius - 0.5) as usize)..bottom.min((y + radius + 1.5) as usize) {
            for col in left.max((x - radius - 0.5) as usize)..right.min((x + radius + 1.5) as usize)
            {
                let d2 = (col as f32 + 0.5 - x).powi(2) + (row as f32 + 0.5 - y).powi(2);
                if d2 >= (radius + 0.5).powi(2) {
                    continue;
                }
                let coverage = (radius + 0.5 - d2.sqrt()).min(1.);
                let offset = 4 * ((row - top) * (right - left) + col - left);
                let dst = &mut pixels[offset..offset + 4];
                if let Some(tiles) = backdrop.as_deref_mut() {
                    let tile =
                        &mut tiles[(row / SIDE) * (width as usize).div_ceil(SIDE) + col / SIDE];
                    let saved =
                        tile.get_or_insert_with(|| vec![[0; 4]; SIDE * SIDE].into_boxed_slice());
                    let base = &mut saved[(row % SIDE) * SIDE + col % SIDE];
                    if base[3] == 255 {
                        continue;
                    }
                    if base[3] == 0 {
                        base[..3].copy_from_slice(&dst[..3]);
                    }
                    base[3] = accumulate(base[3], coverage);
                    let a = f32::from(base[3]) / 255.;
                    for (i, ink) in [red, green, blue].into_iter().enumerate() {
                        let d = f32::from(base[i]);
                        dst[i] = (d + a * (f32::from(ink) - d)).round() as u8;
                    }
                } else {
                    dst[..3].copy_from_slice(&[red, green, blue]);
                    dst[3] = accumulate(dst[3], coverage);
                }
            }
        }
    }
}
