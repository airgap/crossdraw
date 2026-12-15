//! CROW-275 frame timeline: per-frame layer visibility and opacity over the single
//! artboard, and the web AnimationTimeline's per-frame cels (src/animation/cels.ts).
use super::{Drawing, Edit, Stroke, MAX_POINTS, MAX_RASTER, MAX_STROKES, MAX_TRAVEL};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::RangeInclusive;
use uuid::Uuid;

pub(super) const MAX_FRAMES: usize = 512;
// Whole timelines are copied into history, so all frames share one override budget.
pub(super) const MAX_ENTRIES: usize = 8192;
// GIF delays are 16-bit centiseconds.
const MAX_DURATION: f64 = 600_000.;
const FPS: RangeInclusive<f64> = 1.0..=240.0;
// Rendering every frame of a long full-size animation would stall export for minutes.
const MAX_ANIMATION_PIXELS: u64 = 1 << 28;
// The whole file is held in memory. Drawings on paper compress far below this.
const MAX_APNG_BYTES: usize = 1 << 27;
const APNG_SIZE: &str = "Animation is too large for APNG export";
const APNG_TIMING: &str = "Frame duration is outside the APNG timing range";
// Project strings longer than this are rejected by the .crow reader.
const MAX_TEXT: usize = 128;
const INVALID: &str = "Invalid animation timeline";
pub(super) const MISSING: &str = "Select an existing frame";
const PENDING: &str = "Finish painting before rendering frames";

// The document's `cels` table holds layers, so Drawing owns it and the .crow
// reader removes it before this type sees the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Timeline {
    frames: Vec<Frame>,
    fps: f64,
    #[serde(rename = "loop")]
    looping: bool,
    current_frame: usize,
    // Kept only for the web editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    onion_skin: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Frame {
    id: String,
    name: String,
    duration: f64,
    layer_visibility: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layer_opacity: Option<BTreeMap<String, f64>>,
    // Frames that share a cel are exposures of one drawing. Either every frame
    // names a cel or none does, as prepareCels assigns them all at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cel_id: Option<String>,
}

impl Frame {
    fn blank(index: usize) -> Self {
        Frame {
            id: Uuid::new_v4().to_string(),
            name: format!("Frame {}", index + 1),
            duration: 0.,
            layer_visibility: BTreeMap::new(),
            layer_opacity: None,
            cel_id: None,
        }
    }
    fn entries(&self) -> usize {
        self.layer_visibility.len() + self.layer_opacity.as_ref().map_or(0, BTreeMap::len)
    }
}

fn check_fps(fps: f64) -> Result<(), String> {
    if !FPS.contains(&fps) {
        return Err("Choose 1 to 240 frames per second".into());
    }
    Ok(())
}

fn check_duration(ms: f64) -> Result<(), String> {
    if !(0.0..=MAX_DURATION).contains(&ms) {
        return Err("Frame duration must be 0 to 600000 ms".into());
    }
    Ok(())
}

fn text(s: &str) -> bool {
    !s.is_empty() && s != "__proto__" && s.len() <= MAX_TEXT
}

impl Drawing {
    pub fn frame_count(&self) -> usize {
        self.animation().map_or(0, Timeline::frame_count)
    }
    pub fn frame_pixels(&self, index: usize) -> Result<Vec<u8>, String> {
        self.animation().ok_or(MISSING)?.render(self, index)
    }
    pub fn check_animated_gif(&self) -> Result<(), String> {
        self.animation().ok_or(MISSING)?.gif_delays(self).map(drop)
    }
    pub fn animated_gif(&self) -> Result<Vec<u8>, String> {
        self.animation().ok_or(MISSING)?.gif(self)
    }
    pub fn check_animated_png(&self) -> Result<(), String> {
        self.animation().ok_or(MISSING)?.apng_delays(self).map(drop)
    }
    pub fn animated_png(&self) -> Result<Vec<u8>, String> {
        self.animation().ok_or(MISSING)?.apng(self)
    }
    /// With cels, the current frame's drawing stays on the board and the others
    /// move into history.
    pub fn clear_frames(&mut self) -> Result<(), String> {
        self.set_animation(None)
    }
    pub fn capture_frame(&mut self, duration_ms: u32) -> Result<usize, String> {
        if !(20..=600000).contains(&duration_ms) {
            return Err("Choose a frame duration from 20 to 600000 ms".into());
        }
        let (mut t, index) = match self.animation() {
            Some(current) => {
                let i = current.frame_count();
                if i >= MAX_FRAMES {
                    return Err("Timeline frame limit reached".into());
                }
                let mut t = current.clone();
                // With cels the new frame exposes the drawing on the board.
                let mut frame = Frame::blank(i);
                frame.cel_id = current.frames[current.current_frame].cel_id.clone();
                t.frames.push(frame);
                (t, i)
            }
            None => (Timeline::new(12.)?, 0),
        };
        t.capture(index, self)?;
        t.set_duration(index, duration_ms.into())?;
        t.set_current(index)?;
        self.set_animation(Some(t))?;
        Ok(index)
    }

    /// Gives every frame one shared cel holding the board layers, as prepareCels does.
    pub fn enable_cels(&mut self) -> Result<(), String> {
        let mut t = self.animation().ok_or(MISSING)?.clone();
        if t.frames[0].cel_id.is_some() {
            return Ok(());
        }
        let id = Uuid::new_v4().to_string();
        for frame in &mut t.frames {
            frame.cel_id = Some(id.clone());
        }
        self.set_animation(Some(t))
    }

    pub fn select_frame(&mut self, index: usize) -> Result<(), String> {
        let mut timeline = self.animation().ok_or(MISSING)?.clone();
        timeline.set_current(index)?;
        self.set_animation(Some(timeline))
    }

    /// When converting from a shared timeline the board stays on the selected
    /// copy. All previous frames keep sharing the original drawing.
    pub fn copy_frame(&mut self, index: usize) -> Result<usize, String> {
        let current = self.animation().ok_or(MISSING)?;
        let mut next = current.clone();
        let copy = next.duplicate(index)?;
        let source = self.frame_layers(current, index)?;
        let (count, points, travel) = usage(
            self.strokes
                .iter()
                .chain(self.cels.values().flatten())
                .chain(source),
        );
        if count > MAX_STROKES || points > MAX_POINTS || travel > MAX_TRAVEL {
            return Err("Copying this cel would exceed the document layer or point limit".into());
        }
        if self.raster_bytes() + source.iter().map(Stroke::raster_bytes).sum::<usize>() > MAX_RASTER
        {
            return Err("Copying this cel would exceed the 8 MiB pixel budget".into());
        }
        let cel = Uuid::new_v4().to_string();
        let stored = if current.cel_id(0).is_none() {
            let original = Uuid::new_v4().to_string();
            for frame in &mut next.frames {
                frame.cel_id = Some(original.clone());
            }
            original
        } else {
            cel.clone()
        };
        next.frames[copy].cel_id = Some(cel);
        // The web editor keys overrides by layer ID but stores pixels in a
        // document-wide table. Sharing a chunk would make painting leak across cels.
        let mut layers = source.to_vec();
        for layer in &mut layers {
            if layer.raster.is_some() {
                layer.path_id = Uuid::new_v4().to_string();
            }
        }
        self.change_timeline(Some(next), vec![(stored, layers)])?;
        Ok(copy)
    }

