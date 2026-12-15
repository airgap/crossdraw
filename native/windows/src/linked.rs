use crate::editor::Editor;
use crossdraw_engine::{linked_png_rgba, list_linked_pngs, refresh_linked_png, SmartObjectInfo};
use std::{collections::VecDeque, path::Path, rc::Rc};

pub struct Linked {
    pub layers: Vec<(SmartObjectInfo, String)>,
    pub selected: usize,
    original: Rc<[u8]>,
    bytes: Rc<[u8]>,
    undo: VecDeque<(usize, Rc<[u8]>)>,
    redo: Vec<(usize, Rc<[u8]>)>,
}

impl Linked {
    pub fn open(source: &[u8]) -> Result<Self, String> {
        let layers = list_linked_pngs(source)?;
        if layers.is_empty() {
            return Err("No editable linked PNGs on unlocked static sRGB boards.".into());
        }
        let bytes: Rc<[u8]> = source.into();
        Ok(Self {
            layers,
            selected: 0,
            original: Rc::clone(&bytes),
            bytes,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }

    pub fn select(&mut self, index: usize) -> Result<(), String> {
        if index >= self.layers.len() {
            return Err("Choose a listed smart object".into());
        }
        self.selected = index;
        Ok(())
    }

    pub fn rgba(&self) -> Result<Vec<u8>, String> {
        linked_png_rgba(&self.bytes, &self.layers[self.selected].0.layer_id)
    }

    pub fn replace(&mut self, path: &Path) -> Result<bool, String> {
        let (layer, name) = &self.layers[self.selected];
        // The document supplies an identity, never a path or permission to open it.
        if path.file_name().and_then(|n| n.to_str()) != Some(name.as_str()) {
            return Err("Select the named PNG source".into());
        }
        let png = Editor::read_input(path)?;
        let next = refresh_linked_png(&self.bytes, &layer.layer_id, name, &png)?;
        if next == *self.bytes {
            return Ok(false);
        }
        self.redo.clear();
        let prior = std::mem::replace(&mut self.bytes, next.into());
        self.undo.push_back((self.selected, prior));
        // Refresh preserves byte count. Bound the combined history of every linked cache.
        if self.undo.len() > (64 * 1024 * 1024 / self.bytes.len()).min(32) {
            self.undo.pop_front();
        }
        Ok(true)
    }

    pub fn history(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    pub fn step(&mut self, redo: bool) -> Option<usize> {
        let (index, prior) = if redo {
            self.redo.pop()?
        } else {
            self.undo.pop_back()?
        };
        let current = (index, std::mem::replace(&mut self.bytes, prior));
        if redo {
            self.undo.push_back(current);
        } else {
            self.redo.push(current);
        }
        self.selected = index;
        Some(index)
    }

    pub fn modified(&self) -> bool {
        self.bytes != self.original
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        Editor::project_copy(path, "linked PNG", &self.bytes)
    }
}
