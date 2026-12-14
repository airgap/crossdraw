use super::{Editor, transform::Mode};
use gravitas_ui::clipboard::{Clipboard, Selection};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

const PNG: &str = "image/png";

enum Transfer {
    Paste,
    Cut,
}

#[derive(Default)]
pub(super) struct Images {
    // The focused canvas receives the seat handle before the first shortcut or toolbar click.
    pub handle: OnceCell<Clipboard>,
    pending: RefCell<Option<Rc<Transfer>>>,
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
            self.notice(tr!("Return to artwork before copying"));
            return;
        }
        let Some(handle) = self.clipboard.handle.get() else {
            self.notice(tr!("Clipboard unavailable"));
            return;
        };
        self.discard.set(None);
        self.focus_paper.set(true);
        let drawing = self.drawing.borrow();
        let area = self.tools.peek() == Some(Mode::Area);
        let lasso = self.tools.peek() == Some(Mode::Lasso);
        let png = if lasso {
            self.lasso_png()
        } else if area {
            self.geometry.selection(&drawing).and_then(|rect| {
                let i = self.layers.index(&drawing).ok_or(tr!("Select a layer"))?;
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
                    self.notice(if area || lasso {
                        tr!("Selected area copied as PNG")
                    } else {
                        tr!("Visible artwork copied as PNG")
                    });
                } else {
                    self.notice(tr!("Clipboard unavailable"));
                }
            }
            Ok(_) => self.notice(tr!("PNG exceeds the 16 MiB clipboard limit")),
            Err(error) => self.notice(&translated!(
                "Copy failed — {error}",
                "Error al copiar — {error}"
            )),
        }
    }

    fn lasso_png(&self) -> Result<Vec<u8>, String> {
        let drawing = self.drawing.borrow();
        let i = self
            .layers
            .index(&drawing)
            .filter(|&i| drawing.is_raster(i) && drawing.layer_visible(i) == Some(true))
            .ok_or(tr!("Select a visible paint layer"))?;
        drawing.copy_lasso_png(i, &self.lasso.points.peek())
    }

    pub(super) fn cut_lasso(self: &Rc<Self>) {
        if !self.lasso_ready() {
            return;
        }
        self.focus_paper.set(true);
        if self.paint.alpha_lock.peek() {
            self.notice(tr!("Turn off Lock alpha before cutting"));
            return;
        }
        match self.lasso_png() {
            Ok(bytes) if bytes.len() <= 16 << 20 => self.read_png(Some(Rc::from(bytes))),
            Ok(_) => self.notice(tr!("PNG exceeds the 16 MiB clipboard limit")),
            Err(error) => self.notice(&translated!(
                "Cut failed — {error}",
                "Error al cortar — {error}"
            )),
        }
    }

    pub(super) fn paste_png(self: &Rc<Self>) {
        self.read_png(None);
    }

    fn read_png(self: &Rc<Self>, cut: Option<Rc<[u8]>>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let Some(handle) = self.clipboard.handle.get() else {
            self.notice(tr!("Clipboard unavailable"));
            return;
        };
        self.discard.set(None);
        self.busy.set(true);
        let source = cut.map(|bytes| {
            // A seat without an input serial may ignore the offer. Confirm the exact
            // PNG before removing any pixels, even if a previous offer was also PNG.
            handle.set_data(Selection::Clipboard, vec![(PNG.into(), bytes.clone())]);
            (
                bytes,
                self.layers.selected_id(&self.drawing.borrow()),
                self.drawing.borrow().revision(),
                self.lasso.points.peek(),
            )
        });
        self.notice(if source.is_some() {
            tr!("Verifying cut · Escape cancels")
        } else {
            tr!("Reading PNG · Escape cancels")
        });
        // A sender can keep its pipe open indefinitely. A late reply after Escape or a
        // subsequent paste must never land on the document now in the window.
        let token = Rc::new(if source.is_some() {
            Transfer::Cut
        } else {
            Transfer::Paste
        });
        let pending = Rc::downgrade(&token);
        self.clipboard.pending.replace(Some(token));
        let target = Rc::downgrade(self);
        handle.read_data(Selection::Clipboard, &[PNG], move |data| {
            let (Some(editor), Some(_)) = (target.upgrade(), pending.upgrade()) else {
                return;
            };
            editor.clipboard.pending.take();
            editor.busy.set(false);
            match (data, source) {
                (None, _) => editor.notice(tr!("No readable PNG on the clipboard")),
                (Some(image), _) if image.truncated => {
                    editor.notice(tr!("PNG exceeds the 16 MiB clipboard limit"));
                }
                (Some(image), Some((png, layer, revision, points))) => {
                    if image.bytes.as_slice() == png.as_ref()
                        && editor.layers.selected_id(&editor.drawing.borrow()) == layer
                        && editor.drawing.borrow().revision() == revision
                        && editor.lasso.points.peek() == points
                        && !editor.paint.alpha_lock.peek()
                    {
                        editor.apply_lasso(None);
                    } else {
                        editor.notice(tr!(
                            "The clipboard, selection or lock changed. No pixels were cut."
                        ));
                    }
                }
                (Some(image), None) => {
                    let result = editor.drawing.borrow_mut().paste_png(&image.bytes);
                    editor.finish_paint_layer(result);
                }
            }
        });
    }

    pub(super) fn cancel_clipboard(&self) -> bool {
        let Some(transfer) = self.clipboard.pending.take() else {
            return false;
        };
        self.busy.set(false);
        self.notice(match *transfer {
            Transfer::Paste => tr!("Paste cancelled"),
            Transfer::Cut => tr!("Cut cancelled. Pixels kept. The clipboard may contain a copy."),
        });
        true
    }
}
