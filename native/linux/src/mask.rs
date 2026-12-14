use super::*;
use crossdraw_engine::{MaskCopy, MaskLayerInfo, list_mask_layers};

pub(super) struct Session {
    source: Vec<u8>,
    file: String,
    layers: Vec<MaskLayerInfo>,
    index: Signal<usize>,
    copy: RefCell<MaskCopy>,
    revision: Signal<u64>,
    confirm: Signal<bool>,
    message: Signal<String>,
    focus_toggle: Signal<bool>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        // Reopening the same bytes starts a fresh mask history.
        std::ptr::eq(self, other)
    }
}

impl Session {
    fn read<T>(&self, f: impl FnOnce(&MaskCopy) -> T) -> T {
        self.revision.get();
        f(&self.copy.borrow())
    }

    pub(super) fn modified(&self) -> bool {
        self.copy.borrow().is_modified()
    }

    fn changed(&self, refocus: bool) {
        self.confirm.set(false);
        self.message.set(if self.modified() {
            tr!("Unsaved mask change").into()
        } else {
            tr!("Mask matches the original").into()
        });
        self.revision.update(|r| r + 1);
        // Prev, Next or a history button can disable itself after activation.
        self.focus_toggle.set(false);
        if refocus {
            self.focus_toggle.set(true);
        }
    }

    fn neighbor(&self, index: usize, forward: bool) -> Option<usize> {
        if forward {
            (index + 1 < self.layers.len()).then_some(index + 1)
        } else {
            index.checked_sub(1)
        }
    }

    fn step(&self, forward: bool) -> Result<(), String> {
        if self.modified() {
            return Ok(());
        }
        let Some(next) = self.neighbor(self.index.peek(), forward) else {
            return Ok(());
        };
        let layer = &self.layers[next];
        let copy = MaskCopy::open(&self.source, &layer.board_id, &layer.layer_id).map_err(|e| {
            translated!(
                "Could not open {} · {}: {e}",
                "No se pudo abrir {} · {}: {e}",
                layer.board_name,
                layer.name
            )
        })?;
        self.copy.replace(copy);
        self.index.set(next);
        self.changed(self.neighbor(next, forward).is_none());
        Ok(())
    }

    fn toggle(&self) {
        let enabled = !self.copy.borrow().enabled();
        self.copy.borrow_mut().set_enabled(enabled);
        self.changed(false);
    }

    pub(super) fn history(&self, redo: bool) {
        let done = {
            let mut copy = self.copy.borrow_mut();
            if redo { copy.redo() } else { copy.undo() }
        };
        if done {
            let more = if redo {
                self.copy.borrow().can_redo()
            } else {
                self.copy.borrow().can_undo()
            };
            self.changed(!more);
        }
    }

    fn export(&self) -> Result<Vec<u8>, String> {
        let copy = self.copy.borrow();
        if !copy.is_modified() {
            return Err(tr!("Turn the mask on or off before saving a copy").into());
        }
        copy.save()
    }
}

impl Editor {
    pub(super) fn start_mask(&self, path: &Path) -> Result<String, String> {
        let source = read_project(path)?;
        let layers = list_mask_layers(&source)?;
        let first = layers
            .first()
            .ok_or(tr!("No editable vector masks on static boards."))?;
        let copy = MaskCopy::open(&source, &first.board_id, &first.layer_id)?;
        // A resize here invalidates the ink bounds until the canvas repaints.
        self.paper.set(Rect::default());
        self.mask.set(Some(Rc::new(Session {
            file: path
                .file_name()
                .expect("regular file")
                .to_string_lossy()
                .into_owned(),
            source,
            layers,
            index: signal(0),
            copy: RefCell::new(copy),
            revision: signal(0),
            confirm: signal(false),
            message: self.message.clone(),
            focus_toggle: signal(false),
        })));
        Ok(tr!("The original file and your open drawing stay unchanged.").into())
    }

    pub(super) fn leave_mask(&self, confirm: bool) {
        if self.busy.peek() {
            self.message.set(tr!("Finish the file dialog first").into());
            return;
        }
        let session = self.mask.peek().expect("mask view");
        if session.modified() && !(confirm && session.confirm.peek()) {
            session.confirm.set(true);
            self.message
                .set(tr!("Save a copy or choose Discard & Return to lose this change.").into());
            return;
        }
        self.mask.set(None);
        self.focus_paper.set(true);
        self.notice(tr!("Returned to drawing"));
    }

    pub(super) fn save_mask(&self, path: &Path) -> Result<String, String> {
        let session = self.mask.peek().ok_or(tr!("Open a mask source first"))?;
        save_project_copy(path, || session.export())?;
        self.mask.set(None);
        self.focus_paper.set(true);
        Ok(tr!("Mask copy saved and verified").into())
    }
}

