use super::*;
use crossdraw_engine::{Blend, LayerVisibility, VisibilityLayerInfo};
use gravitas_ui::widgets::{MenuItem, menu};

pub(super) struct Session {
    file: String,
    layers: Vec<VisibilityLayerInfo>,
    copy: RefCell<LayerVisibility>,
    index: Signal<usize>,
    revision: Signal<u64>,
    opacity: Signal<String>,
    jump: Signal<String>,
    confirm: Signal<bool>,
    focus_toggle: Signal<bool>,
    message: Signal<String>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Session {
    fn layer(&self) -> &VisibilityLayerInfo {
        &self.layers[self.index.peek()]
    }

    fn description(&self) -> String {
        let i = self.index.get();
        let layer = &self.layers[i];
        let mut names = vec![layer.board_name.as_str()];
        for depth in 1..=layer.path.len() {
            if let Some(parent) = self.layers[..=i]
                .iter()
                .rev()
                .find(|l| l.board_id == layer.board_id && l.path == layer.path[..depth])
            {
                names.push(if parent.name.trim().is_empty() {
                    tr!("Unnamed layer")
                } else {
                    &parent.name
                });
            }
        }
        translated!(
            "{} of {} · {}",
            "{} de {} · {}",
            i + 1,
            self.layers.len(),
            names.join(" › ")
        )
    }

    fn visible(&self) -> bool {
        self.revision.get();
        let l = self.layer();
        self.copy
            .borrow()
            .visible(&l.board_id, &l.path)
            .expect("listed layer")
    }

    fn stored(&self) -> Option<f64> {
        let l = self.layer();
        self.copy
            .borrow()
            .opacity(&l.board_id, &l.path)
            .expect("listed layer")
            .map(|opacity| {
                let percent = opacity * 100.;
                // Multiplying by 100 can add a trailing digit to a short decimal.
                let rounded = (percent * 1e12).round() / 1e12;
                if (percent - rounded).abs() <= f64::EPSILON * percent.abs() {
                    rounded
                } else {
                    percent
                }
            })
    }

    pub(super) fn pending(&self) -> bool {
        self.revision.get();
        self.stored()
            .is_some_and(|value| self.opacity.get() != value.to_string())
    }

    pub(super) fn can_save(&self, action: FileAction) -> bool {
        !self.pending() && (action == FileAction::SavePanel || self.copy.borrow().is_modified())
    }

    fn panel_copy(&self) -> Result<Vec<u8>, String> {
        self.copy
            .borrow()
            .panel_copy(&self.layer().board_id)
            .map_err(|e| locale::edit_error(&e).into())
    }

    fn reset_input(&self) {
        if let Some(value) = self.stored() {
            self.opacity.set(value.to_string());
        }
        self.confirm.set(false);
        self.focus_toggle.set(false);
        self.focus_toggle.set(true);
    }

    fn selected(&self, i: usize) {
        self.index.set(i);
        self.jump.set((i + 1).to_string());
        self.reset_input();
        self.report();
    }

    fn report(&self) {
        self.revision.update(|r| r + 1);
        self.message.set(if self.copy.borrow().is_modified() {
            tr!("Unsaved layer changes").into()
        } else {
            tr!("Layers match the original").into()
        });
    }

    fn step(&self, offset: isize) {
        if let Some(index) = self.index.peek().checked_add_signed(offset)
            && index < self.layers.len()
        {
            self.selected(index);
        }
    }

    fn go(&self) {
        let n = self.jump.peek().trim().parse::<usize>();
        match n {
            Ok(index) if index > 0 && index <= self.layers.len() => self.selected(index - 1),
            _ => self
                .message
                .set(tr!("Choose a layer number in the displayed range").into()),
        }
    }

    fn edit(&self, result: Result<bool, String>) {
        match result {
            Ok(_) => self.selected(self.index.peek()),
            Err(error) => self.message.set(error),
        }
    }

    fn toggle(&self) {
        let l = self.layer();
        let show = !self.visible();
        let result = self
            .copy
            .borrow_mut()
            .set_visible(&l.board_id, &l.path, show);
        self.edit(result);
    }

    fn movable(&self) -> bool {
        let l = &self.layers[self.index.get()];
        self.copy
            .borrow()
            .can_translate(&l.board_id, &l.path)
            .expect("listed layer")
    }

    fn position(&self) -> String {
        self.revision.get();
        let l = self.layer();
        let xy = self
            .copy
            .borrow()
            .position(&l.board_id, &l.path)
            .expect("listed layer");
        match xy {
            None => tr!("Position unavailable").into(),
            Some([x, y]) if !self.movable() => translated!(
                "Auto-layout · X {x} · Y {y}",
                "Diseño automático · X {x} · Y {y}"
            ),
            Some([x, y]) => translated!("Local X {x} · Y {y}", "X local {x} · Y {y}"),
        }
    }

    fn nudge(&self, key: NamedKey, shift: bool) {
        if self.pending() || !self.movable() {
            return;
        }
        let step = if shift { 10. } else { 1. };
        let (dx, dy) = match key {
            NamedKey::Left => (-step, 0.),
            NamedKey::Right => (step, 0.),
            NamedKey::Up => (0., -step),
            NamedKey::Down => (0., step),
            _ => unreachable!("directional nudge"),
        };
        let l = self.layer();
        let result = self
            .copy
            .borrow_mut()
            .translate(&l.board_id, &l.path, dx, dy);
        match result {
            Err(error) => self.message.set(locale::edit_error(&error).into()),
            Ok(false) => (),
            Ok(true) => {
                // Keep keyboard focus on the nudge control for repeated steps.
                self.confirm.set(false);
                self.report();
            }
        }
    }

    fn blend(&self) -> Option<Blend> {
        self.revision.get();
        let l = self.layer();
        self.copy
            .borrow()
            .blend_mode(&l.board_id, &l.path)
            .expect("listed layer")
    }

    fn set_blend(&self, mode: Blend) {
        let l = self.layer();
        let result = self
            .copy
            .borrow_mut()
            .set_blend_mode(&l.board_id, &l.path, mode);
        self.edit(result);
    }

    fn apply(&self) {
        if !self.pending() {
            return;
        }
        let text = self.opacity.peek().trim().replace(',', ".");
        let Some(value) = text.parse::<f64>().ok().filter(|v| {
            (0.0..=100.0).contains(v) && text.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        }) else {
            self.message
                .set(tr!("Enter an opacity from 0 to 100").into());
            return;
        };
        // Changing only whitespace or the decimal separator must preserve the exact source number.
        if self.stored() == Some(value) {
            self.selected(self.index.peek());
            return;
        }
        let l = self.layer();
        let result = self
            .copy
            .borrow_mut()
            .set_opacity(&l.board_id, &l.path, value / 100.);
        self.edit(result);
    }

    pub(super) fn history(&self, redo: bool) {
        if self.pending() {
            return;
        }
        let mut doc = self.copy.borrow_mut();
        let Some(layer) = doc.history_target(redo) else {
            return;
        };
        let index = self
            .layers
            .iter()
            .position(|l| l.board_id == layer.board_id && l.path == layer.path)
            .expect("history target belongs to the static layer list");
        if redo {
            doc.redo();
        } else {
            doc.undo();
        }
        drop(doc);
        self.selected(index);
    }
}

struct Nudges {
    session: Rc<Session>,
    busy: Signal<bool>,
}

impl Widget for Nudges {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::GenericContainer
    }

