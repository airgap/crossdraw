//! Replace embedded PNGs in a .crow v3 copy with separate histories for each image.
//!
//! The web editor (`src/layers/smart-object.ts`) stores `embeddedData.data` as base64
//! of raw, unpremultiplied RGBA at `cachedWidth` × `cachedHeight`, whatever `format`
//! says. Only plain `png` sources without a nested `project` can change without
//! desyncing that project, and only at the same size, so the base64 string keeps its
//! length and export overwrites its characters in place. The string marker, header
//! length and every other byte are kept, so `sourceWarp`, smart filters, other layers
//! and raster chunks are untouched.
//!
//! The bounded MessagePack reader retains source byte ranges for in-place edits.
use crate::crow::{payload, MAX_BYTES};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::ops::Range;

/// Each pair identifies a separate file the user must supply. A name stored in
/// a document never conveys authority to open a path on the host.
pub fn linked_assets(bytes: &[u8]) -> Result<std::collections::BTreeSet<(String, String)>, String> {
    use serde_json::Value;
    let project = crate::checked::read(payload(bytes)?)?;
    let mut links = std::collections::BTreeSet::new();
    let mut pending: Vec<&Value> = Vec::new();
    fn list(v: &Value) -> Result<&[Value], String> {
        match v {
            Value::Null => Ok(&[]),
            Value::Array(items) if items.iter().all(Value::is_object) => Ok(items),
            _ => Err("Malformed linked asset container".into()),
        }
    }
    fn slots<'a>(v: &'a Value, pending: &mut Vec<&'a Value>) -> Result<(), String> {
        if !v.is_null() {
            for content in v
                .as_object()
                .ok_or("Malformed linked source slots")?
                .values()
            {
                pending.extend(list(content)?);
            }
        }
        Ok(())
    }
    for board in list(&project.document["artboards"])? {
        pending.extend(list(&board["layers"])?);
        slots(&board["animation"]["cels"], &mut pending)?;
    }
    for symbol in list(&project.document["symbols"])? {
        pending.extend(list(&symbol["layers"])?);
    }
    while let Some(layer) = pending.pop() {
        pending.extend(list(&layer["children"])?);
        pending.extend(list(&layer["slotDefaultContent"])?);
        slots(&layer["slotContent"], &mut pending)?;
        match &layer["mask"] {
            Value::Object(_) => pending.push(&layer["mask"]),
            Value::Null => {}
            _ => return Err("Malformed linked source mask".into()),
        }
        if layer["type"] != "smart-object" || layer["sourceType"] != "linked" {
            continue;
        }
        let name = layer["linkedPath"]
            .as_str()
            .ok_or("Missing linked asset name")?;
        let digest = layer["linkedHash"]
            .as_str()
            .ok_or("Missing linked asset SHA-256")?;
        check_link(name, digest)?;
        links.insert((name.to_owned(), digest.to_owned()));
    }
    Ok(links)
}

pub(super) fn check_link(name: &str, digest: &str) -> Result<(), String> {
    if matches!(name, "" | "." | "..")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err("Expected a linked asset basename".into());
    }
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err("Invalid linked asset SHA-256".into());
    }
    Ok(())
}

const MALFORMED: &str = "Malformed project data";
const COMPLEX: &str = "Project data is nested too deeply or has too many values";
const NOT_FOUND: &str = "No smart object with that ID";
const AMBIGUOUS: &str = "The board or layer ID is missing or not unique in this document";
const LOCKED: &str = "The smart object or an enclosing group is locked";
const TIMELINE: &str = "Animation cels keep separate copies of this board's layers";
const UNSAFE: &str = "Board and layer names must not contain control characters";
const LINKED: &str = "Linked smart objects follow their source file";
const UNSUPPORTED: &str = "Only embedded PNG sources stored as RGBA pixels can be replaced";
const DIMENSIONS: &str = "The smart object's source and cached sizes differ or are invalid";
const COLOR: &str = "Replacing smart object pixels requires an sRGB document";
const PNG_COLOR: &str = "Use a static, 8-bit sRGB PNG without a profile or orientation metadata";
const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 500_000;
const MAX_STEPS: usize = 32;
const MAX_HISTORY: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct SmartObjectInfo {
    pub board_id: String,
    pub board_name: String,
    pub layer_id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

/// Smart objects that `SmartPng::open` accepts, by board, then bottom to top, depth first.
pub fn list_smart_objects(bytes: &[u8]) -> Result<Vec<SmartObjectInfo>, String> {
    let root = parse(payload(bytes)?)?;
    Ok(scan(&root, false)?
        .into_iter()
        .filter(|f| f.refusal.is_none())
        .map(|f| f.info)
        .collect())
}

/// Eligible linked images use cached pixels until the user supplies a new file.
pub fn list_linked_pngs(bytes: &[u8]) -> Result<Vec<(SmartObjectInfo, String)>, String> {
    let root = parse(payload(bytes)?)?;
    scan(&root, true)?
        .into_iter()
        .filter(|hit| hit.refusal.is_none())
        .map(|hit| {
            let name = hit
                .layer
                .get("linkedPath")
                .and_then(Node::str)
                .ok_or(MALFORMED)?;
            Ok((hit.info, name.to_owned()))
        })
        .collect()
}

fn linked_source<'a>(root: &'a Node<'a>, layer_id: &str) -> Result<Found<'a>, String> {
    let hit = scan(root, true)?
        .into_iter()
        .find(|hit| hit.info.layer_id == layer_id)
        .ok_or(NOT_FOUND)?;
    if let Some(reason) = hit.refusal {
        return Err(reason.into());
    }
    Ok(hit)
}

/// Preview the project's straight RGBA cache without opening the linked file.
pub fn linked_png_rgba(bytes: &[u8], layer_id: &str) -> Result<Vec<u8>, String> {
    let root = parse(payload(bytes)?)?;
    let hit = linked_source(&root, layer_id)?;
    let text = hit.data.and_then(Node::str).ok_or(MALFORMED)?;
    STANDARD.decode(text).map_err(|_| MALFORMED.into())
}

/// Refresh one cache from a user-selected file. The digest covers the PNG file;
/// the base64 cache covers the decoded straight RGBA. Neither includes a grant.
pub fn refresh_linked_png(
    bytes: &[u8],
    layer_id: &str,
    name: &str,
    png: &[u8],
) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};
    let root = parse(payload(bytes)?)?;
    let hit = linked_source(&root, layer_id)?;
    if hit.layer.get("linkedPath").and_then(Node::str) != Some(name) {
        return Err("Select the named PNG source".into());
    }
    let rgba = STANDARD.encode(decode_png(png, hit.info.width, hit.info.height)?);
    let hash = format!("{:x}", Sha256::digest(png));
    let mut copy = bytes.to_vec();
    let data = hit.data.ok_or(MALFORMED)?;
    let digest = hit.layer.get("linkedHash").ok_or(MALFORMED)?;
    for (field, replacement) in [(data, &rgba), (digest, &hash)] {
        if field.str().ok_or(MALFORMED)?.len() != replacement.len() {
            return Err(MALFORMED.into());
        }
        let end = 16 + field.span.end;
        copy[end - replacement.len()..end].copy_from_slice(replacement.as_bytes());
    }
    let after = parse(payload(&copy)?)?;
    let check = scan(&after, true)?
        .into_iter()
        .find(|entry| entry.info.layer_id == layer_id)
        .ok_or(NOT_FOUND)?;
    if check.refusal.is_some()
        || check.info != hit.info
        || check.data.and_then(Node::str) != Some(&rgba)
        || check.layer.get("linkedHash").and_then(Node::str) != Some(&hash)
    {
        return Err("Refreshed image failed readback".into());
    }
    Ok(copy)
}

