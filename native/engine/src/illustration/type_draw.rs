use crossdraw_text::{shape, Font, Style, MAX_BYTES};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};
use tiny_skia::{Color, FillRule, Mask, Paint, Path, PathBuilder, Rect, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

const LIMIT: f32 = 1.0e6;
const SPACING: f32 = 1.0e4;
const MAX_LINES: usize = 10_000;
const MAX_GLYPHS: usize = 100_000;
const MAX_COVERAGE: f64 = 268_435_456.0;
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

pub(super) fn paint(
    pixmap: &mut tiny_skia::Pixmap,
    layer: &serde_json::Value,
    x: f32,
    y: f32,
    opacity: f32,
    regular: &[u8],
    bold: &[u8],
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
    neutral(layer, "textOrientation", |v| {
        v.as_str() == Some("horizontal")
    })?;
    neutral(layer, "opticalMarginAlignment", |v| {
        v.as_bool() == Some(false)
    })?;
    neutral(layer, "fontVariationAxes", |v| {
        v.as_array().is_some_and(Vec::is_empty)
    })?;
    neutral(layer, "openTypeFeatures", |v| {
        v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(Map::is_empty)
    })?;
    if string(layer, "fontFamily", None)? != "sans-serif" {
        return Err("Unsupported fontFamily".into());
    }
    let use_bold = match field(layer, "fontWeight") {
        None => false,
        Some(v) if matches!(v.as_str(), Some("normal" | "400")) || v.as_f64() == Some(400.0) => {
            false
        }
        Some(v) if matches!(v.as_str(), Some("bold" | "700")) || v.as_f64() == Some(700.0) => true,
        Some(_) => return Err("Unsupported fontWeight".into()),
    };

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
    if let Some(c) = text.chars().find(|&c| spaced && c != '\n' && !plain(c)) {
        return Err(format!(
            "letterSpacing is unsupported for U+{:04X}",
            c as u32
        ));
    }
    let word = number(layer, "wordSpacing", Some(0.0), -SPACING..=SPACING)?;
    let shift = number(layer, "baselineShift", Some(0.0), -LIMIT..=LIMIT)?;
    let text_width = number(layer, "textWidth", Some(0.0), 0.0..=LIMIT)?;
    let text_height = number(layer, "textHeight", Some(0.0), 0.0..=LIMIT)?;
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
    let columns = if area { columns } else { 1 };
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

    let bytes = if use_bold { bold } else { regular };
    let face = Face::parse(bytes, 0).map_err(|e| format!("Invalid font: {e}"))?;
    let upem = face.units_per_em();
    if upem == 0 {
        return Err("Font has no units per em".into());
    }
    let scale = size / f32::from(upem);
    let ascent = em_top(&face, size)?;
    let fonts = [Font::new(bytes, 0, &[])?];
    let style = Style {
        size_px: size,
        line_height_px: line_height,
        vertical: false,
        language: None,
        features: &[],
    };

    let mut paragraphs = Vec::new();
    let mut offset = 0;
    for part in text.split('\n') {
        paragraphs.push(offset..offset + part.len());
        offset += part.len() + 1;
    }
    let mut lines: Vec<(Range<usize>, bool)> = Vec::new();
    if area {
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

    let clip = if area && text_height > 0.0 {
        Some(Rect::from_xywh(x, y, text_width, text_height).ok_or("Invalid text area")?)
    } else {
        None
    };
    let (mut vl, mut vt) = (0f32, 0f32);
    let (mut vr, mut vb) = (pixmap.width() as f32, pixmap.height() as f32);
    if let Some(c) = clip {
        (vl, vt, vr, vb) = (
            c.left().max(vl),
            c.top().max(vt),
            c.right().min(vr),
            c.bottom().min(vb),
        );
    }

    let mut paths: Vec<Path> = Vec::new();
    let mut outlines: HashMap<u16, Option<usize>> = HashMap::new();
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
        if spaced {
            let measure = |s: &str| -> Result<f32, String> {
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
            // Justification is already folded into the pen offsets, so gaps stay zero.
            for (cluster, pen) in pens(slice, letter, word, justify, measure)? {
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
        let baseline = y + top + ascent;
        for (id, cluster, gx, gy, gaps) in glyphs {
            let id = u16::try_from(id).map_err(|_| "Glyph id out of range")?;
            let entry = match outlines.get(&id) {
                Some(&entry) => entry,
                None => {
                    let mut outline = Outline(PathBuilder::new());
                    let entry = match face.outline_glyph(GlyphId(id), &mut outline) {
                        Some(_) => outline.0.finish().map(|path| {
                            paths.push(path);
                            paths.len() - 1
                        }),
                        None => None,
                    };
                    outlines.insert(id, entry);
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
    let mask = if let Some(rect) = clip {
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
        ..Paint::default()
    };
    paint
        .set_color(Color::from_rgba(rgba[0], rgba[1], rgba[2], alpha).ok_or("Invalid text color")?);
    for (path, dx, dy) in placed {
        pixmap.fill_path(
            &paths[path],
            &paint,
            FillRule::Winding,
            Transform::from_row(scale, 0.0, 0.0, -scale, dx, dy),
            mask.as_ref(),
        );
    }
    Ok(())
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
