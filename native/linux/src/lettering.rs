use super::*;
use crossdraw_engine::{Lettering, TextLayerInfo, list_text_layers};
use gravitas_ui::{text_doc::TextDoc, widgets::text_area};

pub(super) struct Session {
    source: Vec<u8>,
    file: String,
    layers: Vec<TextLayerInfo>,
    index: Signal<usize>,
    pub(super) doc: TextDoc,
    confirm: Signal<Option<u64>>,
    pub(super) focus_back: Signal<bool>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        // Reopening the same bytes starts a fresh text history.
        std::ptr::eq(self, other)
    }
}

impl Session {
    fn neighbor(&self, index: usize, forward: bool) -> Option<usize> {
        if forward {
            (index + 1 < self.layers.len()).then_some(index + 1)
        } else {
            index.checked_sub(1)
        }
    }

    fn step(&self, forward: bool) {
        let index = self.index.peek();
        if self.doc.modified().peek() {
            return;
        }
        let Some(next) = self.neighbor(index, forward) else {
            return;
        };
        self.doc.reset(&self.layers[next].text, None);
        self.index.set(next);
        self.confirm.set(None);
    }

    fn confirming(&self) -> bool {
        self.confirm.get() == Some(self.doc.revision().get())
    }

    fn export(&self) -> Result<Vec<u8>, String> {
        let layer = &self.layers[self.index.peek()];
        let mut edit = Lettering::open(&self.source, &layer.board_id, &layer.layer_id)?;
        edit.select(0..edit.text().len())?;
        if !edit.replace_selection(&self.doc.text(0..self.doc.len()))? {
            return Err("Change the lettering before saving a copy".into());
        }
        edit.export()
    }
}

impl Editor {
    pub(super) fn start_lettering(&self, path: &Path) -> Result<String, String> {
        let source = read_project(path)?;
        let layers = list_text_layers(&source)?;
        let first = layers.first().ok_or("No editable text layers. Check layer locks, character styles, length or animation in the web editor.")?;
        let doc = TextDoc::new(&first.text);
        self.lettering.set(Some(Rc::new(Session {
            source,
            file: path
                .file_name()
                .expect("regular file")
                .to_string_lossy()
                .into_owned(),
            layers,
            index: signal(0),
            doc,
            confirm: signal(None),
            focus_back: signal(false),
        })));
        Ok("The original file and your open drawing stay unchanged.".into())
    }

    pub(super) fn leave_lettering(&self, confirm: bool) {
        if self.busy.peek() {
            return;
        }
        let session = self.lettering.peek().expect("lettering view");
        if session.doc.modified().peek() && !(confirm && session.confirming()) {
            session.confirm.set(Some(session.doc.revision().peek()));
            self.message
                .set("Save a copy or choose Discard text to return to your drawing.".into());
            return;
        }
        self.lettering.set(None);
        self.focus_paper.set(true);
        self.notice("Returned to drawing");
    }

    pub(super) fn save_lettering(&self, path: &Path) -> Result<String, String> {
        let session = self
            .lettering
            .peek()
            .ok_or("Open a lettering source first")?;
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("crow"))
        {
            return Err("Choose a new filename ending in .crow".into());
        }
        let bytes = session.export()?;
        publish_copy(path, &bytes, |temp| {
            if read_project(temp)? != bytes {
                return Err("Lettering file failed verification".into());
            }
            Ok(())
        })?;
        self.lettering.set(None);
        self.focus_paper.set(true);
        Ok("Lettering copy saved and verified".into())
    }
}

pub(super) fn panel(
    editor: Rc<Editor>,
    session: Rc<Session>,
    choose: Rc<dyn Fn(FileAction)>,
) -> Element {
    let info = session.clone();
    let step = |forward: bool| {
        let inspect = session.clone();
        let busy = editor.busy.clone();
        let modified = session.doc.modified();
        let act = session.clone();
        button(if forward { "Next" } else { "Prev" })
            .disabled(Prop::compute(move || {
                let i = inspect.index.get();
                busy.get() || modified.get() || inspect.neighbor(i, forward).is_none()
            }))
            .on_click(move || act.step(forward))
            .into_element()
    };
    let history = |redo: bool| {
        let busy = editor.busy.clone();
        let able = if redo {
            session.doc.can_redo()
        } else {
            session.doc.can_undo()
        };
        let doc = session.doc.clone();
        button(if redo { "Redo text" } else { "Undo text" })
            .disabled(Prop::compute(move || busy.get() || !able.get()))
            .on_click(move || {
                if redo {
                    doc.redo();
                } else {
                    doc.undo();
                }
            })
            .into_element()
    };
    let save_busy = editor.busy.clone();
    let save_modified = session.doc.modified();
    let save = editor.clone();
    let back_busy = editor.busy.clone();
    let caption = session.clone();
    let back = editor.clone();
    let focus_back = session.focus_back.clone();
    let message = editor.message.clone();
    let truncated = editor.message.clone();
    column((
        label(format!("Edit lettering in copy · {}", session.file)).single_line(true),
        label("Text edits have no crash recovery. Esc moves focus to the controls.").small(),
        label(Prop::compute(move || {
            let i = info.index.get();
            let l = &info.layers[i];
            format!("{} of {} · {} · {}", i + 1, info.layers.len(), l.board_name, l.name)
        }))
        .single_line(true),
        row((step(false), step(true), history(false), history(true))).style(toolbar_style),
        text_area(session.doc.clone())
            .label("Layer text")
            .read_only(editor.busy.clone())
            .wrap(true)
            .on_input_truncated(move || truncated.set("Pasted text was truncated. Undo and use shorter text.".into()))
            .into_element()
            .autofocus()
            .style(|s| {
                s.flex_grow = 1.;
                s.min_size.height = taffy::LengthPercentageAuto::length(84.);
                s.flex_basis = taffy::Dimension::length(0.);
            }),
        label("One layer per copy. Undo changes to switch layers. Preview typography in the web editor.").small(),
        row((
            button("Save Copy…")
                .disabled(Prop::compute(move || save_busy.get() || !save_modified.get()))
                .on_click(move || save.choose(FileAction::SaveLettering, true, &*choose)),
            button(Prop::compute(move || {
                if caption.confirming() { "Discard text" } else { "Back to drawing" }.to_string()
            }))
            .disabled(Prop::compute(move || back_busy.get()))
            .on_click(move || back.leave_lettering(true))
            .into_element().focus_when(focus_back),
        )).style(toolbar_style),
        label(Prop::compute(move || message.get()))
            .small()
            .single_line(true)
            .live(accesskit::Live::Polite),
    ))
    .style(|s| {
        s.padding = taffy::Rect::length(12.);
        s.gap = taffy::Size::length(4.);
        s.min_size = taffy::Size::length(0.);
        s.flex_grow = 1.;
    })
    .into_element()
}
