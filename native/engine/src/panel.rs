//! Adds one rectangular comic panel to a copy of a browser .crow file, laid out as the web
//! editor's createComicFrame in src/tools/comic-frame.ts. Like `sketch`, only the board's layer
//! array header and, for a new dot tile, the raster chunk table header change. Every other
//! byte of the project is kept as saved.
use crate::checked::{self, Chunk};
use crate::crow::{payload, MAX_BYTES};
use crate::lettering::{count_ids, locate, unique, Step};
use rmp::decode::{read_array_len, read_map_len};
use rmp::encode::{write_array_len, write_map_len, write_str};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ops::Range;
use uuid::Uuid;

const MAX_SIDE: u64 = 8192;
const UNSUPPORTED: &str = "A comic panel needs a static artboard with valid dimensions and layers";
const TILE: u32 = 16;
const CHUNKS: &str = "rasterChunks";

/// A copy of the project with a new comic panel on top of artboard `index`, as the browser's
/// Comic panel command adds it: half the board's size in the next free quarter, a gutter of
/// 3 mm at the document resolution, a dot screentone shared with the board's other panels, a
/// border and, when `lettering` is set, the empty area text layer the browser also adds.
/// SVG export refuses text layers, and PNG and PDF exports need fonts to lay one out even when
/// it is empty, so a panel without lettering exports to all three without fonts.
pub fn comic_panel(bytes: &[u8], index: usize, lettering: bool) -> Result<Vec<u8>, String> {
    let raw = payload(bytes)?;
    let project = checked::read(raw)?;
    let doc = &project.document;
    let mut ids = HashMap::new();
    count_ids(doc, &mut ids);
    let board = doc["artboards"]
        .as_array()
        .and_then(|a| a.get(index))
        .ok_or("Choose an existing artboard")?;
    if !board["animation"].is_null() || !unique(&ids, &board["id"]) {
        return Err("Choose a static artboard with a unique ID".into());
    }
    let side = |key: &str| {
        board[key]
            .as_u64()
            .filter(|n| (1..=MAX_SIDE).contains(n))
            .ok_or(UNSUPPORTED)
    };
    let (w, h) = (side("width")?, side("height")?);
    let dpi = match &doc["metadata"]["dpi"] {
        Value::Null => 96.,
        value => value
            .as_f64()
            .filter(|d| d.is_finite() && *d > 0.)
            .ok_or("Invalid document resolution")?,
    };
    let layers = board["layers"].as_array().ok_or(UNSUPPORTED)?;
    let others: Vec<_> = layers
        .iter()
        .filter(|l| l["type"] == "group" && l["comicFrame"]["kind"] == "panel")
        .collect();
    // The browser reuses the first tone among the other panels' children, if it is a fill.
    let mut tone = None;
    'find: for group in &others {
        for child in group["children"].as_array().ok_or(UNSUPPORTED)? {
            if child["comicRole"] == "tone" {
                tone = Some(child);
                break 'find;
            }
        }
    }
    let shared = match tone {
        Some(t) if t["type"] == "fill" => Some(
            t["patternImageId"]
                .as_str()
                .filter(|id| project.chunks.contains_key(id))
                .ok_or("Missing pattern raster")?,
        ),
        _ => None,
    };
    let tile = dots();
    let added = match shared {
        Some(_) => None,
        None => {
            let id = Uuid::new_v4().to_string();
            if project.chunks.contains_key(id.as_str()) {
                return Err("Repeated raster chunk ID".into());
            }
            Some(id)
        }
    };
    let chunk_id = shared.or(added.as_deref()).ok_or(UNSUPPORTED)?;

    let (width, height) = ((w / 2).max(32) as f64, (h / 2).max(32) as f64);
    let gutter = (dpi * 3. / 25.4)
        .round()
        .min(width - 16.)
        .min(height - 16.)
        .max(0.);
    let slot = others.len() % 4;
    let x = (slot % 2) as u64 * (w / 2);
    let y = (slot / 2) as u64 * (h / 2);
    let group = panel(PanelLayout {
        x,
        y,
        width,
        height,
        gutter,
        dpi,
        chunk_id,
        lettering,
    });

    // The old array and map bodies may contain opaque extensions or binary references.
    // Preserve them and replace only their headers, then append.
    let mut edits: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
    let span = locate(
        raw,
        &[
            Step::Key("artboards"),
            Step::Index(index),
            Step::Key("layers"),
        ],
    )?;
    edits.push((span.clone(), append_item(&raw[span], &group)?));
    let new_chunk = Chunk {
        width: TILE,
        height: TILE,
        data: &tile,
    };
    if let Some(id) = &added {
        if project.chunks.is_empty() {
            // checked::read refuses an empty table, so the field is absent: add it last, where
            // the browser writes it.
            let mut rest = raw;
            let fields = read_map_len(&mut rest).map_err(|e| e.to_string())?;
            let mut head = Vec::new();
            write_map_len(&mut head, grow(fields)?).map_err(|e| e.to_string())?;
            edits.push((0..raw.len() - rest.len(), head));
            let mut tail = Vec::new();
            write_str(&mut tail, CHUNKS).map_err(|e| e.to_string())?;
            write_map_len(&mut tail, 1).map_err(|e| e.to_string())?;
            entry(&mut tail, id, &new_chunk)?;
            edits.push((raw.len()..raw.len(), tail));
        } else {
            let span = locate(raw, &[Step::Key(CHUNKS)])?;
            let mut body = &raw[span.clone()];
            let count = read_map_len(&mut body).map_err(|e| e.to_string())?;
            let mut table = Vec::with_capacity(span.len() + tile.len() + 64);
            write_map_len(&mut table, grow(count)?).map_err(|e| e.to_string())?;
            table.extend_from_slice(body);
            entry(&mut table, id, &new_chunk)?;
            edits.push((span, table));
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = bytes[..16].to_vec();
    let mut at = 0;
    for (range, replacement) in edits {
        if range.start < at {
            return Err("Overlapping project edits".into());
        }
        out.extend_from_slice(&raw[at..range.start]);
        out.extend(replacement);
        at = range.end;
    }
    out.extend_from_slice(&raw[at..]);
    if out.len() > MAX_BYTES {
        return Err("The panel would exceed the project size limit".into());
    }
    let size = (out.len() - 16) as u32;
    out[12..16].copy_from_slice(&size.to_le_bytes());

    let mut expected = project.document.clone();
    expected["artboards"][index]["layers"]
        .as_array_mut()
        .ok_or(UNSUPPORTED)?
        .push(group);
    let reopened = checked::read(payload(&out)?)?;
    let chunks_kept = reopened.chunks.len() == project.chunks.len() + usize::from(added.is_some())
        && project
            .chunks
            .iter()
            .all(|(id, c)| reopened.chunks.get(id).is_some_and(|r| same(r, c)))
        && added
            .as_deref()
            .is_none_or(|id| reopened.chunks.get(id).is_some_and(|r| same(r, &new_chunk)));
    if reopened.document != expected || !chunks_kept {
        return Err("Panel changed on reopening".into());
    }
    Ok(out)
}

struct PanelLayout<'a> {
    x: u64,
    y: u64,
    width: f64,
    height: f64,
    gutter: f64,
    dpi: f64,
    chunk_id: &'a str,
    lettering: bool,
}

