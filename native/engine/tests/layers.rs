use crossdraw_engine::Drawing;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

const LINES: [(u32, [f32; 4]); 3] = [
    (0xff0000, [5., 20., 55., 20.]),
    (0x0000ff, [30., 2., 30., 38.]),
    (0x00ff00, [20., 10., 40., 10.]),
];

fn draw(order: &[usize]) -> Drawing {
    let mut d = Drawing::new(60, 40).unwrap();
    for &i in order {
        let (rgb, [x0, y0, x1, y1]) = LINES[i];
        d.set_brush(rgb, 8.).unwrap();
        d.begin(x0, y0, 1.);
        d.push(x1, y1, 1.);
        assert!(d.end());
    }
    d
}

fn three() -> (Drawing, Vec<String>) {
    let d = draw(&[0, 1, 2]);
    let id = ids(&d);
    (d, id)
}

fn ids(d: &Drawing) -> Vec<String> {
    (0..d.layer_count())
        .map(|i| d.layer_id(i).unwrap().to_owned())
        .collect()
}

fn visible(d: &Drawing) -> Vec<bool> {
    (0..d.layer_count())
        .map(|i| d.layer_visible(i).unwrap())
        .collect()
}

fn pick(id: &[String], order: &[usize]) -> Vec<String> {
    order.iter().map(|&i| id[i].clone()).collect()
}

// Samples sit inside the brush core, where coverage is exactly one and no blending occurs.
fn px(d: &Drawing, x: usize, y: usize) -> [u8; 3] {
    let o = 4 * (y * d.width() as usize + x);
    d.pixels()[o..o + 3].try_into().unwrap()
}

#[test]
fn layers_paint_bottom_up_and_move_to_final_index() {
    let (mut d, id) = three();
    let names: Vec<_> = (0..4).map(|i| d.layer_name(i)).collect();
    assert_eq!(names, [Some("Ink 1"), Some("Ink 2"), Some("Ink 3"), None]);
    assert_eq!(
        (d.layer_count(), d.layer_id(3), d.layer_visible(3)),
        (3, None, None)
    );
    let samples = [
        px(&d, 10, 20),
        px(&d, 30, 20),
        px(&d, 30, 10),
        px(&d, 30, 34),
        px(&d, 5, 35),
    ];
    assert_eq!(samples, [RED, BLUE, GREEN, BLUE, WHITE]);
    let rev = d.revision();
    d.move_layer(0, 2).unwrap();
    assert!(d.revision() > rev);
    assert_eq!((ids(&d), px(&d, 30, 20)), (pick(&id, &[1, 2, 0]), RED));
    d.move_layer(2, 0).unwrap();
    assert_eq!((ids(&d), px(&d, 30, 20)), (id.clone(), BLUE));
    d.move_layer(0, 1).unwrap();
    assert_eq!(
        (ids(&d), d.layer_name(0)),
        (pick(&id, &[1, 0, 2]), Some("Ink 2"))
    );
    assert_eq!([px(&d, 30, 20), px(&d, 30, 10)], [RED, GREEN]);
    assert!(d.undo());
    assert_eq!((ids(&d), px(&d, 30, 20)), (id.clone(), BLUE));
    assert!(d.redo());
    assert_eq!(ids(&d), pick(&id, &[1, 0, 2]));
    assert_eq!(d.pixels(), draw(&[1, 0, 2]).pixels());
}

#[test]
fn hidden_layer_is_omitted_from_pixels_png_and_svg() {
    let (mut d, id) = three();
    let rev = d.revision();
    d.toggle_layer(1).unwrap();
    assert!(d.revision() > rev);
    assert_eq!((ids(&d), visible(&d)), (id, vec![true, false, true]));
    assert_eq!(
        [px(&d, 30, 20), px(&d, 30, 10), px(&d, 30, 34)],
        [RED, GREEN, WHITE]
    );
    let r = draw(&[0, 2]);
    assert_eq!(d.pixels(), r.pixels());
    assert_eq!(d.png().unwrap(), r.png().unwrap());
    let svg = String::from_utf8(d.svg().unwrap()).unwrap();
    assert!(svg.contains("#ff0000") && svg.contains("#00ff00") && !svg.contains("#0000ff"));
    assert_eq!(svg.into_bytes(), r.svg().unwrap());
    assert!(d.undo());
    assert_eq!((visible(&d), px(&d, 30, 20)), (vec![true; 3], BLUE));
    assert!(d.redo());
    d.toggle_layer(1).unwrap();
    assert_eq!((visible(&d), px(&d, 30, 34)), (vec![true; 3], BLUE));
}

