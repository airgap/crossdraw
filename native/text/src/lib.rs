pub mod edit;

use rustybuzz::{ttf_parser::Tag, BufferFlags, Direction, Face, Feature, UnicodeBuffer};
use std::ops::Range;
use unicode_bidi::BidiInfo;
use unicode_normalization::UnicodeNormalization;
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;
use unicode_vo::{char_orientation, Orientation};

pub const MAX_BYTES: usize = 64 * 1024;

/// A single caller-supplied OpenType face, including any requested variation axes.
pub struct Font<'a>(Face<'a>);

impl<'a> Font<'a> {
    pub fn new(bytes: &'a [u8], index: u32, axes: &[([u8; 4], f32)]) -> Result<Self, String> {
        let mut face = Face::from_slice(bytes, index).ok_or("Invalid font or collection index")?;
        for &(tag, value) in axes {
            let tag = Tag::from_bytes(&tag);
            let axis = face
                .variation_axes()
                .into_iter()
                .find(|a| a.tag == tag)
                .ok_or_else(|| format!("Unknown font axis {tag}"))?;
            if !(axis.min_value..=axis.max_value).contains(&value) {
                return Err(format!("Value outside font axis {tag} range"));
            }
            face.set_variation(tag, value)
                .ok_or("Unsupported variable font")?;
        }
        Ok(Self(face))
    }

    fn covers(&self, cluster: &str) -> bool {
        // Join controls and bidi formatting participate in shaping without visible glyphs.
        let covered = |c: char| {
            matches!(c as u32,
            0xad | 0x34f | 0x61c | 0x180b..=0x180f | 0x200b..=0x200f |
            0x202a..=0x202e | 0x2060..=0x206f | 0xfe00..=0xfe0f | 0xfeff |
            0xe0000..=0xe007f | 0xe0100..=0xe01ef)
                || self.0.glyph_index(c).is_some()
        };
        cluster.chars().all(covered) || cluster.nfc().all(covered) || cluster.nfd().all(covered)
    }

    /// Whether vertical shaping gives `cluster` other glyphs than horizontal shaping, through
    /// a `vert` substitution or a vertical presentation form, under the same settings.
    fn has_vertical_form(
        &self,
        cluster: &str,
        script: Script,
        language: Option<&rustybuzz::Language>,
        features: &[Feature],
    ) -> Result<bool, String> {
        let glyphs = |direction: Direction, features: &[Feature]| -> Result<Vec<u32>, String> {
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(cluster);
            buffer.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
            buffer.set_direction(direction);
            buffer.set_script(script.short_name().parse()?);
            if let Some(lang) = language {
                buffer.set_language(lang.clone());
            }
            let shaped = rustybuzz::shape(&self.0, features, buffer);
            Ok(shaped.glyph_infos().iter().map(|i| i.glyph_id).collect())
        };
        // A forced vertical substitution in both passes would hide the form and
        // rotate a glyph the font already oriented for the column.
        let mut horizontal = features.to_vec();
        horizontal
            .retain(|feature| !matches!(&feature.tag.to_bytes(), b"vert" | b"vrt2" | b"vrtr"));
        Ok(glyphs(Direction::TopToBottom, features)?
            != glyphs(Direction::LeftToRight, &horizontal)?)
    }
}

pub struct Style<'a> {
    pub size_px: f32,
    pub line_height_px: f32,
    pub vertical: bool,
    pub language: Option<&'a str>,
    pub features: &'a [([u8; 4], u32)],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Horizontal,
    Upright,
    Clockwise,
}

#[derive(Debug)]
pub struct Glyph {
    pub id: u32,
    pub cluster: usize,
    /// Screen pixels relative to the first baseline, positive right and down.
    pub x: f32,
    pub y: f32,
    pub advance: f32,
}

#[derive(Debug)]
pub struct Run {
    pub source: Range<usize>,
    pub font_index: usize,
    pub rtl: bool,
    pub flow: Flow,
    pub glyphs: Vec<Glyph>,
}

#[derive(Debug)]
pub struct Line {
    pub source: Range<usize>,
    pub runs: Vec<Run>,
    pub advance: f32,
}

struct Segment {
    range: Range<usize>,
    font_index: usize,
    script: Script,
    flow: Flow,
}

fn strong_script(s: &str) -> Option<Script> {
    s.chars()
        .map(|ch| ch.script())
        .find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown))
}

