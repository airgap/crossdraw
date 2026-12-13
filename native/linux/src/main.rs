mod tablet;

use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
};

use crossdraw_engine::Drawing;
use gravitas_ui::{
    app::{App, WindowOptions},
    element::{Element, Prop},
    event::{Event, Key, KeyEvent, MouseButton, NamedKey},
    geometry::{Point, Rect, Size},
    paint::PaintCx,
    portal::{FileChooser, FileFilter, OpenOptions, PortalError, SaveOptions},
    reactive::{Signal, signal},
    widget::{EventCx, Widget},
    widgets::{button, column, label, row, toggle},
};
use tiny_skia::PixmapRef;
use wayland_client::Connection;

#[derive(Clone, Copy, PartialEq)]
enum Input {
    Pointer,
    Pen(u32),
    Eraser(u32),
}

#[derive(Clone, Copy, PartialEq)]
enum Discard {
    Open,
    Close,
}

#[derive(Clone, Copy, PartialEq)]
enum FileAction {
    Open,
    Save,
}

struct Editor {
    drawing: RefCell<Drawing>,
    owner: Cell<Option<Input>>,
    paper: Cell<Rect>,
    origin: Cell<Point>,
    revision: Signal<u64>,
    message: Signal<String>,
    dirty: Cell<bool>,
    busy: Signal<bool>,
    eraser: Signal<bool>,
    discard: Signal<Option<Discard>>,
}

impl Editor {
    fn new(drawing: Drawing) -> Rc<Self> {
        let message = format!("{} × {}", drawing.width(), drawing.height());
        Rc::new(Self {
            drawing: RefCell::new(drawing),
            owner: Cell::new(None),
            paper: Cell::default(),
            origin: Cell::default(),
            revision: signal(0),
            message: signal(message),
            dirty: Cell::new(false),
            busy: signal(false),
            eraser: signal(false),
            discard: signal(None),
        })
    }

    fn refresh(&self) {
        if self.discard.peek().is_some() {
            self.discard.set(None);
            self.message.set("Unsaved edits".into());
        }
        self.revision.update(|n| n + 1);
    }

    fn sample(&self, source: Input, p: Point, pressure: f32, start: bool) {
        if self.busy.peek() || pressure <= 0.0 {
            return;
        }
        let rect = self.paper.get();
        if start {
            if self.owner.get().is_some() || !rect.contains(p) {
                return;
            }
            self.owner.set(Some(source));
        } else if self.owner.get() != Some(source) {
            return;
        }
        if !rect.contains(p) {
            self.finish(source, false);
            return;
        }
        let mut d = self.drawing.borrow_mut();
        let x = ((p.x - rect.x) * d.width() as f32 / rect.w).clamp(0., (d.width() - 1) as f32);
        let y = ((p.y - rect.y) * d.height() as f32 / rect.h).clamp(0., (d.height() - 1) as f32);
        if start {
            if self.eraser.peek() || matches!(source, Input::Eraser(_)) {
                d.begin_erase(x, y);
            } else {
                d.begin(x, y, pressure);
            }
        } else {
            d.push(x, y, pressure);
        }
        drop(d);
        self.refresh();
    }

    fn finish(&self, source: Input, cancel: bool) {
        if self.owner.get() != Some(source) {
            return;
        }
        self.owner.set(None);
        if cancel {
            self.drawing.borrow_mut().cancel();
        } else {
            let mut drawing = self.drawing.borrow_mut();
            let before = drawing.revision();
            if !drawing.end() {
                self.message
                    .set("Drawing limit reached. Stroke discarded.".into());
            } else if drawing.revision() != before {
                self.dirty.set(true);
                self.message.set("Unsaved edits".into());
            }
        }
        self.refresh();
    }

    fn cancel(&self) {
        if let Some(source) = self.owner.get() {
            self.finish(source, true)
        }
    }

