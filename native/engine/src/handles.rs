//! Move one control point or anchor of an existing cubic segment on a vector layer in a
//! strict, uncompressed `.crow` v3 file.
//!
//! As with `Lettering`, the source is never re-encoded. Save splices only the changed
//! coordinate numbers, so key order, other number encodings, layers, masks and raster
//! chunks keep their exact bytes, then checks that the result decodes to the source tree
//! with only that segment's coordinates changed.
use crate::checked;
use crate::crow::{payload, MAX_BYTES};
use crate::lettering::{board_name, count_ids, locate, steps, unique, verify, Step, MALFORMED};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

const NOT_FOUND: &str = "No cubic segment at that index on that board, vector layer and path";
const LOCKED: &str = "The vector layer or an enclosing group is locked";
const AMBIGUOUS: &str = "The board, layer or path ID is missing or not unique in this document";
const TIMELINE: &str = "Handle editing supports static boards only";
const PARAMETRIC: &str = "Parametric shapes regenerate their paths in the web editor";
const UNSAFE: &str = "Layer names and path IDs must not contain control characters";
const RANGE: &str = "Coordinates must be finite numbers within ±65536";
// The native renderer refuses anything larger, so a save must not produce it.
const MAX_COORD: f64 = 65_536.;
const MAX_HISTORY: usize = 1024;
// Indexed by `Handle as usize * 2`, then x before y.
const KEYS: [&str; 6] = ["cp1x", "cp1y", "cp2x", "cp2y", "x", "y"];
const PLACEMENT: &str = "Snapping needs the artboard's numeric x, y, width and height";
const TRANSFORMED: &str = "Snapping supports translated layers in untransformed groups only";
const GUIDES: &str = "Artboard guides must hold horizontal and vertical lists of numbers";
const OPTIONS: &str =
    "Snapping needs a positive finite zoom and threshold, and a grid size of at least 1";
// The web `Transform` fields. Anything else could change where the layer sits.
const TRANSFORM_KEYS: [&str; 9] = [
    "x", "y", "scaleX", "scaleY", "rotation", "skewX", "skewY", "anchorX", "anchorY",
];

/// The web editor store's snap preferences, field for field. Layer-edge snapping
/// (`snapToLayers`) is not supported.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapOptions {
    /// `snapEnabled`
    pub enabled: bool,
    /// `snapToGuides`
    pub guides: bool,
    /// `snapToGrid`; the grid also has to be shown, as in the web editor.
    pub grid: bool,
    /// `showGrid`
    pub show_grid: bool,
    /// `snapToArtboard`: edges and centre.
    pub artboard: bool,
    /// `snapToPixel`
    pub pixel: bool,
    /// `gridSize`, document units.
    pub grid_size: f64,
    /// `snapThreshold`, screen pixels.
    pub threshold: f64,
    /// `viewport.zoom`; the document tolerance is `threshold / zoom`.
    pub zoom: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapped {
    /// As `set` returns: false when the point was already there.
    pub moved: bool,
    /// Document-space snap lines to draw, as `snapLinesV` and `snapLinesH`.
    pub vertical: Option<f64>,
    pub horizontal: Option<f64>,
}

// Where layer coordinates sit in the document, mapped as the web node tool maps them.
struct Frame {
    // Document position of layer point (0, 0).
    origin: [f64; 2],
    // Artboard x, y, width, height.
    board: [f64; 4],
    // Artboard-relative vertical then horizontal guides, so they index by axis.
    guides: Result<[Vec<f64>; 2], &'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Control1,
    Control2,
    Anchor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CubicSegmentInfo {
    pub board_id: String,
    pub board_name: String,
    pub layer_id: String,
    pub name: String,
    pub path_id: String,
    pub segment: usize,
    /// In `Handle` order: control 1, control 2, end anchor.
    pub points: [[f64; 2]; 3],
}

/// Segments that `CubicHandles::open` accepts, by board, then bottom to top, depth first.
pub fn list_cubic_segments(bytes: &[u8]) -> Result<Vec<CubicSegmentInfo>, String> {
    let project = checked::read(payload(bytes)?)?;
    let mut list = Vec::new();
    scan(&project.document, &mut |f| {
        if f.refusal.is_none() {
            list.push(CubicSegmentInfo {
                board_id: f.board_id.into(),
                board_name: f.board_name.into(),
                layer_id: f.layer_id.into(),
                name: f.name.into(),
                path_id: f.path_id.into(),
                segment: f.segment,
                points: f.points,
            });
        }
    })?;
    Ok(list)
}

pub struct CubicHandles {
    source: Vec<u8>,
    // Encoded coordinate values in `KEYS` order, relative to the payload.
    spans: Vec<Range<usize>>,
    steps: Vec<Step>,
    segment: Value,
    start: Result<[f64; 2], &'static str>,
    original: [[f64; 2]; 3],
    points: [[f64; 2]; 3],
    // Each entry holds the point a handle had before the edit it reverses.
    undo: VecDeque<(Handle, [f64; 2])>,
    redo: Vec<(Handle, [f64; 2])>,
    // A refusal only blocks snapping; plain edits do not need the placement.
    frame: Result<Frame, &'static str>,
}

impl CubicHandles {
    pub fn open(
        bytes: &[u8],
        board_id: &str,
        layer_id: &str,
        path_id: &str,
        segment: usize,
    ) -> Result<Self, String> {
        let payload = payload(bytes)?;
        let project = checked::read(payload)?;
        let (mut hits, mut target) = (0, None);
        scan(&project.document, &mut |f| {
            if f.board_id == board_id
                && f.layer_id == layer_id
                && f.path_id == path_id
                && f.segment == segment
            {
                hits += 1;
                target.get_or_insert_with(|| {
                    (f.board, f.layer.to_vec(), f.path, f.points, f.refusal)
                });
            }
        })?;
        let (board, layer, path, points, refusal) = target.ok_or(NOT_FOUND)?;
        if hits > 1 {
            return Err(AMBIGUOUS.into());
        }
        if let Some(reason) = refusal {
            return Err(reason.into());
        }
        let address = || {
            let mut at = steps(board, &layer, "paths");
            at.extend([
                Step::Index(path),
                Step::Key("segments"),
                Step::Index(segment),
            ]);
            at
        };
        let mut value = &project.document;
        let steps = address();
        for step in &steps[..steps.len() - 1] {
            value = match *step {
                Step::Key(key) => &value[key],
                Step::Index(index) => &value[index],
            };
        }
        let start = segment_start(value.as_array().ok_or(MALFORMED)?, segment);
        let value = &value[segment];
        let mut spans = Vec::with_capacity(KEYS.len());
        for key in KEYS {
            let mut at = address();
            at.push(Step::Key(key));
            let span = locate(payload, &at)?;
            // The byte walk must land on the number held by the validated tree.
            if !matches!(number(&payload[span.clone()]), Some(n) if Some(n) == value[key].as_f64())
            {
                return Err(MALFORMED.into());
            }
            spans.push(span);
        }
        Ok(Self {
            source: bytes.to_vec(),
            spans,
            steps,
            start,
            segment: value.clone(),
            original: points,
            points,
            undo: VecDeque::new(),
            redo: Vec::new(),
            frame: frame(&project.document, board, &layer),
        })
    }