    fn key_capture(&mut self, e: &KeyEvent, focus: accesskit::Role) -> bool {
        let m = e.modifiers;
        if !e.pressed
            || m.ctrl
            || m.alt
            || m.logo
            || self.busy.peek()
            || focus != accesskit::Role::Button
        {
            return false;
        }
        let Key::Named(key @ (NamedKey::Left | NamedKey::Right | NamedKey::Up | NamedKey::Down)) =
            e.key
        else {
            return false;
        };
        // Each deliberate press gets a single Undo entry.
        if !e.repeat {
            self.session.nudge(key, m.shift);
        }
        true
    }
}

impl Editor {
    pub(super) fn start_layers(&self, path: &Path) -> Result<String, String> {
        let copy = LayerVisibility::open(&read_project(path)?)?;
        let layers = copy.layers();
        if layers.is_empty() {
            return Err(tr!("No editable layers on static boards").into());
        }
        let s = Rc::new(Session {
            file: path
                .file_name()
                .expect("regular file")
                .to_string_lossy()
                .into_owned(),
            layers,
            copy: RefCell::new(copy),
            index: signal(0),
            revision: signal(0),
            opacity: signal(String::new()),
            jump: signal("1".to_owned()),
            confirm: signal(false),
            focus_toggle: signal(false),
            message: self.message.clone(),
        });
        s.reset_input();
        self.paper.set(Rect::default());
        self.layer_copy.set(Some(s));
        Ok(tr!("The original file and your open drawing stay unchanged.").into())
    }

