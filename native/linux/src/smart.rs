use super::*;
use crossdraw_engine::{SmartObjectInfo, SmartPng, list_smart_objects};

pub(super) struct Session {
    layers: Vec<SmartObjectInfo>,
    index: Signal<usize>,
    copy: RefCell<SmartPng>,
    preview: RefCell<Vec<u8>>,
    revision: Signal<u64>,
    confirm: Signal<bool>,
    focus_replace: Signal<bool>,
    message: Signal<String>,
    file: String,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

fn preview(copy: &SmartPng) -> Vec<u8> {
    // The engine validates each source on open and keeps straight alpha for export.
    let mut rgba = copy.rgba().expect("validated embedded PNG");
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for c in &mut pixel[..3] {
            *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
        }
    }
    rgba
}

impl Session {
    pub(super) fn modified(&self) -> bool {
        self.revision.get();
        self.copy.borrow().is_modified()
    }

    fn refresh(&self) {
        self.preview.replace(preview(&self.copy.borrow()));
        self.confirm.set(false);
        self.revision.update(|v| v + 1);
        self.message.set(if self.modified() {
            tr!("Save a copy to keep all image changes").into()
        } else {
            tr!("Images match the original").into()
        });
        // The button that advanced history or switched layers can now be disabled.
        self.focus_replace.set(true);
    }

    pub(super) fn step(&self, forward: bool) {
        let n = self.index.peek();
        let next = if forward { n + 1 } else { n.saturating_sub(1) };
        if next == n || next >= self.layers.len() {
            return;
        }
        self.copy
            .borrow_mut()
            .select(next)
            .expect("listed smart object");
        self.index.set(next);
        self.refresh();
    }

    pub(super) fn history(&self, redo: bool) {
        let changed = {
            let mut copy = self.copy.borrow_mut();
            if redo { copy.redo() } else { copy.undo() }
        };
        if changed {
            self.refresh();
        }
    }

    fn draw(&self, cx: &mut PaintCx<'_>) {
        self.revision.get();
        let (width, height) = self.copy.borrow().size();
        let Size { w, h } = cx.size();
        let scale = (w / width as f32).min(h / height as f32);
        if scale <= 0. {
            return;
        }
        let (iw, ih) = (width as f32 * scale, height as f32 * scale);
        let area = Rect {
            x: (w - iw) / 2.,
            y: (h - ih) / 2.,
            w: iw,
            h: ih,
        };
        cx.push_clip(area);
        for row in 0..(ih / 12.).ceil() as usize {
            for col in 0..(iw / 12.).ceil() as usize {
                let v = if (row + col) % 2 == 0 { 184 } else { 224 };
                cx.fill_rect(
                    Rect {
                        x: area.x + col as f32 * 12.,
                        y: area.y + row as f32 * 12.,
                        w: 12.,
                        h: 12.,
                    },
                    Color::from_rgba8(v, v, v, 255),
                );
            }
        }
        let rgba = self.preview.borrow();
        cx.draw_pixmap(
            PixmapRef::from_bytes(&rgba, width, height).expect("embedded RGBA dimensions"),
            area,
        );
        cx.pop_clip();
    }
}

impl Editor {
    pub(super) fn start_smart(&self, path: &Path) -> Result<String, String> {
        let source = read_project(path)?;
        let layers = list_smart_objects(&source)?;
        let first = layers.first().ok_or(tr!(
            "No editable embedded PNGs on unlocked static sRGB boards."
        ))?;
        let copy = SmartPng::open(&source, &first.layer_id)?;
        self.paper.set(Rect::default());
        self.smart.set(Some(Rc::new(Session {
            layers,
            index: signal(0),
            preview: RefCell::new(preview(&copy)),
            copy: RefCell::new(copy),
            revision: signal(0),
            confirm: signal(false),
            focus_replace: signal(false),
            message: self.message.clone(),
            file: path
                .file_name()
                .expect("regular file")
                .to_string_lossy()
                .into_owned(),
        })));
        Ok(
            tr!("Choose a PNG with matching dimensions. Undo and Redo affect only this image.")
                .into(),
        )
    }

    pub(super) fn replace_png(&self, path: &Path) -> Result<String, String> {
        let session = self.smart.peek().expect("image editor");
        let png = read_project(path)?;
        if !session.copy.borrow_mut().replace_png(&png)? {
            return Ok(tr!("Identical pixels. Image history is unchanged.").into());
        }
        session.refresh();
        Ok(session.message.peek())
    }

    pub(super) fn save_smart(&self, path: &Path) -> Result<String, String> {
        let session = self.smart.peek().expect("image editor");
        save_project_copy(path, || session.copy.borrow().export())?;
        self.smart.set(None);
        self.focus_paper.set(true);
        Ok(tr!("Image copy saved and verified").into())
    }