    pub fn start(&self) -> Result<[f64; 2], String> {
        self.start.map_err(str::to_owned)
    }

    pub fn origin(&self) -> Result<[f64; 2], String> {
        self.frame
            .as_ref()
            .map(|f| f.origin)
            .map_err(|e| e.to_string())
    }

    /// Artboard grid lines are offset by the layer's translation.
    pub fn grid_origin(&self) -> Result<[f64; 2], String> {
        let f = self.frame.as_ref().map_err(|e| e.to_string())?;
        Ok([f.board[0] - f.origin[0], f.board[1] - f.origin[1]])
    }

    /// Vertical and horizontal guide or artboard targets in layer coordinates.
    pub fn snap_lines(&self, guides: bool) -> Result<[Vec<f64>; 2], String> {
        let frame = self.frame.as_ref().map_err(|e| e.to_string())?;
        let offsets = self.grid_origin()?;
        let guides = guides
            .then(|| frame.guides.as_ref().map_err(|e| e.to_string()))
            .transpose()?;
        Ok(std::array::from_fn(|axis| {
            let offset = offsets[axis];
            if let Some(lines) = guides {
                lines[axis].iter().map(|line| line + offset).collect()
            } else {
                let length = frame.board[axis + 2];
                vec![offset, offset + length / 2., offset + length]
            }
        }))
    }

    pub fn point(&self, handle: Handle) -> [f64; 2] {
        self.points[handle as usize]
    }

    pub fn is_modified(&self) -> bool {
        self.points != self.original
    }

    /// Moves one point, both coordinates. Ok(false) when it is already there; history is
    /// then untouched.
    pub fn set(&mut self, handle: Handle, x: f64, y: f64) -> Result<bool, String> {
        if !in_range(x) || !in_range(y) {
            return Err(RANGE.into());
        }
        let point = &mut self.points[handle as usize];
        if *point == [x, y] {
            return Ok(false);
        }
        let before = std::mem::replace(point, [x, y]);
        self.undo.push_back((handle, before));
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
        self.redo.clear();
        Ok(true)
    }

    /// `set`, after snapping the point's document position as the web `snapPoint` does
    /// to guides, grid and artboard edges. `x` and `y` are layer coordinates, as for
    /// `set`. With snapping disabled, or no target enabled, the point moves to `x`, `y`
    /// exactly. A refusal leaves the point and both history stacks unchanged.
    pub fn snap(
        &mut self,
        handle: Handle,
        x: f64,
        y: f64,
        options: &SnapOptions,
    ) -> Result<Snapped, String> {
        let ([x, y], [vertical, horizontal]) = self.preview_snap(x, y, options)?;
        Ok(Snapped {
            moved: self.set(handle, x, y)?,
            vertical,
            horizontal,
        })
    }

    /// The target is layer-local. Its guide lines are in document coordinates.
    pub fn preview_snap(
        &self,
        x: f64,
        y: f64,
        options: &SnapOptions,
    ) -> Result<([f64; 2], [Option<f64>; 2]), String> {
        if !in_range(x) || !in_range(y) {
            return Err(RANGE.into());
        }
        let grid = options.grid && options.show_grid;
        let active =
            options.enabled && (options.guides || grid || options.artboard || options.pixel);
        let mut target = [x, y];
        let mut lines = [None, None];
        if active {
            let positive = |v: f64| v.is_finite() && v > 0.;
            let size = options.grid_size;
            if !positive(options.zoom)
                || !positive(options.threshold)
                || (grid && !(size.is_finite() && size >= 1.))
            {
                return Err(OPTIONS.into());
            }
            let frame = self.frame.as_ref().map_err(|e| e.to_string())?;
            let guides = if options.guides {
                Some(frame.guides.as_ref().map_err(|e| e.to_string())?)
            } else {
                None
            };
            let tolerance = options.threshold / options.zoom;
            for axis in 0..2 {
                let at = frame.origin[axis] + target[axis];
                let (start, length) = (frame.board[axis], frame.board[axis + 2]);
                // Same order as the web editor, which keeps the first of equal distances.
                let candidates = guides
                    .into_iter()
                    .flat_map(|g| &g[axis])
                    .map(|&g| start + g)
                    .chain(grid.then(|| js_round((at - start) / size) * size + start))
                    .chain(
                        options
                            .artboard
                            .then_some([start, start + length / 2., start + length])
                            .into_iter()
                            .flatten(),
                    );
                let (mut best, mut distance) = (None, tolerance);
                for candidate in candidates {
                    if (at - candidate).abs() < distance {
                        distance = (at - candidate).abs();
                        best = Some(candidate);
                    }
                }
                if options.pixel {
                    best = Some(js_round(best.unwrap_or(at)));
                }
                if let Some(line) = best {
                    target[axis] = line - frame.origin[axis];
                }
                lines[axis] = best;
            }
        }
        if !target.iter().all(|&v| in_range(v)) {
            return Err(RANGE.into());
        }
        Ok((target, lines))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some((handle, point)) = self.undo.pop_back() else {
            return false;
        };
        let after = std::mem::replace(&mut self.points[handle as usize], point);
        self.redo.push((handle, after));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((handle, point)) = self.redo.pop() else {
            return false;
        };
        let before = std::mem::replace(&mut self.points[handle as usize], point);
        // Undo and redo together never exceed the cap, so this cannot overflow it.
        self.undo.push_back((handle, before));
        true
    }

