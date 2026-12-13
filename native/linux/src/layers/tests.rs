use super::*;
use crate::{FileAction, Format, test_editor, view};
use gravitas_ui::{
    event::{Modifiers, MouseButton},
    geometry::{Point, Size},
    testing::Harness,
};

fn mount(e: &Rc<Editor>) -> Harness {
    let editor = e.clone();
    let mut h = Harness::new(Size { w: 640., h: 400. }, 1., move || {
        view(
            editor,
            Rc::new(|_| panic!("unexpected file request")),
            || panic!("unexpected quit"),
        )
    });
    h.frame();
    h.key(Key::Char('l'), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Ink layers"));
    h
}

fn click(h: &mut Harness, name: &str) {
    let r = h.find(name);
    assert!(
        r.x >= 0. && r.x + r.w <= h.size().w && r.y >= 0. && r.y + r.h <= h.size().h,
        "{name} {r:?}"
    );
    h.click(Point {
        x: r.x + r.w * 0.5,
        y: r.y + r.h * 0.5,
    });
    h.frame();
}

fn disabled(h: &mut Harness, name: &str) -> bool {
    h.access_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.role() == accesskit::Role::Button && n.label() == Some(name))
        .expect("button")
        .1
        .is_disabled()
}

fn ctrl(h: &mut Harness, key: Key) {
    h.key(
        key,
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    h.frame();
}

fn overlap() -> Drawing {
    let mut d = Drawing::new(128, 96).unwrap();
    for color in [0xb02340, 0x265ba0] {
        d.set_brush(color, 16.).unwrap();
        d.begin(61., 40., 1.);
        assert!(d.end());
    }
    d
}

#[test]
fn reorder_keeps_selected_identity_and_history_repaints_overlap() {
    let (_dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let original = e.drawing.borrow().pixels().to_vec();
    assert!(disabled(&mut h, "Move up"));
    click(&mut h, "Move up");
    assert!(!e.dirty.get());
    let second = h.find("1  Ink 1");
    let sample = |h: &mut Harness| {
        h.frame()
            .pixel((second.x + 36.) as u32, second.y as u32 - 2)
            .unwrap()
    };
    let rest = sample(&mut h);
    h.pointer_move(Point {
        x: second.x + 6.,
        y: second.y + 6.,
    });
    assert_ne!(sample(&mut h), rest);
    h.pointer_leave();
    assert_eq!(sample(&mut h), rest);
    click(&mut h, "1  Ink 1");
    assert_eq!(h.focused_name().as_deref(), Some("Ink layers"));
    assert!(disabled(&mut h, "Move down"));
    assert_eq!(e.layers.selected.peek(), Some(1));
    let id = e.layers.selected_id(&e.drawing.borrow()).unwrap();
    click(&mut h, "Move up");
    let raised = e.drawing.borrow().pixels().to_vec();
    assert_ne!(raised, original);
    assert_eq!(e.drawing.borrow().layer_id(1), Some(id.as_str()));
    assert_eq!(e.layers.selected.peek(), Some(0));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.layers.selected.peek(), Some(1));
    assert_eq!(e.drawing.borrow().pixels(), original);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(e.layers.selected.peek(), Some(0));
    assert_eq!(e.drawing.borrow().pixels(), raised);
    click(&mut h, "Hide");
    // Antialiased edges still blend with a lower layer, even for two identical shapes.
    let mut blue = Drawing::new(128, 96).unwrap();
    blue.set_brush(0x265ba0, 16.).unwrap();
    blue.begin(61., 40., 1.);
    assert!(blue.end());
    assert_eq!(e.drawing.borrow().pixels(), blue.pixels());
    h.find("Hidden");
    click(&mut h, "Show");
    assert_eq!(e.drawing.borrow().pixels(), raised);
    click(&mut h, "Move down");
    assert_eq!(e.drawing.borrow().pixels(), original);
    click(&mut h, "Hide Layers");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    click(&mut h, "Layers");
    assert_eq!(h.focused_name().as_deref(), Some("Ink layers"));
}

#[test]
fn visibility_order_and_deleted_stroke_history_recover_then_save_reopens() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let initial = e.drawing.borrow().pixels().to_vec();
    let id = e.layers.selected_id(&e.drawing.borrow()).unwrap();
    h.key(Key::Named(NamedKey::Space), Modifiers::default());
    h.frame();
    let hidden = e.drawing.borrow().pixels().to_vec();
    assert_ne!(hidden, initial);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().pixels(), initial);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(e.drawing.borrow().pixels(), hidden);
    ctrl(&mut h, Key::Named(NamedKey::Down));
    assert_eq!(e.drawing.borrow().layer_id(0), Some(id.as_str()));
    assert_eq!(e.layers.selected.peek(), Some(1));
    h.key(Key::Named(NamedKey::Up), Modifiers::default());
    h.key(Key::Named(NamedKey::Delete), Modifiers::default());
    h.frame();
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    assert!(e.drawing.borrow().pixels().iter().all(|&v| v == 255));
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert!(e.dirty.get());
    let mut h = mount(&e);
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    assert_eq!(e.drawing.borrow().layer_visible(0), Some(false));
    assert_eq!(e.drawing.borrow().layer_id(0), Some(id.as_str()));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().pixels(), hidden);
    assert_eq!(e.drawing.borrow().layer_count(), 2);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    ctrl(&mut h, Key::Char('z'));
    let path = dir.path().join("layers.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(!e.dirty.get(), "{}", e.message.peek());
    click(&mut h, "Show");
    e.chosen(FileAction::Open, Ok(Some(path)));
    h.frame();
    assert_eq!(e.layers.selected.peek(), Some(0));
    assert_eq!(e.drawing.borrow().layer_id(0), Some(id.as_str()));
    assert_eq!(e.drawing.borrow().layer_visible(0), Some(false));
    assert_eq!(e.drawing.borrow().pixels(), hidden);
    h.find("1  Ink 2");
    h.find("Hidden");
}

