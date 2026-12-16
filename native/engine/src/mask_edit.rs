//! Turn one existing vector mask on or off in a strict, uncompressed `.crow` v3 file.
//!
//! As with `Lettering`, the source is never re-encoded. Save rewrites the single
//! MessagePack boolean marker of the target's `mask.visible`, so every other byte,
//! unknown field and raster chunk is kept, then checks that the result decodes to the
//! source tree with only that boolean changed.
use crate::checked;
use crate::crow::payload;
use crate::lettering::{board_name, count_ids, locate, steps, unique, verify, Step, MALFORMED};
use rmp::Marker;
use serde_json::Value;
use std::collections::HashMap;

const NOT_FOUND: &str = "No group or vector layer with a mask has that ID on that board";
const LOCKED: &str = "The mask, its layer or an enclosing group is locked";
const AMBIGUOUS: &str = "The board or layer ID is missing or not unique in this document";
const TIMELINE: &str = "Mask editing supports static boards only";
const UNSUPPORTED: &str = "Only vector masks with an on/off state can be toggled";
const UNSAFE: &str = "Layer names must not contain control characters";

#[derive(Clone, Debug, PartialEq)]
pub struct MaskLayerInfo {
    pub board_id: String,
    pub layer_id: String,
    pub board_name: String,
    pub name: String,
    pub enabled: bool,
}

/// Layers that `MaskCopy::open` accepts, by board, then bottom to top, groups before children.
pub fn list_mask_layers(bytes: &[u8]) -> Result<Vec<MaskLayerInfo>, String> {
    let project = checked::read(payload(bytes)?)?;
    Ok(scan(&project.document)?
        .into_iter()
        .filter(|f| f.refusal.is_none())
        .map(|f| f.info)
        .collect())
}

pub struct MaskCopy {
    source: Vec<u8>,
    // File offset of the `mask.visible` boolean marker.
    at: usize,
    steps: Vec<Step>,
    original: bool,
    enabled: bool,
    // Every recorded edit flips the one boolean, so history is two counts.
    undo: usize,
    redo: usize,
}

