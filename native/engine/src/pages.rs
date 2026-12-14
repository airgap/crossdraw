//! Each board is read and written by the single-board codec, so every board must
//! satisfy everything `Drawing::decode` checks, and nothing outside it may be lost.
use super::checked::{self, Project};
use super::crow::{self, HEADER};
use super::{Drawing, MAX_RASTER};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const MAX_PAGES: usize = 16;
// Every page keeps a full preview canvas, so a set may use as much as one maximal drawing.
const MAX_CANVAS: u64 = 4096 * 4096;
const UNSUPPORTED: &str =
    "Page sets need 2 to 16 same-size boards with distinct names and positions";
const CANVAS: &str = "Pages exceed the 16 Mi pixel canvas budget";
const STATIC: &str = "Animated boards are not supported in page sets";
const CHUNKS: &str = "Raster data is shared between pages or unused";
const IDS: &str = "Project IDs repeat across pages";
const CHANGED: &str = "Pages no longer share one document, size and board identity";
const MISSING: &str = "Select an existing page";
// The single-board codec writes every board under this name at the origin.
const SINGLE_NAME: &str = "Artboard 1";

struct Page {
    name: String,
    x: Value,
    y: Value,
    board: String,
    drawing: Drawing,
}

pub struct Pages {
    pages: Vec<Page>,
}

