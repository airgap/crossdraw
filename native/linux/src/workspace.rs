use super::{Editor, toolbar_style};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    widgets::{button, column, dynamic, row, scroll_view},
};
use std::rc::Rc;

use gravitas_ui::reactive::{Signal, signal};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Rail {
    #[default]
    Off,
    Left,
    Right,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    pub layers_left: bool,
    pub rail: Rail,
    pub tools_top: bool,
}

pub(super) struct Workspace {
    pub layout: Signal<Layout>,
    path: PathBuf,
    error: std::cell::RefCell<Option<String>>,
}

fn load(path: &Path) -> Result<Layout, String> {
    // A FIFO planted at the path would otherwise block startup and a symlink could point anywhere
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Layout::default()),
        Err(e) => return Err(e.to_string()),
        Ok(file) => file,
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > 4096 {
        return Err(translated!(
            "Invalid workspace file",
            "Archivo de espacio de trabajo no válido"
        ));
    }
    serde_json::from_reader(file.take(4097)).map_err(|e| e.to_string())
}

impl Workspace {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("workspace.json");
        let (layout, error) = match load(&path) {
            Ok(layout) => (layout, None),
            Err(e) => (
                Layout::default(),
                Some(translated!(
                    "Workspace layout could not be read {e}",
                    "No se pudo leer el diseño del espacio de trabajo {e}"
                )),
            ),
        };
        Self {
            layout: signal(layout),
            path,
            error: std::cell::RefCell::new(error),
        }
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub fn save(&self, layout: Layout) -> Result<(), String> {
        // Overwriting would silently discard a file the user may prefer to repair by hand
        if self.error.borrow().is_some() {
            return Err(translated!(
                "Reset the workspace layout before saving",
                "Restablece el diseño del espacio de trabajo antes de guardar"
            ));
        }
        if load(&self.path)? != self.layout.peek() {
            return Err(translated!(
                "Workspace changed on disk. Reopen the app or reset the layout.",
                "El diseño cambió en disco. Abre la aplicación de nuevo o restablece el diseño."
            ));
        }
        self.write(layout)
    }

    pub fn reset(&self) -> Result<(), String> {
        self.write(Layout::default())?;
        self.error.take();
        Ok(())
    }

    fn write(&self, layout: Layout) -> Result<(), String> {
        let parent = self.path.parent().expect("state directory");
        let run = || -> std::io::Result<()> {
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            serde_json::to_writer(&mut file, &layout)?;
            file.as_file().sync_all()?;
            // Renaming replaces a symlink itself so its target is never written through
            file.persist(&self.path)?;
            Ok(())
        };
        run().map_err(|e| {
            translated!(
                "Could not save the workspace layout {e}",
                "No se pudo guardar el diseño del espacio de trabajo {e}"
            )
        })?;
        self.layout.set(layout);
        Ok(())
    }
}

impl Editor {
    pub(super) fn open_workspace(&self) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        self.tools.set(Some(super::transform::Mode::Workspace));
        if let Some(error) = self.workspace.error() {
            self.notice(&error);
        }
    }

    fn dock(&self, change: Option<fn(&mut Layout)>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let result = if let Some(change) = change {
            let mut layout = self.workspace.layout.peek();
            change(&mut layout);
            self.workspace.save(layout)
        } else {
            self.workspace.reset()
        };
        match result {
            Ok(()) => self.notice(tr!("Workspace saved")),
            Err(error) => self.notice(&error),
        }
    }
}

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    let option = |name: fn(Layout) -> &'static str, change: fn(&mut Layout)| {
        let layout = editor.workspace.layout.clone();
        let state = editor.clone();
        button(Prop::compute(move || name(layout.get()).to_owned()))
            .disabled(editor.busy.clone())
            .on_click(move || state.dock(Some(change)))
            .into_element()
    };
    let reset = editor.clone();
    row((
        option(
            |l| {
                if l.layers_left {
                    tr!("Layers left")
                } else {
                    tr!("Layers right")
                }
            },
            |l| l.layers_left = !l.layers_left,
        )
        .focus_when(true)
        .tooltip(tr!("Switch the side of the Layers panel")),
        option(
            |l| {
                if l.tools_top {
                    tr!("Tools top")
                } else {
                    tr!("Tools bottom")
                }
            },
            |l| l.tools_top = !l.tools_top,
        )
        .tooltip(tr!("Switch the toolbar between top and bottom")),
        option(
            |l| match l.rail {
                Rail::Off => tr!("Rail off"),
                Rail::Left => tr!("Rail left"),
                Rail::Right => tr!("Rail right"),
            },
            |l| {
                l.rail = match l.rail {
                    Rail::Off => Rail::Left,
                    Rail::Left => Rail::Right,
                    Rail::Right => Rail::Off,
                }
            },
        )
        .tooltip(tr!("Cycle the thumb rail through left, right and off")),
        button(tr!("Reset layout"))
            .disabled(editor.busy.clone())
            .on_click(move || reset.dock(None)),
    ))
    .style(toolbar_style)
    .into_element()
}

