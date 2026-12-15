//! A sketch keeps its editable centerline in the project. Only rendering and page
//! export substitute the filled contour used by src/render/variable-stroke.ts.
use super::{empty, keys, spend, MAX_SEGMENTS, MAX_SIDE, UNSUPPORTED};
use crate::checked::{self, Project};
use crate::crow::{payload, MAX_BYTES};
use crate::lettering::{count_ids, locate, unique, Step};
use crate::{Blend, Brush, Point, Stroke, MAX_POINTS, MAX_STROKES, MAX_TRAVEL};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use uuid::Uuid;

// The browser resampler drops consecutive distances this close together.
const MIN_STEP: f64 = 1e-9;

pub fn sketch(
    bytes: &[u8],
    index: usize,
    rgb: u32,
    diameter: f32,
    samples: &[[f32; 3]],
) -> Result<Vec<u8>, String> {
    let brush = Brush { rgb, diameter };
    brush.validate()?;
    if samples.is_empty() || samples.len() > MAX_POINTS {
        return Err("Choose between 1 and 32768 pen samples".into());
    }
    let raw = payload(bytes)?;
    let mut project = checked::read(raw)?;
    let mut ids = HashMap::new();
    count_ids(&project.document, &mut ids);
    let board = project.document["artboards"]
        .as_array()
        .and_then(|a| a.get(index))
        .ok_or("Choose an existing artboard")?;
    if !board["animation"].is_null() || !unique(&ids, &board["id"]) {
        return Err("Choose a static artboard with a unique ID".into());
    }
    let dimension = |key: &str| {
        board[key]
            .as_u64()
            .filter(|n| (1..=MAX_SIDE).contains(n))
            .map(|v| v as u32)
            .ok_or(UNSUPPORTED)
    };
    let (w, h) = (dimension("width")?, dimension("height")?);
    let layers = board["layers"].as_array().ok_or(UNSUPPORTED)?;
    if layers.len() >= MAX_STROKES {
        return Err("Too many layers for a sketch".into());
    }
    let mut stroke = Stroke {
        single_coverage: true,
        brush,
        id: Uuid::new_v4().to_string(),
        path_id: Uuid::new_v4().to_string(),
        name: format!("Ink {}", layers.len() + 1),
        points: Vec::with_capacity(samples.len()),
        length: 0.,
        hidden: false,
        raster: None,
        effects: Vec::new(),
        opacity: 1.,
        blend: Blend::Normal,
    };
    for &[x, y, pressure] in samples {
        if !(0.0..=w as f32).contains(&x)
            || !(0.0..=h as f32).contains(&y)
            || !(0.0..=1.).contains(&pressure)
        {
            return Err("Keep samples on the page with pressure from 0 to 1".into());
        }
        let point = Point {
            x,
            y,
            width: 0.15 + 0.85 * pressure,
        };
        if let Some(&last) = stroke.points.last() {
            let d = last.distance(point);
            if d <= MIN_STEP {
                continue;
            }
            stroke.length += d;
            if stroke.length > MAX_TRAVEL {
                return Err("Sketch exceeds the stroke length limit".into());
            }
        }
        stroke.points.push(point);
    }
    let layer = stroke.layer(w, h);
    // The old array body may contain opaque extensions or binary references.
    // Preserve it and replace only the array header and the project length.
    let span = locate(
        raw,
        &[
            Step::Key("artboards"),
            Step::Index(index),
            Step::Key("layers"),
        ],
    )?;
    let mut body = &raw[span.clone()];
    let count = rmp::decode::read_array_len(&mut body).map_err(|e| e.to_string())?;
    let mut out = bytes[..16 + span.start].to_vec();
    rmp::encode::write_array_len(&mut out, count + 1).map_err(|e| e.to_string())?;
    out.extend_from_slice(body);
    rmp_serde::encode::write_named(&mut out, &layer).map_err(|e| e.to_string())?;
    out.extend_from_slice(&raw[span.end..]);
    if out.len() > MAX_BYTES {
        return Err("Sketch would exceed the project size limit".into());
    }
    let size = (out.len() - 16) as u32;
    out[12..16].copy_from_slice(&size.to_le_bytes());
    project.document["artboards"][index]["layers"]
        .as_array_mut()
        .ok_or(UNSUPPORTED)?
        .push(layer);
    let reopened = checked::read(payload(&out)?)?;
    if reopened.document != project.document {
        return Err("Sketch changed on reopening".into());
    }
    Ok(out)
}

