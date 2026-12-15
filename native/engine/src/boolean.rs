//! Boolean operations on filled, rectilinear vector layers in a strict, uncompressed
//! `.crow` v3 file, matching `src/tools/boolean-ops.ts`. Operands are rectangles or any
//! closed contours whose edges alternate between horizontal and vertical, so earlier
//! results, holes and islands included, can be combined again. Curves never are.
//!
//! As in the web editor, operands are top-level vector layers in selection order: the
//! first is the subject, the second the clip, and merge unions every operand in turn.
//! The result is a new editable vector layer on top of the board. Its closed move/line
//! contours have nonzero winding, so holes run opposite to their outlines. Clipper
//! orientation applies, and the result uses the first operand's transform and style.
//!
//! Geometry is exact. Every coordinate must lie on the web's 0.001 Clipper grid, and
//! rectilinear regions only ever reuse input coordinates. Nothing is approximated, so
//! anything else is refused: curves, rotation, scale, skew, and styles that a single
//! result layer cannot carry. Save copies every untouched layer's bytes and re-encodes
//! only the board's layer array header and the new layers. It then checks that the file
//! decodes to the source tree with only that array changed.
use crate::checked::{self, equivalent};
use crate::crow::{payload, MAX_BYTES};
use crate::lettering::{count_ids, locate, unique, verify, Step, MALFORMED};
use rmp::decode::read_array_len;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use uuid::Uuid;

const NO_BOARD: &str = "No board with that ID";
const NOT_FOUND: &str = "No top-level layer with that ID on this board";
const AMBIGUOUS: &str = "The board or layer ID is missing or not unique in this document";
const TIMELINE: &str = "Boolean operations support static boards only";
const OPERANDS: &str = "Choose two distinct vector layers, or two or more to merge";
const NOT_VECTOR: &str = "Boolean operations need vector layers";
const LOCKED: &str = "A chosen layer is locked";
const NOT_RECT: &str =
    "Each path must have alternating horizontal and vertical edges in a closed contour on a 0.001 grid";
const TRANSFORM: &str = "Rotated, scaled or skewed layers are not supported";
const STYLE: &str =
    "Operands must be visible and share one solid fill, stroke, opacity, blend mode and effects";
const EMPTY: &str = "The operation leaves no shape";
const COMPLEX: &str = "Too many path corners or result segments";
const RANGE: &str = "Result coordinates must lie within ±65536";
const TOO_LARGE: &str = "Project exceeds 16 MiB";

const MAX_COORD: f64 = 65_536.;
// The same bound in thousandths, the web's Clipper SCALE.
const LIMIT: i64 = 65_536_000;
const MAX_RECTS: usize = 128;
// Contour corners over all operands: as many as MAX_RECTS rectangles, so the grid
// between them stays at most 256 by 256 edges.
const MAX_CORNERS: usize = 4 * MAX_RECTS;
const MAX_SEGMENTS: usize = 16_384;
const MAX_HISTORY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
    Xor,
    Divide,
    Trim,
    Merge,
}

impl BooleanOp {
    /// The web `BooleanOp` string, also used in the result layer's name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Union => "union",
            Self::Subtract => "subtract",
            Self::Intersect => "intersect",
            Self::Xor => "xor",
            Self::Divide => "divide",
            Self::Trim => "trim",
            Self::Merge => "merge",
        }
    }
}

// A contour corner in thousandths, board space, and its winding step: adding the step
// to every point at or below and right of the corner, over all of a contour's corners,
// gives the contour's winding number everywhere.
type Corner = ([i64; 2], i64);

struct Original {
    // Encoded layer, relative to the payload.
    span: Range<usize>,
    value: Value,
    unique: bool,
}

#[derive(Clone)]
enum Entry {
    Source(usize),
    Made(Arc<Value>),
}

pub struct VectorBoolean {
    source: Vec<u8>,
    board: usize,
    // The board's encoded `layers` array, relative to the payload.
    span: Range<usize>,
    originals: Vec<Original>,
    layers: Vec<Entry>,
    undo: VecDeque<Vec<Entry>>,
    redo: Vec<Vec<Entry>>,
}