pub struct SmartPng {
    source: Vec<u8>,
    layers: Vec<PngSource>,
    selected: usize,
    keep: usize,
}

struct PngSource {
    data: Range<usize>,
    layer_id: String,
    width: u32,
    height: u32,
    current: String,
    undo: VecDeque<String>,
    redo: Vec<String>,
}

impl SmartPng {
    pub fn open(bytes: &[u8], layer_id: &str) -> Result<Self, String> {
        let root = parse(payload(bytes)?)?;
        let hits = scan(&root, false)?;
        let mut matching = hits.iter().filter(|hit| hit.info.layer_id == layer_id);
        let found = matching.next().ok_or(NOT_FOUND)?;
        if matching.next().is_some() {
            return Err(AMBIGUOUS.into());
        }
        if let Some(reason) = found.refusal {
            return Err(reason.into());
        }
        let mut layers = Vec::new();
        let mut total = 0;
        for hit in hits.into_iter().filter(|hit| hit.refusal.is_none()) {
            let node = hit.data.ok_or(MALFORMED)?;
            let text = node.str().ok_or(MALFORMED)?;
            let end = 16 + node.span.end;
            total += text.len();
            layers.push(PngSource {
                data: end - text.len()..end,
                layer_id: hit.info.layer_id,
                width: hit.info.width,
                height: hit.info.height,
                current: text.to_owned(),
                undo: VecDeque::new(),
                redo: Vec::new(),
            });
        }
        let selected = layers
            .iter()
            .position(|s| s.layer_id == layer_id)
            .ok_or(NOT_FOUND)?;
        // All valid base64 spans are disjoint and nonempty. A full round of
        // replacements on every layer therefore occupies exactly total bytes.
        Ok(Self {
            source: bytes.to_vec(),
            layers,
            selected,
            keep: (MAX_HISTORY / total).min(MAX_STEPS),
        })
    }

    /// Indices follow list_smart_objects, including when two names are identical.
    pub fn select(&mut self, index: usize) -> Result<(), String> {
        if index >= self.layers.len() {
            return Err("Choose a listed smart object".into());
        }
        self.selected = index;
        Ok(())
    }

    pub fn size(&self) -> (u32, u32) {
        let layer = &self.layers[self.selected];
        (layer.width, layer.height)
    }

    /// Unpremultiplied RGBA, top left origin, no row padding.
    pub fn rgba(&self) -> Result<Vec<u8>, String> {
        STANDARD
            .decode(&self.layers[self.selected].current)
            .map_err(|_| MALFORMED.into())
    }

    /// A refusal or identical pixels leave both branches intact.
    pub fn replace_png(&mut self, png: &[u8]) -> Result<bool, String> {
        let layer = &mut self.layers[self.selected];
        let encoded = STANDARD.encode(decode_png(png, layer.width, layer.height)?);
        if encoded.len() != layer.current.len() {
            return Err(MALFORMED.into());
        }
        if encoded == layer.current {
            return Ok(false);
        }
        layer.redo.clear();
        layer
            .undo
            .push_back(std::mem::replace(&mut layer.current, encoded));
        if layer.undo.len() > self.keep {
            layer.undo.pop_front();
        }
        Ok(true)
    }

    pub fn undo_len(&self) -> usize {
        self.layers[self.selected].undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.layers[self.selected].redo.len()
    }

    pub fn can_undo(&self) -> bool {
        self.undo_len() != 0
    }

    pub fn can_redo(&self) -> bool {
        self.redo_len() != 0
    }

    pub fn undo(&mut self) -> bool {
        let layer = &mut self.layers[self.selected];
        let Some(previous) = layer.undo.pop_back() else {
            return false;
        };
        layer
            .redo
            .push(std::mem::replace(&mut layer.current, previous));
        true
    }

    pub fn redo(&mut self) -> bool {
        let layer = &mut self.layers[self.selected];
        let Some(next) = layer.redo.pop() else {
            return false;
        };
        layer
            .undo
            .push_back(std::mem::replace(&mut layer.current, next));
        true
    }

    pub fn is_modified(&self) -> bool {
        self.layers
            .iter()
            .any(|s| s.current.as_bytes() != &self.source[s.data.clone()])
    }

    /// Save all replacements together without rewriting unrelated bytes.
    pub fn export(&self) -> Result<Vec<u8>, String> {
        let mut out = self.source.clone();
        if !self.is_modified() {
            return Ok(out);
        }
        for layer in &self.layers {
            out[layer.data.clone()].copy_from_slice(layer.current.as_bytes());
        }
        let reopened = Self::open(&out, &self.layers[self.selected].layer_id)
            .map_err(|e| format!("Readback failed: {e}"))?;
        if reopened.layers.len() != self.layers.len()
            || reopened.layers.iter().zip(&self.layers).any(|(a, b)| {
                a.layer_id != b.layer_id || a.data != b.data || a.current != b.current
            })
        {
            return Err("Readback differs from the requested edit".into());
        }
        Ok(out)
    }
}

