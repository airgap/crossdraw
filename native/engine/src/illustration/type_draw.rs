use crossdraw_text::{shape, Font, Style, MAX_BYTES};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use tiny_skia::{BlendMode, Color, FillRule, Mask, Paint, Path, PathBuilder, Rect, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

const LIMIT: f32 = 1.0e6;
const SPACING: f32 = 1.0e4;
const MAX_LINES: usize = 10_000;
const MAX_GLYPHS: usize = 100_000;
const MAX_COVERAGE: f64 = 268_435_456.0;
const MAX_AXES: usize = 64;
type Axes = Vec<([u8; 4], f32)>;
const WGHT: [u8; 4] = *b"wght";
const AXIS_KEYS: &[&str] = &["tag", "name", "min", "max", "default", "value"];
const KEYS: &[&str] = &[
    "text",
    "textMode",
    "fontSize",
    "fontFamily",
    "fontWeight",
    "fontStyle",
    "color",
    "textAlign",
    "lineHeight",
    "paragraphSpacing",
    "letterSpacing",
    "wordSpacing",
    "baselineShift",
    "textWidth",
    "textHeight",
    "columns",
    "columnGap",
    "textOrientation",
    "opticalMarginAlignment",
    "fontVariationAxes",
    "openTypeFeatures",
];

// The browser's vertical text renderer draws one scalar per cell, rotating
// all but its East Asian ranges. This differs from OpenType vertical shaping.
fn upright(c: char) -> bool {
    matches!(c as u32,0x4e00..=0x9fff|0x3000..=0x30ff|0xff00..=0xffef|0xac00..=0xd7af)
}

struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y)
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y)
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

fn field<'a>(layer: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    layer.get(key).filter(|v| !v.is_null())
}

fn string<'a>(
    layer: &'a Map<String, Value>,
    key: &str,
    default: Option<&'a str>,
) -> Result<&'a str, String> {
    match field(layer, key) {
        Some(v) => v.as_str().ok_or_else(|| format!("{key} must be a string")),
        None => default.ok_or_else(|| format!("Missing {key}")),
    }
}

fn number(
    layer: &Map<String, Value>,
    key: &str,
    default: Option<f32>,
    range: RangeInclusive<f32>,
) -> Result<f32, String> {
    let value = match field(layer, key) {
        Some(v) => v
            .as_f64()
            .ok_or_else(|| format!("{key} must be a number"))? as f32,
        None => default.ok_or_else(|| format!("Missing {key}"))?,
    };
    if range.contains(&value) {
        Ok(value)
    } else {
        Err(format!("{key} is out of range"))
    }
}

fn neutral(
    layer: &Map<String, Value>,
    key: &str,
    ok: impl Fn(&Value) -> bool,
) -> Result<(), String> {
    match field(layer, key) {
        Some(v) if !ok(v) => Err(format!("Unsupported {key}")),
        _ => Ok(()),
    }
}

fn color(value: &str) -> Result<[f32; 4], String> {
    let invalid = || format!("Unsupported color {value:.16}");
    let hex = value
        .strip_prefix('#')
        .filter(|h| h.len() <= 8)
        .ok_or_else(invalid)?;
    let digits: Vec<u32> = hex
        .chars()
        .map(|c| c.to_digit(16))
        .collect::<Option<_>>()
        .ok_or_else(invalid)?;
    let channels: Vec<u32> = match digits.len() {
        3 | 4 => digits.iter().map(|d| d * 17).collect(),
        6 | 8 => digits.chunks(2).map(|p| p[0] * 16 + p[1]).collect(),
        _ => return Err(invalid()),
    };
    let channel = |i: usize| channels.get(i).map_or(1.0, |&c| c as f32 / 255.0);
    Ok([channel(0), channel(1), channel(2), channel(3)])
}

fn check_transform(layer: &Map<String, Value>) -> Result<(), String> {
    let Some(t) = field(layer, "transform") else {
        return Ok(());
    };
    let t = t.as_object().ok_or("transform must be an object")?;
    if let Some(key) = t.keys().find(|k| {
        !matches!(
            k.as_str(),
            "x" | "y" | "scaleX" | "scaleY" | "rotation" | "skewX" | "skewY"
        )
    }) {
        return Err(format!("Unsupported transform property {key}"));
    }
    for (key, value) in [
        ("scaleX", 1.0),
        ("scaleY", 1.0),
        ("rotation", 0.0),
        ("skewX", 0.0),
        ("skewY", 0.0),
    ] {
        number(t, key, Some(value), value..=value)
            .map_err(|_| format!("Unsupported text transform {key}"))?;
    }
    number(t, "x", Some(0.0), -LIMIT..=LIMIT)?;
    number(t, "y", Some(0.0), -LIMIT..=LIMIT)?;
    Ok(())
}

