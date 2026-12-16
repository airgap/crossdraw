//! Recolor the solid fill of one vector layer inside a symbol definition in a strict,
//! uncompressed `.crow` v3 file.
//!
//! A `symbol-instance` layer holds only a `symbolId` reference into the document's
//! `symbols`, so changing the shared definition changes every linked instance in the same
//! file. As with `Lettering`, the source is never re-encoded. Save splices one MessagePack
//! string over the layer's `fill.color`, then checks that the result decodes to the source
//! tree with only that string changed.
//!
//! Edits that would not reach every instance, or would need a lossy conversion, are
//! refused: fill overrides on any instance or variant, slot content, gradient, pattern and
//! noise fills, colors not stored as `#rrggbb`, and fills driven by styles, variables or
//! keyframes. This edits the file only; the native preview does not render symbols.
use crate::checked;
use crate::crow::{payload, MAX_BYTES};
use crate::lettering::{count_ids, locate, unique, verify, Step, MALFORMED};
use rmp::decode::read_str_from_slice;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

const NOT_FOUND: &str = "No vector layer with that ID in that symbol definition";
const LOCKED: &str = "The layer or an enclosing group in the symbol is locked";
const AMBIGUOUS: &str = "The symbol or layer ID is missing or not unique in this document";
const UNSAFE: &str = "Symbol and layer names must not contain control characters";
const SLOT: &str = "Instances can replace slot content, so slot layers are not shared";
const NO_FILL: &str = "The layer has no fill; adding one requires the web editor";
const NOT_SOLID: &str =
    "Only solid fills can be recolored; gradient, pattern and noise fills are not converted";
const COLOR: &str =
    "Only solid colors stored as #rrggbb can be recolored; other notations are not converted";
const LINKED: &str = "A shared color style or variable drives this fill";
const ANIMATED: &str = "Keyframed symbol layers require the web editor";
const OVERRIDDEN: &str =
    "An instance or variant overrides this fill, so a shared edit would not reach it";
const RGB: &str = "Choose a 24-bit RGB color";
const MAX_HISTORY: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct SymbolFillInfo {
    pub symbol_id: String,
    pub symbol_name: String,
    pub layer_id: String,
    pub name: String,
    pub rgb: u32,
    /// `symbol-instance` layers linking this symbol anywhere in the file, including
    /// groups, animation cels, slot content and other symbol definitions.
    pub instances: usize,
}

/// Layers that `SymbolFill::open` accepts, by symbol, then bottom to top, depth first.
pub fn list_symbol_fills(bytes: &[u8]) -> Result<Vec<SymbolFillInfo>, String> {
    let project = checked::read(payload(bytes)?)?;
    Ok(scan(&project.document)?
        .into_iter()
        .filter(|f| f.refusal.is_none())
        .map(|f| f.info)
        .collect())
}

pub struct SymbolFill {
    source: Vec<u8>,
    // The encoded `fill.color` value, relative to the payload after the 16-byte header.
    span: Range<usize>,
    steps: Vec<Step>,
    original: u32,
    rgb: u32,
    instances: usize,
    // Each entry holds the color before the edit it reverses.
    undo: VecDeque<u32>,
    redo: Vec<u32>,
}