impl MaskCopy {
    pub fn open(bytes: &[u8], board_id: &str, layer_id: &str) -> Result<Self, String> {
        let payload = payload(bytes)?;
        let project = checked::read(payload)?;
        let mut hits = scan(&project.document)?
            .into_iter()
            .filter(|f| f.info.board_id == board_id && f.info.layer_id == layer_id);
        let found = hits.next().ok_or(NOT_FOUND)?;
        if hits.next().is_some() {
            return Err(AMBIGUOUS.into());
        }
        if let Some(reason) = found.refusal {
            return Err(reason.into());
        }
        let mut steps = steps(found.board, &found.path, "mask");
        steps.push(Step::Key("visible"));
        let span = locate(payload, &steps)?;
        // The byte walk must land on the boolean held by the validated tree.
        if payload[span.clone()] != [marker(found.info.enabled)] {
            return Err(MALFORMED.into());
        }
        Ok(Self {
            source: bytes.to_vec(),
            at: 16 + span.start,
            steps,
            original: found.info.enabled,
            enabled: found.info.enabled,
            undo: 0,
            redo: 0,
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_modified(&self) -> bool {
        self.enabled != self.original
    }

    /// False when the mask is already in that state; history is then untouched.
    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        if enabled == self.enabled {
            return false;
        }
        self.enabled = enabled;
        self.undo += 1;
        self.redo = 0;
        true
    }

    pub fn can_undo(&self) -> bool {
        self.undo != 0
    }

    pub fn can_redo(&self) -> bool {
        self.redo != 0
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        self.undo -= 1;
        self.redo += 1;
        self.enabled = !self.enabled;
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        self.redo -= 1;
        self.undo += 1;
        self.enabled = !self.enabled;
        true
    }

    /// A new file of the same length. The original state returns the source bytes exactly.
    pub fn save(&self) -> Result<Vec<u8>, String> {
        let mut out = self.source.clone();
        if !self.is_modified() {
            return Ok(out);
        }
        out[self.at] = marker(self.enabled);
        verify(&self.source, &out, &self.steps, self.enabled.into())?;
        Ok(out)
    }
}

fn marker(value: bool) -> u8 {
    (if value { Marker::True } else { Marker::False }).to_u8()
}

struct Found {
    info: MaskLayerInfo,
    board: usize,
    path: Vec<usize>,
    refusal: Option<&'static str>,
}

fn scan(doc: &Value) -> Result<Vec<Found>, String> {
    let mut scan = Scan {
        ids: HashMap::new(),
        found: Vec::new(),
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
    Ok(scan.found)
}

struct Scan<'v> {
    ids: HashMap<&'v str, usize>,
    found: Vec<Found>,
    board: usize,
    board_id: &'v str,
    board_name: &'v str,
    path: Vec<usize>,
}

impl<'v> Scan<'v> {
    fn layers(&mut self, layers: &'v Value, inherited: Option<&'static str>) -> Result<(), String> {
        for (index, layer) in layers.as_array().ok_or(MALFORMED)?.iter().enumerate() {
            self.path.push(index);
            // A missing or non-boolean lock is treated as locked.
            let refusal = inherited.or((layer["locked"] != false).then_some(LOCKED));
            let group = layer["type"] == "group";
            if (group || layer["type"] == "vector") && !layer["mask"].is_null() {
                let text = |key: &str| layer[key].as_str().unwrap_or_default().to_owned();
                let own = refusal.or_else(|| self.refusal(layer));
                self.found.push(Found {
                    info: MaskLayerInfo {
                        board_id: self.board_id.to_owned(),
                        layer_id: text("id"),
                        board_name: self.board_name.to_owned(),
                        name: text("name"),
                        enabled: layer["mask"]["visible"] == true,
                    },
                    board: self.board,
                    path: self.path.clone(),
                    refusal: own,
                });
            }
            if group {
                self.layers(&layer["children"], refusal)?;
            }
            self.path.pop();
        }
        Ok(())
    }

    fn refusal(&self, layer: &Value) -> Option<&'static str> {
        let mask = &layer["mask"];
        let vector = mask["type"] == "vector"
            && (layer["maskType"].is_null() || layer["maskType"] == "vector");
        if mask["locked"] != false {
            Some(LOCKED)
        } else if !vector || !mask["visible"].is_boolean() {
            Some(UNSUPPORTED)
        } else if layer["name"]
            .as_str()
            .is_some_and(|name| name.chars().any(char::is_control))
        {
            Some(UNSAFE)
        } else if !unique(&self.ids, &layer["id"]) {
            Some(AMBIGUOUS)
        } else {
            None
        }
    }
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

    // A disabled vector mask inside a group with an enabled one, beside a locked raster
    // and a masked text layer. Unknown fields sit at the root and inside the mask.
    fn base() -> Value {
        let child = json!({"id":"v","type":"vector","name":"Ink","visible":true,"locked":false,
                            "maskType":"vector","paths":[],
                            "mask":{"id":"vm","type":"vector","locked":false,"visible":false,"unknown":{"a":1},
                                "paths":[{"id":"p","closed":true,
                                    "segments":[{"type":"move","x":0,"y":0}]}]}});
        json!({"id":"doc","metadata":{"title":"Masks"},"future":{"keep":[1,2.5,"x"]},
            "artboards":[{"id":"board","name":"Page","width":2,"height":1,"layers":[
                {"id":"panel","type":"group","name":"Panel","visible":true,"locked":false,
                    "mask":{"id":"pm","type":"vector","locked":false,"visible":true,"paths":[]},
                    "children":[
                        child]},
                {"id":"paint","type":"raster","locked":true,"imageChunkId":"chunk",
                    "width":2,"height":1},
                {"id":"t","type":"text","locked":false,"text":"Hi",
                    "mask":{"id":"tm","type":"vector","visible":true}}]}]})
    }

    fn group(d: &mut Value) -> &mut Value {
        &mut d["artboards"][0]["layers"][0]
    }

    fn vector(d: &mut Value) -> &mut Value {
        &mut group(d)["children"][0]
    }

    fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
        assert_eq!(a.len(), b.len());
        (0..a.len()).filter(|&i| a[i] != b[i]).collect()
    }

    #[test]
    fn lists_and_opens_only_masked_groups_and_vectors() {
        let bytes = file(base());
        let info = |layer_id: &str, name: &str, enabled| MaskLayerInfo {
            board_id: "board".into(),
            layer_id: layer_id.into(),
            board_name: "Page".into(),
            name: name.into(),
            enabled,
        };
        assert_eq!(
            list_mask_layers(&bytes).unwrap(),
            [info("panel", "Panel", true), info("v", "Ink", false)]
        );
        for (board, layer) in [
            ("board", "paint"),
            ("board", "t"),
            ("board", "missing"),
            ("other", "v"),
        ] {
            assert_eq!(
                MaskCopy::open(&bytes, board, layer).err().as_deref(),
                Some(NOT_FOUND)
            );
        }
        let mut cut = bytes.clone();
        cut.pop();
        assert!(list_mask_layers(&cut).is_err());
        assert!(MaskCopy::open(&cut, "board", "v").is_err());
    }

    #[test]
    fn enabling_flips_one_byte_with_undo_redo_save_and_reopen() {
        let bytes = file(base());
        let mut m = MaskCopy::open(&bytes, "board", "v").unwrap();
        assert!(!m.enabled());
        assert_eq!(m.save().unwrap(), bytes);
        assert!(!m.can_undo() && !m.can_redo());
        assert!(!m.set_enabled(false) && !m.undo() && !m.redo());
        assert!(m.set_enabled(true) && m.enabled());
        assert!(m.is_modified());

        let out = m.save().unwrap();
        assert_eq!(changed(&bytes, &out), [m.at]);
        assert_eq!((bytes[m.at], out[m.at]), (0xc2, 0xc3));
        assert_eq!(&bytes[m.at - 8..m.at], b"\xa7visible");
        let project = checked::read(&out[16..]).unwrap();
        let mut expected = base();
        vector(&mut expected)["mask"]["visible"] = true.into();
        assert_eq!(project.document, expected);
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);