/// An OpenType tag as the OpenType spec and CSS spell it: exactly four printable ASCII
/// characters, with spaces only as trailing padding.
fn tag(text: &str, what: &str) -> Result<[u8; 4], String> {
    let invalid = || {
        let shown: String = text.chars().take(8).collect();
        format!("Unsupported {what} tag {shown:?}")
    };
    let bytes: [u8; 4] = text.as_bytes().try_into().map_err(|_| invalid())?;
    let printable = bytes.iter().all(|b| (0x20..=0x7e).contains(b));
    let padded = bytes[0] != b' ' && bytes.windows(2).all(|w| w[0] != b' ' || w[1] == b' ');
    if printable && padded {
        Ok(bytes)
    } else {
        Err(invalid())
    }
}

/// `openTypeFeatures` as glyph-paths.ts applies it: every `true` entry turns its feature on
/// in addition to the shaper's defaults. The browser drops `false` entries rather than
/// turning a default such as `kern` or `liga` off, so they request nothing here either.
fn features(layer: &Map<String, Value>) -> Result<Vec<([u8; 4], u32)>, String> {
    let map = match field(layer, "openTypeFeatures") {
        None => return Ok(Vec::new()),
        // An empty list was already accepted as "no features" before features were drawn.
        Some(Value::Array(list)) if list.is_empty() => return Ok(Vec::new()),
        Some(Value::Object(map)) => map,
        Some(_) => return Err("openTypeFeatures must be an object".into()),
    };

    let mut on = Vec::new();
    for (key, value) in map {
        let feature = tag(key, "OpenType feature")?;
        match value {
            Value::Bool(true) => on.push((feature, 1)),
            Value::Bool(false) => {}
            _ => return Err(format!("openTypeFeatures {key} must be true or false")),
        }
    }
    Ok(on)
}

/// `fontVariationAxes` entries exactly as `FontVariationAxis` in document.ts stores them.
/// `min`, `max` and `default` describe the font the browser picked, so they are only
/// checked for consistency; the supplied font's own axis range is enforced when applied.
fn axes(layer: &Map<String, Value>) -> Result<Axes, String> {
    let Some(list) = field(layer, "fontVariationAxes") else {
        return Ok(Vec::new());
    };
    let list = list
        .as_array()
        .ok_or("fontVariationAxes must be an array")?;
    if list.len() > MAX_AXES {
        return Err(format!(
            "fontVariationAxes has more than {MAX_AXES} entries"
        ));
    }
    let mut out: Axes = Vec::with_capacity(list.len());
    for entry in list {
        let entry = entry
            .as_object()
            .ok_or("fontVariationAxes entries must be objects")?;
        if let Some(key) = entry.keys().find(|k| !AXIS_KEYS.contains(&k.as_str())) {
            return Err(format!("Unsupported fontVariationAxes field {key}"));
        }
        let text = field(entry, "tag")
            .and_then(Value::as_str)
            .ok_or("fontVariationAxes tag must be a string")?;
        let axis = tag(text, "font axis")?;
        if field(entry, "name").and_then(Value::as_str).is_none() {
            return Err(format!("fontVariationAxes {text} name must be a string"));
        }
        // JSON numbers are finite, but large ones still overflow f32.
        let number = |key: &str| -> Result<f32, String> {
            let Some(value) = field(entry, key).and_then(Value::as_f64) else {
                return Err(format!("fontVariationAxes {text} {key} must be a number"));
            };
            let value = value as f32;
            if value.is_finite() {
                Ok(value)
            } else {
                Err(format!("fontVariationAxes {text} {key} is not finite"))
            }
        };
        let (min, max) = (number("min")?, number("max")?);
        let (default, value) = (number("default")?, number("value")?);
        if !(min..=max).contains(&default) {
            return Err(format!(
                "fontVariationAxes {text} default is outside its min and max"
            ));
        }
        if !(min..=max).contains(&value) {
            return Err(format!(
                "fontVariationAxes {text} value is outside its min and max"
            ));
        }
        if out.iter().any(|&(t, _)| t == axis) {
            return Err(format!("fontVariationAxes repeats {text}"));
        }
        out.push((axis, value));
    }
    Ok(out)
}

fn wght_axis(bytes: &[u8]) -> Result<Option<ttf_parser::VariationAxis>, String> {
    let face = Face::parse(bytes, 0).map_err(|e| format!("Invalid font: {e}"))?;
    let tag = Tag::from_bytes(&WGHT);
    Ok(face.variation_axes().into_iter().find(|a| a.tag == tag))
}