    fn history(&self, redo: bool) {
        if self.busy.peek() {
            return;
        }
        if self.owner.get().is_some() {
            if !redo {
                self.cancel();
            }
            return;
        }
        let changed = if redo {
            self.drawing.borrow_mut().redo()
        } else {
            self.drawing.borrow_mut().undo()
        };
        if changed {
            self.dirty.set(true);
            self.message.set("Unsaved edits".into());
            self.refresh();
        }
    }

    fn may_discard(&self, intent: Discard, button: bool) -> bool {
        if self.busy.peek() || self.owner.get().is_some() {
            return false;
        }
        if !self.dirty.get() || (button && self.discard.peek() == Some(intent)) {
            return true;
        }
        self.message
            .set("Save a copy or press Esc to cancel".into());
        self.discard.set(Some(intent));
        false
    }

    fn choose(&self, action: FileAction, button: bool, show: &dyn Fn(FileAction)) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        if action == FileAction::Open && !self.may_discard(Discard::Open, button) {
            return;
        }
        self.discard.set(None);
        self.busy.set(true);
        show(action);
    }

    fn chosen(&self, action: FileAction, result: Result<Option<PathBuf>, PortalError>) {
        self.busy.set(false);
        let verb = match action {
            FileAction::Open => "Open",
            FileAction::Save => "Save",
        };
        let result = result.map_err(|e| e.to_string()).and_then(|path| {
            let Some(path) = path else {
                return Ok(format!("{verb} cancelled"));
            };
            let message = match action {
                FileAction::Open => {
                    let drawing = open(&path)?;
                    let message = format!("Opened {} × {}", drawing.width(), drawing.height());
                    self.drawing.replace(drawing);
                    // Ignore contact until paint has computed bounds for the new page.
                    self.paper.set(Rect::default());
                    self.refresh();
                    message
                }
                FileAction::Save => {
                    write_copy(&path, &self.drawing.borrow())?;
                    "Copy saved and verified".into()
                }
            };
            self.dirty.set(false);
            Ok(message)
        });
        let status = result.unwrap_or_else(|e| format!("{verb} failed — {e}"));
        self.message.set(if self.dirty.get() {
            format!("Unsaved edits · {status}")
        } else {
            status
        });
    }
}

struct Paper(Rc<Editor>);

impl Widget for Paper {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::Canvas
    }
    fn focusable(&self) -> bool {
        true
    }
    fn access(&self, node: &mut accesskit::Node) {
        node.set_label("Drawing")
    }
    fn paint(&mut self, cx: &mut PaintCx<'_>) {
        self.0.revision.get();
        let d = self.0.drawing.borrow();
        let Size { w, h } = cx.size();
        let scale = ((w - 16.) / d.width() as f32)
            .min((h - 16.) / d.height() as f32)
            .max(0.);
        let pw = d.width() as f32 * scale;
        let ph = d.height() as f32 * scale;
        let bounds = Rect {
            x: (w - pw) * 0.5,
            y: (h - ph) * 0.5,
            w: pw,
            h: ph,
        };
        self.0.paper.set(bounds);
        cx.fill_rect(Rect { x: 0., y: 0., w, h }, cx.skin().colors.background);
        if scale > 0. {
            let pixels = PixmapRef::from_bytes(d.pixels(), d.width(), d.height())
                .expect("engine RGBA dimensions");
            cx.draw_pixmap(pixels, bounds);
        }
    }
    fn event(&mut self, cx: &mut EventCx<'_>, event: &Event) {
        let position = cx.widget_rect();
        self.0.origin.set(Point {
            x: position.x,
            y: position.y,
        });
        match *event {
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: true,
            } => {
                self.0.sample(Input::Pointer, pos, 0.5, true);
                if self.0.owner.get() == Some(Input::Pointer) {
                    cx.request_focus();
                    cx.capture_pointer();
                }
            }
            Event::PointerMove { pos } => self.0.sample(Input::Pointer, pos, 0.5, false),
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: false,
            } => {
                self.0.sample(Input::Pointer, pos, 0.5, false);
                self.0.finish(Input::Pointer, false);
                cx.release_pointer();
            }
            Event::PointerLeave => {
                self.0.finish(Input::Pointer, true);
                cx.release_pointer();
            }
            Event::FocusOut => {
                self.0.cancel();
                cx.release_pointer();
            }
            _ => {}
        }
    }
}

