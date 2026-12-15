use super::*;
use crate::{FileAction, Format, Tool, test_editor, view};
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
    if !e.layers.open.peek() {
        h.key(Key::Char('l'), Modifiers::default());
        h.frame();
    }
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
        layer_row(1012, &row_name, false, Some(0x218857))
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

fn replace_field(h: &mut Harness, field: &str, text: &str) {
    click(h, field);
    ctrl(h, Key::Char('a'));
    h.type_text(text);
    h.frame();
}

#[test]
fn escape_discards_the_unsubmitted_name_and_restores_canvas_traversal() {
    let (_dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let revision = e.drawing.borrow().revision();
    let before = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
    for from_button in [false, true] {
        tool(&mut h, 4);
        replace_field(&mut h, "New layer name", "Café");
        assert_eq!(h.focused_name().as_deref(), Some("New layer name"));
        if from_button {
            h.key(Key::Named(NamedKey::Tab), Modifiers::default());
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some("Apply name"));
        }
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.frame();
        assert!(e.tools.peek().is_none());
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        assert_eq!(e.drawing.borrow().revision(), revision);
        assert!(e.drawing.borrow().matches_project(&before));
        for label in ["Layer controls", "Style", "Ink layers"] {
            h.key(Key::Named(NamedKey::Tab), Modifiers::default());
            h.frame();
            assert_eq!(h.focused_name().as_deref(), Some(label));
        }
    }
}

#[test]
fn point_and_layer_controls_transform_the_selected_ink_and_restore_history() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "Transform");
    let before = e.drawing.borrow().pixels().to_vec();
    replace_field(&mut h, "Horizontal offset", "12");
    click(&mut h, "Shift");
    assert_eq!(e.drawing.borrow().layer_point(1, 0).unwrap().0, 73.);
    let moved = e.drawing.borrow().pixels().to_vec();
    assert!(before != moved);
    ctrl(&mut h, Key::Char('z'));
    assert!(before == e.drawing.borrow().pixels());
    ctrl(&mut h, Key::Char('y'));
    assert!(moved == e.drawing.borrow().pixels());
    click(&mut h, "Rotate °");
    assert!(moved != e.drawing.borrow().pixels());
    ctrl(&mut h, Key::Char('z'));
    replace_field(&mut h, "Scale percent", "125");
    click(&mut h, "Scale %");
    assert_eq!(e.drawing.borrow().layer_point(1, 0).unwrap().0, 75.25);
    e.color.set("#7ab818".into());
    click(&mut h, "Apply ink");
    assert_eq!(e.drawing.borrow().layer_rgb(1), Some(0x7ab818));
    click(&mut h, "Points");
    replace_field(&mut h, "Point X", "25");
    replace_field(&mut h, "Point pressure", "0.5");
    click(&mut h, "Insert");
    assert_eq!(e.drawing.borrow().layer_point_count(1), 2);
    click(&mut h, "Next");
    replace_field(&mut h, "Point Y", "57");
    click(&mut h, "Move");
    let (x, y, p) = e.drawing.borrow().layer_point(1, 1).unwrap();
    assert_eq!((x, y), (25., 57.));
    assert!((p - 0.5).abs() < 1e-6);
    click(&mut h, "Remove");
    assert_eq!(e.drawing.borrow().layer_point_count(1), 1);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    e.history(false);
    assert_eq!(e.drawing.borrow().layer_point(1, 1), Some((x, y, p)));
    e.history(true);
    assert_eq!(e.drawing.borrow().layer_point_count(1), 1);
}

#[test]
fn selected_paint_layer_supports_hover_soft_dabs_fill_eraser_and_style() {
    let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    assert!(e.drawing.borrow().is_raster(0));
    let rect = h.find("Drawing");
    let point = Point {
        x: rect.x + rect.w / 2.,
        y: rect.y + rect.h / 2.,
    };
    let before = h.frame().data().to_vec();
    h.pointer_move(point);
    assert!(before != h.frame().data());
    assert!(e.drawing.borrow().pixels().iter().all(|&v| v == 255));
    h.pointer_leave();
    assert!(e.paint.hover.peek().is_none());
    click(&mut h, "Brush softness");
    click(&mut h, "Paint opacity");
    h.click(point);
    h.frame();
    let dab = e.drawing.borrow().layer_pixels(0);
    assert!(dab.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
    assert!(dab.chunks_exact(4).all(|p| p[3] < 255));
    click(&mut h, "Protect painted alpha");
    e.color.set("#ea1726".into());
    h.click(point);
    h.frame();
    let locked = e.drawing.borrow().layer_pixels(0);
    assert!(locked != dab);
    assert!(
        locked
            .chunks_exact(4)
            .zip(dab.chunks_exact(4))
            .all(|(a, b)| a[3] == b[3])
    );
    click(&mut h, "Protect painted alpha");
    h.key(Key::Char('e'), Modifiers::default());
    h.click(point);
    h.frame();
    let erased = e.drawing.borrow().layer_pixels(0);
    assert!(
        erased
            .chunks_exact(4)
            .zip(locked.chunks_exact(4))
            .any(|(a, b)| a[3] < b[3])
    );
    h.key(Key::Char('b'), Modifiers::default());
    click(&mut h, "Flood fill");
    h.click(Point {
        x: point.x + 12.,
        y: point.y + 12.,
    });
    h.frame();
    assert!(e.drawing.borrow().layer_pixels(0)[3] > 0);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(0) == erased);
    ctrl(&mut h, Key::Char('y'));
    click(&mut h, "Style");
    click(&mut h, "Layer opacity");
    click(&mut h, "Normal");
    assert_eq!(h.popup_count(), 1);
    for key in [NamedKey::Down, NamedKey::Down, NamedKey::Enter] {
        h.key(Key::Named(key), Modifiers::default());
        h.frame();
    }
    h.find("Multiply");
    click(&mut h, "Apply style");
    assert_eq!(
        e.drawing.borrow().layer_blend(0),
        Some(crossdraw_engine::Blend::Multiply)
    );
    assert!(e.drawing.borrow().layer_opacity(0).unwrap() < 1.);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(
        e.drawing.borrow().layer_blend(0),
        Some(crossdraw_engine::Blend::Normal)
    );
}

#[test]
fn raster_shortcuts_pick_visible_paint_and_menu_escape_preserves_art() {
    let (_dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let initial = e.drawing.borrow().revision();
    click(&mut h, "Export…");
    assert_eq!(h.popup_count(), 1);
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.popup_count(), 0);
    h.key(Key::Char('p'), Modifiers::default());
    assert!(e.message.peek().contains("+ Paint"));
    assert_eq!(initial, e.drawing.borrow().revision());
    h.key(
        Key::Char('N'),
        Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        },
    );
    h.frame();
    let at = |h: &mut Harness| {
        let r = h.find("Drawing");
        h.click(Point {
            x: r.x + r.w / 2.,
            y: r.y + r.h / 2.,
        });
        h.frame();
    };
    assert!(e.drawing.borrow().is_raster(2));
    h.key(Key::Char('v'), Modifiers::default());
    h.frame();
    at(&mut h);
    assert_eq!(e.drawing.borrow().layer_count(), 4);
    h.key(Key::Char('g'), Modifiers::default());
    h.frame();
    assert_eq!(e.layers.index(&e.drawing.borrow()), Some(2));
    at(&mut h);
    assert_eq!(e.drawing.borrow().layer_pixels(2)[3], 255);
    h.key(Key::Char('p'), Modifiers::default());
    h.frame();
    assert_eq!(e.paint.tool.peek(), Tool::Brush);
    e.color.set("ab".into());
    e.diameter.set(31.);
    h.key(Key::Char('e'), Modifiers::default());
    at(&mut h);
    assert_eq!(e.drawing.borrow().brush().1, 31.);
    assert!(
        e.drawing
            .borrow()
            .layer_pixels(2)
            .chunks_exact(4)
            .any(|c| c[3] == 0)
    );
    click(&mut h, "Hide");
    let before = e.drawing.borrow().revision();
    at(&mut h);
    assert_eq!(e.drawing.borrow().revision(), before);
    assert!(e.message.peek().contains("visible paint layer"));
}

#[test]
fn png_shortcuts_paste_visible_art_as_editable_layer_and_recover_history() {
    use gravitas_ui::clipboard::Selection;
    let mut original = overlap();
    original.toggle_layer(1).unwrap();
    original
        .set_layer_style(0, 0.5, crossdraw_engine::Blend::Normal)
        .unwrap();
    let expected = original.transparent_pixels();
    let (dir, e) = test_editor(original);
    let mut h = mount(&e);
    ctrl(&mut h, Key::Char('c'));
    assert_eq!(
        h.clipboard().offered_types(Selection::Clipboard),
        ["image/png"]
    );
    assert!(!e.dirty.get());
    ctrl(&mut h, Key::Char('v'));
    assert!(!e.busy.peek());
    assert!(e.dirty.get());
    assert_eq!(e.layers.index(&e.drawing.borrow()), Some(2));
    assert!(e.drawing.borrow().is_raster(2));
    assert!(expected == e.drawing.borrow().layer_pixels(2));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().layer_count(), 2);
    ctrl(&mut h, Key::Char('y'));
    assert!(expected == e.drawing.borrow().layer_pixels(2));
    click(&mut h, "3  Paste 3");
    let r = h.find("Drawing");
    h.click(Point {
        x: r.x + r.w / 2.,
        y: r.y + r.h / 2.,
    });
    h.frame();
    let edited = e.drawing.borrow().layer_pixels(2);
    assert!(expected != edited);
    assert_eq!(e.drawing.borrow().layer_count(), 3);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert!(e.drawing.borrow().layer_pixels(2) == edited);
    e.history(false);
    assert!(e.drawing.borrow().layer_pixels(2) == expected);
    e.history(false);
    assert_eq!(e.drawing.borrow().layer_count(), 2);
    e.history(true);
    e.history(true);
    let copy = dir.path().join("Pasted.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(copy.clone())));
    assert!(
        crate::open(&copy)
            .unwrap()
            .matches_project(&e.drawing.borrow())
    );
}

#[test]
fn text_fields_keep_copy_and_paste_and_invalid_images_leave_history_intact() {
    use gravitas_ui::clipboard::Selection;
    let mut d = overlap();
    d.undo();
    let revision = d.revision();
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    h.clipboard().set(Selection::Clipboard, "#168c97".into());
    click(&mut h, "Ink hex color");
    ctrl(&mut h, Key::Char('a'));
    ctrl(&mut h, Key::Char('v'));
    assert_eq!(e.color.peek(), "#168c97");
    ctrl(&mut h, Key::Char('a'));
    ctrl(&mut h, Key::Char('c'));
    assert!(
        h.clipboard()
            .offered_types(Selection::Clipboard)
            .iter()
            .any(|m| m == "text/plain")
    );
    click(&mut h, "Paste");
    assert!(e.message.peek().contains("No readable PNG"));
    for input in [
        b"corrupt".to_vec(),
        Drawing::new(129, 96).unwrap().png().unwrap(),
        vec![0; (16 << 20) + 1],
    ] {
        let oversized = input.len() > 16 << 20;
        h.clipboard().set_data(
            Selection::Clipboard,
            vec![("image/png".into(), Rc::from(input))],
        );
        click(&mut h, "Paste");
        if oversized {
            assert!(e.message.peek().contains("16 MiB"));
        }
        assert_eq!(e.drawing.borrow().revision(), revision);
        assert!(e.drawing.borrow().can_redo());
        assert!(!e.busy.peek() && !e.dirty.get());
        assert!(e.recovery.borrow().restore().unwrap().is_none());
    }
    click(&mut h, "Copy PNG");
    click(&mut h, "Paste");
    assert!(e.dirty.get());
    assert!(e.drawing.borrow().is_raster(1));
}

#[test]
fn layer_effects_stack_on_original_ink_and_psd_bakes_the_result() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "FX");
    let original = e.drawing.borrow().pixels().to_vec();
    assert!(disabled(&mut h, "Clear effects"));
    click(&mut h, "Add effect");
    let inverted = e.drawing.borrow().pixels().to_vec();
    assert!(original != inverted);
    let i = 4 * (40 * 128 + 61);
    assert_eq!(inverted[i..i + 3], [0xd9, 0xa4, 0x5f]);
    assert_eq!(e.drawing.borrow().layer_rgb(1), Some(0x265ba0));
    ctrl(&mut h, Key::Char('z'));
    assert!(original == e.drawing.borrow().pixels());
    ctrl(&mut h, Key::Char('y'));
    assert!(inverted == e.drawing.borrow().pixels());
    let select = |h: &mut Harness, index: usize, name: &str| {
        click(h, ["Invert", "Desaturate", "Threshold", "Posterize"][index]);
        assert_eq!(h.popup_count(), 1);
        for _ in 0..index + 2 {
            h.key(Key::Named(NamedKey::Down), Modifiers::default());
            h.frame();
        }
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        h.find(name);
    };
    for (index, name) in [
        "Desaturate",
        "Threshold",
        "Posterize",
        "Brightness / contrast",
    ]
    .into_iter()
    .enumerate()
    {
        select(&mut h, index, name);
        match name {
            "Threshold" => replace_field(&mut h, "Threshold value", "60"),
            "Posterize" => {
                replace_field(&mut h, "Posterize levels", "1");
                click(&mut h, "Add effect");
                assert_eq!(e.drawing.borrow().adjustment_count(1), 3);
                replace_field(&mut h, "Posterize levels", "4");
            }
            "Brightness / contrast" => {
                replace_field(&mut h, "Brightness value", "-30");
                replace_field(&mut h, "Contrast value", "20");
            }
            _ => {}
        }
        click(&mut h, "Add effect");
        h.find(name);
        if name == "Brightness / contrast" {
            assert!(e.message.peek().contains("four adjustments"));
            assert_eq!(e.drawing.borrow().adjustment_count(1), 4);
            ctrl(&mut h, Key::Char('z'));
            assert_eq!(e.drawing.borrow().adjustment_count(1), 3);
            h.find("Brightness / contrast");
            let previous = e.drawing.borrow().pixels().to_vec();
            click(&mut h, "Add effect");
            assert!(e.drawing.borrow().pixels() != previous);
            assert_eq!(e.drawing.borrow().adjustment_count(1), 4);
        } else {
            assert_eq!(e.drawing.borrow().adjustment_count(1), index + 2);
        }
    }
    let applied = e.drawing.borrow().pixels().to_vec();
    let psd = dir.path().join("Adjusted.psd");
    e.chosen(FileAction::Write(Format::Psd), Ok(Some(psd.clone())));
    let converted = crate::open(&psd).unwrap();
    assert_eq!(converted.adjustment_count(1), 0);
    assert!(converted.pixels() == applied);
    assert_eq!(e.drawing.borrow().adjustment_count(1), 4);
    click(&mut h, "Clear effects");
    assert_eq!(e.drawing.borrow().adjustment_count(1), 0);
    assert!(original == e.drawing.borrow().pixels());
    ctrl(&mut h, Key::Char('z'));
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert_eq!(e.drawing.borrow().adjustment_count(1), 4);
    assert!(e.drawing.borrow().pixels() == applied);
    let path = dir.path().join("Adjusted.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    let reopened = crate::open(&path).unwrap();
    assert!(reopened.matches_project(&e.drawing.borrow()));
    assert_eq!(reopened.adjustment_count(1), 4);
}

#[test]
fn vibrance_and_exposure_presets_keep_ink_editable_through_history_and_reopen() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "FX");
    let mut active = "Invert";
    let original = e.drawing.borrow().pixels().to_vec();
    let pixel = 4 * (40 * 128 + 61);
    let mut previous = original.clone();
    for (index, (name, rgb)) in [
        ("Vibrance +50%", [31, 90, 168]),
        ("Exposure +1 EV", [62, 180, 255]),
        ("Exposure −1 EV", [31, 90, 128]),
    ]
    .into_iter()
    .enumerate()
    {
        click(&mut h, active);
        for _ in 0..6 + index {
            h.key(Key::Named(NamedKey::Down), Modifiers::default());
            h.frame();
        }
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.popup_count(), 0);
        assert!(!disabled(&mut h, name));
        active = name;
        assert!(e.drawing.borrow().pixels() == previous);
        click(&mut h, "Add effect");
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        let applied = e.drawing.borrow().pixels().to_vec();
        assert_eq!(&applied[pixel..pixel + 3], &rgb);
        assert_eq!(e.drawing.borrow().layer_rgb(1), Some(0x265ba0));
        ctrl(&mut h, Key::Char('z'));
        assert_eq!(e.drawing.borrow().adjustment_count(1), index);
        assert!(e.drawing.borrow().pixels() == previous);
        ctrl(&mut h, Key::Char('y'));
        assert_eq!(e.drawing.borrow().adjustment_count(1), index + 1);
        assert!(e.drawing.borrow().pixels() == applied);
        previous = applied;
    }
    let saved = dir.path().join("Color.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(saved.clone())));
    assert!(!e.dirty.get());
    let mut reopened = crate::open(&saved).unwrap();
    assert!(reopened.matches_project(&e.drawing.borrow()));
    assert!(reopened.pixels() == previous);
    reopened.clear_adjustments(1).unwrap();
    assert!(reopened.pixels() == original);
}

#[test]
fn frame_capture_preview_visibility_history_recovery_and_gif_export() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let first = e.drawing.borrow().pixels().to_vec();
    click(&mut h, "Frames");
    assert!(disabled(&mut h, "Preview"));
    assert!(disabled(&mut h, "Export GIF…"));
    replace_field(&mut h, "Frame duration", "12");
    click(&mut h, "Capture");
    assert_eq!(e.drawing.borrow().frame_count(), 0);
    replace_field(&mut h, "Frame duration", "100");
    click(&mut h, "Capture");
    assert_eq!(e.drawing.borrow().frame_count(), 1);
    click(&mut h, "Hide");
    let second = e.drawing.borrow().pixels().to_vec();
    assert!(first != second);
    replace_field(&mut h, "Frame duration", "240");
    click(&mut h, "Capture");
    assert_eq!(e.drawing.borrow().frame_count(), 2);
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == first);
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == second);
    let revision = e.drawing.borrow().revision();
    click(&mut h, "Preview");
    h.find("Frame 1 / 2   100 ms");
    let mark = |h: &mut Harness| {
        let viewport = h.find("Drawing");
        let paper = e.paper.get();
        let px = (viewport.x + paper.x + 61. * paper.w / 128.) as u32;
        let py = (viewport.y + paper.y + 40. * paper.h / 96.) as u32;
        let color = h.frame().pixel(px, py).unwrap();
        [color.red(), color.green(), color.blue()]
    };
    assert_eq!(mark(&mut h), [0x26, 0x5b, 0xa0]);
    e.busy.set(true);
    h.frame();
    assert!(disabled(&mut h, "Next frame"));
    assert!(disabled(&mut h, "Export GIF…"));
    e.busy.set(false);
    h.frame();
    assert!(!disabled(&mut h, "Next frame"));
    let preview_1 = h.frame().data().to_vec();
    click(&mut h, "Next frame");
    h.find("Frame 2 / 2   240 ms");
    assert!(preview_1 != h.frame().data());
    assert_eq!(mark(&mut h), [0xb0, 0x23, 0x40]);
    click(&mut h, "Previous frame");
    h.find("Frame 1 / 2   100 ms");
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.drawing.borrow().pixels() == second);
    let path = dir.path().join("Frames.gif");
    e.chosen(
        FileAction::Write(Format::AnimatedGif),
        Ok(Some(path.clone())),
    );
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"GIF8"));
    assert!(bytes == e.drawing.borrow().animated_gif().unwrap());
    assert!(e.dirty.get());
    ctrl(&mut h, Key::Char('z'));
    h.find("Frames  1");
    ctrl(&mut h, Key::Char('y'));
    h.find("Frames  2");
    click(&mut h, "Preview");
    click(&mut h, "Back to artwork");
    click(&mut h, "Clear frames");
    assert_eq!(e.drawing.borrow().frame_count(), 0);
    ctrl(&mut h, Key::Char('z'));
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert_eq!(e.drawing.borrow().frame_count(), 2);
    let copy = dir.path().join("Animated.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(copy.clone())));
    let reopened = crate::open(&copy).unwrap();
    assert!(reopened.frame_pixels(0).unwrap() == first);
    assert!(reopened.frame_pixels(1).unwrap() == second);
    assert!(reopened.matches_project(&e.drawing.borrow()));
}