/// The supplied font and the axis settings that shaping, measuring and drawing all share.
///
/// Like the browser export, a stored `wght` replaces `fontWeight`: it becomes the canvas
/// font weight, rounded as `Math.round` rounds. It drives the regular font's own `wght`
/// axis when it has one. Static fonts only stand for the weights they already represent,
/// 400 for regular and 700 for bold, as `fontWeight` maps them.
///
/// Without a stored `wght`, the canvas font weight is `fontWeight` itself, and the browser
/// sets a variable face's `wght` axis to it rather than leaving the face at its built-in
/// default. So that weight is applied explicitly. If the face cannot represent it, the
/// layer is refused rather than clamped.
///
/// `featured` says whether any OpenType feature is on. The browser's glyph-path renderer
/// adds `fontWeight` as `wght` only when `fontVariationAxes` is stored. Without that list
/// it draws at the face's default `wght`, which canvas does not do. A layer where the two
/// renderers would draw different weights is refused.
fn typeface<'a>(
    layer: &Map<String, Value>,
    regular: &'a [u8],
    bold: &'a [u8],
    featured: bool,
) -> Result<(&'a [u8], Axes), String> {
    let use_bold = match field(layer, "fontWeight") {
        None => false,
        Some(v) if matches!(v.as_str(), Some("normal" | "400")) || v.as_f64() == Some(400.0) => {
            false
        }
        Some(v) if matches!(v.as_str(), Some("bold" | "700")) || v.as_f64() == Some(700.0) => true,
        Some(_) => return Err("Unsupported fontWeight".into()),
    };
    let mut axes = axes(layer)?;
    let Some(index) = axes.iter().position(|&(t, _)| t == WGHT) else {
        let (bytes, weight) = if use_bold {
            (bold, 700.0)
        } else {
            (regular, 400.0)
        };
        if let Some(axis) = wght_axis(bytes)? {
            if featured && field(layer, "fontVariationAxes").is_none() && axis.def_value != weight {
                return Err(format!(
                    "openTypeFeatures without fontVariationAxes draw at the font's default \
                     wght {}, not fontWeight {weight}",
                    axis.def_value
                ));
            }
            if !(axis.min_value..=axis.max_value).contains(&weight) {
                return Err(format!(
                    "fontWeight {weight} is outside the font's wght axis range"
                ));
            }
            axes.push((WGHT, weight));
        }
        return Ok((bytes, axes));
    };
    let weight = (axes[index].1 + 0.5).floor();
    // The browser drops a ctx.font whose weight is not a CSS weight and keeps the old font.
    if !(1.0..=1000.0).contains(&weight) {
        return Err("fontVariationAxes wght is not a CSS font weight".into());
    }
    axes[index].1 = weight;
    let bytes = if wght_axis(regular)?.is_some() || weight == 400.0 {
        regular
    } else if weight == 700.0 {
        bold
    } else {
        return Err(format!(
            "fontVariationAxes wght {weight} needs a regular font with a wght axis"
        ));
    };
    if wght_axis(bytes)?.is_none() {
        axes.remove(index);
    }
    Ok((bytes, axes))
}

fn em_top(face: &Face, size: f32) -> Result<f32, String> {
    let (ascender, descender) = match (face.typographic_ascender(), face.typographic_descender()) {
        (Some(a), Some(d)) if a != 0 || d != 0 => (a, d),
        _ => (face.ascender(), face.descender()),
    };
    let ascender = f32::from(ascender);
    let height = ascender - f32::from(descender);
    if !(height > 0.0 && (0.0..=height).contains(&ascender)) {
        return Err("Font has unusable vertical metrics".into());
    }
    Ok((size * ascender / height * 64.0).round() / 64.0)
}

/// Spaced text is drawn one scalar value at a time, which only matches the browser
/// where no character combines, joins, reorders or changes shape with its neighbours.
fn plain(c: char) -> bool {
    matches!(c as u32,
        0x20..=0x7e | 0xa0..=0xac | 0xae..=0x24f | 0x370..=0x3ff | 0x400..=0x482 |
        0x48a..=0x52f | 0x1e00..=0x1fff | 0x2010..=0x2027 | 0x2030..=0x205e |
        0x20a0..=0x20c0 | 0x2100..=0x214f | 0x2190..=0x22ff)
}

/// Matches `advance` in text-layout.ts, used for area line breaking.
fn extent(measured: f64, spaces: usize, chars: usize, word: f32, letter: f32) -> f64 {
    measured + f64::from(word) * spaces as f64 + f64::from(letter) * chars.saturating_sub(1) as f64
}