fn on_off(enabled: bool) -> &'static str {
    if enabled { tr!("on") } else { tr!("off") }
}

pub(super) fn panel(
    editor: Rc<Editor>,
    session: Rc<Session>,
    choose: Rc<dyn Fn(FileAction)>,
) -> Element {
    let info = session.clone();
    let state = session.clone();
    let step = |forward: bool| {
        let inspect = session.clone();
        let busy = editor.busy.clone();
        let act = session.clone();
        let message = editor.message.clone();
        button(if forward {
            tr!("Next mask")
        } else {
            tr!("Previous mask")
        })
        .disabled(Prop::compute(move || {
            let i = inspect.index.get();
            busy.get()
                || inspect.read(MaskCopy::is_modified)
                || inspect.neighbor(i, forward).is_none()
        }))
        .on_click(move || {
            if let Err(error) = act.step(forward) {
                message.set(error);
            }
        })
        .into_element()
    };
    let history = |redo: bool| {
        let busy = editor.busy.clone();
        let inspect = session.clone();
        let act = session.clone();
        button(if redo {
            tr!("Redo mask")
        } else {
            tr!("Undo mask")
        })
        .disabled(Prop::compute(move || {
            busy.get() || !inspect.read(|c| if redo { c.can_redo() } else { c.can_undo() })
        }))
        .on_click(move || act.history(redo))
        .into_element()
    };
    let flip_busy = editor.busy.clone();
    let flip = session.clone();
    // A portal may open before the frame applies a pending focus request.
    // Remount the control so the request cannot target a now-disabled button.
    let toggle = dynamic(move || {
        let caption = flip.clone();
        let action = flip.clone();
        let control = button(Prop::compute(move || {
            if caption.read(MaskCopy::enabled) {
                tr!("Disable mask")
            } else {
                tr!("Enable mask")
            }
            .to_string()
        }))
        .disabled(flip_busy.clone())
        .on_click(move || action.toggle())
        .into_element();
        vec![if flip_busy.get() {
            control
        } else {
            control.autofocus().focus_when(flip.focus_toggle.clone())
        }]
    });
    let save_busy = editor.busy.clone();
    let save_modified = session.clone();
    let save = editor.clone();
    let back_busy = editor.busy.clone();
    let caption = session.clone();
    let back = editor.clone();
    let message = editor.message.clone();
    column((
        Spoken(label(translated!("Edit mask in copy · {}", "Editar máscara en copia · {}", session.file)).single_line(true)),
        Spoken(label(tr!("Mask edits have no crash recovery. The source file is never changed.")).small()),
        Spoken(label(Prop::compute(move || {
            let i = info.index.get();
            let l = &info.layers[i];
            translated!(
                "{} of {} · {} · {}", "{} de {} · {} · {}",
                i + 1,
                info.layers.len(),
                l.board_name,
                if l.name.trim().is_empty() { tr!("Unnamed layer") } else { &l.name }
            )
        }))
        .single_line(true)
        .live(accesskit::Live::Polite)),
        Spoken(label(Prop::compute(move || {
            let original = state.layers[state.index.get()].enabled;
            translated!(
                "Mask {} in this copy · {} in source", "Máscara en esta copia: {} · En el origen: {}",
                on_off(state.read(MaskCopy::enabled)),
                on_off(original)
            )
        }))
        .single_line(true)
        .live(accesskit::Live::Polite)),
        row((
            step(false),
            step(true),
            toggle,
            history(false),
            history(true),
        ))
        .style(toolbar_style)
        .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap),
        Spoken(label(tr!("One vector mask per copy. Undo changes to switch layers. Preview in the web editor.")).small()),
        row((
            button(tr!("Save Copy…"))
                .disabled(Prop::compute(move || {
                    save_busy.get() || !save_modified.read(MaskCopy::is_modified)
                }))
                .on_click(move || save.choose(FileAction::SaveMask, true, &*choose)),
            button(Prop::compute(move || {
                if caption.confirm.get() {
                    tr!("Discard & Return")
                } else {
                    tr!("Back to drawing")
                }
                .to_string()
            }))
            .disabled(Prop::compute(move || back_busy.get()))
            .on_click(move || back.leave_mask(true)),
        ))
        .style(toolbar_style),
        Spoken(label(Prop::compute(move || message.get()))
            .small()
            .single_line(true)
            .live(accesskit::Live::Polite)),
    ))
    .style(|s| {
        s.padding = taffy::Rect::length(12.);
        s.gap = taffy::Size::length(4.);
        s.min_size = taffy::Size::length(0.);
        s.flex_grow = 1.;
    })
    .into_element()
}