        let reopened = MaskCopy::open(&out, "board", "v").unwrap();
        assert!(reopened.enabled());
        assert_eq!(reopened.save().unwrap(), out);
        assert!(list_mask_layers(&out).unwrap()[1].enabled);

        assert!(m.can_undo() && !m.can_redo());
        assert!(m.undo() && !m.enabled() && !m.undo());
        assert!(!m.can_undo() && m.can_redo());
        assert!(!m.is_modified());
        assert_eq!(m.save().unwrap(), bytes);
        assert!(m.redo() && m.enabled() && !m.redo());
        assert!(m.can_undo() && !m.can_redo());
        assert_eq!(m.save().unwrap(), out);
        // A new edit after undo drops the redo branch.
        assert!(m.undo() && m.set_enabled(true) && !m.redo());
        assert!(m.set_enabled(false) && m.set_enabled(true));
        assert!(m.undo() && m.undo() && m.undo() && !m.undo());
        assert!(!m.enabled());
        assert_eq!(m.save().unwrap(), bytes);
    }

    #[test]
    fn a_group_lock_applies_to_children_but_an_unsupported_group_mask_does_not() {
        let mut doc = base();
        group(&mut doc)["locked"] = true.into();
        let bytes = file(doc);
        assert!(list_mask_layers(&bytes).unwrap().is_empty());
        assert_eq!(
            MaskCopy::open(&bytes, "board", "panel").err().as_deref(),
            Some(LOCKED)
        );
        let mut doc = base();
        group(&mut doc)["maskType"] = "alpha".into();
        let bytes = file(doc);
        assert_eq!(list_mask_layers(&bytes).unwrap().len(), 1);
        let mut child = MaskCopy::open(&bytes, "board", "v").unwrap();
        assert!(child.set_enabled(true) && child.set_enabled(false));
        assert!(!child.is_modified());
        assert_eq!(child.save().unwrap(), bytes);
        assert!(child.undo() && child.is_modified());
    }

    #[test]
    fn group_mask_is_addressed_apart_from_nested_masks() {
        let bytes = file(base());
        let nested = MaskCopy::open(&bytes, "board", "v").unwrap().at;
        let mut m = MaskCopy::open(&bytes, "board", "panel").unwrap();
        assert!(m.enabled() && m.set_enabled(false));
        let out = m.save().unwrap();
        assert_ne!(m.at, nested);
        assert_eq!(changed(&bytes, &out), [m.at]);
        assert_eq!((bytes[m.at], out[m.at]), (0xc3, 0xc2));
        let mut expected = base();
        group(&mut expected)["mask"]["visible"] = false.into();
        assert_eq!(checked::read(&out[16..]).unwrap().document, expected);
        assert!(!MaskCopy::open(&out, "board", "panel").unwrap().enabled());
    }

    #[test]
    fn locked_ambiguous_animated_or_unsupported_targets_are_refused_and_unlisted() {
        type Case = (fn(&mut Value), &'static str);
        let cases: &[Case] = &[
            (|d| group(d)["locked"] = true.into(), LOCKED),
            (|d| vector(d)["locked"] = true.into(), LOCKED),
            (|d| vector(d)["mask"]["locked"] = true.into(), LOCKED),
            (
                |d| {
                    vector(d)["mask"].as_object_mut().unwrap().remove("locked");
                },
                LOCKED,
            ),
            (|d| vector(d)["mask"]["locked"] = 0.into(), LOCKED),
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
                |d| d["artboards"][0]["animation"] = json!({"frames":[],"cels":{}}),
                TIMELINE,
            ),
            (
                |d| d["artboards"][0]["layers"][1]["mask"] = json!({"id":"v","type":"vector"}),
                AMBIGUOUS,
            ),
            (|d| d["id"] = "board".into(), AMBIGUOUS),
            (
                |d| {
                    let copy = vector(d).clone();
                    group(d)["children"].as_array_mut().unwrap().push(copy);
                },
                AMBIGUOUS,
            ),
            (
                |d| {
                    let copy = vector(d).clone();
                    let board = json!({"id":"other","layers":[copy]});
                    d["artboards"].as_array_mut().unwrap().push(board);
                },
                AMBIGUOUS,
            ),
            (|d| vector(d)["mask"]["type"] = "raster".into(), UNSUPPORTED),
            (|d| vector(d)["maskType"] = "alpha".into(), UNSUPPORTED),
            (
                |d| {
                    vector(d)["mask"].as_object_mut().unwrap().remove("visible");
                },
                UNSUPPORTED,
            ),
            (|d| vector(d)["mask"]["visible"] = 1.into(), UNSUPPORTED),
            (|d| vector(d)["name"] = "A\nB".into(), UNSAFE),
        ];
        for (mutate, reason) in cases {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            let list = list_mask_layers(&bytes).unwrap();
            assert!(list.iter().all(|i| i.layer_id != "v"), "{reason}");
            assert_eq!(
                MaskCopy::open(&bytes, "board", "v").err().as_deref(),
                Some(*reason)
            );
        }
    }
}