impl Pages {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let Project {
            document: mut doc,
            mut chunks,
        } = checked::read(crow::payload(bytes)?)?;
        let boards = match doc.as_object_mut().and_then(|d| d.remove("artboards")) {
            Some(Value::Array(boards)) if (2..=MAX_PAGES).contains(&boards.len()) => boards,
            _ => return Err(UNSUPPORTED.into()),
        };
        let size = |b: &Value| (b["width"].as_u64(), b["height"].as_u64());
        let (Some(width), Some(height)) = size(&boards[0]) else {
            return Err(UNSUPPORTED.into());
        };
        if boards
            .iter()
            .any(|b| size(b) != (Some(width), Some(height)))
        {
            return Err(UNSUPPORTED.into());
        }
        if width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(boards.len() as u64))
            .is_none_or(|n| n > MAX_CANVAS)
        {
            return Err(CANVAS.into());
        }

        let mut used = HashSet::new();
        let mut pages: Vec<Page> = Vec::with_capacity(boards.len());
        for mut board in boards {
            let fields = board.as_object_mut().ok_or(UNSUPPORTED)?;
            if fields.contains_key("animation") {
                return Err(STATIC.into());
            }
            let (Some(Value::String(name)), Some(x), Some(y)) = (
                fields.remove("name"),
                fields.remove("x"),
                fields.remove("y"),
            ) else {
                return Err(UNSUPPORTED.into());
            };
            if !x.is_number()
                || !y.is_number()
                || name.is_empty()
                || name.chars().any(char::is_control)
                || pages.iter().any(|p| {
                    p.name == name || (p.x.as_f64() == x.as_f64() && p.y.as_f64() == y.as_f64())
                })
            {
                return Err(UNSUPPORTED.into());
            }
            fields.insert("name".into(), SINGLE_NAME.into());
            fields.insert("x".into(), json!(0));
            fields.insert("y".into(), json!(0));
            let mut own = BTreeMap::new();
            for layer in board["layers"].as_array().into_iter().flatten() {
                let Some(id) = layer["imageChunkId"].as_str() else {
                    continue;
                };
                if !used.insert(id.to_owned()) {
                    return Err(CHUNKS.into());
                }
                // A missing chunk is reported by the board's own decode.
                if let Some((id, chunk)) = chunks.remove_entry(id) {
                    own.insert(id, chunk);
                }
            }
            let mut single = doc.clone();
            single["artboards"] = json!([board]);
            let project = Project {
                document: single,
                chunks: own,
            };
            let drawing = Drawing::from_project(project, HEADER[6])
                .map_err(|error| format!("Page {}: {error}", pages.len() + 1))?;
            pages.push(Page {
                name,
                x,
                y,
                board: drawing.board.clone(),
                drawing,
            });
        }
        if !chunks.is_empty() {
            return Err(CHUNKS.into());
        }
        let pages = Self { pages };
        pages.check()?;
        Ok(pages)
    }

    /// Board names in document order, one per page.
    pub fn names(&self) -> Vec<&str> {
        self.pages.iter().map(|p| p.name.as_str()).collect()
    }

    pub fn page(&self, index: usize) -> Result<&Drawing, String> {
        self.pages
            .get(index)
            .map(|p| &p.drawing)
            .ok_or_else(|| MISSING.into())
    }

    pub fn page_mut(&mut self, index: usize) -> Result<&mut Drawing, String> {
        self.pages
            .get_mut(index)
            .map(|p| &mut p.drawing)
            .ok_or_else(|| MISSING.into())
    }

    /// Same boards in the same order, each with the same name, position, board ID and
    /// saved project state, including layer and raster chunk IDs and layer visibility.
    pub fn matches_project(&self, other: &Pages) -> bool {
        self.pages.len() == other.pages.len()
            && self.pages.iter().zip(&other.pages).all(|(a, b)| {
                a.name == b.name
                    && a.x == b.x
                    && a.y == b.y
                    && a.board == b.board
                    && a.drawing.matches_project(&b.drawing)
            })
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.check()?;
        let modified = crow::now()?;
        let mut remaining = MAX_RASTER;
        let mut chunks = BTreeMap::new();
        let mut document = Value::Null;
        let mut boards = Vec::with_capacity(self.pages.len());
        for page in &self.pages {
            // check() keeps chunk IDs unique and the non-board fields equal across pages.
            chunks.extend(page.drawing.chunks(&mut remaining)?);
            document = page.drawing.document(&modified);
            let mut board = document["artboards"][0].take();
            board["name"] = page.name.as_str().into();
            board["x"] = page.x.clone();
            board["y"] = page.y.clone();
            boards.push(board);
        }
        document["artboards"] = Value::Array(boards);
        let bytes = crow::write(&Project { document, chunks })?;
        // Boards that each fit the parser's node budget may not fit it together.
        checked::read(&bytes[16..])?;
        Ok(bytes)
    }

    /// One PDF page per board, in document order.
    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        self.check()?;
        let layers: Vec<_> = self
            .pages
            .iter()
            .map(|p| p.drawing.visible_layers())
            .collect();
        self.pages[0].drawing.write_pdf(&layers)
    }

    // `page_mut` exposes every Drawing API, so recheck what open guaranteed.
    fn check(&self) -> Result<(), String> {
        let first = &self.pages[0].drawing;
        let layers = || self.pages.iter().flat_map(|page| &page.drawing.strokes);
        let (count, points, travel) = super::timeline::usage(layers());
        if count > super::MAX_STROKES
            || points > super::MAX_POINTS
            || travel > super::MAX_TRAVEL
            || layers().map(|s| s.raster_bytes()).sum::<usize>() > MAX_RASTER
        {
            return Err("Pages exceed the project layer, point, length or paint limit".into());
        }
        let mut ids = HashSet::from([first.id.as_str()]);
        let mut canvas = 0;
        for page in &self.pages {
            let d = &page.drawing;
            if d.has_pending() {
                return Err("Finish the current gesture on every page".into());
            }
            if d.animation.is_some() {
                return Err(STATIC.into());
            }
            if d.board != page.board
                || d.id != first.id
                || d.created != first.created
                || d.title != first.title
                || d.unit != first.unit
                || d.dpi != first.dpi
                || d.width != first.width
                || d.height != first.height
            {
                return Err(CHANGED.into());
            }
            canvas += u64::from(d.width) * u64::from(d.height);
            let layers = d.strokes.iter().flat_map(|s| {
                [&s.id, &s.path_id]
                    .into_iter()
                    .chain(s.effects.iter().map(|e| &e.id))
            });
            for id in std::iter::once(&d.board).chain(layers) {
                if !ids.insert(id.as_str()) {
                    return Err(IDS.into());
                }
            }
        }
        if canvas > MAX_CANVAS {
            return Err(CANVAS.into());
        }
        Ok(())
    }
}