/// Pen offsets from the line start for each scalar value in `slice`. The browser places
/// space-separated runs by their shaped width, but advances within a run by each
/// character's standalone width, so both measurements are needed to match it.
fn pens(
    slice: &str,
    letter: f32,
    word: f32,
    justify: f32,
    mut measure: impl FnMut(&str) -> Result<f32, String>,
) -> Result<Vec<(usize, f32)>, String> {
    let split = word != 0.0 || justify != 0.0;
    let parts: Vec<&str> = if split {
        slice.split(' ').collect()
    } else {
        vec![slice]
    };
    let space = if split { measure(" ")? + word } else { 0.0 };
    let mut out = Vec::new();
    let (mut start, mut offset) = (0f32, 0usize);
    let mut buf = [0u8; 4];
    for part in parts {
        let mut pen = start;
        for (i, c) in part.char_indices() {
            out.push((offset + i, pen));
            pen += measure(c.encode_utf8(&mut buf))? + letter;
        }
        if split {
            let size = if part.is_empty() {
                0.0
            } else {
                measure(part)? + part.chars().count().saturating_sub(1) as f32 * letter
            };
            let letters = if part.is_empty() { 1.0 } else { 2.0 };
            start += size + space + justify + letters * letter;
        }
        offset += part.len() + 1;
    }
    Ok(out)
}

/// One text layer's laid-out glyphs, shaped once and shared by every output.
pub(super) struct PlacedOutlines<'a> {
    /// Glyph outlines in font units with y up, each stored once per layer.
    pub(super) paths: &'a [Path],
    /// Index into `paths` and the glyph origin on the page. Each outline maps to the page
    /// through `Transform::from_row(scale, 0, 0, -scale, x, y)`.
    pub(super) placed: &'a [(usize, f32, f32)],
    pub(super) scale: f32,
    /// Area text box, in page pixels.
    pub(super) clip: Option<Rect>,
    /// Straight RGB from 0 to 1.
    pub(super) color: [f32; 3],
    /// Text color alpha times layer opacity, above zero.
    pub(super) alpha: f32,
}

/// Receives the outlines `trace_outlines` lays out. Called at most once per text layer.
pub(super) trait OutlineSink {
    fn outlines(&mut self, run: PlacedOutlines<'_>) -> Result<(), String>;
}

struct PixmapOutlines<'p>(&'p mut tiny_skia::Pixmap, BlendMode);

impl OutlineSink for PixmapOutlines<'_> {
    fn outlines(&mut self, run: PlacedOutlines<'_>) -> Result<(), String> {
        let pixmap = &mut *self.0;
        let mask = if let Some(rect) = run.clip {
            let mut mask =
                Mask::new(pixmap.width(), pixmap.height()).ok_or("Cannot allocate text clip")?;
            mask.fill_path(
                &PathBuilder::from_rect(rect),
                FillRule::Winding,
                true,
                Transform::identity(),
            );
            Some(mask)
        } else {
            None
        };
        let mut paint = Paint {
            anti_alias: true,
            blend_mode: self.1,
            ..Paint::default()
        };
        let [r, g, b] = run.color;
        paint.set_color(Color::from_rgba(r, g, b, run.alpha).ok_or("Invalid text color")?);
        for &(path, dx, dy) in run.placed {
            pixmap.fill_path(
                &run.paths[path],
                &paint,
                FillRule::Winding,
                Transform::from_row(run.scale, 0.0, 0.0, -run.scale, dx, dy),
                mask.as_ref(),
            );
        }
        Ok(())
    }
}

pub(super) fn paint(
    pixmap: &mut tiny_skia::Pixmap,
    layer: &serde_json::Value,
    (x, y): (f32, f32),
    opacity: f32,
    blend_mode: BlendMode,
    regular: &[u8],
    bold: &[u8],
) -> Result<(), String> {
    let page = (pixmap.width(), pixmap.height());
    let mut sink = PixmapOutlines(pixmap, blend_mode);
    trace_outlines(page, layer, x, y, opacity, regular, bold, &mut sink)
}