impl SymbolFill {
    pub fn open(bytes: &[u8], symbol_id: &str, layer_id: &str) -> Result<Self, String> {
        let payload = payload(bytes)?;
        let project = checked::read(payload)?;
        let mut hits = scan(&project.document)?
            .into_iter()
            .filter(|f| f.info.symbol_id == symbol_id && f.info.layer_id == layer_id);
        let found = hits.next().ok_or(NOT_FOUND)?;
        if hits.next().is_some() {
            return Err(AMBIGUOUS.into());
        }
        if let Some(reason) = found.refusal {
            return Err(reason.into());
        }
        let steps = address(found.symbol, &found.path);
        let span = locate(payload, &steps)?;
        // The byte walk must land on the string held by the validated tree.
        if !matches!(read_str_from_slice(&payload[span.clone()]),
            Ok((color, [])) if color == found.color)
        {
            return Err(MALFORMED.into());
        }
        Ok(Self {
            source: bytes.to_vec(),
            span,
            steps,
            original: found.info.rgb,
            rgb: found.info.rgb,
            instances: found.info.instances,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    pub fn rgb(&self) -> u32 {
        self.rgb
    }

    /// Linked instances in the source file; each one shows the shared fill.
    pub fn instances(&self) -> usize {
        self.instances
    }

    pub fn is_modified(&self) -> bool {
        self.rgb != self.original
    }

    /// Ok(false) when the fill already has that color; history is then untouched.
    pub fn set_rgb(&mut self, rgb: u32) -> Result<bool, String> {
        if rgb > 0xffffff {
            return Err(RGB.into());
        }
        if rgb == self.rgb {
            return Ok(false);
        }
        self.undo.push_back(std::mem::replace(&mut self.rgb, rgb));
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
        self.redo.clear();
        Ok(true)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(rgb) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.rgb, rgb));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(rgb) = self.redo.pop() else {
            return false;
        };
        // Undo and redo together never exceed the cap, so this cannot overflow it.
        self.undo.push_back(std::mem::replace(&mut self.rgb, rgb));
        true
    }

    /// A new file with the color written as lowercase `#rrggbb`. The original color
    /// returns the source bytes exactly, including its letter case.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        if !self.is_modified() {
            return Ok(self.source.clone());
        }
        let color = format!("#{:06x}", self.rgb);
        let mut out = Vec::with_capacity(self.source.len() + 8);
        out.extend_from_slice(&self.source[..16 + self.span.start]);
        rmp::encode::write_str(&mut out, &color).map_err(|_| MALFORMED)?;
        out.extend_from_slice(&self.source[16 + self.span.end..]);
        if out.len() > MAX_BYTES {
            return Err("Project exceeds 16 MiB".into());
        }
        let len = (out.len() - 16) as u32;
        out[12..16].copy_from_slice(&len.to_le_bytes());
        verify(&self.source, &out, &self.steps, color.into())?;
        Ok(out)
    }
}

// Address of `fill.color` on the layer at `path` (indices from the symbol's top-level layers).
fn address(symbol: usize, path: &[usize]) -> Vec<Step> {
    let mut steps = vec![
        Step::Key("symbols"),
        Step::Index(symbol),
        Step::Key("layers"),
    ];
    for (depth, &index) in path.iter().enumerate() {
        if depth > 0 {
            steps.push(Step::Key("children"));
        }
        steps.push(Step::Index(index));
    }
    steps.extend([Step::Key("fill"), Step::Key("color")]);
    steps
}

// Exactly `#` and six hex digits; shorthand, alpha and functional notations are refused.
fn hex(color: &str) -> Option<u32> {
    let digits = color.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

struct Found {
    info: SymbolFillInfo,
    symbol: usize,
    // Layer indices from the symbol's top-level layers.
    path: Vec<usize>,
    color: String,
    refusal: Option<&'static str>,
}

fn scan(doc: &Value) -> Result<Vec<Found>, String> {
    let mut scan = Scan {
        ids: HashMap::new(),
        instances: HashMap::new(),
        overridden: HashSet::new(),
        found: Vec::new(),
        symbol: 0,
        symbol_id: "",
        symbol_name: "",
        count: 0,
        path: Vec::new(),
    };
    count_ids(doc, &mut scan.ids);
    links(doc, &mut scan.instances, &mut scan.overridden);
    let symbols = match doc.get("symbols") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(symbols)) => symbols,
        Some(_) => return Err(MALFORMED.into()),
    };
    for (index, symbol) in symbols.iter().enumerate() {
        let refusal = if !unique(&scan.ids, &symbol["id"]) {
            Some(AMBIGUOUS)
        } else if control(&symbol["name"]) {
            Some(UNSAFE)
        } else {
            None
        };
        scan.symbol = index;
        scan.symbol_id = text(&symbol["id"]);
        scan.symbol_name = text(&symbol["name"]);
        scan.count = scan.instances.get(scan.symbol_id).copied().unwrap_or(0);
        scan.layers(&symbol["layers"], refusal)?;
    }
    Ok(scan.found)
}

// Counts instances per symbol ID and collects layer IDs whose fill any instance or
// variant overrides, wherever they nest: boards, groups, cels, slots and symbols.
fn links<'v>(
    value: &'v Value,
    instances: &mut HashMap<&'v str, usize>,
    overridden: &mut HashSet<&'v str>,
) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| links(v, instances, overridden)),
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("symbol-instance") {
                if let Some(id) = map.get("symbolId").and_then(Value::as_str) {
                    *instances.entry(id).or_default() += 1;
                }
            }
            for key in ["overrides", "layerOverrides"] {
                if let Some(Value::Object(entries)) = map.get(key) {
                    // A null fill override hides the fill, so it counts too.
                    overridden.extend(
                        entries
                            .iter()
                            .filter(|(_, o)| o.get("fill").is_some())
                            .map(|(id, _)| id.as_str()),
                    );
                }
            }
            map.values().for_each(|v| links(v, instances, overridden));
        }
        _ => {}
    }
}