    pub(super) fn leave_layers(&self, button: bool) {
        if self.busy.peek() {
            self.message.set(tr!("Finish the file dialog first").into());
            return;
        }
        let s = self.layer_copy.peek().expect("layer copy view");
        if s.pending() {
            s.reset_input();
            self.message.set(tr!("Opacity input reset").into());
            return;
        }
        if s.copy.borrow().is_modified() && !(button && s.confirm.peek()) {
            s.confirm.set(true);
            self.message
                .set(tr!("Save a copy or choose Discard & Return to lose this change.").into());
            return;
        }
        self.layer_copy.set(None);
        self.focus_paper.set(true);
        self.notice(tr!("Returned to drawing"));
    }

    pub(super) fn save_layers(&self, path: &Path, action: FileAction) -> Result<String, String> {
        let s = self
            .layer_copy
            .peek()
            .ok_or(tr!("Open a layer source first"))?;
        if !s.can_save(action) {
            return Err(tr!("Apply a layer change before saving").into());
        }
        if action == FileAction::SavePanel {
            save_project_copy(path, || s.panel_copy())?;
            s.reset_input();
            return Ok(tr!("Panel copy saved. Use Edit lettering in copy on that file.").into());
        }
        save_project_copy(path, || s.copy.borrow().save())?;
        self.layer_copy.set(None);
        self.focus_paper.set(true);
        Ok(tr!("Layer copy saved and verified").into())
    }
}