fn tool(h: &mut Harness, item: usize) {
    select_command(h, "Tools", item)
}

fn select_command(h: &mut Harness, menu: &str, item: usize) {
    click(h, menu);
    assert_eq!(h.popup_count(), 1);
    for _ in 0..item {
        h.key(Key::Named(NamedKey::Down), Modifiers::default());
    }
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert_eq!(h.popup_count(), 0);
}

#[test]
fn presets_and_extra_keys_survive_restart_respect_focus_and_never_edit_art() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    e.color.set("#f23580".into());
    e.diameter.set(37.);
    e.paint.alpha_lock.set(true);
    e.paint.opacity.set(61.);
    e.paint.softness.set(45.);
    e.eraser.set(true);
    let revision = e.drawing.borrow().revision();
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Rose");
    click(&mut h, "Save new");
    assert!(
        e.message.peek().contains("Preset saved"),
        "{}",
        e.message.peek()
    );
    e.color.set("#226611".into());
    click(&mut h, "Save new");
    assert!(e.message.peek().contains("already exists"));
    replace_field(&mut h, "Extra undo shortcut", "s");
    click(&mut h, "Apply keys");
    assert!(e.message.peek().contains("reserved"));
    replace_field(&mut h, "Extra undo shortcut", "k");
    replace_field(&mut h, "Extra redo shortcut", "K");
    click(&mut h, "Apply keys");
    assert!(e.message.peek().contains("different"));
    replace_field(&mut h, "Extra redo shortcut", "Shift+Ctrl+K");
    click(&mut h, "Replace");
    e.color.set("#f23580".into());
    click(&mut h, "Replace");
    click(&mut h, "Apply keys");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(e.drawing.borrow().revision(), revision);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    let mut h = mount(&e);
    tool(&mut h, 1);
    click(&mut h, "Rose");
    assert_eq!(e.color.peek(), "#f23580");
    assert_eq!(e.diameter.peek(), 37.);
    assert_eq!(e.paint.opacity.peek(), 61.);
    assert_eq!(e.paint.softness.peek(), 45.);
    assert!(e.paint.alpha_lock.peek() && e.eraser.peek());
    assert_eq!(e.paint.tool.peek(), Tool::Brush);
    ctrl(&mut h, Key::Char('k'));
    assert_eq!(e.drawing.borrow().layer_count(), 2);
    h.key(
        Key::Char('K'),
        Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        },
    );
    h.frame();
    assert_eq!(e.drawing.borrow().layer_count(), 3);
    tool(&mut h, 1);
    click(&mut h, "Preset name");
    ctrl(&mut h, Key::Char('k'));
    assert_eq!(e.drawing.borrow().layer_count(), 3);
    click(&mut h, "Done");
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().layer_count(), 2);
}

#[test]
fn damaged_presets_preserve_art_and_original_settings_until_reset() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("brushes.json");
    std::fs::write(&file, b"{broken").unwrap();
    std::fs::write(file.with_extension("json.bak"), b"older").unwrap();
    let e = Editor::launch(dir.path(), None).unwrap();
    let mut h = mount(&e);
    tool(&mut h, 1);
    assert_eq!(std::fs::read(&file).unwrap(), b"{broken");
    click(&mut h, "Back up and reset");
    assert_eq!(
        std::fs::read(file.with_extension("json.bak.1")).unwrap(),
        b"{broken"
    );
    assert!(!e.dirty.get());
    h.find("Preset name");
}

#[test]
fn shapes_duplicate_rename_and_recover_exactly() {
    let (dir, e) = test_editor(Drawing::new(128, 96).unwrap());
    let mut h = mount(&e);
    tool(&mut h, 2);
    e.color.set("#03406f".into());
    for (i, shape) in ["Line", "Rectangle", "Ellipse", "Curve"]
        .into_iter()
        .enumerate()
    {
        click(&mut h, shape);
        assert_eq!(e.drawing.borrow().layer_count(), i + 1);
        assert_eq!(e.drawing.borrow().layer_rgb(i), Some(0x03406f));
        assert_eq!(e.layers.index(&e.drawing.borrow()), Some(i));
        let artwork = e.drawing.borrow().pixels().to_vec();
        ctrl(&mut h, Key::Char('z'));
        assert_eq!(e.drawing.borrow().layer_count(), i);
        ctrl(&mut h, Key::Char('y'));
        assert!(e.drawing.borrow().pixels() == artwork);
    }
    click(&mut h, "Done");
    click(&mut h, "Hide Layers");
    click(&mut h, "Layers");
    h.key(Key::Named(NamedKey::Home), Modifiers::default());
    h.frame();
    let name = format!("4  {}", e.drawing.borrow().layer_name(3).unwrap());
    click(&mut h, &name);
    assert_eq!(
        e.layers.index(&e.drawing.borrow()),
        Some(3),
        "selected original curve"
    );
    tool(&mut h, 5);
    assert_eq!(e.drawing.borrow().layer_count(), 5);
    assert_eq!(e.layers.index(&e.drawing.borrow()), Some(4));
    tool(&mut h, 4);
    replace_field(&mut h, "New layer name", "Fifth");
    click(&mut h, "Apply name");
    assert_eq!(e.drawing.borrow().layer_name(4), Some("Fifth"));
    let saved = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert!(e.drawing.borrow().matches_project(&saved));
    e.history(false);
    e.history(false);
    assert_eq!(e.drawing.borrow().layer_count(), 4);
    e.history(true);
    e.history(true);
    assert!(e.drawing.borrow().matches_project(&saved));
    let path = dir.path().join("shapes.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(crate::open(&path).unwrap().matches_project(&saved));
}

#[test]
fn rectangular_clipboard_clear_and_shift_undo_exactly() {
    let mut d = Drawing::new(128, 96).unwrap();
    let mut rgba = vec![0; 128 * 96 * 4];
    let pos = 4 * (48 * 128 + 64);
    rgba[pos..pos + 4].copy_from_slice(&[12, 56, 78, 129]);
    d.add_raster("Ink".into(), rgba.clone()).unwrap();
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    tool(&mut h, 3);
    let canvas = e.paper.get();
    h.click(Point {
        x: canvas.x + canvas.w / 2.,
        y: canvas.y + canvas.h / 2.,
    });
    h.frame();
    assert_eq!(
        e.geometry.selection(&e.drawing.borrow()).unwrap(),
        [32, 24, 64, 48]
    );
    replace_field(&mut h, "End X", "2500");
    click(&mut h, "Clear area");
    assert!(e.message.peek().contains("within the canvas"));
    assert!(!e.dirty.get());
    replace_field(&mut h, "End X", "96");
    click(&mut h, "Clear area");
    assert_eq!(e.drawing.borrow().layer_pixels(0)[pos + 3], 0);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(0) == rgba);
    replace_field(&mut h, "Area offset X", "12");
    click(&mut h, "Move area");
    let moved = e.drawing.borrow().layer_pixels(0);
    assert_eq!(&moved[pos + 48..pos + 52], &[12, 56, 78, 129]);
    assert_eq!(moved[pos + 3], 0);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(0) == rgba);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().layer_pixels(0) == moved);
    let d = e.drawing.borrow();
    assert_eq!(e.geometry.selection(&d).unwrap(), [32, 24, 64, 48]);
    drop(d);
    replace_field(&mut h, "Start X", "44");
    replace_field(&mut h, "End X", "108");
    click(&mut h, "Copy area");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    ctrl(&mut h, Key::Char('v'));
    assert_eq!(e.drawing.borrow().layer_count(), 2);
    let pixel = 4 * (24 * 128 + 32);
    assert_eq!(
        &e.drawing.borrow().layer_pixels(1)[pixel..pixel + 4],
        &[12, 56, 78, 129]
    );
}

#[test]
fn select_area_tracks_transformed_pixels_box_and_copy_through_history_and_reopen() {
    let mut d = Drawing::new(128, 96).unwrap();
    let marker = [12, 56, 78, 129];
    let pixels = |x: usize, y: usize, outside| {
        let mut p = vec![0; 128 * 96 * 4];
        let offset = 4 * (128 * y + x);
        p[offset..offset + 4].copy_from_slice(&marker);
        if outside {
            p[..4].copy_from_slice(&[224, 35, 74, 255]);
        }
        p
    };
    let original = pixels(35, 29, true);
    d.add_raster("Pattern".into(), original.clone()).unwrap();
    let (dir, e) = test_editor(d);
    let mut h = mount(&e);
    tool(&mut h, 3);
    let rect = || e.geometry.selection(&e.drawing.borrow()).unwrap();
    let before = [32, 24, 64, 48];
    let rotated = [32, 24, 48, 64];
    assert_eq!(rect(), before);
    for (name, x, y, bounds) in [
        ("Flip horizontal", 92, 29, before),
        ("Flip vertical", 35, 66, before),
        ("90° right", 74, 27, rotated),
        ("90° left", 37, 84, rotated),
    ] {
        assert!(!disabled(&mut h, name));
        click(&mut h, name);
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        assert_eq!(rect(), bounds);
        let target = pixels(x, y, true);
        assert!(e.drawing.borrow().layer_pixels(0) == target, "{name}");
        ctrl(&mut h, Key::Char('z'));
        assert_eq!(rect(), before);
        assert!(e.drawing.borrow().layer_pixels(0) == original);
        ctrl(&mut h, Key::Char('y'));
        assert_eq!(rect(), bounds);
        assert!(e.drawing.borrow().layer_pixels(0) == target);
        ctrl(&mut h, Key::Char('z'));
    }
    click(&mut h, "90° left");
    click(&mut h, "Copy to layer");
    let selected = || e.layers.index(&e.drawing.borrow());
    assert_eq!(selected(), Some(1));
    let copied = e.layers.selected_id(&e.drawing.borrow()).unwrap();
    assert!(e.drawing.borrow().layer_pixels(0) == pixels(37, 84, true));
    assert!(e.drawing.borrow().layer_pixels(1) == pixels(37, 84, false));
    assert!(h.find("Hide").y + h.find("Hide").h <= h.find("Drawing").h);
    click(&mut h, "Hide");
    assert_eq!(e.drawing.borrow().layer_visible(1), Some(false));
    assert!(disabled(&mut h, "Copy to layer"));
    ctrl(&mut h, Key::Char('z'));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(selected(), Some(0));
    assert_eq!(rect(), rotated);
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(rect(), before);
    assert!(e.drawing.borrow().layer_pixels(0) == original);
    ctrl(&mut h, Key::Char('y'));
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(rect(), rotated);
    assert_eq!(e.layers.selected_id(&e.drawing.borrow()), Some(copied));
    click(&mut h, "Flip vertical");
    assert!(!e.drawing.borrow().can_redo());
    assert!(e.drawing.borrow().layer_pixels(0) == pixels(37, 84, true));
    assert!(e.drawing.borrow().layer_pixels(1) == pixels(37, 27, false));
    let path = dir.path().join("selected.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(!e.dirty.get());
    let reopened = crate::open(&path).unwrap();
    assert!(reopened.matches_project(&e.drawing.borrow()));
    assert!(reopened.layer_pixels(1) == pixels(37, 27, false));
}

#[test]
fn select_area_requires_visible_paint_and_refuses_invalid_boxes_without_edits() {
    let (_dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    tool(&mut h, 3);
    let actions = [
        "Flip horizontal",
        "Flip vertical",
        "90° left",
        "90° right",
        "Copy to layer",
    ];
    assert!(!disabled(&mut h, "Copy area"));
    for name in actions {
        assert!(disabled(&mut h, name));
    }
    click(&mut h, "+ Paint");
    tool(&mut h, 3);
    click(&mut h, "Hide");
    for name in actions {
        assert!(disabled(&mut h, name));
    }
    click(&mut h, "Show");
    e.busy.set(true);
    h.frame();
    for name in actions {
        assert!(disabled(&mut h, name));
    }
    e.busy.set(false);
    h.frame();
    let revision = e.drawing.borrow().revision();
    click(&mut h, "90° right");
    assert_eq!(
        e.geometry.selection(&e.drawing.borrow()).unwrap(),
        [32, 24, 48, 64]
    );
    click(&mut h, "90° left");
    assert_eq!(
        e.geometry.selection(&e.drawing.borrow()).unwrap(),
        [32, 24, 64, 48]
    );
    replace_field(&mut h, "End X", "32");
    click(&mut h, "Copy to layer");
    assert!(e.message.peek().contains("nonempty"));
    replace_field(&mut h, "End X", "97.5");
    click(&mut h, "Flip horizontal");
    assert!(e.message.peek().contains("whole pixel"));
    replace_field(&mut h, "End X", "128");
    click(&mut h, "90° right");
    assert!(e.message.peek().contains("rotated selection"));
    assert_eq!(
        e.geometry.selection(&e.drawing.borrow()).unwrap(),
        [32, 24, 96, 48]
    );
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert_eq!(e.drawing.borrow().layer_count(), 3);
}

#[test]
fn editable_ink_frames_copy_select_recover_and_reopen_independently() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let current = || e.drawing.borrow().animation().unwrap().current();
    let first = e.drawing.borrow().pixels().to_vec();
    click(&mut h, "Frames");
    assert!(disabled(&mut h, "Copy frame"));
    click(&mut h, "Capture");
    click(&mut h, "Copy frame");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(current(), 1);
    assert!(e.frame_status().contains("Independent artwork"));
    {
        let d = e.drawing.borrow();
        let t = d.animation().unwrap();
        assert_ne!(t.cel_id(0), t.cel_id(1));
        assert_eq!(t.duration(0), t.duration(1));
        assert!(d.pixels() == first);
    }
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().frame_count(), 1);
    assert_eq!(e.drawing.borrow().animation().unwrap().cel_id(0), None);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(current(), 1);
    let paper = e.paper.get();
    h.click(Point {
        x: paper.x + paper.w * 0.2,
        y: paper.y + paper.h * 0.2,
    });
    h.frame();
    let second = e.drawing.borrow().pixels().to_vec();
    assert!(first != second);
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == first);
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == second);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == first);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == second);
    click(&mut h, "Frames");
    click(&mut h, "Preview");
    assert_eq!(current(), 1);
    click(&mut h, "Edit frame");
    assert_eq!(current(), 0);
    assert!(e.drawing.borrow().pixels() == first);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(current(), 1);
    assert!(e.drawing.borrow().pixels() == second);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(current(), 0);
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    assert_eq!(current(), 2);
    assert!(e.frame_status().contains("shared by 2"));
    click(&mut h, "Done");
    let paper = e.paper.get();
    h.click(Point {
        x: paper.x + paper.w * 0.7,
        y: paper.y + paper.h * 0.4,
    });
    h.frame();
    let linked = e.drawing.borrow().pixels().to_vec();
    assert!(linked != first);
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == linked);
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == second);
    assert!(e.drawing.borrow().frame_pixels(2).unwrap() == linked);
    ctrl(&mut h, Key::Char('z'));
    click(&mut h, "Frames");
    let revision = e.drawing.borrow().revision();
    click(&mut h, "Clear frames");
    click(&mut h, "Cancel");
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert_eq!(e.drawing.borrow().frame_count(), 3);
    click(&mut h, "Clear frames");
    click(&mut h, "Confirm clear");
    assert_eq!(e.drawing.borrow().frame_count(), 0);
    assert!(e.drawing.borrow().pixels() == first);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().frame_count(), 3);
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == second);
    click(&mut h, "Preview");
    click(&mut h, "Next frame");
    click(&mut h, "Copy frame");
    assert_eq!(current(), 2);
    assert_eq!(e.drawing.borrow().frame_count(), 4);
    assert!(e.drawing.borrow().pixels() == second);
    assert!(e.frame_status().contains("Independent artwork"));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().frame_count(), 3);
    let saved = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
    drop(h);
    drop(e);
    let recovered = Editor::launch(dir.path(), None).unwrap();
    assert!(recovered.drawing.borrow().matches_project(&saved));
    recovered.history(true);
    assert_eq!(recovered.drawing.borrow().frame_count(), 4);
    recovered.history(false);
    let path = dir.path().join("Ink animation.crow");
    recovered.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    let reopened = crate::open(&path).unwrap();
    assert!(reopened.matches_project(&saved));
    assert!(reopened.frame_pixels(0).unwrap() == first);
    assert!(reopened.frame_pixels(1).unwrap() == second);
    assert!(reopened.frame_pixels(2).unwrap() == first);
    assert!(reopened.animated_gif().unwrap() == saved.animated_gif().unwrap());
}

#[test]
fn paint_frame_preview_and_copy_refuse_excess_pixels_without_history_changes() {
    let mut d = Drawing::new(1024, 1025).unwrap();
    d.new_raster().unwrap();
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    let revision = e.drawing.borrow().revision();
    let history = e.drawing.borrow().undo_len();
    for preview in [false, true] {
        if preview {
            click(&mut h, "Preview");
        }
        assert!(!disabled(&mut h, "Copy frame"));
        click(&mut h, "Copy frame");
        assert!(e.message.peek().contains("8 MiB"));
        assert_eq!(e.drawing.borrow().revision(), revision);
        assert_eq!(e.drawing.borrow().frame_count(), 1);
        assert_eq!(e.drawing.borrow().undo_len(), history);
        assert_eq!(e.drawing.borrow().animation().unwrap().cel_id(0), None);
    }
    click(&mut h, "Edit frame");
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.tools.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
}

#[test]
fn paint_frame_copies_isolate_brush_pixels_through_history_draft_and_cold_open() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    let paint = |h: &mut Harness, dx: f32| {
        let paper = e.paper.get();
        h.click(Point {
            x: paper.x + paper.w * dx,
            y: paper.y + paper.h * 0.25,
        });
        h.frame();
    };
    paint(&mut h, 0.25);
    let original = e.drawing.borrow().pixels().to_vec();
    let first = e.drawing.borrow().layer_pixels(2);
    assert!(first.iter().any(|&v| v != 0));
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    click(&mut h, "Preview");
    assert!(!disabled(&mut h, "Copy frame"));
    click(&mut h, "Copy frame");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(e.drawing.borrow().animation().unwrap().current(), 1);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().frame_count(), 1);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(e.drawing.borrow().frame_count(), 2);
    paint(&mut h, 0.75);
    let changed = e.drawing.borrow().pixels().to_vec();
    let second = e.drawing.borrow().layer_pixels(2);
    assert!(first != second && original != changed);
    assert_eq!(e.drawing.borrow().layer_count(), 3);
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == original);
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == changed);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(2) == first);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().layer_pixels(2) == second);
    drop(h);
    drop(e);
    let restored = Editor::launch(dir.path(), None).unwrap();
    assert!(restored.dirty.get());
    assert!(restored.drawing.borrow().layer_pixels(2) == second);
    restored.history(false);
    assert!(restored.drawing.borrow().layer_pixels(2) == first);
    restored.history(true);
    assert!(restored.drawing.borrow().layer_pixels(2) == second);
    let path = dir.path().join("Paint animation.crow");
    restored.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(!restored.dirty.get());
    drop(restored);
    let reopened = Editor::launch(dir.path(), Some(&path)).unwrap();
    assert!(!reopened.dirty.get());
    let mut h = mount(&reopened);
    assert!(reopened.drawing.borrow().layer_pixels(2) == second);
    assert!(reopened.drawing.borrow().frame_pixels(0).unwrap() == original);
    click(&mut h, "Frames");
    click(&mut h, "Preview");
    click(&mut h, "Edit frame");
    assert!(reopened.drawing.borrow().layer_pixels(2) == first);
    assert!(reopened.drawing.borrow().frame_pixels(1).unwrap() == changed);
}