struct Scan<'v> {
    ids: HashMap<&'v str, usize>,
    instances: HashMap<&'v str, usize>,
    overridden: HashSet<&'v str>,
    found: Vec<Found>,
    symbol: usize,
    symbol_id: &'v str,
    symbol_name: &'v str,
    count: usize,
    path: Vec<usize>,
}

impl<'v> Scan<'v> {
    fn layers(&mut self, layers: &'v Value, inherited: Option<&'static str>) -> Result<(), String> {
        for (index, layer) in layers.as_array().ok_or(MALFORMED)?.iter().enumerate() {
            self.path.push(index);
            // A missing or non-boolean lock is treated as locked.
            let refusal = inherited.or((layer["locked"] != false).then_some(LOCKED));
            match layer["type"].as_str() {
                Some("group") => {
                    let slot = !matches!(layer["isSlot"], Value::Null | Value::Bool(false));
                    self.layers(&layer["children"], refusal.or(slot.then_some(SLOT)))?;
                }
                // Masks and nested instances are not listed: neither is this layer's fill.
                Some("vector") => {
                    let refusal = refusal.or_else(|| self.refusal(layer));
                    let color = text(&layer["fill"]["color"]);
                    self.found.push(Found {
                        info: SymbolFillInfo {
                            symbol_id: self.symbol_id.to_owned(),
                            symbol_name: self.symbol_name.to_owned(),
                            layer_id: text(&layer["id"]).to_owned(),
                            name: text(&layer["name"]).to_owned(),
                            rgb: hex(color).unwrap_or_default(),
                            instances: self.count,
                        },
                        symbol: self.symbol,
                        path: self.path.clone(),
                        color: color.to_owned(),
                        refusal,
                    });
                }
                _ => {}
            }
            self.path.pop();
        }
        Ok(())
    }