#[test]
fn empty_stack_busy_state_and_contact_prevent_layer_edits() {
    let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
    let mut h = mount(&e);
    for name in ["Move up", "Move down", "Hide", "Delete"] {
        assert!(disabled(&mut h, name));
    }
    h.find("No layers yet");
    let r = h.find("Drawing");
    let point = Point {
        x: r.x + r.w / 2.,
        y: r.y + r.h / 2.,
    };
    h.click(point);
    h.frame();
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    assert!(!disabled(&mut h, "Delete"));
    h.pointer_button(MouseButton::Left, true);
    h.frame();
    assert!(e.owner.get().is_some());
    assert!(disabled(&mut h, "Delete"));
    e.edit_layer(Action::Delete);
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.pointer_button(MouseButton::Left, false);
    h.frame();
    e.busy.set(true);
    h.frame();
    assert!(disabled(&mut h, "Delete"));
    click(&mut h, "Delete");
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    e.busy.set(false);
    h.frame();
    click(&mut h, "Delete");
    assert_eq!(e.drawing.borrow().layer_count(), 0);
    assert_eq!(e.layers.selected.peek(), None);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.layers.selected.peek(), Some(0));
}

#[test]
fn many_layers_scroll_to_keyboard_selection_and_reveal_new_ink() {
    let mut d = Drawing::new(128, 96).unwrap();
    for n in 0..256 {
        d.begin((n % 128) as f32, 40., 1.);
        assert!(d.end());
    }
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    assert!(
        h.access_tree()
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == accesskit::Role::ListItem)
            .count()
            < 30
    );
    h.key(Key::Named(NamedKey::End), Modifiers::default());
    h.frame();
    assert_eq!(e.layers.selected.peek(), Some(255));
    click(&mut h, "1  Ink 1");
    let r = h.find("Ink layers");
    h.scroll(
        Point {
            x: r.x + 16.,
            y: r.y + 16.,
        },
        Point { x: 0., y: -450. },
    );
    h.frame();
    let scrolled = e.layers.offset.peek();
    h.key(Key::Named(NamedKey::End), Modifiers::default());
    h.frame();
    assert!(e.layers.offset.peek() > scrolled);
    click(&mut h, "1  Ink 1");
    ctrl(&mut h, Key::Named(NamedKey::Up));
    h.find("2  Ink 1");
    h.key(Key::Named(NamedKey::Home), Modifiers::default());
    h.frame();
    click(&mut h, "256  Ink 256");
    h.key(Key::Named(NamedKey::End), Modifiers::default());
    h.frame();
    let r = h.find("Drawing");
    h.click(Point {
        x: r.x + r.w / 2.,
        y: r.y + r.h / 2.,
    });
    h.frame();
    h.find("257  Ink 257");
    assert_eq!(e.layers.selected.peek(), Some(0));
    assert_eq!(e.layers.offset.peek(), 0.);
}

#[test]
fn long_names_fit_between_color_and_visibility() {
    let name = "山".repeat(160);
    let row_name = name.clone();
    let mut h = Harness::new(Size { w: 220., h: 34. }, 1., move || {
        layer_row(1012, &row_name, false, 0x218857)
    });
    h.frame();
    let swatch = h.find("Stroke #218857");
    let title = h.find(&format!("1012  {name}"));
    let hidden = h.find("Hidden");
    assert!(swatch.x + swatch.w <= title.x && title.w > 0.);
    assert!(title.x + title.w <= hidden.x && hidden.w > 0. && hidden.x + hidden.w <= 220.);
    let pixel = h
        .frame()
        .pixel((swatch.x + 10.) as u32, (swatch.y + 10.) as u32)
        .unwrap();
    assert_eq!(
        (pixel.red(), pixel.green(), pixel.blue()),
        (0x21, 0x88, 0x57)
    );
}