fn preferred_font(fonts: &[Font], cluster: &str) -> Option<usize> {
    // A base glyph alone can mask a later font that implements the requested
    // emoji or ideographic variant. Retain the base glyph if no variant exists.
    let mut base = None;
    for (index, font) in fonts.iter().enumerate() {
        if !font.covers(cluster) {
            continue;
        }
        base.get_or_insert(index);
        let matches = cluster
            .chars()
            .zip(cluster.chars().skip(1))
            .all(|(ch, next)| {
                !matches!(next as u32, 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
                    || font.0.glyph_variation_index(ch, next).is_some()
            });
        if matches {
            return Some(index);
        }
    }
    base
}

fn segments(
    text: &str,
    range: Range<usize>,
    fonts: &[Font],
    vertical: bool,
    features: &[Feature],
    language: Option<&rustybuzz::Language>,
) -> Result<Vec<Segment>, String> {
    let part = &text[range.clone()];
    let mut script = strong_script(part).unwrap_or(Script::Common);
    let mut segments: Vec<Segment> = Vec::new();
    for (index, cluster) in part.grapheme_indices(true) {
        let start = range.start + index;
        if let Some(strong) = strong_script(cluster) {
            script = strong;
        }
        let font_index = preferred_font(fonts, cluster)
            .ok_or_else(|| format!("No supplied font covers the grapheme at byte {start}"))?;
        let orientation = char_orientation(cluster.chars().next().unwrap());
        // UAX #50: Tr characters such as U+30FC and U+300C fall back to the rotated code
        // chart glyph when the font has no vertical form, instead of standing upright.
        let flow = if !vertical {
            Flow::Horizontal
        } else if orientation == Orientation::Rotated
            || (orientation == Orientation::TransformedOrRotated
                && !fonts[font_index].has_vertical_form(cluster, script, language, features)?)
        {
            Flow::Clockwise
        } else {
            Flow::Upright
        };
        let end = start + cluster.len();
        if let Some(prev) = segments.last_mut() {
            if prev.script == script && prev.flow == flow && prev.font_index == font_index {
                prev.range.end = end;
                continue;
            }
        }
        segments.push(Segment {
            range: start..end,
            script,
            flow,
            font_index,
        });
    }
    Ok(segments)
}

fn hard_lines(text: &str) -> Vec<Range<usize>> {
    let mut result = Vec::new();
    let mut start = 0;
    for (index, g) in text.grapheme_indices(true) {
        if matches!(
            g,
            "\r\n"
                | "\r"
                | "\n"
                | "\u{1c}"
                | "\u{1d}"
                | "\u{1e}"
                | "\u{85}"
                | "\u{2028}"
                | "\u{2029}"
        ) {
            result.push(start..index);
            start = index + g.len();
        }
    }
    result.push(start..text.len());
    result
}

fn visual_ranges(bidi: &BidiInfo, source: Range<usize>) -> Vec<(Range<usize>, bool)> {
    if source.is_empty() {
        return Vec::new();
    }
    // U+2028 starts a line but preserves paragraph direction and embedding levels.
    let index = bidi
        .paragraphs
        .partition_point(|p| p.range.end <= source.start);
    let paragraph = &bidi.paragraphs[index];
    let (levels, ranges) = bidi.visual_runs(paragraph, source);
    ranges
        .into_iter()
        .map(|range| {
            let rtl = levels[range.start].is_rtl();
            (range, rtl)
        })
        .collect()
}

impl Segment {
    fn buffer(
        &self,
        text: &str,
        source: &Range<usize>,
        rtl: bool,
        language: Option<&rustybuzz::Language>,
    ) -> Result<UnicodeBuffer, String> {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(&text[self.range.clone()]);
        buffer.set_pre_context(&text[source.start..self.range.start]);
        buffer.set_post_context(&text[self.range.end..source.end]);
        buffer.set_flags(BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        buffer.set_direction(match (self.flow, rtl) {
            (Flow::Upright, _) => Direction::TopToBottom,
            (_, true) => Direction::RightToLeft,
            _ => Direction::LeftToRight,
        });
        buffer.set_script(self.script.short_name().parse()?);
        if let Some(lang) = language {
            buffer.set_language(lang.clone());
        }

        Ok(buffer)
    }
}

impl Line {
    fn append(
        &mut self,
        part: Segment,
        rtl: bool,
        offset: f32,
        scale: f32,
        shaped: &rustybuzz::GlyphBuffer,
    ) -> Result<(), String> {
        let mut glyphs = Vec::with_capacity(shaped.len());
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let cluster = part.range.start + info.cluster as usize;
            if info.glyph_id == 0 {
                return Err(format!("Missing shaped glyph at byte {cluster}"));
            }
            let dx = pos.x_offset as f32 * scale;
            let dy = -pos.y_offset as f32 * scale;
            let (x, y, advance) = match part.flow {
                Flow::Horizontal => (self.advance + dx, offset + dy, pos.x_advance),
                Flow::Upright => (-offset + dx, self.advance + dy, -pos.y_advance),
                Flow::Clockwise => (-offset - dy, self.advance + dx, pos.x_advance),
            };
            let advance = advance as f32 * scale;
            glyphs.push(Glyph {
                id: info.glyph_id,
                cluster,
                x,
                y,
                advance,
            });
            self.advance += advance;
        }
        self.runs.push(Run {
            source: part.range,
            rtl,
            flow: part.flow,
            font_index: part.font_index,
            glyphs,
        });

        Ok(())
    }
}

/// Runs are in visual order. Source ranges and glyph clusters are logical UTF-8 byte
/// offsets into the original text. Vertical columns progress from right to left.
pub fn shape(text: &str, fonts: &[Font], style: &Style) -> Result<Vec<Line>, String> {
    if text.len() > MAX_BYTES {
        return Err("Text exceeds 64 KiB".into());
    }
    if fonts.is_empty() {
        return Err("Supply at least one font".into());
    }
    if [style.size_px, style.line_height_px]
        .iter()
        .any(|&v| !(0.01..=65536.).contains(&v))
    {
        return Err("Invalid font size or line height".into());
    }
    let language = style
        .language
        .map(str::parse::<rustybuzz::Language>)
        .transpose()?;
    let features: Vec<_> = style
        .features
        .iter()
        .map(|(tag, value)| Feature::new(Tag::from_bytes(tag), *value, ..))
        .collect();
    let bidi = BidiInfo::new(text, None);
    let mut lines = Vec::new();
    for source in hard_lines(text) {
        let offset = lines.len() as f32 * style.line_height_px;
        let mut line = Line {
            source: source.clone(),
            advance: 0.,
            runs: Vec::new(),
        };

        for (range, rtl) in visual_ranges(&bidi, source) {
            let mut parts = segments(
                text,
                range,
                fonts,
                style.vertical,
                &features,
                language.as_ref(),
            )?;
            // Rustybuzz reorders glyphs within each directional segment.
            if rtl {
                parts.reverse();
            }
            for part in parts {
                let face = &fonts[part.font_index].0;
                let scale = style.size_px / face.units_per_em() as f32;
                let buffer = part.buffer(text, &line.source, rtl, language.as_ref())?;
                let shaped = rustybuzz::shape(face, &features, buffer);
                // Center rotated text in the column using the horizontal font metrics.
                let anchor = if part.flow == Flow::Clockwise {
                    offset
                        + (f32::from(face.ascender()) + f32::from(face.descender())) * scale * 0.5
                } else {
                    offset
                };
                line.append(part, rtl, anchor, scale, &shaped)?;
            }
        }
        lines.push(line);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_lines_and_unicode_breaks_keep_source_offsets() {
        let text = "\nA\r\n語\u{2028}\u{85}ب\u{2029}";
        let ranges = hard_lines(text);
        let strings: Vec<_> = ranges.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(strings, ["", "A", "語", "", "ب", ""]);
        assert_eq!(ranges[2], 4..7);
        assert!(visual_ranges(&BidiInfo::new(text, None), ranges[3].clone()).is_empty());
        assert_eq!(ranges.last().unwrap(), &(text.len()..text.len()));
    }

    #[test]
    fn bidi_reorders_directional_runs_and_preserves_digit_order() {
        let text = "語\nabc אבג 12";
        let runs = visual_ranges(&BidiInfo::new(text, None), 4..text.len());
        let parts: Vec<_> = runs.into_iter().map(|(r, rtl)| (&text[r], rtl)).collect();
        assert_eq!(parts, [("abc ", false), ("12", false), ("אבג ", true)]);
    }

    #[test]
    fn line_and_paragraph_separators_have_distinct_bidi_semantics() {
        let text = "א\u{2028}a!\u{2029}a!";
        let lines = hard_lines(text);
        let bidi = BidiInfo::new(text, None);
        assert_eq!(
            visual_ranges(&bidi, lines[1].clone()),
            [(6..7, true), (5..6, false)]
        );
        assert_eq!(visual_ranges(&bidi, lines[2].clone()), [(10..12, false)]);
    }

    #[test]
    fn vertical_shaping_preserves_context_and_orientation() {
        for (flow, script, range, rtl, direction) in [
            (
                Flow::Upright,
                Script::Han,
                0..3,
                false,
                Direction::TopToBottom,
            ),
            (
                Flow::Clockwise,
                Script::Latin,
                3..4,
                false,
                Direction::LeftToRight,
            ),
            (
                Flow::Clockwise,
                Script::Arabic,
                4..6,
                true,
                Direction::RightToLeft,
            ),
        ] {
            let segment = Segment {
                range,
                script,
                font_index: 0,
                flow,
            };
            let text = "日Aب";
            let buffer = segment.buffer(text, &(0..text.len()), rtl, None).unwrap();
            assert_eq!(buffer.direction(), direction);
            assert_eq!(buffer.len(), 1);
        }
    }

    #[test]
    fn missing_fonts_cannot_trigger_system_lookup() {
        assert!(Font::new(b"invalid font", 0, &[]).is_err());
        let style = Style {
            size_px: 12.,
            line_height_px: 15.,
            vertical: false,
            language: None,
            features: &[],
        };
        assert!(shape("A", &[], &style).is_err());
    }
}