    /// Split a saved cubic at its midpoint. The caller keeps both copies for history.
    pub fn subdivide(&self) -> Result<Vec<u8>, String> {
        let source = self.save()?;
        let raw = payload(&source)?;
        let (Step::Index(index), path) = self.steps.split_last().ok_or(MALFORMED)? else {
            return Err(MALFORMED.into());
        };
        let index = *index;
        let mut project = checked::read(raw)?;
        let mut value = &mut project.document;
        for step in path {
            if matches!(step, Step::Key("paths")) {
                // The browser derives fill and pivot bounds from endpoints only. Even a
                // geometrically exact split can move the whole layer or stretch a fill.
                let t = &value["transform"];
                let pivot = ["anchorX", "anchorY"].iter().any(|k| {
                    !t[*k].is_null() && t[*k].as_f64().is_none_or(|v| (v - 0.5).abs() > 0.001)
                });
                if (pivot && translation(t).is_err())
                    || matches!(value["fill"]["type"].as_str(), Some("gradient" | "noise"))
                    || !value["extrude3d"].is_null()
                    || (!value["envelope"].is_null() && value["envelope"]["preset"] != "none")
                    || !value["stroke"]["wiggle"].is_null()
                    || !value["stroke"]["widthProfile"].is_null()
                    || ["additionalFills", "additionalStrokes"].iter().any(|k| {
                        !value[*k].is_null() && !value[*k].as_array().is_some_and(Vec::is_empty)
                    })
                {
                    return Err(
                        "Splitting this styled or transformed curve could change its appearance"
                            .into(),
                    );
                }
            }
            value = match *step {
                Step::Key(key) => value.get_mut(key),
                Step::Index(i) => value.get_mut(i),
            }
            .ok_or(MALFORMED)?;
        }
        let segments = value.as_array_mut().ok_or(MALFORMED)?;
        // There is no lossless rule for assigning per-segment extensions to the two halves.
        if segments[index].as_object().ok_or(MALFORMED)?.len() != KEYS.len() + 1 {
            return Err("Cannot split a curve with extra segment data".into());
        }
        let p = self.start()?;
        let [a, b, q] = self.points;
        let half =
            |l: [f64; 2], r: [f64; 2]| [l[0] + (r[0] - l[0]) * 0.5, l[1] + (r[1] - l[1]) * 0.5];
        let ab = half(a, b);
        let left = half(p, a);
        let right = half(b, q);
        let l = half(left, ab);
        let r = half(ab, right);
        let segment = |a: [f64; 2], b: [f64; 2], q: [f64; 2]| {
            let mut cubic = serde_json::json!({"type":"cubic"});
            for (key, n) in KEYS.iter().zip([a, b, q].into_iter().flatten()) {
                cubic[*key] = if n.fract() == 0. {
                    (n as i64).into()
                } else {
                    n.into()
                };
            }
            cubic
        };
        let halves = [segment(left, l, half(l, r)), segment(r, right, q)];
        let span = locate(raw, path)?;
        let target = locate(raw, &self.steps)?;
        let mut body = &raw[span.clone()];
        let count = rmp::decode::read_array_len(&mut body).map_err(|_| MALFORMED)?;
        let first = span.end - body.len();
        if count as usize != segments.len() || target.start < first || target.end > span.end {
            return Err(MALFORMED.into());
        }
        let mut out = source[..16 + span.start].to_vec();
        rmp::encode::write_array_len(&mut out, count + 1).map_err(|_| MALFORMED)?;
        out.extend_from_slice(&raw[first..target.start]);
        for cubic in &halves {
            rmp_serde::encode::write_named(&mut out, cubic).map_err(|e| e.to_string())?;
        }
        out.extend_from_slice(&raw[target.end..]);
        if out.len() > MAX_BYTES {
            return Err("Project exceeds 16 MiB".into());
        }
        let length = (out.len() - 16) as u32;
        out[12..16].copy_from_slice(&length.to_le_bytes());
        segments.splice(index..=index, halves);
        verify(&source, &out, path, value.take())?;
        Ok(out)
    }

    /// A new file. Unchanged coordinates keep their source bytes, so the original
    /// points return the source exactly.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        let coordinate = |points: &[[f64; 2]; 3], i: usize| points[i / 2][i % 2];
        let mut changed: Vec<usize> = (0..KEYS.len())
            .filter(|&i| coordinate(&self.points, i) != coordinate(&self.original, i))
            .collect();
        if changed.is_empty() {
            return Ok(self.source.clone());
        }
        changed.sort_by_key(|&i| self.spans[i].start);
        let mut out = Vec::with_capacity(self.source.len() + 9 * KEYS.len());
        let mut expected = self.segment.clone();
        let mut copied = 0;
        for i in changed {
            let span = &self.spans[i];
            out.extend_from_slice(&self.source[copied..16 + span.start]);
            expected[KEYS[i]] = encode(&mut out, coordinate(&self.points, i))?;
            copied = 16 + span.end;
        }
        out.extend_from_slice(&self.source[copied..]);
        if out.len() > MAX_BYTES {
            return Err("Project exceeds 16 MiB".into());
        }
        let len = (out.len() - 16) as u32;
        out[12..16].copy_from_slice(&len.to_le_bytes());
        verify(&self.source, &out, &self.steps, expected)?;
        Ok(out)
    }
}

