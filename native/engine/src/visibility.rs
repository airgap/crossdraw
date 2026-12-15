//! Only changed flags, opacity values, blend modes and translation coordinates are
//! rewritten. Unknown fields, masks, raster assets and descendant properties keep their
//! exact encodings.
//!
//! A layer is addressed by its board ID plus the layer IDs from the board's top-level
//! layer down to it.
use crate::checked;
use crate::crow::payload;
use crate::lettering::{board_name, count_ids, locate, steps, unique, Step, MALFORMED};
use crate::Blend;
use rmp::decode::read_str_from_slice;
use rmp::Marker;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

const NO_TARGET: &str = "Choose a board ID and a layer path";
const NOT_FOUND: &str = "No layer at that path on that board";
const LOCKED: &str = "The layer or an enclosing group is locked";
const AMBIGUOUS: &str =
    "The board or a layer ID on the path is missing or not unique in this document";
const TIMELINE: &str = "Visibility editing supports static boards only";
const UNSUPPORTED: &str = "Only layers that store visibility as true or false can be toggled";
const UNTYPED: &str = "Layers without a type are not supported";
const UNSAFE: &str = "Layer names must not contain control characters";
const NO_BLEND: &str = "Layer has no blend mode that both the web and native editors support";
const NO_TRANSFORM: &str = "Layer has no numeric transform x and y within ±65536";
const ARRANGED: &str = "Auto-layout positions this layer in the web editor";
const RANGE: &str = "Moves must be finite and keep the layer within ±65536";
// The native renderer refuses larger coordinates, so a save must not produce them.
const MAX_COORD: f64 = 65_536.;
const MAX_HISTORY: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct VisibilityLayerInfo {
    pub board_id: String,
    pub board_name: String,
    /// Layer IDs from the board's top-level layer down to this one.
    pub path: Vec<String>,
    pub name: String,
    /// The layer's `type`, such as "group", "vector" or "raster".
    pub kind: String,
    pub visible: bool,
}

/// Layers that `LayerVisibility` can edit, by board, then bottom to top, groups before
/// their children.
pub fn list_visibility_layers(bytes: &[u8]) -> Result<Vec<VisibilityLayerInfo>, String> {
    let project = checked::read(payload(bytes)?)?;
    Ok(scan(&project.document)?
        .into_iter()
        .filter(|e| e.refusal.is_none())
        .map(|e| e.info)
        .collect())
}

pub struct LayerVisibility {
    source: Vec<u8>,
    // Every layer on every board, editable or not, so refusals stay specific.
    entries: Vec<Entry>,
    undo: VecDeque<Change>,
    redo: Vec<Change>,
}

enum Change {
    Visibility(usize),
    Opacity(usize, f64),
    Blend(usize, Blend),
    Translate(usize, [f64; 2]),
}

impl LayerVisibility {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let project = checked::read(payload(bytes)?)?;
        let entries = scan(&project.document)?;
        Ok(Self {
            source: bytes.to_vec(),
            entries,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    /// Editable layers in `list_visibility_layers` order, with their current state.
    pub fn layers(&self) -> Vec<VisibilityLayerInfo> {
        self.entries
            .iter()
            .filter(|e| e.refusal.is_none())
            .map(|e| e.info.clone())
            .collect()
    }

    /// Branch from all current layer edits while keeping both history stacks intact.
    pub fn panel_copy(&self, board_id: &str) -> Result<Vec<u8>, String> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.refusal.is_none() && e.info.board_id == board_id)
            .ok_or("Choose an editable layer on the destination artboard")?;
        crate::comic_panel(&self.save()?, entry.board, true)
    }

    pub fn visible(&self, board_id: &str, path: &[String]) -> Result<bool, String> {
        Ok(self.entries[self.find(board_id, path)?].info.visible)
    }

    /// Ok(false) when the layer is already in that state; history is then untouched.
    pub fn set_visible(
        &mut self,
        board_id: &str,
        path: &[String],
        visible: bool,
    ) -> Result<bool, String> {
        let index = self.find(board_id, path)?;
        if self.entries[index].info.visible == visible {
            return Ok(false);
        }
        self.locate(index)?;
        self.change(Change::Visibility(index));
        Ok(true)
    }

    pub fn opacity(&self, board_id: &str, path: &[String]) -> Result<Option<f64>, String> {
        Ok(self.entries[self.find(board_id, path)?].opacity)
    }

    pub fn set_opacity(
        &mut self,
        board_id: &str,
        path: &[String],
        value: f64,
    ) -> Result<bool, String> {
        if !(0.0..=1.0).contains(&value) {
            return Err("Opacity must be between 0 and 1".into());
        }
        let index = self.find(board_id, path)?;
        let entry = &mut self.entries[index];
        let old = entry.opacity.ok_or("Layer has no valid stored opacity")?;
        if value == old {
            return Ok(false);
        }
        if entry.opacity_at.is_none() {
            let span = locate(
                payload(&self.source)?,
                &steps(entry.board, &entry.indices, "opacity"),
            )?;
            let bytes = &self.source[16 + span.start..16 + span.end];
            if rmp_serde::from_slice::<Value>(bytes)
                .map_err(|_| MALFORMED)?
                .as_f64()
                != Some(old)
            {
                return Err(MALFORMED.into());
            }
            entry.opacity_at = Some(16 + span.start..16 + span.end);
        }
        if self.saved_size(index, Some(value), None, None)? > crate::crow::MAX_BYTES {
            return Err("Opacity edit would exceed the project size limit".into());
        }
        self.change(Change::Opacity(index, value));
        Ok(true)
    }

    /// The stored `blendMode`, or None when it is missing or not one of the modes that both
    /// the web `BlendMode` union and native `Blend` support.
    pub fn blend_mode(&self, board_id: &str, path: &[String]) -> Result<Option<Blend>, String> {
        Ok(self.entries[self.find(board_id, path)?].blend)
    }

    /// Ok(false) when the layer already uses `mode`; history is then untouched. Layers whose
    /// stored mode is missing or unsupported, such as "overlay", are refused unchanged.
    pub fn set_blend_mode(
        &mut self,
        board_id: &str,
        path: &[String],
        mode: Blend,
    ) -> Result<bool, String> {
        let index = self.find(board_id, path)?;
        let entry = &mut self.entries[index];
        if entry.blend.ok_or(NO_BLEND)? == mode {
            return Ok(false);
        }
        if entry.blend_at.is_none() {
            let payload = payload(&self.source)?;
            let span = locate(payload, &steps(entry.board, &entry.indices, "blendMode"))?;
            // The byte walk must land on the string held by the validated tree.
            let found = match read_str_from_slice(&payload[span.clone()]) {
                Ok((name, [])) => serde_json::from_value::<Blend>(name.into()).ok(),
                _ => None,
            };
            if found.is_none() || found != entry.original_blend {
                return Err(MALFORMED.into());
            }
            entry.blend_at = Some(16 + span.start..16 + span.end);
        }
        if self.saved_size(index, None, Some(mode), None)? > crate::crow::MAX_BYTES {
            return Err("Blend mode edit would exceed the project size limit".into());
        }
        self.change(Change::Blend(index, mode));
        Ok(true)
    }