pub(super) fn rail(editor: Rc<Editor>) -> Element {
    dynamic(move || {
        if editor.workspace.layout.get().rail == Rail::Off {
            return Vec::new();
        }
        let command = |text: &'static str, run: fn(&Editor)| {
            let state = editor.clone();
            button(text)
                .disabled(editor.busy.clone())
                .on_click(move || {
                    if !state.busy.peek() && state.owner.get().is_none() {
                        run(&state);
                    }
                })
                .into_element()
                .style(|s| s.min_size.height = taffy::LengthPercentageAuto::length(40.))
        };
        let buttons = column((
            command(tr!("Size +"), |e| {
                e.diameter.update(|d| (d.round() + 1.).min(64.))
            }),
            command(tr!("Size −"), |e| {
                e.diameter.update(|d| (d.round() - 1.).max(1.))
            }),
            command(tr!("Zoom +"), |e| e.zoom(1.25, None)),
            command(tr!("Zoom −"), |e| e.zoom(0.8, None)),
            command(tr!("Fit view"), |e| e.zoom(0., None)),
        ))
        .style(|s| {
            s.gap = taffy::Size::length(6.);
            s.padding = taffy::Rect::length(6.);
        });
        vec![
            scroll_view(tr!("Thumb rail"), buttons)
                .into_element()
                .style(|s| {
                    s.flex_grow = 1.;
                    s.size.width = taffy::Dimension::length(116.);
                }),
        ]
    })
    .style(|s| s.flex_shrink = 0.)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::CString, fs, os::unix::ffi::OsStrExt};

    const CUSTOM: Layout = Layout {
        layers_left: true,
        rail: Rail::Right,
        tools_top: true,
    };

    #[test]
    fn missing_file_uses_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let w = Workspace::new(dir.path());
        assert!(w.error().is_none());
        assert!(w.layout.peek() == Layout::default());
        assert!(!dir.path().join("workspace.json").exists());
    }

    #[test]
    fn save_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let w = Workspace::new(dir.path());
        w.save(CUSTOM).unwrap();
        assert!(w.layout.peek() == CUSTOM);
        assert_eq!(
            fs::read_to_string(dir.path().join("workspace.json")).unwrap(),
            r#"{"layers_left":true,"rail":"right","tools_top":true}"#
        );
        let again = Workspace::new(dir.path());
        assert!(again.error().is_none());
        assert!(again.layout.peek() == CUSTOM);
    }

    #[test]
    fn failed_save_keeps_signal() {
        let dir = tempfile::tempdir().unwrap();
        let w = Workspace::new(&dir.path().join("missing"));
        assert!(w.save(CUSTOM).is_err());
        assert!(w.layout.peek() == Layout::default());
    }

    #[test]
    fn invalid_settings_survive_until_reset() {
        let cases = [
            r#"{"layers_left":true,"rail":"off","tools_top":false,"extra":1}"#.to_owned(),
            r#"{"layers_left":true,"rail":"up","tools_top":false}"#.to_owned(),
            r#"{"rail":"left"}"#.to_owned(),
            "{".to_owned(),
            format!("{}{{}}", " ".repeat(5000)),
        ];
        for text in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("workspace.json");
            fs::write(&path, &text).unwrap();
            let w = Workspace::new(dir.path());
            assert!(w.error().is_some());
            assert!(w.layout.peek() == Layout::default());
            assert!(w.save(CUSTOM).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            w.reset().unwrap();
            assert!(w.error().is_none());
            w.save(CUSTOM).unwrap();
            assert!(Workspace::new(dir.path()).layout.peek() == CUSTOM);
        }
    }

    #[test]
    fn external_changes_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let w = Workspace::new(dir.path());
        let path = dir.path().join("workspace.json");
        for changed in [serde_json::to_vec(&CUSTOM).unwrap(), b"{".to_vec()] {
            fs::write(&path, &changed).unwrap();
            assert!(w.save(Layout::default()).is_err());
            assert_eq!(fs::read(&path).unwrap(), changed);
            assert!(w.layout.peek() == Layout::default());
        }
    }

    #[test]
    fn refuses_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        fs::create_dir(&path).unwrap();
        let w = Workspace::new(dir.path());
        assert!(w.error().is_some());
        assert!(w.reset().is_err());
        assert!(w.error().is_some());
        assert!(path.is_dir());
    }

    #[test]
    fn refuses_fifo_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let c = CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(Workspace::new(dir.path()).error().is_some());
    }

    #[test]
    fn refuses_symlink_and_reset_spares_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        let target = dir.path().join("elsewhere");
        let text = r#"{"layers_left":true,"rail":"left","tools_top":false}"#;
        fs::write(&target, text).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        let w = Workspace::new(dir.path());
        assert!(w.error().is_some());
        w.reset().unwrap();
        assert!(!path.is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), text);
    }
    fn press(h: &mut gravitas_ui::testing::Harness, name: &str) {
        let r = h.find(name);
        h.click(gravitas_ui::geometry::Point {
            x: r.x + r.w * 0.5,
            y: r.y + r.h * 0.5,
        });
        h.frame();
    }

    fn open_workspace(e: &std::rc::Rc<crate::Editor>) -> gravitas_ui::testing::Harness {
        let editor = e.clone();
        let mut h = gravitas_ui::testing::Harness::new(
            gravitas_ui::geometry::Size { w: 800., h: 590. },
            1.,
            move || {
                crate::view(
                    editor,
                    std::rc::Rc::new(|_| panic!("unexpected chooser")),
                    || panic!("unexpected quit"),
                )
            },
        );
        h.frame();
        e.open_workspace();
        h.frame();
        h
    }

    #[test]
    fn docking_returns_focus_to_paper_on_escape_and_done_and_persists() {
        use gravitas_ui::event::{Key, Modifiers, NamedKey};
        let (dir, e) = crate::test_editor(crossdraw_engine::Drawing::new(128, 96).unwrap());
        let mut h = open_workspace(&e);
        assert_eq!(h.focused_name().as_deref(), Some("Layers right"));
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Layers left"));
        h.key(Key::Named(NamedKey::Tab), Modifiers::default());
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Tools bottom"));
        h.key(Key::Named(NamedKey::Space), Modifiers::default());
        h.frame();
        // The relabelled button must keep focus so keyboard users do not lose their place
        assert_eq!(h.focused_name().as_deref(), Some("Tools top"));
        let l = e.workspace.layout.peek();
        assert!(l.layers_left && l.tools_top);
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.frame();
        assert!(e.tools.peek().is_none());
        // Focus left on a vanished button would strand the keyboard outside the canvas
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        e.open_workspace();
        h.frame();
        press(&mut h, "Done");
        assert!(e.tools.peek().is_none());
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        drop(h);
        drop(e);
        // Relaunching proves the click saved without an explicit save step
        let e = crate::Editor::launch(dir.path(), None).unwrap();
        let l = e.workspace.layout.peek();
        assert!(l.layers_left && l.tools_top);
    }

    #[test]
    fn rail_keyboard_focus_survives_repeated_adjustments() {
        use gravitas_ui::event::{Key, Modifiers, NamedKey};
        let (_dir, e) = crate::test_editor(crossdraw_engine::Drawing::new(128, 96).unwrap());
        let mut h = open_workspace(&e);
        press(&mut h, "Rail off");
        press(&mut h, "Done");
        let key = |h: &mut gravitas_ui::testing::Harness, k| {
            h.key(Key::Named(k), Modifiers::default());
            h.frame();
        };
        key(&mut h, NamedKey::Tab);
        assert_eq!(h.focused_name().as_deref(), Some("Thumb rail"));
        key(&mut h, NamedKey::Tab);
        assert_eq!(h.focused_name().as_deref(), Some("Size +"));
        let d = e.diameter.peek();
        for step in 1..=3 {
            key(&mut h, NamedKey::Enter);
            assert_eq!(h.focused_name().as_deref(), Some("Size +"));
            assert_eq!(e.diameter.peek(), d + f64::from(step));
        }
        assert!(!e.dirty.get());
    }

    #[test]
    fn docking_anchors_paper_and_rail_never_edits_or_overrides_pen() {
        let (_dir, e) = crate::test_editor(crossdraw_engine::Drawing::new(128, 96).unwrap());
        let mut h = open_workspace(&e);
        let pixels = e.drawing.borrow().pixels().to_vec();
        let anchor = |e: &crate::Editor| {
            let (p, o) = (e.paper.get(), e.origin.get());
            (p.x, p.y, p.w, o)
        };
        e.toggle_layers();
        h.frame();
        let (dx, dy, w, o0) = anchor(&e);
        press(&mut h, "Layers right");
        press(&mut h, "Tools bottom");
        let (dx1, dy1, w1, o1) = anchor(&e);
        // A stale origin would map pen samples to the old canvas position after docking
        assert!(o1.x > o0.x && o1.y > o0.y);
        let canvas = h.find("Drawing");
        assert_eq!((o1.x, o1.y), (canvas.x, canvas.y));
        assert!((dx1 - dx).abs() < 0.01 && (dy1 - dy).abs() < 0.01 && (w1 - w).abs() < 0.01);
        press(&mut h, "Rail off");
        assert!(matches!(e.workspace.layout.peek().rail, Rail::Left));
        let d0 = e.diameter.peek();
        press(&mut h, "Size +");
        assert!(e.diameter.peek() > d0);
        press(&mut h, "Size −");
        assert!((e.diameter.peek() - d0).abs() < 0.001);
        let fit = e.paper.get().w;
        press(&mut h, "Zoom +");
        assert!(e.paper.get().w > fit);
        press(&mut h, "Fit view");
        assert!((e.paper.get().w - fit).abs() < 0.01);
        // Moving chrome mid stroke would shift the paper under the pen and bend the line
        press(&mut h, "Done");
        let pen = crate::Input::Pen(1);
        let p = e.paper.get();
        e.sample(
            pen,
            gravitas_ui::geometry::Point {
                x: p.x + p.w * 0.5,
                y: p.y + p.h * 0.5,
            },
            0.65,
            true,
        );
        assert!(e.owner.get() == Some(pen));
        e.open_workspace();
        assert!(e.tools.peek().is_none());
        e.dock(Some(|l| l.rail = Rail::Off));
        press(&mut h, "Size +");
        assert!(matches!(e.workspace.layout.peek().rail, Rail::Left));
        assert!((e.diameter.peek() - d0).abs() < 0.001);
        assert!(e.owner.get() == Some(pen));
        e.finish(pen, true);
        e.open_workspace();
        h.frame();
        press(&mut h, "Rail left");
        assert!(matches!(e.workspace.layout.peek().rail, Rail::Right));
        press(&mut h, "Rail right");
        assert!(matches!(e.workspace.layout.peek().rail, Rail::Off));
        // Layout chores must not cost the user an undo step or an unsaved marker
        let d = e.drawing.borrow();
        assert_eq!(d.pixels(), &pixels[..]);
        assert!(!e.dirty.get() && !d.can_undo());
    }
}