    fn refusal(&self, layer: &Value) -> Option<&'static str> {
        let fill = &layer["fill"];
        let bound = match &layer["variableBindings"] {
            Value::Null => false,
            Value::Object(bindings) => bindings.keys().any(|k| k.starts_with("fill")),
            _ => true,
        };
        if control(&layer["name"]) {
            Some(UNSAFE)
        } else if !unique(&self.ids, &layer["id"]) {
            Some(AMBIGUOUS)
        } else if fill.is_null() {
            Some(NO_FILL)
        } else if fill["type"] != "solid" {
            Some(NOT_SOLID)
        } else if hex(text(&fill["color"])).is_none() {
            Some(COLOR)
        } else if !layer["fillStyleId"].is_null() || bound {
            Some(LINKED)
        } else if !layer["animation"].is_null() {
            Some(ANIMATED)
        } else if self.overridden.contains(text(&layer["id"])) {
            Some(OVERRIDDEN)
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

    // A "button" symbol whose group holds a solid vector, stored in uppercase, and a
    // gradient vector, beside an unfilled vector; a "badge" symbol with a solid vector and a
    // nested button instance. The board has a button instance with an opacity-only override,
    // another inside a locked group, a solid board vector and a locked raster. Unknown fields
    // sit at the root and inside the target layer.
    fn base() -> Value {
        let face = json!({"id":"face","type":"vector","name":"Face","visible":true,
            "locked":false,"opacity":1,"paths":[{"id":"fp","closed":true,"segments":[
                {"type":"move","x":0,"y":0},{"type":"line","x":8,"y":0},
                {"type":"line","x":8,"y":8}]}],
            "fill":{"type":"solid","color":"#FF8800","opacity":0.5},"stroke":null,
            "unknown":{"keep":[1,2.5,"x"]}});
        let edge = json!({"id":"edge","type":"vector","name":"Edge","visible":true,
            "locked":false,"paths":[],"stroke":null,
            "fill":{"type":"gradient","opacity":1,"gradient":{"id":"g","type":"linear","stops":[]}}});
        json!({"id":"doc","metadata":{"title":"Symbols"},"future":{"keep":[1,2.5,"x"]},
            "assets":{"gradients":[],"patterns":[],"colors":[]},
            "artboards":[{"id":"board","name":"Page","width":16,"height":16,"layers":[
                {"id":"i1","type":"symbol-instance","name":"Button 1","visible":true,
                    "locked":false,"symbolId":"button","overrides":{"face":{"opacity":0.5}}},
                {"id":"panel","type":"group","name":"Panel","visible":true,"locked":true,
                    "children":[{"id":"i2","type":"symbol-instance","name":"Button 2",
                        "visible":true,"locked":true,"symbolId":"button"}]},
                {"id":"v","type":"vector","name":"Loose","visible":true,"locked":false,
                    "paths":[],"fill":{"type":"solid","color":"#000000","opacity":1},
                    "stroke":null},
                {"id":"paint","type":"raster","name":"Paint","visible":true,"locked":true,
                    "imageChunkId":"chunk","width":2,"height":1}]}],
            "symbols":[
                {"id":"button","name":"Button","width":8,"height":8,"layers":[
                    {"id":"frame","type":"group","name":"Frame","visible":true,"locked":false,
                        "children":[face, edge]},
                    {"id":"shine","type":"vector","name":"Shine","visible":true,
                        "locked":false,"paths":[],"fill":null,"stroke":null}],
                    "variants":[{"id":"hover","name":"Hover","propertyValues":{},
                        "layerOverrides":{"face":{"opacity":0.8}}}]},
                {"id":"badge","name":"Badge","width":4,"height":4,"layers":[
                    {"id":"dot","type":"vector","name":"Dot","visible":true,"locked":false,
                        "paths":[],"fill":{"type":"solid","color":"#00ff00","opacity":1},
                        "stroke":null},
                    {"id":"i3","type":"symbol-instance","name":"Nested button",
                        "visible":true,"locked":false,"symbolId":"button"}]}]})
    }

    fn button(d: &mut Value) -> &mut Value {
        &mut d["symbols"][0]
    }

    fn frame(d: &mut Value) -> &mut Value {
        &mut button(d)["layers"][0]
    }

    fn face(d: &mut Value) -> &mut Value {
        &mut frame(d)["children"][0]
    }

    fn instance(d: &mut Value) -> &mut Value {
        &mut d["artboards"][0]["layers"][0]
    }

    fn open(bytes: &[u8]) -> SymbolFill {
        SymbolFill::open(bytes, "button", "face").unwrap()
    }

    fn info(symbol: [&str; 2], layer: [&str; 2], rgb: u32, instances: usize) -> SymbolFillInfo {
        SymbolFillInfo {
            symbol_id: symbol[0].into(),
            symbol_name: symbol[1].into(),
            layer_id: layer[0].into(),
            name: layer[1].into(),
            rgb,
            instances,
        }
    }

    #[test]
    fn lists_solid_symbol_fills_with_linked_instance_counts() {
        let bytes = file(base());
        // The board, locked-group and nested-symbol instances all link the button.
        assert_eq!(
            list_symbol_fills(&bytes).unwrap(),
            [
                info(["button", "Button"], ["face", "Face"], 0xff8800, 3),
                info(["badge", "Badge"], ["dot", "Dot"], 0x00ff00, 0),
            ]
        );
        // Opacity-only overrides on an instance and a variant do not block the edit.
        let f = open(&bytes);
        assert_eq!((f.rgb(), f.instances()), (0xff8800, 3));
        assert!(!f.is_modified() && !f.can_undo() && !f.can_redo());
        assert_eq!(f.save().unwrap(), bytes);

        let cases = [
            ("button", "edge", NOT_SOLID),
            ("button", "shine", NO_FILL),
            ("button", "frame", NOT_FOUND),
            ("button", "dot", NOT_FOUND),
            ("badge", "face", NOT_FOUND),
            ("badge", "i3", NOT_FOUND),
            ("board", "v", NOT_FOUND),
            ("button", "v", NOT_FOUND),
            ("missing", "face", NOT_FOUND),
            ("", "", NOT_FOUND),
        ];
        for (symbol, layer, reason) in cases {
            assert_eq!(
                SymbolFill::open(&bytes, symbol, layer).err().as_deref(),
                Some(reason),
                "{symbol} {layer}"
            );
        }

        let mut doc = base();
        doc.as_object_mut().unwrap().remove("symbols");
        let plain = file(doc);
        assert!(list_symbol_fills(&plain).unwrap().is_empty());
        assert_eq!(
            SymbolFill::open(&plain, "button", "face").err().as_deref(),
            Some(NOT_FOUND)
        );
    }

    #[test]
    fn recolor_splices_one_string_shared_by_every_linked_instance() {
        let bytes = file(base());
        let mut f = open(&bytes);
        assert_eq!(f.set_rgb(0xff8800), Ok(false));
        assert!(!f.can_undo());
        assert_eq!(f.set_rgb(0x123abc), Ok(true));
        assert_eq!(f.rgb(), 0x123abc);
        let out = f.save().unwrap();

        // Both are 7-byte fixstrs, so only bytes inside the color string differ.
        let span = 16 + f.span.start..16 + f.span.end;
        assert_eq!(out.len(), bytes.len());
        assert!((0..out.len())
            .filter(|&i| out[i] != bytes[i])
            .all(|i| span.contains(&i)));
        assert_eq!(&bytes[span.clone()], b"\xa7#FF8800");
        assert_eq!(&out[span], b"\xa7#123abc");

        // Instances keep only their reference; the definition carries the new color.
        let project = checked::read(&out[16..]).unwrap();
        let mut expected = base();
        face(&mut expected)["fill"]["color"] = "#123abc".into();
        assert_eq!(project.document, expected);
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);
        assert_eq!(
            list_symbol_fills(&out).unwrap(),
            [
                info(["button", "Button"], ["face", "Face"], 0x123abc, 3),
                info(["badge", "Badge"], ["dot", "Dot"], 0x00ff00, 0),
            ]
        );
        let reopened = open(&out);
        assert_eq!(reopened.rgb(), 0x123abc);
        assert_eq!(reopened.save().unwrap(), out);

        assert!(f.undo() && !f.undo() && !f.is_modified());
        assert_eq!(f.save().unwrap(), bytes);
        assert!(f.redo() && !f.redo());
        assert_eq!(f.save().unwrap(), out);

        // A new edit drops the redo branch. Returning to the source color restores the
        // source bytes, uppercase included.
        assert!(f.undo() && f.set_rgb(0).unwrap());
        assert!(!f.can_redo() && !f.redo());
        assert!(f.set_rgb(0xff8800).unwrap() && !f.is_modified());
        assert_eq!(f.save().unwrap(), bytes);
    }