#[test]
fn frame_labels_follow_selected_art_and_preview_retains_overrides() {
    let (_dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let status = |h: &mut Harness, label: &str| {
        assert!(
            h.access_tree()
                .nodes
                .iter()
                .any(|(_, n)| n.label().is_some_and(|s| s.starts_with(label))),
            "Missing status {label}"
        );
    };
    let visible = e.drawing.borrow().pixels().to_vec();
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    status(&mut h, "Frame 1 of 1");
    click(&mut h, "Hide");
    let hidden = e.drawing.borrow().pixels().to_vec();
    assert!(visible != hidden);
    click(&mut h, "Capture");
    status(&mut h, "Frame 2 of 2 · Art shared by 2 frames");
    click(&mut h, "Preview");
    click(&mut h, "Edit frame");
    status(&mut h, "Frame 1 of 2 · Art shared by 2 frames");
    assert!(e.drawing.borrow().pixels() == hidden);
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == visible);
    click(&mut h, "Frames");
    click(&mut h, "Preview");
    click(&mut h, "Copy frame");
    status(&mut h, "Frame 2 of 3 · Independent artwork");
    assert!(e.drawing.borrow().pixels() == hidden);
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == visible);
    assert!(e.drawing.borrow().frame_pixels(2).unwrap() == hidden);
    let revision = e.drawing.borrow().revision();
    click(&mut h, "Frames");
    click(&mut h, "Preview");
    let paper = e.paper.get();
    let p = Point {
        x: paper.x + paper.w * 0.6,
        y: paper.y + paper.h * 0.5,
    };
    let before = h.frame().data().to_vec();
    h.pointer_move(p);
    assert!(h.frame().data() == before);
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert!(e.tools.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(revision, e.drawing.borrow().revision());
}

#[test]
fn frame_manager_updates_exposure_order_and_timing_without_losing_deleted_ink() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    click(&mut h, "Copy frame");
    click(&mut h, "Hide");
    let hidden = e.drawing.borrow().pixels().to_vec();
    let visible = e.drawing.borrow().frame_pixels(0).unwrap();
    assert!(hidden != visible);
    let duration = |index| e.drawing.borrow().animation().unwrap().duration(index);
    let selected = || e.drawing.borrow().animation().unwrap().current();
    click(&mut h, "Frames");
    click(&mut h, "Manage");
    let previous = duration(1);
    replace_field(&mut h, "Active duration", "240");
    click(&mut h, "Set time");
    assert_eq!(duration(1), Some(240.));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(duration(1), previous);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(duration(1), Some(240.));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == visible);
    click(&mut h, "Recapture");
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == hidden);
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == visible);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == visible);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == hidden);
    assert!(disabled(&mut h, "Later"));
    click(&mut h, "Earlier");
    assert_eq!(selected(), 0);
    assert_eq!(duration(0), Some(240.));
    assert!(e.drawing.borrow().frame_pixels(0).unwrap() == hidden);
    assert!(disabled(&mut h, "Earlier"));
    click(&mut h, "Later");
    assert_eq!(selected(), 1);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(selected(), 0);
    let revision = e.drawing.borrow().revision();
    click(&mut h, "Delete frame");
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(e.drawing.borrow().revision(), revision);
    click(&mut h, "Manage");
    click(&mut h, "Delete frame");
    click(&mut h, "Confirm delete");
    assert_eq!(e.drawing.borrow().frame_count(), 1);
    assert!(e.drawing.borrow().pixels() == visible);
    click(&mut h, "Manage");
    assert!(disabled(&mut h, "Delete frame"));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().frame_count(), 2);
    assert!(e.drawing.borrow().pixels() == hidden);
    assert_eq!(duration(0), Some(240.));
    let path = dir.path().join("Edited.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    let reopened = crate::open(&path).unwrap();
    assert!(reopened.matches_project(&e.drawing.borrow()));
    assert!(reopened.frame_pixels(0).unwrap() == hidden);
    assert!(reopened.frame_pixels(1).unwrap() == visible);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(e.drawing.borrow().frame_count(), 1);
    assert!(e.drawing.borrow().pixels() == visible);
}

#[test]
fn blank_frame_timing_can_be_fixed_before_opening_a_gif_export_dialog() {
    let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
    let mut h = mount(&e);
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    click(&mut h, "Manage");
    replace_field(&mut h, "Active duration", "9");
    click(&mut h, "Set time");
    click(&mut h, "Back");
    click(&mut h, "Export GIF…");
    assert!(
        e.message
            .peek()
            .contains("GIF frames must last at least 20 ms")
    );
    assert!(!e.busy.peek());
    click(&mut h, "Manage");
    replace_field(&mut h, "Active duration", "0");
    click(&mut h, "Set time");
    assert!(e.drawing.borrow().check_animated_gif().is_ok());
    ctrl(&mut h, Key::Char('z'));
    ctrl(&mut h, Key::Char('z'));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().frame_count(), 0);
    assert!(disabled(&mut h, "Manage"));
}

#[test]
fn timeline_pdf_uses_every_frame_and_keeps_draft_history_and_clean_state() {
    let (dir, e) = test_editor(overlap());
    let request = Rc::new(std::cell::Cell::new(None));
    let chosen = request.clone();
    let editor = e.clone();
    let mut h = Harness::new(Size { w: 640., h: 400. }, 1., move || {
        view(
            editor,
            Rc::new(move |action| chosen.set(Some(action))),
            || panic!("unexpected quit"),
        )
    });
    h.frame();
    click(&mut h, "Frames");
    assert!(disabled(&mut h, "Timeline PDF…"));
    click(&mut h, "Timeline PDF…");
    assert!(request.get().is_none());
    let pdf = FileAction::Write(Format::TimelinePdf);
    let missing = dir.path().join("Missing.pdf");
    e.chosen(pdf, Ok(Some(missing.clone())));
    assert!(!missing.exists());
    assert!(e.message.peek().contains("Export failed"));
    assert!(!e.dirty.get());
    click(&mut h, "Capture");
    click(&mut h, "Copy frame");
    let paper = e.paper.get();
    h.click(Point {
        x: paper.x + paper.w * 0.3,
        y: paper.y + paper.h * 0.7,
    });
    h.frame();
    let original = e.drawing.borrow().frame_pixels(0).unwrap();
    let copy = e.drawing.borrow().frame_pixels(1).unwrap();
    assert!(original != copy);
    click(&mut h, "Frames");
    click(&mut h, "Preview");
    click(&mut h, "Timeline PDF…");
    assert!(request.take() == Some(pdf));
    assert!(e.busy.peek());
    assert!(disabled(&mut h, "Timeline PDF…"));
    let before = e.drawing.borrow().revision();
    let path = dir.path().join("Exposure");
    e.chosen(pdf, Ok(Some(path.clone())));
    h.frame();
    assert!(!e.busy.peek());
    let bytes = std::fs::read(path.with_extension("pdf")).unwrap();
    assert!(bytes == e.drawing.borrow().animation_pdf().unwrap());
    assert!(bytes.windows(8).any(|s| s == b"/Count 2"));
    assert!(bytes != e.drawing.borrow().pdf().unwrap());
    assert_eq!(Format::TimelinePdf.glob(), "*.[pP][dD][fF]");
    assert!(e.dirty.get());
    assert!(
        e.recovery
            .borrow_mut()
            .restore()
            .unwrap()
            .unwrap()
            .matches_project(&e.drawing.borrow())
    );
    assert_eq!(before, e.drawing.borrow().revision());
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == original);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == copy);
    e.chosen(
        FileAction::Write(Format::Crow),
        Ok(Some(dir.path().join("Exposure.crow"))),
    );
    h.frame();
    assert!(!e.dirty.get());
    click(&mut h, "Timeline PDF…");
    assert!(request.take() == Some(pdf));
    e.chosen(pdf, Ok(Some(dir.path().join("Saved.pdf"))));
    assert!(std::fs::read(dir.path().join("Saved.pdf")).unwrap() == bytes);
    assert!(!e.dirty.get());
    assert!(e.recovery.borrow_mut().restore().unwrap().is_none());
}

#[test]
fn smudge_transports_existing_paint_and_recovers_a_single_edit_and_preset() {
    let mut d = Drawing::new(128, 96).unwrap();
    let mut pixels = Vec::new();
    for _ in 0..96 {
        pixels.extend([255, 0, 0, 255].repeat(64));
        pixels.extend([0, 0, 255, 128].repeat(64));
    }
    let index = d.add_raster("Two colors".into(), pixels.clone()).unwrap();
    let (dir, e) = test_editor(d);
    let mut h = mount(&e);
    let revision = e.drawing.borrow().revision();
    let button = h.find("Smudge");
    let resting = h.frame().data().to_vec();
    h.pointer_move(Point {
        x: button.x + button.w * 0.5,
        y: button.y + button.h * 0.5,
    });
    assert!(h.frame().data() != resting);
    click(&mut h, "Smudge");
    assert_eq!(e.paint.tool.peek(), Tool::Smudge);
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(disabled(&mut h, "Smudge"));
    click(&mut h, "Smudge strength");
    click(&mut h, "Brush softness");
    click(&mut h, "Protect painted alpha");
    e.diameter.set(24.);
    e.color.set("incomplete".into());
    let strength = e.paint.opacity.peek();
    let softness = e.paint.softness.peek();
    assert!(strength > 0. && strength < 100. && softness > 0. && softness < 100.);
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Pull");
    click(&mut h, "Save new");
    assert!(e.message.peek().contains("Preset saved"));
    click(&mut h, "Done");
    assert_eq!(e.drawing.borrow().revision(), revision);
    let paper = e.paper.get();
    let point = |x: f32| Point {
        x: paper.x + paper.w * x / 128.,
        y: paper.y + paper.h * 0.5,
    };
    for cancel in [true, false] {
        h.pointer_move(point(57.));
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(point(67.));
        h.key(Key::Char('b'), Modifiers::default());
        assert_eq!(e.paint.tool.peek(), Tool::Smudge);
        h.pointer_move(point(75.));
        h.frame();
        let moved = e.drawing.borrow().layer_pixels(index);
        assert!(moved != pixels);
        if cancel {
            h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        }
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        if cancel {
            assert_eq!(e.drawing.borrow().revision(), revision);
            assert!(e.drawing.borrow().layer_pixels(index) == pixels);
        }
    }
    let smeared = e.drawing.borrow().layer_pixels(index);
    assert!(
        smeared
            .chunks_exact(4)
            .zip(pixels.chunks_exact(4))
            .all(|(after, before)| after[3] == before[3] && after[1] == 0)
    );
    assert!(
        smeared
            .chunks_exact(4)
            .enumerate()
            .any(|(i, p)| i % 128 >= 64 && p[0] > 0)
    );
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(index) == pixels);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().layer_pixels(index) == smeared);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    let mut h = mount(&e);
    assert!(e.drawing.borrow().layer_pixels(index) == smeared);
    e.color.set("#00ff00".into());
    tool(&mut h, 1);
    click(&mut h, "Pull");
    assert_eq!(e.paint.tool.peek(), Tool::Smudge);
    assert!(e.paint.alpha_lock.peek());
    assert_eq!(e.color.peek(), "#00ff00");
    assert_eq!(e.diameter.peek(), 24.);
    assert_eq!(e.paint.opacity.peek(), strength.round());
    assert_eq!(e.paint.softness.peek(), softness.round());
    let file = dir.path().join("Smudge.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(file.clone())));
    assert!(crate::open(&file).unwrap().layer_pixels(index) == smeared);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(index) == pixels);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().layer_pixels(index) == smeared);
    for (key, expected) in [
        ('g', Tool::Fill),
        ('m', Tool::Smudge),
        ('b', Tool::Brush),
        ('v', Tool::Vector),
        ('M', Tool::Smudge),
    ] {
        h.key(Key::Char(key), Modifiers::default());
        h.frame();
        assert_eq!(e.paint.tool.peek(), expected);
        assert!(!e.eraser.peek());
    }
}

#[test]
fn visible_fill_obeys_ink_boundaries_while_editing_only_selected_paint() {
    let mut d = Drawing::new(128, 96).unwrap();
    d.set_brush(0x111111, 12.).unwrap();
    let line = d.add_line(64., 0., 64., 96.).unwrap();
    let ink = d.layer_pixels(line);
    let (dir, e) = test_editor(d);
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    let layer = e.layers.index(&e.drawing.borrow()).unwrap();
    e.color.set("#1168ca".into());
    click(&mut h, "Fill visible");
    assert_eq!(e.paint.tool.peek(), Tool::FillVisible);
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    let paper = e.paper.get();
    let at = Point {
        x: paper.x + paper.w * 0.2,
        y: paper.y + paper.h * 0.5,
    };
    h.click(at);
    h.frame();
    let filled = e.drawing.borrow().layer_pixels(layer);
    assert_eq!(&filled[..4], &[17, 104, 202, 255]);
    assert_eq!(&filled[384..388], &[0, 0, 0, 0]);
    assert!(e.drawing.borrow().layer_pixels(line) == ink);
    ctrl(&mut h, Key::Char('z'));
    assert!(
        e.drawing
            .borrow()
            .layer_pixels(layer)
            .iter()
            .all(|&v| v == 0)
    );
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().layer_pixels(layer) == filled);
    let path = dir.path().join("Boundaries.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    let opened = crate::open(&path).unwrap();
    assert!(opened.layer_pixels(line) == ink);
    assert!(opened.layer_pixels(layer) == filled);
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Boundaries");
    click(&mut h, "Save new");
    click(&mut h, "Done");
    ctrl(&mut h, Key::Char('z'));
    click(&mut h, "Flood fill");
    h.click(at);
    h.frame();
    assert_eq!(
        &e.drawing.borrow().layer_pixels(layer)[384..388],
        &[17, 104, 202, 255]
    );
    tool(&mut h, 1);
    click(&mut h, "Boundaries");
    assert_eq!(e.paint.tool.peek(), Tool::FillVisible);
    ctrl(&mut h, Key::Char('z'));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().layer_count(), 1);
    let revision = e.drawing.borrow().revision();
    h.click(at);
    h.frame();
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.message.peek().contains("paint layer"));
}

#[test]
fn lettering_history_and_verified_copy_leave_open_drawing_and_recovery_untouched() {
    let (dir, e) = test_editor(overlap());
    e.checkpoint(None);
    let original = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
    let revision = e.drawing.borrow().revision();
    let history = e.drawing.borrow().undo_len();
    let draft = || std::fs::read(dir.path().join("draft-b")).unwrap();
    let before = draft();
    let source = dir.path().join("source.crow");
    let fixture = include_bytes!("../../../fixtures/lettering.crow");
    std::fs::write(&source, fixture).unwrap();
    let request = Rc::new(std::cell::Cell::new(None));
    let mut h = Harness::new(Size { w: 640., h: 400. }, 1., {
        let editor = e.clone();
        let out = request.clone();
        move || {
            view(editor, Rc::new(move |action| out.set(Some(action))), || {
                panic!("unexpected quit")
            })
        }
    });
    h.frame();
    select_command(&mut h, "Edit copy", 1);
    assert!(request.take() == Some(FileAction::OpenLettering));
    e.chosen(FileAction::OpenLettering, Ok(Some(source.clone())));
    h.frame();
    let session = e.lettering.peek().unwrap();
    let text = || session.doc.text(0..session.doc.len());
    assert_eq!(text(), "Hello!");
    for control in ["Undo text", "Redo text", "Save Copy…", "Prev", "Next"] {
        assert!(disabled(&mut h, control));
    }
    click(&mut h, "Layer text");
    h.clipboard().set(
        gravitas_ui::clipboard::Selection::Clipboard,
        "Río שלום".into(),
    );
    ctrl(&mut h, Key::Char('a'));
    ctrl(&mut h, Key::Char('v'));
    assert_eq!(text(), "Río שלום");
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(text(), "Hello!");
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(text(), "Río שלום");
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Back to drawing"));
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(text(), "Hello!");
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(text(), "Río שלום");
    click(&mut h, "Undo text");
    assert_eq!(text(), "Hello!");
    click(&mut h, "Redo text");
    assert_eq!(text(), "Río שלום");
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveLettering));
    assert!(!e.close(false));
    for control in ["Back to drawing", "Undo text", "Redo text", "Save Copy…"] {
        assert!(disabled(&mut h, control));
    }
    click(&mut h, "Layer text");
    h.type_text("busy");
    assert_eq!(text(), "Río שלום");
    e.chosen(FileAction::SaveLettering, Ok(None));
    h.frame();
    assert!(e.lettering.peek().is_some());
    click(&mut h, "Save Copy…");
    assert!(request.take() == Some(FileAction::SaveLettering));
    e.chosen(FileAction::SaveLettering, Ok(Some(source.clone())));
    h.frame();
    assert!(e.message.peek().contains("already exists"));
    assert_eq!(std::fs::read(&source).unwrap(), fixture);
    assert!(e.lettering.peek().is_some());
    click(&mut h, "Save Copy…");
    assert!(request.take() == Some(FileAction::SaveLettering));
    let copy = dir.path().join("copy.crow");
    e.chosen(FileAction::SaveLettering, Ok(Some(copy.clone())));
    h.frame();
    assert!(e.lettering.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    let saved = std::fs::read(copy).unwrap();
    let layers = crossdraw_engine::list_text_layers(&saved).unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].text, "Río שלום");
    assert_eq!(std::fs::read(source).unwrap(), fixture);
    assert!(original.matches_project(&e.drawing.borrow()));
    assert_eq!(original.pixels(), e.drawing.borrow().pixels());
    assert_eq!(revision, e.drawing.borrow().revision());
    assert_eq!(history, e.drawing.borrow().undo_len());
    assert!(e.dirty.get());
    assert_eq!(before, draft());
}

#[test]
fn lettering_rejects_bad_sources_and_guards_unsaved_changes_by_revision() {
    use gravitas_ui::text_doc::EditKind;
    let (dir, e) = test_editor(overlap());
    let source = dir.path().join("source.crow");
    for bytes in [b"invalid".to_vec(), e.drawing.borrow().encode().unwrap()] {
        std::fs::write(&source, bytes).unwrap();
        assert!(e.start_lettering(&source).is_err());
        assert!(e.lettering.peek().is_none());
    }
    std::fs::write(&source, include_bytes!("../../../fixtures/lettering.crow")).unwrap();
    e.start_lettering(&source).unwrap();
    let session = e.lettering.peek().unwrap();
    session.doc.edit(0..0, "New ", EditKind::Paste);
    assert!(!e.close(false));
    session.doc.edit(0..0, "More ", EditKind::Paste);
    e.leave_lettering(true);
    assert!(e.lettering.peek().is_some());
    for name in ["wrong.png", "no-extension"] {
        assert!(e.save_lettering(&dir.path().join(name)).is_err());
        assert!(!dir.path().join(name).exists());
    }
    assert!(!dir.path().join("no-extension.crow").exists());
    e.leave_lettering(true);
    assert!(e.lettering.peek().is_none());
    assert!(!e.dirty.get());
}

fn file_view(e: &Rc<Editor>) -> (Harness, Rc<std::cell::Cell<Option<FileAction>>>) {
    let request = Rc::new(std::cell::Cell::new(None));
    let mut h = Harness::new(crate::MIN_WINDOW, 2., {
        let editor = e.clone();
        let out = request.clone();
        move || {
            view(editor, Rc::new(move |action| out.set(Some(action))), || {
                panic!("unexpected quit")
            })
        }
    });
    h.frame();
    (h, request)
}

fn shown(h: &mut Harness, name: &str) -> bool {
    h.access_tree()
        .nodes
        .iter()
        .any(|(_, n)| n.role() == accesskit::Role::Button && n.label() == Some(name))
}

fn esc(h: &mut Harness) {
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
}

const MASKS: &[u8] = include_bytes!("../../../fixtures/masks.crow");