struct Shortcuts {
    editor: Rc<Editor>,
    choose: Rc<dyn Fn(FileAction)>,
}

impl Widget for Shortcuts {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::GenericContainer
    }
    fn key_capture(&mut self, e: &KeyEvent, _: accesskit::Role) -> bool {
        if !e.pressed {
            return false;
        }
        let m = e.modifiers;
        if e.key == Key::Named(NamedKey::Escape) {
            self.editor.cancel();
            if self.editor.discard.peek().is_some() {
                self.editor.discard.set(None);
                self.editor.message.set("Unsaved edits".into());
            }
            return true;
        }
        if m.alt || m.logo {
            return false;
        }
        if !m.ctrl {
            match e.key {
                Key::Char('e' | 'E') => self.editor.eraser.set(true),
                Key::Char('b' | 'B') => self.editor.eraser.set(false),
                _ => return false,
            }
            return true;
        }
        match e.key {
            Key::Char('z' | 'Z') => self.editor.history(m.shift),
            Key::Char('y' | 'Y') => self.editor.history(true),
            Key::Char('s' | 'S') if !e.repeat => {
                self.editor.choose(FileAction::Save, false, &*self.choose)
            }
            Key::Char('o' | 'O') if !e.repeat => {
                self.editor.choose(FileAction::Open, false, &*self.choose)
            }
            _ => return false,
        }
        true
    }
}

fn view(editor: Rc<Editor>, choose: Rc<dyn Fn(FileAction)>, quit: impl Fn() + 'static) -> Element {
    let history = |redo: bool| {
        let inspect = editor.clone();
        let action = editor.clone();
        button(if redo { "Redo" } else { "Undo" })
            .disabled(Prop::compute(move || {
                inspect.revision.get();
                let d = inspect.drawing.borrow();
                inspect.busy.get() || if redo { !d.can_redo() } else { !d.can_undo() }
            }))
            .on_click(move || action.history(redo))
    };
    let disabled = || {
        let state = editor.clone();
        Prop::compute(move || {
            state.revision.get();
            state.busy.get() || state.owner.get().is_some()
        })
    };
    let file_button = |action| {
        let state = editor.clone();
        let choose = choose.clone();
        move || state.choose(action, true, &*choose)
    };
    let closing = editor.clone();
    let opening = editor.discard.clone();
    let discard = editor.discard.clone();
    let toolbar = row((
        history(false),
        history(true),
        label("Eraser"),
        toggle("Erase whole strokes", editor.eraser.clone()),
        button(Prop::compute(move || {
            if opening.get() == Some(Discard::Open) {
                "Discard & Open…"
            } else {
                "Open…"
            }
            .to_owned()
        }))
        .disabled(disabled())
        .on_click(file_button(FileAction::Open)),
        button("Save Copy…")
            .disabled(disabled())
            .on_click(file_button(FileAction::Save)),
        button(Prop::compute(move || {
            if discard.get() == Some(Discard::Close) {
                "Discard & Close".to_owned()
            } else {
                "Close".to_owned()
            }
        }))
        .disabled(disabled())
        .on_click(move || {
            if closing.may_discard(Discard::Close, true) {
                quit()
            }
        }),
    ))
    .style(|s| {
        s.gap = taffy::Size::length(8.);
        s.padding = taffy::Rect::length(10.);
        s.align_items = taffy::AlignItems::CENTER;
        s.flex_shrink = 0.;
    });
    let status = label(editor.message.clone())
        .small()
        .single_line(true)
        .live(accesskit::Live::Polite);
    // Window decorations can change the surface-relative origin at focus time.
    let paper = Element::new(Paper(editor.clone()))
        .autofocus()
        .style(|s| s.flex_grow = 1.);
    Element::new(Shortcuts { editor, choose })
        .children((column((paper, toolbar, status)).style(|s| s.flex_grow = 1.),))
}

