use super::Editor;
use gravitas_ui::clipboard::{Clipboard, Selection};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

const PNG: &str = "image/png";

#[derive(Default)]
pub(super) struct Images {
    // The focused canvas receives the seat handle before the first shortcut or toolbar click.
    pub handle: OnceCell<Clipboard>,
    pending: RefCell<Option<Rc<()>>>,
}

impl Images {
    pub fn reading(&self) -> bool {
        self.pending.borrow().is_some()
    }
}

impl Editor {
    pub(super) fn copy_png(&self) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        if matches!(
            self.tools.peek(),
            Some(super::transform::Mode::Frames(Some(_)))
        ) {
            self.notice("Return to artwork before copying");
            return;
        }
        let Some(handle) = self.clipboard.handle.get() else {
            self.notice("Clipboard unavailable");
            return;
        };
        self.discard.set(None);
        self.focus_paper.set(true);
        let drawing = self.drawing.borrow();
        let area = self.tools.peek() == Some(super::transform::Mode::Area);
        let png = if area {
            self.geometry.selection(&drawing).and_then(|rect| {
                let i = self.layers.index(&drawing).ok_or("Select a layer")?;
                drawing.copy_selection_png(i, rect)
            })
        } else {
            drawing.transparent_png()
        };
        match png {
            Ok(bytes) if bytes.len() <= 16 << 20 => {
                handle.set_data(Selection::Clipboard, vec![(PNG.into(), Rc::from(bytes))]);
                if handle
                    .offered_types(Selection::Clipboard)
                    .iter()
                    .any(|mime| mime == PNG)
                {
                    self.notice(if area {
                        "Selected area copied as PNG"
                    } else {
                        "Visible artwork copied as PNG"
                    });
                } else {
                    self.notice("Clipboard unavailable");
                }
            }
            Ok(_) => self.notice("PNG exceeds the 16 MiB clipboard limit"),
            Err(error) => self.notice(&format!("Copy failed — {error}")),
        }
    }

    pub(super) fn paste_png(self: &Rc<Self>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let Some(handle) = self.clipboard.handle.get() else {
            self.notice("Clipboard unavailable");
            return;
        };
        self.discard.set(None);
        self.busy.set(true);
        self.notice("Reading PNG · Escape cancels");
        // A sender can keep its pipe open indefinitely. A late reply after Escape or a
        // subsequent paste must never land on the document now in the window.
        let token = Rc::new(());
        let pending = Rc::downgrade(&token);
        self.clipboard.pending.replace(Some(token));
        let target = Rc::downgrade(self);
        handle.read_data(Selection::Clipboard, &[PNG], move |data| {
            let (Some(editor), Some(_)) = (target.upgrade(), pending.upgrade()) else {
                return;
            };
            editor.clipboard.pending.take();
            editor.busy.set(false);
            match data {
                None => editor.notice("No readable PNG on the clipboard"),
                Some(image) if image.truncated => {
                    editor.notice("PNG exceeds the 16 MiB clipboard limit");
                }
                Some(image) => {
                    let result = editor.drawing.borrow_mut().paste_png(&image.bytes);
                    editor.finish_paint_layer(result);
                }
            }
        });
    }

    pub(super) fn cancel_paste(&self) -> bool {
        if self.clipboard.pending.take().is_none() {
            return false;
        }
        self.busy.set(false);
        self.notice("Paste cancelled");
        true
    }
}