    /// The layer's own `transform.x` and `transform.y`, in its parent's coordinates. None when
    /// either is missing, not a number or outside ±65536.
    pub fn position(&self, board_id: &str, path: &[String]) -> Result<Option<[f64; 2]>, String> {
        Ok(self.entries[self.find(board_id, path)?].position)
    }

    /// Auto-layout children can report their current position even when a manual move
    /// would be discarded on the next layout pass.
    pub fn can_translate(&self, board_id: &str, path: &[String]) -> Result<bool, String> {
        Ok(self.entries[self.find(board_id, path)?]
            .move_refusal
            .is_none())
    }

    /// Deltas are in parent coordinates, before any ancestor scale or rotation. Changing
    /// the base transform keeps children, masks and breakpoint overrides intact.
    /// Returning false leaves history unchanged.
    pub fn translate(
        &mut self,
        board_id: &str,
        path: &[String],
        dx: f64,
        dy: f64,
    ) -> Result<bool, String> {
        let index = self.find(board_id, path)?;
        let entry = &self.entries[index];
        if let Some(reason) = entry.move_refusal {
            return Err(reason.into());
        }
        let [x, y] = entry.position.ok_or(NO_TRANSFORM)?;
        let original = entry.original_position.ok_or(MALFORMED)?;
        // Rebase integer nudges on the stored value so opposite steps on a decimal
        // coordinate return to the original bytes. Never round a separate fractional edit.
        let shift = |value: f64, base: f64, delta: f64| {
            let steps = (value - base).round();
            if delta.fract() == 0. && base + steps == value {
                base + (steps + delta)
            } else {
                value + delta
            }
        };
        let to = [shift(x, original[0], dx), shift(y, original[1], dy)];
        // NaN and infinite steps fail the range check too.
        if !to.iter().all(|v| v.abs() <= MAX_COORD) {
            return Err(RANGE.into());
        }
        if to == [x, y] {
            return Ok(false);
        }
        if self.entries[index].position_at.is_none() {
            let payload = payload(&self.source)?;
            let entry = &self.entries[index];
            let mut spans = [0..0, 0..0];
            for (axis, key) in AXES.into_iter().enumerate() {
                let span = locate(payload, &axis_steps(entry, key))?;
                // The byte walk must land on the number held by the validated tree.
                if rmp_serde::from_slice::<Value>(&payload[span.clone()])
                    .map_err(|_| MALFORMED)?
                    .as_f64()
                    != Some(original[axis])
                {
                    return Err(MALFORMED.into());
                }
                spans[axis] = 16 + span.start..16 + span.end;
            }
            self.entries[index].position_at = Some(spans);
        }
        if self.saved_size(index, None, None, Some(to))? > crate::crow::MAX_BYTES {
            return Err("Move would exceed the project size limit".into());
        }
        self.change(Change::Translate(index, to));
        Ok(true)
    }

    // File size `save` would produce if entry `index` took `opacity`, `blend` or `position`
    // as well.
    fn saved_size(
        &self,
        index: usize,
        opacity: Option<f64>,
        blend: Option<Blend>,
        position: Option<[f64; 2]>,
    ) -> Result<usize, String> {
        let mut size = self.source.len();
        for (i, item) in self.entries.iter().enumerate() {
            let (opacity, blend, position) = if i == index {
                (
                    opacity.or(item.opacity),
                    blend.or(item.blend),
                    position.or(item.position),
                )
            } else {
                (item.opacity, item.blend, item.position)
            };
            // An integer becoming a fraction grows from one byte to nine.
            if let (Some(new), Some(old)) = (position, item.original_position) {
                if new != old {
                    let spans = item.position_at.as_ref().ok_or(MALFORMED)?;
                    for ((n, o), span) in new.into_iter().zip(old).zip(spans) {
                        if n != o {
                            size = size + number_bytes(n)?.len() - span.len();
                        }
                    }
                }
            }
            // Replacing an integer or float32 with float64 can grow a near-limit file.
            if opacity != item.original_opacity {
                size = size + 9 - item.opacity_at.as_ref().ok_or(MALFORMED)?.len();
            }
            // "multiply" is longer than "normal"; a str8-encoded original can also shrink.
            if blend != item.original_blend {
                let new = blend_bytes(blend.ok_or(MALFORMED)?)?.len();
                size = size + new - item.blend_at.as_ref().ok_or(MALFORMED)?.len();
            }
        }
        Ok(size)
    }

    fn change(&mut self, edit: Change) {
        let reverse = self.apply(edit);
        self.undo.push_back(reverse);
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    pub fn is_modified(&self) -> bool {
        self.entries.iter().any(|e| {
            e.info.visible != e.original
                || e.opacity != e.original_opacity
                || e.blend != e.original_blend
                || e.position != e.original_position
        })
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// A host can restore selection to the layer affected by the next history step.
    pub fn history_target(&self, redo: bool) -> Option<&VisibilityLayerInfo> {
        let change = if redo {
            self.redo.last()
        } else {
            self.undo.back()
        }?;
        let (Change::Visibility(index)
        | Change::Opacity(index, _)
        | Change::Blend(index, _)
        | Change::Translate(index, _)) = *change;
        Some(&self.entries[index].info)
    }

    pub fn undo(&mut self) -> bool {
        let Some(change) = self.undo.pop_back() else {
            return false;
        };
        let reverse = self.apply(change);
        self.redo.push(reverse);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(change) = self.redo.pop() else {
            return false;
        };
        let reverse = self.apply(change);
        // Undo and redo together never exceed the cap, so this cannot overflow it.
        self.undo.push_back(reverse);
        true
    }

    /// Restoring the original values returns the exact source bytes, including numeric encodings.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        let mut out = self.source.clone();
        let mut edits = Vec::new();
        for entry in self.entries.iter().filter(|e| e.info.visible != e.original) {
            // Every edited entry was located before its first change.
            out[entry.at.ok_or(MALFORMED)?] = marker(entry.info.visible);
            edits.push((
                steps(entry.board, &entry.indices, "visible"),
                Value::Bool(entry.info.visible),
            ));
        }
        let mut changes = Vec::new();
        for entry in self
            .entries
            .iter()
            .filter(|e| e.opacity != e.original_opacity)
        {
            let value = entry.opacity.ok_or(MALFORMED)?;
            edits.push((
                steps(entry.board, &entry.indices, "opacity"),
                Value::from(value),
            ));
            let mut encoded = Vec::with_capacity(9);
            rmp::encode::write_f64(&mut encoded, value).map_err(|e| e.to_string())?;
            changes.push((entry.opacity_at.clone().ok_or(MALFORMED)?, encoded));
        }
        for entry in self.entries.iter().filter(|e| e.blend != e.original_blend) {
            let blend = entry.blend.ok_or(MALFORMED)?;
            edits.push((
                steps(entry.board, &entry.indices, "blendMode"),
                serde_json::to_value(blend).map_err(|e| e.to_string())?,
            ));
            changes.push((
                entry.blend_at.clone().ok_or(MALFORMED)?,
                blend_bytes(blend)?,
            ));
        }
        for entry in self
            .entries
            .iter()
            .filter(|e| e.position != e.original_position)
        {
            let (new, old) = (
                entry.position.ok_or(MALFORMED)?,
                entry.original_position.ok_or(MALFORMED)?,
            );
            let spans = entry.position_at.as_ref().ok_or(MALFORMED)?;
            // An axis back at its original value keeps its original bytes.
            for (axis, key) in AXES.into_iter().enumerate() {
                if new[axis] != old[axis] {
                    edits.push((axis_steps(entry, key), number_value(new[axis])));
                    changes.push((spans[axis].clone(), number_bytes(new[axis])?));
                }
            }
        }
        if !changes.is_empty() {
            // Copy each intervening chunk once even when hundreds of fields grow.
            changes.sort_unstable_by_key(|(span, _)| span.start);
            let original = out;
            out = Vec::with_capacity(original.len() + 8 * changes.len());
            let mut cursor = 0;
            for (span, encoded) in changes {
                out.extend_from_slice(&original[cursor..span.start]);
                out.extend_from_slice(&encoded);
                cursor = span.end;
            }
            out.extend_from_slice(&original[cursor..]);
            let size = (out.len() - 16) as u32;
            out[12..16].copy_from_slice(&size.to_le_bytes());
        }
        if edits.is_empty() {
            return Ok(out);
        }
        verify(&self.source, &out, &edits)?;
        Ok(out)
    }

    fn find(&self, board_id: &str, path: &[String]) -> Result<usize, String> {
        if board_id.is_empty() || path.is_empty() {
            return Err(NO_TARGET.into());
        }
        let mut hits = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.info.board_id == board_id && e.info.path == path);
        let (index, entry) = hits.next().ok_or(NOT_FOUND)?;
        if hits.next().is_some() {
            return Err(AMBIGUOUS.into());
        }
        if let Some(reason) = entry.refusal {
            return Err(reason.into());
        }
        Ok(index)
    }