#[test]
fn mask_toggle_history_and_verified_copy_change_one_byte_at_minimum_size() {
    let (dir, e) = test_editor(overlap());
    e.checkpoint(None);
    let original = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
    let revision = e.drawing.borrow().revision();
    let history = e.drawing.borrow().undo_len();
    let draft = || std::fs::read(dir.path().join("draft-b")).unwrap();
    let before = draft();
    let source = dir.path().join("source.crow");
    std::fs::write(&source, MASKS).unwrap();
    let listed = crossdraw_engine::list_mask_layers(MASKS).unwrap();
    assert_eq!(
        listed.iter().map(|l| l.enabled).collect::<Vec<_>>(),
        [true, false]
    );
    let (mut h, request) = file_view(&e);
    select_command(&mut h, "Edit copy", 2);
    assert!(request.take() == Some(FileAction::OpenMask));
    e.chosen(FileAction::OpenMask, Ok(Some(source.clone())));
    h.frame();
    assert!(e.mask.peek().is_some());
    assert_eq!(h.focused_name().as_deref(), Some("Disable mask"));
    for control in ["Undo mask", "Redo mask", "Save Copy…", "Previous mask"] {
        assert!(disabled(&mut h, control));
    }
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take().is_none());

    click(&mut h, "Disable mask");
    click(&mut h, "Undo mask");
    assert!(shown(&mut h, "Disable mask"));
    assert!(!disabled(&mut h, "Redo mask"));
    assert_eq!(h.focused_name().as_deref(), Some("Disable mask"));
    h.key(
        Key::Named(NamedKey::Tab),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Next mask"));
    h.key(Key::Named(NamedKey::Space), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Enable mask"));
    let board = h
        .access_tree()
        .nodes
        .into_iter()
        .find(|(_, n)| n.label() == Some("2 of 2 · Page · Ink"))
        .expect("board label")
        .1;
    assert_eq!(board.value(), Some("2 of 2 · Page · Ink"));
    assert_eq!(board.live(), Some(accesskit::Live::Polite));
    assert!(shown(&mut h, "Enable mask"));
    assert!(disabled(&mut h, "Redo mask"));
    assert!(disabled(&mut h, "Next mask"));

    click(&mut h, "Enable mask");
    ctrl(&mut h, Key::Char('z'));
    assert!(shown(&mut h, "Enable mask"));
    ctrl(&mut h, Key::Char('y'));
    assert!(shown(&mut h, "Disable mask"));
    click(&mut h, "Undo mask");
    assert!(shown(&mut h, "Enable mask"));
    click(&mut h, "Redo mask");
    assert!(shown(&mut h, "Disable mask"));

    esc(&mut h);
    assert!(shown(&mut h, "Discard & Return"));
    ctrl(&mut h, Key::Char('z'));
    assert!(!shown(&mut h, "Discard & Return"));
    assert!(!e.message.peek().contains("Discard & Return"));
    ctrl(&mut h, Key::Char('y'));
    assert!(!e.close(false));
    h.frame();
    assert!(shown(&mut h, "Discard & Return"));
    click(&mut h, "Disable mask");
    assert!(!shown(&mut h, "Discard & Return"));
    assert!(!e.message.peek().contains("Discard & Return"));
    click(&mut h, "Enable mask");

    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveMask));
    assert!(!e.close(false));
    for control in ["Disable mask", "Undo mask", "Back to drawing", "Save Copy…"] {
        assert!(disabled(&mut h, control));
    }
    ctrl(&mut h, Key::Char('z'));
    e.chosen(FileAction::SaveMask, Ok(None));
    h.frame();
    assert!(e.mask.peek().is_some());
    click(&mut h, "Save Copy…");
    assert!(request.take() == Some(FileAction::SaveMask));
    e.chosen(FileAction::SaveMask, Ok(Some(source.clone())));
    h.frame();
    assert!(e.message.peek().contains("already exists"));
    assert!(e.mask.peek().is_some());
    assert_eq!(std::fs::read(&source).unwrap(), MASKS);
    click(&mut h, "Save Copy…");
    assert!(request.take() == Some(FileAction::SaveMask));
    let copy = dir.path().join("copy.crow");
    e.chosen(FileAction::SaveMask, Ok(Some(copy.clone())));
    h.frame();
    assert!(e.mask.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));

    let saved = std::fs::read(copy).unwrap();
    assert_eq!(saved.len(), MASKS.len());
    assert_eq!(saved.iter().zip(MASKS).filter(|(a, b)| a != b).count(), 1);
    let layers = crossdraw_engine::list_mask_layers(&saved).unwrap();
    assert_eq!(
        layers.iter().map(|l| l.enabled).collect::<Vec<_>>(),
        [true, true]
    );
    assert_eq!(layers[0], listed[0]);
    assert_eq!(std::fs::read(source).unwrap(), MASKS);
    assert!(original.matches_project(&e.drawing.borrow()));
    assert_eq!(original.pixels(), e.drawing.borrow().pixels());
    assert_eq!(revision, e.drawing.borrow().revision());
    assert_eq!(history, e.drawing.borrow().undo_len());
    assert!(e.dirty.get());
    assert_eq!(before, draft());
}

#[test]
fn mask_rejects_bad_sources_and_discards_only_on_button_click() {
    let (dir, e) = test_editor(overlap());
    let revision = e.drawing.borrow().revision();
    let pixels = e.drawing.borrow().pixels().to_vec();
    let source = dir.path().join("source.crow");
    for bytes in [b"invalid".to_vec(), e.drawing.borrow().encode().unwrap()] {
        std::fs::write(&source, bytes).unwrap();
        assert!(e.start_mask(&source).is_err());
        assert!(e.mask.peek().is_none());
    }
    std::fs::write(&source, MASKS).unwrap();
    let (mut h, request) = file_view(&e);
    e.start_mask(&source).unwrap();
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Disable mask"));
    click(&mut h, "Disable mask");
    for name in ["wrong.png", "no-extension"] {
        assert!(e.save_mask(&dir.path().join(name)).is_err());
        assert!(!dir.path().join(name).exists());
    }
    assert!(!dir.path().join("no-extension.crow").exists());
    assert!(e.mask.peek().is_some());

    esc(&mut h);
    assert!(shown(&mut h, "Discard & Return"));
    esc(&mut h);
    assert!(!e.close(false));
    h.frame();
    assert!(e.mask.peek().is_some());
    assert!(shown(&mut h, "Discard & Return"));
    click(&mut h, "Discard & Return");
    assert!(e.mask.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(request.take().is_none());
    assert_eq!(std::fs::read(&source).unwrap(), MASKS);
    assert_eq!(revision, e.drawing.borrow().revision());
    assert_eq!(pixels, e.drawing.borrow().pixels());
    assert!(!e.dirty.get());
}

#[test]
fn apng_export_writes_every_frame_from_edit_and_preview_and_keeps_history() {
    let (dir, e) = test_editor(overlap());
    let (mut h, request) = file_view(&e);
    let apng = FileAction::Write(Format::AnimatedPng);
    click(&mut h, "Frames");
    assert!(disabled(&mut h, "Export APNG…"));
    click(&mut h, "Export APNG…");
    assert!(request.take().is_none());
    click(&mut h, "Capture");
    click(&mut h, "Copy frame");
    let paper = e.paper.get();
    h.click(Point {
        x: paper.x + paper.w * 0.3,
        y: paper.y + paper.h * 0.7,
    });
    h.frame();
    let original = e.drawing.borrow().frame_pixels(0).unwrap();
    let copy = e.drawing.borrow().frame_pixels(1).unwrap();
    assert!(original != copy);
    click(&mut h, "Frames");
    click(&mut h, "Export APNG…");
    assert!(request.take() == Some(apng));
    assert!(e.busy.peek());
    assert!(disabled(&mut h, "Export APNG…"));
    let before = e.drawing.borrow().revision();
    let path = dir.path().join("Edit");
    e.chosen(apng, Ok(Some(path.clone())));
    h.frame();
    assert!(!e.busy.peek());
    let bytes = std::fs::read(path.with_extension("png")).unwrap();
    assert!(bytes == e.drawing.borrow().animated_png().unwrap());
    assert!(bytes.windows(4).any(|chunk| chunk == b"acTL"));
    assert!(bytes.windows(4).any(|chunk| chunk == b"fdAT"));
    assert_eq!(Format::AnimatedPng.extension(), "png");
    assert!(e.dirty.get());
    assert!(
        e.recovery
            .borrow()
            .restore()
            .unwrap()
            .unwrap()
            .matches_project(&e.drawing.borrow())
    );
    assert_eq!(before, e.drawing.borrow().revision());
    click(&mut h, "Preview");
    click(&mut h, "Export APNG…");
    assert!(request.take() == Some(apng));
    e.chosen(apng, Ok(Some(dir.path().join("Edit.png"))));
    h.frame();
    assert!(std::fs::read(path.with_extension("png")).unwrap() == bytes);
    assert!(e.message.peek().contains("Export failed"));
    e.chosen(
        FileAction::Write(Format::Crow),
        Ok(Some(dir.path().join("Clean.crow"))),
    );
    h.frame();
    assert!(!e.dirty.get());
    click(&mut h, "Export APNG…");
    assert!(request.take() == Some(apng));
    e.chosen(apng, Ok(Some(dir.path().join("Preview.png"))));
    assert!(std::fs::read(dir.path().join("Preview.png")).unwrap() == bytes);
    assert!(!e.dirty.get());
    assert!(e.recovery.borrow().restore().unwrap().is_none());
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == original);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().frame_pixels(1).unwrap() == copy);
}

#[test]
fn apng_refuses_inexact_timing_before_choosing_a_file_and_when_writing() {
    let (dir, e) = test_editor(overlap());
    let (mut h, request) = file_view(&e);
    let apng = FileAction::Write(Format::AnimatedPng);
    click(&mut h, "Frames");
    click(&mut h, "Capture");
    click(&mut h, "Manage");
    replace_field(&mut h, "Active duration", "65537");
    click(&mut h, "Set time");
    click(&mut h, "Back");
    assert!(!disabled(&mut h, "Export APNG…"));
    click(&mut h, "Export APNG…");
    assert!(request.take().is_none());
    assert!(!e.busy.peek());
    assert!(e.message.peek().contains("APNG timing range"));
    let path = dir.path().join("Timing.png");
    e.chosen(apng, Ok(Some(path.clone())));
    h.frame();
    assert!(!path.exists());
    assert!(e.message.peek().contains("Export failed"));
    assert!(!e.busy.peek());
    assert!(e.drawing.borrow().animated_png().is_err());
}

#[test]
fn shadows_highlights_and_photo_filter_fields_keep_ink_editable_through_history_and_reopen() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "FX");
    let original = e.drawing.borrow().pixels().to_vec();
    let mut expected = overlap();
    let mut previous = original.clone();
    let mut count = 0;
    let mut active = "Invert";
    for (name, downs, invalid, steps) in [
        (
            "Shadows / highlights",
            9,
            ("Shadows value", "lots"),
            vec![
                (
                    vec![],
                    crossdraw_engine::Adjustment::ShadowHighlight {
                        shadows: 25.,
                        highlights: 25.,
                    },
                ),
                (
                    vec![("Shadows value", "60"), ("Highlights value", "-40")],
                    crossdraw_engine::Adjustment::ShadowHighlight {
                        shadows: 60.,
                        highlights: -40.,
                    },
                ),
            ],
        ),
        (
            "Photo filter",
            10,
            ("Filter color", "orange"),
            vec![
                (
                    vec![],
                    crossdraw_engine::Adjustment::PhotoFilter {
                        color: 0xec8a28,
                        density: 25.,
                        preserve_luminosity: true,
                    },
                ),
                (
                    vec![
                        ("Filter color", "#2850ec"),
                        ("Filter density", "60"),
                        ("Preserve luminosity in photo filter", ""),
                    ],
                    crossdraw_engine::Adjustment::PhotoFilter {
                        color: 0x2850ec,
                        density: 60.,
                        preserve_luminosity: false,
                    },
                ),
            ],
        ),
    ] {
        click(&mut h, active);
        for _ in 0..downs {
            h.key(Key::Named(NamedKey::Down), Modifiers::default());
            h.frame();
        }
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.popup_count(), 0);
        assert!(!disabled(&mut h, name));
        active = name;
        assert!(e.drawing.borrow().pixels() == previous);
        for (index, (edits, adjustment)) in steps.into_iter().enumerate() {
            if index == 1 {
                replace_field(&mut h, invalid.0, invalid.1);
                click(&mut h, "Add effect");
                assert_eq!(e.drawing.borrow().adjustment_count(1), count);
                assert!(e.drawing.borrow().pixels() == previous);
            }
            for (field, text) in edits {
                if text.is_empty() {
                    click(&mut h, field);
                } else {
                    replace_field(&mut h, field, text);
                }
            }
            click(&mut h, "Add effect");
            assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
            expected.add_adjustment(1, adjustment).unwrap();
            let applied = e.drawing.borrow().pixels().to_vec();
            assert!(applied == expected.pixels());
            assert!(applied != previous);
            assert_eq!(e.drawing.borrow().layer_rgb(1), Some(0x265ba0));
            ctrl(&mut h, Key::Char('z'));
            assert_eq!(e.drawing.borrow().adjustment_count(1), count);
            assert!(e.drawing.borrow().pixels() == previous);
            ctrl(&mut h, Key::Char('y'));
            count += 1;
            assert_eq!(e.drawing.borrow().adjustment_count(1), count);
            assert!(e.drawing.borrow().pixels() == applied);
            previous = applied;
        }
    }
    let saved = dir.path().join("Filters.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(saved.clone())));
    assert!(!e.dirty.get());
    let mut reopened = crate::open(&saved).unwrap();
    assert!(reopened.matches_project(&e.drawing.borrow()));
    assert_eq!(reopened.adjustment_count(1), 4);
    assert!(reopened.pixels() == expected.pixels());
    assert_eq!(reopened.layer_rgb(1), Some(0x265ba0));
    reopened.clear_adjustments(1).unwrap();
    assert!(reopened.pixels() == original);
}