fn write_copy(path: &Path, d: &Drawing) -> Result<(), String> {
    let bytes = d.encode()?;
    let parent = path.parent().ok_or("Missing destination folder")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    file.write_all(&bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    // Publish only a complete, reopenable drawing. Never unlink a path another writer could own.
    let saved = Drawing::decode(&read_project(file.path())?)?;
    if saved.width() != d.width() || saved.height() != d.height() || saved.pixels() != d.pixels() {
        return Err("Reopened copy did not match the drawing".into());
    }
    file.persist_noclobber(path)
        .map_err(|e| e.error.to_string())?;
    if read_project(path)? != bytes {
        return Err("Saved copy differs from the encoded project".into());
    }
    Ok(())
}

fn read_project(path: &Path) -> Result<Vec<u8>, String> {
    // Opening a named pipe must not block the UI before the type check.
    let source = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|e| e.to_string())?;
    let metadata = source.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() {
        return Err("Select a regular .crow file".into());
    }
    const LIMIT: u64 = 16 * 1024 * 1024;
    if metadata.len() > LIMIT {
        return Err("Drawing exceeds the 16 MiB file limit".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    source
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("Drawing exceeds the 16 MiB file limit".into());
    }
    Ok(bytes)
}

fn open(path: &Path) -> Result<Drawing, String> {
    Drawing::decode(&read_project(path)?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let drawing = match (args.next(), args.next()) {
        (None, None) => Drawing::new(1024, 768)?,
        (Some(path), None) => open(Path::new(&path))?,
        _ => return Err("Usage: crossdraw-linux [drawing.crow]".into()),
    };
    let editor = Editor::new(drawing);
    let conn = Connection::connect_to_env()?;
    let mut app = App::with_connection(conn.clone())?;
    let ui = app.ui();
    let window = Rc::new(Cell::new(None));
    let choose = Rc::new({
        let state = editor.clone();
        let ui = ui.clone();
        let window = window.clone();
        move |action| {
            let state = state.clone();
            let filters = vec![FileFilter {
                name: "Crossdraw".into(),
                globs: vec!["*.crow".into()],
                ..Default::default()
            }];
            let window = window.get().expect("mounted window");
            let portal = FileChooser::session();
            match action {
                FileAction::Open => portal.open_for_window(
                    &ui,
                    window,
                    OpenOptions {
                        title: "Open a Crossdraw drawing".into(),
                        filters,
                        ..Default::default()
                    },
                    move |result| {
                        state.chosen(
                            action,
                            result.and_then(|paths| match paths {
                                Some(mut paths) if paths.len() == 1 => Ok(paths.pop()),
                                Some(_) => Err(PortalError::Failed),
                                None => Ok(None),
                            }),
                        )
                    },
                ),
                FileAction::Save => portal.save_for_window(
                    &ui,
                    window,
                    SaveOptions {
                        title: "Save a new Crossdraw copy".into(),
                        current_name: Some("Drawing.crow".into()),
                        filters,
                        ..Default::default()
                    },
                    move |result| state.chosen(action, result),
                ),
            }
        }
    });
    let id = ui.open_window(
        WindowOptions {
            title: "Crossdraw".into(),
            app_id: "app.crossdraw.inkpreview".into(),
            size: Size { w: 1040., h: 844. },
            min_size: Some(Size { w: 640., h: 400. }),
            placement: None,
            fit: None,
            resize_edges: true,
        },
        {
            let state = editor.clone();
            let ui = ui.clone();
            move || view(state, choose, move || ui.quit())
        },
    );
    window.set(Some(id));
    ui.on_close_request(id, {
        let editor = editor.clone();
        move || editor.may_discard(Discard::Close, false)
    });
    let activity = ui.surface_activity(id);
    let mut focused = false;
    let mut queue = conn.new_event_queue();
    let mut tablets = tablet::Tablets::new(editor.clone());
    conn.display().get_registry(&queue.handle(), ());
    loop {
        app.dispatch(None)?;
        if app.is_done() {
            break;
        }
        queue.dispatch_pending(&mut tablets)?;
        let active = activity.peek().keyboard_focused;
        if focused && !active {
            editor.cancel()
        }
        focused = active;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gravitas_ui::{event::Modifiers, testing::Harness};
    fn canvas() -> (Rc<Editor>, Harness) {
        let editor = Editor::new(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let mut ui = Harness::new(Size { w: 800., h: 540. }, 1., move || {
            view(mounted, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected close")
            })
        });
        ui.frame();
        (editor, ui)
    }

    #[test]
    fn tablet_origin_uses_the_window_content_offset() {
        let state = Editor::new(Drawing::new(320, 240).unwrap());
        let mounted = state.clone();
        let mut ui = Harness::new(Size { w: 800., h: 600. }, 1., move || {
            column((
                label("Window").single_line(true),
                view(mounted, Rc::new(|_| {}), || {}).style(|s| s.flex_grow = 1.),
            ))
        });
        ui.frame();
        let bounds = ui.find("Drawing");
        assert!(bounds.y > 0.);
        assert_eq!(state.origin.get().y, bounds.y);
    }

    #[test]
    fn pointer_history_keys_and_toolbar() {
        let (state, mut h) = canvas();
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        let start = Point { x: 175., y: 122. };
        h.pointer_move(start);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point { x: 543., y: 244. });
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        let ink = state.drawing.borrow().pixels().to_vec();
        assert!(ink.iter().any(|&c| c < 128));
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.key(Key::Char('z'), ctrl);
        h.frame();
        assert!(state.drawing.borrow().pixels().iter().all(|&c| c == 255));
        h.key(
            Key::Char('z'),
            Modifiers {
                shift: true,
                ..ctrl
            },
        );
        h.frame();
        assert_eq!(state.drawing.borrow().pixels(), ink);
        let undo = h.find("Undo");
        h.click(Point {
            x: undo.x + undo.w * 0.5,
            y: undo.y + undo.h * 0.5,
        });
        h.frame();
        assert!(state.drawing.borrow().can_redo());
        h.key(Key::Char('y'), ctrl);
        h.frame();
        assert_eq!(state.drawing.borrow().pixels(), ink);
    }

    #[test]
    fn undo_during_contact_cancels_only_the_live_stroke() {
        let (state, mut h) = canvas();
        h.click(Point { x: 175., y: 122. });
        h.frame();
        let previous = state.drawing.borrow().pixels().to_vec();
        assert!(state.drawing.borrow().can_undo());
        h.pointer_move(Point { x: 220., y: 245. });
        h.pointer_button(MouseButton::Left, true);
        assert_ne!(state.drawing.borrow().pixels(), previous);
        h.key(
            Key::Char('z'),
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        h.pointer_move(Point { x: 280., y: 270. });
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        assert_eq!(state.drawing.borrow().pixels(), previous);
        assert!(state.drawing.borrow().can_undo());
        assert!(!state.drawing.borrow().can_redo());
    }

    #[test]
    fn surface_leave_without_release_cancels_live_ink() {
        let (state, mut h) = canvas();
        h.pointer_move(Point { x: 175., y: 122. });
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point { x: 200., y: 220. });
        h.frame();
        assert!(state.drawing.borrow().pixels().iter().any(|&p| p < 255));
        h.pointer_leave();
        h.pointer_move(Point { x: 400., y: 300. });
        h.frame();
        assert!(state.owner.get().is_none());
        assert!(state.drawing.borrow().pixels().iter().all(|&p| p == 255));
        assert!(!state.dirty.get());
    }

    #[test]
    fn partial_write_never_publishes_an_incomplete_copy() {
        const BOUNDED: &str = "CROSSDRAW_TEST_FILE_LIMIT";
        if std::env::var_os(BOUNDED).is_none() {
            // Limit only the child test so other writers keep their normal file limits.
            let child = std::process::Command::new("bash")
                .args(["-ec", r#"trap '' XFSZ; ulimit -f 1; exec "$1" --exact tests::partial_write_never_publishes_an_incomplete_copy --nocapture"#, "test"])
                .arg(std::env::current_exe().unwrap())
                .env(BOUNDED, "1")
                .output().unwrap();
            std::io::stdout().write_all(&child.stdout).unwrap();
            std::io::stderr().write_all(&child.stderr).unwrap();
            assert!(child.status.success());
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("copy.crow");
        let mut drawing = Drawing::new(160, 80).unwrap();
        drawing.begin(10., 10., 0.5);
        for i in 11..140 {
            drawing.push(i as f32, 10., 0.5);
        }
        assert!(drawing.end());
        assert!(drawing.encode().unwrap().len() > 1024);
        let failure = write_copy(&path, &drawing).unwrap_err();
        eprintln!("Bounded write failed as expected — {failure}");
        assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
        assert!(drawing.can_undo());
    }

    #[test]
    fn stroke_limit_keeps_saved_drawing_clean() {
        let mut drawing = Drawing::new(32, 32).unwrap();
        for _ in 0..1024 {
            drawing.begin(4., 5., 0.5);
            assert!(drawing.end());
        }
        let editor = Editor::new(drawing);
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 32.,
            h: 32.,
        });
        let pixels = editor.drawing.borrow().pixels().to_vec();
        editor.sample(Input::Pointer, Point { x: 14., y: 17. }, 0.8, true);
        editor.finish(Input::Pointer, false);
        assert!(!editor.dirty.get());
        assert_eq!(editor.drawing.borrow().pixels(), pixels);
        assert!(editor.message.peek().contains("limit"));
    }

    #[test]
    fn save_copy_reopens_exact_ink_and_rejects_collisions() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("ink.crow");
        let mut ink = Drawing::new(320, 240).unwrap();
        ink.begin(90., 80., 0.25);
        ink.push(144., 103., 0.9);
        ink.end();
        write_copy(&path, &ink).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut loaded = open(&path).unwrap();
        assert_eq!(ink.pixels(), loaded.pixels());
        assert!(loaded.undo());
        assert!(write_copy(&path, &loaded).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn native_eraser_keys_toggle_and_misses_preserve_history() {
        let (state, mut h) = canvas();
        let start = Point { x: 220., y: 160. };
        let toggle = h.find("Erase whole strokes");
        h.click(Point {
            x: toggle.x + toggle.w / 2.,
            y: toggle.y + toggle.h / 2.,
        });
        assert!(state.eraser.peek());
        h.click(start);
        assert!(!state.dirty.get());
        assert!(!state.drawing.borrow().can_undo());

        h.key(Key::Char('b'), Modifiers::default());
        h.pointer_move(start);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point { x: 500., y: 160. });
        h.pointer_button(MouseButton::Left, false);
        let ink = state.drawing.borrow().pixels().to_vec();
        assert!(ink.iter().any(|&b| b < 128));
        h.key(Key::Char('e'), Modifiers::default());
        h.click(Point { x: 401., y: 160. });
        assert!(state.drawing.borrow().pixels().iter().all(|&b| b == 255));
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.key(Key::Char('z'), ctrl);
        assert_eq!(state.drawing.borrow().pixels(), ink);
        h.click(Point { x: 220., y: 250. });
        assert!(state.drawing.borrow().can_redo());
        h.key(Key::Char('y'), ctrl);
        assert!(state.drawing.borrow().pixels().iter().all(|&b| b == 255));
    }

    #[test]
    fn discard_requires_confirmation_for_the_requested_action() {
        let (state, mut h) = canvas();
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.click(Point { x: 220., y: 160. });
        h.key(Key::Char('o'), ctrl);
        h.frame();
        h.find("Discard & Open…");
        assert!(!state.may_discard(Discard::Close, true));
        h.frame();
        h.find("Discard & Close");
        h.key(Key::Char('o'), ctrl);
        h.key(Key::Char('o'), ctrl);
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.frame();
        h.find("Open…");
        assert!(state.dirty.get());
        assert!(state.discard.peek().is_none());
        assert!(state.drawing.borrow().can_undo());
    }

    #[test]
    fn cancelled_or_failed_chooser_keeps_ink_and_history_until_successful_open() {
        let editor = Editor::new(Drawing::new(320, 240).unwrap());
        let mounted = editor.clone();
        let request = Rc::new(Cell::new(None));
        let seen = request.clone();
        let mut h = Harness::new(Size { w: 640., h: 400. }, 1., move || {
            view(
                mounted,
                Rc::new(move |action| seen.set(Some(action))),
                || panic!("unexpected close"),
            )
        });
        h.frame();
        h.click(Point { x: 220., y: 160. });
        h.click(Point { x: 280., y: 170. });
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        h.key(Key::Char('z'), ctrl);
        let ink = editor.drawing.borrow().pixels().to_vec();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("input.crow");
        std::fs::write(&path, b"truncated").unwrap();
        for result in [Ok(None), Err(PortalError::Failed), Ok(Some(path.clone()))] {
            h.key(Key::Char('o'), ctrl);
            h.frame();
            let confirm = h.find("Discard & Open…");
            assert!(request.get().is_none());
            h.click(Point {
                x: confirm.x + confirm.w / 2.,
                y: confirm.y + confirm.h / 2.,
            });
            assert!(request.take() == Some(FileAction::Open));
            assert!(editor.busy.peek());
            h.key(Key::Char('s'), ctrl);
            h.key(Key::Char('z'), ctrl);
            h.click(Point { x: 290., y: 195. });
            assert!(!editor.may_discard(Discard::Close, true));
            assert!(request.get().is_none());
            editor.chosen(FileAction::Open, result);
            assert!(!editor.busy.peek());
            assert!(editor.dirty.get());
            assert_eq!(editor.drawing.borrow().pixels(), ink);
            assert!(editor.drawing.borrow().can_redo());
            assert!(editor.drawing.borrow().can_undo());
        }
        assert!(editor.message.peek().contains("Open failed"));
        for result in [Ok(None), Ok(Some(path.clone()))] {
            h.key(Key::Char('s'), ctrl);
            assert!(request.take() == Some(FileAction::Save));
            editor.chosen(FileAction::Save, result);
            assert!(editor.dirty.get());
            assert_eq!(std::fs::read(&path).unwrap(), b"truncated");
        }
        let copy = tmp.path().join("copy.crow");
        h.key(Key::Char('s'), ctrl);
        assert!(request.take() == Some(FileAction::Save));
        editor.chosen(FileAction::Save, Ok(Some(copy.clone())));
        assert!(!editor.dirty.get());
        assert!(editor.message.peek().contains("verified"));
        assert_eq!(open(&copy).unwrap().pixels(), ink);

        let other = Drawing::new(160, 100).unwrap();
        std::fs::write(&path, other.encode().unwrap()).unwrap();
        h.key(Key::Char('o'), ctrl);
        assert!(request.take() == Some(FileAction::Open));
        editor.chosen(FileAction::Open, Ok(Some(path)));
        h.frame();
        assert_eq!(editor.drawing.borrow().pixels(), other.pixels());
        assert!(!editor.drawing.borrow().can_undo());
        assert!(!editor.drawing.borrow().can_redo());
        assert!(!editor.dirty.get());
        assert_eq!(editor.paper.get().w / editor.paper.get().h, 1.6);
    }

    #[test]
    fn rejects_oversize_and_nonregular_input_before_decoding() {
        let tmp = tempfile::tempdir().unwrap();
        let huge = tmp.path().join("huge.crow");
        File::create(&huge)
            .unwrap()
            .set_len(16 * 1024 * 1024 + 1)
            .unwrap();
        assert!(read_project(&huge).unwrap_err().contains("16 MiB"));
        let pipe = tmp.path().join("pipe.crow");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(read_project(&pipe).unwrap_err().contains("regular"));
    }
}
