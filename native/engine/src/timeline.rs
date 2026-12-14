//! CROW-275 frame timeline: per-frame layer visibility and opacity over the single
//! artboard, the web AnimationTimeline without cels.
use super::Drawing;
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::ops::RangeInclusive;
use uuid::Uuid;

const MAX_FRAMES: usize = 512;
// Whole timelines are copied into history, so all frames share one override budget.
pub(super) const MAX_ENTRIES: usize = 8192;
// GIF delays are 16-bit centiseconds.
const MAX_DURATION: f64 = 600_000.;
const FPS: RangeInclusive<f64> = 1.0..=240.0;
// Quantizing every frame of a long full-size animation would stall export for minutes.
const MAX_GIF_PIXELS: u64 = 1 << 28;
// Project strings longer than this are rejected by the .crow reader.
const MAX_TEXT: usize = 128;
const INVALID: &str = "Invalid animation timeline";
const MISSING: &str = "Select an existing frame";
const PENDING: &str = "Finish painting before rendering frames";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Timeline {
    frames: Vec<Frame>,
    fps: f64,
    #[serde(rename = "loop")]
    looping: bool,
    current_frame: usize,
    // Kept only for the web editor. Compact drafts store structs as arrays,
    // so a field skipped when absent must stay last.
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
}

impl Frame {
    fn blank(index: usize) -> Self {
        Frame {
            id: Uuid::new_v4().to_string(),
            name: format!("Frame {}", index + 1),
            duration: 0.,
            layer_visibility: BTreeMap::new(),
            layer_opacity: None,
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
    pub fn animated_gif(&self) -> Result<Vec<u8>, String> {
        self.animation().ok_or(MISSING)?.gif(self)
    }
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
                t.frames.push(Frame::blank(i));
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

    pub fn animation(&self) -> Option<&Timeline> {
        self.animation.as_deref()
    }

    pub fn set_animation(&mut self, next: Option<Timeline>) -> Result<(), String> {
        if self.has_pending() {
            return Err(PENDING.into());
        }
        if let Some(ref t) = next {
            t.validate()?;
        }
        if self.animation() != next.as_ref() {
            let previous = std::mem::replace(&mut self.animation, next.map(Box::new));
            self.record(super::Edit::Animation(previous));
        }
        Ok(())
    }
}

impl Timeline {
    pub(super) fn budget(&self) -> usize {
        // Two strings per frame, one bounded key per override and compact scalar overhead.
        64 + self.frames.len() * 288 + self.entries() * 144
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
        let mut ids = HashSet::new();
        for f in &self.frames {
            check_duration(f.duration)?;
            if !text(&f.id)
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

    /// Replace the frame's overrides with every layer's current visibility and opacity.
    pub fn capture(&mut self, index: usize, d: &Drawing) -> Result<(), String> {
        self.check(index)?;
        let others = self.entries() - self.frames[index].entries();
        if others + 2 * d.strokes.len() > MAX_ENTRIES {
            return Err("Timeline layer overrides exceed the limit".into());
        }
        let frame = &mut self.frames[index];
        frame.layer_visibility = d
            .strokes
            .iter()
            .map(|s| (s.id.clone(), !s.hidden))
            .collect();
        // f32 Display is the shortest round-trip decimal, so slider values such as 0.3 stay exact.
        frame.layer_opacity = Some(
            d.strokes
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

    /// Opaque RGBA on white paper. The drawing is not modified.
    pub fn render(&self, d: &Drawing, index: usize) -> Result<Vec<u8>, String> {
        if d.has_pending() {
            return Err(PENDING.into());
        }
        self.check(index)?;
        let frame = &self.frames[index];
        let mut rgba = vec![255; d.pixels.len()];
        let clip = [0, 0, d.width as usize, d.height as usize];
        for stroke in &d.strokes {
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
            if visible {
                stroke.composite(&mut rgba, d.width, clip, opacity);
            }
        }
        Ok(rgba)
    }

    pub fn gif(&self, d: &Drawing) -> Result<Vec<u8>, String> {
        if d.has_pending() {
            return Err(PENDING.into());
        }
        if self.frames.len() as u64 * u64::from(d.width) * u64::from(d.height) > MAX_GIF_PIXELS {
            return Err("Animation is too large for GIF export".into());
        }
        let delays = self
            .frames
            .iter()
            .map(|f| {
                let centiseconds = (self.shown(f) / 10.).round();
                // Browsers play 0 and 1 centisecond delays as 100 ms.
                if centiseconds < 2. {
                    return Err("GIF frames must last at least 20 ms".to_string());
                }
                Ok(Delay::from_numer_denom_ms(centiseconds as u32 * 10, 1))
            })
            .collect::<Result<Vec<_>, _>>()?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked::equivalent;
    use crate::Blend;
    use image::codecs::gif::GifDecoder;
    use image::AnimationDecoder;
    use serde_json::json;
    use std::io::Cursor;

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
    fn web_json_with_cels_is_rejected() {
        let frame = json!({"id":"f","name":"Frame 1","duration":0,"layerVisibility":{}});
        let mut with_cels = json!({"frames":[frame],"fps":12,"loop":true,"currentFrame":0});
        with_cels["cels"] = json!({});
        assert!(serde_json::from_value::<Timeline>(with_cels).is_err());
        let mut cel_frame = frame.clone();
        cel_frame["celId"] = json!("c");
        let timeline = json!({"frames":[cel_frame],"fps":12,"loop":true,"currentFrame":0});
        assert!(serde_json::from_value::<Timeline>(timeline).is_err());
    }

    #[test]
    fn compact_draft_round_trips_optional_fields() {
        let mut d = Drawing::new(2, 2).unwrap();
        black(&mut d);
        let mut t = Timeline::new(24.).unwrap();
        t.duplicate(0).unwrap();
        t.capture(1, &d).unwrap();
        t.duplicate(0).unwrap();
        assert_eq!(t.frames[0].layer_opacity, None);
        assert!(t.frames[2].layer_opacity.is_some());
        for onion in [None, Some(false)] {
            t.onion_skin = onion;
            let bytes = rmp_serde::to_vec(&t).unwrap();
            assert!(!bytes.windows(15).any(|w| w == b"layerVisibility"));
            assert_eq!(rmp_serde::from_slice::<Timeline>(&bytes).unwrap(), t);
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
}