pub(super) fn panel(
    editor: Rc<Editor>,
    session: Rc<Session>,
    choose: Rc<dyn Fn(FileAction)>,
) -> Element {
    let blocked = |check: fn(&Session) -> bool| {
        let s = session.clone();
        let busy = editor.busy.clone();
        Prop::compute(move || busy.get() || s.pending() || check(&s))
    };
    let wrap = |s: &mut taffy::Style| {
        s.gap = taffy::Size::length(6.);
        s.flex_wrap = taffy::FlexWrap::Wrap;
        s.align_items = taffy::AlignItems::CENTER;
    };
    let info = session.clone();
    let prev = session.clone();
    let next = session.clone();
    let go = session.clone();
    let jump_busy = editor.busy.clone();
    let submit = session.clone();
    let flip = session.clone();
    let flip_busy = editor.busy.clone();
    let toggle = dynamic(move || {
        let label = flip.clone();
        let act = flip.clone();
        let pending = flip.clone();
        let busy = flip_busy.clone();
        let control = button(Prop::compute(move || {
            if label.visible() {
                tr!("Hide layer")
            } else {
                tr!("Show layer")
            }
            .to_string()
        }))
        .disabled(Prop::compute(move || busy.get() || pending.pending()))
        .on_click(move || act.toggle())
        .into_element();
        vec![if flip_busy.get() {
            control
        } else {
            control.autofocus().focus_when(flip.focus_toggle.clone())
        }]
    });
    let current = session.clone();
    let opacity_busy = editor.busy.clone();
    let opacity = dynamic(move || {
        current.index.get();
        if current.stored().is_none() {
            return vec![Spoken(label(tr!("No editable opacity on this layer"))).into_element()];
        }
        if opacity_busy.get() {
            return vec![];
        }
        let submit = current.clone();
        let apply = current.clone();
        let enabled = current.clone();
        let reset = current.clone();
        let changed = current.clone();
        vec![
            row((
                label(tr!("Opacity (%)")),
                SpokenField(
                    text_field(current.opacity.clone())
                        .label(tr!("Layer opacity (%)"))
                        .on_submit(move |_| submit.apply()),
                )
                .into_element()
                .style(|s| s.size.width = taffy::Dimension::length(119.)),
                button(tr!("Apply opacity"))
                    .disabled(Prop::compute(move || !enabled.pending()))
                    .on_click(move || apply.apply()),
                button(tr!("Reset input"))
                    .disabled(Prop::compute(move || !changed.pending()))
                    .on_click(move || {
                        reset.reset_input();
                        reset.message.set(tr!("Opacity input reset").into());
                    }),
            ))
            .style(wrap)
            .into_element(),
        ]
    });
    let pos = session.clone();
    let nudge = |name: &'static str, key: NamedKey| {
        let s = session.clone();
        button(name)
            .disabled(blocked(|s| !s.movable()))
            .on_click(move || s.nudge(key, false))
            .into_element()
            .tooltip(tr!(
                "Move in parent coordinates. Arrows move 1 unit, Shift+arrows move 10."
            ))
    };
    let blend = session.clone();
    let report = session.clone();
    let popup = signal(false);
    let trigger = popup.clone();
    let modes = raster::MODES
        .into_iter()
        .map(|m| {
            let act = session.clone();
            MenuItem::new(raster::blend_name(m), move || act.set_blend(m))
        })
        .collect();
    let undo = session.clone();
    let redo = session.clone();
    let save = editor.clone();
    let panel = editor.clone();
    let save_panel = choose.clone();
    let verify = session.clone();
    let back = editor.clone();
    let caption = session.clone();
    let message = editor.message.clone();
    column((
        Spoken(label(translated!("Edit layers in copy · {}", "Editar capas en copia · {}", session.file)).single_line(true)),
        Spoken(label(tr!("Static layers only. No preview or crash recovery. Your source file stays unchanged.")).small()),
        Spoken(label(Prop::compute(move || info.description())).single_line(true).live(accesskit::Live::Polite)),
        row((
            button(tr!("Previous layer")).disabled(blocked(|s| s.index.get()==0)).on_click(move || prev.step(-1)),
            button(tr!("Next layer")).disabled(blocked(|s| s.index.get()+1==s.layers.len())).on_click(move || next.step(1)),
            SpokenField(text_field(session.jump.clone()).label(tr!("Layer number")).on_submit(move |_| if !jump_busy.peek() && !submit.pending() { submit.go(); }))
                .into_element().style(|s| s.size.width=taffy::Dimension::length(72.)),
            button(tr!("Go")).disabled(blocked(|_| false)).on_click(move || go.go()),
            toggle,
        )).style(wrap),
        opacity,
        row((label(tr!("Blend")), column((
            button(Prop::compute(move||blend.blend().map(raster::blend_name).unwrap_or(tr!("Unavailable")).to_owned()))
            .disabled(blocked(|s|s.blend().is_none())).on_click(move||trigger.set(true)),
            menu(popup,modes)
        )), Spoken(label(Prop::compute(move || {
            let mode = report.blend().map(raster::blend_name).unwrap_or(tr!("Unavailable"));
            let v=report.stored().map(|o|format!("{o}%")).unwrap_or_else(||tr!("Unavailable").into());
            translated!("Current opacity {v} · {mode}", "Opacidad actual {v} · {mode}")
        })).small().single_line(true).live(accesskit::Live::Polite)))).style(wrap),
        Element::new(Nudges { session: session.clone(), busy: editor.busy.clone() }).children((
            nudge(tr!("Nudge left"),NamedKey::Left),
            nudge(tr!("Nudge right"),NamedKey::Right),
            nudge(tr!("Nudge up"),NamedKey::Up),
            nudge(tr!("Nudge down"),NamedKey::Down),
            Spoken(label(Prop::compute(move||pos.position())).small().single_line(true).live(accesskit::Live::Polite)),
        )).style(wrap),
        row((
            button(tr!("Undo")).disabled(blocked(|s| !s.copy.borrow().can_undo())).on_click(move || undo.history(false)),
            button(tr!("Redo")).disabled(blocked(|s| !s.copy.borrow().can_redo())).on_click(move || redo.history(true)),
            button(tr!("Save panel copy…")).disabled(blocked(|_|false)).on_click(move||{
                if let Err(e)=verify.panel_copy() {
                    verify.message.set(e);
                    return;
                }
                panel.choose(FileAction::SavePanel,true,&*save_panel)
            }).into_element().tooltip(tr!("Add a comic panel with lettering to this board in a separate copy.")),
            button(tr!("Save copy & close…")).disabled(blocked(|s| !s.copy.borrow().is_modified())).on_click(move || save.choose(FileAction::SaveLayers,true,&*choose)),
            button(Prop::compute(move || {
                if caption.confirm.get() && !caption.pending() { tr!("Discard & Return") } else { tr!("Back to drawing") }.to_string()
            })).disabled(blocked(|_| false)).on_click(move || back.leave_layers(true)),
        )).style(wrap),
        Spoken(label(Prop::compute(move || message.get())).small().single_line(true).live(accesskit::Live::Polite)),
    )).style(|s| {
        s.padding=taffy::Rect::length(12.);
        s.gap=taffy::Size::length(3.);
        s.min_size=taffy::Size::length(0.);
        s.flex_grow=1.;
    }).into_element()
}