    // Finds the file offset of the entry's `visible` marker on its first edit.
    fn locate(&mut self, index: usize) -> Result<(), String> {
        let payload = payload(&self.source)?;
        let entry = &mut self.entries[index];
        if entry.at.is_some() {
            return Ok(());
        }
        let span = locate(payload, &steps(entry.board, &entry.indices, "visible"))?;
        // The byte walk must land on the boolean held by the validated tree.
        if payload[span.clone()] != [marker(entry.original)] {
            return Err(MALFORMED.into());
        }
        entry.at = Some(16 + span.start);
        Ok(())
    }

    fn apply(&mut self, edit: Change) -> Change {
        match edit {
            Change::Visibility(index) => {
                let info = &mut self.entries[index].info;
                info.visible = !info.visible;
                Change::Visibility(index)
            }
            Change::Opacity(index, value) => {
                let old = self.entries[index]
                    .opacity
                    .replace(value)
                    .expect("validated opacity");
                Change::Opacity(index, old)
            }
            Change::Blend(index, value) => {
                let old = self.entries[index]
                    .blend
                    .replace(value)
                    .expect("validated blend mode");
                Change::Blend(index, old)
            }
            Change::Translate(index, value) => {
                let old = self.entries[index]
                    .position
                    .replace(value)
                    .expect("validated position");
                Change::Translate(index, old)
            }
        }
    }
}

const AXES: [&str; 2] = ["x", "y"];

// Address of `transform.x` or `transform.y` on the entry's layer.
fn axis_steps(entry: &Entry, key: &'static str) -> Vec<Step> {
    let mut steps = steps(entry.board, &entry.indices, "transform");
    steps.push(Step::Key(key));
    steps
}

// A finite `transform` x and y within the coordinate range, as the web `Transform` stores.
fn translation(transform: &Value) -> Option<[f64; 2]> {
    let axis = |key: &str| transform[key].as_f64().filter(|v| v.abs() <= MAX_COORD);
    Some([axis("x")?, axis("y")?])
}

// msgpackr writes integral JS numbers with integer markers; match it so a browser round
// trip does not re-encode the value. Coordinates are bounded, so the cast is exact.
fn number_value(value: f64) -> Value {
    if value.fract() == 0. {
        (value as i64).into()
    } else {
        value.into()
    }
}

fn number_bytes(value: f64) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(9);
    if value.fract() == 0. {
        rmp::encode::write_sint(&mut out, value as i64).map_err(|e| e.to_string())?;
    } else {
        rmp::encode::write_f64(&mut out, value).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn marker(value: bool) -> u8 {
    (if value { Marker::True } else { Marker::False }).to_u8()
}

// MessagePack string holding the mode's lowercase name, shared by native `Blend` serde and
// the web `BlendMode` union.
fn blend_bytes(blend: Blend) -> Result<Vec<u8>, String> {
    let Value::String(name) = serde_json::to_value(blend).map_err(|e| e.to_string())? else {
        return Err(MALFORMED.into());
    };
    let mut out = Vec::with_capacity(1 + name.len());
    rmp::encode::write_str(&mut out, &name).map_err(|e| e.to_string())?;
    Ok(out)
}

// `out` must decode to the source tree with only the requested values at `edits` replaced.
fn verify(source: &[u8], out: &[u8], edits: &[(Vec<Step>, Value)]) -> Result<(), String> {
    let before = checked::read(payload(source)?)?;
    let after = checked::read(payload(out)?).map_err(|e| format!("Readback failed: {e}"))?;
    let mut expected = before.document;
    for (steps, value) in edits {
        let mut target = &mut expected;
        for step in steps {
            target = match *step {
                Step::Key(key) => target.get_mut(key),
                Step::Index(index) => target.get_mut(index),
            }
            .ok_or(MALFORMED)?;
        }
        if target.is_boolean() != value.is_boolean() {
            return Err(MALFORMED.into());
        }
        *target = value.clone();
    }
    let (a, b) = (&before.chunks, &after.chunks);
    let chunks = a.len() == b.len()
        && a.iter().zip(b).all(|((p, x), (q, y))| {
            p == q && x.width == y.width && x.height == y.height && x.data == y.data
        });
    if after.document != expected || !chunks {
        return Err("Readback differs from the requested edit".into());
    }
    Ok(())
}

struct Entry {
    info: VisibilityLayerInfo,
    board: usize,
    // Layer indices from the board's top-level layers.
    indices: Vec<usize>,
    original: bool,
    original_opacity: Option<f64>,
    opacity: Option<f64>,
    opacity_at: Option<std::ops::Range<usize>>,
    // None when `blendMode` is missing or outside the modes native `Blend` supports.
    original_blend: Option<Blend>,
    blend: Option<Blend>,
    blend_at: Option<std::ops::Range<usize>>,
    // `transform` x and y; None when either is missing, not numeric or out of range.
    original_position: Option<[f64; 2]>,
    position: Option<[f64; 2]>,
    // File ranges of the encoded x and y, once located.
    position_at: Option<[std::ops::Range<usize>; 2]>,
    // Why `translate` refuses a layer that is otherwise editable.
    move_refusal: Option<&'static str>,
    // File offset of the `visible` boolean marker, once located.
    at: Option<usize>,
    refusal: Option<&'static str>,
}

fn scan(doc: &Value) -> Result<Vec<Entry>, String> {
    let mut scan = Scan {
        ids: HashMap::new(),
        entries: Vec::new(),
        board: 0,
        board_id: "",
        board_name: "",
        indices: Vec::new(),
        path: Vec::new(),
    };
    count_ids(doc, &mut scan.ids);
    for (index, board) in doc["artboards"]
        .as_array()
        .ok_or(MALFORMED)?
        .iter()
        .enumerate()
    {
        // Frames override layer visibility by ID and cels hold separate layer copies.
        let refusal = if !board["animation"].is_null() {
            Some(TIMELINE)
        } else if !unique(&scan.ids, &board["id"]) {
            Some(AMBIGUOUS)
        } else {
            None
        };
        scan.board = index;
        scan.board_id = text(&board["id"]);
        scan.board_name = board_name(board, scan.board_id)?;
        scan.layers(&board["layers"], refusal, false)?;
    }
    Ok(scan.entries)
}

struct Scan<'v> {
    ids: HashMap<&'v str, usize>,
    entries: Vec<Entry>,
    board: usize,
    board_id: &'v str,
    board_name: &'v str,
    indices: Vec<usize>,
    path: Vec<String>,
}