fn segment_start(segments: &[Value], index: usize) -> Result<[f64; 2], &'static str> {
    let start = segments[..index]
        .last()
        .ok_or("The curve needs a start anchor")?;
    if !matches!(
        start["type"].as_str(),
        Some("move" | "line" | "quadratic" | "cubic" | "arc")
    ) {
        return Err("The curve needs a preceding anchor");
    }
    let coordinate = |key: &str| start[key].as_f64().filter(|&v| in_range(v)).ok_or(RANGE);
    Ok([coordinate("x")?, coordinate("y")?])
}

fn in_range(value: f64) -> bool {
    // NaN fails the comparison too.
    value.abs() <= MAX_COORD
}

// msgpackr writes integral JS numbers with integer markers; match it so a browser
// round trip does not re-encode the value.
fn encode(out: &mut Vec<u8>, value: f64) -> Result<Value, String> {
    if value.fract() == 0. {
        rmp::encode::write_sint(out, value as i64).map_err(|_| MALFORMED)?;
        Ok((value as i64).into())
    } else {
        rmp::encode::write_f64(out, value).map_err(|_| MALFORMED)?;
        Ok(value.into())
    }
}

fn number(mut bytes: &[u8]) -> Option<f64> {
    let value = f64::deserialize(&mut rmp_serde::Deserializer::new(&mut bytes)).ok()?;
    bytes.is_empty().then_some(value)
}

// JavaScript's Math.round: halves go toward positive infinity, unlike f64::round.
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.
    } else {
        floor
    }
}

fn frame(doc: &Value, board: usize, layer: &[usize]) -> Result<Frame, &'static str> {
    // Frame coordinates can exceed the local editing range. Keep enough precision
    // to represent subpixel offsets when adding a handle to the document origin.
    const FRAME_LIMIT: f64 = (1_u32 << 24) as f64;
    let board = &doc["artboards"][board];
    let mut rect = [0.; 4];
    for (slot, key) in rect.iter_mut().zip(["x", "y", "width", "height"]) {
        *slot = board[key]
            .as_f64()
            .filter(|v| v.abs() <= FRAME_LIMIT)
            .ok_or(PLACEMENT)?;
    }
    let (mut layers, mut origin) = (&board["layers"], [rect[0], rect[1]]);
    for (depth, &index) in layer.iter().enumerate() {
        let item = &layers[index];
        let [x, y] = translation(&item["transform"])?;
        if depth + 1 == layer.len() {
            origin = [origin[0] + x, origin[1] + y];
            if !origin.into_iter().all(|v| v.abs() <= FRAME_LIMIT) {
                return Err(TRANSFORMED);
            }
        } else {
            // The renderer offsets children by a group's translation; the web node tool
            // does not, so the two would disagree on where the point is.
            if x != 0. || y != 0. {
                return Err(TRANSFORMED);
            }
            layers = &item["children"];
        }
    }
    Ok(Frame {
        origin,
        board: rect,
        guides: guides(&board["guides"]),
    })
}

// Scale, rotation and skew pivot around bounds the browser computes, so only a pure
// translation maps layer coordinates to the document exactly.
fn translation(t: &Value) -> Result<[f64; 2], &'static str> {
    let map = t.as_object().ok_or(TRANSFORMED)?;
    let is = |k: &str, v: f64| t[k].as_f64() == Some(v);
    let unset = |k: &str| t[k].is_null() || is(k, 0.);
    let anchor = |k: &str| t[k].is_null() || t[k].is_number();
    if map.keys().any(|k| !TRANSFORM_KEYS.contains(&k.as_str()))
        || !(is("scaleX", 1.) && is("scaleY", 1.) && is("rotation", 0.))
        || !(unset("skewX") && unset("skewY") && anchor("anchorX") && anchor("anchorY"))
    {
        return Err(TRANSFORMED);
    }
    match (t["x"].as_f64(), t["y"].as_f64()) {
        (Some(x), Some(y)) => Ok([x, y]),
        _ => Err(TRANSFORMED),
    }
}

// `Artboard.guides` is optional; when present both lists are required.
fn guides(value: &Value) -> Result<[Vec<f64>; 2], &'static str> {
    if value.is_null() {
        return Ok([Vec::new(), Vec::new()]);
    }
    let list = |key: &str| -> Result<Vec<f64>, &'static str> {
        let items = value[key].as_array().ok_or(GUIDES)?;
        items.iter().map(|g| g.as_f64().ok_or(GUIDES)).collect()
    };
    Ok([list("vertical")?, list("horizontal")?])
}

// Borrowed, so a scan over many segments allocates nothing per segment; callers copy
// out only the entries they keep.
struct Found<'a> {
    board_id: &'a str,
    board_name: &'a str,
    layer_id: &'a str,
    name: &'a str,
    path_id: &'a str,
    segment: usize,
    points: [[f64; 2]; 3],
    board: usize,
    // Layer indices from the board's top-level layers.
    layer: &'a [usize],
    path: usize,
    refusal: Option<&'static str>,
}

fn scan(doc: &Value, visit: &mut dyn FnMut(&Found<'_>)) -> Result<(), String> {
    let mut scan = Scan {
        ids: HashMap::new(),
        visit,
        board: 0,
        board_id: "",
        board_name: "",
        path: Vec::new(),
    };
    count_ids(doc, &mut scan.ids);
    for (index, board) in doc["artboards"]
        .as_array()
        .ok_or(MALFORMED)?
        .iter()
        .enumerate()
    {
        // Frames override layer state by ID and cels hold separate layer copies.
        let refusal = if !board["animation"].is_null() {
            Some(TIMELINE)
        } else if !unique(&scan.ids, &board["id"]) {
            Some(AMBIGUOUS)
        } else {
            None
        };
        scan.board = index;
        scan.board_id = board["id"].as_str().unwrap_or_default();
        scan.board_name = board_name(board, scan.board_id)?;
        scan.layers(&board["layers"], refusal)?;
    }
    Ok(())
}

struct Scan<'v, 'f> {
    ids: HashMap<&'v str, usize>,
    visit: &'f mut dyn FnMut(&Found<'_>),
    board: usize,
    board_id: &'v str,
    board_name: &'v str,
    path: Vec<usize>,
}