    /// Inserts a frame with its own copy of the frame's drawing after it and selects it.
    /// Layer and path IDs stay, as in copyLayerTree's cel mode, so per-frame
    /// overrides keep applying. Returns the copy's index.
    pub fn duplicate_cel(&mut self, index: usize) -> Result<usize, String> {
        let current = self.animation().ok_or(MISSING)?;
        if current.cel_id(0).is_none() {
            return Err("Enable cels before giving a frame its own drawing".into());
        }
        self.copy_frame(index)
    }

    pub fn animation(&self) -> Option<&Timeline> {
        self.animation.as_deref()
    }

    /// Selecting a frame with another cel swaps it onto the board, as selectCel does.
    /// Cels no frame shows any more move into history. Frames cannot name new cels.
    pub fn set_animation(&mut self, next: Option<Timeline>) -> Result<(), String> {
        self.change_timeline(next, Vec::new())
    }

    fn change_timeline(
        &mut self,
        next: Option<Timeline>,
        cels: Vec<(String, Vec<Stroke>)>,
    ) -> Result<(), String> {
        if self.has_pending() {
            return Err(PENDING.into());
        }
        if let Some(t) = &next {
            t.validate()?;
        }
        if cels.is_empty() && self.animation() == next.as_ref() {
            return Ok(());
        }
        if let Some(r) = recel(self.animation(), next.as_ref()) {
            let provided: BTreeSet<&str> = cels.iter().map(|(id, _)| id.as_str()).collect();
            if provided.len() != cels.len() || provided != r.added {
                return Err("Every frame must show an existing cel".into());
            }
        } else if !cels.is_empty() {
            return Err(INVALID.into());
        }
        let before = self.active_cel().map(str::to_owned);
        let inverse = self.retime(next.map(Box::new), cels);
        if before.as_deref() != self.active_cel() {
            self.replay();
        }
        self.record(inverse);
        Ok(())
    }

    /// Installs `next` and returns the inverse edit. Callers have checked that
    /// `cels` holds exactly the cels `next` shows and the current timeline does not.
    pub(super) fn retime(
        &mut self,
        next: Option<Box<Timeline>>,
        cels: Vec<(String, Vec<Stroke>)>,
    ) -> Edit {
        let previous = self.animation.take();
        let mut removed = Vec::new();
        if let Some(r) = recel(previous.as_deref(), next.as_deref()) {
            self.cels
                .insert(r.from.to_owned(), std::mem::take(&mut self.strokes));
            self.cels.extend(cels);
            for id in r.removed {
                removed.push((id.to_owned(), self.cels.remove(id).expect("checked cel")));
            }
            self.strokes = self.cels.remove(r.to).expect("checked cel");
        }
        self.animation = next;
        if removed.is_empty() {
            Edit::Animation(previous)
        } else {
            Edit::Cels(previous, removed)
        }
    }

    fn active_cel(&self) -> Option<&str> {
        self.animation()
            .and_then(|t| t.frames[t.current_frame].cel_id.as_deref())
    }

    /// The layers a frame of `t` shows, as frameLayers: the board for the active cel.
    pub(super) fn frame_layers(&self, t: &Timeline, index: usize) -> Result<&[Stroke], String> {
        match t.frames[index].cel_id.as_deref() {
            None => Ok(&self.strokes),
            Some(id) if Some(id) == self.active_cel() => Ok(&self.strokes),
            Some(id) => self
                .cels
                .get(id)
                .map(Vec::as_slice)
                .ok_or_else(|| format!("Missing cel for frame {}", index + 1)),
        }
    }

    pub(super) fn check_cels(&self) -> Result<(), String> {
        let board: Vec<_> = self.strokes.iter().collect();
        let cels = self
            .cels
            .iter()
            .map(|(id, layers)| (id.as_str(), layers.iter().collect()))
            .collect();
        check_state(
            self.animation(),
            &board,
            &cels,
            [self.id.as_str(), self.board.as_str()],
        )
    }
}

/// Layer count, points and travel, which inactive cels share with the board.
pub(super) fn usage<'a>(layers: impl Iterator<Item = &'a Stroke>) -> (usize, usize, f64) {
    layers.fold((0, 0, 0.), |(n, p, t), s| {
        (n + 1, p + s.points.len(), t + s.length)
    })
}

pub(super) struct Recel<'a> {
    pub(super) from: &'a str,
    pub(super) to: &'a str,
    pub(super) added: BTreeSet<&'a str>,
    pub(super) removed: BTreeSet<&'a str>,
}

/// How replacing `from` with `to` moves layers between the board and inactive cels.
/// A timeline without cels leaves the board to the other side's active cel, so
/// enabling or clearing cels keeps the current drawing in place.
pub(super) fn recel<'a>(from: Option<&'a Timeline>, to: Option<&'a Timeline>) -> Option<Recel<'a>> {
    let (from, old, to, new) = match (
        from.and_then(Timeline::cel_set),
        to.and_then(Timeline::cel_set),
    ) {
        (None, None) => return None,
        (Some((a, old)), None) => (a, old, a, BTreeSet::from([a])),
        (None, Some((b, new))) => (b, BTreeSet::from([b]), b, new),
        (Some(old), Some(new)) => (old.0, old.1, new.0, new.1),
    };
    Some(Recel {
        from,
        to,
        added: new.difference(&old).copied().collect(),
        removed: old.difference(&new).copied().collect(),
    })
}

/// Holds for the live document and for every state its history can restore.
pub(super) fn check_state(
    timeline: Option<&Timeline>,
    board: &[&Stroke],
    cels: &BTreeMap<&str, Vec<&Stroke>>,
    reserved: [&str; 2],
) -> Result<(), String> {
    let lists = || std::iter::once(board).chain(cels.values().map(Vec::as_slice));
    let all = || lists().flatten().copied();
    let (count, points, travel) = usage(all());
    if count > MAX_STROKES
        || points > MAX_POINTS
        || travel > MAX_TRAVEL
        || all().map(|s| s.raster_bytes()).sum::<usize>() > MAX_RASTER
    {
        return Err("Cels exceed the document layer, point or raster limit".into());
    }
    match timeline.and_then(Timeline::cel_set) {
        None if !cels.is_empty() => return Err(INVALID.into()),
        None => {}
        Some((active, shown)) => {
            let mut chunks = HashSet::new();
            if all().any(|s| s.raster.is_some() && !chunks.insert(s.path_id.as_str())) {
                return Err("Repeated raster chunk ID".into());
            }
            if cels.contains_key(active)
                || shown.len() != cels.len() + 1
                || !cels.keys().all(|id| shown.contains(id))
            {
                return Err(INVALID.into());
            }
        }
    }
    // Cel copies repeat layer IDs, so uniqueness holds within each cel only.
    for layers in lists() {
        let mut ids = HashSet::from(reserved);
        if !layers
            .iter()
            .all(|s| ids.insert(s.id.as_str()) && ids.insert(s.path_id.as_str()))
        {
            return Err("Repeated layer ID".into());
        }
    }
    Ok(())
}

impl Timeline {
    pub(super) fn budget(&self) -> usize {
        // Two strings per frame plus its cel ID, one bounded key per override and
        // compact scalar overhead.
        let cels = self.frames.iter().filter(|f| f.cel_id.is_some()).count();
        64 + self.frames.len() * 288 + cels * 144 + self.entries() * 144
    }
    /// One frame without overrides, so it shows the drawing as it is, like the web editor.
    pub fn new(fps: f64) -> Result<Self, String> {
        check_fps(fps)?;
        Ok(Self {
            frames: vec![Frame::blank(0)],
            fps,
            looping: true,
            current_frame: 0,
            onion_skin: None,
        })
    }