#[test]
fn eraser_ignores_hidden_layers() {
    let (mut d, id) = three();
    d.toggle_layer(1).unwrap();
    let rev = d.revision();
    // Only the hidden B is within reach here, so this must be a miss.
    d.begin_erase(30., 36.);
    d.push(30., 38., 1.);
    assert!(d.end());
    assert_eq!((d.revision(), ids(&d)), (rev, id.clone()));
    // Only the visible stroke should be erased at the crossing.
    d.begin_erase(30., 22.);
    d.push(30., 24., 1.);
    assert!(d.end());
    assert!(d.revision() > rev);
    assert_eq!(
        (ids(&d), visible(&d)),
        (pick(&id, &[1, 2]), vec![false, true])
    );
    assert_eq!([px(&d, 10, 20), px(&d, 30, 20)], [WHITE, WHITE]);
    d.toggle_layer(0).unwrap();
    assert_eq!([px(&d, 30, 20), px(&d, 30, 34)], [BLUE, BLUE]);
}

#[test]
fn invalid_commands_keep_revision_redo_and_pixels() {
    let (mut d, id) = three();
    assert!(d.undo());
    let (rev, before) = (d.revision(), d.pixels().to_vec());
    let unchanged = |d: &Drawing| {
        assert_eq!(
            (d.revision(), ids(d), visible(d)),
            (rev, pick(&id, &[0, 1]), vec![true; 2])
        );
        assert!(d.can_redo());
        assert_eq!(d.pixels(), before);
    };
    let bad = [
        d.toggle_layer(2),
        d.delete_layer(2),
        d.move_layer(0, 2),
        d.move_layer(2, 0),
    ];
    assert!(bad.iter().chain([&d.move_layer(2, 2)]).all(Result::is_err));
    unchanged(&d);
    d.move_layer(1, 1).unwrap();
    unchanged(&d);
    for erase in [false, true] {
        if erase {
            d.begin_erase(30., 20.)
        } else {
            d.begin(5., 35., 1.)
        }
        let busy = [
            d.toggle_layer(0),
            d.delete_layer(0),
            d.move_layer(0, 1),
            d.move_layer(0, 0),
        ];
        assert!(busy.iter().all(Result::is_err));
        assert_eq!(d.revision(), rev);
        d.cancel();
        unchanged(&d);
    }
    d.toggle_layer(0).unwrap();
    assert!(d.revision() > rev && !d.can_redo());
    assert!(d.undo());
    assert_eq!((d.layer_visible(0), d.can_redo()), (Some(true), true));
    assert!(d.redo());
    assert_eq!(
        (d.layer_visible(0), d.can_redo(), d.layer_count()),
        (Some(false), false, 2)
    );
}

#[test]
fn deleting_through_the_last_layer_undoes_to_same_identity() {
    let (mut d, id) = three();
    d.toggle_layer(1).unwrap();
    d.delete_layer(2).unwrap();
    assert_eq!((ids(&d), px(&d, 30, 10)), (pick(&id, &[0, 1]), WHITE));
    d.delete_layer(1).unwrap();
    d.delete_layer(0).unwrap();
    assert_eq!(
        (d.layer_count(), d.layer_id(0), d.layer_visible(0)),
        (0, None, None)
    );
    assert!(d.pixels().iter().all(|&b| b == 255));
    assert!(
        d.toggle_layer(0).is_err() && d.delete_layer(0).is_err() && d.move_layer(0, 0).is_err()
    );
    let blank = Drawing::new(60, 40).unwrap();
    assert_eq!(
        (d.png().unwrap(), d.svg().unwrap()),
        (blank.png().unwrap(), blank.svg().unwrap())
    );
    assert!(d.undo() && d.undo() && d.undo());
    assert_eq!((ids(&d), visible(&d)), (id, vec![true, false, true]));
    assert_eq!(d.pixels(), draw(&[0, 2]).pixels());
    assert!(d.undo());
    assert_eq!(d.pixels(), draw(&[0, 1, 2]).pixels());
}