impl<'v> Scan<'v, '_> {
    fn layers(&mut self, layers: &'v Value, inherited: Option<&'static str>) -> Result<(), String> {
        for (index, layer) in layers.as_array().ok_or(MALFORMED)?.iter().enumerate() {
            self.path.push(index);
            // A missing or non-boolean lock is treated as locked.
            let refusal = inherited.or((layer["locked"] != false).then_some(LOCKED));
            match layer["type"].as_str() {
                Some("group") => self.layers(&layer["children"], refusal)?,
                // Mask paths are not listed: they belong to the mask, not this layer's art.
                Some("vector") => {
                    let refusal = refusal.or_else(|| self.refusal(layer));
                    self.vector(layer, refusal);
                }
                _ => {}
            }
            self.path.pop();
        }
        Ok(())
    }

    fn vector(&mut self, layer: &'v Value, refusal: Option<&'static str>) {
        let Some(paths) = layer["paths"].as_array() else {
            return;
        };
        for (p, path) in paths.iter().enumerate() {
            let Some(segments) = path["segments"].as_array() else {
                continue;
            };
            // Labels show path IDs. `unique` also rejects control characters, but would
            // report them as ambiguity, so check them first.
            let path_refusal = refusal
                .or(control(&path["id"]).then_some(UNSAFE))
                .or((!unique(&self.ids, &path["id"])).then_some(AMBIGUOUS));
            for (s, segment) in segments.iter().enumerate() {
                if segment["type"] != "cubic" {
                    continue;
                }
                let coords: Option<Vec<f64>> = KEYS
                    .iter()
                    .map(|k| segment[k].as_f64().filter(|&v| in_range(v)))
                    .collect();
                let c = coords.as_deref().unwrap_or(&[0.; 6]);
                (self.visit)(&Found {
                    board_id: self.board_id,
                    board_name: self.board_name,
                    layer_id: text(&layer["id"]),
                    name: text(&layer["name"]),
                    path_id: text(&path["id"]),
                    segment: s,
                    points: [[c[0], c[1]], [c[2], c[3]], [c[4], c[5]]],
                    board: self.board,
                    layer: &self.path,
                    path: p,
                    refusal: path_refusal.or(coords.is_none().then_some(RANGE)),
                });
            }
        }
    }

    fn refusal(&self, layer: &Value) -> Option<&'static str> {
        if !layer["shapeParams"].is_null() {
            Some(PARAMETRIC)
        } else if control(&layer["name"]) {
            Some(UNSAFE)
        } else if !unique(&self.ids, &layer["id"]) {
            Some(AMBIGUOUS)
        } else {
            None
        }
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn control(value: &Value) -> bool {
    text(value).chars().any(char::is_control)
}