    /// Override keys may name deleted layers. Those entries are ignored when rendering.
    pub fn validate(&self) -> Result<(), String> {
        check_fps(self.fps)?;
        if !(1..=MAX_FRAMES).contains(&self.frames.len())
            || self.current_frame >= self.frames.len()
            || self.entries() > MAX_ENTRIES
        {
            return Err(INVALID.into());
        }
        let cels = self.frames[0].cel_id.is_some();
        let mut ids = HashSet::new();
        for f in &self.frames {
            check_duration(f.duration)?;
            if !text(&f.id)
                || f.cel_id.is_some() != cels
                || !f.cel_id.as_deref().is_none_or(text)
                || !ids.insert(f.id.as_str())
                || f.name.len() > MAX_TEXT
                || !f.layer_visibility.keys().all(|k| text(k))
                || !f
                    .layer_opacity
                    .iter()
                    .flatten()
                    .all(|(k, o)| text(k) && (0.0..=1.).contains(o))
            {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }

    fn entries(&self) -> usize {
        self.frames.iter().map(Frame::entries).sum()
    }

    fn check(&self, index: usize) -> Result<(), String> {
        if index >= self.frames.len() {
            return Err(MISSING.into());
        }
        Ok(())
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    pub fn frame_name(&self, index: usize) -> Option<&str> {
        self.frames.get(index).map(|f| f.name.as_str())
    }

    /// Frames with the same cel ID show one drawing. None without cels.
    pub fn cel_id(&self, index: usize) -> Option<&str> {
        self.frames.get(index)?.cel_id.as_deref()
    }

    /// The current frame's cel and every cel a frame shows, for timelines with cels.
    fn cel_set(&self) -> Option<(&str, BTreeSet<&str>)> {
        let active = self.frames[self.current_frame].cel_id.as_deref()?;
        let shown = self.frames.iter().filter_map(|f| f.cel_id.as_deref());
        Some((active, shown.collect()))
    }

    /// Replace the frame's overrides with the visibility and opacity of every layer
    /// in the drawing that frame shows.
    pub fn capture(&mut self, index: usize, d: &Drawing) -> Result<(), String> {
        self.check(index)?;
        let layers = d.frame_layers(self, index)?;
        let others = self.entries() - self.frames[index].entries();
        if others + 2 * layers.len() > MAX_ENTRIES {
            return Err("Timeline layer overrides exceed the limit".into());
        }
        let frame = &mut self.frames[index];
        frame.layer_visibility = layers.iter().map(|s| (s.id.clone(), !s.hidden)).collect();
        // f32 Display is the shortest round-trip decimal, so slider values such as 0.3 stay exact.
        frame.layer_opacity = Some(
            layers
                .iter()
                .map(|s| {
                    let opacity = s
                        .opacity
                        .to_string()
                        .parse::<f64>()
                        .expect("f32 displays as decimal");
                    (s.id.clone(), opacity)
                })
                .collect(),
        );
        Ok(())
    }

    /// Inserts the copy after its source and selects it. Returns the copy's index.
    /// With cels the copy is an exposure of the same drawing. Use
    /// `Drawing::duplicate_cel` for a frame with its own drawing.
    pub fn duplicate(&mut self, index: usize) -> Result<usize, String> {
        self.check(index)?;
        let source = &self.frames[index];
        let name = format!("{} copy", source.name);
        if self.frames.len() >= MAX_FRAMES
            || self.entries() + source.entries() > MAX_ENTRIES
            || name.len() > MAX_TEXT
        {
            return Err("The timeline frame, override or name limit is reached".into());
        }
        let frame = Frame {
            id: Uuid::new_v4().to_string(),
            name,
            ..source.clone()
        };
        self.frames.insert(index + 1, frame);
        self.current_frame = index + 1;
        Ok(index + 1)
    }

    pub fn reorder(&mut self, from: usize, to: usize) -> Result<(), String> {
        self.check(from)?;
        self.check(to)?;
        let frame = self.frames.remove(from);
        self.frames.insert(to, frame);
        let current = self.current_frame;
        // The selection follows its frame, as in the web editor.
        self.current_frame = if current == from {
            to
        } else if from < current && to >= current {
            current - 1
        } else if from > current && to <= current {
            current + 1
        } else {
            current
        };
        Ok(())
    }

    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        self.check(index)?;
        if self.frames.len() == 1 {
            return Err("A timeline keeps at least one frame".into());
        }
        self.frames.remove(index);
        // The web editor keeps the index, which then selects the following frame.
        self.current_frame = self.current_frame.min(self.frames.len() - 1);
        Ok(())
    }

    fn shown(&self, f: &Frame) -> f64 {
        if f.duration > 0. {
            f.duration
        } else {
            1000. / self.fps
        }
    }

    /// Milliseconds the frame is shown, including the fps default.
    pub fn duration(&self, index: usize) -> Option<f64> {
        self.frames.get(index).map(|f| self.shown(f))
    }

    /// Zero restores the fps default.
    pub fn set_duration(&mut self, index: usize, ms: f64) -> Result<(), String> {
        self.check(index)?;
        check_duration(ms)?;
        self.frames[index].duration = ms;
        Ok(())
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn set_fps(&mut self, fps: f64) -> Result<(), String> {
        check_fps(fps)?;
        self.fps = fps;
        Ok(())
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    pub fn current(&self) -> usize {
        self.current_frame
    }

    pub fn set_current(&mut self, index: usize) -> Result<(), String> {
        self.check(index)?;
        self.current_frame = index;
        Ok(())
    }

    /// Milliseconds for one pass through every frame.
    pub fn total_time(&self) -> f64 {
        self.frames.iter().map(|f| self.shown(f)).sum()
    }

    /// The frame shown `ms` after playback starts at frame zero.
    pub fn frame_at(&self, ms: f64) -> Result<usize, String> {
        if !(ms.is_finite() && ms >= 0.) {
            return Err("Time must be a finite, non-negative number of milliseconds".into());
        }
        let mut t = if self.looping {
            ms % self.total_time()
        } else {
            ms
        };
        for (i, f) in self.frames.iter().enumerate() {
            t -= self.shown(f);
            if t < 0. {
                return Ok(i);
            }
        }
        // A finished animation that does not loop holds its last frame.
        Ok(self.frames.len() - 1)
    }

    /// Visibility and opacity of a layer in the frame at `index`. Overrides are keyed
    /// by layer ID, so they apply to every cel copy of the layer.
    pub(super) fn layer_state(&self, index: usize, stroke: &Stroke) -> (bool, f32) {
        let frame = &self.frames[index];
        // Layers without an override keep their own state, as applyFrame does.
        let visible = frame
            .layer_visibility
            .get(&stroke.id)
            .copied()
            .unwrap_or(!stroke.hidden);
        let opacity = frame
            .layer_opacity
            .as_ref()
            .and_then(|o| o.get(&stroke.id))
            .map_or(stroke.opacity, |&o| o as f32);
        (visible, opacity)
    }

    /// Opaque RGBA on white paper. The drawing is not modified.
    pub fn render(&self, d: &Drawing, index: usize) -> Result<Vec<u8>, String> {
        if d.has_pending() {
            return Err(PENDING.into());
        }
        self.check(index)?;
        let layers = d.frame_layers(self, index)?;
        let mut rgba = vec![255; d.pixels.len()];
        let clip = [0, 0, d.width as usize, d.height as usize];
        for stroke in layers {
            let (visible, opacity) = self.layer_state(index, stroke);
            if visible {
                stroke.composite(&mut rgba, d.width, clip, opacity);
            }
        }
        Ok(rgba)
    }

    fn gif_delays(&self, d: &Drawing) -> Result<Vec<Delay>, String> {
        if d.has_pending() {
            return Err(PENDING.into());
        }
        if self.frames.len() as u64 * u64::from(d.width) * u64::from(d.height)
            > MAX_ANIMATION_PIXELS
        {
            return Err("Animation is too large for GIF export".into());
        }
        self.frames
            .iter()
            .map(|f| {
                let centiseconds = (self.shown(f) / 10.).round();
                // Browsers play 0 and 1 centisecond delays as 100 ms.
                if centiseconds < 2. {
                    return Err("GIF frames must last at least 20 ms".to_string());
                }
                Ok(Delay::from_numer_denom_ms(centiseconds as u32 * 10, 1))
            })
            .collect()
    }

    pub fn gif(&self, d: &Drawing) -> Result<Vec<u8>, String> {
        let delays = self.gif_delays(d)?;
        let mut out = Vec::new();
        // gif's recommended speed. The default of 1 quantizes a full canvas very slowly.
        let mut encoder = GifEncoder::new_with_speed(&mut out, 10);
        // Without a loop block viewers play once. A finite count of zero means forever.
        if self.looping {
            encoder
                .set_repeat(Repeat::Infinite)
                .map_err(|e| e.to_string())?;
        }
        for (index, delay) in delays.into_iter().enumerate() {
            let rgba = RgbaImage::from_raw(d.width, d.height, self.render(d, index)?)
                .expect("render returns the full canvas");
            encoder
                .encode_frame(image::Frame::from_parts(rgba, 0, 0, delay))
                .map_err(|e| e.to_string())?;
        }
        // The trailer is written when the encoder drops.
        drop(encoder);
        Ok(out)
    }

    /// Exact delays in seconds as (numerator, denominator), as animatedPng writes them.
    fn apng_delays(&self, d: &Drawing) -> Result<Vec<(u16, u16)>, String> {
        if d.has_pending() {
            return Err(PENDING.into());
        }
        if self.frames.len() as u64 * u64::from(d.width) * u64::from(d.height)
            > MAX_ANIMATION_PIXELS
        {
            return Err(APNG_SIZE.into());
        }
        fn gcd(a: u32, b: u32) -> u32 {
            if b == 0 {
                a
            } else {
                gcd(b, a % b)
            }
        }
        self.frames
            .iter()
            .map(|f| {
                let (num, den) = if f.duration > 0. {
                    (f.duration, 1000.)
                } else {
                    (1., self.fps)
                };
                if num.fract() != 0. || den.fract() != 0. {
                    return Err(APNG_TIMING.to_string());
                }
                let (num, den) = (num as u32, den as u32);
                // Durations from 65536 ms are exact only in lowest terms, which the web rejects.
                let common = if num > u32::from(u16::MAX) {
                    gcd(num, den)
                } else {
                    1
                };
                match (u16::try_from(num / common), u16::try_from(den / common)) {
                    (Ok(num), Ok(den)) => Ok((num, den)),
                    _ => Err(APNG_TIMING.to_string()),
                }
            })
            .collect()
    }

    /// Every frame as `render` draws it, in the chunk layout of the web's animatedPng.
    pub fn apng(&self, d: &Drawing) -> Result<Vec<u8>, String> {
        self.apng_within(d, MAX_APNG_BYTES)
    }

    fn apng_within(&self, d: &Drawing, limit: usize) -> Result<Vec<u8>, String> {
        let delays = self.apng_delays(d)?;
        let mut out = Capped {
            bytes: Vec::new(),
            limit,
        };
        let mut encoder = png::Encoder::new(&mut out, d.width, d.height);
        encoder.set_pixel_dims(super::export::pixel_dimensions(d.dpi)?);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        // The first frame doubles as the still image, as on the web. Zero plays means forever.
        encoder
            .set_animated(delays.len() as u32, if self.looping { 0 } else { 1 })
            .map_err(|e| e.to_string())?;
        // Full-canvas replacement keeps nothing of the previous frame.
        encoder
            .set_blend_op(png::BlendOp::Source)
            .map_err(|e| e.to_string())?;
        encoder
            .set_dispose_op(png::DisposeOp::None)
            .map_err(|e| e.to_string())?;
        encoder.validate_sequence(true);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        for (index, (num, den)) in delays.into_iter().enumerate() {
            writer
                .set_frame_delay(num, den)
                .map_err(|e| e.to_string())?;
            // Only one rendered frame is alive at a time.
            writer
                .write_image_data(&self.render(d, index)?)
                .map_err(|e| e.to_string())?;
        }
        writer.finish().map_err(|e| e.to_string())?;
        Ok(out.bytes)
    }
}

// Vec doubling alone could reserve twice the largest allowed file.
struct Capped {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for Capped {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = self.bytes.len() + buf.len();
        if len > self.limit {
            return Err(std::io::Error::other(APNG_SIZE));
        }
        if len > self.bytes.capacity() {
            let target = (self.bytes.capacity() * 2).clamp(len, self.limit);
            self.bytes.reserve_exact(target - self.bytes.len());
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{animated, line, select};
    use super::*;
    use crate::checked::equivalent;
    use crate::Blend;
    use image::codecs::gif::GifDecoder;
    use image::AnimationDecoder;
    use serde_json::json;
    use std::io::{Cursor, Write};

    fn black(d: &mut Drawing) -> usize {
        let rgba = [0, 0, 0, 255].repeat((d.width * d.height) as usize);
        d.add_raster("Paint".into(), rgba).unwrap()
    }

    fn names(t: &Timeline) -> Vec<&str> {
        t.frames.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn new_matches_web_create_timeline() {
        let t = Timeline::new(12.).unwrap();
        t.validate().unwrap();
        let id = t.frames[0].id.clone();
        assert_eq!(
            serde_json::to_value(&t).unwrap(),
            json!({"frames":[{"id":id,"name":"Frame 1","duration":0.0,"layerVisibility":{}}],
                "fps":12.0,"loop":true,"currentFrame":0})
        );
        assert!(Timeline::new(0.).is_err());
        assert!(Timeline::new(f64::NAN).is_err());
        assert!(Timeline::new(241.).is_err());
    }

    #[test]
    fn web_json_round_trips_with_stale_layer_ids() {
        let web = json!({
            "frames":[
                {"id":"f1","name":"Frame 1","duration":0,"layerVisibility":{"gone":false}},
                {"id":"f2","name":"Frame 1 copy","duration":125,"layerVisibility":{"a":true},
                    "layerOpacity":{"a":0.3,"gone":1}}
            ],
            "fps":12,"loop":false,"currentFrame":1,"onionSkin":true
        });
        let t: Timeline = serde_json::from_value(web.clone()).unwrap();
        t.validate().unwrap();
        assert_eq!(t.frames[1].layer_opacity.as_ref().unwrap()["a"], 0.3);
        assert!(equivalent(&serde_json::to_value(&t).unwrap(), &web));
    }

    #[test]
    fn cel_ids_round_trip_but_cel_tables_belong_to_the_document() {
        let frame =
            json!({"id":"f","name":"Frame 1","duration":0,"layerVisibility":{},"celId":"c"});
        let web = json!({"frames":[frame],"fps":12,"loop":true,"currentFrame":0});
        let t: Timeline = serde_json::from_value(web.clone()).unwrap();
        t.validate().unwrap();
        assert_eq!(t.cel_id(0), Some("c"));
        assert!(equivalent(&serde_json::to_value(&t).unwrap(), &web));
        let mut with_cels = web;
        with_cels["cels"] = json!({});
        assert!(serde_json::from_value::<Timeline>(with_cels).is_err());
    }

    #[test]
    fn draft_round_trips_optional_fields() {
        let mut d = Drawing::new(2, 2).unwrap();
        black(&mut d);
        let mut t = Timeline::new(24.).unwrap();
        t.duplicate(0).unwrap();
        t.capture(1, &d).unwrap();
        t.duplicate(0).unwrap();
        assert_eq!(t.frames[0].layer_opacity, None);
        assert!(t.frames[2].layer_opacity.is_some());
        // A cel ID after an absent opacity table would shift positional fields.
        let mut celled = t.clone();
        for f in &mut celled.frames {
            f.cel_id = Some("c".into());
        }
        for mut t in [t, celled] {
            for onion in [None, Some(false)] {
                t.onion_skin = onion;
                let mut bytes = Vec::new();
                rmp_serde::encode::write_named(&mut bytes, &t).unwrap();
                assert_eq!(rmp_serde::from_slice::<Timeline>(&bytes).unwrap(), t);
            }
        }
    }

    #[test]
    fn frame_edits_follow_web_selection_rules() {
        let mut t = Timeline::new(12.).unwrap();
        assert_eq!(t.duplicate(0).unwrap(), 1);
        assert_eq!(t.duplicate(1).unwrap(), 2);
        assert_eq!(t.current(), 2);
        assert_eq!(names(&t), ["Frame 1", "Frame 1 copy", "Frame 1 copy copy"]);
        let ids: HashSet<_> = t.frames.iter().map(|f| f.id.clone()).collect();
        assert_eq!(ids.len(), 3);

        t.reorder(2, 0).unwrap();
        assert_eq!(t.current(), 0);
        assert_eq!(names(&t), ["Frame 1 copy copy", "Frame 1", "Frame 1 copy"]);
        t.set_current(2).unwrap();
        t.reorder(0, 2).unwrap();
        assert_eq!(t.current(), 1);
        t.set_current(0).unwrap();
        t.reorder(2, 0).unwrap();
        assert_eq!(t.current(), 1);
        assert_eq!(names(&t), ["Frame 1 copy copy", "Frame 1", "Frame 1 copy"]);
        t.reorder(1, 1).unwrap();
        assert_eq!(t.current(), 1);
        assert!(t.reorder(0, 3).is_err());
        assert!(t.set_current(3).is_err());

        t.delete(2).unwrap();
        assert_eq!(t.current(), 1);
        t.delete(1).unwrap();
        assert_eq!(t.current(), 0);
        assert_eq!(names(&t), ["Frame 1 copy copy"]);
        assert!(t.delete(0).is_err());
        assert!(t.delete(5).is_err());
        t.validate().unwrap();
    }

    #[test]
    fn creation_is_bounded() {
        let mut t = Timeline::new(12.).unwrap();
        while t.frame_count() < MAX_FRAMES {
            t.duplicate(0).unwrap();
        }
        assert!(t.duplicate(0).is_err());
        t.validate().unwrap();

        let mut t = Timeline::new(12.).unwrap();
        t.frames[0].name = "x".repeat(124);
        assert!(t.duplicate(0).is_err());
        t.frames[0].name = "Frame 1".into();
        assert!(t.set_fps(0.5).is_err());
        assert!(t.set_duration(0, -1.).is_err());
        assert!(t.set_duration(0, f64::INFINITY).is_err());
        assert!(t.set_duration(1, 10.).is_err());

        t.frames[0].layer_visibility = (0..MAX_ENTRIES).map(|i| (i.to_string(), true)).collect();
        t.validate().unwrap();
        assert!(t.duplicate(0).is_err());
        let mut d = Drawing::new(2, 2).unwrap();
        black(&mut d);
        t.frames.push(Frame {
            id: "other".into(),
            ..Timeline::new(12.).unwrap().frames[0].clone()
        });
        assert!(t.capture(1, &d).is_err());
    }

    #[test]
    fn validate_rejects_corrupt_timelines() {
        let base = Timeline::new(12.).unwrap();
        let cases: &[fn(&mut Timeline)] = &[
            |t| t.frames.clear(),
            |t| t.current_frame = 1,
            |t| t.fps = 0.,
            |t| t.fps = f64::NAN,
            |t| t.frames.push(t.frames[0].clone()),
            |t| t.frames[0].id.clear(),
            |t| t.frames[0].name = "x".repeat(129),
            |t| t.frames[0].duration = -1.,
            |t| t.frames[0].duration = f64::NAN,
            |t| {
                t.frames[0].layer_visibility.insert(String::new(), true);
            },
            |t| t.frames[0].layer_opacity = Some(BTreeMap::from([("a".into(), 1.5)])),
            |t| t.frames[0].layer_opacity = Some(BTreeMap::from([("a".into(), f64::NAN)])),
            |t| t.frames[0].layer_opacity = Some(BTreeMap::from([("x".repeat(129), 1.)])),
            |t| {
                t.frames[0].layer_visibility =
                    (0..=MAX_ENTRIES).map(|i| (i.to_string(), true)).collect()
            },
            |t| t.frames[0].cel_id = Some(String::new()),
            |t| t.frames[0].cel_id = Some("__proto__".into()),
            |t| t.frames[0].cel_id = Some("x".repeat(129)),
            |t| {
                let mut f = t.frames[0].clone();
                f.id = "mixed".into();
                f.cel_id = Some("c".into());
                t.frames.push(f);
            },
        ];
        for case in cases {
            let mut t = base.clone();
            case(&mut t);
            assert!(t.validate().is_err());
        }
    }

    #[test]
    fn timing_matches_web_playback() {
        let mut t = Timeline::new(10.).unwrap();
        t.duplicate(0).unwrap();
        t.set_duration(1, 250.).unwrap();
        assert_eq!(t.duration(0), Some(100.));
        assert_eq!(t.duration(1), Some(250.));
        assert_eq!(t.duration(2), None);
        assert_eq!(t.total_time(), 350.);
        for (ms, frame) in [
            (0., 0),
            (99.9, 0),
            (100., 1),
            (349., 1),
            (350., 0),
            (450., 1),
        ] {
            assert_eq!(t.frame_at(ms).unwrap(), frame, "{ms}");
        }
        t.set_looping(false);
        assert_eq!(t.frame_at(350.).unwrap(), 1);
        assert_eq!(t.frame_at(1e12).unwrap(), 1);
        for ms in [-1., f64::NAN, f64::INFINITY] {
            assert!(t.frame_at(ms).is_err());
        }
        t.set_duration(1, 0.).unwrap();
        t.set_fps(4.).unwrap();
        assert_eq!(t.total_time(), 500.);
    }

    #[test]
    fn frames_render_overrides_without_touching_the_drawing() {
        let mut d = Drawing::new(4, 4).unwrap();
        let layer = black(&mut d);
        let mut t = Timeline::new(12.).unwrap();
        t.capture(0, &d).unwrap();
        d.set_layer_style(layer, 0.5, Blend::Normal).unwrap();
        t.duplicate(0).unwrap();
        t.capture(1, &d).unwrap();
        d.toggle_layer(layer).unwrap();
        t.duplicate(1).unwrap();
        t.capture(2, &d).unwrap();
        let id = d.layer_id(layer).unwrap().to_owned();
        assert_eq!(
            serde_json::to_value(&t.frames[1]).unwrap()["layerOpacity"],
            json!({ id.as_str(): 0.5 })
        );
        assert_eq!(
            serde_json::to_value(&t.frames[2]).unwrap()["layerVisibility"],
            json!({ id.as_str(): false })
        );

        let before = (d.pixels().to_vec(), d.revision());
        assert_eq!(t.render(&d, 0).unwrap(), [0, 0, 0, 255].repeat(16));
        assert_eq!(t.render(&d, 1).unwrap(), [128, 128, 128, 255].repeat(16));
        assert_eq!(t.render(&d, 2).unwrap(), vec![255; 64]);
        assert!(t.render(&d, 3).is_err());
        assert_eq!((d.pixels().to_vec(), d.revision()), before);
        assert_eq!(d.layer_visible(layer), Some(false));
        assert_eq!(d.layer_opacity(layer), Some(0.5));

        d.set_layer_style(layer, 0.3, Blend::Normal).unwrap();
        t.capture(0, &d).unwrap();
        assert_eq!(t.frames[0].layer_opacity.as_ref().unwrap()[&id], 0.3);

        d.delete_layer(layer).unwrap();
        t.validate().unwrap();
        assert_eq!(t.render(&d, 1).unwrap(), vec![255; 64]);

        d.begin(1., 1., 1.);
        assert!(t.render(&d, 0).is_err());
        assert!(t.gif(&d).is_err());
    }

    #[test]
    fn frames_without_overrides_match_the_live_canvas() {
        let mut d = Drawing::new(16, 16).unwrap();
        d.begin(2., 2., 1.);
        d.push(12., 10., 0.6);
        assert!(d.end());
        d.set_layer_style(0, 0.25, Blend::Multiply).unwrap();
        let rgba: Vec<u8> = (0..16 * 16 * 4).map(|i| (i * 7 % 256) as u8).collect();
        let paint = d.add_raster("Paint".into(), rgba).unwrap();
        d.set_layer_style(paint, 0.6, Blend::Screen).unwrap();
        d.begin(14., 1., 1.);
        d.push(1., 14., 1.);
        assert!(d.end());
        d.toggle_layer(2).unwrap();

        let mut t = Timeline::new(12.).unwrap();
        assert_eq!(t.render(&d, 0).unwrap(), d.pixels());
        t.capture(0, &d).unwrap();
        assert_eq!(t.render(&d, 0).unwrap(), d.pixels());
    }

    #[test]
    fn gif_plays_each_frame_for_its_duration() {
        let mut d = Drawing::new(4, 4).unwrap();
        let layer = black(&mut d);
        let mut t = Timeline::new(10.).unwrap();
        t.capture(0, &d).unwrap();
        d.toggle_layer(layer).unwrap();
        t.duplicate(0).unwrap();
        t.capture(1, &d).unwrap();
        t.set_duration(1, 200.).unwrap();

        let gif = t.gif(&d).unwrap();
        assert!(gif.windows(11).any(|w| w == b"NETSCAPE2.0"));
        let frames = GifDecoder::new(Cursor::new(&gif[..]))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        let delays: Vec<_> = frames
            .iter()
            .map(|f| {
                let (numer, denom) = f.delay().numer_denom_ms();
                numer / denom
            })
            .collect();
        assert_eq!(delays, [100, 200]);
        assert!(frames[0]
            .buffer()
            .pixels()
            .all(|p| p.0[0] < 32 && p.0[3] == 255));
        assert!(frames[1]
            .buffer()
            .pixels()
            .all(|p| p.0[0] > 223 && p.0[3] == 255));

        t.set_looping(false);
        let once = t.gif(&d).unwrap();
        assert!(!once.windows(11).any(|w| w == b"NETSCAPE2.0"));

        t.set_fps(240.).unwrap();
        assert!(t.gif(&d).is_err());
    }

    // Every chunk's type and payload, after checking its CRC.
    fn chunks(file: &[u8]) -> Vec<(String, &[u8])> {
        assert_eq!(file[..8], *b"\x89PNG\r\n\x1a\n");
        let mut rest = &file[8..];
        let mut found = Vec::new();
        while !rest.is_empty() {
            let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let crc = u32::from_be_bytes(rest[8 + len..12 + len].try_into().unwrap());
            assert_eq!(crc32fast::hash(&rest[4..8 + len]), crc);
            let kind = String::from_utf8(rest[4..8].to_vec()).unwrap();
            found.push((kind, &rest[8..8 + len]));
            rest = &rest[12 + len..];
        }
        found
    }

    // The 26-byte fcTL payload animatedPng writes for a full-canvas frame.
    fn web_control(sequence: u32, size: u32, num: u16, den: u16) -> Vec<u8> {
        let mut payload = Vec::new();
        for field in [sequence, size, size, 0, 0] {
            payload.extend(field.to_be_bytes());
        }
        for field in [num, den] {
            payload.extend(field.to_be_bytes());
        }
        payload.extend([0, 0]);
        payload
    }

    type Decoded = (png::AnimationControl, Vec<(png::FrameControl, Vec<u8>)>);

    fn apng_frames(file: &[u8]) -> Decoded {
        let mut reader = png::Decoder::new(Cursor::new(file)).read_info().unwrap();
        let info = reader.info();
        assert_eq!(
            (info.color_type, info.bit_depth),
            (png::ColorType::Rgba, png::BitDepth::Eight)
        );
        let control = info.animation_control.unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let mut frames = Vec::new();
        for _ in 0..control.num_frames {
            reader.next_frame(&mut buf).unwrap();
            frames.push((reader.info().frame_control.unwrap(), buf.clone()));
        }
        assert!(reader.next_frame(&mut buf).is_err());
        (control, frames)
    }

    fn first_delay(file: &[u8]) -> (u16, u16) {
        let control = apng_frames(file).1[0].0;
        (control.delay_num, control.delay_den)
    }

    #[test]
    fn apng_matches_web_chunks_timing_and_pixels() {
        let mut d = Drawing::new(4, 4).unwrap();
        let layer = black(&mut d);
        let mut t = Timeline::new(10.).unwrap();
        t.capture(0, &d).unwrap();
        d.set_layer_style(layer, 0.5, Blend::Normal).unwrap();
        t.duplicate(0).unwrap();
        t.capture(1, &d).unwrap();
        t.set_duration(1, 125.).unwrap();
        d.toggle_layer(layer).unwrap();
        t.duplicate(1).unwrap();
        t.capture(2, &d).unwrap();
        t.set_duration(2, 120_000.).unwrap();

        let file = t.apng(&d).unwrap();
        let chunks = chunks(&file);
        let kinds: Vec<&str> = chunks.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            kinds,
            ["IHDR", "acTL", "fcTL", "IDAT", "fcTL", "fdAT", "fcTL", "fdAT", "IEND"]
        );
        assert_eq!(chunks[0].1, [0, 0, 0, 4, 0, 0, 0, 4, 8, 6, 0, 0, 0]);
        assert_eq!(chunks[1].1, [0, 0, 0, 3, 0, 0, 0, 0]);
        let payloads = |kind: &str| -> Vec<Vec<u8>> {
            chunks
                .iter()
                .filter(|(k, _)| k == kind)
                .map(|(_, c)| c.to_vec())
                .collect()
        };
        assert_eq!(
            payloads("fcTL"),
            [
                web_control(0, 4, 1, 10),
                web_control(1, 4, 125, 1000),
                web_control(3, 4, 120, 1)
            ]
        );
        let data_sequence: Vec<_> = payloads("fdAT").iter().map(|c| c[..4].to_vec()).collect();
        assert_eq!(data_sequence, [[0, 0, 0, 2], [0, 0, 0, 4]]);

        let (control, frames) = apng_frames(&file);
        assert_eq!((control.num_frames, control.num_plays), (3, 0));
        for (index, (frame, rgba)) in frames.iter().enumerate() {
            assert_eq!(
                (frame.width, frame.height, frame.x_offset, frame.y_offset),
                (4, 4, 0, 0)
            );
            assert_eq!(
                (frame.dispose_op, frame.blend_op),
                (png::DisposeOp::None, png::BlendOp::Source)
            );
            assert_eq!(*rgba, t.render(&d, index).unwrap());
        }
        // The translucent layer blends into the paper, so every exported pixel is opaque.
        assert_eq!(frames[0].1, [0, 0, 0, 255].repeat(16));
        assert_eq!(frames[1].1, [128, 128, 128, 255].repeat(16));
        assert_eq!(frames[2].1, vec![255; 64]);

        t.set_looping(false);
        assert_eq!(apng_frames(&t.apng(&d).unwrap()).0.num_plays, 1);
    }

    #[test]
    fn apng_delays_are_exact_or_rejected() {
        let mut d = Drawing::new(4, 4).unwrap();
        black(&mut d);
        let mut t = Timeline::new(12.).unwrap();
        assert_eq!(first_delay(&t.apng(&d).unwrap()), (1, 12));
        for (ms, delay) in [
            (20., Some((20, 1000))),
            (65_535., Some((65_535, 1000))),
            (65_536., Some((8192, 125))),
            (600_000., Some((600, 1))),
            (65_537., None),
            (0.5, None),
        ] {
            t.set_duration(0, ms).unwrap();
            match delay {
                Some(delay) => assert_eq!(first_delay(&t.apng(&d).unwrap()), delay, "{ms}"),
                None => assert_eq!(t.apng(&d).err().as_deref(), Some(APNG_TIMING), "{ms}"),
            }
        }
        t.set_duration(0, 0.).unwrap();
        t.set_fps(240.).unwrap();
        assert_eq!(first_delay(&t.apng(&d).unwrap()), (1, 240));
        t.set_fps(29.97).unwrap();
        assert_eq!(t.apng(&d).err().as_deref(), Some(APNG_TIMING));

        t.set_fps(12.).unwrap();
        d.begin(1., 1., 1.);
        assert_eq!(t.apng(&d).err().as_deref(), Some(PENDING));
    }

    #[test]
    fn apng_holds_a_bounded_file() {
        let mut d = Drawing::new(16, 16).unwrap();
        let rgba: Vec<u8> = (0..16 * 16 * 4).map(|i| (i * 7 % 256) as u8).collect();
        d.add_raster("Paint".into(), rgba).unwrap();
        let mut t = Timeline::new(12.).unwrap();
        t.duplicate(0).unwrap();
        let file = t.apng(&d).unwrap();
        assert_eq!(t.apng_within(&d, file.len()).unwrap(), file);
        assert_eq!(
            t.apng_within(&d, file.len() - 1).err().as_deref(),
            Some(APNG_SIZE)
        );

        let mut out = Capped {
            bytes: Vec::new(),
            limit: 100,
        };
        for _ in 0..10 {
            out.write_all(&[7; 9]).unwrap();
        }
        assert!(out.bytes.capacity() <= 100);
        assert!(out.write_all(&[7; 11]).is_err());
        assert_eq!(out.bytes, [7; 90]);

        let big = Drawing::new(4096, 4096).unwrap();
        let mut t = Timeline::new(12.).unwrap();
        while t.frame_count() <= 16 {
            t.duplicate(0).unwrap();
        }
        assert_eq!(t.apng(&big).err().as_deref(), Some(APNG_SIZE));
    }

    type State = (Vec<Stroke>, BTreeMap<String, Vec<Stroke>>, Option<Timeline>);

    fn state(d: &Drawing) -> State {
        (d.strokes.clone(), d.cels.clone(), d.animation().cloned())
    }

    // Compares replayed board pixels, never live ink, with the frame renderer.
    fn shows_current_frame(d: &Drawing) {
        let t = d.animation().unwrap();
        assert_eq!(d.frame_pixels(t.current()).unwrap(), d.pixels());
    }

    #[test]
    fn enable_cels_matches_prepare_cels() {
        let mut d = Drawing::new(16, 16).unwrap();
        assert!(d.enable_cels().is_err());
        line(&mut d, 2.);
        d.capture_frame(100).unwrap();
        d.capture_frame(100).unwrap();
        d.enable_cels().unwrap();
        let t = d.animation().unwrap();
        let id = t.cel_id(0).unwrap().to_owned();
        assert_eq!(t.cel_id(1), Some(id.as_str()));
        assert!(d.cels.is_empty());
        assert_eq!(d.layer_count(), 1);
        let revision = d.revision();
        d.enable_cels().unwrap();
        assert_eq!(d.revision(), revision);
        // A captured frame exposes the drawing on the board.
        assert_eq!(d.capture_frame(100).unwrap(), 2);
        assert_eq!(d.animation().unwrap().cel_id(2), Some(id.as_str()));
        assert!(d.undo() && d.undo());
        assert_eq!(d.animation().unwrap().cel_id(0), None);

        let mut paint = Drawing::new(4, 4).unwrap();
        black(&mut paint);
        paint.capture_frame(100).unwrap();
        paint.enable_cels().unwrap();
        assert!(paint.animation().unwrap().cel_id(0).is_some());
        assert!(paint.undo());
        assert_eq!(paint.animation().unwrap().cel_id(0), None);
        assert_eq!(
            paint.strokes[0].raster.as_deref(),
            Some([0, 0, 0, 255].repeat(16).as_slice())
        );
    }

    #[test]
    fn cels_give_frames_their_own_drawings() {
        let mut d = animated();
        let t = d.animation().unwrap();
        assert_eq!((t.frame_count(), t.current()), (2, 0));
        assert_eq!(t.frame_name(1), Some("Frame 1 copy"));
        let first = t.cel_id(0).unwrap().to_owned();
        let copy = t.cel_id(1).unwrap().to_owned();
        assert_ne!(first, copy);
        assert_eq!(d.cels.keys().collect::<Vec<_>>(), [&copy]);
        // The copy keeps layer and path IDs so per-frame overrides still apply.
        let held = &d.cels[&copy];
        assert_eq!(held.len(), 2);
        assert!(held[0] == d.strokes[0]);
        shows_current_frame(&d);
        assert_ne!(d.frame_pixels(0).unwrap(), d.frame_pixels(1).unwrap());

        select(&mut d, 1);
        assert_eq!(d.layer_count(), 2);
        assert_eq!(d.cels.keys().collect::<Vec<_>>(), [&first]);
        shows_current_frame(&d);

        // Editing the copy leaves the source cel alone.
        d.toggle_layer(0).unwrap();
        select(&mut d, 0);
        assert_eq!(d.layer_visible(0), Some(true));
        select(&mut d, 1);
        assert_eq!(d.layer_visible(0), Some(false));

        // A plain frame duplicate is an exposure of the same cel.
        let mut t = d.animation().unwrap().clone();
        assert_eq!(t.duplicate(1).unwrap(), 2);
        d.set_animation(Some(t)).unwrap();
        assert_eq!(d.animation().unwrap().cel_id(2), Some(copy.as_str()));
        assert_eq!(d.frame_pixels(2).unwrap(), d.frame_pixels(1).unwrap());

        // Copying an inactive frame reads its cel from the table.
        assert_eq!(d.duplicate_cel(0).unwrap(), 1);
        assert_eq!(d.layer_count(), 1);
        assert_eq!(d.cels.len(), 2);
        assert_eq!(d.frame_pixels(1).unwrap(), d.frame_pixels(0).unwrap());
        assert!(d.duplicate_cel(9).is_err());
    }

    #[test]
    fn cel_history_replays_in_order() {
        let mut d = Drawing::new(16, 16).unwrap();
        line(&mut d, 2.);
        d.capture_frame(100).unwrap();
        let mut states = vec![state(&d)];
        d.enable_cels().unwrap();
        states.push(state(&d));
        d.duplicate_cel(0).unwrap();
        states.push(state(&d));
        line(&mut d, 12.);
        states.push(state(&d));
        select(&mut d, 0);
        states.push(state(&d));
        d.delete_layer(0).unwrap();
        states.push(state(&d));
        let mut t = d.animation().unwrap().clone();
        t.delete(1).unwrap();
        d.set_animation(Some(t)).unwrap();
        // No frame shows the copy any more, so its drawing moves into history.
        assert!(d.cels.is_empty());
        assert!(matches!(d.undo.back(), Some(Edit::Cels(..))));
        states.push(state(&d));

        for s in states.iter().rev().skip(1) {
            assert!(d.undo());
            assert!(state(&d) == *s);
            shows_current_frame(&d);
        }
        for s in &states[1..] {
            assert!(d.redo());
            assert!(state(&d) == *s);
            shows_current_frame(&d);
        }
        assert!(!d.redo());
    }

    #[test]
    fn clearing_cels_keeps_the_current_drawing() {
        let mut d = animated();
        select(&mut d, 1);
        let before = state(&d);
        d.clear_frames().unwrap();
        assert!(d.animation().is_none() && d.cels.is_empty());
        assert_eq!(d.layer_count(), 2);
        assert!(d.undo());
        assert!(state(&d) == before);
        shows_current_frame(&d);
    }

    #[test]
    fn apng_exports_every_cel_without_touching_the_document() {
        assert_eq!(
            Drawing::new(4, 4).unwrap().animated_png().err().as_deref(),
            Some(MISSING)
        );
        let mut d = animated();
        let before = state(&d);
        let (revision, undo, pixels) = (d.revision(), d.undo_len(), d.pixels().to_vec());
        d.check_animated_png().unwrap();
        let file = d.animated_png().unwrap();
        assert!(state(&d) == before);
        assert_eq!((d.revision(), d.undo_len()), (revision, undo));
        assert_eq!(d.pixels(), pixels);
        assert_eq!(d.animation().unwrap().current(), 0);

        let (control, frames) = apng_frames(&file);
        assert_eq!(control.num_frames, 2);
        for (index, (frame, rgba)) in frames.iter().enumerate() {
            assert_eq!((frame.delay_num, frame.delay_den), (100, 1000));
            assert_eq!(*rgba, d.frame_pixels(index).unwrap());
        }
        assert_ne!(frames[0].1, frames[1].1);

        // Which cel is on the board does not change the file.
        select(&mut d, 1);
        assert_eq!(d.animated_png().unwrap(), file);
        d.begin(1., 1., 1.);
        assert_eq!(d.check_animated_png().err().as_deref(), Some(PENDING));
        d.cancel();

        // An exposure of the copy's cel repeats its drawing.
        let mut t = d.animation().unwrap().clone();
        t.duplicate(1).unwrap();
        d.set_animation(Some(t)).unwrap();
        let (_, exposed) = apng_frames(&d.animated_png().unwrap());
        assert_eq!(exposed.len(), 3);
        assert_eq!(exposed[0].1, frames[0].1);
        assert_eq!(exposed[1].1, frames[1].1);
        assert_eq!(exposed[2].1, frames[1].1);
    }

    #[test]
    fn host_timelines_cannot_invent_cels() {
        let mut d = animated();
        let before = state(&d);
        let mut web = serde_json::to_value(d.animation().unwrap()).unwrap();
        web["frames"][1]["celId"] = json!("elsewhere");
        assert!(d
            .set_animation(serde_json::from_value(web).unwrap())
            .is_err());
        assert!(state(&d) == before);

        // Pointing the copy's frame at the first cel drops the copy with the edit.
        let mut web = serde_json::to_value(d.animation().unwrap()).unwrap();
        let first = web["frames"][0]["celId"].clone();
        web["frames"][1]["celId"] = first;
        d.set_animation(serde_json::from_value(web).unwrap())
            .unwrap();
        assert!(d.cels.is_empty());
        assert!(d.undo());
        assert!(state(&d) == before);

        let mut plain = Drawing::new(16, 16).unwrap();
        line(&mut plain, 2.);
        plain.capture_frame(100).unwrap();
        plain.capture_frame(100).unwrap();
        let mut web = serde_json::to_value(plain.animation().unwrap()).unwrap();
        web["frames"][0]["celId"] = json!("a");
        web["frames"][1]["celId"] = json!("b");
        assert!(plain
            .set_animation(serde_json::from_value(web.clone()).unwrap())
            .is_err());
        // Frames sharing one cel adopt the board, as prepareCels does.
        web["frames"][1]["celId"] = json!("a");
        plain
            .set_animation(serde_json::from_value(web).unwrap())
            .unwrap();
        assert_eq!(plain.animation().unwrap().cel_id(1), Some("a"));
        assert_eq!(plain.layer_count(), 1);
        assert!(plain.cels.is_empty());
    }

    #[test]
    fn cels_share_the_point_budget() {
        fn zigzag(d: &mut Drawing, samples: usize) -> bool {
            d.begin(1., 1., 1.);
            for i in 0..samples {
                let p = if i % 2 == 0 { 2. } else { 1. };
                d.push(p, p, 1.);
            }
            d.end()
        }
        let mut d = Drawing::new(16, 16).unwrap();
        assert!(zigzag(&mut d, 12_000));
        d.capture_frame(100).unwrap();
        d.enable_cels().unwrap();
        assert_eq!(d.duplicate_cel(0).unwrap(), 1);
        let revision = d.revision();
        assert!(d.duplicate_cel(0).is_err());
        assert_eq!(d.revision(), revision);
        let left = MAX_POINTS - 2 * 12_001;
        assert!(!zigzag(&mut d, left));
        assert!(zigzag(&mut d, left - 1));
        assert_eq!(d.strokes.last().unwrap().points.len(), left);
    }
}

#[cfg(test)]
pub(super) mod fixtures {
    use crate::Drawing;

    pub fn line(d: &mut Drawing, y: f32) {
        d.begin(2., y, 1.);
        d.push(13., y, 1.);
        assert!(d.end());
    }

    pub fn select(d: &mut Drawing, index: usize) {
        let mut t = d.animation().unwrap().clone();
        t.set_current(index).unwrap();
        d.set_animation(Some(t)).unwrap();
    }

    /// 16 px square. Frame 0 holds one line on the board. Its cel copy, frame 1,
    /// holds that line and a second one.
    pub fn animated() -> Drawing {
        let mut d = Drawing::new(16, 16).unwrap();
        line(&mut d, 2.);
        d.capture_frame(100).unwrap();
        d.enable_cels().unwrap();
        d.duplicate_cel(0).unwrap();
        line(&mut d, 12.);
        select(&mut d, 0);
        d
    }
}