#[test]
fn mask_toggle_then_save_before_the_next_frame_locks_changes_and_returns_focus() {
    let (dir, e) = test_editor(overlap());
    let source = dir.path().join("source.crow");
    std::fs::write(&source, MASKS).unwrap();
    let (mut h, request) = file_view(&e);
    e.start_mask(&source).unwrap();
    h.frame();
    h.key(Key::Named(NamedKey::Space), Modifiers::default());
    h.key(
        Key::Char('s'),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    h.frame();
    assert!(request.take() == Some(FileAction::SaveMask));
    assert!(disabled(&mut h, "Enable mask"));
    e.chosen(FileAction::SaveMask, Ok(None));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Enable mask"));
    assert!(!disabled(&mut h, "Save Copy…"));
    h.key(
        Key::Char('z'),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    h.key(
        Key::Char('y'),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    h.key(
        Key::Char('s'),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    h.frame();
    assert!(request.take() == Some(FileAction::SaveMask));
    assert!(disabled(&mut h, "Enable mask"));
    assert!(!e.dirty.get());
}

#[test]
fn fill_tolerance_menu_fills_exact_inclusive_bands_for_flood_and_visible() {
    fn pick(h: &mut Harness, e: &Rc<Editor>, item: usize) {
        click(h, &format!("Tolerance {}", e.paint.tolerance.peek()));
        assert_eq!(h.popup_count(), 1);
        for _ in 0..=item {
            h.key(Key::Named(NamedKey::Down), Modifiers::default());
        }
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.popup_count(), 0);
        let t = [0u8, 24, 64][item];
        assert_eq!(e.paint.tolerance.peek(), t);
        h.find(&format!("Tolerance {t}"));
    }
    const RED: [u8; 5] = [100, 124, 164, 165, 100];
    const INK: [u8; 4] = [17, 104, 202, 255];
    let band = |i: usize| (i % 128 / 25).min(4);
    let base: Vec<u8> = (0..128 * 96)
        .flat_map(|i| [RED[band(i)], 50, 80, 255])
        .collect();
    let clear = vec![0u8; base.len()];
    let expect = |reach: usize, under: &[u8]| -> Vec<u8> {
        let p = under.chunks(4).enumerate();
        p.flat_map(|(i, p)| {
            if band(i) < reach {
                INK
            } else {
                [p[0], p[1], p[2], p[3]]
            }
        })
        .collect()
    };
    let mut d = Drawing::new(128, 96).unwrap();
    let raster = d.add_raster("Bands".into(), base.clone()).unwrap();
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    e.color.set("#1168ca".into());
    let px = |e: &Rc<Editor>, l: usize| e.drawing.borrow().layer_pixels(l);
    let paper = e.paper.get();
    let at = Point {
        x: paper.x + paper.w * 10.5 / 128.,
        y: paper.y + paper.h * 48.5 / 96.,
    };
    for visible in [false, true] {
        if visible {
            click(&mut h, "+ Paint");
        }
        let layer = e.layers.index(&e.drawing.borrow()).unwrap();
        assert_eq!(layer == raster, !visible);
        let under = if visible { clear.clone() } else { base.clone() };
        assert!(px(&e, layer) == under);
        click(
            &mut h,
            if visible {
                "Fill visible"
            } else {
                "Flood fill"
            },
        );
        if visible {
            assert_eq!(e.paint.tool.peek(), Tool::FillVisible);
        } else {
            assert_eq!(e.paint.tolerance.peek(), 0);
            h.find("Tolerance 0");
        }
        for item in 0..3 {
            pick(&mut h, &e, item);
            h.click(at);
            h.frame();
            let want = expect(item + 1, &under);
            let got = px(&e, layer);
            assert!(got == want, "visible={visible} item={item}");
            let n = (48 * 128 + 25 * (item + 1)) * 4;
            assert_eq!(&got[n - 4..n], &INK);
            assert_eq!(&got[n..n + 4], &under[n..n + 4]);
            assert_eq!(&got[got.len() - 4..], &under[under.len() - 4..]);
            if visible {
                assert!(px(&e, raster) == base);
            }
            assert_eq!(e.layers.index(&e.drawing.borrow()), Some(layer));
            ctrl(&mut h, Key::Char('z'));
            assert!(px(&e, layer) == under);
            ctrl(&mut h, Key::Char('y'));
            assert!(px(&e, layer) == want);
            ctrl(&mut h, Key::Char('z'));
            assert!(px(&e, layer) == under);
        }
    }
    let layer = e.layers.index(&e.drawing.borrow()).unwrap();
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Loose");
    click(&mut h, "Save new");
    click(&mut h, "Done");
    pick(&mut h, &e, 0);
    tool(&mut h, 1);
    click(&mut h, "Loose");
    assert_eq!(e.paint.tool.peek(), Tool::FillVisible);
    assert_eq!(e.paint.tolerance.peek(), 64);
    h.find("Tolerance 64");
    h.click(at);
    h.frame();
    assert!(px(&e, layer) == expect(3, &clear));
    assert!(px(&e, raster) == base);
}

#[test]
fn visible_fill_keeps_exact_paper_matching_and_positive_tolerance_sees_white_ink() {
    let mut d = Drawing::new(128, 96).unwrap();
    let mut pixels = vec![0; 128 * 96 * 4];
    for row in pixels.chunks_exact_mut(128 * 4) {
        row[64 * 4..65 * 4].fill(255);
    }
    let wall = d.add_raster("White".into(), pixels.clone()).unwrap();
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    click(&mut h, "Fill visible");
    e.color.set("#1168ca".into());
    let layer = e.layers.index(&e.drawing.borrow()).unwrap();
    for tolerance in [0, 24, 64] {
        e.paint.tolerance.set(tolerance);
        h.frame();
        let paper = e.paper.get();
        h.click(Point {
            x: paper.x + paper.w * 0.2,
            y: paper.y + paper.h * 0.5,
        });
        h.frame();
        let filled = e.drawing.borrow().layer_pixels(layer);
        for row in filled.chunks_exact(128 * 4) {
            assert_eq!(&row[..4], &[17, 104, 202, 255]);
            if tolerance == 0 {
                assert_eq!(&row[127 * 4..], &[17, 104, 202, 255]);
            } else {
                assert_eq!(&row[63 * 4..64 * 4], &[17, 104, 202, 255]);
                assert!(row[64 * 4..].iter().all(|&v| v == 0));
            }
        }
        assert!(e.drawing.borrow().layer_pixels(wall) == pixels);
        ctrl(&mut h, Key::Char('z'));
    }
}

#[test]
fn fill_gap_and_expand_menus_close_one_pixel_outline_gap_and_grow_into_ink() {
    const CHOICES: [u8; 4] = [0, 1, 2, 4];
    const INK: [u8; 4] = [17, 104, 202, 255];
    fn choose(h: &mut Harness, e: &Editor, name: &str, get: fn(&Editor) -> u8, item: usize) {
        click(h, &format!("{name} {}", get(e)));
        assert_eq!(h.popup_count(), 1);
        for _ in 0..=item {
            h.key(Key::Named(NamedKey::Down), Modifiers::default());
        }
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.popup_count(), 0);
        assert_eq!(get(e), CHOICES[item]);
        h.find(&format!("{name} {}", CHOICES[item]));
    }
    let square = |x: usize, y: usize| (20..=60).contains(&x) && (20..=60).contains(&y);
    let inside = |x: usize, y: usize| (21..=59).contains(&x) && (21..=59).contains(&y);
    let wall = |x: usize, y: usize| square(x, y) && !inside(x, y) && (x, y) != (60, 40);
    let outline: Vec<u8> = (0..128 * 96)
        .flat_map(|i| {
            if wall(i % 128, i / 128) {
                [17, 17, 17, 255]
            } else {
                [0; 4]
            }
        })
        .collect();
    // Gap 0 leaks through (60, 40) to every non-wall pixel. Any positive gap only
    // bridges (60, 40): every other pair of wall pixels on a row or column is either
    // adjacent or 39 apart. Expand 1 adds the 4-adjacent ring including the bridge,
    // expand 2 adds the four corners, and later rounds find only open pixels.
    let expect = |gap: u8, expand: u8, under: &[u8]| -> Vec<u8> {
        under
            .chunks(4)
            .enumerate()
            .flat_map(|(i, p)| {
                let (x, y) = (i % 128, i / 128);
                let corner = (x == 20 || x == 60) && (y == 20 || y == 60);
                let hit = if gap == 0 {
                    assert_eq!(expand, 0);
                    !wall(x, y)
                } else {
                    inside(x, y) || (square(x, y) && (expand >= 2 || (expand == 1 && !corner)))
                };
                if hit { INK } else { [p[0], p[1], p[2], p[3]] }
            })
            .collect()
    };
    let mut d = Drawing::new(128, 96).unwrap();
    let line = d.add_raster("Outline".into(), outline.clone()).unwrap();
    let (dir, e) = test_editor(d);
    let mut h = mount(&e);
    e.color.set("#1168ca".into());
    let px = |l: usize| e.drawing.borrow().layer_pixels(l);
    for visible in [false, true] {
        if visible {
            click(&mut h, "+ Paint");
        }
        let layer = e.layers.index(&e.drawing.borrow()).unwrap();
        assert_eq!(layer == line, !visible);
        let under = if visible {
            vec![0; outline.len()]
        } else {
            outline.clone()
        };
        assert!(px(layer) == under);
        click(
            &mut h,
            if visible {
                "Fill visible"
            } else {
                "Flood fill"
            },
        );
        let tool = if visible {
            Tool::FillVisible
        } else {
            Tool::Fill
        };
        assert_eq!(e.paint.tool.peek(), tool);
        assert_eq!(
            (
                e.paint.tolerance.peek(),
                e.paint.gap.peek(),
                e.paint.expand.peek()
            ),
            (0, 0, 0)
        );
        let t = h.find("Tolerance 0");
        let g = h.find("Gap 0");
        let x = h.find("Expand 0");
        assert!((g.y, g.x) > (t.y, t.x) && (x.y, x.x) > (g.y, g.x));
        let steps = [(0, 0), (1, 0), (2, 0), (3, 0), (3, 1), (3, 2), (3, 3)];
        for (n, &(gi, xi)) in steps.iter().enumerate() {
            choose(&mut h, &e, "Gap", |e| e.paint.gap.peek(), gi);
            choose(&mut h, &e, "Expand", |e| e.paint.expand.peek(), xi);
            let paper = e.paper.get();
            let at = |x: f32| Point {
                x: paper.x + paper.w * (x + 0.5) / 128.,
                y: paper.y + paper.h * 40.5 / 96.,
            };
            if gi == 1 {
                let before = e.drawing.borrow().revision();
                h.click(at(60.));
                h.frame();
                assert!(e.message.peek().contains("Fill left the pixels unchanged"));
                assert_eq!(e.drawing.borrow().revision(), before);
                assert!(px(layer) == under);
            }
            h.click(at(40.));
            h.frame();
            let want = expect(CHOICES[gi], CHOICES[xi], &under);
            let got = px(layer);
            if gi == 1 {
                let before = e.drawing.borrow().revision();
                h.click(at(40.));
                h.frame();
                assert!(e.message.peek().contains("Fill left the pixels unchanged"));
                assert_eq!(e.drawing.borrow().revision(), before);
                assert!(px(layer) == want);
            }
            assert!(got == want, "visible={visible} gap={gi} expand={xi}");
            let at_px = |x: usize, y: usize| &got[(y * 128 + x) * 4..(y * 128 + x) * 4 + 4];
            assert_eq!(at_px(0, 0) == INK, gi == 0);
            assert_eq!(at_px(61, 40) == INK, gi == 0);
            assert_eq!(at_px(60, 40) == INK, gi == 0 || xi >= 1);
            assert_eq!(at_px(20, 40) == INK, gi > 0 && xi >= 1);
            assert_eq!(at_px(20, 20) == INK, gi > 0 && xi >= 2);
            assert!(
                px(line)
                    == if visible {
                        outline.clone()
                    } else {
                        got.clone()
                    }
            );
            assert_eq!(e.layers.index(&e.drawing.borrow()), Some(layer));
            assert_eq!(e.paint.tool.peek(), tool);
            ctrl(&mut h, Key::Char('z'));
            assert!(px(layer) == under);
            ctrl(&mut h, Key::Char('y'));
            assert!(px(layer) == want);
            if n + 1 == steps.len() {
                let path = dir.path().join(format!("Gap{visible}.crow"));
                e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
                let opened = crate::open(&path).unwrap();
                assert!(opened.layer_pixels(layer) == want);
                if visible {
                    assert!(opened.layer_pixels(line) == outline);
                }
            }
            ctrl(&mut h, Key::Char('z'));
            assert!(px(layer) == under);
        }
        choose(&mut h, &e, "Gap", |e| e.paint.gap.peek(), 0);
        choose(&mut h, &e, "Expand", |e| e.paint.expand.peek(), 0);
    }
}

#[test]
fn lasso_copies_cuts_and_moves_concave_polygon_exactly_through_history_and_reopen() {
    use gravitas_ui::clipboard::Selection;
    let px = |x: u32, y: u32| [(x * 2) as u8, (y * 2) as u8, 160u8, 255u8];
    let inside = |x: u32, y: u32| {
        (20..60).contains(&x)
            && (20..60).contains(&y)
            && !((32..48).contains(&x) && (32..60).contains(&y))
    };
    let polygon: Vec<[f32; 2]> = vec![
        [20., 20.],
        [60., 20.],
        [60., 60.],
        [48., 60.],
        [48., 32.],
        [32., 32.],
        [32., 60.],
        [20., 60.],
    ];
    let shifted: Vec<[f32; 2]> = polygon.iter().map(|&[x, y]| [x + 12., y - 8.]).collect();
    let art: Vec<u8> = (0..96u32)
        .flat_map(|y| (0..128u32).flat_map(move |x| px(x, y)))
        .collect();
    let clip: Vec<u8> = (20..60u32)
        .flat_map(|y| (20..60u32).flat_map(move |x| if inside(x, y) { px(x, y) } else { [0; 4] }))
        .collect();
    let moved: Vec<u8> = (0..96u32)
        .flat_map(|y| {
            (0..128u32).flat_map(move |x| {
                if x >= 12 && y + 8 < 96 && inside(x - 12, y + 8) {
                    px(x - 12, y + 8)
                } else if inside(x, y) {
                    [0; 4]
                } else {
                    px(x, y)
                }
            })
        })
        .collect();
    let cut: Vec<u8> = (0..96u32)
        .flat_map(|y| (0..128u32).flat_map(move |x| if inside(x, y) { [0; 4] } else { px(x, y) }))
        .collect();
    let offer = |h: &mut Harness| {
        let got = Rc::new(std::cell::RefCell::new(None));
        let slot = got.clone();
        h.clipboard()
            .read_data(Selection::Clipboard, &["image/png"], move |data| {
                *slot.borrow_mut() = data.map(|data| data.bytes);
            });
        let bytes = got
            .borrow_mut()
            .take()
            .expect("memory clipboard answers at once with a PNG");
        let rgba = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
        assert_eq!((rgba.width(), rgba.height()), (40, 40));
        rgba.take()
    };
    let lasso_mode = |h: &mut Harness| {
        h.access_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == accesskit::Role::Button && n.label() == Some("Cut lasso"))
    };
    let mut d = Drawing::new(128, 96).unwrap();
    d.add_raster("Ink".into(), art.clone()).unwrap();
    let (dir, e) = test_editor(d);
    let mut h = mount(&e);
    let points = || e.lasso.points.peek();
    assert!(!lasso_mode(&mut h));
    tool(&mut h, 6);
    assert!(lasso_mode(&mut h));
    for name in ["Copy lasso", "Cut lasso", "Move lasso"] {
        assert!(disabled(&mut h, name), "{name}");
    }

    let canvas = e.paper.get();
    for &[x, y] in &polygon[..3] {
        h.click(Point {
            x: canvas.x + canvas.w * x / 128.,
            y: canvas.y + canvas.h * y / 96.,
        });
        h.frame();
    }
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(points(), polygon[..3].to_vec());

    replace_field(&mut h, "Vertex X", "48.5");
    replace_field(&mut h, "Vertex Y", "60");
    click(&mut h, "Add point");
    assert!(e.message.peek().contains("whole pixel"));
    assert_eq!(points().len(), 3);
    replace_field(&mut h, "Vertex X", "129");
    click(&mut h, "Add point");
    assert_eq!(points().len(), 3);
    for &[x, y] in &polygon[3..] {
        replace_field(&mut h, "Vertex X", &x.to_string());
        replace_field(&mut h, "Vertex Y", &y.to_string());
        click(&mut h, "Add point");
    }
    assert_eq!(points(), polygon);
    click(&mut h, "Add point");
    assert_eq!(points(), polygon);

    replace_field(&mut h, "Vertex X", "100");
    replace_field(&mut h, "Vertex Y", "90");
    click(&mut h, "Add point");
    assert_eq!(points().len(), 9);
    click(&mut h, "Vertex X");
    h.key(Key::Named(NamedKey::Backspace), Modifiers::default());
    h.frame();
    assert_eq!(points().len(), 9);
    replace_field(&mut h, "Vertex X", "100");
    click(&mut h, "Add point");
    assert_eq!(points().len(), 9);
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    h.key(Key::Named(NamedKey::Backspace), Modifiers::default());
    h.frame();
    assert_eq!(points(), polygon);
    assert!(!e.dirty.get());

    for name in ["Copy lasso", "Cut lasso", "Move lasso"] {
        assert!(!disabled(&mut h, name), "{name}");
    }
    let revision = e.drawing.borrow().revision();
    h.clipboard().set(Selection::Clipboard, "stale".into());
    ctrl(&mut h, Key::Char('c'));
    assert_eq!(
        h.clipboard().offered_types(Selection::Clipboard),
        ["image/png"]
    );
    let rgba = offer(&mut h);
    assert!(rgba == clip);
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.drawing.borrow().layer_pixels(0) == art);
    assert!(!e.dirty.get());

    replace_field(&mut h, "Lasso offset X", "1.5");
    click(&mut h, "Move lasso");
    assert!(e.message.peek().contains("whole pixel lasso offset"));
    replace_field(&mut h, "Lasso offset X", "69");
    replace_field(&mut h, "Lasso offset Y", "0");
    click(&mut h, "Move lasso");
    assert!(e.message.peek().contains("within the canvas"));
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.drawing.borrow().layer_pixels(0) == art);
    assert_eq!(points(), polygon);

    replace_field(&mut h, "Lasso offset X", "12");
    replace_field(&mut h, "Lasso offset Y", "-8");
    click(&mut h, "Move lasso");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(e.drawing.borrow().layer_pixels(0) == moved);
    assert_eq!(points(), shifted);
    assert!(e.dirty.get());
    ctrl(&mut h, Key::Char('z'));
    assert!(lasso_mode(&mut h));
    assert!(e.drawing.borrow().layer_pixels(0) == art);
    assert_eq!(points(), polygon);
    ctrl(&mut h, Key::Char('y'));
    assert!(lasso_mode(&mut h));
    assert!(e.drawing.borrow().layer_pixels(0) == moved);
    assert_eq!(points(), shifted);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(0) == art);
    assert_eq!(points(), polygon);

    let revision = e.drawing.borrow().revision();
    click(&mut h, "Protect painted alpha");
    assert!(e.paint.alpha_lock.peek());
    assert_eq!(points(), polygon);
    assert!(disabled(&mut h, "Cut lasso"));
    assert!(!disabled(&mut h, "Copy lasso"));
    h.clipboard().set(Selection::Clipboard, "stale".into());
    ctrl(&mut h, Key::Char('x'));
    assert_ne!(
        h.clipboard().offered_types(Selection::Clipboard),
        ["image/png"]
    );
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.drawing.borrow().layer_pixels(0) == art);
    click(&mut h, "Protect painted alpha");
    assert!(!e.paint.alpha_lock.peek());
    assert_eq!(points(), polygon);
    assert!(!disabled(&mut h, "Cut lasso"));

    ctrl(&mut h, Key::Char('x'));
    assert_eq!(
        h.clipboard().offered_types(Selection::Clipboard),
        ["image/png"]
    );
    let rgba = offer(&mut h);
    assert!(rgba == clip);
    assert!(e.drawing.borrow().layer_pixels(0) == cut);
    assert_eq!(points(), polygon);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().layer_pixels(0) == art);
    assert_eq!(points(), polygon);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().layer_pixels(0) == cut);
    assert!(lasso_mode(&mut h));

    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert!(!lasso_mode(&mut h));
    h.key(
        Key::Char('L'),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    h.frame();
    assert!(lasso_mode(&mut h));
    assert!(e.drawing.borrow().layer_pixels(0) == cut);

    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert!(e.drawing.borrow().layer_pixels(0) == cut);
    let path = dir.path().join("lasso.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(!e.dirty.get());
    let reopened = crate::open(&path).unwrap();
    assert!(reopened.matches_project(&e.drawing.borrow()));
    assert!(reopened.layer_pixels(0) == cut);
    e.history(false);
    assert!(e.drawing.borrow().layer_pixels(0) == art);
}

#[test]
fn lasso_actions_need_three_points_on_visible_unlocked_paint_and_keys_follow_focus() {
    let lasso_mode = |h: &mut Harness| {
        h.access_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == accesskit::Role::Button && n.label() == Some("Cut lasso"))
    };
    let actions = ["Copy lasso", "Cut lasso", "Move lasso"];
    let (_dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    tool(&mut h, 6);
    assert!(!lasso_mode(&mut h));
    assert!(e.message.peek().contains("visible paint layer"));
    assert!(!e.dirty.get());
    click(&mut h, "+ Paint");
    tool(&mut h, 6);
    assert!(lasso_mode(&mut h));
    click(&mut h, "Clear");
    assert!(e.lasso.points.peek().is_empty());
    for (x, y) in [("30", "20"), ("90", "20"), ("60", "70")] {
        replace_field(&mut h, "Vertex X", x);
        replace_field(&mut h, "Vertex Y", y);
        click(&mut h, "Add point");
    }
    assert_eq!(
        e.lasso.points.peek(),
        vec![[30., 20.], [90., 20.], [60., 70.]]
    );
    for name in actions {
        assert!(!disabled(&mut h, name), "{name}");
    }
    e.paint.alpha_lock.set(true);
    h.frame();
    assert!(disabled(&mut h, "Cut lasso"));
    assert!(!disabled(&mut h, "Copy lasso"));
    assert!(!disabled(&mut h, "Move lasso"));
    e.paint.alpha_lock.set(false);
    h.frame();
    click(&mut h, "Hide");
    for name in actions {
        assert!(disabled(&mut h, name), "{name}");
    }
    click(&mut h, "Show");
    for name in actions {
        assert!(!disabled(&mut h, name), "{name}");
    }
    e.busy.set(true);
    h.frame();
    for name in actions {
        assert!(disabled(&mut h, name), "{name}");
    }
    e.busy.set(false);
    h.frame();
    let revision = e.drawing.borrow().revision();
    click(&mut h, "Back");
    assert_eq!(e.lasso.points.peek(), vec![[30., 20.], [90., 20.]]);
    let selection = gravitas_ui::clipboard::Selection::Clipboard;
    h.clipboard().set(selection, "previous".into());
    let previous = h.clipboard().offered_types(selection);
    for key in ['c', 'x'] {
        ctrl(&mut h, Key::Char(key));
        assert_eq!(h.clipboard().offered_types(selection), previous);
        assert!(e.message.peek().contains("3 to 2048 points"));
        assert_eq!(e.drawing.borrow().revision(), revision);
    }
    for name in actions {
        assert!(disabled(&mut h, name), "{name}");
    }
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    h.key(Key::Named(NamedKey::Backspace), Modifiers::default());
    h.frame();
    assert_eq!(e.lasso.points.peek(), vec![[30., 20.]]);
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert!(!lasso_mode(&mut h));
    h.key(
        Key::Char('L'),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    h.frame();
    assert!(lasso_mode(&mut h));
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert_eq!(e.drawing.borrow().layer_count(), 3);
}

#[test]
fn nested_layers_history_follows_the_affected_layer_and_keeps_the_active_draft() {
    let (dir, e) = test_editor(overlap());
    e.checkpoint(None);
    let original = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
    let revision = e.drawing.borrow().revision();
    let history = e.drawing.borrow().undo_len();
    let draft = || std::fs::read(dir.path().join("draft-b")).unwrap();
    let before = draft();
    let source = dir.path().join("source.crow");
    std::fs::write(&source, MASKS).unwrap();
    let (mut h, request) = file_view(&e);
    select_command(&mut h, "Edit copy", 3);
    assert!(request.take() == Some(FileAction::OpenLayers));
    e.chosen(FileAction::OpenLayers, Ok(Some(source.clone())));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Hide layer"));
    for name in [
        "Previous layer",
        "Apply opacity",
        "Reset input",
        "Undo",
        "Redo",
        "Save copy & close…",
    ] {
        assert!(disabled(&mut h, name), "{name}");
    }
    click(&mut h, "Hide layer");
    click(&mut h, "Next layer");
    let selected = |h: &mut Harness, title: &str| {
        let node = h
            .access_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.label() == Some(title))
            .expect(title)
            .1;
        assert_eq!(node.value(), Some(title));
        assert_eq!(node.live(), Some(accesskit::Live::Polite));
    };
    selected(&mut h, "2 of 3 · Cover › Panel › Ink 2");
    assert!(shown(&mut h, "Hide layer"));
    replace_field(&mut h, "Layer opacity (%)", "37,5");
    assert!(disabled(&mut h, "Save copy & close…"));
    assert!(disabled(&mut h, "Next layer"));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take().is_none());
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Hide layer"));
    assert!(!disabled(&mut h, "Save copy & close…"));
    replace_field(&mut h, "Layer number", "3");
    click(&mut h, "Go");
    selected(&mut h, "3 of 3 · Page › Ink");
    assert!(disabled(&mut h, "Next layer"));
    click(&mut h, "Hide layer");
    click(&mut h, "Previous layer");
    ctrl(&mut h, Key::Char('z'));
    selected(&mut h, "3 of 3 · Page › Ink");
    assert!(shown(&mut h, "Hide layer"));
    ctrl(&mut h, Key::Char('z'));
    selected(&mut h, "2 of 3 · Cover › Panel › Ink 2");
    click(&mut h, "Undo");
    selected(&mut h, "1 of 3 · Cover › Panel");
    assert!(disabled(&mut h, "Save copy & close…"));
    assert!(disabled(&mut h, "Undo"));
    click(&mut h, "Redo");
    assert!(shown(&mut h, "Show layer"));
    ctrl(&mut h, Key::Char('y'));
    selected(&mut h, "2 of 3 · Cover › Panel › Ink 2");
    ctrl(&mut h, Key::Char('y'));
    selected(&mut h, "3 of 3 · Page › Ink");
    assert!(disabled(&mut h, "Redo"));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveLayers));
    assert!(!e.close(false));
    for name in [
        "Show layer",
        "Next layer",
        "Undo",
        "Back to drawing",
        "Save copy & close…",
    ] {
        assert!(disabled(&mut h, name), "{name}");
    }
    e.chosen(FileAction::SaveLayers, Ok(None));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Show layer"));
    click(&mut h, "Save copy & close…");
    assert!(request.take() == Some(FileAction::SaveLayers));
    e.chosen(FileAction::SaveLayers, Ok(Some(source.clone())));
    h.frame();
    assert!(e.layer_copy.peek().is_some());
    assert!(std::fs::read(&source).unwrap() == MASKS);
    let dest = dir.path().join("copy.crow");
    click(&mut h, "Save copy & close…");
    assert!(request.take() == Some(FileAction::SaveLayers));
    e.chosen(FileAction::SaveLayers, Ok(Some(dest.clone())));
    h.frame();
    assert!(e.layer_copy.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    let bytes = std::fs::read(dest).unwrap();
    let copy = crossdraw_engine::LayerVisibility::open(&bytes).unwrap();
    let layers = copy.layers();
    assert_eq!(
        layers.iter().map(|l| l.visible).collect::<Vec<_>>(),
        [false, true, false]
    );
    assert_eq!(
        layers
            .iter()
            .map(|l| copy.opacity(&l.board_id, &l.path).unwrap())
            .collect::<Vec<_>>(),
        [Some(1.), Some(0.375), Some(1.)]
    );
    assert_eq!(
        crossdraw_engine::list_mask_layers(&bytes).unwrap(),
        crossdraw_engine::list_mask_layers(MASKS).unwrap()
    );
    assert!(e.drawing.borrow().matches_project(&original));
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert_eq!(e.drawing.borrow().undo_len(), history);
    assert!(e.dirty.get());
    assert!(std::fs::read(source).unwrap() == MASKS && draft() == before);
}