/// Validates and lays out a text layer on a `page` of the given pixel size, then hands the
/// visible glyph outlines to `sink`. Glyphs wholly outside the page or text box are culled.
#[allow(clippy::too_many_arguments)]
pub(super) fn trace_outlines(
    page: (u32, u32),
    layer: &serde_json::Value,
    x: f32,
    y: f32,
    opacity: f32,
    regular: &[u8],
    bold: &[u8],
    sink: &mut dyn OutlineSink,
) -> Result<(), String> {
    super::fields(layer, KEYS)?;
    let layer = layer.as_object().ok_or("Text layer must be an object")?;
    if !(x.abs() <= LIMIT && y.abs() <= LIMIT) {
        return Err("Invalid text origin".into());
    }
    if !(0.0..=1.0).contains(&opacity) {
        return Err("Invalid text opacity".into());
    }
    if string(layer, "type", None)? != "text" {
        return Err("Layer is not a text layer".into());
    }
    check_transform(layer)?;
    neutral(layer, "blendMode", |v| v.as_str() == Some("normal"))?;
    neutral(layer, "fontStyle", |v| v.as_str() == Some("normal"))?;
    let vertical = match string(layer, "textOrientation", Some("horizontal"))? {
        "horizontal" => false,
        "vertical" => true,
        _ => return Err("Unsupported textOrientation".into()),
    };
    neutral(layer, "opticalMarginAlignment", |v| {
        v.as_bool() == Some(false)
    })?;
    if string(layer, "fontFamily", None)? != "sans-serif" {
        return Err("Unsupported fontFamily".into());
    }
    let features = features(layer)?;
    let (bytes, axes) = typeface(layer, regular, bold, !features.is_empty())?;

    if vertical && (!features.is_empty() || axes.iter().any(|(axis, _)| *axis != WGHT)) {
        return Err("Vertical text only supports the weight axis and default features".into());
    }
    let text = string(layer, "text", None)?;
    if text.len() > MAX_BYTES {
        return Err("Text exceeds 64 KiB".into());
    }
    if let Some(c) = text
        .chars()
        .find(|&c| (c.is_control() && c != '\n') || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(format!("Unsupported control character U+{:04X}", c as u32));
    }
    let rgba = color(string(layer, "color", None)?)?;
    let align = string(layer, "textAlign", Some("left"))?;
    if !matches!(align, "left" | "center" | "right" | "justify") {
        return Err("Unsupported textAlign".into());
    }
    let mode = string(layer, "textMode", Some("point"))?;
    if !matches!(mode, "point" | "area") {
        return Err("Unsupported textMode".into());
    }
    let size = number(layer, "fontSize", None, 1.0..=4096.0)?;
    let line_height = size * number(layer, "lineHeight", Some(1.4), 0.1..=10.0)?;
    let letter = number(layer, "letterSpacing", Some(0.0), -SPACING..=SPACING)?;
    // A value that rounds to zero in f32 still makes the browser bypass shaping.
    let spaced = field(layer, "letterSpacing")
        .and_then(Value::as_f64)
        .is_some_and(|v| v != 0.0);
    if let Some(c) = text
        .chars()
        .find(|&c| !vertical && spaced && c != '\n' && !plain(c))
    {
        return Err(format!(
            "letterSpacing is unsupported for U+{:04X}",
            c as u32
        ));
    }
    let word = number(layer, "wordSpacing", Some(0.0), -SPACING..=SPACING)?;
    let shift = number(layer, "baselineShift", Some(0.0), -LIMIT..=LIMIT)?;
    let text_width = number(layer, "textWidth", Some(0.0), 0.0..=LIMIT)?;
    let text_height = number(
        layer,
        "textHeight",
        Some(if vertical { 1000. } else { 0. }),
        0.0..=LIMIT,
    )?;
    let gap = number(layer, "columnGap", Some(16.0), -LIMIT..=LIMIT)?;
    // layoutText in text-layout.ts places every line, including the first line of each
    // paragraph, on the plain lineHeight grid and never reads paragraphSpacing. The value
    // is validated like the other metrics but, as in the browser export, adds no space.
    number(layer, "paragraphSpacing", Some(0.0), -LIMIT..=LIMIT)?;
    let columns = match field(layer, "columns") {
        None => 1,
        Some(v) => v
            .as_u64()
            .filter(|c| (1..=64).contains(c))
            .ok_or("Unsupported columns")? as usize,
    };
    let area = mode == "area" && text_width > 0.0;
    let columns = if area && !vertical { columns } else { 1 };
    let width = if area {
        (text_width - (columns - 1) as f32 * gap) / columns as f32
    } else {
        0.0
    };
    if area && width <= 0.0 {
        return Err("Text columns leave no width".into());
    }
    let max_lines = if area && text_height > 0.0 {
        ((text_height / line_height).floor() as usize).clamp(1, MAX_LINES + 1)
    } else {
        usize::MAX
    };
    let visible_lines = columns.saturating_mul(max_lines);

    let mut face = Face::parse(bytes, 0).map_err(|e| format!("Invalid font: {e}"))?;
    // One axis list drives shaping and measuring (through `fonts`) and the outlines and
    // vertical metrics read from `face`. `Font::new` rejects axes the font lacks and
    // values outside the font's own range.
    let fonts = [Font::new(bytes, 0, &axes)?];
    for &(axis, value) in &axes {
        face.set_variation(Tag::from_bytes(&axis), value)
            .ok_or("Unsupported variable font")?;
    }
    let upem = face.units_per_em();
    if upem == 0 {
        return Err("Font has no units per em".into());
    }
    let scale = size / f32::from(upem);
    let ascent = em_top(&face, size)?;
    let style = Style {
        size_px: size,
        line_height_px: line_height,
        vertical: false,
        language: None,
        features: &features,
    };

    let mut paragraphs = Vec::new();
    let mut offset = 0;
    for part in text.split('\n') {
        paragraphs.push(offset..offset + part.len());
        offset += part.len() + 1;
    }
    let mut lines: Vec<(Range<usize>, bool)> = Vec::new();
    if area && !vertical {
        let n = text.len();
        let mut own = vec![0f64; n];
        for g in shape(text, &fonts, &style)?
            .iter()
            .flat_map(|l| &l.runs)
            .flat_map(|r| &r.glyphs)
        {
            *own.get_mut(g.cluster).ok_or("Glyph cluster out of range")? += f64::from(g.advance);
        }
        let mut advance = vec![0f64; n + 1];
        let mut spaces = vec![0usize; n + 1];
        let mut scalars = vec![0usize; n + 1];
        for (i, &b) in text.as_bytes().iter().enumerate() {
            advance[i + 1] = advance[i] + own[i];
            spaces[i + 1] = spaces[i] + usize::from(b == b' ');
            scalars[i + 1] = scalars[i] + usize::from(b & 0xc0 != 0x80);
        }
        let measure = |s: usize, e: usize| {
            extent(
                advance[e] - advance[s],
                spaces[e] - spaces[s],
                scalars[e] - scalars[s],
                word,
                letter,
            )
        };
        'paragraphs: for p in paragraphs {
            let (mut start, mut end) = (p.start, p.start);
            for part in text[p.clone()].split(' ') {
                let next = end + part.len();
                if end > start && measure(start, next) > f64::from(width) {
                    lines.push((start..end - 1, false));
                    start = end;
                    if lines.len() >= visible_lines || lines.len() > MAX_LINES {
                        break 'paragraphs;
                    }
                }
                end = next + 1;
            }
            lines.push((start..p.end, true));
            if lines.len() >= visible_lines || lines.len() > MAX_LINES {
                break;
            }
        }
    } else {
        lines = paragraphs.into_iter().map(|r| (r, true)).collect();
    }
    if lines.len() > MAX_LINES {
        return Err("Text has too many lines".into());
    }

    if area && vertical && text_height == 0. {
        return Ok(());
    }
    let clip = if area && text_height > 0.0 {
        Some(Rect::from_xywh(x, y, text_width, text_height).ok_or("Invalid text area")?)
    } else {
        None
    };
    let (mut vl, mut vt) = (0f32, 0f32);
    let (mut vr, mut vb) = (page.0 as f32, page.1 as f32);
    if let Some(c) = clip {
        (vl, vt, vr, vb) = (
            c.left().max(vl),
            c.top().max(vt),
            c.right().min(vr),
            c.bottom().min(vb),
        );
    }

    let mut paths: Vec<Path> = Vec::new();
    let mut outlines: HashMap<(u16, bool), Option<usize>> = HashMap::new();
    let mut placed: Vec<(usize, f32, f32)> = Vec::new();
    type GlyphCell = (Vec<(u32, f32, f32)>, f32);
    let mut cells: HashMap<char, GlyphCell> = HashMap::new();
    let (mut glyph_count, mut coverage) = (0usize, 0f64);
    for (index, (range, last)) in lines.iter().enumerate() {
        let column = index / max_lines;
        let top = (index % max_lines) as f32 * line_height - shift;
        let slice = &text[range.clone()];
        let mut glyphs = Vec::new();
        let (mut extra, mut gaps, mut natural) = (0f32, 0usize, 0f32);
        let mut prev: Option<usize> = None;
        if !vertical {
            for line in shape(slice, &fonts, &style)? {
                natural += line.advance;
                if spaced {
                    continue;
                }
                for g in line.runs.iter().flat_map(|r| &r.glyphs) {
                    if let Some(p) = prev.filter(|&p| p != g.cluster) {
                        if slice.as_bytes().get(p) == Some(&b' ') {
                            extra += word;
                            gaps += 1;
                        }
                    }
                    prev = Some(g.cluster);
                    glyphs.push((g.id, g.cluster, g.x + extra, g.y, gaps));
                }
            }
        }
        let spaces = slice.bytes().filter(|&b| b == b' ').count();
        let natural = natural
            + word * spaces as f32
            + letter * slice.chars().count().saturating_sub(1) as f32;
        let slack = width - natural;
        let justify = if align == "justify" && !last && spaces > 0 {
            slack.max(0.0) / spaces as f32
        } else {
            0.0
        };
        if spaced || vertical {
            let measure = |s: &str, cells: &mut HashMap<char, GlyphCell>| -> Result<f32, String> {
                let mut it = s.chars();
                let (Some(c), None) = (it.next(), it.next()) else {
                    return Ok(shape(s, &fonts, &style)?.iter().map(|l| l.advance).sum());
                };
                if let Some(cell) = cells.get(&c) {
                    return Ok(cell.1);
                }
                let mut cell = (Vec::new(), 0f32);
                for line in shape(s, &fonts, &style)? {
                    cell.1 += line.advance;
                    let runs = line.runs.iter().flat_map(|r| &r.glyphs);
                    cell.0.extend(runs.map(|g| (g.id, g.x, g.y)));
                }
                let advance = cell.1;
                cells.insert(c, cell);
                Ok(advance)
            };
            if vertical {
                let count = slice.chars().count() as f32;
                let total = count * line_height + (count - 1.) * letter;
                let align_factor = match align {
                    "center" => 0.5,
                    "right" => 1.,
                    _ => 0.,
                };
                // Missing height clips at 1000px but aligns to the content, like renderVerticalText.
                let start = if area && field(layer, "textHeight").is_some() {
                    (text_height - total) * align_factor
                } else {
                    0.
                };
                let center = (index as f32 + 0.5) * size * 1.5;
                for (row, (cluster, c)) in slice.char_indices().enumerate() {
                    let top = start + row as f32 * (line_height + letter);
                    measure(&slice[cluster..cluster + c.len_utf8()], &mut cells)?;
                    let cell = &cells[&c];
                    let advance = cell.1;
                    for &(id, gx, gy) in &cell.0 {
                        let (dx, dy) = if upright(c) {
                            (
                                center - advance * (0.5 + align_factor) + gx,
                                top + ascent + gy,
                            )
                        } else {
                            (
                                center - (ascent - size / 2.) - gy,
                                top + (line_height - advance) / 2. + gx,
                            )
                        };
                        glyphs.push((id, cluster, dx, dy, 0));
                    }
                    if glyph_count + glyphs.len() > MAX_GLYPHS {
                        return Err("Text has too many glyphs".into());
                    }
                }
            } else {
                // Justification is already folded into the pen offsets, so gaps stay zero.
                for (cluster, pen) in
                    pens(slice, letter, word, justify, |s| measure(s, &mut cells))?
                {
                    let cell = slice
                        .get(cluster..)
                        .and_then(|s| s.chars().next())
                        .and_then(|c| cells.get(&c))
                        .ok_or("Spaced character was not measured")?;
                    glyphs.extend(
                        cell.0
                            .iter()
                            .map(|&(id, gx, gy)| (id, cluster, pen + gx, gy, 0)),
                    );
                    if glyph_count + glyphs.len() > MAX_GLYPHS {
                        return Err("Text has too many glyphs".into());
                    }
                }
            }
        }
        glyph_count += glyphs.len();
        if glyph_count > MAX_GLYPHS {
            return Err("Text has too many glyphs".into());
        }
        let left = x
            + column as f32 * (width + gap)
            + match align {
                "center" => slack / 2.0,
                "right" => slack,
                _ => 0.0,
            };
        let (left, baseline) = if vertical {
            (x, y)
        } else {
            (left, y + top + ascent)
        };
        for (id, cluster, gx, gy, gaps) in glyphs {
            let id = u16::try_from(id).map_err(|_| "Glyph id out of range")?;
            let rotated = vertical
                && !upright(
                    slice[cluster..]
                        .chars()
                        .next()
                        .ok_or("Empty vertical cell")?,
                );
            let entry = match outlines.get(&(id, rotated)) {
                Some(&entry) => entry,
                None => {
                    let mut outline = Outline(PathBuilder::new());
                    let entry = match face.outline_glyph(GlyphId(id), &mut outline) {
                        Some(_) => {
                            if let Some(mut path) = outline.0.finish() {
                                if rotated {
                                    // Glyph coordinates have an upward y axis before the page transform.
                                    path = path
                                        .transform(Transform::from_row(0., -1., 1., 0., 0., 0.))
                                        .ok_or("Invalid rotated outline")?;
                                }
                                paths.push(path);
                                Some(paths.len() - 1)
                            } else {
                                None
                            }
                        }
                        None => None,
                    };
                    outlines.insert((id, rotated), entry);
                    entry
                }
            };
            let Some(path) = entry else {
                if slice
                    .get(cluster..)
                    .is_some_and(|s| s.starts_with(char::is_whitespace))
                {
                    continue;
                }
                return Err(format!(
                    "Glyph without outline at byte {}",
                    range.start + cluster
                ));
            };
            let dx = left + gx + gaps as f32 * justify;
            let dy = baseline + gy;
            let b = paths[path].bounds();
            let (l, r) = (
                (dx + b.left() * scale).max(vl),
                (dx + b.right() * scale).min(vr),
            );
            let (t, btm) = (
                (dy - b.bottom() * scale).max(vt),
                (dy - b.top() * scale).min(vb),
            );
            if l < r && t < btm {
                coverage += f64::from(r - l + 2.0) * f64::from(btm - t + 2.0);
                if coverage > MAX_COVERAGE {
                    return Err("Text paint area too large".into());
                }
                placed.push((path, dx, dy));
            }
        }
    }

    let alpha = rgba[3] * opacity;
    if placed.is_empty() || alpha <= 0.0 {
        return Ok(());
    }
    sink.outlines(PlacedOutlines {
        paths: &paths,
        placed: &placed,
        scale,
        clip,
        color: [rgba[0], rgba[1], rgba[2]],
        alpha,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // "AV" is kerned tighter than its standalone characters, like a real font.
    fn widths(s: &str) -> Result<f32, String> {
        Ok(match s {
            "A" => 10.0,
            "V" => 8.0,
            "B" => 9.0,
            " " => 4.0,
            "é" => 7.0,
            "AV" => 15.0,
            _ => return Err(format!("unexpected measure of {s:?}")),
        })
    }

    #[test]
    fn unsplit_line_advances_by_standalone_widths_without_measuring_the_line() {
        assert_eq!(
            pens("AV", 2.0, 0.0, 0.0, widths).unwrap(),
            [(0, 0.0), (1, 12.0)]
        );
        assert_eq!(
            pens("AV", -3.0, 0.0, 0.0, widths).unwrap(),
            [(0, 0.0), (1, 7.0)]
        );
        assert_eq!(
            pens("A B", 1.0, 0.0, 0.0, widths).unwrap(),
            [(0, 0.0), (1, 11.0), (2, 16.0)]
        );
    }

    #[test]
    fn word_spacing_places_runs_by_their_kerned_width() {
        // 15 + 2 for "AV", 4 + 3 for the space, then a letter gap on each side of it.
        assert_eq!(
            pens("AV B", 2.0, 3.0, 0.0, widths).unwrap(),
            [(0, 0.0), (1, 12.0), (3, 28.0)]
        );
    }

    #[test]
    fn empty_runs_take_one_letter_gap() {
        assert_eq!(
            pens("A  B", 2.0, 1.0, 0.0, widths).unwrap(),
            [(0, 0.0), (3, 26.0)]
        );
    }

    #[test]
    fn justification_alone_splits_runs() {
        assert_eq!(
            pens("A B", 1.0, 0.0, 5.0, widths).unwrap(),
            [(0, 0.0), (2, 21.0)]
        );
    }

    #[test]
    fn offsets_are_utf8_bytes_of_each_scalar() {
        assert_eq!(
            pens("éA", 1.0, 0.0, 0.0, widths).unwrap(),
            [(0, 0.0), (2, 8.0)]
        );
        assert!(pens("", 1.0, 0.0, 0.0, widths).unwrap().is_empty());
    }

    #[test]
    fn measurement_errors_propagate() {
        assert!(pens("AX", 1.0, 0.0, 0.0, widths).is_err());
        assert!(pens("A Z", 1.0, 1.0, 0.0, widths).is_err());
    }

    #[test]
    fn line_breaking_extent_matches_browser_advance() {
        assert_eq!(extent(25.0, 1, 4, 3.0, 2.0), 34.0);
        assert_eq!(extent(10.0, 0, 1, 0.0, 2.0), 10.0);
        assert_eq!(extent(0.0, 0, 0, 0.0, 2.0), 0.0);
        assert_eq!(extent(12.5, 2, 6, 1.5, 0.0), 15.5);
    }

    #[test]
    fn only_non_combining_scripts_can_be_spaced() {
        for c in [
            'A', '~', '\u{a0}', 'é', 'ſ', 'Ω', 'Ж', 'ẞ', '—', '…', '€', '™', '→', '≠',
        ] {
            assert!(plain(c), "U+{:04X}", c as u32);
        }
        for c in [
            '\u{ad}',
            '\u{301}',
            '\u{483}',
            'א',
            'ب',
            'क',
            'ก',
            '\u{1100}',
            '가',
            '語',
            '\u{200b}',
            '\u{200d}',
            '\u{202e}',
            '\u{2060}',
            '\u{fe0f}',
            '😀',
            '\u{e0001}',
        ] {
            assert!(!plain(c), "U+{:04X}", c as u32);
        }
    }
}