// The browser's group after updateFrame(group, {}), with the same names, roles and styles.
fn panel(p: PanelLayout) -> Value {
    let inset = p.gutter / 2.;
    let (right, bottom) = (inset + (p.width - p.gutter), inset + (p.height - p.gutter));
    let segments = json!([
        {"type":"move","x":number(inset),"y":number(inset)},
        {"type":"line","x":number(right),"y":number(inset)},
        {"type":"line","x":number(right),"y":number(bottom)},
        {"type":"line","x":number(inset),"y":number(bottom)},
        {"type":"close"}
    ]);
    // The border and the mask share one path object, ID included, as in the browser.
    let paths = json!([{"id":new_id(),"segments":segments,"closed":true}]);

    let mut tone = base("Dot screentone");
    tone["comicRole"] = json!("tone");
    tone["type"] = json!("fill");
    tone["fillType"] = json!("pattern");
    tone["patternImageId"] = json!(p.chunk_id);
    tone["patternScale"] = json!(1);
    tone["opacity"] = json!(0.55);

    let mut border = base("Border");
    border["type"] = json!("vector");
    border["comicRole"] = json!("frame");
    border["paths"] = paths.clone();
    border["fill"] = Value::Null;
    border["stroke"] = json!({"color":"#111111","opacity":1,"width":4,"position":"center",
        "linecap":"round","linejoin":"round","miterLimit":4});

    let mut children = vec![tone, border];
    if p.lettering {
        let at = inset + 6.;
        let mut text = base("Lettering");
        text["type"] = json!("text");
        text["comicRole"] = json!("lettering");
        text["textMode"] = json!("area");
        text["text"] = json!("");
        text["color"] = json!("#111111");
        text["fontSize"] = number((p.height / 8.).min(p.dpi / 6.).max(8.));
        text["fontWeight"] = json!("normal");
        text["fontStyle"] = json!("normal");
        text["fontFamily"] = json!("sans-serif");
        text["textAlign"] = json!("left");
        text["lineHeight"] = json!(1.2);
        text["letterSpacing"] = json!(0);
        text["textWidth"] = number(p.width - 2. * at);
        text["textHeight"] = number(p.height - 2. * at);
        text["transform"]["x"] = number(at);
        text["transform"]["y"] = number(at);
        children.push(text);
    }

    let mut mask = base("Panel bounds");
    mask["type"] = json!("vector");
    mask["paths"] = paths;
    mask["fill"] = json!({"type":"solid","opacity":1,"color":"#ffffff"});
    mask["stroke"] = Value::Null;

    let mut group = base("Comic panel");
    group["transform"]["x"] = json!(p.x);
    group["transform"]["y"] = json!(p.y);
    group["type"] = json!("group");
    group["comicFrame"] = json!({"width":number(p.width),"height":number(p.height),
        "gutter":number(p.gutter),"kind":"panel"});
    group["children"] = Value::Array(children);
    group["mask"] = mask;
    group["maskType"] = json!("vector");
    group
}

