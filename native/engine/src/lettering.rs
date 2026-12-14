//! Edit the text of one browser text layer in a strict, uncompressed `.crow` v3 file.
//!
//! The source is never re-encoded. Export splices one MessagePack string over the
//! layer's `text` value, so key order, number encodings, other layers, typography,
//! assets and raster chunks keep their exact bytes. The result must then decode to
//! the source tree with only that string changed.
use crate::checked;
use crate::crow::{payload, MAX_BYTES};
use crossdraw_text::edit::Editor;
use rmp::decode::{read_array_len, read_map_len, read_str_from_slice};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::ops::Range;

pub(super) const MALFORMED: &str = "Malformed project data";
const NOT_FOUND: &str = "No text layer with that ID on that board";
const LOCKED: &str = "The text layer or an enclosing group is locked";
const AMBIGUOUS: &str = "The board or layer ID is missing or not unique in this document";
const RANGES: &str = "Character styles or transforms require the web editor";
const TIMELINE: &str = "Animation cels keep separate copies of this board's layers";
const INVALID: &str = "Text content must be a string";
const UNSAFE: &str = "Insert printable text, line breaks or tabs only";
const TOO_LONG: &str = "Lettering is limited to 64 KiB";
const MAX_TEXT: usize = crossdraw_text::MAX_BYTES;

#[derive(Clone, Debug, PartialEq)]
pub struct TextLayerInfo {
    pub board_id: String,
    pub board_name: String,
    pub layer_id: String,
    pub name: String,
    pub text: String,
}

/// Layers that `Lettering::open` accepts, by board, then bottom to top, depth first.
pub fn list_text_layers(bytes: &[u8]) -> Result<Vec<TextLayerInfo>, String> {
    let project = checked::read(payload(bytes)?)?;
    Ok(scan(&project.document)?
        .into_iter()
        .filter(|f| f.refusal.is_none())
        .map(|f| f.info)
        .collect())
}

pub struct Lettering {
    source: Vec<u8>,
    // The encoded `text` value, relative to the payload after the 16-byte header.
    span: Range<usize>,
    steps: Vec<Step>,
    original: String,
    editor: Editor,
}

impl Lettering {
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
        let steps = steps(found.board, &found.path, "text");
        let span = locate(payload, &steps)?;
        // The byte walk must land on the string held by the validated tree.
        if !matches!(read_str_from_slice(&payload[span.clone()]),
            Ok((text, [])) if text == found.info.text)
        {
            return Err(MALFORMED.into());
        }
        Ok(Self {
            source: bytes.to_vec(),
            span,
            steps,
            editor: Editor::new(&found.info.text)?,
            original: found.info.text,
        })
    }

    pub fn text(&self) -> &str {
        self.editor.text()
    }

    /// UTF-8 byte offsets into `text()`.
    pub fn selection(&self) -> Range<usize> {
        self.editor.selection()
    }

    /// Both ends must be grapheme boundaries.
    pub fn select(&mut self, range: Range<usize>) -> Result<(), String> {
        self.editor.select(range)
    }

    /// Ok(false) when the text would not change; history is then untouched.
    pub fn replace_selection(&mut self, insert: &str) -> Result<bool, String> {
        if unsafe_text(insert) {
            return Err(UNSAFE.into());
        }
        if self.text().len() - self.selection().len() + insert.len() > MAX_TEXT {
            return Err(TOO_LONG.into());
        }
        self.editor.replace_selection(insert)
    }

    /// Deletes the selection, or the grapheme before the caret.
    pub fn backspace(&mut self) -> Result<bool, String> {
        self.editor.backspace()
    }

    pub fn undo(&mut self) -> bool {
        self.editor.undo()
    }

    pub fn redo(&mut self) -> bool {
        self.editor.redo()
    }

    pub fn is_modified(&self) -> bool {
        self.text() != self.original
    }

    /// A new file. Unchanged text returns the source bytes exactly.
    pub fn export(&self) -> Result<Vec<u8>, String> {
        if !self.is_modified() {
            return Ok(self.source.clone());
        }
        let mut out = Vec::with_capacity(self.source.len() + MAX_TEXT);
        out.extend_from_slice(&self.source[..16 + self.span.start]);
        rmp::encode::write_str(&mut out, self.text()).map_err(|_| MALFORMED)?;
        out.extend_from_slice(&self.source[16 + self.span.end..]);
        if out.len() > MAX_BYTES {
            return Err("Project exceeds 16 MiB".into());
        }
        let len = (out.len() - 16) as u32;
        out[12..16].copy_from_slice(&len.to_le_bytes());
        verify(&self.source, &out, &self.steps, self.text().into())?;
        Ok(out)
    }
}