fn decode_png(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Use a PNG up to 16 MiB".into());
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Not a PNG file".into());
    }
    // The decoder silently skips malformed iCCP and late color tags. Reject those
    // chunks by presence, as `Drawing::paste_png` does.
    let mut has_color_data = false;
    let mut chunks = &bytes[8..];
    while let Some(header) = chunks.get(..8) {
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        match &header[4..] {
            b"iCCP" | b"cICP" | b"eXIf" => return Err(PNG_COLOR.into()),
            b"gAMA" | b"cHRM" => has_color_data = true,
            b"IEND" => break,
            _ => {}
        }
        chunks = chunks
            .get(12..)
            .and_then(|data| data.get(size..))
            .ok_or("Truncated PNG chunk")?;
    }
    let invalid = |e: png::DecodingError| format!("Invalid PNG: {e}");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits { bytes: MAX_BYTES });
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(invalid)?;
    let info = reader.info();
    if (info.width, info.height) != (width, height) {
        return Err(format!(
            "The PNG must be {width}×{height} pixels to match the smart object"
        ));
    }
    if info.bit_depth == png::BitDepth::Sixteen
        || info.animation_control.is_some()
        || (info.srgb.is_none() && has_color_data)
    {
        return Err(PNG_COLOR.into());
    }
    let size = reader
        .output_buffer_size()
        .ok_or("Invalid PNG dimensions")?;
    let mut data = vec![0; size];
    let frame = reader.next_frame(&mut data).map_err(invalid)?;
    reader.finish().map_err(invalid)?;
    let bpp = frame.color_type.samples();
    let (width, height) = (width as usize, height as usize);
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in data.chunks_exact(frame.line_size).take(height) {
        for input in row.chunks_exact(bpp).take(width) {
            rgba.extend_from_slice(&match *input {
                [gray] => [gray, gray, gray, 255],
                [gray, a] => [gray, gray, gray, a],
                [r, g, b] => [r, g, b, 255],
                [r, g, b, a] => [r, g, b, a],
                _ => return Err("Unsupported PNG channels".into()),
            });
        }
    }
    if rgba.len() != width * height * 4 {
        return Err("Incomplete PNG pixels".into());
    }
    Ok(rgba)
}

struct Found<'a> {
    info: SmartObjectInfo,
    layer: &'a Node<'a>,
    data: Option<&'a Node<'a>>,
    refusal: Option<&'static str>,
}

fn scan<'a>(root: &'a Node<'a>, linked: bool) -> Result<Vec<Found<'a>>, String> {
    if !matches!(root.kind, Kind::Map(_)) {
        return Err(MALFORMED.into());
    }
    let mut ids = HashMap::new();
    count_ids(root, &mut ids);
    let metadata = root
        .get("metadata")
        .filter(|v| matches!(v.kind, Kind::Map(_)))
        .ok_or(MALFORMED)?;
    // Web placement converts sources into the working profile; native cannot.
    let srgb = matches!(
        metadata.get("colorspace").map(|n| &n.kind),
        None | Some(Kind::Nil) | Some(Kind::Str("srgb"))
    ) && absent(metadata.get("iccProfile"));
    let mut scan = Scan {
        linked,
        ids,
        found: Vec::new(),
        board_id: "",
        board_name: "",
        remaining_names: MAX_BYTES,
    };
    let boards = root.get("artboards").and_then(Node::items);
    for board in boards.ok_or(MALFORMED)? {
        scan.board_id = board.get("id").and_then(Node::str).unwrap_or_default();
        scan.board_name = board
            .get("name")
            .and_then(Node::str)
            .filter(|name| !name.is_empty())
            .unwrap_or(scan.board_id);
        if !matches!(
            board.get("animation").map(|a| &a.kind),
            None | Some(Kind::Nil | Kind::Map(_))
        ) {
            return Err(MALFORMED.into());
        }
        let refusal = if !srgb {
            Some(COLOR)
        } else if !absent(board.get("animation").and_then(|a| a.get("cels"))) {
            Some(TIMELINE)
        } else if !unique(&scan.ids, board.get("id")) {
            Some(AMBIGUOUS)
        } else if scan.board_name.chars().any(char::is_control) {
            Some(UNSAFE)
        } else {
            None
        };
        scan.layers(board.get("layers"), refusal)?;
    }
    Ok(scan.found)
}

struct Scan<'a> {
    linked: bool,
    ids: HashMap<&'a str, usize>,
    found: Vec<Found<'a>>,
    board_id: &'a str,
    board_name: &'a str,
    remaining_names: usize,
}