    #[test]
    fn colors_beyond_24_bits_are_refused_without_history() {
        let bytes = file(base());
        let mut f = open(&bytes);
        for rgb in [0x100_0000, 0xff88_00ff, u32::MAX] {
            assert_eq!(f.set_rgb(rgb).err().as_deref(), Some(RGB));
        }
        assert_eq!(f.rgb(), 0xff8800);
        assert!(!f.is_modified() && !f.undo());
        assert_eq!(f.save().unwrap(), bytes);
    }

    #[test]
    fn history_is_bounded_and_drops_the_oldest_edits() {
        let bytes = file(base());
        let mut f = open(&bytes);
        for i in 0..MAX_HISTORY + 5 {
            assert!(f.set_rgb(i as u32 + 1).unwrap());
        }
        let mut undone = 0;
        while f.undo() {
            undone += 1;
        }
        assert_eq!(undone, MAX_HISTORY);
        // The five oldest edits fell out of history, so the fifth color remains.
        assert_eq!(f.rgb(), 5);
        let mut expected = base();
        face(&mut expected)["fill"]["color"] = "#000005".into();
        assert_eq!(
            checked::read(&f.save().unwrap()[16..]).unwrap().document,
            expected
        );
        let mut redone = 0;
        while f.redo() {
            redone += 1;
        }
        assert_eq!(redone, MAX_HISTORY);
        assert_eq!(f.undo.len(), MAX_HISTORY);
        assert_eq!(f.rgb(), (MAX_HISTORY + 5) as u32);
    }