#[test]
fn layer_copy_requires_valid_static_targets_and_explicit_discard() {
    let (dir, e) = test_editor(overlap());
    let source = dir.path().join("source.crow");
    let (mut h, request) = file_view(&e);
    let open = |data: &[u8]| {
        std::fs::write(&source, data).unwrap();
        e.chosen(FileAction::OpenLayers, Ok(Some(source.clone())));
    };
    for data in [
        &b"bad"[..],
        include_bytes!("../../../fixtures/animation.crow"),
    ] {
        open(data);
        h.frame();
        assert!(e.layer_copy.peek().is_none());
    }
    let mut absent = MASKS.to_vec();
    let first = absent.windows(7).position(|w| w == b"opacity").unwrap();
    absent[first] = b'X';
    open(&absent);
    h.frame();
    assert!(!shown(&mut h, "Apply opacity"));
    click(&mut h, "Hide layer");
    click(&mut h, "Next layer");
    assert!(shown(&mut h, "Apply opacity"));
    replace_field(&mut h, "Layer number", "0");
    click(&mut h, "Go");
    assert!(e.message.peek().contains("range"));
    for value in ["101", "NaN", "-1", "1,2.3"] {
        replace_field(&mut h, "Layer opacity (%)", value);
        click(&mut h, "Apply opacity");
        assert!(e.message.peek().contains("0 to 100"));
        assert!(disabled(&mut h, "Save copy & close…"));
        assert!(disabled(&mut h, "Undo"));
        ctrl(&mut h, Key::Char('s'));
        assert!(request.take().is_none());
        esc(&mut h);
        assert!(!disabled(&mut h, "Save copy & close…"));
    }
    esc(&mut h);
    assert!(shown(&mut h, "Discard & Return"));
    click(&mut h, "Hide layer");
    assert!(shown(&mut h, "Back to drawing"));
    assert!(!e.close(false));
    h.frame();
    esc(&mut h);
    assert!(e.layer_copy.peek().is_some());
    click(&mut h, "Discard & Return");
    assert!(e.layer_copy.peek().is_none());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(std::fs::read(source).unwrap() == absent);
}

#[test]
fn layer_opacity_reformatted_as_the_same_percentage_preserves_its_exact_value() {
    let (dir, e) = test_editor(overlap());
    let mut fractional = crossdraw_engine::LayerVisibility::open(MASKS).unwrap();
    let l = &fractional.layers()[0];
    fractional.set_opacity(&l.board_id, &l.path, 0.007).unwrap();
    let source = dir.path().join("fractional.crow");
    let original = fractional.save().unwrap();
    std::fs::write(&source, &original).unwrap();
    let (mut h, request) = file_view(&e);
    e.chosen(FileAction::OpenLayers, Ok(Some(source.clone())));
    h.frame();
    replace_field(&mut h, "Layer opacity (%)", "0,700");
    click(&mut h, "Apply opacity");
    assert!(disabled(&mut h, "Undo"));
    assert!(disabled(&mut h, "Save copy & close…"));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take().is_none());
    click(&mut h, "Back to drawing");
    assert!(e.layer_copy.peek().is_none());
    assert!(std::fs::read(source).unwrap() == original);
}

fn choose_mixer(h: &mut Harness, n: usize, name: &str) {
    click(h, "Channel mixer…");
    assert_eq!(h.focused_name().as_deref(), Some("New RGB mixer"));
    click(h, "New RGB mixer");
    for _ in 0..n {
        h.key(Key::Named(NamedKey::Down), Modifiers::default());
        h.frame();
    }
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert_eq!(h.popup_count(), 0);
    assert!(!disabled(h, name));
}

#[test]
fn channel_mixer_edits_keep_other_effects_and_exact_history_on_reopen() {
    use crossdraw_engine::Adjustment;
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "FX");
    click(&mut h, "Add effect");
    choose_mixer(&mut h, 1, "New RGB mixer");
    replace_field(&mut h, "Red from Red", "NaN");
    click(&mut h, "Add effect");
    assert!(e.message.peek().contains("finite numbers"));
    assert_eq!(e.drawing.borrow().adjustment_count(1), 1);
    replace_field(&mut h, "Red from Red", "0");
    replace_field(&mut h, "Red from Green", "0,25");
    replace_field(&mut h, "Red from Blue", "0.75");
    replace_field(&mut h, "Green from Red", "-0.1");
    replace_field(&mut h, "Blue from Blue", "1.1");
    click(&mut h, "Add effect");
    let rgb = Adjustment::ChannelMatrix {
        rows: [[0., 0.25, 0.75], [-0.1, 1., 0.], [0., 0., 1.1]],
    };
    assert_eq!(e.drawing.borrow().adjustment(1, 1), Some(rgb));
    choose_mixer(&mut h, 2, "New gray mixer");
    replace_field(&mut h, "Gray from Green", "0.4");
    click(&mut h, "Add effect");
    let gray = Adjustment::ChannelGray {
        weights: [0.2126, 0.4, 0.0722],
    };
    assert_eq!(e.drawing.borrow().adjustment(1, 2), Some(gray));
    let before = e.drawing.borrow().pixels().to_vec();
    let depth = e.drawing.borrow().undo_len();
    choose_mixer(&mut h, 4, "Edit RGB mixer 2");
    click(&mut h, "Update mixer");
    assert_eq!(e.drawing.borrow().undo_len(), depth);
    choose_mixer(&mut h, 4, "Edit RGB mixer 2");
    replace_field(&mut h, "Blue from Green", "-0.5");
    click(&mut h, "Update mixer");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    let changed = e.drawing.borrow().pixels().to_vec();
    assert!(changed != before);
    let rgb2 = Adjustment::ChannelMatrix {
        rows: [[0., 0.25, 0.75], [-0.1, 1., 0.], [0., -0.5, 1.1]],
    };
    assert_eq!(e.drawing.borrow().adjustment(1, 1), Some(rgb2));
    assert_eq!(e.drawing.borrow().adjustment(1, 2), Some(gray));
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().pixels() == before);
    assert_eq!(e.drawing.borrow().adjustment(1, 1), Some(rgb));
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().pixels() == changed);
    choose_mixer(&mut h, 5, "Edit gray mixer 3");
    replace_field(&mut h, "Gray from Red", "0.28");
    click(&mut h, "Update mixer");
    assert_eq!(e.drawing.borrow().undo_len(), depth + 2);
    let file = dir.path().join("Mixed.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(file.clone())));
    assert!(!e.dirty.get());
    let d = crate::open(&file).unwrap();
    assert!(d.matches_project(&e.drawing.borrow()));
    assert_eq!(d.adjustment_count(1), 3);
    assert_eq!(d.adjustment(1, 0), Some(Adjustment::Invert));
    assert_eq!(d.adjustment(1, 1), Some(rgb2));
    assert_eq!(
        d.adjustment(1, 2),
        Some(Adjustment::ChannelGray {
            weights: [0.28, 0.4, 0.0722]
        })
    );
    assert_eq!(d.layer_rgb(1), Some(0x265ba0));
    assert_eq!(d.adjustment_count(0), 0);
}

#[test]
fn channel_mixer_hue_bounds_cancel_and_draft_recovery() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    let blank = e.drawing.borrow().pixels().to_vec();
    click(&mut h, "FX");
    choose_mixer(&mut h, 3, "New black and white");
    replace_field(&mut h, "Yellows (%)", "301");
    click(&mut h, "Add effect");
    assert!(e.message.peek().contains("-200 to 300"));
    assert!(!e.dirty.get());
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    choose_mixer(&mut h, 3, "New black and white");
    for (label, value) in [
        ("Reds", "-200"),
        ("Yellows", "20"),
        ("Greens", "300"),
        ("Cyans", "-5"),
        ("Blues", "25"),
        ("Magentas", "15.25"),
    ] {
        replace_field(&mut h, &format!("{label} (%)"), value);
    }
    click(&mut h, "Add effect");
    let bw = crossdraw_engine::Adjustment::BlackWhite {
        reds: -200.,
        yellows: 20.,
        greens: 300.,
        cyans: -5.,
        blues: 25.,
        magentas: 15.25,
    };
    assert_eq!(e.drawing.borrow().adjustment(1, 0), Some(bw));
    let changed = e.drawing.borrow().pixels().to_vec();
    assert!(changed != blank);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert_eq!(e.drawing.borrow().adjustment(1, 0), Some(bw));
    assert!(e.drawing.borrow().pixels() == changed);
    let mut h = mount(&e);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().pixels() == blank);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(e.drawing.borrow().adjustment(1, 0), Some(bw));
    assert!(e.drawing.borrow().pixels() == changed);
}

#[test]
fn custom_tip_options_validate_cancel_and_recover_a_saved_preset() {
    use crossdraw_engine::{Calibration, Dynamics, Texture};
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    let revision = e.drawing.borrow().revision();
    let original = e.drawing.borrow().pixels().to_vec();
    assert!(e.paint.dynamics.peek().is_none());
    click(&mut h, "Brush tip…");
    assert_eq!(h.focused_name().as_deref(), Some("Texture · Canvas"));
    h.key(Key::Named(NamedKey::Tab), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Pressure · Linear"));
    replace_field(&mut h, "Stroke smoothing", "91");
    click(&mut h, "Apply tip");
    assert!(e.message.peek().contains("0–90%"));
    assert!(e.paint.dynamics.peek().is_none());
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    click(&mut h, "Brush tip…");
    for (field, value) in [
        ("Spacing in brush diameters", "0,6"),
        ("Stroke smoothing", "37"),
        ("Tilt boost", "78"),
        ("Texture scale", "155"),
        ("Texture depth", "85"),
    ] {
        replace_field(&mut h, field, value);
    }
    for (button, n) in [("Texture · Canvas", 6), ("Pressure · Linear", 1)] {
        click(&mut h, button);
        for _ in 0..n {
            h.key(Key::Named(NamedKey::Down), Modifiers::default());
        }
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.popup_count(), 0);
    }
    click(&mut h, "Apply tip");
    let expected = Dynamics {
        spacing: 0.6,
        smoothing: 37.,
        calibration: Calibration::Light,
        tilt_boost: 78.,
        texture: Some(Texture::Crosshatch),
        texture_scale: 155.,
        texture_depth: 85.,
    };
    assert_eq!(e.paint.dynamics.peek(), Some(expected));
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Paper");
    click(&mut h, "Save new");
    assert!(e.message.peek().contains("Preset saved"));
    click(&mut h, "Done");
    click(&mut h, "Custom tip…");
    assert_eq!(h.focused_name().as_deref(), Some("Texture · Crosshatch"));
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(e.paint.dynamics.peek(), Some(expected));
    click(&mut h, "Custom tip…");
    click(&mut h, "Classic brush");
    assert!(e.paint.dynamics.peek().is_none());
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.drawing.borrow().pixels() == original);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    let mut h = mount(&e);
    assert!(e.paint.dynamics.peek().is_none());
    tool(&mut h, 1);
    click(&mut h, "Paper");
    assert_eq!(e.paint.dynamics.peek(), Some(expected));
    assert!(e.drawing.borrow().pixels() == original);
    let point = Point {
        x: e.paper.get().x + 50.,
        y: e.paper.get().y + 45.,
    };
    h.pointer_move(point);
    h.pointer_button(MouseButton::Left, true);
    h.pointer_move(Point {
        x: point.x + 40.,
        y: point.y + 10.,
    });
    h.pointer_button(MouseButton::Left, false);
    h.frame();
    let painted = e.drawing.borrow().pixels().to_vec();
    assert!(painted != original);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().pixels() == original);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().pixels() == painted);
    let path = dir.path().join("Grain.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(!e.dirty.get());
    assert!(crate::open(&path).unwrap().pixels() == painted);
}

#[test]
fn custom_tip_requires_a_paint_layer_after_delete_and_resets_on_open() {
    let (dir, e) = test_editor(overlap());
    let mut h = mount(&e);
    click(&mut h, "+ Paint");
    click(&mut h, "Brush tip…");
    click(&mut h, "Apply tip");
    click(&mut h, "Delete");
    let revision = e.drawing.borrow().revision();
    let point = Point {
        x: e.paper.get().x + 8.,
        y: e.paper.get().y + 8.,
    };
    h.pointer_move(point);
    h.pointer_button(MouseButton::Left, true);
    h.pointer_button(MouseButton::Left, false);
    h.frame();
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert_eq!(e.drawing.borrow().layer_count(), 2);
    assert!(e.message.peek().contains("paint layer"));
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Missing");
    click(&mut h, "Save new");
    assert!(e.message.peek().contains("paint layer"));
    assert!(!dir.path().join("brushes.json").exists());
    click(&mut h, "Done");
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(e.drawing.borrow().layer_count(), 3);
    assert!(e.paint.dynamics.peek().is_some());
    let path = dir.path().join("Fresh.crow");
    std::fs::write(&path, overlap().encode().unwrap()).unwrap();
    e.chosen(FileAction::Open, Ok(Some(path)));
    h.frame();
    assert!(e.paint.dynamics.peek().is_none());
    assert!(!e.dirty.get());
}

#[test]
fn frame_playback_uses_elapsed_time_and_preserves_artwork_and_history() {
    use std::time::Duration;
    for looping in [true, false] {
        let mut drawing = overlap();
        drawing.capture_frame(100).unwrap();
        drawing.toggle_layer(1).unwrap();
        drawing.capture_frame(240).unwrap();
        let mut timeline = drawing.animation().unwrap().clone();
        timeline.set_looping(looping);
        drawing.set_animation(Some(timeline)).unwrap();
        let original = drawing.encode().unwrap();
        let history = drawing.undo_len();
        let revision = drawing.revision();
        let (_dir, e) = test_editor(drawing);
        let mut h = mount(&e);
        let verify = |index| {
            let Some(crate::transform::Mode::Frames(Some(ref view))) = e.tools.peek() else {
                panic!("missing frame")
            };
            let shown = view.frame.peek();
            assert_eq!(shown.index, index);
            assert!(shown.pixels == e.drawing.borrow().frame_pixels(index).unwrap());
        };
        click(&mut h, "Frames");
        click(&mut h, "Play");
        verify(0);
        assert_eq!(h.focused_name().as_deref(), Some("Stop"));
        h.advance(Duration::from_millis(99));
        verify(0);
        h.advance(Duration::from_millis(1));
        h.frame();
        verify(1);
        h.advance(Duration::from_millis(239));
        verify(1);
        e.busy.set(!looping);
        h.advance(Duration::from_millis(1));
        e.busy.set(false);
        h.frame();
        if looping {
            verify(0);
            h.advance(Duration::from_millis(1120));
            verify(1);
            click(&mut h, "Stop");
        }
        verify(1);
        h.find("Previous frame");
        click(&mut h, "Previous frame");
        h.advance(Duration::from_millis(500));
        verify(0);
        click(&mut h, "Back to artwork");
        click(&mut h, "Play");
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.advance(Duration::from_millis(190));
        h.frame();
        assert!(e.tools.peek().is_none());
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        let d = e.drawing.borrow();
        assert_eq!(d.revision(), revision);
        assert_eq!(d.undo_len(), history);
        assert!(Drawing::decode(&original).unwrap().matches_project(&d));
        assert!(
            Drawing::decode(&d.encode().unwrap())
                .unwrap()
                .matches_project(&d)
        );
        assert!(!e.dirty.get());
    }
}