#[test]
fn hidden_layer_reopens_hidden_and_editable() {
    let (mut d, id) = three();
    d.toggle_layer(1).unwrap();
    let mut r = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(
        (ids(&r), visible(&r)),
        (id.clone(), vec![true, false, true])
    );
    let names: Vec<_> = (0..3).map(|i| r.layer_name(i)).collect();
    assert_eq!(names, [Some("Ink 1"), Some("Ink 2"), Some("Ink 3")]);
    assert_eq!(
        (r.pixels(), r.svg().unwrap()),
        (d.pixels(), d.svg().unwrap())
    );
    assert_eq!(px(&r, 30, 20), RED);
    r.move_layer(1, 2).unwrap();
    assert_eq!(
        (ids(&r), visible(&r)),
        (pick(&id, &[0, 2, 1]), vec![true, true, false])
    );
    r.toggle_layer(2).unwrap();
    assert_eq!([px(&r, 30, 20), px(&r, 30, 10)], [BLUE, BLUE]);
    r.toggle_layer(0).unwrap();
    let again = Drawing::decode(&r.encode().unwrap()).unwrap();
    assert_eq!(
        (ids(&again), visible(&again)),
        (ids(&r), vec![false, true, true])
    );
    assert_eq!(again.pixels(), draw(&[2, 1]).pixels());
}

#[test]
fn identical_pixels_cannot_prove_hidden_content_was_saved() {
    let mut d = Drawing::decode(include_bytes!("../../fixtures/layers.crow")).unwrap();
    assert_eq!(d.layer_rgb(2), Some(0x218857));
    assert_eq!(d.layer_visible(2), Some(false));
    let saved = Drawing::decode(&d.encode().unwrap()).unwrap();
    d.set_brush(0x000000, 16.).unwrap();
    assert!(d.matches_project(&saved));
    d.move_layer(2, 0).unwrap();
    assert_eq!(d.pixels(), saved.pixels());
    assert!(!d.matches_project(&saved));
    d.delete_layer(0).unwrap();
    assert_eq!(d.pixels(), saved.pixels());
    assert!(!d.matches_project(&saved));
    assert!(d.undo() && d.undo());
    assert!(d.matches_project(&saved));
}

#[test]
fn duplicate_and_rename_preserve_independent_sources_and_stack_history() {
    use crossdraw_engine::{Adjustment, Recovery};
    let mut d = draw(&[0, 1]);
    let paint = d
        .add_raster("Underpainting".into(), [20, 40, 60, 180].repeat(60 * 40))
        .unwrap();
    d.add_adjustment(paint, Adjustment::Invert).unwrap();
    let start = Drawing::decode(&d.encode().unwrap()).unwrap();
    for name in ["  ", "a\0b", "a\nb", &"猫".repeat(43)] {
        assert!(d.rename_layer(0, name.to_owned()).is_err());
    }
    let i = d.duplicate_layer(paint).unwrap();
    assert_eq!(i, paint + 1);
    assert_eq!(d.layer_name(i), Some("Underpainting copy"));
    assert_ne!(d.layer_id(i), d.layer_id(paint));
    assert_eq!(d.layer_pixels(i), d.layer_pixels(paint));
    d.rename_layer(i, "影 🌅".to_string()).unwrap();
    d.clear_adjustments(i).unwrap();
    d.cut_selection(i, [0, 0, 60, 40]).unwrap();
    assert_eq!(&d.layer_pixels(paint)[..4], &[235, 215, 195, 180]);
    assert_eq!(&d.layer_pixels(i)[..4], &[0; 4]);
    let j = d.duplicate_layer(0).unwrap();
    assert_eq!(j, 1);
    assert_ne!(d.layer_id(j), d.layer_id(0));
    d.set_layer_brush(j, 0, 9.).unwrap();
    assert_eq!(d.layer_rgb(0), Some(0xff0000));
    assert_eq!(d.layer_name(i + 1), Some("影 🌅"));
    let end = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(end.matches_project(&d));
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    Recovery::open(&dir).unwrap().checkpoint(&d).unwrap();
    let mut recovered = Recovery::open(&dir).unwrap().restore().unwrap().unwrap();
    for _ in 0..6 {
        assert!(recovered.undo())
    }
    assert!(recovered.matches_project(&start));
    for _ in 0..6 {
        assert!(recovered.redo())
    }
    assert!(recovered.matches_project(&end));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copies_keep_their_base_name_and_reject_invisible_names() {
    let mut d = Drawing::new(2, 2).unwrap();
    for s in ["\u{200b}", "\u{feff}\u{2060}", "abc\ndef"] {
        assert!(d.add_raster(s.to_owned(), vec![0; 16]).is_err());
    }
    d.new_raster().unwrap();
    assert!(d.rename_layer(0, "\u{200d}".to_owned()).is_err());
    d.duplicate_layer(0).unwrap();
    d.duplicate_layer(0).unwrap();
    assert_eq!(d.layer_name(1), Some("Paint 1 copy 2"));
    assert_eq!(d.layer_name(2), Some("Paint 1 copy"));
}
