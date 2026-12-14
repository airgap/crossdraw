use crate::editor::{Editor, Page};
use crossdraw_engine::Drawing;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
};

pub const MIN: f64 = 0.25;
pub const MAX: f64 = 16.;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub zoom: f64,
    // Page-relative displacement keeps the same focal point after DPI changes.
    offset: [f64; 2],
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.,
            offset: [0., 0.],
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    id: String,
    dimensions: [u32; 2],
    view: View,
}

impl View {
    pub fn restore(path: &Path, drawing: &Drawing) -> Result<Self, String> {
        let file = match File::open(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            result => result.map_err(|e| e.to_string())?,
        };
        let mut bytes = Vec::new();
        file.take(2049)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 2048 {
            return Err("Saved view exceeds 2 KiB.".into());
        }
        let saved: Saved = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if saved.id != drawing.document_id()
            || saved.dimensions != [drawing.width(), drawing.height()]
        {
            return Ok(Self::default());
        }
        if !(MIN..=MAX).contains(&saved.view.zoom)
            || saved.view.offset.iter().any(|v| !(-0.5..=0.5).contains(v))
        {
            return Err("Saved view is outside the zoom or pan limits.".into());
        }
        Ok(saved.view)
    }

    pub fn clear(path: &Path) -> Result<(), String> {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result.map_err(|e| e.to_string()),
        }
    }

    pub fn save(self, path: &Path, drawing: &Drawing) -> Result<(), String> {
        if self == Self::default() {
            return Self::clear(path);
        }
        let data = Saved {
            id: drawing.document_id().to_owned(),
            dimensions: [drawing.width(), drawing.height()],
            view: self,
        };
        let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
        crate::preferences::write_local(path, &bytes)
    }
}

fn origin(client: i32, size: i32, shift: f64) -> i32 {
    let middle = (client - size) / 2;
    if size <= client {
        middle
    } else {
        (middle + (shift * f64::from(size)).round() as i32).clamp(client - size, 0)
    }
}

fn offset(client: i32, size: i32, position: f64) -> f64 {
    if size <= client {
        0.
    } else {
        (position.clamp(f64::from(client - size), 0.) - f64::from((client - size) / 2))
            / f64::from(size)
    }
}

impl Editor {
    pub fn page(&self, w: i32, h: i32) -> Page {
        let width = f64::from(self.drawing.width());
        let height = f64::from(self.drawing.height());
        let scale = (f64::from(w) / width).min(f64::from(h) / height) * self.view.zoom;
        let width = (width * scale).round().max(1.) as i32;
        let height = (height * scale).round().max(1.) as i32;
        Page {
            client: [w, h],
            x: origin(w, width, self.view.offset[0]),
            y: origin(h, height, self.view.offset[1]),
            width,
            height,
        }
    }

    pub fn zoom(&mut self, [w, h]: [i32; 2], factor: f64, anchor: Option<[i32; 2]>) {
        if self.in_contact() || w <= 0 || h <= 0 {
            return;
        }
        let old = self.page(w, h);
        let next = (self.view.zoom * factor).clamp(MIN, MAX);
        // Reciprocal fractional wheel steps can leave a rounding error at fit.
        let next = if (next - 1.).abs() < 1e-9 { 1. } else { next };
        if next == self.view.zoom {
            return;
        }
        self.view.zoom = next;
        let new = self.page(w, h);
        let [x, y] = anchor.unwrap_or([w / 2, h / 2]);
        let focus = |p: i32, origin: i32, before: i32, after: i32| {
            f64::from(p) - f64::from(p - origin) * f64::from(after) / f64::from(before)
        };
        self.view.offset = [
            offset(w, new.width, focus(x, old.x, old.width, new.width)),
            offset(h, new.height, focus(y, old.y, old.height, new.height)),
        ];
    }

    pub fn pan(&mut self, [w, h]: [i32; 2], dx: i32, dy: i32) {
        if self.in_contact() || w <= 0 || h <= 0 {
            return;
        }
        let page = self.page(w, h);
        self.view.offset = [
            offset(w, page.width, f64::from(page.x) + f64::from(dx)),
            offset(h, page.height, f64::from(page.y) + f64::from(dy)),
        ];
    }
}

#[derive(Default)]
pub struct Touch {
    contacts: Vec<(u32, [i32; 2])>,
    anchor: Option<(View, [i32; 2], f64)>,
}

impl Touch {
    pub fn reset(&mut self) {
        self.contacts.clear();
        self.anchor = None;
    }

    pub fn update(
        &mut self,
        editor: &mut Editor,
        size: [i32; 2],
        id: u32,
        down: bool,
        position: [i32; 2],
    ) -> bool {
        if editor.in_contact()
            || !(0..size[0]).contains(&position[0])
            || !(0..size[1]).contains(&position[1])
        {
            self.reset();
            return false;
        }
        if down {
            if self.contacts.len() >= 2 || self.contacts.iter().any(|(key, _)| *key == id) {
                self.reset();
                return false;
            }
            self.contacts.push((id, position));
        } else if let Some((_, previous)) = self.contacts.iter_mut().find(|(key, _)| *key == id) {
            *previous = position;
        } else {
            return false;
        }
        let [(_, [x1, y1]), (_, [x2, y2])] = self.contacts.as_slice() else {
            return false;
        };
        let midpoint = [(x1 + x2) / 2, (y1 + y2) / 2];
        let distance = f64::from(x1 - x2).hypot(f64::from(y1 - y2));
        if distance < 1. {
            self.reset();
            return false;
        }
        let Some((view, focus, initial)) = self.anchor else {
            self.anchor = Some((editor.view, midpoint, distance));
            return false;
        };
        // Windows reports each finger separately. Rebase both transforms on
        // the contact pair to avoid incremental rounding and edge drift.
        let before = editor.view;
        editor.view = view;
        editor.zoom(size, distance / initial, Some(focus));
        editor.pan(size, midpoint[0] - focus[0], midpoint[1] - focus[1]);
        before != editor.view
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinch_and_pan_return_to_the_same_origin_without_an_artwork_edit() {
        let mut editor = Editor::new(Drawing::new(64, 64).unwrap());
        let mut gesture = Touch::default();
        let mut send =
            |e: &mut Editor, id, down, x| gesture.update(e, [400, 400], id, down, [x, 200]);
        assert!(!send(&mut editor, 1, true, 150));
        assert!(!send(&mut editor, 2, true, 250));
        assert!(send(&mut editor, 2, false, 300));
        assert!(send(&mut editor, 1, false, 100));
        let page = editor.page(400, 400);
        assert_eq!((page.x, page.y, page.width), (-200, -200, 800));
        assert!(send(&mut editor, 1, false, 125));
        assert!(send(&mut editor, 2, false, 325));
        assert_eq!(editor.page(400, 400).x, -175);
        assert!(send(&mut editor, 1, false, 150));
        assert!(send(&mut editor, 2, false, 250));
        assert_eq!(editor.view, View::default());
        assert!(!editor.dirty && !editor.drawing.can_undo());
    }

    #[test]
    fn stray_fingers_and_moves_after_cancellation_never_resume_a_gesture() {
        let mut editor = Editor::new(Drawing::new(64, 64).unwrap());
        let mut touch = Touch::default();
        for (id, down, x) in [
            (1, true, 100),
            (2, true, 150),
            (3, true, 130),
            (2, false, 190),
            (2, true, 200),
            (1, true, 140),
            (1, false, 401),
            (2, false, 300),
        ] {
            assert!(!touch.update(&mut editor, [400, 400], id, down, [x, 150]));
        }
        assert_eq!(editor.view, View::default());
    }
}