impl<'v> Scan<'v> {
    // `arranged` when the enclosing group's auto-layout rewrites these layers' positions.
    fn layers(
        &mut self,
        layers: &'v Value,
        inherited: Option<&'static str>,
        arranged: bool,
    ) -> Result<(), String> {
        for (index, layer) in layers.as_array().ok_or(MALFORMED)?.iter().enumerate() {
            // Each entry owns its board and ancestor path as well as the layer name.
            if self.entries.len() == crate::MAX_STROKES {
                return Err("Visibility editing supports at most 1024 layer records".into());
            }
            self.indices.push(index);
            self.path.push(text(&layer["id"]).to_owned());
            // A missing or non-boolean lock is treated as locked.
            let locked = inherited.or((layer["locked"] != false).then_some(LOCKED));
            let refusal = locked.or_else(|| self.refusal(layer));
            let visible = layer["visible"] == true;
            let info = VisibilityLayerInfo {
                board_id: self.board_id.to_owned(),
                board_name: self.board_name.to_owned(),
                path: self.path.clone(),
                name: text(&layer["name"]).to_owned(),
                kind: text(&layer["type"]).to_owned(),
                visible,
            };
            let opacity = layer["opacity"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n));
            // The same parse `Drawing` applies to web layers; web-only modes stay None.
            let blend = layer["blendMode"]
                .as_str()
                .and_then(|name| serde_json::from_value::<Blend>(name.into()).ok());
            let position = translation(&layer["transform"]);
            let move_refusal = if arranged {
                Some(ARRANGED)
            } else if position.is_none() {
                Some(NO_TRANSFORM)
            } else {
                None
            };
            self.entries.push(Entry {
                info,
                board: self.board,
                indices: self.indices.clone(),
                original: visible,
                original_opacity: opacity,
                opacity,
                opacity_at: None,
                original_blend: blend,
                blend,
                blend_at: None,
                original_position: position,
                position,
                position_at: None,
                move_refusal,
                at: None,
                refusal,
            });
            if layer["type"] == "group" {
                // Children inherit an ancestor's lock and ID ambiguity, never its own
                // visibility, name or other data. Only direct children are arranged.
                let ambiguous = (!unique(&self.ids, &layer["id"])).then_some(AMBIGUOUS);
                let arranges = !layer["autoLayout"].is_null();
                self.layers(&layer["children"], locked.or(ambiguous), arranges)?;
            }
            self.indices.pop();
            self.path.pop();
        }
        Ok(())
    }

    fn refusal(&self, layer: &Value) -> Option<&'static str> {
        if !layer["type"].is_string() {
            Some(UNTYPED)
        } else if !layer["visible"].is_boolean() {
            Some(UNSUPPORTED)
        } else if text(&layer["name"]).chars().any(char::is_control) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked::{Chunk, Project};
    use serde_json::json;
    use std::collections::BTreeMap;

    const RGBA: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const LEAF: &[&str] = &["panel", "inner", "v"];
    const HIDDEN: &[&str] = &["panel", "inner", "h"];

    fn file(document: Value) -> Vec<u8> {
        let chunk = Chunk {
            width: 2,
            height: 1,
            data: &RGBA,
        };
        let chunks = BTreeMap::from([("chunk", chunk)]);
        crate::crow::write(&Project { document, chunks }).unwrap()
    }

    // A masked group holding a hidden group (a visible vector and a hidden text layer) and
    // a raster, beside a locked fill, plus a second board. Unknown fields and assets sit at
    // the root, on the group and inside the vector; the group's mask has its own `visible`.
    fn base() -> Value {
        json!({"id":"doc","metadata":{"title":"Visibility"},"future":{"keep":[1,2.5,"x"]},
            "assets":{"gradients":[{"id":"g1","stops":[]}]},
            "artboards":[
                {"id":"board","name":"Page","width":2,"height":1,"layers":[
                    {"id":"panel","type":"group","name":"Panel","visible":true,"locked":false,
                        "extension":{"opaque":[1,2]},
                        "mask":{"id":"pm","type":"vector","locked":false,"visible":true,"paths":[]},
                        "children":[
                            {"id":"inner","type":"group","name":"Inner","visible":false,
                                "locked":false,"children":[
                                {"id":"v","type":"vector","name":"Ink","visible":true,
                                    "locked":false,"paths":[],"unknown":{"a":1}},
                                {"id":"h","type":"text","name":"Note","visible":false,
                                    "locked":false,"text":"Hi"}]},
                            {"id":"paint","type":"raster","name":"Paint","visible":true,
                                "locked":false,"imageChunkId":"chunk","width":2,"height":1}]},
                    {"id":"bg","type":"fill","name":"Back","visible":true,"locked":true}]},
                {"id":"second","name":"Cover","layers":[
                    {"id":"c","type":"vector","name":"Cover ink","visible":false,
                        "locked":false,"paths":[]}]}]})
    }

    fn panel(d: &mut Value) -> &mut Value {
        &mut d["artboards"][0]["layers"][0]
    }

    fn inner(d: &mut Value) -> &mut Value {
        &mut panel(d)["children"][0]
    }

    fn leaf(d: &mut Value) -> &mut Value {
        &mut inner(d)["children"][0]
    }

    fn p(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|&id| id.to_owned()).collect()
    }

    fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
        assert_eq!(a.len(), b.len());
        (0..a.len()).filter(|&i| a[i] != b[i]).collect()
    }

    fn at(v: &LayerVisibility, board: &str, path: &[&str]) -> usize {
        v.entries[v.find(board, &p(path)).unwrap()].at.unwrap()
    }

    fn document(bytes: &[u8]) -> Value {
        checked::read(&bytes[16..]).unwrap().document
    }

    #[test]
    fn visibility_index_bounds_repeated_paths_across_boards() {
        let mut doc = base();
        doc["artboards"][0]["layers"] = Value::Array(vec![
            doc["artboards"][0]["layers"][1].clone();
            crate::MAX_STROKES
        ]);
        assert!(list_visibility_layers(&file(doc))
            .unwrap_err()
            .contains("1024"));
    }

    #[test]
    fn lists_unlocked_groups_and_leaves_by_path() {
        let bytes = file(base());
        fn info(
            board: &str,
            board_name: &str,
            path: &[&str],
            name: &str,
            kind: &str,
            visible: bool,
        ) -> VisibilityLayerInfo {
            VisibilityLayerInfo {
                board_id: board.into(),
                board_name: board_name.into(),
                path: p(path),
                name: name.into(),
                kind: kind.into(),
                visible,
            }
        }
        let expected = [
            info("board", "Page", &["panel"], "Panel", "group", true),
            info(
                "board",
                "Page",
                &["panel", "inner"],
                "Inner",
                "group",
                false,
            ),
            info("board", "Page", LEAF, "Ink", "vector", true),
            info("board", "Page", HIDDEN, "Note", "text", false),
            info(
                "board",
                "Page",
                &["panel", "paint"],
                "Paint",
                "raster",
                true,
            ),
            info("second", "Cover", &["c"], "Cover ink", "vector", false),
        ];
        assert_eq!(list_visibility_layers(&bytes).unwrap(), expected);
        let v = LayerVisibility::open(&bytes).unwrap();
        assert_eq!(v.layers(), expected);
        assert_eq!(
            v.visible("board", &p(&["bg"])).err().as_deref(),
            Some(LOCKED)
        );
        assert_eq!(v.visible("board", &p(HIDDEN)), Ok(false));
        assert_eq!(v.save().unwrap(), bytes);
    }

    #[test]
    fn hiding_a_group_flips_one_byte_and_keeps_every_descendant_flag() {
        let bytes = file(base());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        let group = p(&["panel"]);
        assert!(!v.is_modified() && !v.can_undo() && !v.can_redo());
        assert_eq!(v.set_visible("board", &group, true), Ok(false));
        assert!(!v.can_undo() && !v.is_modified());
        assert_eq!(v.set_visible("board", &group, false), Ok(true));
        assert_eq!(v.visible("board", &group), Ok(false));
        assert!(v.is_modified() && v.can_undo());

        let out = v.save().unwrap();
        let at = at(&v, "board", &["panel"]);
        assert_eq!(changed(&bytes, &out), [at]);
        assert_eq!((bytes[at], out[at]), (0xc3, 0xc2));
        assert_eq!(&bytes[at - 8..at], b"\xa7visible");
        let project = checked::read(&out[16..]).unwrap();
        let mut expected = base();
        panel(&mut expected)["visible"] = false.into();
        assert_eq!(project.document, expected);
        // The group's own mask, the hidden inner group and its hidden child keep their flags.
        assert_eq!(
            project.document["artboards"][0]["layers"][0]["mask"]["visible"],
            true
        );
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);
        let states: Vec<bool> = list_visibility_layers(&out)
            .unwrap()
            .iter()
            .map(|i| i.visible)
            .collect();
        assert_eq!(states, [false, false, true, false, true, false]);

        let reopened = LayerVisibility::open(&out).unwrap();
        assert_eq!(reopened.visible("board", &group), Ok(false));
        assert_eq!(reopened.save().unwrap(), out);

        assert!(v.undo() && !v.is_modified() && !v.undo());
        assert_eq!(v.save().unwrap(), bytes);
        assert!(v.redo() && !v.redo());
        assert_eq!(v.save().unwrap(), out);
    }

    #[test]
    fn nested_leaves_on_two_boards_edit_independently_with_undo_redo() {
        let bytes = file(base());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        assert_eq!(v.set_visible("board", &p(LEAF), false), Ok(true));
        assert_eq!(v.set_visible("board", &p(HIDDEN), true), Ok(true));
        assert_eq!(v.set_visible("second", &p(&["c"]), true), Ok(true));
        let mut spots = [
            at(&v, "board", LEAF),
            at(&v, "board", HIDDEN),
            at(&v, "second", &["c"]),
        ];
        spots.sort();
        let all = v.save().unwrap();
        assert_eq!(changed(&bytes, &all), spots);
        let mut expected = base();
        leaf(&mut expected)["visible"] = false.into();
        inner(&mut expected)["children"][1]["visible"] = true.into();
        expected["artboards"][1]["layers"][0]["visible"] = true.into();
        assert_eq!(document(&all), expected);

        // Undo reverts only the latest layer.
        assert!(v.undo());
        assert_eq!(v.visible("second", &p(&["c"])), Ok(false));
        assert_eq!(v.visible("board", &p(HIDDEN)), Ok(true));
        let two = v.save().unwrap();
        expected["artboards"][1]["layers"][0]["visible"] = false.into();
        assert_eq!(document(&two), expected);
        assert_eq!(changed(&bytes, &two).len(), 2);

        assert!(v.undo() && v.undo() && !v.undo());
        assert!(!v.is_modified() && !v.can_undo() && v.can_redo());
        assert_eq!(v.save().unwrap(), bytes);
        assert!(v.redo() && v.redo() && v.redo() && !v.redo());
        assert_eq!(v.save().unwrap(), all);

        // A refused or no-op edit keeps the redo branch; a new edit drops it.
        assert!(v.undo() && v.can_redo());
        assert!(v.set_visible("board", &p(&["bg"]), false).is_err());
        assert_eq!(v.set_visible("board", &p(LEAF), false), Ok(false));
        assert!(v.can_redo());
        assert_eq!(v.set_visible("board", &p(&["panel"]), false), Ok(true));
        assert!(!v.can_redo() && !v.redo());
        let out = v.save().unwrap();
        panel(&mut expected)["visible"] = false.into();
        assert_eq!(document(&out), expected);
        assert_eq!(LayerVisibility::open(&out).unwrap().save().unwrap(), out);
    }

    #[test]
    fn history_is_bounded_and_drops_the_oldest_edit() {
        let bytes = file(base());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        let path = p(LEAF);
        // An odd number of flips from visible ends hidden.
        for i in 0..=MAX_HISTORY {
            assert_eq!(v.set_visible("board", &path, i % 2 == 1), Ok(true));
        }
        assert_eq!(v.visible("board", &path), Ok(false));
        let mut undone = 0;
        while v.undo() {
            undone += 1;
        }
        assert_eq!(undone, MAX_HISTORY);
        // The first edit fell out of history, so its hidden state remains.
        assert_eq!(v.visible("board", &path), Ok(false));
        assert!(v.is_modified());
        let mut expected = base();
        leaf(&mut expected)["visible"] = false.into();
        assert_eq!(document(&v.save().unwrap()), expected);
        let mut redone = 0;
        while v.redo() {
            redone += 1;
        }
        assert_eq!(redone, MAX_HISTORY);
        assert_eq!(v.undo.len(), MAX_HISTORY);
        assert_eq!(v.visible("board", &path), Ok(false));
    }

    #[test]
    fn missing_or_misaddressed_paths_are_refused() {
        let bytes = file(base());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        let cases: &[(&str, &[&str], &str)] = &[
            ("board", &[], NO_TARGET),
            ("", &["panel"], NO_TARGET),
            ("board", &["v"], NOT_FOUND),
            ("board", &["panel", "v"], NOT_FOUND),
            ("board", &["inner", "v"], NOT_FOUND),
            ("board", &["panel", "inner", "v", "x"], NOT_FOUND),
            ("board", &["panel", "paint", "v"], NOT_FOUND),
            ("board", &["missing"], NOT_FOUND),
            ("second", &["panel"], NOT_FOUND),
            ("other", &["panel"], NOT_FOUND),
            ("board", &["bg"], LOCKED),
        ];
        for &(board, path, reason) in cases {
            assert_eq!(v.visible(board, &p(path)).err().as_deref(), Some(reason));
            for state in [true, false] {
                assert_eq!(
                    v.set_visible(board, &p(path), state).err().as_deref(),
                    Some(reason),
                    "{board} {path:?}"
                );
            }
        }
        assert!(!v.can_undo() && !v.is_modified());
        assert_eq!(v.save().unwrap(), bytes);

        // Only groups contain addressable layers.
        let mut doc = base();
        panel(&mut doc)["children"][1]["children"] =
            json!([{"id":"ghost","type":"vector","visible":true,"locked":false}]);
        let ghost = LayerVisibility::open(&file(doc)).unwrap();
        assert_eq!(
            ghost
                .visible("board", &p(&["panel", "paint", "ghost"]))
                .err()
                .as_deref(),
            Some(NOT_FOUND)
        );
    }

    #[test]
    fn locked_ambiguous_animated_or_unsupported_targets_are_refused_and_unlisted() {
        type Case = (fn(&mut Value), &'static [&'static str], &'static str);
        let cases: &[Case] = &[
            (|d| panel(d)["locked"] = true.into(), &["panel"], LOCKED),
            (|d| panel(d)["locked"] = true.into(), LEAF, LOCKED),
            (|d| inner(d)["locked"] = true.into(), LEAF, LOCKED),
            (|d| inner(d)["locked"] = true.into(), HIDDEN, LOCKED),
            (|d| leaf(d)["locked"] = true.into(), LEAF, LOCKED),
            (|d| leaf(d)["locked"] = 0.into(), LEAF, LOCKED),
            (
                |d| {
                    leaf(d).as_object_mut().unwrap().remove("locked");
                },
                LEAF,
                LOCKED,
            ),
            (
                |d| {
                    inner(d).as_object_mut().unwrap().remove("locked");
                },
                LEAF,
                LOCKED,
            ),
            (
                |d| d["artboards"][0]["animation"] = json!({"frames":[]}),
                &["panel"],
                TIMELINE,
            ),
            (
                |d| d["artboards"][0]["animation"] = json!({"frames":[],"cels":{}}),
                LEAF,
                TIMELINE,
            ),
            (
                |d| {
                    leaf(d).as_object_mut().unwrap().remove("visible");
                },
                LEAF,
                UNSUPPORTED,
            ),
            (|d| leaf(d)["visible"] = "yes".into(), LEAF, UNSUPPORTED),
            (
                |d| inner(d)["visible"] = 0.into(),
                &["panel", "inner"],
                UNSUPPORTED,
            ),
            (
                |d| {
                    leaf(d).as_object_mut().unwrap().remove("type");
                },
                LEAF,
                UNTYPED,
            ),
            (|d| leaf(d)["name"] = "A\nB".into(), LEAF, UNSAFE),
            (
                |d| panel(d)["children"][1]["mask"] = json!({"id":"v","type":"vector"}),
                LEAF,
                AMBIGUOUS,
            ),
            (|d| d["id"] = "v".into(), LEAF, AMBIGUOUS),
            (|d| d["id"] = "inner".into(), LEAF, AMBIGUOUS),
            (|d| d["id"] = "inner".into(), &["panel", "inner"], AMBIGUOUS),
            (|d| d["id"] = "board".into(), &["panel"], AMBIGUOUS),
            (
                |d| {
                    let copy = leaf(d).clone();
                    inner(d)["children"].as_array_mut().unwrap().push(copy);
                },
                LEAF,
                AMBIGUOUS,
            ),
            (
                |d| {
                    leaf(d).as_object_mut().unwrap().remove("id");
                },
                &["panel", "inner", ""],
                AMBIGUOUS,
            ),
            (
                |d| leaf(d)["id"] = "v\u{7}".into(),
                &["panel", "inner", "v\u{7}"],
                AMBIGUOUS,
            ),
        ];
        for &(mutate, path, reason) in cases {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            let list = list_visibility_layers(&bytes).unwrap();
            assert!(
                list.iter()
                    .all(|i| i.board_id != "board" || i.path != p(path)),
                "{reason} {path:?}"
            );
            let mut v = LayerVisibility::open(&bytes).unwrap();
            assert_eq!(v.layers(), list);
            assert_eq!(v.visible("board", &p(path)).err().as_deref(), Some(reason));
            assert_eq!(
                v.set_visible("board", &p(path), false).err().as_deref(),
                Some(reason),
                "{path:?}"
            );
            assert_eq!(
                v.set_visible("board", &p(path), true).err().as_deref(),
                Some(reason)
            );
            assert!(!v.can_undo() && !v.is_modified());
            assert_eq!(v.save().unwrap(), bytes);
        }
    }

    #[test]
    fn an_inner_lock_leaves_the_enclosing_group_and_siblings_editable() {
        let mut doc = base();
        inner(&mut doc)["locked"] = true.into();
        let bytes = file(doc.clone());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        assert_eq!(v.set_visible("board", &p(&["panel"]), false), Ok(true));
        assert_eq!(
            v.set_visible("board", &p(&["panel", "paint"]), false),
            Ok(true)
        );
        let out = v.save().unwrap();
        assert_eq!(changed(&bytes, &out).len(), 2);
        panel(&mut doc)["visible"] = false.into();
        panel(&mut doc)["children"][1]["visible"] = false.into();
        assert_eq!(document(&out), doc);
    }

    #[test]
    fn malformed_truncated_or_unsupported_files_fail_closed() {
        let bytes = file(base());
        let mut cut = bytes.clone();
        cut.pop();
        assert!(list_visibility_layers(&cut).is_err());
        assert!(LayerVisibility::open(&cut).is_err());
        let mut extra = bytes.clone();
        extra.push(0xc0);
        let len = (extra.len() - 16) as u32;
        extra[12..16].copy_from_slice(&len.to_le_bytes());
        assert!(LayerVisibility::open(&extra).is_err());

        type Mutate = fn(&mut Value);
        let malformed: &[Mutate] = &[
            |d| panel(d)["children"] = "x".into(),
            |d| {
                inner(d).as_object_mut().unwrap().remove("children");
            },
            |d| {
                d.as_object_mut().unwrap().remove("artboards");
            },
            |d| d["artboards"][1]["layers"] = json!({}),
            |d| d["artboards"][0]["name"] = "A\tB".into(),
        ];
        for mutate in malformed {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            assert_eq!(
                list_visibility_layers(&bytes).err().as_deref(),
                Some(MALFORMED)
            );
            assert_eq!(
                LayerVisibility::open(&bytes).err().as_deref(),
                Some(MALFORMED)
            );
        }

        // Data the strict reader cannot hold is refused instead of being dropped on save.
        let mut doc = base();
        doc["future"]["long"] = "x".repeat(200).into();
        let bytes = file(doc);
        let error = LayerVisibility::open(&bytes).err().unwrap();
        assert!(error.contains("Unsupported project string"), "{error}");
        assert!(list_visibility_layers(&bytes).is_err());
    }

    #[test]
    fn mixed_opacity_history_preserves_opaque_chunks_and_locks() {
        let mut d = base();
        panel(&mut d)["opacity"] = json!(1);
        leaf(&mut d)["opacity"] = json!(0.25);
        let bytes = file(d.clone());
        let mut edit = LayerVisibility::open(&bytes).unwrap();
        assert!(edit.set_opacity("board", &p(&["panel"]), 0.3).unwrap());
        assert!(edit.set_visible("board", &p(HIDDEN), true).unwrap());
        assert!(edit.set_opacity("board", &p(LEAF), 0.).unwrap());
        let saved = edit.save().unwrap();
        panel(&mut d)["opacity"] = json!(0.3);
        inner(&mut d)["children"][1]["visible"] = json!(true);
        leaf(&mut d)["opacity"] = json!(0.0);
        assert_eq!(document(&saved), d);
        assert_eq!(
            checked::read(&saved[16..]).unwrap().chunks["chunk"].data,
            RGBA
        );
        let cold = LayerVisibility::open(&saved).unwrap();
        assert_eq!(cold.opacity("board", &p(LEAF)).unwrap(), Some(0.));
        assert_eq!(cold.save().unwrap(), saved);
        assert!(edit.undo());
        assert_eq!(edit.history_target(false).unwrap().path, p(HIDDEN));
        assert_eq!(edit.history_target(true).unwrap().path, p(LEAF));
        assert_eq!(edit.opacity("board", &p(LEAF)).unwrap(), Some(0.25));
        assert!(edit.visible("board", &p(HIDDEN)).unwrap());
        for bad in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            assert!(edit.set_opacity("board", &p(LEAF), bad).is_err());
        }
        assert!(edit.set_opacity("board", &p(&["bg"]), 0.4).is_err());
        assert!(edit.set_opacity("board", &p(HIDDEN), 0.4).is_err());
        assert!(!edit.set_opacity("board", &p(LEAF), 0.25).unwrap());
        assert!(edit.redo());
        assert_eq!(edit.save().unwrap(), saved);
        assert!(edit.undo() && edit.undo() && edit.undo());
        assert!(edit.history_target(false).is_none());
        assert_eq!(edit.history_target(true).unwrap().path, p(&["panel"]));
        assert!(!edit.is_modified());
        assert_eq!(edit.save().unwrap(), bytes);
    }

    const SHARED: [(Blend, &str); 5] = [
        (Blend::Normal, "normal"),
        (Blend::Multiply, "multiply"),
        (Blend::Screen, "screen"),
        (Blend::Darken, "darken"),
        (Blend::Lighten, "lighten"),
    ];

    // The group is normal, the nested vector multiplies at a quarter opacity, the raster uses
    // a web-only mode and the hidden text layer stores none.
    fn blended() -> Value {
        let mut d = base();
        panel(&mut d)["blendMode"] = json!("normal");
        leaf(&mut d)["blendMode"] = json!("multiply");
        leaf(&mut d)["opacity"] = json!(0.25);
        panel(&mut d)["children"][1]["blendMode"] = json!("overlay");
        d
    }

    #[test]
    fn every_shared_mode_rewrites_only_its_own_string() {
        for (from, from_name) in SHARED {
            for (to, to_name) in SHARED {
                let mut d = base();
                leaf(&mut d)["blendMode"] = json!(from_name);
                let bytes = file(d.clone());
                let mut v = LayerVisibility::open(&bytes).unwrap();
                assert_eq!(v.blend_mode("board", &p(LEAF)), Ok(Some(from)));
                assert_eq!(v.set_blend_mode("board", &p(LEAF), to), Ok(from != to));
                assert_eq!(v.is_modified(), from != to);
                let out = v.save().unwrap();
                leaf(&mut d)["blendMode"] = json!(to_name);
                assert_eq!(document(&out), d, "{from_name} -> {to_name}");
                assert_eq!(out.len() + from_name.len(), bytes.len() + to_name.len());
                let reopened = LayerVisibility::open(&out).unwrap();
                assert_eq!(reopened.blend_mode("board", &p(LEAF)), Ok(Some(to)));
                assert_eq!(reopened.save().unwrap(), out);
                if from == to {
                    assert_eq!(out, bytes);
                } else if from_name.len() == to_name.len() {
                    let span = v.entries[v.find("board", &p(LEAF)).unwrap()]
                        .blend_at
                        .clone()
                        .unwrap();
                    let diff = changed(&bytes, &out);
                    assert!(!diff.is_empty() && diff.iter().all(|i| span.contains(i)));
                } else {
                    // Bytes before the string are untouched; everything after only shifts.
                    let span = v.entries[v.find("board", &p(LEAF)).unwrap()]
                        .blend_at
                        .clone()
                        .unwrap();
                    assert_eq!(out[16..span.start], bytes[16..span.start]);
                    assert_eq!(out[span.start + 1 + to_name.len()..], bytes[span.end..]);
                }
            }
        }
    }

    #[test]
    fn mixed_blend_opacity_and_visibility_history_restores_exact_bytes() {
        let d = blended();
        let bytes = file(d.clone());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        let group = p(&["panel"]);
        let paint = p(&["panel", "paint"]);
        assert_eq!(v.blend_mode("board", &group), Ok(Some(Blend::Normal)));
        assert_eq!(v.blend_mode("board", &p(LEAF)), Ok(Some(Blend::Multiply)));
        assert_eq!(v.blend_mode("board", &paint), Ok(None));
        assert_eq!(v.blend_mode("board", &p(HIDDEN)), Ok(None));
        assert_eq!(v.set_blend_mode("board", &group, Blend::Normal), Ok(false));
        assert!(!v.can_undo() && !v.is_modified());

        assert_eq!(v.set_blend_mode("board", &group, Blend::Screen), Ok(true));
        assert_eq!(v.set_visible("board", &p(HIDDEN), true), Ok(true));
        assert_eq!(v.set_opacity("board", &p(LEAF), 0.5), Ok(true));
        assert_eq!(
            v.set_blend_mode("board", &p(LEAF), Blend::Lighten),
            Ok(true)
        );
        let saved = v.save().unwrap();
        let mut expected = d.clone();
        panel(&mut expected)["blendMode"] = json!("screen");
        inner(&mut expected)["children"][1]["visible"] = json!(true);
        leaf(&mut expected)["opacity"] = json!(0.5);
        leaf(&mut expected)["blendMode"] = json!("lighten");
        assert_eq!(document(&saved), expected);
        // "multiply" to "lighten" is one byte shorter; the rest keep their lengths.
        assert_eq!(saved.len() + 1, bytes.len());
        let project = checked::read(&saved[16..]).unwrap();
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);
        let cold = LayerVisibility::open(&saved).unwrap();
        assert_eq!(cold.blend_mode("board", &group), Ok(Some(Blend::Screen)));
        assert_eq!(cold.blend_mode("board", &paint), Ok(None));
        assert_eq!(cold.save().unwrap(), saved);

        // Undo steps back through blend, opacity, visibility and blend in turn.
        assert_eq!(v.history_target(false).unwrap().path, p(LEAF));
        assert!(v.undo());
        assert_eq!(v.history_target(true).unwrap().path, p(LEAF));
        assert_eq!(v.blend_mode("board", &p(LEAF)), Ok(Some(Blend::Multiply)));
        assert_eq!(v.opacity("board", &p(LEAF)), Ok(Some(0.5)));
        assert!(v.undo() && v.undo());
        assert_eq!(v.visible("board", &p(HIDDEN)), Ok(false));
        assert_eq!(v.history_target(false).unwrap().path, group);
        let mut only = d.clone();
        panel(&mut only)["blendMode"] = json!("screen");
        assert_eq!(document(&v.save().unwrap()), only);
        assert!(v.undo() && !v.undo() && !v.is_modified());
        assert_eq!(v.save().unwrap(), bytes);
        assert!(v.redo() && v.redo() && v.redo() && v.redo() && !v.redo());
        assert_eq!(v.save().unwrap(), saved);

        // Editing every value back, rather than undoing, also returns the source bytes.
        assert_eq!(v.set_blend_mode("board", &group, Blend::Normal), Ok(true));
        assert_eq!(
            v.set_blend_mode("board", &p(LEAF), Blend::Multiply),
            Ok(true)
        );
        assert_eq!(v.set_opacity("board", &p(LEAF), 0.25), Ok(true));
        assert_eq!(v.set_visible("board", &p(HIDDEN), false), Ok(true));
        assert!(!v.is_modified() && v.can_undo());
        assert_eq!(v.save().unwrap(), bytes);
    }

    #[test]
    fn missing_or_unshared_blend_modes_are_refused_without_touching_history() {
        type Mutate = fn(&mut Value);
        let cases: &[Mutate] = &[
            |d| {
                leaf(d).as_object_mut().unwrap().remove("blendMode");
            },
            |d| leaf(d)["blendMode"] = json!("overlay"),
            |d| leaf(d)["blendMode"] = json!("pass-through"),
            |d| leaf(d)["blendMode"] = json!("Multiply"),
            |d| leaf(d)["blendMode"] = json!(""),
            |d| leaf(d)["blendMode"] = json!(1),
            |d| leaf(d)["blendMode"] = json!(true),
            |d| leaf(d)["blendMode"] = json!(["multiply"]),
            |d| leaf(d)["blendMode"] = json!({"mode":"multiply"}),
            |d| leaf(d)["blendMode"] = json!({"screen":null}),
        ];
        for mutate in cases {
            let mut d = blended();
            mutate(&mut d);
            let bytes = file(d.clone());
            let mut v = LayerVisibility::open(&bytes).unwrap();
            assert_eq!(v.blend_mode("board", &p(LEAF)), Ok(None));
            // A pending redo survives a refused blend edit.
            assert_eq!(v.set_visible("board", &p(LEAF), false), Ok(true));
            assert!(v.undo() && v.can_redo());
            for (mode, _) in SHARED {
                assert_eq!(
                    v.set_blend_mode("board", &p(LEAF), mode).err().as_deref(),
                    Some(NO_BLEND)
                );
            }
            assert!(!v.can_undo() && v.can_redo() && !v.is_modified());
            assert_eq!(v.save().unwrap(), bytes);
            // Opacity and visibility stay editable and the unsupported value is kept as is.
            assert!(v.redo());
            assert_eq!(v.set_opacity("board", &p(LEAF), 0.75), Ok(true));
            let out = v.save().unwrap();
            leaf(&mut d)["opacity"] = json!(0.75);
            leaf(&mut d)["visible"] = json!(false);
            assert_eq!(document(&out), d);
        }

        let bytes = file(blended());
        let mut v = LayerVisibility::open(&bytes).unwrap();
        let cases: &[(&str, &[&str], &str)] = &[
            ("board", &[], NO_TARGET),
            ("", &["panel"], NO_TARGET),
            ("board", &["missing"], NOT_FOUND),
            ("second", &["panel"], NOT_FOUND),
            ("board", &["bg"], LOCKED),
        ];
        for &(board, path, reason) in cases {
            assert_eq!(v.blend_mode(board, &p(path)).err().as_deref(), Some(reason));
            assert_eq!(
                v.set_blend_mode(board, &p(path), Blend::Screen)
                    .err()
                    .as_deref(),
                Some(reason)
            );
        }
        assert!(!v.can_undo() && !v.is_modified());
        assert_eq!(v.save().unwrap(), bytes);
    }

    #[test]
    fn locked_or_animated_layers_refuse_blend_edits() {
        type Case = (fn(&mut Value), &'static [&'static str], &'static str);
        let cases: &[Case] = &[
            (|d| inner(d)["locked"] = true.into(), LEAF, LOCKED),
            (|d| leaf(d)["locked"] = true.into(), LEAF, LOCKED),
            (
                |d| d["artboards"][0]["animation"] = json!({"frames":[]}),
                &["panel"],
                TIMELINE,
            ),
            (|d| d["id"] = "v".into(), LEAF, AMBIGUOUS),
        ];
        for &(mutate, path, reason) in cases {
            let mut d = blended();
            mutate(&mut d);
            let bytes = file(d);
            let mut v = LayerVisibility::open(&bytes).unwrap();
            assert_eq!(
                v.blend_mode("board", &p(path)).err().as_deref(),
                Some(reason)
            );
            assert_eq!(
                v.set_blend_mode("board", &p(path), Blend::Darken)
                    .err()
                    .as_deref(),
                Some(reason)
            );
            assert!(!v.can_undo() && !v.is_modified());
            assert_eq!(v.save().unwrap(), bytes);
        }
    }

    #[test]
    fn shared_modes_match_native_serde_names() {
        // `SHARED` lists the web `BlendMode` names (src/types/document.ts) of every native mode.
        for (mode, name) in SHARED {
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(name));
            assert_eq!(serde_json::from_value::<Blend>(json!(name)).unwrap(), mode);
            assert_eq!(blend_bytes(mode).unwrap()[1..], *name.as_bytes());
        }
    }
}