#[test]
fn wet_mixer_settings_apply_as_one_pressure_independent_edit_and_survive_restart() {
    use crossdraw_engine::MixerBrush;
    let mut d = Drawing::new(128, 96).unwrap();
    let mut pixels = [128, 32, 63, 171].repeat(128 * 96);
    for strip in pixels.chunks_exact_mut(128 * 4) {
        strip[64 * 4..].fill(0);
    }
    let i = d.add_raster("Paint".into(), pixels.clone()).unwrap();
    let (dir, e) = test_editor(d);
    let mut h = mount(&e);
    let revision = e.drawing.borrow().revision();
    click(&mut h, "Wet mix…");
    assert_eq!(h.focused_name().as_deref(), Some("Wetness (%)"));
    replace_field(&mut h, "Paint load (%)", "101");
    click(&mut h, "Apply mix");
    assert!(e.message.peek().contains("0–100%"));
    assert_eq!(e.paint.mixer.peek(), MixerBrush::default());
    h.key(Key::Named(NamedKey::Escape), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert_eq!(e.paint.tool.peek(), Tool::Brush);
    click(&mut h, "Wet mix…");
    for (name, value) in [
        ("Wetness (%)", "33"),
        ("Paint load (%)", "80"),
        ("Mix ratio (%)", "27"),
        ("Paint flow (%)", "70"),
        ("Brush hardness (%)", "60"),
        ("Spacing in brush diameters", "0,23"),
    ] {
        replace_field(&mut h, name, value);
    }
    click(&mut h, "Apply mix");
    let settings = MixerBrush {
        wet: 33.,
        load: 80.,
        mix: 27.,
        flow: 70.,
        hardness: 0.6,
        spacing: 0.23,
    };
    assert_eq!(e.paint.tool.peek(), Tool::Mixer);
    assert_eq!(e.paint.mixer.peek(), settings);
    click(&mut h, "Protect painted alpha");
    e.color.set("#1343e7".into());
    e.diameter.set(30.);
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Gouache");
    click(&mut h, "Save new");
    assert!(e.message.peek().contains("Preset saved"));
    click(&mut h, "Done");
    assert_eq!(e.drawing.borrow().revision(), revision);
    let paper = e.paper.get();
    let point = |x: f32| Point {
        x: paper.x + paper.w * x / 128.,
        y: paper.y + paper.h * 0.5,
    };
    let mut changed = None;
    for (pressure, cancel) in [(0.7, true), (0.15, false), (1., false)] {
        e.sample(crate::Input::Pointer, point(43.), pressure, true);
        e.sample(crate::Input::Pointer, point(81.), pressure, false);
        e.finish(crate::Input::Pointer, cancel);
        h.frame();
        if !cancel {
            let result = e.drawing.borrow().layer_pixels(i);
            assert!(result != pixels);
            assert!(
                result
                    .chunks_exact(4)
                    .zip(pixels.chunks_exact(4))
                    .all(|(a, b)| a[3] == b[3])
            );
            if let Some(other) = changed {
                assert!(other == result);
            }
            changed = Some(result);
            ctrl(&mut h, Key::Char('z'));
        }
        assert!(e.drawing.borrow().layer_pixels(i) == pixels);
    }
    ctrl(&mut h, Key::Char('y'));
    let painted = changed.unwrap();
    assert!(e.drawing.borrow().layer_pixels(i) == painted);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    let mut h = mount(&e);
    assert!(e.drawing.borrow().layer_pixels(i) == painted);
    tool(&mut h, 1);
    click(&mut h, "Gouache");
    assert_eq!(e.paint.tool.peek(), Tool::Mixer);
    assert_eq!(e.paint.mixer.peek(), settings);
    assert_eq!(e.color.peek(), "#1343e7");
    assert!(e.paint.alpha_lock.peek());
    let path = dir.path().join("Mixed.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(crate::open(&path).unwrap().layer_pixels(i) == painted);
}

#[test]
fn web_smudge_picks_up_once_preserves_alpha_and_reopens_as_a_separate_preset() {
    use crate::Input;
    let mut drawing = Drawing::new(128, 96).unwrap();
    let pixels = (0..128 * 96)
        .flat_map(|i| {
            if i % 128 < 64 {
                [240, 0, 15, 255]
            } else {
                [0, 12, 209, 128]
            }
        })
        .collect::<Vec<_>>();
    let index = drawing.add_raster("Ribbon".into(), pixels.clone()).unwrap();
    let (dir, e) = test_editor(drawing);
    let mut h = mount(&e);
    let button = h.find("Web smudge");
    let idle = h.frame().data().to_vec();
    h.pointer_move(Point {
        x: button.x + button.w / 2.,
        y: button.y + button.h / 2.,
    });
    assert!(h.frame().data() != idle);
    click(&mut h, "Web smudge");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(disabled(&mut h, "Web smudge"));
    h.key(Key::Char('m'), Modifiers::default());
    assert_eq!(e.paint.tool.peek(), Tool::Smudge);
    h.key(
        Key::Char('M'),
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    );
    h.frame();
    assert_eq!(e.paint.tool.peek(), Tool::WebSmudge);
    e.diameter.set(24.);
    e.paint.opacity.set(75.);
    e.paint.softness.set(50.);
    click(&mut h, "Protect painted alpha");
    e.color.set("unfinished".into());
    tool(&mut h, 1);
    replace_field(&mut h, "Preset name", "Web");
    click(&mut h, "Save new");
    assert!(e.message.peek().contains("Preset saved"));
    click(&mut h, "Done");
    let paper = e.paper.get();
    let point = |x: f32| Point {
        x: paper.x + paper.w * x / 128.,
        y: paper.y + paper.h * 0.5,
    };
    let revision = e.drawing.borrow().revision();
    e.sample(Input::Pointer, point(54.), 1., true);
    e.finish(Input::Pointer, false);
    assert_eq!(e.drawing.borrow().revision(), revision);
    let mut first = None;
    for (pressure, cancel) in [(0.9, true), (0.05, false), (1., false)] {
        e.sample(Input::Pointer, point(54.), pressure, true);
        h.key(Key::Char('m'), Modifiers::default());
        assert_eq!(e.paint.tool.peek(), Tool::WebSmudge);
        e.sample(Input::Pointer, point(87.), pressure, false);
        let live = e.drawing.borrow().layer_pixels(index);
        assert!(live != pixels);
        assert!(
            live.chunks_exact(4)
                .zip(pixels.chunks_exact(4))
                .all(|(a, b)| a[3] == b[3])
        );
        assert!(
            live.chunks_exact(4)
                .enumerate()
                .any(|(i, p)| i % 128 >= 64 && p[0] > 0)
        );
        e.finish(Input::Pointer, cancel);
        if !cancel {
            assert!(e.drawing.borrow().layer_pixels(index) == live);
            if let Some(previous) = first {
                assert!(live == previous);
            }
            first = Some(live);
            ctrl(&mut h, Key::Char('z'));
        }
        assert!(e.drawing.borrow().layer_pixels(index) == pixels);
    }
    ctrl(&mut h, Key::Char('y'));
    let painted = first.unwrap();
    assert!(e.drawing.borrow().layer_pixels(index) == painted);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    let mut h = mount(&e);
    assert!(e.drawing.borrow().layer_pixels(index) == painted);
    e.color.set("#10a070".into());
    tool(&mut h, 1);
    click(&mut h, "Web");
    assert_eq!(e.paint.tool.peek(), Tool::WebSmudge);
    assert_eq!(e.color.peek(), "#10a070");
    assert_eq!(e.diameter.peek(), 24.);
    assert_eq!(e.paint.opacity.peek(), 75.);
    assert_eq!(e.paint.softness.peek(), 50.);
    assert!(e.paint.alpha_lock.peek());
    let path = dir.path().join("Web.crow");
    e.chosen(FileAction::Write(Format::Crow), Ok(Some(path.clone())));
    assert!(crate::open(&path).unwrap().layer_pixels(index) == painted);
}

fn point_editor() -> (tempfile::TempDir, Rc<Editor>, Harness) {
    let ink = Drawing::decode(include_bytes!("../../../fixtures/pressure.crow")).unwrap();
    let (dir, e) = test_editor(ink);
    let mut h = mount(&e);
    click(&mut h, "Hide Layers");
    click(&mut h, "Transform");
    click(&mut h, "Points");
    (dir, e, h)
}

#[test]
fn point_drag_hovers_previews_and_commits_one_zoomed_edit_after_panning() {
    let (dir, e, mut h) = point_editor();
    let pressure = e.drawing.borrow().layer_point(2, 1).unwrap().2;
    let before = e.drawing.borrow().pixels().to_vec();
    let revision = e.drawing.borrow().revision();
    e.zoom(1.75, None);
    h.frame();
    e.pan_key(NamedKey::Right);
    h.frame();
    let canvas = h.find("Drawing");
    let bounds = e.paper.get();
    let at = Point {
        x: canvas.x + bounds.x + bounds.w * 384. / 1024. + 3.,
        y: canvas.y + bounds.y + bounds.h * 480. / 768.,
    };
    let to = Point {
        x: at.x + bounds.w * 128. / 1024.,
        y: at.y - bounds.h * 64. / 768.,
    };
    assert!(canvas.contains(at) && canvas.contains(to));
    let idle = h.frame().data().to_vec();
    h.pointer_move(at);
    assert!(h.frame().data() != idle);
    h.pointer_leave();
    assert!(h.frame().data() == idle);
    h.pointer_move(at);
    h.pointer_button(MouseButton::Left, true);
    h.frame();
    assert!(e.point_drag.peek().is_some());
    h.pointer_move(Point {
        x: to.x - 5.,
        y: to.y,
    });
    h.frame();
    h.pointer_move(to);
    assert!(h.frame().data() != idle);
    assert!(e.drawing.borrow().pixels() == before);
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(!e.dirty.get());
    h.pointer_button(MouseButton::Left, false);
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(e.tools.peek() == Some(crate::transform::Mode::Point(1)));
    assert!(e.owner.get().is_none() && e.point_drag.peek().is_none());
    assert!(e.dirty.get());
    let (x, y, p) = e.drawing.borrow().layer_point(2, 1).unwrap();
    assert!(
        (x - 512.).abs() < 0.001 && (y - 416.).abs() < 0.001,
        "{x} {y}"
    );
    assert_eq!(p, pressure);
    let after = e.drawing.borrow().pixels().to_vec();
    assert!(after != before);
    ctrl(&mut h, Key::Char('z'));
    assert!(e.drawing.borrow().pixels() == before);
    ctrl(&mut h, Key::Char('y'));
    assert!(e.drawing.borrow().pixels() == after);
    drop(h);
    drop(e);
    let e = Editor::launch(dir.path(), None).unwrap();
    assert_eq!(e.drawing.borrow().layer_point(2, 1), Some((x, y, p)));
    e.history(false);
    assert!(e.drawing.borrow().pixels() == before);
}

#[test]
fn point_drag_escape_focus_loss_undo_and_leave_discard_only_the_preview() {
    let (_dir, e, mut h) = point_editor();
    let original = e.drawing.borrow().revision();
    let canvas = h.find("Drawing");
    let bounds = e.paper.get();
    let at = Point {
        x: canvas.x + bounds.x + bounds.w * 384. / 1024.,
        y: canvas.y + bounds.y + bounds.h * 480. / 768.,
    };
    for exit in ["escape", "focus", "undo", "leave"] {
        h.pointer_move(at);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point {
            x: at.x + 30.,
            y: at.y,
        });
        h.frame();
        assert!(e.point_drag.peek().is_some());
        match exit {
            "escape" => h.key(Key::Named(NamedKey::Escape), Modifiers::default()),
            "focus" => h.set_keyboard_focus(false),
            "undo" => ctrl(&mut h, Key::Char('z')),
            _ => h.pointer_leave(),
        }
        h.frame();
        assert!(
            e.owner.get().is_none() && e.point_drag.peek().is_none(),
            "{exit}"
        );
        h.pointer_move(at);
        h.pointer_button(MouseButton::Left, false);
        h.set_keyboard_focus(true);
        h.frame();
        assert_eq!(e.drawing.borrow().revision(), original);
        assert!(!e.dirty.get());
    }
    h.click(at);
    h.frame();
    assert!(e.tools.peek() == Some(crate::transform::Mode::Point(1)));
    assert_eq!(e.drawing.borrow().revision(), original);
}

#[test]
fn point_drag_pen_ignores_other_inputs_and_preserves_pressure() {
    use crate::Input;
    let (_dir, e, _h) = point_editor();
    let r = e.paper.get();
    let at = Point {
        x: r.x + r.w * 80.25 / 1024.,
        y: r.y + r.h * 700. / 768.,
    };
    let to = Point {
        x: at.x + 15.,
        y: at.y - 10.,
    };
    let before = e.drawing.borrow().layer_point(2, 0).unwrap();
    let revision = e.drawing.borrow().revision();
    e.sample(Input::Eraser(1), at, 1., true);
    e.sample(
        Input::Pointer,
        Point {
            x: r.x + 20.,
            y: r.y + 20.,
        },
        1.,
        true,
    );
    assert!(e.owner.get().is_none());
    e.sample(Input::Pen(3), at, 0.9, true);
    e.sample(Input::Pointer, to, 0.5, true);
    e.sample(Input::Pen(4), to, 0.2, false);
    e.finish(Input::Pointer, false);
    assert!(e.owner.get() == Some(Input::Pen(3)));
    e.sample(Input::Pen(3), to, 0.7, false);
    assert_eq!(e.drawing.borrow().revision(), revision);
    e.finish(Input::Pen(3), false);
    let changed = e.drawing.borrow().layer_point(2, 0).unwrap();
    assert_ne!(changed, before);
    assert_eq!(changed.2, before.2);
    e.history(false);
    assert_eq!(e.drawing.borrow().layer_point(2, 0).unwrap(), before);
    e.edit(|d| d.toggle_layer(2));
    e.sample(Input::Pen(3), at, 1., true);
    assert!(e.owner.get().is_none());
}

#[test]
fn point_drag_uses_selected_sample_at_a_closed_join_and_ignores_offscreen_neighbors() {
    let mut d = Drawing::new(128, 96).unwrap();
    d.begin(64., 48., 0.35);
    d.push(90., 38., 0.9);
    d.push(64., 48., 0.7);
    assert!(d.end());
    let (_dir, e) = test_editor(d);
    let mut h = mount(&e);
    click(&mut h, "Hide Layers");
    click(&mut h, "Transform");
    click(&mut h, "Points");
    click(&mut h, "Next");
    click(&mut h, "Next");
    let canvas = h.find("Drawing");
    let p = Point {
        x: canvas.x + canvas.w / 2.,
        y: canvas.y + canvas.h / 2.,
    };
    h.pointer_move(p);
    h.pointer_button(MouseButton::Left, true);
    h.pointer_move(Point {
        x: p.x + 22.,
        y: p.y - 12.,
    });
    h.pointer_button(MouseButton::Left, false);
    h.frame();
    assert_eq!(e.drawing.borrow().layer_point(0, 0).unwrap().0, 64.);
    assert!(e.drawing.borrow().layer_point(0, 2).unwrap().0 > 64.);
    e.zoom(3., None);
    h.frame();
    let bounds = e.paper.get();
    let x = (3. - bounds.x) / bounds.w * 128.;
    let y = (-4. - bounds.y) / bounds.h * 96.;
    e.transform(|d, i| d.move_point_xy(i, 0, x, y));
    h.frame();
    e.sample(crate::Input::Pointer, Point { x: 3., y: 1. }, 1., true);
    assert!(e.owner.get().is_none());
}

const EMBEDDED: &[u8] = include_bytes!("../../tests/embedded.crow");

#[test]
fn embedded_png_per_image_history_preview_and_saved_copy_leave_active_draft_intact() {
    let (dir, e) = test_editor(overlap());
    e.checkpoint(None);
    let revision = e.drawing.borrow().revision();
    let art = e.drawing.borrow().pixels().to_vec();
    let prior = std::fs::read(dir.path().join("draft-b")).unwrap();
    let source = dir.path().join("images.crow");
    std::fs::write(&source, EMBEDDED).unwrap();
    let replacement = dir.path().join("replace.png");
    let save_png = |r, g, b| {
        let mut file = tiny_skia::Pixmap::new(1, 1).unwrap();
        file.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
        std::fs::write(&replacement, file.encode_png().unwrap()).unwrap();
    };
    let (mut h, request) = file_view(&e);
    select_command(&mut h, "Edit copy", 4);
    assert!(request.take() == Some(FileAction::OpenSmart));
    e.chosen(FileAction::OpenSmart, Ok(Some(source.clone())));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Replace PNG…"));
    for name in [
        "Save copy & close…",
        "Previous image",
        "Undo image",
        "Redo image",
    ] {
        assert!(disabled(&mut h, name));
    }
    let preview = |h: &mut Harness| {
        let r = h.find("Embedded PNG preview");
        assert!(r.w > 200. && r.h > 32., "{r:?}");
        let p = h
            .frame()
            .pixel((2. * r.x + r.w) as u32, (2. * r.y + r.h) as u32)
            .unwrap();
        [p.red(), p.green(), p.blue()]
    };
    assert_eq!(preview(&mut h), [12, 15, 220]);
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take().is_none());
    save_png(200, 75, 90);
    ctrl(&mut h, Key::Char('o'));
    assert!(request.take() == Some(FileAction::ReplacePng));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take().is_none());
    e.chosen(FileAction::ReplacePng, Ok(Some(replacement.clone())));
    h.frame();
    assert_eq!(preview(&mut h), [200, 75, 90]);
    click(&mut h, "Next image");
    assert!(disabled(&mut h, "Undo image"));
    assert!(!disabled(&mut h, "Save copy & close…"));
    assert_eq!(preview(&mut h), [255, 230, 23]);
    save_png(60, 180, 125);
    click(&mut h, "Replace PNG…");
    assert!(request.take() == Some(FileAction::ReplacePng));
    e.chosen(FileAction::ReplacePng, Ok(Some(replacement)));
    h.frame();
    assert_eq!(preview(&mut h), [60, 180, 125]);
    ctrl(&mut h, Key::Char('z'));
    assert_eq!(preview(&mut h), [255, 230, 23]);
    h.key(Key::Named(NamedKey::PageUp), Modifiers::default());
    h.frame();
    assert_eq!(preview(&mut h), [200, 75, 90]);
    click(&mut h, "Undo image");
    assert!(disabled(&mut h, "Save copy & close…"));
    assert_eq!(preview(&mut h), [12, 15, 220]);
    click(&mut h, "Redo image");
    h.key(Key::Named(NamedKey::PageDown), Modifiers::default());
    h.frame();
    assert_eq!(preview(&mut h), [255, 230, 23]);
    ctrl(&mut h, Key::Char('y'));
    assert_eq!(preview(&mut h), [60, 180, 125]);
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveSmart));
    e.chosen(FileAction::SaveSmart, Ok(Some(source.clone())));
    h.frame();
    assert!(e.message.peek().contains("already exists"));
    assert_eq!(preview(&mut h), [60, 180, 125]);
    click(&mut h, "Save copy & close…");
    assert!(request.take() == Some(FileAction::SaveSmart));
    let path = dir.path().join("both.crow");
    e.chosen(FileAction::SaveSmart, Ok(Some(path.clone())));
    h.frame();
    assert!(!e.editing_copy());
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    let bytes = std::fs::read(path).unwrap();
    let objects = crossdraw_engine::list_smart_objects(EMBEDDED).unwrap();
    assert_eq!(objects[0].name, objects[1].name);
    let mut edited = crossdraw_engine::SmartPng::open(EMBEDDED, &objects[0].layer_id).unwrap();
    for (i, expected) in [[200, 75, 90, 255], [60, 180, 125, 255]].iter().enumerate() {
        let copy = crossdraw_engine::SmartPng::open(&bytes, &objects[i].layer_id).unwrap();
        assert_eq!(copy.rgba().unwrap(), expected);
        edited.select(i).unwrap();
        let png = tiny_skia::Pixmap::from_vec(
            expected.to_vec(),
            tiny_skia::IntSize::from_wh(1, 1).unwrap(),
        )
        .unwrap()
        .encode_png()
        .unwrap();
        assert!(edited.replace_png(&png).unwrap());
    }
    assert_eq!(bytes, edited.export().unwrap());
    assert_eq!(std::fs::read(source).unwrap(), EMBEDDED);
    assert_eq!(e.drawing.borrow().revision(), revision);
    assert!(e.drawing.borrow().pixels() == art);
    assert_eq!(std::fs::read(dir.path().join("draft-b")).unwrap(), prior);
    assert!(e.dirty.get());
}

#[test]
fn embedded_png_bad_input_identical_pixels_and_cancel_preserve_redo_and_discard_guard() {
    let (dir, e) = test_editor(overlap());
    let source = dir.path().join("images.crow");
    let png = dir.path().join("image.png");
    let (mut h, request) = file_view(&e);
    std::fs::write(&source, MASKS).unwrap();
    assert!(e.start_smart(&source, false).is_err());
    assert!(!e.editing_copy());
    std::fs::write(&source, EMBEDDED).unwrap();
    e.start_smart(&source, false).unwrap();
    h.frame();
    let replace = |h: &mut Harness, bytes: &[u8]| {
        std::fs::write(&png, bytes).unwrap();
        ctrl(h, Key::Char('o'));
        assert!(request.take() == Some(FileAction::ReplacePng));
        e.chosen(FileAction::ReplacePng, Ok(Some(png.clone())));
        h.frame();
    };
    let image = |w| {
        let mut p = tiny_skia::Pixmap::new(w, 1).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(12, 15, 220, 255));
        p.encode_png().unwrap()
    };
    replace(
        &mut h,
        &tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap(),
    );
    ctrl(&mut h, Key::Char('z'));
    replace(&mut h, &image(2));
    assert!(e.message.peek().contains("1×1"));
    replace(&mut h, b"invalid");
    assert!(e.message.peek().contains("PNG"));
    replace(&mut h, &image(1));
    assert!(e.message.peek().contains("Identical"));
    assert!(!disabled(&mut h, "Redo image"));
    ctrl(&mut h, Key::Char('y'));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveSmart));
    esc(&mut h);
    e.chosen(FileAction::SaveSmart, Ok(None));
    h.frame();
    assert!(!disabled(&mut h, "Save copy & close…"));
    assert!(!e.close(false));
    h.frame();
    assert!(shown(&mut h, "Discard & Return"));
    esc(&mut h);
    assert!(e.editing_copy());
    click(&mut h, "Discard & Return");
    assert!(!e.editing_copy());
    assert_eq!(std::fs::read(&source).unwrap(), EMBEDDED);
    assert!(!e.dirty.get());
}

const CURVES: &[u8] = include_bytes!("../../../fixtures/curves.crow");