impl<'a> Scan<'a> {
    fn layers(
        &mut self,
        layers: Option<&'a Node<'a>>,
        inherited: Option<&'static str>,
    ) -> Result<(), String> {
        for layer in layers.and_then(Node::items).ok_or(MALFORMED)? {
            // A missing or non-boolean lock is treated as locked.
            let unlocked = matches!(
                layer.get("locked").map(|n| &n.kind),
                Some(Kind::Bool(false))
            );
            let refusal = inherited.or((!unlocked).then_some(LOCKED));
            match layer.get("type").and_then(Node::str) {
                Some("group") => self.layers(layer.get("children"), refusal)?,
                Some("smart-object") => self.smart(layer, refusal)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn smart(
        &mut self,
        layer: &'a Node<'a>,
        inherited: Option<&'static str>,
    ) -> Result<(), String> {
        let text = |key: &str| layer.get(key).and_then(Node::str);
        let source = layer.get("embeddedData");
        let field = |key: &str| source.and_then(|s| s.get(key));
        let data = field("data").filter(|d| d.str().is_some());
        let size = |node: Option<&Node>| node.and_then(Node::size);
        let width = size(field("originalWidth"));
        let height = size(field("originalHeight"));
        let cached = (
            size(layer.get("cachedWidth")),
            size(layer.get("cachedHeight")),
        );
        let name = text("name").unwrap_or_default();
        let refusal = inherited.or_else(|| {
            if !unique(&self.ids, layer.get("id")) {
                Some(AMBIGUOUS)
            } else if name.chars().any(char::is_control) {
                Some(UNSAFE)
            } else if self.linked
                && (text("sourceType") != Some("linked")
                    || text("linkedPath")
                        .zip(text("linkedHash"))
                        .is_none_or(|(name, hash)| check_link(name, hash).is_err()))
            {
                Some("Select a linked image with a valid source name and SHA-256")
            } else if !self.linked
                && (text("sourceType") == Some("linked")
                    || !absent(layer.get("linkedPath"))
                    || !absent(layer.get("linkedHash")))
            {
                Some(LINKED)
            } else if (!self.linked && text("sourceType") != Some("embedded"))
                || field("format").and_then(Node::str) != Some("png")
                || !absent(field("project"))
                || data.is_none()
            {
                Some(UNSUPPORTED)
            } else if width.is_none() || height.is_none() || (width, height) != cached {
                Some(DIMENSIONS)
            } else if !data
                .and_then(Node::str)
                .zip(width.zip(height))
                .is_some_and(|(data, (w, h))| rgba_source(data, w, h))
            {
                Some(UNSUPPORTED)
            } else {
                None
            }
        });
        // Each result owns a copy of the board labels, even for refused layers.
        self.remaining_names = self
            .remaining_names
            .checked_sub(self.board_id.len() + self.board_name.len())
            .ok_or(COMPLEX)?;
        self.found.push(Found {
            layer,
            info: SmartObjectInfo {
                board_id: self.board_id.to_owned(),
                board_name: self.board_name.to_owned(),
                layer_id: text("id").unwrap_or_default().to_owned(),
                name: name.to_owned(),
                width: width.unwrap_or_default(),
                height: height.unwrap_or_default(),
            },
            data,
            refusal,
        });
        Ok(())
    }
}

// Canonical padded base64 of exactly width × height RGBA pixels, as the web writes it.
fn rgba_source(data: &str, width: u32, height: u32) -> bool {
    let pixels = u64::from(width) * u64::from(height);
    if pixels > (MAX_BYTES / 4) as u64 {
        return false;
    }
    let bytes = pixels * 4;
    data.len() as u64 == bytes.div_ceil(3) * 4
        && STANDARD
            .decode(data)
            .is_ok_and(|rgba| rgba.len() as u64 == bytes)
}

fn absent(node: Option<&Node>) -> bool {
    matches!(node.map(|n| &n.kind), None | Some(Kind::Nil))
}

fn unique(ids: &HashMap<&str, usize>, id: Option<&Node>) -> bool {
    id.and_then(Node::str).is_some_and(|id| {
        !id.is_empty() && !id.chars().any(char::is_control) && ids.get(id) == Some(&1)
    })
}

// Cel copies, masks, symbols and other boards all count, wherever they nest.
fn count_ids<'a>(node: &'a Node<'a>, ids: &mut HashMap<&'a str, usize>) {
    match &node.kind {
        Kind::Array(items) => items.iter().for_each(|n| count_ids(n, ids)),
        Kind::Map(entries) => {
            for (key, value) in entries {
                if let ("id", Kind::Str(id)) = (*key, &value.kind) {
                    *ids.entry(id).or_default() += 1;
                }
                count_ids(value, ids);
            }
        }
        _ => {}
    }
}

// A borrowed MessagePack tree. Strings and binary data are not copied.
struct Node<'a> {
    // Relative to the payload after the 16-byte header.
    span: Range<usize>,
    kind: Kind<'a>,
}

enum Kind<'a> {
    Nil,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(&'a str),
    Bin,
    Array(Vec<Node<'a>>),
    Map(Vec<(&'a str, Node<'a>)>),
}

impl<'a> Node<'a> {
    fn get(&self, key: &str) -> Option<&Node<'a>> {
        match &self.kind {
            Kind::Map(entries) => entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn str(&self) -> Option<&'a str> {
        match self.kind {
            Kind::Str(s) => Some(s),
            _ => None,
        }
    }

    fn items(&self) -> Option<&[Node<'a>]> {
        match &self.kind {
            Kind::Array(items) => Some(items),
            _ => None,
        }
    }

    // A positive integral JS number. msgpackr may write either marker.
    fn size(&self) -> Option<u32> {
        match self.kind {
            Kind::Int(v) => u32::try_from(v).ok(),
            Kind::Float(v) if v.fract() == 0. && (0.0..=f64::from(u32::MAX)).contains(&v) => {
                Some(v as u32)
            }
            _ => None,
        }
        .filter(|&v| v > 0)
    }
}

fn parse(payload: &[u8]) -> Result<Node<'_>, String> {
    let mut reader = Reader {
        bytes: payload,
        at: 0,
        nodes: MAX_NODES,
    };
    let root = reader.value(0)?;
    if reader.at != payload.len() {
        return Err("Extra data after project".into());
    }
    Ok(root)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    nodes: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: u64) -> Result<&'a [u8], String> {
        let bytes = self.bytes;
        let rest = &bytes[self.at..];
        let len = usize::try_from(len)
            .ok()
            .filter(|&len| len <= rest.len())
            .ok_or(MALFORMED)?;
        self.at += len;
        Ok(&rest[..len])
    }

    fn uint(&mut self, len: u64) -> Result<u64, String> {
        Ok(self
            .take(len)?
            .iter()
            .fold(0, |v, &b| v << 8 | u64::from(b)))
    }

    // Declared lengths are never preallocated; every value consumes input and budget.
    fn value(&mut self, depth: usize) -> Result<Node<'a>, String> {
        self.nodes = self
            .nodes
            .checked_sub(1)
            .filter(|_| depth <= MAX_DEPTH)
            .ok_or(COMPLEX)?;
        let start = self.at;
        let marker = self.take(1)?[0];
        let kind = match marker {
            0x00..=0x7f => Kind::Int(marker.into()),
            0xe0..=0xff => Kind::Int((marker as i8).into()),
            0x80..=0x8f => self.map(u64::from(marker & 0x0f), depth)?,
            0x90..=0x9f => self.array(u64::from(marker & 0x0f), depth)?,
            0xa0..=0xbf => self.string(u64::from(marker & 0x1f))?,
            0xc0 => Kind::Nil,
            0xc2 => Kind::Bool(false),
            0xc3 => Kind::Bool(true),
            0xc4..=0xc6 => {
                let len = self.uint(1 << (marker - 0xc4))?;
                self.take(len)?;
                Kind::Bin
            }
            0xca => Kind::Float(f32::from_bits(self.uint(4)? as u32).into()),
            0xcb => Kind::Float(f64::from_bits(self.uint(8)?)),
            0xcc..=0xcf => Kind::Int(self.uint(1 << (marker - 0xcc))?.into()),
            0xd0..=0xd3 => {
                let bytes = 1u64 << (marker - 0xd0);
                let shift = 64 - 8 * bytes;
                Kind::Int((((self.uint(bytes)? << shift) as i64) >> shift).into())
            }
            0xd9..=0xdb => {
                let len = self.uint(1 << (marker - 0xd9))?;
                self.string(len)?
            }
            0xdc | 0xdd => {
                let len = self.uint(2 << (marker - 0xdc))?;
                self.array(len, depth)?
            }
            0xde | 0xdf => {
                let len = self.uint(2 << (marker - 0xde))?;
                self.map(len, depth)?
            }
            _ => return Err("Unsupported MessagePack type in project data".into()),
        };
        if matches!(kind, Kind::Float(v) if !v.is_finite()) {
            return Err("Non-finite project number".into());
        }
        Ok(Node {
            span: start..self.at,
            kind,
        })
    }

    fn string(&mut self, len: u64) -> Result<Kind<'a>, String> {
        let text = std::str::from_utf8(self.take(len)?).map_err(|_| MALFORMED)?;
        Ok(Kind::Str(text))
    }

    fn array(&mut self, len: u64, depth: usize) -> Result<Kind<'a>, String> {
        let mut items = Vec::new();
        for _ in 0..len {
            items.push(self.value(depth + 1)?);
        }
        Ok(Kind::Array(items))
    }

    fn map(&mut self, len: u64, depth: usize) -> Result<Kind<'a>, String> {
        let mut entries = Vec::new();
        let mut keys = HashSet::new();
        for _ in 0..len {
            let key = self
                .value(depth + 1)?
                .str()
                .ok_or("Project field names must be strings")?;
            if !keys.insert(key) {
                return Err("Duplicate project field".into());
            }
            entries.push((key, self.value(depth + 1)?));
        }
        Ok(Kind::Map(entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked::{self, Chunk, Project};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    const FIXTURE: &[u8] = include_bytes!("../../fixtures/lettering.crow");
    const CHUNK: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const OLD: [u8; 8] = [10, 20, 30, 255, 40, 50, 60, 128];
    const NEW: [u8; 8] = [200, 100, 0, 255, 0, 0, 0, 0];

    fn file(document: Value) -> Vec<u8> {
        let chunk = Chunk {
            width: 2,
            height: 1,
            data: &CHUNK,
        };
        let chunks = BTreeMap::from([("chunk", chunk)]);
        crate::crow::write(&Project { document, chunks }).unwrap()
    }

    fn raw(payload: &[u8]) -> Vec<u8> {
        let mut bytes = crate::crow::HEADER.to_vec();
        bytes.extend((payload.len() as u32).to_le_bytes());
        bytes.extend(payload);
        bytes
    }

    fn encode(width: u32, height: u32, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(depth);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        out
    }

    fn rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        encode(width, height, png::BitDepth::Eight, rgba)
    }

    fn with_chunk(mut bytes: Vec<u8>, at: usize, tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
        chunk.extend(tag);
        chunk.extend(data);
        chunk.extend(crc32fast::hash(&chunk[4..]).to_be_bytes());
        bytes.splice(at..at, chunk);
        bytes
    }

    // A warped, filtered smart object inside an unlocked group beside a locked raster.
    // Unknown fields sit at the root.
    fn base() -> Value {
        json!({"id":"doc","metadata":{"title":"Smart","colorspace":"srgb"},
            "future":{"keep":[1,2.5,"x"]},
            "artboards":[{"id":"board","name":"Page","width":2,"height":1,"layers":[
                {"id":"panel","type":"group","name":"Panel","locked":false,"children":[
                    {"id":"so","type":"smart-object","name":"Photo","visible":true,
                        "locked":false,"opacity":0.5,"blendMode":"normal",
                        "transform":{"x":1.5,"y":0,"scaleX":1,"scaleY":1,"rotation":0},
                        "effects":[],"sourceType":"embedded",
                        "embeddedData":{"format":"png","data":STANDARD.encode(OLD),
                            "originalWidth":2,"originalHeight":1},
                        "cachedWidth":2,"cachedHeight":1,
                        "sourceWarp":{"grid":[[{"x":0,"y":0},{"x":2,"y":0}],
                            [{"x":0,"y":1},{"x":2.5,"y":1}]]},
                        "smartFilters":[{"id":"f","type":"blur","enabled":true}]}]},
                {"id":"paint","type":"raster","locked":true,"imageChunkId":"chunk",
                    "width":2,"height":1}]}]})
    }

    fn group(d: &mut Value) -> &mut Value {
        &mut d["artboards"][0]["layers"][0]
    }

    fn so(d: &mut Value) -> &mut Value {
        &mut group(d)["children"][0]
    }

    fn changed(a: &[u8], b: &[u8]) -> Vec<usize> {
        assert_eq!(a.len(), b.len());
        (0..a.len()).filter(|&i| a[i] != b[i]).collect()
    }

    #[test]
    fn replacement_splices_only_the_source_string_with_history() {
        let bytes = file(base());
        let info = SmartObjectInfo {
            board_id: "board".into(),
            board_name: "Page".into(),
            layer_id: "so".into(),
            name: "Photo".into(),
            width: 2,
            height: 1,
        };
        assert_eq!(list_smart_objects(&bytes).unwrap(), [info]);
        let mut s = SmartPng::open(&bytes, "so").unwrap();
        assert_eq!((s.size(), s.rgba().unwrap()), ((2, 1), OLD.to_vec()));
        assert_eq!(s.export().unwrap(), bytes);
        assert!(!s.replace_png(&rgba_png(2, 1, &OLD)).unwrap());
        assert!(!s.can_undo() && !s.is_modified());
        assert!(s.replace_png(&rgba_png(2, 1, &NEW)).unwrap());
        assert!(!s.replace_png(&rgba_png(2, 1, &NEW)).unwrap());
        assert!(s.can_undo() && !s.can_redo() && s.is_modified());

        let out = s.export().unwrap();
        let diff = changed(&bytes, &out);
        assert!(!diff.is_empty() && diff.iter().all(|i| s.layers[s.selected].data.contains(i)));
        let project = checked::read(&out[16..]).unwrap();
        let mut expected = base();
        so(&mut expected)["embeddedData"]["data"] = STANDARD.encode(NEW).into();
        assert_eq!(project.document, expected);
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["chunk"].data, &CHUNK[..]);
        let reopened = SmartPng::open(&out, "so").unwrap();
        assert_eq!(reopened.rgba().unwrap(), NEW);
        assert_eq!(reopened.export().unwrap(), out);

        assert!(s.undo() && !s.undo() && !s.is_modified());
        assert_eq!(s.export().unwrap(), bytes);
        assert!(s.redo() && !s.redo());
        assert_eq!(s.export().unwrap(), out);
        // A new replacement drops the redo branch.
        assert!(s.undo() && s.replace_png(&rgba_png(2, 1, &[9; 8])).unwrap());
        assert!(!s.can_redo() && !s.redo());
        assert!(s.undo() && !s.is_modified());
    }

    #[test]
    fn objects_with_the_same_name_have_independent_undo_and_redo() {
        let mut doc = base();
        let mut second = so(&mut doc).clone();
        second["id"] = "another".into();
        second["smartFilters"] = json!([]);
        doc["artboards"][0]["layers"]
            .as_array_mut()
            .unwrap()
            .push(second);
        let original = file(doc.clone());
        let mut session = SmartPng::open(&original, "another").unwrap();
        let a = rgba_png(2, 1, &NEW);
        let b = rgba_png(2, 1, &[41; 8]);
        assert!(session.replace_png(&b).unwrap());
        let only_second = session.export().unwrap();
        session.select(0).unwrap();
        assert!(!session.can_undo() && session.is_modified());
        assert!(session.replace_png(&a).unwrap());
        let both = session.export().unwrap();
        so(&mut doc)["embeddedData"]["data"] = STANDARD.encode(NEW).into();
        doc["artboards"][0]["layers"][2]["embeddedData"]["data"] = STANDARD.encode([41; 8]).into();
        assert_eq!(both, file(doc));
        assert!(session.undo());
        assert_eq!(session.export().unwrap(), only_second);
        session.select(1).unwrap();
        assert!(session.undo());
        assert_eq!(session.export().unwrap(), original);
        assert!(!session.is_modified());
        assert!(session.select(2).is_err());
        assert!(session.replace_png(&a).unwrap());
        assert!(!session.can_redo());
        session.select(0).unwrap();
        assert!(session.replace_png(b"bad png").is_err());
        assert!(session.redo());
        let mut reopened = SmartPng::open(&session.export().unwrap(), "so").unwrap();
        for i in 0..2 {
            reopened.select(i).unwrap();
            assert_eq!(reopened.rgba().unwrap(), NEW);
            assert!(!reopened.can_undo() && !reopened.can_redo());
        }
    }

    #[test]
    fn malformed_metadata_and_amplified_board_labels_are_refused() {
        let mut doc = base();
        doc["metadata"] = Value::Null;
        assert!(list_smart_objects(&file(doc)).is_err());
        let mut doc = base();
        doc["artboards"][0]["animation"] = json!("malformed");
        assert!(list_smart_objects(&file(doc)).is_err());
        let mut doc = base();
        let item = so(&mut doc).clone();
        doc["artboards"][0]["name"] = "x".repeat(65536).into();
        doc["artboards"][0]["layers"] = Value::Array(vec![item; 257]);
        assert_eq!(list_smart_objects(&file(doc)).unwrap_err(), COMPLEX);
    }

    #[test]
    fn oversized_dimensions_do_not_wrap_into_an_empty_source() {
        let mut doc = base();
        let layer = so(&mut doc);
        for (cached, original) in [
            ("cachedWidth", "originalWidth"),
            ("cachedHeight", "originalHeight"),
        ] {
            layer[cached] = json!(1_u32 << 31);
            layer["embeddedData"][original] = json!(1_u32 << 31);
        }
        layer["embeddedData"]["data"] = "".into();
        let bytes = file(doc);
        assert!(list_smart_objects(&bytes).unwrap().is_empty());
        assert!(SmartPng::open(&bytes, "so").is_err());
    }

    #[test]
    fn history_is_bounded() {
        let bytes = file(base());
        let mut s = SmartPng::open(&bytes, "so").unwrap();
        for i in 0..MAX_STEPS + 3 {
            assert!(s.replace_png(&rgba_png(2, 1, &[i as u8; 8])).unwrap());
        }
        let mut undone = 0;
        while s.undo() {
            undone += 1;
        }
        assert_eq!(undone, MAX_STEPS);
        // The oldest edits were dropped, so the original is no longer reachable.
        assert_eq!(s.rgba().unwrap(), [2; 8]);
        assert!(s.is_modified());
        let mut redone = 0;
        while s.redo() {
            redone += 1;
        }
        assert_eq!(redone, MAX_STEPS);
        assert_eq!(s.rgba().unwrap(), [MAX_STEPS as u8 + 2; 8]);
    }

    #[test]
    fn checked_reader_bounds_pixel_strings_separately_from_other_fields() {
        let mut doc = base();
        doc["future"]["data"] = "x".repeat(129).into();
        let bytes = file(doc);
        assert!(checked::read(&bytes[16..]).is_err());

        let mut doc = base();
        so(&mut doc)["embeddedData"]["data"] = "A".repeat(MAX_BYTES + 1).into();
        let mut bytes = crate::crow::HEADER.to_vec();
        bytes.extend([0; 4]);
        rmp_serde::encode::write_named(&mut bytes, &doc).unwrap();
        let size = (bytes.len() - 16) as u32;
        bytes[12..16].copy_from_slice(&size.to_le_bytes());
        assert!(checked::read(&bytes[16..]).is_err());
        assert!(SmartPng::open(&bytes, "so").is_err());
    }

    #[test]
    fn large_embedded_sources_are_checked_and_replaced_in_place() {
        let (side, len) = (64u32, 64 * 64 * 4);
        let old: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
        let new: Vec<u8> = (0..len).map(|i| (i / 3) as u8).collect();
        let mut doc = base();
        so(&mut doc)["embeddedData"] = json!({"format":"png","data":STANDARD.encode(&old),
            "originalWidth":side,"originalHeight":side});
        so(&mut doc)["cachedWidth"] = side.into();
        so(&mut doc)["cachedHeight"] = side.into();
        let bytes = file(doc.clone());
        assert_eq!(checked::read(&bytes[16..]).unwrap().document, doc);
        assert_eq!(list_smart_objects(&bytes).unwrap()[0].width, side);

        let mut s = SmartPng::open(&bytes, "so").unwrap();
        assert_eq!(s.rgba().unwrap(), old);
        assert!(s.replace_png(&rgba_png(side, side, &new)).unwrap());
        let out = s.export().unwrap();
        let diff = changed(&bytes, &out);
        assert!(diff.iter().all(|i| s.layers[s.selected].data.contains(i)));
        assert_eq!(s.layers[s.selected].data.len(), STANDARD.encode(&new).len());
        assert_eq!(SmartPng::open(&out, "so").unwrap().rgba().unwrap(), new);
        assert!(s.undo());
        assert_eq!(s.export().unwrap(), bytes);
    }

    #[test]
    fn gray_and_palette_pngs_expand_to_rgba() {
        let bytes = file(base());
        for (color, data) in [
            (png::ColorType::Indexed, vec![0, 1]),
            (png::ColorType::GrayscaleAlpha, vec![6, 75, 92, 255]),
        ] {
            let mut encoded = Vec::new();
            let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
            encoder.set_color(color);
            if color == png::ColorType::Indexed {
                encoder.set_palette([6, 6, 6, 92, 92, 92].as_slice());
                encoder.set_trns([75, 255].as_slice());
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&data).unwrap();
            writer.finish().unwrap();
            let mut s = SmartPng::open(&bytes, "so").unwrap();
            assert!(s.replace_png(&encoded).unwrap());
            assert_eq!(s.rgba().unwrap(), [6, 6, 6, 75, 92, 92, 92, 255]);
        }
    }

    #[test]
    fn invalid_pngs_are_refused_without_changing_state_or_history() {
        let bytes = file(base());
        let mut s = SmartPng::open(&bytes, "so").unwrap();
        assert!(s.replace_png(&rgba_png(2, 1, &NEW)).unwrap() && s.undo());
        let good = rgba_png(2, 1, &NEW);
        let mut overlong = good.clone();
        overlong[33..37].copy_from_slice(&u32::MAX.to_be_bytes());
        let mut corrupt = good.clone();
        let at = corrupt.len() - 20;
        corrupt[at] ^= 0xff;
        let cases = [
            Vec::new(),
            b"GIF89a not a png".to_vec(),
            good[..good.len() - 20].to_vec(),
            overlong,
            corrupt,
            rgba_png(1, 1, &NEW[..4]),
            rgba_png(1, 2, &NEW),
            rgba_png(2, 2, &[0; 16]),
            encode(2, 1, png::BitDepth::Sixteen, &[0; 16]),
            with_chunk(good.clone(), 33, b"iCCP", b"broken"),
            with_chunk(good.clone(), 33, b"cICP", &[12, 13, 0, 1]),
            with_chunk(good.clone(), 33, b"gAMA", &[0, 0, 0xb1, 0x8f]),
            with_chunk(good.clone(), good.len() - 12, b"eXIf", b"II"),
        ];
        for (i, bad) in cases.iter().enumerate() {
            assert!(s.replace_png(bad).is_err(), "case {i}");
            assert!(
                !s.is_modified() && !s.can_undo() && s.can_redo(),
                "case {i}"
            );
            assert_eq!(s.rgba().unwrap(), OLD);
            assert_eq!(s.export().unwrap(), bytes);
        }
        assert!(s.redo());
        assert_eq!(s.rgba().unwrap(), NEW);
    }

    #[test]
    fn explicit_refresh_changes_only_the_named_png_and_its_hash() {
        use sha2::{Digest, Sha256};
        let mut doc = base();
        let layer = so(&mut doc);
        layer["sourceType"] = json!("linked");
        layer["linkedPath"] = json!("ocean.png");
        layer["linkedHash"] = json!("a".repeat(64));
        let bytes = file(doc.clone());
        assert!(list_smart_objects(&bytes).unwrap().is_empty());
        let sources = list_linked_pngs(&bytes).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].1, "ocean.png");
        let png = rgba_png(2, 1, &NEW);
        let refresh =
            |bytes: &[u8], name: &str, png: &[u8]| refresh_linked_png(bytes, "so", name, png);
        assert!(refresh(&bytes, "other.png", &png).is_err());
        assert!(refresh(&bytes, "ocean.png", &rgba_png(1, 2, &NEW)).is_err());
        assert!(refresh(&bytes, "ocean.png", &png[..20]).is_err());
        let copy = refresh(&bytes, "ocean.png", &png).unwrap();
        assert_eq!(linked_png_rgba(&bytes, "so").unwrap(), OLD);
        assert_eq!(linked_png_rgba(&copy, "so").unwrap(), NEW);
        assert!(linked_png_rgba(&copy, "missing").is_err());
        assert_eq!(copy, refresh(&copy, "ocean.png", &png).unwrap());
        assert_eq!(file(doc.clone()), bytes);
        so(&mut doc)["linkedHash"] = json!(format!("{:x}", Sha256::digest(&png)));
        so(&mut doc)["embeddedData"]["data"] = json!(STANDARD.encode(NEW));
        assert_eq!(file(doc.clone()), copy);
        group(&mut doc)["locked"] = json!(true);
        assert!(refresh(&file(doc.clone()), "ocean.png", &png).is_err());
        group(&mut doc)["locked"] = json!(false);
        doc["metadata"]["colorspace"] = json!("p3");
        assert!(refresh(&file(doc), "ocean.png", &png).is_err());
    }

    #[test]
    fn linked_unsupported_locked_ambiguous_or_animated_targets_are_refused_and_unlisted() {
        type Case = (fn(&mut Value), &'static str);
        let cases: &[Case] = &[
            (|d| so(d)["sourceType"] = "linked".into(), LINKED),
            (|d| so(d)["linkedPath"] = "photo.png".into(), LINKED),
            (|d| so(d)["linkedHash"] = "abc".into(), LINKED),
            (|d| so(d)["sourceType"] = "other".into(), UNSUPPORTED),
            (
                |d| so(d)["embeddedData"]["format"] = "psd".into(),
                UNSUPPORTED,
            ),
            (
                |d| so(d)["embeddedData"]["format"] = "jpg".into(),
                UNSUPPORTED,
            ),
            (
                |d| so(d)["embeddedData"]["project"] = "AAAA".into(),
                UNSUPPORTED,
            ),
            (|d| so(d)["embeddedData"]["data"] = "".into(), UNSUPPORTED),
            (|d| so(d)["embeddedData"]["data"] = 7.into(), UNSUPPORTED),
            (
                |d| so(d)["embeddedData"]["data"] = "AAECAwQFBgc".into(),
                UNSUPPORTED,
            ),
            (
                |d| so(d)["embeddedData"]["data"] = "AAECAwQFBgc=\n".into(),
                UNSUPPORTED,
            ),
            (
                |d| so(d)["embeddedData"]["data"] = "AAECAwQFBgd=".into(),
                UNSUPPORTED,
            ),
            (
                |d| so(d)["embeddedData"]["data"] = STANDARD.encode([0; 4]).into(),
                UNSUPPORTED,
            ),
            (
                |d| {
                    so(d).as_object_mut().unwrap().remove("embeddedData");
                },
                UNSUPPORTED,
            ),
            (|d| so(d)["cachedWidth"] = 1.into(), DIMENSIONS),
            (
                |d| so(d)["embeddedData"]["originalWidth"] = 2.5.into(),
                DIMENSIONS,
            ),
            (
                |d| so(d)["embeddedData"]["originalHeight"] = 0.into(),
                DIMENSIONS,
            ),
            (|d| so(d)["locked"] = true.into(), LOCKED),
            (
                |d| {
                    so(d).as_object_mut().unwrap().remove("locked");
                },
                LOCKED,
            ),
            (|d| group(d)["locked"] = true.into(), LOCKED),
            (
                |d| d["artboards"][0]["animation"] = json!({"frames":[],"cels":{}}),
                TIMELINE,
            ),
            (
                |d| d["artboards"][0]["layers"][1]["mask"] = json!({"id":"so","type":"vector"}),
                AMBIGUOUS,
            ),
            (|d| d["id"] = "board".into(), AMBIGUOUS),
            (
                |d| {
                    let copy = so(d).clone();
                    group(d)["children"].as_array_mut().unwrap().push(copy);
                },
                AMBIGUOUS,
            ),
            (|d| d["metadata"]["colorspace"] = "p3".into(), COLOR),
            (
                |d| d["metadata"]["iccProfile"] = json!({"name":"Custom"}),
                COLOR,
            ),
            (|d| so(d)["name"] = "A\nB".into(), UNSAFE),
        ];
        for (mutate, reason) in cases {
            let mut doc = base();
            mutate(&mut doc);
            let bytes = file(doc);
            assert!(list_smart_objects(&bytes).unwrap().is_empty(), "{reason}");
            assert_eq!(SmartPng::open(&bytes, "so").err().as_deref(), Some(*reason));
        }
        // A float that is an exact integer is still a valid size.
        let mut doc = base();
        so(&mut doc)["cachedWidth"] = 2.0.into();
        assert_eq!(list_smart_objects(&file(doc)).unwrap().len(), 1);
    }

    #[test]
    fn other_layers_and_web_files_without_smart_objects_are_not_found() {
        let bytes = file(base());
        for id in ["paint", "panel", "missing", "board", ""] {
            assert_eq!(SmartPng::open(&bytes, id).err().as_deref(), Some(NOT_FOUND));
        }
        assert!(list_smart_objects(FIXTURE).unwrap().is_empty());
        assert_eq!(
            SmartPng::open(FIXTURE, "57f6a0fc-91f5-4a53-bba0-d105aec5bf7e")
                .err()
                .as_deref(),
            Some(NOT_FOUND)
        );
    }

    #[test]
    fn malformed_or_oversized_payloads_fail_without_panicking() {
        let bytes = file(base());
        let mut cases = Vec::new();
        // Version, compressed flag, reserved byte.
        for (at, value) in [(6, 2), (10, 1), (11, 1)] {
            let mut b = bytes.clone();
            b[at] = value;
            cases.push((b, None));
        }
        cases.push((bytes[..bytes.len() - 1].to_vec(), None));
        let mut extra = bytes[16..].to_vec();
        extra.push(0xc0);
        cases.push((raw(&extra), None));
        let key = [0x81, 0xa1, b'a'];
        let mut deep = key.to_vec();
        deep.extend([0x91; MAX_DEPTH + 1]);
        deep.push(0xc0);
        cases.push((raw(&deep), Some(COMPLEX)));
        let mut wide = key.to_vec();
        wide.extend([0xdd, 0x00, 0x0f, 0xff, 0xff]);
        wide.extend(vec![0; 0x0f_ffff]);
        cases.push((raw(&wide), Some(COMPLEX)));
        for payload in [
            // Array, string and binary lengths running past the end.
            [&key[..], &[0xdd, 0xff, 0xff, 0xff, 0xff, 0xc0]].concat(),
            [&key[..], &[0xdb, 0xff, 0xff, 0xff, 0xff]].concat(),
            [&key[..], &[0xc6, 0x7f, 0xff, 0xff, 0xff]].concat(),
            // Extension, duplicate key, non-string key, invalid UTF-8, NaN, truncated float.
            [&key[..], &[0xd4, 0x01, 0x00]].concat(),
            vec![0x82, 0xa1, b'a', 0xc0, 0xa1, b'a', 0xc0],
            vec![0x81, 0x01, 0xc0],
            vec![0x81, 0xa1, 0xff, 0xc0],
            [&key[..], &[0xcb, 0x7f, 0xf8, 0, 0, 0, 0, 0, 0]].concat(),
            [&key[..], &[0xcb, 0x3f]].concat(),
            // Not a map, or a map without boards.
            vec![0x90],
            vec![0x80],
        ] {
            cases.push((raw(&payload), None));
        }
        for (i, (b, reason)) in cases.iter().enumerate() {
            let listed = list_smart_objects(b);
            let opened = SmartPng::open(b, "so");
            assert!(listed.is_err() && opened.is_err(), "case {i}");
            if let Some(reason) = reason {
                assert_eq!(listed.err().as_deref(), Some(*reason), "case {i}");
            }
        }
    }
}