#[test]
fn one_arrow_press_on_a_decimal_layer_adds_just_one_undo_entry() {
    let (dir, editor) = crate::test_editor(Drawing::new(1, 1).unwrap());
    let input = dir.path().join("decimal.crow");
    let mut source = LayerVisibility::open(include_bytes!("../../fixtures/masks.crow")).unwrap();
    let l = &source.layers()[0];
    source.translate(&l.board_id, &l.path, 0.1, 0.).unwrap();
    let bytes = source.save().unwrap();
    std::fs::write(&input, &bytes).unwrap();
    editor.start_layers(&input).unwrap();
    let mut buttons = Nudges {
        session: editor.layer_copy.peek().unwrap(),
        busy: editor.busy.clone(),
    };
    let mut event = KeyEvent {
        key: Key::Named(NamedKey::Right),
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
        text: None,
    };
    let focus = accesskit::Role::Button;
    assert!(buttons.key_capture(&event, focus));
    event.repeat = true;
    assert!(buttons.key_capture(&event, focus));
    let s = buttons.session.clone();
    assert_eq!(
        s.copy.borrow().position(&l.board_id, &l.path).unwrap(),
        Some([1.1, 0.])
    );
    s.history(false);
    assert!(!s.copy.borrow().can_undo());
    s.history(true);
    event.repeat = false;
    event.key = Key::Named(NamedKey::Left);
    assert!(buttons.key_capture(&event, focus));
    assert!(!s.can_save(FileAction::SaveLayers));
    assert_eq!(s.copy.borrow().save().unwrap(), bytes);
}