// `out` must decode to the source tree with only the value at `steps` replaced.
pub(super) fn verify(
    source: &[u8],
    out: &[u8],
    steps: &[Step],
    value: Value,
) -> Result<(), String> {
    let before = checked::read(&source[16..])?;
    let after = checked::read(payload(out)?).map_err(|e| format!("Readback failed: {e}"))?;
    let mut expected = before.document;
    let mut target = &mut expected;
    for step in steps {
        target = match *step {
            Step::Key(key) => target.get_mut(key),
            Step::Index(index) => target.get_mut(index),
        }
        .ok_or(MALFORMED)?;
    }
    *target = value;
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

struct Found {
    info: TextLayerInfo,
    board: usize,
    path: Vec<usize>,
    refusal: Option<&'static str>,
}

// Native controls may truncate a string at NUL or normalize an unrepresentable line ending.
fn unsafe_text(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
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
    let boards = doc["artboards"].as_array().ok_or(MALFORMED)?;
    for (index, board) in boards.iter().enumerate() {
        let refusal = if board["animation"].get("cels").is_some() {
            Some(TIMELINE)
        } else if !scan.unique(&board["id"]) {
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

pub(super) fn board_name<'v>(board: &'v Value, id: &'v str) -> Result<&'v str, String> {
    match board.get("name") {
        Some(Value::String(name)) if !name.chars().any(char::is_control) && !name.is_empty() => {
            Ok(name.as_str())
        }
        None | Some(Value::Null) => Ok(id),
        _ => Err(MALFORMED.into()),
    }
}

pub(super) fn unique(ids: &HashMap<&str, usize>, id: &Value) -> bool {
    id.as_str().is_some_and(|id| {
        !id.is_empty() && !id.chars().any(char::is_control) && ids.get(id) == Some(&1)
    })
}

// Cel copies, masks, symbols and other boards all count, wherever they nest.
pub(super) fn count_ids<'v>(value: &'v Value, ids: &mut HashMap<&'v str, usize>) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| count_ids(v, ids)),
        Value::Object(map) => {
            if let Some(id) = map.get("id").and_then(Value::as_str) {
                *ids.entry(id).or_default() += 1;
            }
            map.values().for_each(|v| count_ids(v, ids));
        }
        _ => {}
    }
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
    fn unique(&self, id: &Value) -> bool {
        unique(&self.ids, id)
    }

    fn layers(&mut self, layers: &'v Value, inherited: Option<&'static str>) -> Result<(), String> {
        for (index, layer) in layers.as_array().ok_or(MALFORMED)?.iter().enumerate() {
            self.path.push(index);
            // A missing or non-boolean lock is treated as locked.
            let refusal = inherited.or((layer["locked"] != false).then_some(LOCKED));
            match layer["type"].as_str() {
                Some("group") => self.layers(&layer["children"], refusal)?,
                Some("text") => {
                    let refusal = refusal.or_else(|| self.refusal(layer));
                    let text = |key: &str| layer[key].as_str().unwrap_or_default().to_owned();
                    self.found.push(Found {
                        info: TextLayerInfo {
                            board_id: self.board_id.to_owned(),
                            board_name: self.board_name.to_owned(),
                            layer_id: text("id"),
                            name: text("name"),
                            text: text("text"),
                        },
                        board: self.board,
                        path: self.path.clone(),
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
        let stale = |key: &str| match &layer[key] {
            Value::Null => false,
            Value::Array(items) => !items.is_empty(),
            _ => true,
        };
        let Some(text) = layer["text"].as_str() else {
            return Some(INVALID);
        };
        if unsafe_text(text)
            || layer["name"]
                .as_str()
                .is_some_and(|name| name.chars().any(char::is_control))
        {
            Some(UNSAFE)
        } else if !self.unique(&layer["id"]) {
            Some(AMBIGUOUS)
        } else if stale("characterStyles") || stale("characterTransforms") {
            Some(RANGES)
        } else {
            None
        }
    }
}

pub(super) enum Step {
    Key(&'static str),
    Index(usize),
}

// Address of field `key` on the layer at `path` (indices from the board's top-level layers).
pub(super) fn steps(board: usize, path: &[usize], key: &'static str) -> Vec<Step> {
    let mut steps = vec![
        Step::Key("artboards"),
        Step::Index(board),
        Step::Key("layers"),
    ];
    for (depth, &index) in path.iter().enumerate() {
        if depth > 0 {
            steps.push(Step::Key("children"));
        }
        steps.push(Step::Index(index));
    }
    steps.push(Step::Key(key));
    steps
}

// Byte range of the value at `steps`. The payload already passed checked::read,
// so keys are unique strings; lengths are still bounds checked.
pub(super) fn locate(payload: &[u8], steps: &[Step]) -> Result<Range<usize>, String> {
    let mut input = payload;
    for step in steps {
        match *step {
            Step::Key(key) => {
                let mut pairs = read_map_len(&mut input).map_err(|_| MALFORMED)?;
                loop {
                    pairs = pairs.checked_sub(1).ok_or(MALFORMED)?;
                    let (name, rest) = read_str_from_slice(input).map_err(|_| MALFORMED)?;
                    input = rest;
                    if name == key {
                        break;
                    }
                    skip(&mut input)?;
                }
            }
            Step::Index(index) => {
                if index >= read_array_len(&mut input).map_err(|_| MALFORMED)? as usize {
                    return Err(MALFORMED.into());
                }
                for _ in 0..index {
                    skip(&mut input)?;
                }
            }
        }
    }
    let start = payload.len() - input.len();
    skip(&mut input)?;
    Ok(start..payload.len() - input.len())
}

fn skip(input: &mut &[u8]) -> Result<(), String> {
    let mut reader = rmp_serde::Deserializer::new(input);
    reader.set_max_depth(20);
    serde::de::IgnoredAny::deserialize(&mut reader).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked::{Chunk, Project};
    use serde_json::json;
    use std::collections::BTreeMap;

    const FIXTURE: &[u8] = include_bytes!("../../fixtures/lettering.crow");
    const BOARD: &str = "dfa61671-4c96-4dfd-885f-2d1ecb77a4bd";
    const LAYER: &str = "57f6a0fc-91f5-4a53-bba0-d105aec5bf7e";
    const RGBA: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    fn synthetic(document: Value) -> Vec<u8> {
        let chunk = Chunk {
            width: 2,
            height: 1,
            data: &RGBA,
        };
        let chunks = BTreeMap::from([("chunk", chunk)]);
        let mut bytes = crate::crow::HEADER.to_vec();
        bytes.extend([0; 4]);
        rmp_serde::encode::write_named(&mut bytes, &Project { document, chunks }).unwrap();
        let len = (bytes.len() - 16) as u32;
        bytes[12..16].copy_from_slice(&len.to_le_bytes());
        bytes
    }

    // A text layer inside an unlocked group beside a locked raster layer.
    fn base() -> Value {
        json!({"id":"doc","metadata":{"title":"Synthetic"},"assets":{"colors":[]},
            "artboards":[{"id":"board","name":"Page","width":2,"height":1,"layers":[
                {"id":"panel","type":"group","locked":false,"children":[
                    {"id":"t","type":"text","name":"Balloon","locked":false,"text":"Hey",
                        "fontSize":24,"fontFamily":"sans-serif","characterStyles":[]}]},
                {"id":"paint","type":"raster","locked":true,"imageChunkId":"chunk","width":2,"height":1}]}]})
    }

    fn group(d: &mut Value) -> &mut Value {
        &mut d["artboards"][0]["layers"][0]
    }

    fn text(d: &mut Value) -> &mut Value {
        &mut group(d)["children"][0]
    }

    #[test]
    fn fixture_edit_changes_only_the_text() {
        let list = list_text_layers(FIXTURE).unwrap();
        let info = TextLayerInfo {
            board_id: BOARD.into(),
            board_name: "Artboard 1".into(),
            layer_id: LAYER.into(),
            name: "Lettering".into(),
            text: "Hello!".into(),
        };
        assert_eq!(list, [info]);

        let mut l = Lettering::open(FIXTURE, BOARD, LAYER).unwrap();
        assert_eq!(l.export().unwrap(), FIXTURE);
        l.select(0..5).unwrap();
        assert!(l.replace_selection("👩‍🎨").unwrap());
        assert_eq!(l.text(), "👩‍🎨!");
        // Inside the ZWJ sequence.
        assert!(l.select(4..11).is_err());
        assert!(l.backspace().unwrap());
        assert_eq!(l.text(), "!");
        assert!(l.undo());
        assert_eq!(l.text(), "👩‍🎨!");

        let out = l.export().unwrap();
        let (start, end) = (16 + l.span.start, 16 + l.span.end);
        assert_eq!(out[..12], FIXTURE[..12]);
        assert_eq!(out[16..start], FIXTURE[16..start]);
        assert_eq!(out[out.len() - (FIXTURE.len() - end)..], FIXTURE[end..]);
        let mut expected = checked::read(&FIXTURE[16..]).unwrap().document;
        expected["artboards"][0]["layers"][4]["text"] = "👩‍🎨!".into();
        assert_eq!(checked::read(&out[16..]).unwrap().document, expected);
        assert_eq!(list_text_layers(&out).unwrap()[0].text, "👩‍🎨!");

        assert!(l.undo() && !l.is_modified());
        assert_eq!(l.export().unwrap(), FIXTURE);
        assert!(l.redo());
        assert_eq!(l.export().unwrap(), out);
    }

    #[test]
    fn only_exact_uncompressed_v3_files_open() {
        let mut cases = Vec::new();
        // Version 2, version 259, compressed flag, reserved byte.
        for (at, value) in [(6, 2), (7, 1), (10, 1), (11, 1)] {
            let mut bytes = FIXTURE.to_vec();
            bytes[at] = value;
            cases.push(bytes);
        }
        cases.push(FIXTURE[..FIXTURE.len() - 1].to_vec());
        let mut extra = FIXTURE.to_vec();
        extra.push(0xc0);
        let len = (extra.len() - 16) as u32;
        extra[12..16].copy_from_slice(&len.to_le_bytes());
        cases.push(extra);
        for bytes in cases {
            assert!(list_text_layers(&bytes).is_err());
            assert!(Lettering::open(&bytes, BOARD, LAYER).is_err());
        }
    }

    #[test]
    fn nested_child_edit_keeps_raster_chunks() {
        let bytes = synthetic(base());
        let list = list_text_layers(&bytes).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].board_id.as_str(), list[0].layer_id.as_str()),
            ("board", "t")
        );
        for (board, layer) in [("board", "paint"), ("board", "missing"), ("other", "t")] {
            assert_eq!(
                Lettering::open(&bytes, board, layer).err().as_deref(),
                Some(NOT_FOUND)
            );
        }

        let mut l = Lettering::open(&bytes, "board", "t").unwrap();
        l.select(0..3).unwrap();
        assert!(l.replace_selection("Hey,\nyou").unwrap());
        let out = l.export().unwrap();
        let project = checked::read(&out[16..]).unwrap();
        let mut expected = base();
        text(&mut expected)["text"] = "Hey,\nyou".into();
        assert_eq!(project.document, expected);
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &RGBA[..]);
    }

    #[test]
    fn unsafe_insertions_and_overlong_text_are_refused() {
        let bytes = synthetic(base());
        let mut l = Lettering::open(&bytes, "board", "t").unwrap();
        for bad in ["\0", "a\rb", "\u{1b}[2J", "\u{7f}", "\u{85}"] {
            assert_eq!(l.replace_selection(bad).err().as_deref(), Some(UNSAFE));
        }
        assert_eq!(
            l.replace_selection(&"a".repeat(MAX_TEXT - 2))
                .err()
                .as_deref(),
            Some(TOO_LONG)
        );
        assert!(!l.is_modified() && !l.undo());
        assert!(l.replace_selection(&"a".repeat(MAX_TEXT - 3)).unwrap());
        assert_eq!(l.text().len(), MAX_TEXT);
        let out = l.export().unwrap();
        assert_eq!(list_text_layers(&out).unwrap()[0].text, l.text());
    }

    #[test]
    fn ambiguous_locked_stale_or_animated_targets_are_refused_and_unlisted() {
        type Case = (fn(&mut Value), &'static str);
        let cases: &[Case] = &[
            (|d| text(d)["text"] = "Hello\0there".into(), UNSAFE),
            (|d| text(d)["name"] = "A\nB".into(), UNSAFE),
            (|d| group(d)["locked"] = true.into(), LOCKED),
            (|d| text(d)["locked"] = true.into(), LOCKED),
            (
                |d| {
                    text(d).as_object_mut().unwrap().remove("locked");
                },
                LOCKED,
            ),
            (
                |d| text(d)["characterStyles"] = json!([{"start":0,"end":1,"fontWeight":"bold"}]),
                RANGES,
            ),
            (
                |d| {
                    text(d)["characterTransforms"] = json!([{"charIndex":0,"x":1,"y":0,
                        "rotation":0,"scaleX":1,"scaleY":1}])
                },
                RANGES,
            ),
            (
                |d| d["artboards"][0]["animation"] = json!({"frames":[],"cels":{}}),
                TIMELINE,
            ),
            (
                |d| d["artboards"][0]["layers"][1]["mask"] = json!({"id":"t","type":"vector"}),
                AMBIGUOUS,
            ),
            (|d| d["id"] = "board".into(), AMBIGUOUS),
            (
                |d| {
                    let copy = text(d).clone();
                    group(d)["children"].as_array_mut().unwrap().push(copy);
                },
                AMBIGUOUS,
            ),
            (
                |d| {
                    let copy = text(d).clone();
                    let board = json!({"id":"other","layers":[copy]});
                    d["artboards"].as_array_mut().unwrap().push(board);
                },
                AMBIGUOUS,
            ),
            (|d| text(d)["text"] = 7.into(), INVALID),
        ];
        for (mutate, reason) in cases {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = synthetic(doc);
            assert!(list_text_layers(&bytes).unwrap().is_empty(), "{reason}");
            assert_eq!(
                Lettering::open(&bytes, "board", "t").err().as_deref(),
                Some(*reason)
            );
        }
    }
}