    pub(super) fn leave_smart(&self, discard: bool) {
        if self.busy.peek() {
            self.message.set(tr!("Finish the file dialog first").into());
            return;
        }
        let s = self.smart.peek().expect("image editor");
        if s.modified() && !(discard && s.confirm.peek()) {
            s.confirm.set(true);
            self.message.set(
                tr!("Save a copy or choose Discard & Return to lose all image changes.").into(),
            );
            return;
        }
        self.smart.set(None);
        self.focus_paper.set(true);
        self.notice(tr!("Returned to drawing"));
    }
}

pub(super) fn panel(
    editor: Rc<Editor>,
    session: Rc<Session>,
    choose: Rc<dyn Fn(FileAction)>,
) -> Element {
    let step = |forward| {
        let inspect = session.clone();
        let busy = editor.busy.clone();
        let act = session.clone();
        button(if forward {
            tr!("Next image")
        } else {
            tr!("Previous image")
        })
        .disabled(Prop::compute(move || {
            busy.get()
                || if forward {
                    inspect.index.get() + 1 == inspect.layers.len()
                } else {
                    inspect.index.get() == 0
                }
        }))
        .on_click(move || act.step(forward))
    };
    let history = |redo| {
        let inspect = session.clone();
        let busy = editor.busy.clone();
        let act = session.clone();
        button(if redo {
            tr!("Redo image")
        } else {
            tr!("Undo image")
        })
        .disabled(Prop::compute(move || {
            inspect.revision.get();
            busy.get()
                || if redo {
                    !inspect.copy.borrow().can_redo()
                } else {
                    !inspect.copy.borrow().can_undo()
                }
        }))
        .on_click(move || act.history(redo))
    };
    let replace = editor.clone();
    let open = choose.clone();
    let primary = session.focus_replace.clone();
    let pick = dynamic(move || {
        let e = replace.clone();
        let choose = open.clone();
        let busy = e.busy.get();
        let button = button(tr!("Replace PNG…"))
            .disabled(busy)
            .on_click(move || e.choose(FileAction::ReplacePng, true, &*choose))
            .into_element();
        vec![if busy {
            button
        } else {
            button.autofocus().focus_when(primary.clone())
        }]
    });
    let title = session.clone();
    let info = session.clone();
    let image = session.clone();
    let save = editor.clone();
    let busy = editor.busy.clone();
    let source = session.clone();
    let confirm = session.confirm.clone();
    let back = editor.clone();
    let message = editor.message.clone();
    column((
        Spoken(
            label(Prop::compute(move || {
                let state = if title.modified() {
                    tr!("Unsaved edits")
                } else {
                    tr!("Embedded PNGs")
                };
                format!("{state} · {}", title.file)
            }))
            .single_line(true),
        ),
        Spoken(
            label(Prop::compute(move || {
                let n = info.index.get();
                let l = &info.layers[n];
                format!(
                    "{} / {} · {} × {} px · {} · {}",
                    n + 1,
                    info.layers.len(),
                    l.width,
                    l.height,
                    l.board_name,
                    if l.name.trim().is_empty() {
                        tr!("Unnamed layer")
                    } else {
                        &l.name
                    }
                )
            }))
            .single_line(true)
            .live(accesskit::Live::Polite),
        ),
        swatch(tr!("Embedded PNG preview"), move |cx| image.draw(cx)).style(|s| {
            s.flex_grow = 1.;
            s.min_size = taffy::Size::length(0.);
        }),
        Spoken(
            label(tr!(
                "Source pixels before filters and warps. Image edits have no crash recovery."
            ))
            .small(),
        ),
        row((step(false), step(true), pick)).style(toolbar_style),
        row((
            history(false),
            history(true),
            button(tr!("Save Copy…"))
                .disabled(Prop::compute(move || busy.get() || !source.modified()))
                .on_click(move || save.choose(FileAction::SaveSmart, true, &*choose)),
            button(Prop::compute(move || {
                if confirm.get() {
                    tr!("Discard & Return")
                } else {
                    tr!("Back to drawing")
                }
                .to_owned()
            }))
            .disabled(editor.busy.clone())
            .on_click(move || back.leave_smart(true)),
        ))
        .style(toolbar_style)
        .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap),
        Spoken(
            label(Prop::compute(move || message.get()))
                .small()
                .live(accesskit::Live::Polite),
        ),
    ))
    .style(|s| {
        s.padding = taffy::Rect::length(12.);
        s.gap = taffy::Size::length(4.);
        s.min_size = taffy::Size::length(0.);
        s.flex_grow = 1.;
    })
    .into_element()
}
