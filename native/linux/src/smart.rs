use super::*;
use crossdraw_engine::{
    SmartObjectInfo, SmartPng, linked_png_rgba, list_linked_pngs, list_smart_objects,
    refresh_linked_png,
};

struct Linked {
    names: Vec<String>,
    source: Vec<u8>,
    steps: Vec<(usize, Vec<u8>)>,
    cursor: usize,
}

impl Linked {
    fn current(&self) -> &[u8] {
        if self.cursor == 0 {
            &self.source
        } else {
            &self.steps[self.cursor - 1].1
        }
    }

    fn refresh(&mut self, n: usize, layer: &SmartObjectInfo, path: &Path) -> Result<bool, String> {
        let name = &self.names[n];
        if path.file_name().and_then(|s| s.to_str()) != Some(name) {
            return Err(translated!(
                "Choose the PNG named {name}.",
                "Elige el PNG llamado {name}."
            ));
        }
        let png = read_project(path)?;
        let next =
            refresh_linked_png(self.current(), &layer.layer_id, name, &png).map_err(|e| {
                let (width, height) = (layer.width, layer.height);
                if e == format!("The PNG must be {width}×{height} pixels to match the smart object")
                {
                    translated!(
                        "Choose a {width} × {height} PNG.",
                        "Elige un PNG de {width} × {height} píxeles."
                    )
                } else {
                    locale::edit_error(&e).to_owned()
                }
            })?;
        if next == self.current() {
            return Ok(false);
        }
        // A link refresh changes both the cached pixels and file digest. Keep them atomic.
        if self.cursor >= 24 || (self.cursor + 1) * next.len() > 32 * 1024 * 1024 {
            return Err(tr!("Refresh history full. Save a copy before continuing.").into());
        }
        self.steps.truncate(self.cursor);
        self.steps.push((n, next));
        self.cursor += 1;
        Ok(true)
    }
}

enum Images {
    Embedded(SmartPng),
    Linked(Linked),
}

impl Images {
    fn rgba(&self, layer: &SmartObjectInfo) -> Result<Vec<u8>, String> {
        match self {
            Self::Embedded(png) => png.rgba(),
            Self::Linked(l) => linked_png_rgba(l.current(), &layer.layer_id),
        }
    }
    fn export(&self) -> Result<Vec<u8>, String> {
        match self {
            Self::Embedded(png) => png.export(),
            Self::Linked(l) => Ok(l.current().to_vec()),
        }
    }
    fn can_travel(&self, redo: bool) -> bool {
        match self {
            Self::Embedded(png) => {
                if redo {
                    png.can_redo()
                } else {
                    png.can_undo()
                }
            }
            Self::Linked(l) => {
                if redo {
                    l.cursor < l.steps.len()
                } else {
                    l.cursor > 0
                }
            }
        }
    }
}

pub(super) struct Session {
    layers: Vec<SmartObjectInfo>,
    index: Signal<usize>,
    copy: RefCell<Images>,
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

fn preview(mut rgba: Vec<u8>) -> Vec<u8> {
    // Only premultiply for display. Exports retain straight alpha.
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
        match &*self.copy.borrow() {
            Images::Embedded(png) => png.is_modified(),
            Images::Linked(l) => l.current() != l.source,
        }
    }

    fn refresh(&self) {
        let layer = &self.layers[self.index.peek()];
        self.preview.replace(preview(
            self.copy
                .borrow()
                .rgba(layer)
                .expect("validated image cache"),
        ));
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
        if let Images::Embedded(png) = &mut *self.copy.borrow_mut() {
            png.select(next).expect("listed smart object");
        }
        self.index.set(next);
        self.refresh();
    }

    pub(super) fn history(&self, redo: bool) {
        let changed = {
            let mut copy = self.copy.borrow_mut();
            if !copy.can_travel(redo) {
                return;
            }
            match &mut *copy {
                Images::Embedded(png) => {
                    if redo {
                        png.redo()
                    } else {
                        png.undo()
                    }
                }
                Images::Linked(l) => {
                    let i = if redo { l.cursor } else { l.cursor - 1 };
                    self.index.set(l.steps[i].0);
                    l.cursor = i + usize::from(redo);
                    true
                }
            }
        };
        if changed {
            self.refresh();
        }
    }

    fn draw(&self, cx: &mut PaintCx<'_>) {
        self.revision.get();
        let layer = &self.layers[self.index.get()];
        let (width, height) = (layer.width, layer.height);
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
            PixmapRef::from_bytes(&rgba, width, height).expect("validated RGBA dimensions"),
            area,
        );
        cx.pop_clip();
    }
}

impl Editor {
    pub(super) fn start_smart(&self, path: &Path, linked: bool) -> Result<String, String> {
        let source = read_project(path)?;
        let (layers, copy) = if linked {
            let (layers, names): (Vec<_>, Vec<_>) = list_linked_pngs(&source)?.into_iter().unzip();
            if layers.is_empty() {
                return Err(
                    tr!("No refreshable linked PNGs on unlocked static sRGB boards.").into(),
                );
            }
            (
                layers,
                Images::Linked(Linked {
                    source,
                    names,
                    steps: Vec::new(),
                    cursor: 0,
                }),
            )
        } else {
            let layers = list_smart_objects(&source)?;
            let first = layers.first().ok_or(tr!(
                "No editable embedded PNGs on unlocked static sRGB boards."
            ))?;
            let png = SmartPng::open(&source, &first.layer_id)?;
            (layers, Images::Embedded(png))
        };
        let image = preview(copy.rgba(&layers[0])?);
        self.paper.set(Rect::default());
        self.smart.set(Some(Rc::new(Session {
            layers,
            index: signal(0),
            preview: RefCell::new(image),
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
        Ok(if linked {
            tr!("Choose the named PNG. Undo and Redo follow refresh order.")
        } else {
            tr!("Choose a PNG with matching dimensions. Undo and Redo affect only this image.")
        }
        .into())
    }

    pub(super) fn replace_png(&self, path: &Path) -> Result<String, String> {
        let session = self.smart.peek().expect("image editor");
        match &mut *session.copy.borrow_mut() {
            Images::Embedded(copy) => {
                if !copy.replace_png(&read_project(path)?)? {
                    return Ok(tr!("Identical pixels. Image history is unchanged.").into());
                }
            }
            Images::Linked(l) => {
                let n = session.index.peek();
                if !l.refresh(n, &session.layers[n], path)? {
                    return Ok(tr!("Cached pixels and PNG digest already match.").into());
                }
            }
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
            busy.get() || !inspect.copy.borrow().can_travel(redo)
        }))
        .on_click(move || act.history(redo))
    };
    let linked = matches!(*session.copy.borrow(), Images::Linked(_));
    let replace = editor.clone();
    let open = choose.clone();
    let primary = session.focus_replace.clone();
    let pick = dynamic(move || {
        let e = replace.clone();
        let choose = open.clone();
        let busy = e.busy.get();
        let button = button(if linked {
            tr!("Refresh PNG…")
        } else {
            tr!("Replace PNG…")
        })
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
                } else if linked {
                    tr!("Linked PNGs")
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
                let name = match &*info.copy.borrow() {
                    Images::Embedded(_) => String::new(),
                    Images::Linked(l) => format!("{} · ", l.names[n]),
                };
                format!(
                    "{name}{} / {} · {} × {} px · {} · {}",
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
        swatch(
            if linked {
                tr!("Cached PNG preview")
            } else {
                tr!("Embedded PNG preview")
            },
            move |cx| image.draw(cx),
        )
        .style(|s| {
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
            button(tr!("Save copy & close…"))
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