impl VectorBoolean {
    pub fn open(bytes: &[u8], board_id: &str) -> Result<Self, String> {
        let payload = payload(bytes)?;
        let document = checked::read(payload)?.document;
        let mut ids = HashMap::new();
        count_ids(&document, &mut ids);
        let boards = document["artboards"].as_array().ok_or(MALFORMED)?;
        let mut hits = boards
            .iter()
            .enumerate()
            .filter(|(_, b)| b["id"] == board_id);
        let (board, found) = hits.next().ok_or(NO_BOARD)?;
        if hits.next().is_some() || !unique(&ids, &found["id"]) {
            return Err(AMBIGUOUS.into());
        }
        // Frames override layers by ID and cels hold separate layer copies.
        if !found["animation"].is_null() {
            return Err(TIMELINE.into());
        }
        let layers = found["layers"].as_array().ok_or(MALFORMED)?;
        let span = locate(payload, &address(board))?;
        let mut input = &payload[span.clone()];
        if read_array_len(&mut input).map_err(|_| MALFORMED)? as usize != layers.len() {
            return Err(MALFORMED.into());
        }
        let mut originals = Vec::with_capacity(layers.len());
        for layer in layers {
            if !layer["id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && !id.chars().any(char::is_control))
            {
                return Err(AMBIGUOUS.into());
            }
            let start = span.end - input.len();
            skip(&mut input)?;
            originals.push(Original {
                span: start..span.end - input.len(),
                value: layer.clone(),
                unique: unique(&ids, &layer["id"]),
            });
        }
        if !input.is_empty() {
            return Err(MALFORMED.into());
        }
        Ok(Self {
            source: bytes.to_vec(),
            board,
            span,
            layers: (0..originals.len()).map(Entry::Source).collect(),
            originals,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    /// Current top-level layer IDs, bottom to top.
    pub fn layer_ids(&self) -> Vec<&str> {
        self.layers
            .iter()
            .map(|e| self.value(e)["id"].as_str().expect("validated layer ID"))
            .collect()
    }

    /// Adds the result on top of the board and, if asked, removes the operands, as
    /// `performBooleanOp` does. Returns the new layer's ID. On error nothing changes.
    pub fn apply(
        &mut self,
        op: BooleanOp,
        layer_ids: &[&str],
        delete_originals: bool,
    ) -> Result<String, String> {
        let count = layer_ids.len();
        // The web deletes surplus selected layers without using them; refuse instead.
        if count < 2
            || (op != BooleanOp::Merge && count != 2)
            || count > MAX_RECTS
            || (1..count).any(|i| layer_ids[..i].contains(&layer_ids[i]))
        {
            return Err(OPERANDS.into());
        }
        let mut picked = Vec::with_capacity(count);
        for &id in layer_ids {
            let mut hits =
                (self.layers.iter().enumerate()).filter(|(_, e)| self.value(e)["id"] == id);
            let (at, entry) = hits.next().ok_or(NOT_FOUND)?;
            if hits.next().is_some()
                || matches!(entry, Entry::Source(i) if !self.originals[*i].unique)
            {
                return Err(AMBIGUOUS.into());
            }
            picked.push(at);
        }
        let operands: Vec<&Value> = (picked.iter())
            .map(|&at| self.value(&self.layers[at]))
            .collect();
        let corners = (operands.iter().copied())
            .map(operand)
            .collect::<Result<Vec<_>, _>>()?;
        shared(&operands)?;
        let first = operands[0];
        let paths = combine(op, &corners, translation(&first["transform"])?)?;
        let layer = result(op, first, paths);
        let id = layer["id"].as_str().expect("generated layer ID").to_owned();

        let mut next = self.layers.clone();
        next.push(Entry::Made(Arc::new(layer)));
        if delete_originals {
            picked.sort_unstable();
            for at in picked.into_iter().rev() {
                next.remove(at);
            }
        }
        // A state that cannot be saved never enters history.
        self.encode(&next)?;
        self.undo
            .push_back(std::mem::replace(&mut self.layers, next));
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
        self.redo.clear();
        Ok(id)
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop_back() else {
            return false;
        };
        self.redo
            .push(std::mem::replace(&mut self.layers, previous));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo
            .push_back(std::mem::replace(&mut self.layers, next));
        true
    }

    pub fn is_modified(&self) -> bool {
        self.layers.len() != self.originals.len()
            || (self.layers.iter().enumerate())
                .any(|(i, e)| !matches!(e, Entry::Source(j) if *j == i))
    }

    /// A new file. The original layer stack returns the source bytes exactly.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        if !self.is_modified() {
            return Ok(self.source.clone());
        }
        self.encode(&self.layers)
    }

    fn value<'a>(&'a self, entry: &'a Entry) -> &'a Value {
        match entry {
            Entry::Source(i) => &self.originals[*i].value,
            Entry::Made(value) => value,
        }
    }

    fn encode(&self, layers: &[Entry]) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(self.source.len());
        out.extend_from_slice(&self.source[..16 + self.span.start]);
        rmp::encode::write_array_len(&mut out, layers.len() as u32).map_err(|_| MALFORMED)?;
        for entry in layers {
            match entry {
                Entry::Source(i) => {
                    let span = &self.originals[*i].span;
                    out.extend_from_slice(&self.source[16 + span.start..16 + span.end]);
                }
                Entry::Made(value) => {
                    rmp_serde::encode::write(&mut out, &**value).map_err(|e| e.to_string())?
                }
            }
            if out.len() > MAX_BYTES {
                return Err(TOO_LARGE.into());
            }
        }
        out.extend_from_slice(&self.source[16 + self.span.end..]);
        if out.len() > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        let len = (out.len() - 16) as u32;
        out[12..16].copy_from_slice(&len.to_le_bytes());
        let expected = layers.iter().map(|e| self.value(e).clone()).collect();
        verify(
            &self.source,
            &out,
            &address(self.board),
            Value::Array(expected),
        )?;
        Ok(out)
    }
}

fn address(board: usize) -> Vec<Step> {
    vec![
        Step::Key("artboards"),
        Step::Index(board),
        Step::Key("layers"),
    ]
}

fn skip(input: &mut &[u8]) -> Result<(), String> {
    let mut reader = rmp_serde::Deserializer::new(input);
    reader.set_max_depth(20);
    serde::de::IgnoredAny::deserialize(&mut reader).map_err(|e| e.to_string())?;
    Ok(())
}

// Unknown or extra styling would be lost by the result, so only empty values pass.
fn absent(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

// Board-space corners of every path, with their winding steps.
fn operand(layer: &Value) -> Result<Vec<Corner>, String> {
    if layer["type"] != "vector" {
        return Err(NOT_VECTOR.into());
    }
    // A missing or non-boolean lock is treated as locked.
    if layer["locked"] != false {
        return Err(LOCKED.into());
    }
    for (key, value) in layer.as_object().ok_or(MALFORMED)? {
        // shapeParams only regenerates the operand, which the result replaces.
        let known = matches!(
            key.as_str(),
            "id" | "name"
                | "type"
                | "visible"
                | "locked"
                | "opacity"
                | "blendMode"
                | "transform"
                | "effects"
                | "paths"
                | "fill"
                | "stroke"
                | "shapeParams"
        );
        if !known && !absent(value) {
            return Err(STYLE.into());
        }
    }
    let effects = &layer["effects"];
    // Gradient, pattern and noise fills depend on the shape's bounds.
    if layer["visible"] != true
        || layer["fill"]["type"] != "solid"
        || !(effects.is_null() || effects.is_array())
    {
        return Err(STYLE.into());
    }
    let [tx, ty] = translation(&layer["transform"])?;
    let paths = layer["paths"]
        .as_array()
        .filter(|p| !p.is_empty())
        .ok_or(NOT_RECT)?;
    let mut corners = Vec::new();
    for path in paths {
        let found = contour(path)?;
        if corners.len() + found.len() > MAX_CORNERS {
            return Err(COMPLEX.into());
        }
        corners.extend(
            found
                .into_iter()
                .map(|([x, y], step)| ([x + tx, y + ty], step)),
        );
    }
    Ok(corners)
}

// Effect IDs differ between layers and are regenerated for the result.
fn shared(layers: &[&Value]) -> Result<(), String> {
    let style = |layer: &Value| {
        let effects = (layer["effects"].as_array().into_iter().flatten())
            .map(|effect| {
                let mut effect = effect.clone();
                if let Some(fields) = effect.as_object_mut() {
                    fields.remove("id");
                }
                effect
            })
            .collect();
        [
            layer["fill"].clone(),
            layer["stroke"].clone(),
            layer["opacity"].clone(),
            layer["blendMode"].clone(),
            Value::Array(effects),
        ]
    };
    let first = style(layers[0]);
    for layer in &layers[1..] {
        if !first
            .iter()
            .zip(&style(layer))
            .all(|(a, b)| equivalent(a, b))
        {
            return Err(STYLE.into());
        }
    }
    Ok(())
}

// The web maps points by scale and translation only, ignoring rotation.
fn translation(transform: &Value) -> Result<[i64; 2], String> {
    let fields = transform.as_object().ok_or(TRANSFORM)?;
    let fixed = transform["scaleX"].as_f64() == Some(1.)
        && transform["scaleY"].as_f64() == Some(1.)
        && transform["rotation"].as_f64() == Some(0.);
    let extra = fields.iter().any(|(key, value)| match key.as_str() {
        "x" | "y" | "anchorX" | "anchorY" | "scaleX" | "scaleY" | "rotation" => false,
        "skewX" | "skewY" => value.as_f64() != Some(0.),
        _ => true,
    });
    if !fixed || extra {
        return Err(TRANSFORM.into());
    }
    Ok([
        milli(&transform["x"]).ok_or(TRANSFORM)?,
        milli(&transform["y"]).ok_or(TRANSFORM)?,
    ])
}

// Thousandths, only when the number is exactly the double nearest to them.
fn milli(value: &Value) -> Option<i64> {
    let v = value.as_f64().filter(|v| v.abs() <= MAX_COORD)?;
    let m = (v * 1000.).round();
    (m / 1000. == v).then_some(m as i64)
}

// msgpackr writes integral numbers with integer markers, and so does the result.
fn number(milli: i64) -> Value {
    if milli % 1000 == 0 {
        (milli / 1000).into()
    } else {
        (milli as f64 / 1000.).into()
    }
}

// A closed contour of nonzero-length edges that alternate between horizontal and
// vertical, so it has an even number of corners, at least four. It may be a hole or
// cross itself: its nonzero winding is exact either way. Each vertical edge adds one
// to the winding right of it, between its ends, signed by direction; that is a step of
// +1 at its end corner and -1 at its start corner. Every corner ends or starts exactly
// one vertical edge, so its step is +1 when the edge into it is vertical, else -1.
fn contour(path: &Value) -> Result<Vec<Corner>, String> {
    let rule = &path["fillRule"];
    if path["closed"] != true || !(rule.is_null() || rule == "nonzero") {
        return Err(NOT_RECT.into());
    }
    let segments = path["segments"].as_array().ok_or(NOT_RECT)?;
    let mut points: Vec<[i64; 2]> = Vec::new();
    for (n, segment) in segments.iter().enumerate() {
        match segment["type"].as_str() {
            Some("move") if n == 0 => {}
            Some("line") if n > 0 => {}
            Some("close") if n > 0 && n + 1 == segments.len() => continue,
            _ => return Err(NOT_RECT.into()),
        }
        let (Some(x), Some(y)) = (milli(&segment["x"]), milli(&segment["y"])) else {
            return Err(NOT_RECT.into());
        };
        // One more than the budget, for a repeated first point.
        if points.len() > MAX_CORNERS {
            return Err(COMPLEX.into());
        }
        points.push([x, y]);
    }
    if points.len() > 1 && points.last() == points.first() {
        points.pop();
    }
    let count = points.len();
    if count < 4 {
        return Err(NOT_RECT.into());
    }
    if count > MAX_CORNERS {
        return Err(COMPLEX.into());
    }
    // Some(true) for a vertical edge, Some(false) for a horizontal one.
    let vertical = |p: [i64; 2], q: [i64; 2]| match (p[0] == q[0], p[1] == q[1]) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    };
    (0..count)
        .map(|k| {
            let (p, q, r) = (
                points[(k + count - 1) % count],
                points[k],
                points[(k + 1) % count],
            );
            match (vertical(p, q), vertical(q, r)) {
                (Some(into), Some(out)) if into != out => Ok((q, if into { 1 } else { -1 })),
                _ => Err(NOT_RECT.into()),
            }
        })
        .collect()
}

// Clipper with nonzero fill for both subject and clip, on the cells between all edges.
fn combine(
    op: BooleanOp,
    operands: &[Vec<Corner>],
    [ox, oy]: [i64; 2],
) -> Result<Vec<Value>, String> {
    if operands.iter().map(Vec::len).sum::<usize>() > MAX_CORNERS {
        return Err(COMPLEX.into());
    }
    let axis = |k: usize| {
        let mut values: Vec<i64> = (operands.iter().flatten())
            .map(|(point, _)| point[k])
            .collect();
        values.sort_unstable();
        values.dedup();
        values
    };
    let (xs, ys) = (axis(0), axis(1));
    let fills: Vec<Vec<bool>> = operands.iter().map(|o| coverage(&xs, &ys, o)).collect();
    let (a, b) = (&fills[0], &fills[1]);
    let both = |f: fn(bool, bool) -> bool| -> Vec<bool> {
        a.iter().zip(b).map(|(&p, &q)| f(p, q)).collect()
    };
    let regions = match op {
        BooleanOp::Union => vec![both(|p, q| p || q)],
        BooleanOp::Subtract => vec![both(|p, q| p && !q)],
        BooleanOp::Intersect => vec![both(|p, q| p && q)],
        BooleanOp::Xor | BooleanOp::Trim => vec![both(|p, q| p != q)],
        // Intersection contours first, then the difference, in one layer.
        BooleanOp::Divide => vec![both(|p, q| p && q), both(|p, q| p && !q)],
        BooleanOp::Merge => vec![fills[1..].iter().fold(a.clone(), |acc, f| {
            acc.iter().zip(f).map(|(&p, &q)| p || q).collect()
        })],
    };
    let mut loops = Vec::new();
    for region in &regions {
        trace(&xs, &ys, region, &mut loops);
    }
    if loops.is_empty() {
        return Err(EMPTY.into());
    }
    if loops.iter().map(|l| l.len() + 1).sum::<usize>() > MAX_SEGMENTS {
        return Err(COMPLEX.into());
    }
    // Paths are stored in the first operand's space, which the result layer keeps.
    loops
        .into_iter()
        .map(|corners| {
            let mut segments = Vec::with_capacity(corners.len() + 1);
            for (n, [x, y]) in corners.into_iter().enumerate() {
                let (x, y) = (x - ox, y - oy);
                if x.abs() > LIMIT || y.abs() > LIMIT {
                    return Err(RANGE.into());
                }
                let kind = if n == 0 { "move" } else { "line" };
                segments.push(json!({"type": kind, "x": number(x), "y": number(y)}));
            }
            segments.push(json!({"type": "close"}));
            Ok(json!({"id": Uuid::new_v4().to_string(), "segments": segments, "closed": true}))
        })
        .collect()
}

// Nonzero winding per cell, row by row.
fn coverage(xs: &[i64], ys: &[i64], corners: &[Corner]) -> Vec<bool> {
    let (w, h) = (xs.len() - 1, ys.len() - 1);
    let stride = w + 1;
    let mut winding = vec![0i64; stride * (h + 1)];
    let at = |axis: &[i64], v: i64| axis.binary_search(&v).unwrap_or_else(|i| i);
    for &([x, y], step) in corners {
        winding[at(ys, y) * stride + at(xs, x)] += step;
    }
    for j in 0..=h {
        for i in 1..=w {
            winding[j * stride + i] += winding[j * stride + i - 1];
        }
    }
    for j in 1..=h {
        for i in 0..=w {
            winding[j * stride + i] += winding[(j - 1) * stride + i];
        }
    }
    (0..h)
        .flat_map(|j| (0..w).map(move |i| j * stride + i))
        .map(|k| winding[k] != 0)
        .collect()
}

// Boundary loops with the inside on the right in y-down coordinates: outlines have
// positive shoelace area and holes negative, as Clipper returns them. Each loop starts
// at its top-left corner; loops follow in the order of those corners, by row. Regions
// touching only at a corner become separate loops. Collinear points are dropped.
fn trace(xs: &[i64], ys: &[i64], inside: &[bool], loops: &mut Vec<Vec<[i64; 2]>>) {
    const E: usize = 0;
    const S: usize = 1;
    const W: usize = 2;
    let (w, h) = (xs.len() - 1, ys.len() - 1);
    let at = |i: usize, j: usize| i < w && j < h && inside[j * w + i];
    // Edge leaving vertex (i, j) in direction d: east, south, west, north.
    let edge = |i: usize, j: usize, d: usize| {
        let (l, u) = (i.wrapping_sub(1), j.wrapping_sub(1));
        match d {
            E => at(i, j) && !at(i, u),
            S => at(l, j) && !at(i, j),
            W => at(l, u) && !at(l, j),
            _ => at(i, u) && !at(l, u),
        }
    };
    let mut seen = vec![0u8; (w + 1) * (h + 1)];
    for j in 0..=h {
        for i in 0..=w {
            for d in 0..4 {
                if seen[j * (w + 1) + i] & 1 << d != 0 || !edge(i, j, d) {
                    continue;
                }
                let (mut ci, mut cj, mut cd) = (i, j, d);
                let mut corners = Vec::new();
                let mut last = 4;
                loop {
                    seen[cj * (w + 1) + ci] |= 1 << cd;
                    if cd != last {
                        corners.push([xs[ci], ys[cj]]);
                        last = cd;
                    }
                    match cd {
                        E => ci += 1,
                        S => cj += 1,
                        W => ci -= 1,
                        _ => cj -= 1,
                    }
                    // Right, straight, left. Each boundary vertex has an exit.
                    cd = [(cd + 1) % 4, cd, (cd + 3) % 4]
                        .into_iter()
                        .find(|&n| edge(ci, cj, n))
                        .expect("closed boundary");
                    if (ci, cj, cd) == (i, j, d) {
                        break;
                    }
                }
                loops.push(corners);
            }
        }
    }
}

// The web result layer, keeping the shared style the operands were checked to have.
fn result(op: BooleanOp, first: &Value, paths: Vec<Value>) -> Value {
    let effects: Vec<Value> = (first["effects"].as_array().into_iter().flatten())
        .map(|effect| {
            let mut effect = effect.clone();
            if let Some(id) = effect.get_mut("id") {
                *id = Uuid::new_v4().to_string().into();
            }
            effect
        })
        .collect();
    json!({
        "id": Uuid::new_v4().to_string(),
        "name": format!("{} result", op.name()),
        "type": "vector",
        "visible": true,
        "locked": false,
        "opacity": first.get("opacity").cloned().unwrap_or_else(|| 1.into()),
        "blendMode": first.get("blendMode").cloned().unwrap_or_else(|| "normal".into()),
        "transform": first["transform"].clone(),
        "effects": effects,
        "paths": paths,
        "fill": first["fill"].clone(),
        "stroke": first["stroke"].clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::BooleanOp::*;
    use super::*;
    use crate::checked::{Chunk, Project};
    use std::collections::BTreeMap;

    const RGBA: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const AB: &[&str] = &["a", "b"];
    const ORIGINAL: [&str; 5] = ["paint", "a", "panel", "b", "c"];

    fn file(document: Value) -> Vec<u8> {
        let chunk = Chunk {
            width: 2,
            height: 1,
            data: &RGBA,
        };
        let chunks = BTreeMap::from([("chunk", chunk)]);
        crate::crow::write(&Project { document, chunks }).unwrap()
    }

    // A web rectangle tool layer: paths at the origin, placed by translation.
    fn rect(id: &str, [x0, y0, x1, y1]: [i64; 4], [tx, ty]: [i64; 2]) -> Value {
        json!({"id": id, "type": "vector", "name": id, "visible": true, "locked": false,
            "opacity": 0.75, "blendMode": "multiply",
            "transform": {"x": tx, "y": ty, "scaleX": 1, "scaleY": 1, "rotation": 0},
            "effects": [{"id": format!("{id}-fx"), "type": "drop-shadow", "enabled": true,
                "params": {"offsetX": 2, "blur": 4.5}}],
            "paths": [{"id": format!("{id}-p"), "closed": true, "segments": [
                {"type": "move", "x": x0, "y": y0}, {"type": "line", "x": x1, "y": y0},
                {"type": "line", "x": x1, "y": y1}, {"type": "line", "x": x0, "y": y1},
                {"type": "close"}]}],
            "fill": {"type": "solid", "color": "#4a7dff", "opacity": 1},
            "stroke": null,
            "shapeParams": {"shapeType": "rectangle", "width": x1 - x0, "height": y1 - y0,
                "cornerRadius": 0}})
    }

    // In board space: a = [5, 15]², b = [10, 20]², c = [40, 50]². A nested child is
    // not a top-level layer, so the web cannot select it for a boolean.
    fn base() -> Value {
        json!({"id": "doc", "metadata": {"title": "Bool"}, "future": {"keep": [1, 2.5, "x"]},
            "artboards": [{"id": "board", "name": "Page", "width": 64, "height": 64, "layers": [
                {"id": "paint", "type": "raster", "name": "Paint", "locked": false,
                    "imageChunkId": "chunk", "width": 2, "height": 1},
                rect("a", [0, 0, 10, 10], [5, 5]),
                {"id": "panel", "type": "group", "name": "Panel", "locked": false,
                    "children": [rect("n", [0, 0, 4, 4], [0, 0])]},
                rect("b", [10, 10, 20, 20], [0, 0]),
                rect("c", [40, 40, 50, 50], [0, 0])]}]})
    }

    // b = [8, 12]² sits inside a.
    fn holed() -> Value {
        let mut d = base();
        *layer(&mut d, 3) = rect("b", [8, 8, 12, 12], [0, 0]);
        d
    }

    fn layer(d: &mut Value, index: usize) -> &mut Value {
        &mut d["artboards"][0]["layers"][index]
    }

    fn open(bytes: &[u8]) -> VectorBoolean {
        VectorBoolean::open(bytes, "board").unwrap()
    }

    fn layers_of(bytes: &[u8]) -> Vec<Value> {
        let document = checked::read(&bytes[16..]).unwrap().document;
        document["artboards"][0]["layers"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn n(v: f64) -> Value {
        if v.fract() == 0. {
            (v as i64).into()
        } else {
            v.into()
        }
    }

    // Corners of a web boolean path: move, lines, close.
    fn outline(path: &Value) -> Vec<[f64; 2]> {
        assert_eq!(path["closed"], true);
        assert!(path["id"].is_string());
        assert_eq!(path.as_object().unwrap().len(), 3);
        let segments = path["segments"].as_array().unwrap();
        assert_eq!(segments.last().unwrap(), &json!({"type": "close"}));
        segments[..segments.len() - 1]
            .iter()
            .enumerate()
            .map(|(i, s)| {
                assert_eq!(s["type"], if i == 0 { "move" } else { "line" });
                let [x, y] = ["x", "y"].map(|k| s[k].as_f64().unwrap());
                // Integral values keep integer markers.
                assert_eq!((&s["x"], &s["y"]), (&n(x), &n(y)));
                [x, y]
            })
            .collect()
    }

    fn area(c: &[[f64; 2]]) -> f64 {
        (0..c.len())
            .map(|i| {
                let (p, q) = (c[i], c[(i + 1) % c.len()]);
                p[0] * q[1] - q[0] * p[1]
            })
            .sum()
    }

    // A closed move/line path through the given corners.
    fn polyline(id: &str, corners: &[[f64; 2]]) -> Value {
        let mut segments: Vec<Value> = (corners.iter().enumerate())
            .map(|(i, &[x, y])| {
                let kind = if i == 0 { "move" } else { "line" };
                json!({"type": kind, "x": n(x), "y": n(y)})
            })
            .collect();
        segments.push(json!({"type": "close"}));
        json!({"id": id, "closed": true, "segments": segments})
    }

    // Steps down to the right from the origin, then back along the bottom and left side:
    // 2 * steps + 2 corners.
    fn staircase(steps: usize, unit: f64) -> Vec<[f64; 2]> {
        let mut corners = vec![[0., 0.]];
        for i in 1..=steps {
            let x = i as f64 * unit;
            corners.extend([[x, x - unit], [x, x]]);
        }
        corners.push([0., steps as f64 * unit]);
        corners
    }

    fn contours(layer: &Value) -> Vec<Vec<[f64; 2]>> {
        layer["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(outline)
            .collect()
    }

    #[test]
    fn union_replaces_operands_with_one_contour_in_the_first_layers_space() {
        let bytes = file(base());
        let mut s = open(&bytes);
        assert_eq!(s.layer_ids(), ORIGINAL);
        assert_eq!(s.save().unwrap(), bytes);
        let id = s.apply(Union, AB, true).unwrap();
        assert_eq!(s.layer_ids(), ["paint", "panel", "c", id.as_str()]);

        let out = s.save().unwrap();
        let project = checked::read(&out[16..]).unwrap();
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);
        let layers = project.document["artboards"][0]["layers"]
            .as_array()
            .unwrap();
        let src = base();
        let old = src["artboards"][0]["layers"].as_array().unwrap();
        assert_eq!(
            layers[..3],
            [old[0].clone(), old[2].clone(), old[4].clone()]
        );
        let mut rest = project.document.clone();
        rest["artboards"][0]["layers"] = Value::Null;
        let mut expected_rest = base();
        expected_rest["artboards"][0]["layers"] = Value::Null;
        assert_eq!(rest, expected_rest);

        let result = &layers[3];
        let paths = result["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 1);
        let corners = outline(&paths[0]);
        let expected = [
            [0., 0.],
            [10., 0.],
            [10., 5.],
            [15., 5.],
            [15., 15.],
            [5., 15.],
            [5., 10.],
            [0., 10.],
        ];
        assert_eq!(corners, expected);
        assert!(area(&corners) > 0.);

        // The web result's fields, with the operands' shared style and a fresh effect ID.
        let mut got = result.clone();
        assert!(!["a-fx", "b-fx"].contains(&got["effects"][0]["id"].as_str().unwrap()));
        got["effects"][0]["id"] = "fx".into();
        got["paths"] = Value::Null;
        assert_eq!(
            got,
            json!({"id": id, "name": "union result", "type": "vector", "visible": true,
                "locked": false, "opacity": 0.75, "blendMode": "multiply",
                "transform": {"x": 5, "y": 5, "scaleX": 1, "scaleY": 1, "rotation": 0},
                "effects": [{"id": "fx", "type": "drop-shadow", "enabled": true,
                    "params": {"offsetX": 2, "blur": 4.5}}],
                "paths": null,
                "fill": {"type": "solid", "color": "#4a7dff", "opacity": 1},
                "stroke": null})
        );
    }

    #[test]
    fn subtract_keeps_the_hole_as_a_reversed_contour_through_save_and_reload() {
        let bytes = file(holed());
        let mut s = open(&bytes);
        let id = s.apply(Subtract, AB, true).unwrap();
        let out = s.save().unwrap();

        let reopened = open(&out);
        assert_eq!(reopened.layer_ids(), ["paint", "panel", "c", id.as_str()]);
        assert!(!reopened.is_modified());
        assert_eq!(reopened.save().unwrap(), out);
        let layers = layers_of(&out);
        let paths = layers[3]["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        let (outer, hole) = (outline(&paths[0]), outline(&paths[1]));
        assert_eq!(outer, [[0., 0.], [10., 0.], [10., 10.], [0., 10.]]);
        assert_eq!(hole, [[3., 3.], [3., 7.], [7., 7.], [7., 3.]]);
        assert!(area(&outer) > 0. && area(&hole) < 0.);

        // The holed result is an operand again. A disjoint union must keep the hole.
        let mut again = open(&out);
        let merged = again.apply(Union, &[id.as_str(), "c"], true).unwrap();
        let combined = again.save().unwrap();
        assert_eq!(
            open(&combined).layer_ids(),
            ["paint", "panel", merged.as_str()]
        );
        let layers = layers_of(&combined);
        let paths = layers[2]["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 3);
        let contours = paths.iter().map(outline).collect::<Vec<_>>();
        assert!(contours.contains(&outer) && contours.contains(&hole));
        assert!(contours.contains(&vec![[35., 35.], [45., 35.], [45., 45.], [35., 45.]]));
        assert!(again.undo() && !again.is_modified() && !again.undo());
        assert_eq!(again.save().unwrap(), out);
        assert!(again.redo());
        assert_eq!(again.save().unwrap(), combined);

        // A stepped, nonrectangular result is an operand too, from the saved file.
        let mut irregular = open(&file(base()));
        let result = irregular.apply(Union, AB, true).unwrap();
        let l_shape = irregular.save().unwrap();
        let mut stepped = open(&l_shape);
        let joined = stepped.apply(Union, &[result.as_str(), "c"], true).unwrap();
        assert_eq!(stepped.layer_ids(), ["paint", "panel", joined.as_str()]);
        let layers = layers_of(&stepped.save().unwrap());
        let contours: Vec<_> = layers[2]["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(outline)
            .collect();
        assert_eq!(
            contours,
            [
                vec![
                    [0., 0.],
                    [10., 0.],
                    [10., 5.],
                    [15., 5.],
                    [15., 15.],
                    [5., 15.],
                    [5., 10.],
                    [0., 10.]
                ],
                vec![[35., 35.], [45., 35.], [45., 45.], [35., 45.]],
            ]
        );
        assert!(stepped.undo() && !stepped.is_modified());
        assert_eq!(stepped.save().unwrap(), l_shape);

        // The first ID is the subject, as in the web editor: the hole minus the frame is empty.
        let mut swapped = open(&bytes);
        assert_eq!(
            swapped.apply(Subtract, &["b", "a"], true).err().as_deref(),
            Some(EMPTY)
        );
        assert_eq!(swapped.layer_ids(), ORIGINAL);
        assert_eq!(swapped.save().unwrap(), bytes);
    }

    #[test]
    fn divide_lists_the_intersection_before_the_difference() {
        let bytes = file(holed());
        let mut s = open(&bytes);
        s.apply(Divide, AB, true).unwrap();
        let layers = layers_of(&s.save().unwrap());
        assert_eq!(layers[3]["name"], "divide result");
        let paths: Vec<_> = layers[3]["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(outline)
            .collect();
        assert_eq!(
            paths,
            [
                vec![[3., 3.], [7., 3.], [7., 7.], [3., 7.]],
                vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
                vec![[3., 3.], [3., 7.], [7., 7.], [7., 3.]],
            ]
        );
    }

    #[test]
    fn intersect_xor_and_merge_follow_operand_order_on_the_exact_grid() {
        let mut doc = base();
        // b's left edge at 10.25 stays a float; integral coordinates stay integers.
        for k in [0, 3] {
            layer(&mut doc, 3)["paths"][0]["segments"][k]["x"] = json!(10.25);
        }
        let bytes = file(doc);
        let mut s = open(&bytes);

        // b first: the result keeps b's identity transform, so paths are in board space.
        let cut = s.apply(Intersect, &["b", "a"], false).unwrap();
        let xor = s.apply(Xor, AB, false).unwrap();
        let merged = s.apply(Merge, &["c", "a", "b"], false).unwrap();
        let mut ids = ORIGINAL.to_vec();
        ids.extend([cut.as_str(), xor.as_str(), merged.as_str()]);
        assert_eq!(s.layer_ids(), ids);

        let layers = layers_of(&s.save().unwrap());
        let shapes = |i: usize| -> Vec<Vec<[f64; 2]>> {
            layers[i]["paths"]
                .as_array()
                .unwrap()
                .iter()
                .map(outline)
                .collect()
        };
        assert_eq!(layers[5]["name"], "intersect result");
        assert_eq!(layers[5]["transform"]["x"], 0);
        assert_eq!(
            shapes(5),
            [vec![[10.25, 10.], [15., 10.], [15., 15.], [10.25, 15.]]]
        );
        // Regions touching only at corners stay separate contours.
        assert_eq!(layers[6]["name"], "xor result");
        assert_eq!(layers[6]["transform"]["x"], 5);
        assert_eq!(
            shapes(6),
            [
                vec![
                    [0., 0.],
                    [10., 0.],
                    [10., 5.],
                    [5.25, 5.],
                    [5.25, 10.],
                    [0., 10.]
                ],
                vec![
                    [10., 5.],
                    [15., 5.],
                    [15., 15.],
                    [5.25, 15.],
                    [5.25, 10.],
                    [10., 10.]
                ],
            ]
        );
        assert_eq!(layers[7]["name"], "merge result");
        assert_eq!(
            shapes(7),
            [
                vec![
                    [5., 5.],
                    [15., 5.],
                    [15., 10.],
                    [20., 10.],
                    [20., 20.],
                    [10.25, 20.],
                    [10.25, 15.],
                    [5., 15.]
                ],
                vec![[40., 40.], [50., 40.], [50., 50.], [40., 50.]],
            ]
        );
        // Trim is the web's XOR.
        let mut t = open(&bytes);
        let trim = t.apply(Trim, AB, true).unwrap();
        let trimmed = layers_of(&t.save().unwrap());
        assert_eq!(trimmed.last().unwrap()["id"], trim.as_str());
        assert_eq!(
            trimmed.last().unwrap()["paths"].as_array().unwrap().len(),
            2
        );
    }

    #[test]
    fn undo_redo_restore_exact_bytes_and_saved_results_stay_editable() {
        let bytes = file(base());
        let mut s = open(&bytes);
        assert!(!s.undo() && !s.redo());
        // Intersecting rectangles gives a rectangle, which can be combined again.
        let cut = s.apply(Intersect, AB, true).unwrap();
        let one = s.save().unwrap();
        let joined = s.apply(Union, &[cut.as_str(), "c"], true).unwrap();
        let two = s.save().unwrap();
        assert_eq!(s.layer_ids(), ["paint", "panel", joined.as_str()]);
        let shapes: Vec<_> = layers_of(&two)[2]["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(outline)
            .collect();
        // cut kept a's translation (5, 5), so c sits at 35..45 in its space.
        assert_eq!(
            shapes,
            [
                vec![[5., 5.], [10., 5.], [10., 10.], [5., 10.]],
                vec![[35., 35.], [45., 35.], [45., 45.], [35., 45.]],
            ]
        );

        assert!(s.undo());
        assert_eq!(s.layer_ids(), ["paint", "panel", "c", cut.as_str()]);
        assert_eq!(s.save().unwrap(), one);
        assert!(s.undo() && !s.undo() && !s.is_modified());
        assert_eq!(s.layer_ids(), ORIGINAL);
        assert_eq!(s.save().unwrap(), bytes);
        assert!(s.redo() && s.redo() && !s.redo());
        assert_eq!(s.save().unwrap(), two);

        // A new edit after undo drops the redo branch.
        assert!(s.undo());
        s.apply(Union, &[cut.as_str(), "c"], false).unwrap();
        assert!(!s.redo());

        // The intersect result reloads as an ordinary rectangle layer.
        let mut reloaded = open(&one);
        assert_eq!(reloaded.save().unwrap(), one);
        reloaded.apply(Union, &[cut.as_str(), "c"], true).unwrap();
        let again: Vec<_> = layers_of(&reloaded.save().unwrap())[2]["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(outline)
            .collect();
        assert_eq!(again, shapes);
    }

    #[test]
    fn keeping_originals_copies_their_bytes_and_keeps_ids_unique() {
        let bytes = file(base());
        let mut s = open(&bytes);
        let id = s.apply(Merge, &["b", "a"], false).unwrap();
        let out = s.save().unwrap();
        let (layers, old) = (layers_of(&out), layers_of(&bytes));
        assert_eq!(layers[..5], old[..]);
        assert_eq!(layers[5]["id"], id.as_str());
        assert_eq!(layers[5]["transform"], old[3]["transform"]);
        assert_eq!(
            outline(&layers[5]["paths"][0]),
            [
                [5., 5.],
                [15., 5.],
                [15., 10.],
                [20., 10.],
                [20., 20.],
                [10., 20.],
                [10., 15.],
                [5., 15.]
            ]
        );
        let document = checked::read(&out[16..]).unwrap().document;
        let mut ids = HashMap::new();
        count_ids(&document, &mut ids);
        assert!(ids.values().all(|&count| count == 1), "{ids:?}");

        // Everything before the array, its five layers and everything after keep their bytes.
        let (start, end) = (16 + s.span.start, 16 + s.span.end);
        let tail = bytes.len() - end;
        assert_eq!(out[..12], bytes[..12]);
        assert_eq!(out[16..start], bytes[16..start]);
        assert_eq!((bytes[start], out[start]), (0x95, 0x96));
        assert_eq!(out[start + 1..end], bytes[start + 1..end]);
        assert_eq!(out[out.len() - tail..], bytes[end..]);
    }

    #[test]
    fn results_with_holes_and_nested_islands_are_exact_operands_after_reload() {
        let mut doc = base();
        doc["artboards"][0]["layers"] = json!([
            rect("frame", [0, 0, 30, 30], [0, 0]),
            rect("hole", [10, 10, 20, 20], [0, 0]),
            rect("island", [13, 13, 17, 17], [0, 0]),
            // Board [25, 40] x [12, 18], crossing the frame's right edge.
            rect("bar", [0, 0, 15, 6], [25, 12]),
            rect("probe", [12, 12, 18, 18], [0, 0]),
        ]);
        let mut s = open(&file(doc));
        let ring = s.apply(Subtract, &["frame", "hole"], true).unwrap();
        let nested = s.apply(Union, &[ring.as_str(), "island"], true).unwrap();
        assert_eq!(s.layer_ids(), ["bar", "probe", nested.as_str()]);
        let saved = s.save().unwrap();

        let outer = vec![[0., 0.], [30., 0.], [30., 30.], [0., 30.]];
        let hole = vec![[10., 10.], [10., 20.], [20., 20.], [20., 10.]];
        let island = vec![[13., 13.], [17., 13.], [17., 17.], [13., 17.]];
        let shapes = contours(&layers_of(&saved)[2]);
        assert_eq!(shapes, [outer, hole.clone(), island.clone()]);
        assert!(area(&shapes[0]) > 0. && area(&shapes[1]) < 0. && area(&shapes[2]) > 0.);

        let mut reopened = open(&saved);
        assert_eq!(reopened.save().unwrap(), saved);
        // The bar notches the outline; the hole and island are untouched.
        let notched = reopened
            .apply(Subtract, &[nested.as_str(), "bar"], false)
            .unwrap();
        // Inside the probe the hole cancels the outline except over the island.
        let inner = reopened
            .apply(Intersect, &[nested.as_str(), "probe"], false)
            .unwrap();
        assert_eq!(
            reopened.layer_ids(),
            [
                "bar",
                "probe",
                nested.as_str(),
                notched.as_str(),
                inner.as_str()
            ]
        );
        let out = reopened.save().unwrap();
        let layers = layers_of(&out);
        assert_eq!(layers[..3], layers_of(&saved)[..]);
        assert_eq!(
            contours(&layers[3]),
            [
                vec![
                    [0., 0.],
                    [30., 0.],
                    [30., 12.],
                    [25., 12.],
                    [25., 18.],
                    [30., 18.],
                    [30., 30.],
                    [0., 30.]
                ],
                hole,
                island.clone(),
            ]
        );
        assert_eq!(contours(&layers[4]), [island]);

        // Results of results reopen unchanged and undo back to the saved bytes.
        let again = open(&out);
        assert!(!again.is_modified());
        assert_eq!(again.save().unwrap(), out);
        assert!(reopened.undo() && reopened.undo() && !reopened.undo());
        assert_eq!(reopened.save().unwrap(), saved);
    }

    #[test]
    fn stepped_paths_combine_exactly_in_the_first_layers_space() {
        // a's path becomes a two-step staircase; at a's (5, 5) it covers [5, 10] x [5, 10]
        // and [5, 15] x [10, 15] on the board, overlapping b = [10, 20]².
        let mut doc = base();
        layer(&mut doc, 1)["paths"] = json!([polyline("a-p", &staircase(2, 5.))]);
        let bytes = file(doc);
        let mut s = open(&bytes);
        let id = s.apply(Union, AB, true).unwrap();
        let layers = layers_of(&s.save().unwrap());
        assert_eq!(layers[3]["id"], id.as_str());
        assert_eq!(layers[3]["transform"]["x"], 5);
        assert_eq!(
            contours(&layers[3]),
            [vec![
                [0., 0.],
                [5., 0.],
                [5., 5.],
                [15., 5.],
                [15., 15.],
                [5., 15.],
                [5., 10.],
                [0., 10.]
            ]]
        );

        // A hand-made ring: an outline and a reversed inner contour in one layer. The hole
        // stays empty when b only fills part of it, as nonzero winding requires.
        let mut doc = base();
        layer(&mut doc, 1)["paths"] = json!([
            polyline("a-o", &[[0., 0.], [10., 0.], [10., 10.], [0., 10.]]),
            polyline("a-h", &[[2., 2.], [2., 8.], [8., 8.], [8., 2.]]),
        ]);
        *layer(&mut doc, 3) = rect("b", [8, 8, 12, 12], [0, 0]);
        let mut s = open(&file(doc));
        s.apply(Xor, AB, true).unwrap();
        let layers = layers_of(&s.save().unwrap());
        // In a's space b is [3, 7]², inside the hole, so XOR adds it as an island.
        assert_eq!(
            contours(&layers[3]),
            [
                vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
                vec![[2., 2.], [2., 8.], [8., 8.], [8., 2.]],
                vec![[3., 3.], [7., 3.], [7., 7.], [3., 7.]],
            ]
        );
    }

    #[test]
    fn invalid_layer_ids_block_open() {
        for bad in [Value::Null, json!(0), json!(""), json!("a\n")] {
            let mut doc = base();
            layer(&mut doc, 0)["id"] = bad;
            assert_eq!(
                VectorBoolean::open(&file(doc), "board").err().as_deref(),
                Some(AMBIGUOUS)
            );
        }
    }

    #[test]
    fn unsupported_inputs_are_refused_without_history_or_changes() {
        type Case = (
            fn(&mut Value),
            BooleanOp,
            &'static [&'static str],
            &'static str,
        );
        let cases: &[Case] = &[
            (
                |d| {
                    layer(d, 1)["paths"][0]["segments"][2] = json!({"type": "cubic",
                        "cp1x": 10, "cp1y": 0, "cp2x": 10, "cp2y": 10, "x": 10, "y": 10})
                },
                Union,
                AB,
                NOT_RECT,
            ),
            (
                |d| layer(d, 1)["paths"][0]["segments"][2]["x"] = json!(11),
                Union,
                AB,
                NOT_RECT,
            ),
            (
                |d| layer(d, 1)["paths"][0]["segments"][1]["x"] = json!(10.0005),
                Union,
                AB,
                NOT_RECT,
            ),
            (
                |d| layer(d, 1)["paths"][0]["closed"] = false.into(),
                Union,
                AB,
                NOT_RECT,
            ),
            (
                |d| layer(d, 3)["paths"][0]["fillRule"] = "evenodd".into(),
                Union,
                AB,
                NOT_RECT,
            ),
            (|d| layer(d, 1)["paths"] = json!([]), Union, AB, NOT_RECT),
            (
                |d| *layer(d, 1) = rect("a", [0, 0, 0, 10], [5, 5]),
                Union,
                AB,
                NOT_RECT,
            ),
            (
                |d| layer(d, 1)["transform"]["rotation"] = 15.into(),
                Union,
                AB,
                TRANSFORM,
            ),
            (
                |d| layer(d, 3)["transform"]["scaleY"] = 2.into(),
                Union,
                AB,
                TRANSFORM,
            ),
            (
                |d| layer(d, 1)["transform"]["skewX"] = 0.5.into(),
                Union,
                AB,
                TRANSFORM,
            ),
            (
                |d| layer(d, 3)["transform"]["x"] = 0.0001.into(),
                Union,
                AB,
                TRANSFORM,
            ),
            (
                |d| layer(d, 3)["fill"]["color"] = "#ff0000".into(),
                Union,
                AB,
                STYLE,
            ),
            (
                |d| {
                    for i in [1, 3] {
                        layer(d, i)["fill"] = json!({"type": "gradient", "opacity": 1});
                    }
                },
                Union,
                AB,
                STYLE,
            ),
            (
                |d| {
                    for i in [1, 3] {
                        layer(d, i)["fill"] = Value::Null;
                    }
                },
                Union,
                AB,
                STYLE,
            ),
            (
                |d| layer(d, 3)["stroke"] = json!({"width": 2, "color": "#000000"}),
                Union,
                AB,
                STYLE,
            ),
            (|d| layer(d, 3)["opacity"] = 1.into(), Union, AB, STYLE),
            (
                |d| layer(d, 3)["effects"][0]["params"]["blur"] = 9.into(),
                Union,
                AB,
                STYLE,
            ),
            (|d| layer(d, 1)["visible"] = false.into(), Union, AB, STYLE),
            (
                |d| layer(d, 1)["mask"] = json!({"id": "m", "type": "vector", "paths": []}),
                Union,
                AB,
                STYLE,
            ),
            (
                |d| layer(d, 1)["additionalStrokes"] = json!([{"width": 1}]),
                Union,
                AB,
                STYLE,
            ),
            (|d| layer(d, 3)["locked"] = true.into(), Union, AB, LOCKED),
            (
                |d| {
                    layer(d, 3).as_object_mut().unwrap().remove("locked");
                },
                Union,
                AB,
                LOCKED,
            ),
            (|_| {}, Union, &["a", "paint"], NOT_VECTOR),
            (|_| {}, Union, &["a", "panel"], NOT_VECTOR),
            (|_| {}, Union, &["a", "n"], NOT_FOUND),
            (|_| {}, Union, &["a", "missing"], NOT_FOUND),
            (|_| {}, Union, &["a", "b", "c"], OPERANDS),
            (|_| {}, Subtract, &["a", "a"], OPERANDS),
            (|_| {}, Merge, &["a"], OPERANDS),
            (|_| {}, Intersect, &["a", "c"], EMPTY),
            (
                |d| layer(d, 4)["effects"][0]["id"] = "a".into(),
                Union,
                AB,
                AMBIGUOUS,
            ),
            (
                |d| {
                    layer(d, 1)["transform"]["x"] = 65536.into();
                    layer(d, 3)["transform"]["x"] = (-65536).into();
                },
                Union,
                AB,
                RANGE,
            ),
            (
                |d| {
                    let path = layer(d, 1)["paths"][0].clone();
                    layer(d, 1)["paths"] = Value::Array(vec![path; MAX_RECTS]);
                },
                Union,
                AB,
                COMPLEX,
            ),
            // Consecutive edges must turn: no collinear corner, no doubling back.
            (
                |d| {
                    layer(d, 1)["paths"] = json!([polyline(
                        "a-p",
                        &[[0., 0.], [5., 0.], [10., 0.], [10., 10.], [0., 10.]]
                    )])
                },
                Union,
                AB,
                NOT_RECT,
            ),
            (
                |d| {
                    layer(d, 1)["paths"] = json!([polyline(
                        "a-p",
                        &[[0., 0.], [10., 0.], [10., 10.], [10., 5.], [0., 5.]]
                    )])
                },
                Union,
                AB,
                NOT_RECT,
            ),
            // A stepped contour with one diagonal edge.
            (
                |d| {
                    layer(d, 1)["paths"] = json!([polyline(
                        "a-p",
                        &[
                            [0., 0.],
                            [5., 0.],
                            [5., 5.],
                            [10., 5.],
                            [10., 10.],
                            [0., 9.]
                        ]
                    )])
                },
                Union,
                AB,
                NOT_RECT,
            ),
            // One operand may use the whole corner budget, but not with another beside it.
            (
                |d| layer(d, 1)["paths"] = json!([polyline("a-p", &staircase(255, 1.))]),
                Union,
                AB,
                COMPLEX,
            ),
            (
                |d| layer(d, 1)["paths"] = json!([polyline("a-p", &staircase(256, 1.))]),
                Union,
                AB,
                COMPLEX,
            ),
        ];
        for (index, (mutate, op, ids, reason)) in cases.iter().enumerate() {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            let mut s = open(&bytes);
            assert_eq!(
                s.apply(*op, ids, true).err().as_deref(),
                Some(*reason),
                "case {index}"
            );
            assert!(!s.is_modified() && !s.undo() && !s.redo(), "case {index}");
            assert_eq!(s.layer_ids(), ORIGINAL, "case {index}");
            assert_eq!(s.save().unwrap(), bytes, "case {index}");
        }
    }

    #[test]
    fn only_unique_static_boards_of_valid_files_open() {
        let refused = |d: Value, board: &str| VectorBoolean::open(&file(d), board).err();
        let mut animated = base();
        animated["artboards"][0]["animation"] = json!({"frames": []});
        assert_eq!(refused(animated, "board").as_deref(), Some(TIMELINE));
        assert_eq!(refused(base(), "other").as_deref(), Some(NO_BOARD));
        let mut clash = base();
        clash["id"] = "board".into();
        assert_eq!(refused(clash, "board").as_deref(), Some(AMBIGUOUS));

        let bytes = file(base());
        let mut cut = bytes.clone();
        cut.pop();
        assert!(VectorBoolean::open(&cut, "board").is_err());
        let mut v2 = bytes.clone();
        v2[6] = 2;
        assert!(VectorBoolean::open(&v2, "board").is_err());
    }
}