#[test]
fn cubic_curve_drag_snaps_once_split_retains_history_and_save_returns_to_draft() {
    use crossdraw_engine::list_cubic_segments;
    let (dir, e) = test_editor(overlap());
    e.checkpoint(None);
    let draft = || std::fs::read(dir.path().join("draft-b")).unwrap();
    let active = draft();
    let revision = e.drawing.borrow().revision();
    let source = dir.path().join("curves.crow");
    std::fs::write(&source, CURVES).unwrap();
    let (mut h, request) = file_view(&e);
    select_command(&mut h, "Edit copy", 5);
    assert!(request.take() == Some(FileAction::OpenCurve));
    e.chosen(FileAction::OpenCurve, Ok(Some(source.clone())));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Cubic curve"));
    assert!(disabled(&mut h, "Save copy & close…"));
    click(&mut h, "Next curve");
    assert!(disabled(&mut h, "Next curve"));
    click(&mut h, "Previous curve");
    click(&mut h, "Snap · Off");
    for _ in 0..4 {
        h.key(Key::Named(NamedKey::Down), Modifiers::default())
    }
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert!(shown(&mut h, "Snap · Guides"));
    let r = h.find("Cubic curve");
    assert!(r.h >= 90., "{r:?}");
    let scale = ((r.w - 48.) / 580.).min((r.h - 48.) / 280.);
    let at = |x: f32, y: f32| Point {
        x: r.x + r.w / 2. + (x - 370.) * scale,
        y: r.y + r.h / 2. + (y - 240.) * scale,
    };
    let start = at(200., 100.);
    let to = at(243., 163.);
    h.pointer_leave();
    let idle = h.frame().data().to_vec();
    h.pointer_move(start);
    assert!(h.frame().data() != idle);
    for cancel in [true, false] {
        h.pointer_move(start);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(at(220., 133.));
        h.pointer_move(to);
        h.frame();
        assert!(disabled(&mut h, "Save copy & close…") && disabled(&mut h, "Undo"));
        if cancel {
            esc(&mut h)
        }
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        assert_eq!(disabled(&mut h, "Undo"), cancel);
    }
    assert!(disabled(&mut h, "Next curve"));
    click(&mut h, "Split copy…");
    assert!(request.take() == Some(FileAction::SplitCurve));
    let split = dir.path().join("split.crow");
    e.chosen(FileAction::SplitCurve, Ok(Some(split.clone())));
    h.frame();
    assert!(split.exists(), "{}", e.message.peek());
    let parts = list_cubic_segments(&std::fs::read(split).unwrap()).unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].points[0], [160., 270.]);
    assert!(e.curve.peek().is_some());
    ctrl(&mut h, Key::Char('z'));
    assert!(disabled(&mut h, "Undo") && disabled(&mut h, "Save copy & close…"));
    ctrl(&mut h, Key::Char('y'));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveCurve));
    e.chosen(FileAction::SaveCurve, Ok(Some(source.clone())));
    h.frame();
    assert!(e.curve.peek().is_some() && !disabled(&mut h, "Save copy & close…"));
    let path = dir.path().join("edited.crow");
    click(&mut h, "Save copy & close…");
    assert!(request.take() == Some(FileAction::SaveCurve));
    e.chosen(FileAction::SaveCurve, Ok(Some(path.clone())));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    let mut expected = list_cubic_segments(CURVES).unwrap();
    expected[0].points[0] = [240., 160.];
    assert_eq!(
        list_cubic_segments(&std::fs::read(path).unwrap()).unwrap(),
        expected
    );
    assert_eq!(std::fs::read(source).unwrap(), CURVES);
    assert_eq!(draft(), active);
    assert_eq!(e.drawing.borrow().revision(), revision);
}

#[test]
fn cubic_curve_keyboard_fields_preserve_pending_input_and_active_drawing() {
    let (dir, e) = test_editor(overlap());
    let path = dir.path().join("curves.crow");
    std::fs::write(&path, CURVES).unwrap();
    let (mut h, request) = file_view(&e);
    e.start_curve(&path).unwrap();
    h.frame();
    h.key(Key::Char('2'), Modifiers::default());
    h.key(Key::Named(NamedKey::Right), Modifiers::default());
    h.frame();
    assert!(!disabled(&mut h, "Undo"));
    click(&mut h, "Snap · Off");
    for _ in 0..2 {
        h.key(Key::Named(NamedKey::Down), Modifiers::default())
    }
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert!(shown(&mut h, "Snap · Pixels"));
    click(&mut h, "End anchor");
    replace_field(&mut h, "Curve X", "611,5");
    replace_field(&mut h, "Curve Y", "NaN");
    click(&mut h, "Apply");
    assert!(disabled(&mut h, "Save copy & close…") && disabled(&mut h, "Split copy…"));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take().is_none());
    replace_field(&mut h, "Curve Y", "328");
    click(&mut h, "Apply");
    assert!(!e.close(false));
    h.frame();
    assert!(shown(&mut h, "Discard & Return"));
    click(&mut h, "Undo");
    assert!(shown(&mut h, "Back to drawing"));
    click(&mut h, "Redo");
    click(&mut h, "Save copy & close…");
    let out = dir.path().join("other.crow");
    e.chosen(FileAction::SaveCurve, Ok(Some(out.clone())));
    let list = crossdraw_engine::list_cubic_segments(&std::fs::read(out).unwrap()).unwrap();
    assert_eq!(list[0].points, [[200., 100.], [541., 100.], [611.5, 328.]]);
    assert!(!e.dirty.get());
    assert_eq!(std::fs::read(path).unwrap(), CURVES);
}

#[test]
fn nested_layer_blend_history_and_saved_reopen_preserve_masks_and_other_boards() {
    use crossdraw_engine::{Blend, LayerVisibility};
    let (dir, e) = test_editor(overlap());
    let path = dir.path().join("mask.crow");
    std::fs::write(&path, MASKS).unwrap();
    e.start_layers(&path).unwrap();
    let (mut h, request) = file_view(&e);
    click(&mut h, "Hide layer");
    click(&mut h, "Next layer");
    replace_field(&mut h, "Layer opacity (%)", "42");
    assert!(disabled(&mut h, "Normal"));
    click(&mut h, "Apply opacity");
    click(&mut h, "Normal");
    for _ in 0..2 {
        h.key(Key::Named(NamedKey::Down), Modifiers::default());
    }
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert!(shown(&mut h, "Multiply"));
    click(&mut h, "Next layer");
    click(&mut h, "Undo");
    assert!(shown(&mut h, "Normal"));
    assert_eq!(
        h.access_tree()
            .nodes
            .iter()
            .find(|(_, n)| n.label() == Some("Layer opacity (%)"))
            .unwrap()
            .1
            .value(),
        Some("42")
    );
    click(&mut h, "Undo");
    click(&mut h, "Undo");
    assert!(disabled(&mut h, "Undo") && disabled(&mut h, "Save copy & close…"));
    for _ in 0..3 {
        click(&mut h, "Redo")
    }
    assert!(shown(&mut h, "Multiply"));
    let dest = dir.path().join("blend.crow");
    click(&mut h, "Save copy & close…");
    assert!(request.take() == Some(FileAction::SaveLayers));
    e.chosen(FileAction::SaveLayers, Ok(Some(dest.clone())));
    let bytes = std::fs::read(&dest).unwrap();
    let copy = LayerVisibility::open(&bytes).unwrap();
    let layers = copy.layers();
    assert_eq!(
        layers
            .iter()
            .map(|l| copy.blend_mode(&l.board_id, &l.path).unwrap())
            .collect::<Vec<_>>(),
        [
            Some(Blend::Normal),
            Some(Blend::Multiply),
            Some(Blend::Normal)
        ]
    );
    assert_eq!(
        copy.opacity(&layers[1].board_id, &layers[1].path).unwrap(),
        Some(0.42)
    );
    assert!(!layers[0].visible);
    assert_eq!(
        crossdraw_engine::list_mask_layers(&bytes).unwrap(),
        crossdraw_engine::list_mask_layers(MASKS).unwrap()
    );
    assert_eq!(std::fs::read(path).unwrap(), MASKS);
    e.start_layers(&dest).unwrap();
    h.frame();
    click(&mut h, "Next layer");
    assert!(shown(&mut h, "Multiply"));
    assert!(disabled(&mut h, "Save copy & close…"));
}

#[test]
fn linked_png_requires_named_selection_and_history_keeps_cache_and_digest_together() {
    use crossdraw_engine::{linked_png_rgba, list_linked_pngs, refresh_linked_png};
    let (dir, e) = test_editor(overlap());
    let crow = include_bytes!("../../../fixtures/linked.crow");
    let asset = include_bytes!("../../../fixtures/harbor.png");
    let source = dir.path().join("linked.crow");
    let png = dir.path().join("harbor.png");
    std::fs::write(&source, crow).unwrap();
    std::fs::write(&png, asset).unwrap();
    let id = &list_linked_pngs(crow).unwrap()[0].0.layer_id;
    let expected = refresh_linked_png(crow, id, "harbor.png", asset).unwrap();
    assert_ne!(
        linked_png_rgba(crow, id).unwrap(),
        linked_png_rgba(&expected, id).unwrap()
    );
    let (mut h, request) = file_view(&e);
    select_command(&mut h, "Edit copy", 6);
    assert!(request.take() == Some(FileAction::OpenLinked));
    e.chosen(FileAction::OpenLinked, Ok(Some(source.clone())));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Refresh PNG…"));
    assert!(disabled(&mut h, "Save copy & close…") && disabled(&mut h, "Undo image"));
    let choose = |h: &mut Harness, path: Option<&std::path::Path>| {
        ctrl(h, Key::Char('o'));
        assert!(request.take() == Some(FileAction::ReplacePng));
        e.chosen(FileAction::ReplacePng, Ok(path.map(|p| p.to_path_buf())));
        h.frame();
    };
    choose(&mut h, Some(&dir.path().join("missing.png")));
    assert!(e.message.peek().contains("Choose the PNG named harbor.png"));
    choose(&mut h, Some(&png));
    assert!(!disabled(&mut h, "Save copy & close…"));
    ctrl(&mut h, Key::Char('z'));
    assert!(disabled(&mut h, "Save copy & close…"));
    let wrong = tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap();
    std::fs::write(&png, wrong).unwrap();
    choose(&mut h, Some(&png));
    assert!(e.message.peek().contains("128 × 64"));
    choose(&mut h, None);
    assert!(disabled(&mut h, "Save copy & close…") && !disabled(&mut h, "Redo image"));
    std::fs::remove_file(&png).unwrap();
    ctrl(&mut h, Key::Char('y'));
    assert!(!disabled(&mut h, "Save copy & close…"));
    let save = dir.path().join("saved.crow");
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveSmart));
    e.chosen(FileAction::SaveSmart, Ok(Some(save.clone())));
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    assert!(std::fs::read(&source).unwrap() == crow);
    assert!(std::fs::read(&save).unwrap() == expected);
    e.start_smart(&save, true).unwrap();
    h.frame();
    std::fs::write(&png, asset).unwrap();
    choose(&mut h, Some(&png));
    assert!(e.message.peek().contains("already match"));
    assert!(disabled(&mut h, "Save copy & close…") && disabled(&mut h, "Undo image"));
}

#[test]
fn layer_panel_copy_on_selected_board_preserves_existing_edits_and_redo() {
    use crossdraw_engine::{LayerVisibility, list_text_layers};
    let (dir, e) = test_editor(overlap());
    let src = dir.path().join("masks.crow");
    let output = dir.path().join("panel.crow");
    std::fs::write(&src, MASKS).unwrap();
    e.start_layers(&src).unwrap();
    let (mut h, request) = file_view(&e);
    let save = "Save panel copy…";
    assert!(!disabled(&mut h, save));
    click(&mut h, "Hide layer");
    click(&mut h, "Next layer");
    click(&mut h, "Next layer");
    replace_field(&mut h, "Layer opacity (%)", "42");
    assert!(disabled(&mut h, save));
    click(&mut h, "Apply opacity");
    click(&mut h, "Undo");
    for dest in [None, Some(src.clone()), Some(output.clone())] {
        click(&mut h, save);
        assert!(request.take() == Some(FileAction::SavePanel));
        e.chosen(FileAction::SavePanel, Ok(dest));
        h.frame();
        assert!(e.layer_copy.peek().is_some());
        assert!(!disabled(&mut h, "Undo") && !disabled(&mut h, "Redo"));
    }
    let bytes = std::fs::read(&output).unwrap();
    let panel = LayerVisibility::open(&bytes).unwrap();
    let original = LayerVisibility::open(MASKS).unwrap();
    let layers = original.layers();
    let caption = list_text_layers(&bytes).unwrap();
    assert_eq!(caption.len(), 1);
    assert_eq!(caption[0].board_name, "Page");
    assert_eq!(caption[0].name, "Lettering");
    assert!(caption[0].text.is_empty());
    assert!(!panel.visible(&layers[0].board_id, &layers[0].path).unwrap());
    assert_eq!(
        panel.opacity(&layers[2].board_id, &layers[2].path).unwrap(),
        Some(1.)
    );
    assert!(std::fs::read(&src).unwrap() == MASKS);
    click(&mut h, "Redo");
    assert!(disabled(&mut h, "Redo"));
    click(&mut h, "Undo");
    click(&mut h, "Undo");
    assert!(disabled(&mut h, "Save copy & close…"));
    click(&mut h, "Back to drawing");
    assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
    e.start_lettering(&output).unwrap();
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Layer text"));
    h.clipboard().set(
        gravitas_ui::clipboard::Selection::Clipboard,
        "Across the bay".into(),
    );
    ctrl(&mut h, Key::Char('v'));
    let lettered = dir.path().join("lettered.crow");
    click(&mut h, "Save Copy…");
    assert!(request.take() == Some(FileAction::SaveLettering));
    e.chosen(FileAction::SaveLettering, Ok(Some(lettered.clone())));
    let result = list_text_layers(&std::fs::read(lettered).unwrap()).unwrap();
    assert_eq!(result[0].text, "Across the bay");
    assert_eq!(std::fs::read(output).unwrap(), bytes);
}

fn layer_position(h: &mut Harness, xy: &str) {
    let label = format!("Local X {xy}");
    let tree = h.access_tree();
    let item = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label.as_str()))
        .expect(&label);
    assert_eq!(item.1.live(), Some(accesskit::Live::Polite));
    assert_eq!(item.1.value(), Some(label.as_str()));
}

#[test]
fn layer_nudges_keep_children_local_and_share_history_with_layer_settings() {
    let (dir, e) = test_editor(overlap());
    let (mut h, request) = file_view(&e);
    let src = dir.path().join("input.crow");
    std::fs::write(&src, MASKS).unwrap();
    e.chosen(FileAction::OpenLayers, Ok(Some(src.clone())));
    h.frame();
    layer_position(&mut h, "0 · Y 0");
    click(&mut h, "Normal");
    h.key(Key::Named(NamedKey::Down), Modifiers::default());
    h.frame();
    esc(&mut h);
    assert!(disabled(&mut h, "Undo"));
    replace_field(&mut h, "Layer opacity (%)", "80");
    assert!(disabled(&mut h, "Nudge down"));
    h.key(Key::Named(NamedKey::Right), Modifiers::default());
    h.frame();
    esc(&mut h);
    assert!(disabled(&mut h, "Undo"));
    for _ in 0..12 {
        if h.focused_name().as_deref() == Some("Nudge down") {
            break;
        }
        h.key(Key::Named(NamedKey::Tab), Modifiers::default());
        h.frame();
    }
    assert_eq!(h.focused_name().as_deref(), Some("Nudge down"));
    h.key(Key::Named(NamedKey::Enter), Modifiers::default());
    h.frame();
    assert_eq!(h.focused_name().as_deref(), Some("Nudge down"));
    h.key(
        Key::Named(NamedKey::Right),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    h.frame();
    layer_position(&mut h, "10 · Y 1");
    click(&mut h, "Next layer");
    layer_position(&mut h, "0 · Y 0");
    click(&mut h, "Nudge left");
    layer_position(&mut h, "-1 · Y 0");
    click(&mut h, "Nudge up");
    h.key(Key::Named(NamedKey::Up), Modifiers::default());
    h.frame();
    layer_position(&mut h, "-1 · Y -1");
    click(&mut h, "Hide layer");
    assert_eq!(h.focused_name().as_deref(), Some("Show layer"));
    h.key(Key::Named(NamedKey::Right), Modifiers::default());
    h.frame();
    layer_position(&mut h, "-1 · Y -1");
    for xy in ["-1 · Y -1", "-1 · Y 0", "0 · Y 0", "0 · Y 1", "0 · Y 0"] {
        ctrl(&mut h, Key::Char('z'));
        assert_eq!(h.focused_name().as_deref(), Some("Hide layer"));
        h.key(Key::Named(NamedKey::Left), Modifiers::default());
        h.frame();
        assert!(!disabled(&mut h, "Redo"));
        layer_position(&mut h, xy);
    }
    assert!(disabled(&mut h, "Save copy & close…"));
    assert!(disabled(&mut h, "Undo"));
    for _ in 0..5 {
        ctrl(&mut h, Key::Char('y'));
    }
    assert!(disabled(&mut h, "Redo"));
    layer_position(&mut h, "-1 · Y -1");
    assert!(shown(&mut h, "Show layer"));
    ctrl(&mut h, Key::Char('s'));
    assert!(request.take() == Some(FileAction::SaveLayers));
    assert!(disabled(&mut h, "Nudge left"));
    e.chosen(FileAction::SaveLayers, Ok(None));
    h.frame();
    layer_position(&mut h, "-1 · Y -1");
    let out = dir.path().join("moved.crow");
    click(&mut h, "Save copy & close…");
    assert!(request.take() == Some(FileAction::SaveLayers));
    e.chosen(FileAction::SaveLayers, Ok(Some(out.clone())));
    h.frame();
    e.chosen(FileAction::OpenLayers, Ok(Some(out)));
    h.frame();
    layer_position(&mut h, "10 · Y 1");
    click(&mut h, "Next layer");
    layer_position(&mut h, "-1 · Y -1");
    assert!(shown(&mut h, "Show layer"));
    assert!(disabled(&mut h, "Undo"));
    assert_eq!(std::fs::read(src).unwrap(), MASKS);
}

#[test]
fn layer_nudge_preserves_fractional_offsets_and_refuses_invalid_targets() {
    let (dir, e) = test_editor(overlap());
    let (mut h, _) = file_view(&e);
    let src = dir.path().join("input.crow");
    let mut doc =
        crossdraw_engine::LayerVisibility::open(include_bytes!("../../../fixtures/paint.crow"))
            .unwrap();
    let l = &doc.layers()[0];
    assert_eq!(l.kind, "raster");
    assert!(doc.translate(&l.board_id, &l.path, 65536., -0.25).unwrap());
    let bytes = doc.save().unwrap();
    std::fs::write(&src, &bytes).unwrap();
    e.chosen(FileAction::OpenLayers, Ok(Some(src.clone())));
    h.frame();
    click(&mut h, "Nudge right");
    assert!(e.message.peek().contains("65536"));
    assert!(disabled(&mut h, "Undo"));
    layer_position(&mut h, "65536 · Y -0.25");
    click(&mut h, "Nudge down");
    layer_position(&mut h, "65536 · Y 0.75");
    click(&mut h, "Nudge up");
    layer_position(&mut h, "65536 · Y -0.25");
    assert!(disabled(&mut h, "Save copy & close…"));
    click(&mut h, "Nudge left");
    esc(&mut h);
    click(&mut h, "Discard & Return");
    assert_eq!(std::fs::read(&src).unwrap(), bytes);
    let mut missing = MASKS.to_vec();
    let key = missing.windows(9).position(|v| v == b"transform").unwrap();
    missing[key] = b'X';
    std::fs::write(&src, missing).unwrap();
    e.chosen(FileAction::OpenLayers, Ok(Some(src)));
    h.frame();
    assert!(disabled(&mut h, "Nudge up"));
    h.key(Key::Named(NamedKey::Up), Modifiers::default());
    h.frame();
    assert!(disabled(&mut h, "Undo"));
    click(&mut h, "Next layer");
    assert!(!disabled(&mut h, "Nudge up"));
}