#[cfg(test)]
mod snap_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked::{Chunk, Project};
    use serde_json::json;
    use std::collections::BTreeMap;

    const RGBA: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    fn file(document: Value) -> Vec<u8> {
        let chunk = Chunk {
            width: 2,
            height: 1,
            data: &RGBA,
        };
        let chunks = BTreeMap::from([("chunk", chunk)]);
        crate::crow::write(&Project { document, chunks }).unwrap()
    }

    // A vector layer with two paths inside a group, beside a locked raster. Its mask also
    // has a cubic. Unknown fields sit at the root and inside the target segment, and the
    // coordinates mix integer and float encodings.
    fn base() -> Value {
        let vector = json!({"id":"v","type":"vector","name":"Curve","visible":true,"locked":false,
            "paths":[
                {"id":"p","closed":false,"segments":[
                    {"type":"move","x":0,"y":0},
                    {"type":"cubic","cp1x":1.5,"cp1y":2,"cp2x":3,"cp2y":4.25,"x":10,"y":12,
                        "unknown":"keep"},
                    {"type":"line","x":20,"y":20}]},
                {"id":"q","closed":false,"segments":[
                    {"type":"move","x":5,"y":5},
                    {"type":"cubic","cp1x":-6,"cp1y":7,"cp2x":8,"cp2y":9,"x":10.5,"y":11}]}],
            "fill":null,"stroke":{"width":2,"color":"#000000"},
            "mask":{"id":"vm","type":"vector","locked":false,"visible":true,
                "paths":[{"id":"mp","closed":false,"segments":[
                    {"type":"move","x":0,"y":0},
                    {"type":"cubic","cp1x":1,"cp1y":1,"cp2x":2,"cp2y":2,"x":3,"y":3}]}]}});
        json!({"id":"doc","metadata":{"title":"Curves"},"future":{"keep":[1,2.5,"x"]},
            "artboards":[{"id":"board","name":"Page","width":64,"height":64,"layers":[
                {"id":"panel","type":"group","name":"Panel","locked":false,"children":[vector]},
                {"id":"paint","type":"raster","locked":true,"imageChunkId":"chunk",
                    "width":2,"height":1}]}]})
    }

    fn group(d: &mut Value) -> &mut Value {
        &mut d["artboards"][0]["layers"][0]
    }

    fn vector(d: &mut Value) -> &mut Value {
        &mut group(d)["children"][0]
    }

    fn cubic(d: &mut Value) -> &mut Value {
        &mut vector(d)["paths"][0]["segments"][1]
    }

    fn open(bytes: &[u8]) -> CubicHandles {
        CubicHandles::open(bytes, "board", "v", "p", 1).unwrap()
    }

    fn info(path_id: &str, points: [[f64; 2]; 3]) -> CubicSegmentInfo {
        CubicSegmentInfo {
            board_id: "board".into(),
            board_name: "Page".into(),
            layer_id: "v".into(),
            name: "Curve".into(),
            path_id: path_id.into(),
            segment: 1,
            points,
        }
    }

    #[test]
    fn lists_and_opens_only_cubic_segments_of_vector_layer_paths() {
        let bytes = file(base());
        assert_eq!(
            list_cubic_segments(&bytes).unwrap(),
            [
                info("p", [[1.5, 2.], [3., 4.25], [10., 12.]]),
                info("q", [[-6., 7.], [8., 9.], [10.5, 11.]]),
            ]
        );
        for (board, layer, path, segment) in [
            ("board", "v", "p", 0),
            ("board", "v", "p", 2),
            ("board", "v", "p", 3),
            ("board", "v", "q", 0),
            ("board", "v", "mp", 1),
            ("board", "vm", "mp", 1),
            ("board", "paint", "p", 1),
            ("board", "panel", "p", 1),
            ("other", "v", "p", 1),
        ] {
            assert_eq!(
                CubicHandles::open(&bytes, board, layer, path, segment)
                    .err()
                    .as_deref(),
                Some(NOT_FOUND)
            );
        }
        let mut cut = bytes.clone();
        cut.pop();
        assert!(list_cubic_segments(&cut).is_err());
        assert!(CubicHandles::open(&cut, "board", "v", "p", 1).is_err());
        let mut v2 = bytes.clone();
        v2[6] = 2;
        assert!(list_cubic_segments(&v2).is_err());
        assert!(CubicHandles::open(&v2, "board", "v", "p", 1).is_err());
    }

    #[test]
    fn subdivision_preserves_the_original_curve_and_unrelated_project_bytes() {
        let mut doc = base();
        assert!(open(&file(doc.clone())).subdivide().is_err());
        cubic(&mut doc).as_object_mut().unwrap().remove("unknown");
        let original = file(doc);
        let mut editor = open(&original);
        editor.set(Handle::Anchor, 14., 8.).unwrap();
        let source = editor.save().unwrap();
        let divided = editor.subdivide().unwrap();
        assert_eq!(editor.save().unwrap(), source);
        let first = open(&divided);
        let second = CubicHandles::open(&divided, "board", "v", "p", 2).unwrap();
        let at = |a: [f64; 2], p: [[f64; 2]; 3], t: f64| {
            let u = 1. - t;
            [0, 1].map(|i| {
                u * u * u * a[i]
                    + 3. * u * u * t * p[0][i]
                    + 3. * u * t * t * p[1][i]
                    + t * t * t * p[2][i]
            })
        };
        for i in 0..=64 {
            let t = i as f64 / 64.;
            let expected = at([0., 0.], editor.points, t);
            let actual = if t <= 0.5 {
                at([0., 0.], first.points, t * 2.)
            } else {
                at(first.points[2], second.points, t * 2. - 1.)
            };
            assert_eq!(actual, expected);
        }
        let original_end = locate(payload(&source).unwrap(), &editor.steps)
            .unwrap()
            .end;
        let new_end = locate(payload(&divided).unwrap(), &second.steps)
            .unwrap()
            .end;
        assert_eq!(&source[16 + original_end..], &divided[16 + new_end..]);
        assert!(editor.undo());
        assert_eq!(editor.save().unwrap(), original);
    }

    #[test]
    fn subdivision_refuses_endpoint_dependent_styling() {
        for (key, setting) in [
            ("fill", json!({"type":"gradient"})),
            ("fill", json!({"type":"noise"})),
            (
                "transform",
                json!({"x":0,"y":0,"scaleX":2,"scaleY":1,"rotation":0,"anchorX":1}),
            ),
            (
                "transform",
                json!({"x":0,"y":0,"scaleX":1,"scaleY":2,"rotation":0,"anchorX":0}),
            ),
            ("envelope", json!({"preset":"arc"})),
            ("extrude3d", json!({"depth":1})),
            ("stroke", json!({"widthProfile":[[0,1],[1,2]]})),
        ] {
            let mut doc = base();
            cubic(&mut doc).as_object_mut().unwrap().remove("unknown");
            vector(&mut doc)[key] = setting;
            let source = file(doc);
            let curve = open(&source);
            assert!(curve.subdivide().unwrap_err().contains("appearance"));
            assert_eq!(curve.save().unwrap(), source);
        }
    }

    #[test]
    fn moving_one_control_point_splices_only_its_coordinates() {
        let bytes = file(base());
        let mut h = open(&bytes);
        assert_eq!(h.save().unwrap(), bytes);
        assert_eq!(h.set(Handle::Control1, 1.5, 2.), Ok(false));
        assert!(!h.undo() && !h.redo() && !h.is_modified());

        assert_eq!(h.set(Handle::Control1, 7., -3.5), Ok(true));
        assert_eq!(h.point(Handle::Control1), [7., -3.5]);
        assert_eq!(h.point(Handle::Control2), [3., 4.25]);
        assert_eq!(h.point(Handle::Anchor), [10., 12.]);
        let out = h.save().unwrap();

        // Only the two spliced values and the length field may differ.
        let (cp1x, cp1y) = (&h.spans[0], &h.spans[1]);
        assert_eq!(cp1x.end, cp1y.start - 5, "cp1x then the cp1y key");
        let tail = bytes.len() - (16 + cp1y.end);
        assert_eq!(out[..12], bytes[..12]);
        assert_eq!(out[16..16 + cp1x.start], bytes[16..16 + cp1x.start]);
        assert_eq!(
            out[16 + cp1x.start + 1..16 + cp1x.start + 6],
            bytes[16 + cp1x.end..16 + cp1y.start]
        );
        assert_eq!(out[out.len() - tail..], bytes[bytes.len() - tail..]);
        // 7 becomes a fixint like msgpackr writes it; -3.5 stays a float64.
        assert_eq!(out[16 + cp1x.start], 7);
        // A float64 and a fixint swapped places, so the length is unchanged.
        assert_eq!(out.len(), bytes.len());

        let project = checked::read(&out[16..]).unwrap();
        let mut expected = base();
        cubic(&mut expected)["cp1x"] = json!(7);
        cubic(&mut expected)["cp1y"] = json!(-3.5);
        assert_eq!(project.document, expected);
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);

        let list = list_cubic_segments(&out).unwrap();
        assert_eq!(list[0].points, [[7., -3.5], [3., 4.25], [10., 12.]]);
        assert_eq!(list[1].points, [[-6., 7.], [8., 9.], [10.5, 11.]]);
        let reopened = open(&out);
        assert_eq!(reopened.point(Handle::Control1), [7., -3.5]);
        assert_eq!(reopened.save().unwrap(), out);
    }

    #[test]
    fn undo_redo_and_save_track_exact_points() {
        let bytes = file(base());
        let mut h = open(&bytes);
        assert!(h.set(Handle::Anchor, 30., 31.25).unwrap());
        assert!(h.set(Handle::Control2, -65536., 65536.).unwrap());
        let both = h.save().unwrap();
        let mut expected = base();
        cubic(&mut expected)["x"] = json!(30);
        cubic(&mut expected)["y"] = json!(31.25);
        cubic(&mut expected)["cp2x"] = json!(-65536);
        cubic(&mut expected)["cp2y"] = json!(65536);
        assert_eq!(checked::read(&both[16..]).unwrap().document, expected);

        assert!(h.can_undo() && !h.can_redo());
        assert!(h.undo());
        assert!(h.can_redo());
        assert_eq!(h.point(Handle::Control2), [3., 4.25]);
        let anchor = h.save().unwrap();
        let mut expected = base();
        cubic(&mut expected)["x"] = json!(30);
        cubic(&mut expected)["y"] = json!(31.25);
        assert_eq!(checked::read(&anchor[16..]).unwrap().document, expected);
        assert!(h.undo() && !h.undo() && !h.is_modified());
        assert_eq!(h.point(Handle::Anchor), [10., 12.]);
        assert_eq!(h.save().unwrap(), bytes);
        assert!(h.redo() && h.redo() && !h.redo());
        assert_eq!(h.save().unwrap(), both);

        // A new edit after undo drops the redo branch.
        assert!(h.undo() && h.set(Handle::Control1, 0., 0.).unwrap());
        assert!(!h.redo());
        // Moving a point back to its source value restores the source bytes.
        assert!(h.set(Handle::Control1, 1.5, 2.).unwrap());
        assert!(h.set(Handle::Anchor, 10., 12.).unwrap());
        assert!(!h.is_modified());
        assert_eq!(h.save().unwrap(), bytes);
    }

    #[test]
    fn second_path_edit_leaves_the_first_untouched() {
        let bytes = file(base());
        let mut h = CubicHandles::open(&bytes, "board", "v", "q", 1).unwrap();
        assert!(h.set(Handle::Anchor, 0.25, -0.5).unwrap());
        let out = h.save().unwrap();
        let mut expected = base();
        vector(&mut expected)["paths"][1]["segments"][1]["x"] = json!(0.25);
        vector(&mut expected)["paths"][1]["segments"][1]["y"] = json!(-0.5);
        assert_eq!(checked::read(&out[16..]).unwrap().document, expected);
        assert_eq!(open(&out).save().unwrap(), out);
    }

    // Browser exports keep the order the segment object was built in, so the anchor can
    // come before the control points; splices must still run in file order.
    #[test]
    fn anchor_first_key_order_splices_in_file_order_and_keeps_other_bytes() {
        let bytes = file(base());
        let seg = locate(&bytes[16..], &open(&bytes).steps).unwrap();
        let mut map = Vec::new();
        rmp::encode::write_map_len(&mut map, 8).unwrap();
        rmp::encode::write_str(&mut map, "type").unwrap();
        rmp::encode::write_str(&mut map, "cubic").unwrap();
        for (k, v) in [
            ("x", 10.),
            ("y", 12.),
            ("cp1x", 1.5),
            ("cp1y", 2.),
            ("cp2x", 3.),
            ("cp2y", 4.25),
        ] {
            rmp::encode::write_str(&mut map, k).unwrap();
            encode(&mut map, v).unwrap();
        }
        rmp::encode::write_str(&mut map, "unknown").unwrap();
        rmp::encode::write_str(&mut map, "keep").unwrap();
        let mut src = bytes[..16 + seg.start].to_vec();
        src.extend(&map);
        src.extend(&bytes[16 + seg.end..]);
        let len = (src.len() - 16) as u32;
        src[12..16].copy_from_slice(&len.to_le_bytes());
        assert_eq!(checked::read(&src[16..]).unwrap().document, base());

        let mut h = open(&src);
        assert!(
            h.spans[4].start < h.spans[0].start,
            "anchor precedes cp1 in the file"
        );
        assert!(h.set(Handle::Control1, 7., 8.).unwrap());
        assert!(h.set(Handle::Anchor, 9., 11.5).unwrap());
        let out = h.save().unwrap();
        let mut expected = base();
        cubic(&mut expected)["cp1x"] = json!(7);
        cubic(&mut expected)["cp1y"] = json!(8);
        cubic(&mut expected)["x"] = json!(9);
        cubic(&mut expected)["y"] = json!(11.5);
        assert_eq!(checked::read(&out[16..]).unwrap().document, expected);

        // Bytes outside the segment are untouched and the key order survives.
        let tail = src.len() - (16 + seg.start + map.len());
        assert_eq!(out[..12], src[..12]);
        assert_eq!(out[16..16 + seg.start], src[16..16 + seg.start]);
        assert_eq!(out[out.len() - tail..], src[src.len() - tail..]);
        let reopened = open(&out);
        assert!(reopened.spans[4].start < reopened.spans[0].start);
        assert_eq!(reopened.save().unwrap(), out);

        assert!(h.set(Handle::Control1, 1.5, 2.).unwrap());
        assert!(h.set(Handle::Anchor, 10., 12.).unwrap());
        assert_eq!(h.save().unwrap(), src);
    }

    #[test]
    fn a_misplaced_splice_is_refused_not_written() {
        let bytes = file(base());
        let mut h = open(&bytes);
        h.spans.swap(0, 1);
        assert!(h.set(Handle::Control1, 7., -3.5).unwrap());
        assert!(h.save().unwrap_err().starts_with("Readback differs"));
    }

    // Path IDs reach UI labels, so a line break could fake another entry.
    #[test]
    fn control_characters_in_path_ids_are_refused_as_unsafe() {
        let id = "p\nCurve · Page · q segment 1";
        let mut doc = base();
        vector(&mut doc)["paths"][0]["id"] = id.into();
        let bytes = file(doc);
        assert_eq!(
            list_cubic_segments(&bytes).unwrap(),
            [info("q", [[-6., 7.], [8., 9.], [10.5, 11.]])]
        );
        assert_eq!(
            CubicHandles::open(&bytes, "board", "v", id, 1)
                .err()
                .as_deref(),
            Some(UNSAFE)
        );
    }

    // checked::read caps document strings, which bounds what a listing copies per
    // segment. Past the cap the read must fail, not drop or hide the segment.
    #[test]
    fn names_past_the_string_cap_fail_loudly() {
        for (size, ok) in [(128, true), (129, false)] {
            let mut document = base();
            vector(&mut document)["name"] = "n".repeat(size).into();
            let chunk = Chunk {
                width: 2,
                height: 1,
                data: &RGBA,
            };
            let chunks = BTreeMap::from([("chunk", chunk)]);
            // Encoded directly so the writer's own checks cannot stand in for the reader's.
            let mut bytes = crate::crow::HEADER.to_vec();
            bytes.extend([0; 4]);
            rmp_serde::encode::write_named(&mut bytes, &Project { document, chunks }).unwrap();
            let len = (bytes.len() - 16) as u32;
            bytes[12..16].copy_from_slice(&len.to_le_bytes());
            let listed = list_cubic_segments(&bytes);
            let opened = CubicHandles::open(&bytes, "board", "v", "p", 1);
            if ok {
                assert_eq!(listed.unwrap().len(), 2);
                assert!(opened.is_ok());
            } else {
                assert!(listed.unwrap_err().contains("Unsupported project string"));
                assert!(opened.err().unwrap().contains("Unsupported project string"));
            }
        }
    }

    #[test]
    fn nonfinite_or_excessive_input_is_refused_without_history() {
        let bytes = file(base());
        let mut h = open(&bytes);
        for (x, y) in [
            (f64::NAN, 0.),
            (0., f64::INFINITY),
            (f64::NEG_INFINITY, 0.),
            (65536.5, 0.),
            (0., -1e9),
            (f64::MAX, f64::MAX),
        ] {
            for handle in [Handle::Control1, Handle::Control2, Handle::Anchor] {
                assert_eq!(h.set(handle, x, y).err().as_deref(), Some(RANGE));
            }
        }
        assert!(!h.is_modified() && !h.undo());
        assert_eq!(h.save().unwrap(), bytes);
    }

    #[test]
    fn history_is_bounded_and_drops_the_oldest_edits() {
        let bytes = file(base());
        let mut h = open(&bytes);
        for i in 0..MAX_HISTORY + 5 {
            assert!(h.set(Handle::Control2, i as f64 + 100., 0.).unwrap());
        }
        let mut undone = 0;
        while h.undo() {
            undone += 1;
        }
        assert_eq!(undone, MAX_HISTORY);
        assert_eq!(h.point(Handle::Control2), [104., 0.]);
        for _ in 0..MAX_HISTORY {
            assert!(h.redo());
        }
        assert!(!h.redo());
        assert_eq!(
            h.point(Handle::Control2),
            [(MAX_HISTORY + 4) as f64 + 100., 0.]
        );
    }

    #[test]
    fn locked_ambiguous_animated_or_unsupported_targets_are_refused_and_unlisted() {
        type Case = (fn(&mut Value), &'static str);
        let cases: &[Case] = &[
            (|d| group(d)["locked"] = true.into(), LOCKED),
            (|d| vector(d)["locked"] = true.into(), LOCKED),
            (|d| vector(d)["locked"] = 0.into(), LOCKED),
            (
                |d| {
                    vector(d).as_object_mut().unwrap().remove("locked");
                },
                LOCKED,
            ),
            (
                |d| d["artboards"][0]["animation"] = json!({"frames":[]}),
                TIMELINE,
            ),
            (
                |d| vector(d)["shapeParams"] = json!({"shapeType":"ellipse","width":4,"height":4}),
                PARAMETRIC,
            ),
            (|d| vector(d)["name"] = "A\nB".into(), UNSAFE),
            (|d| d["id"] = "board".into(), AMBIGUOUS),
            (|d| vector(d)["mask"]["id"] = "v".into(), AMBIGUOUS),
            (
                |d| vector(d)["mask"]["paths"][0]["id"] = "p".into(),
                AMBIGUOUS,
            ),
            (|d| cubic(d)["cp2x"] = json!(70000), RANGE),
            (|d| cubic(d)["y"] = json!(-65536.01), RANGE),
            (|d| cubic(d)["cp1y"] = json!("2"), RANGE),
            (
                |d| {
                    cubic(d).as_object_mut().unwrap().remove("cp2y");
                },
                RANGE,
            ),
        ];
        for (mutate, reason) in cases {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            let list = list_cubic_segments(&bytes).unwrap();
            assert!(list.iter().all(|i| i.path_id != "p"), "{reason}");
            assert_eq!(
                CubicHandles::open(&bytes, "board", "v", "p", 1)
                    .err()
                    .as_deref(),
                Some(*reason),
                "{reason}"
            );
        }
    }
}