fn base(name: &str) -> Value {
    json!({"id":new_id(),"name":name,"visible":true,"opacity":1,"locked":false,
        "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal"})
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

// msgpackr writes integral numbers in the 32-bit range with integer markers, others as f64.
fn number(v: f64) -> Value {
    if v.fract() == 0. && v.abs() <= f64::from(i32::MAX) {
        json!(v as i64)
    } else {
        json!(v)
    }
}

// The browser's dotTile: straight black RGBA whose alpha falls off at radius 3.5 to 4.5 around
// the tile's center. Uint8ClampedArray stores the nearest integer, ties to even.
fn dots() -> Vec<u8> {
    let mut data = vec![0; (TILE * TILE * 4) as usize];
    for y in 0..TILE {
        for x in 0..TILE {
            let radius = (f64::from(x) - 7.5).hypot(f64::from(y) - 7.5);
            let alpha = 255. * (4.5 - radius).clamp(0., 1.);
            data[((y * TILE + x) * 4 + 3) as usize] = alpha.round_ties_even() as u8;
        }
    }
    data
}

fn grow(count: u32) -> Result<u32, String> {
    count.checked_add(1).ok_or_else(|| UNSUPPORTED.into())
}

fn append_item(old: &[u8], item: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut body = old;
    let count = read_array_len(&mut body).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(old.len() + 4096);
    write_array_len(&mut out, grow(count)?).map_err(|e| e.to_string())?;
    out.extend_from_slice(body);
    rmp_serde::encode::write_named(&mut out, item).map_err(|e| e.to_string())?;
    Ok(out)
}

fn entry(out: &mut Vec<u8>, id: &str, chunk: &Chunk) -> Result<(), String> {
    write_str(out, id).map_err(|e| e.to_string())?;
    rmp_serde::encode::write_named(out, chunk).map_err(|e| e.to_string())
}

fn same(a: &Chunk, b: &Chunk) -> bool {
    a.width == b.width && a.height == b.height && a.data == b.data
}