    #[test]
    fn unshared_lossy_locked_or_ambiguous_targets_are_refused_and_unlisted() {
        type Case = (fn(&mut Value), &'static str);
        let cases: &[Case] = &[
            (|d| face(d)["fill"]["type"] = "gradient".into(), NOT_SOLID),
            (|d| face(d)["fill"]["type"] = "noise".into(), NOT_SOLID),
            (|d| face(d)["fill"] = "#ff8800".into(), NOT_SOLID),
            (|d| face(d)["fill"] = Value::Null, NO_FILL),
            (|d| face(d)["fill"]["color"] = "#f80".into(), COLOR),
            (|d| face(d)["fill"]["color"] = "#ff8800cc".into(), COLOR),
            (
                |d| face(d)["fill"]["color"] = "rgb(255, 136, 0)".into(),
                COLOR,
            ),
            (|d| face(d)["fill"]["color"] = "#+ff880".into(), COLOR),
            (|d| face(d)["fill"]["color"] = json!(0xff8800), COLOR),
            (
                |d| {
                    face(d)["fill"].as_object_mut().unwrap().remove("color");
                },
                COLOR,
            ),
            (|d| face(d)["locked"] = true.into(), LOCKED),
            (|d| face(d)["locked"] = 0.into(), LOCKED),
            (
                |d| {
                    face(d).as_object_mut().unwrap().remove("locked");
                },
                LOCKED,
            ),
            (|d| frame(d)["locked"] = true.into(), LOCKED),
            (|d| frame(d)["isSlot"] = true.into(), SLOT),
            (|d| frame(d)["isSlot"] = "yes".into(), SLOT),
            (
                |d| {
                    instance(d)["overrides"]["face"]["fill"] =
                        json!({"type":"solid","color":"#0000ff","opacity":1})
                },
                OVERRIDDEN,
            ),
            (
                |d| instance(d)["overrides"]["face"]["fill"] = Value::Null,
                OVERRIDDEN,
            ),
            (
                |d| button(d)["variants"][0]["layerOverrides"]["face"]["fill"] = Value::Null,
                OVERRIDDEN,
            ),
            (
                |d| d["symbols"][1]["layers"][1]["overrides"] = json!({"face":{"fill":null}}),
                OVERRIDDEN,
            ),
            (|d| face(d)["fillStyleId"] = "brand".into(), LINKED),
            (
                |d| {
                    face(d)["variableBindings"] =
                        json!({"fill.color":{"collectionId":"c","variableId":"x"}})
                },
                LINKED,
            ),
            (
                |d| {
                    face(d)["animation"] = json!({"duration":100,"loop":false,"keyframes":[
                        {"id":"k","time":0,"easing":"linear","properties":{"fillColor":"#000000"}}]})
                },
                ANIMATED,
            ),
            (|d| face(d)["name"] = "A\nB".into(), UNSAFE),
            (|d| button(d)["name"] = "B\tx".into(), UNSAFE),
            (
                |d| d["artboards"][0]["layers"][2]["id"] = "face".into(),
                AMBIGUOUS,
            ),
            (|d| d["symbols"][1]["id"] = "button".into(), AMBIGUOUS),
            (|d| d["id"] = "button".into(), AMBIGUOUS),
        ];
        for (mutate, reason) in cases {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            let list = list_symbol_fills(&bytes).unwrap();
            assert!(list.iter().all(|i| i.layer_id != "face"), "{reason}");
            assert_eq!(
                SymbolFill::open(&bytes, "button", "face").err().as_deref(),
                Some(*reason),
                "{reason}"
            );
        }
    }

    #[test]
    fn malformed_or_truncated_files_fail_closed() {
        let bytes = file(base());
        let mut cut = bytes.clone();
        cut.pop();
        assert!(list_symbol_fills(&cut).is_err());
        assert!(SymbolFill::open(&cut, "button", "face").is_err());

        type Mutate = fn(&mut Value);
        let malformed: &[Mutate] = &[
            |d| d["symbols"] = json!({}),
            |d| button(d)["layers"] = "x".into(),
            |d| {
                frame(d).as_object_mut().unwrap().remove("children");
            },
            |d| d["symbols"][1] = "badge".into(),
        ];
        for mutate in malformed {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            assert_eq!(list_symbol_fills(&bytes).err().as_deref(), Some(MALFORMED));
            assert_eq!(
                SymbolFill::open(&bytes, "button", "face").err().as_deref(),
                Some(MALFORMED)
            );
        }
    }

    #[test]
    fn a_misplaced_splice_is_refused_not_written() {
        let bytes = file(base());
        let mut f = open(&bytes);
        // Readback expects the badge's color to change, but the splice lands on the face.
        f.steps = address(1, &[0]);
        assert!(f.set_rgb(0x123abc).unwrap());
        assert!(f.save().unwrap_err().starts_with("Readback differs"));
    }
}