pub(super) fn project<'a>(bytes: &'a [u8], boards: &[usize]) -> Result<Project<'a>, String> {
    let mut project = checked::read(payload(bytes)?)?;
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    let mut budget = MAX_SEGMENTS;
    for &index in boards {
        if !seen.insert(index) {
            continue;
        }
        if let Some(layers) = project
            .document
            .get_mut("artboards")
            .and_then(|a| a.get_mut(index))
            .and_then(|b| b.get_mut("layers"))
            .and_then(Value::as_array_mut)
        {
            expand(layers, &mut budget, &mut pending)?;
        }
    }
    // Multiple instances can share a master. Unused masters may contain
    // content the selected boards never display.
    if !pending.is_empty() {
        let symbols = project.document["symbols"]
            .as_array_mut()
            .ok_or("Missing symbol library")?;
        let mut unresolved: HashMap<_, _> = symbols
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((s["id"].as_str()?.to_owned(), i)))
            .collect();
        while let Some(id) = pending.pop() {
            if let Some(i) = unresolved.remove(&id) {
                let layers = symbols[i]["layers"].as_array_mut().ok_or(UNSUPPORTED)?;
                expand(layers, &mut budget, &mut pending)?;
            }
        }
    }
    Ok(project)
}

fn expand(
    layers: &mut [Value],
    budget: &mut usize,
    pending: &mut Vec<String>,
) -> Result<(), String> {
    for layer in layers {
        if layer["visible"] == false || layer["opacity"].as_f64() == Some(0.) {
            continue;
        }
        if layer["type"] == "group" {
            if let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) {
                expand(children, budget, pending)?;
            }
        } else if layer["type"] == "symbol-instance" {
            pending.push(layer["symbolId"].as_str().ok_or(UNSUPPORTED)?.to_owned());
        } else if layer["type"] == "vector" && !empty(&layer["stroke"]["widthProfile"]) {
            let stroke = &layer["stroke"];
            if !layer["fill"].is_null()
                || stroke["linecap"] != "round"
                || stroke["linejoin"] != "round"
                || layer["paths"].as_array().map(Vec::len) != Some(1)
            {
                return Err(UNSUPPORTED.into());
            }
            let mut plain = stroke.clone();
            if plain["inkCoverage"] == "single" {
                plain.as_object_mut().unwrap().remove("inkCoverage");
            }
            plain["widthProfile"] = Value::Null;
            super::stroke(&plain, 1.)?;
            let path = &layer["paths"][0];
            keys(path, &["id", "closed", "segments", "fillRule"])?;
            if path["closed"] != false || super::even_odd(path)? {
                return Err(UNSUPPORTED.into());
            }
            let segments = outline(path, stroke, budget)?;
            let fill = json!({"type":"solid","color":stroke["color"],"opacity":stroke["opacity"]});
            let path = &mut layer["paths"][0];
            path["closed"] = json!(true);
            path["segments"] = Value::Array(segments);
            layer["fill"] = fill;
            layer["stroke"] = Value::Null;
        }
    }
    Ok(())
}

fn outline(path: &Value, stroke: &Value, budget: &mut usize) -> Result<Vec<Value>, String> {
    let segments = path["segments"]
        .as_array()
        .filter(|s| s.len() >= 2)
        .ok_or(UNSUPPORTED)?;
    let profile = stroke["widthProfile"]
        .as_array()
        .filter(|s| !s.is_empty())
        .ok_or(UNSUPPORTED)?;
    let radius = stroke["width"].as_f64().ok_or(UNSUPPORTED)? / 2.;
    let mut points = Vec::new();
    let mut length = 0.;
    for (i, s) in segments.iter().enumerate() {
        keys(s, &["type", "x", "y"])?;
        if s["type"] != if i == 0 { "move" } else { "line" } {
            return Err("Pressure paths require straight centerline segments".into());
        }
        let coord = |k: &str| {
            s[k].as_f64()
                .filter(|x| x.abs() <= super::MAX_COORD)
                .ok_or(UNSUPPORTED)
        };
        let (x, y) = (coord("x")?, coord("y")?);
        if let Some(&(a, b, _)) = points.last() {
            let dx: f64 = x - a;
            let dy: f64 = y - b;
            length += (dx * dx + dy * dy).sqrt();
        }
        points.push((x, y, length));
    }
    let mut stops = Vec::new();
    for pair in profile {
        if pair.as_array().map(Vec::len) != Some(2) {
            return Err(UNSUPPORTED.into());
        }
        let unit = |n: usize| {
            pair[n]
                .as_f64()
                .filter(|v| (0.0..=1.).contains(v))
                .ok_or(UNSUPPORTED)
        };
        let t = unit(0)?;
        if stops.last().is_some_and(|&(prev, _)| prev >= t) {
            return Err("Pressure stops must be strictly increasing".into());
        }
        stops.push((t, unit(1)?));
    }
    let mut polygon = Vec::new();
    if length == 0. {
        if stops.iter().any(|p| p.1 != stops[0].1) {
            return Err("A pen tap needs a constant width".into());
        }
        spend(budget, 49)?;
        let (x, y, _) = points[0];
        for i in 0..48 {
            let (sin, cos) = (i as f64 * PI / 24.).sin_cos();
            polygon.push((x + radius * stops[0].1 * cos, y + radius * stops[0].1 * sin));
        }
    } else {
        // Match the browser's arc-length spacing and sample each stop even along a straight segment.
        let mut distances: Vec<_> = points.iter().map(|p| p.2).collect();
        distances.extend((1..64).map(|k| k as f64 / 64. * length));
        distances.extend(stops.iter().map(|s| s.0 * length));
        distances.sort_unstable_by(f64::total_cmp);
        distances.dedup_by(|b, a| *b - *a <= MIN_STEP);
        if distances.len() < 2 {
            return Err("Pressure stroke too short to resolve".into());
        }
        spend(budget, distances.len() * 2 + 47)?;
        let mut samples = Vec::with_capacity(distances.len());
        let (mut i, mut j) = (1, 0);
        for d in distances {
            while points[i].2 < d || points[i].2 == points[i - 1].2 {
                i += 1;
            }
            let (x, y, a) = points[i - 1];
            let (u, v, b) = points[i];
            let f = (d - a) / (b - a);
            let t = d / length;
            while j < stops.len() && stops[j].0 < t {
                j += 1;
            }
            let width = if j == 0 {
                stops[0].1
            } else if j == stops.len() {
                stops[j - 1].1
            } else {
                let (s0, w0) = stops[j - 1];
                let (s1, w1) = stops[j];
                let k = (t - s0) / (s1 - s0);
                w0 + (w1 - w0) * k * k * (3. - 2. * k)
            };
            samples.push((x + (u - x) * f, y + (v - y) * f, radius * width));
        }
        let mut right = Vec::with_capacity(samples.len());
        for (i, &(x, y, r)) in samples.iter().enumerate() {
            let (a, b, _) = samples[i.saturating_sub(1)];
            let (c, d, _) = samples[(i + 1).min(samples.len() - 1)];
            let (dx, dy) = (c - a, d - b);
            let norm = (dx * dx + dy * dy).sqrt();
            let (nx, ny) = if norm == 0. {
                (0., -1.)
            } else {
                (-dy / norm, dx / norm)
            };
            polygon.push((x + r * nx, y + r * ny));
            right.push((x - r * nx, y - r * ny));
        }
        let cap = |out: &mut Vec<(f64, f64)>, (x, y, _): (f64, f64, f64)| {
            let &(a, b) = out.last().expect("nonempty pressure outline");
            let (dx, dy) = (a - x, b - y);
            if dx == 0. && dy == 0. {
                return;
            }
            for i in 1..24 {
                let (sin, cos) = (i as f64 * PI / 24.).sin_cos();
                out.push((x + dx * cos + dy * sin, y + dy * cos - dx * sin));
            }
        };
        cap(&mut polygon, samples[samples.len() - 1]);
        polygon.extend(right.into_iter().rev());
        cap(&mut polygon, samples[0]);
    }
    let mut result = Vec::with_capacity(polygon.len() + 1);
    for (i, (x, y)) in polygon.into_iter().enumerate() {
        result.push(json!({"type":if i==0 {"move"}else{"line"},"x":x,"y":y}));
    }
    result.push(json!({"type":"close"}));
    Ok(result)
}
