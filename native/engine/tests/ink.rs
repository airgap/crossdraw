use crossdraw_engine::Drawing;
use serde_json::{json, Value};

fn taper() -> Drawing {
    let mut d = Drawing::new(120, 80).unwrap();
    d.begin(10., 20., 0.1);
    d.push(50., 20., 0.5);
    d.push(110., 20., 1.);
    assert!(d.end());
    d
}

fn payload(bytes: &[u8]) -> Value {
    rmp_serde::from_slice(&bytes[16..]).unwrap()
}

fn file(payload: &[u8]) -> Vec<u8> {
    let mut data = b"DESIGN\x03\0\0\0\0\0".to_vec();
    data.extend((payload.len() as u32).to_le_bytes());
    data.extend(payload);
    data
}

#[test]
fn pressure_and_visible_dot_survive_reopen_and_history() {
    let mut d = taper();
    let width = |x: usize| {
        (0..40)
            .filter(|y| d.pixels()[4 * (120 * y + x)] < 128)
            .count()
    };
    assert!(width(15) < width(50) && width(50) < width(100));
    let line = d.pixels().to_vec();
    d.begin(40., 60., 0.8);
    assert!(d.end());
    assert!(d.pixels()[4 * (120 * 60 + 40)] < 128);
    let bytes = d.encode().unwrap();
    let doc = payload(&bytes);
    assert_eq!(
        doc["artboards"][0]["layers"][0]["stroke"]["widthProfile"][1][0],
        0.4
    );
    let mut copy = Drawing::decode(&bytes).unwrap();
    assert_eq!(copy.pixels(), d.pixels());
    assert!(copy.undo());
    assert_eq!(copy.pixels(), line);
    assert!(copy.redo());
    assert_eq!(copy.pixels(), d.pixels());
    assert!(d.undo());
    assert_eq!(d.pixels(), line);
    assert!(d.redo());
}

#[test]
fn cancel_keeps_redo_but_new_work_discards_it() {
    let mut d = taper();
    assert!(d.undo());
    d.begin(5., 8., 0.5);
    assert!(d.encode().is_err());
    assert!(!d.redo());
    d.cancel();
    assert!(d.pixels().iter().all(|b| *b == 255));
    let saved = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(!saved.can_redo() && !saved.can_undo());
    assert!(d.redo());
    assert!(d.undo());
    d.begin(10., 65., 1.);
    assert!(d.end());
    assert!(!d.redo());
}

#[test]
fn invalid_input_cannot_make_empty_strokes() {
    assert!(Drawing::new(0, 1).is_err());
    assert!(Drawing::new(u32::MAX, u32::MAX).is_err());
    let mut d = Drawing::new(1, 1).unwrap();
    d.begin(f32::NAN, 2., 1.);
    d.push(0., 0., 1.);
    assert!(!d.end());
    assert!(!d.can_undo());
    d.begin(-1., 2., 1.);
    d.push(1., 1., f32::INFINITY);
    assert!(d.end());
    assert_eq!(
        Drawing::decode(&d.encode().unwrap()).unwrap().pixels(),
        d.pixels()
    );
}

#[test]
fn capacity_rejects_the_whole_gesture_and_follows_history() {
    let mut d = Drawing::new(3, 3).unwrap();
    d.begin(1., 1., 1.);
    for i in 1..32768 {
        d.push(if i % 2 == 0 { 1. } else { 2. }, 1., 1.);
    }
    assert!(d.end());
    let pixels = d.pixels().to_vec();
    d.begin(1., 2., 1.);
    assert!(!d.end());
    assert_eq!(pixels, d.pixels());
    assert_eq!(
        Drawing::decode(&d.encode().unwrap()).unwrap().pixels(),
        pixels
    );
    assert!(d.undo());
    d.begin(1., 1., 1.);
    assert!(d.end());
}

#[test]
fn distance_limit_applies_before_saving() {
    let mut d = Drawing::new(8192, 1).unwrap();
    d.begin(0., 0., 0.1);
    for i in 1..=62 {
        d.push(if i % 2 == 0 { 0. } else { 8192. }, 0., 0.1);
    }
    assert!(!d.end());
    assert!(!d.can_undo());
    assert!(d.pixels().iter().all(|b| *b == 255));
}

#[test]
fn browser_integer_coordinates_are_lossless() {
    let d = taper();
    let mut doc = payload(&d.encode().unwrap());
    doc["artboards"][0]["layers"][0]["paths"][0]["segments"][0]["x"] = json!(10);
    let encoded = file(&rmp_serde::to_vec_named(&doc).unwrap());
    assert_eq!(Drawing::decode(&encoded).unwrap().pixels(), d.pixels());
}

#[test]
fn refuse_unrepresented_edits_and_duplicate_ids() {
    let source = payload(&taper().encode().unwrap());
    for (pointer, value) in [
        ("/artboards/0/id", source["id"].clone()),
        ("/artboards/0/layers/0/locked", json!(true)),
        ("/artboards/0/layers/0/stroke/widthProfile/1/0", json!(0.5)),
        (
            "/artboards/0/layers/0/paths/0/segments/1/type",
            json!("curve"),
        ),
        ("/metadata/colorspace", json!("cmyk")),
        ("/artboards/0/layers/0/opacity", json!(0.99999999)),
    ] {
        let mut doc = source.clone();
        *doc.pointer_mut(pointer).unwrap() = value;
        assert!(
            Drawing::decode(&file(&rmp_serde::to_vec_named(&doc).unwrap())).is_err(),
            "{pointer}"
        );
    }
    let mut doc = source;
    doc["extra"] = json!(true);
    assert!(Drawing::decode(&file(&rmp_serde::to_vec_named(&doc).unwrap())).is_err());
}

#[test]
fn refuse_corrupt_envelopes_and_payloads() {
    let bytes = taper().encode().unwrap();
    assert_eq!(&bytes[0..12], b"DESIGN\x03\0\0\0\0\0");
    for i in [0, 6, 10, 11, 12] {
        let mut data = bytes.clone();
        data[i] += 1;
        assert!(Drawing::decode(&data).is_err());
    }
    for n in 0..bytes.len() {
        assert!(Drawing::decode(&bytes[..n]).is_err());
    }
    let mut data = bytes[16..].to_vec();
    data.push(0xc0);
    assert!(Drawing::decode(&file(&data))
        .err()
        .unwrap()
        .contains("Extra data"));
    let duplicate = file(b"\x82\xa1a\xc0\xa1a\xc0");
    assert!(Drawing::decode(&duplicate)
        .err()
        .unwrap()
        .contains("duplicate"));
    for invalid in [
        &[0x91; 32][..],
        b"\xdd\xff\xff\xff\xff",
        b"\xdb\xff\xff\xff\xff",
        b"\x81\xdb\xff\xff\xff\xff",
    ] {
        assert!(Drawing::decode(&file(invalid)).is_err());
    }
}

fn layers(d: &Drawing) -> Value {
    payload(&d.encode().unwrap())["artboards"][0]["layers"].take()
}

#[test]
fn swept_erase_is_one_reversible_edit_across_save_and_reopen() {
    let mut d = taper();
    for (x, y) in [(95., 40.), (50., 60.), (10., 60.)] {
        d.begin(x, y, 0.8);
        assert!(d.end());
    }
    let original = layers(&d);
    let pixels = d.pixels().to_vec();
    let revision = d.revision();
    d.begin_erase(50., 0.);
    d.push(50., 80., 0.5);
    assert!(d.encode().is_err());
    assert!(!d.can_undo());
    let preview = d.pixels().to_vec();
    assert_ne!(preview, pixels);
    assert!(d.end());
    assert_eq!(d.revision(), revision + 1);
    assert_eq!(d.pixels(), preview);
    let survivors = json!([original[1], original[3]]);
    assert_eq!(layers(&d), survivors);
    let saved = d.encode().unwrap();
    assert!(d.undo());
    assert_eq!(d.pixels(), pixels);
    assert_eq!(layers(&d), original);
    let before = d.encode().unwrap();
    assert!(d.redo());
    assert_eq!(d.pixels(), preview);
    assert_eq!(layers(&d), survivors);
    let mut copy = Drawing::decode(&saved).unwrap();
    assert_eq!(copy.pixels(), preview);
    assert_eq!(layers(&copy), survivors);
    assert_eq!(layers(&Drawing::decode(&before).unwrap()), original);
    assert!(copy.undo());
    assert_eq!(layers(&copy), json!([original[1]]));
    assert!(copy.redo());
    copy.begin(5., 6., 0.5);
    assert!(copy.end());
    let current = layers(&copy);
    assert_ne!(current[2]["name"], current[0]["name"]);
    assert_ne!(current[2]["name"], current[1]["name"]);
}

#[test]
fn cancelled_eraser_and_miss_keep_redo_and_revision() {
    let mut d = taper();
    d.begin(10., 60., 1.);
    assert!(d.end());
    assert!(d.undo());
    let pixels = d.pixels().to_vec();
    let r = d.revision();
    d.begin_erase(60., 20.);
    assert!(d.pixels().iter().all(|v| *v == 255));
    d.cancel();
    assert_eq!(d.pixels(), pixels);
    assert_eq!(r, d.revision());
    assert!(d.can_redo());
    d.begin_erase(60., 75.);
    assert!(d.end());
    assert_eq!(r, d.revision());
    assert!(d.redo());
    assert!(d.undo());
    d.begin_erase(60., 20.);
    assert!(d.end());
    assert!(!d.can_redo());
    assert_eq!(layers(&d), json!([]));
    assert!(d.undo());
    assert_eq!(d.pixels(), pixels);
}

#[test]
fn eraser_follows_pressure_and_reuses_capacity() {
    let mut d = taper();
    d.begin_erase(12., 30.);
    assert!(d.end());
    assert_eq!(layers(&d).as_array().unwrap().len(), 1);
    d.begin_erase(105., 30.);
    assert!(d.end());
    assert_eq!(layers(&d), json!([]));
    for _ in 0..1024 {
        d.begin(1., 1., 0.5);
        assert!(d.end());
    }
    d.begin_erase(1., 1.);
    assert!(d.end());
    assert_eq!(layers(&d), json!([]));
    d.begin(40., 40., 1.);
    assert!(d.end());
    assert!(d.undo());
    assert!(d.undo());
    let saved = d.encode().unwrap();
    assert_eq!(
        layers(&Drawing::decode(&saved).unwrap())
            .as_array()
            .unwrap()
            .len(),
        1024
    );
    assert!(d.redo());
    assert!(d.redo());
    assert_eq!(layers(&d).as_array().unwrap().len(), 1);
}

#[test]
fn erasing_lower_layer_keeps_upper_name_and_avoids_reusing_it() {
    let mut d = taper();
    d.begin(80., 70., 1.);
    assert!(d.end());
    let upper = layers(&d)[1].clone();
    d.begin_erase(50., 20.);
    assert!(d.end());
    d.begin(20., 20., 1.);
    assert!(d.end());
    let current = layers(&d);
    assert_eq!(current[0], upper);
    assert_ne!(current[1]["name"], upper["name"]);
}

#[test]
fn shared_pressure_fixture_matches_input_and_erase_history() {
    let mut ink = Drawing::new(1024, 768).unwrap();
    ink.begin(128., 200., 0.1);
    ink.push(384.5, 200., 0.5);
    ink.push(900., 200., 1.);
    assert!(ink.end());
    ink.begin(256., 400., 1.);
    assert!(ink.end());
    ink.begin(80.25, 700., 0.15);
    ink.push(384., 480., 1.);
    ink.push(924., 655., 0.45);
    assert!(ink.end());
    // The historical fixture predates single-fill coverage. Keep the geometry
    // and the original file intact, then check each rendering contract.
    let bytes = include_bytes!("../../fixtures/pressure.crow");
    let legacy = Drawing::decode(bytes).unwrap();
    let mut marked = payload(bytes);
    for layer in marked["artboards"][0]["layers"].as_array_mut().unwrap() {
        layer["stroke"]["inkCoverage"] = json!("single");
    }
    let mut file = Drawing::decode(&file(&rmp_serde::to_vec_named(&marked).unwrap())).unwrap();
    assert_ne!(legacy.pixels(), ink.pixels());
    assert_eq!(
        Drawing::decode(&legacy.encode().unwrap()).unwrap().pixels(),
        legacy.pixels()
    );
    assert_eq!(file.svg().unwrap(), legacy.svg().unwrap());
    assert_eq!(file.pixels(), ink.pixels());
    let original = layers(&file);
    file.begin_erase(256., 400.);
    assert!(file.end());
    let edited = Drawing::decode(&file.encode().unwrap()).unwrap();
    assert_eq!(layers(&edited), json!([original[0], original[2]]));
    assert_eq!(edited.pixels(), file.pixels());
    assert!(file.undo());
    assert_eq!(file.pixels(), ink.pixels());
    assert_eq!(layers(&file), original);
    assert!(file.redo());
    assert_eq!(file.pixels(), edited.pixels());
}

#[test]
fn live_erase_matches_full_replay_at_crossings_and_edges() {
    let mut drawing = Drawing::new(192, 128).unwrap();
    for x in [0., 33.25, 90., 155.5, 192.] {
        drawing.begin(x, 0., 0.15);
        drawing.push(x, 128., 1.);
        assert!(drawing.end());
    }
    let only_vertical = drawing.pixels().to_vec();
    for y in [0., 17.4, 40.5, 97., 128.] {
        drawing.begin(0., y, 1.);
        drawing.push(192., y, 0.1);
        assert!(drawing.end());
    }
    let original = drawing.pixels().to_vec();
    drawing.begin_erase(60., 0.);
    for y in [17.4, 40.5, 97., 128.] {
        drawing.push(60., y, 1.);
    }
    assert_eq!(drawing.pixels(), only_vertical);
    assert!(drawing.end());
    assert_eq!(
        Drawing::decode(&drawing.encode().unwrap())
            .unwrap()
            .pixels(),
        only_vertical
    );
    assert!(drawing.undo());
    assert_eq!(drawing.pixels(), original);
    assert!(drawing.redo());
    assert_eq!(drawing.pixels(), only_vertical);
}

#[test]
fn legacy_ink_and_paint_upgrade_without_reinterpreting_filter_stacks() {
    for version in [1, 2] {
        for original in [
            include_bytes!("../../fixtures/pressure.crow").as_slice(),
            include_bytes!("../../fixtures/paint.crow").as_slice(),
        ] {
            let mut old = original.to_vec();
            old[6] = version;
            let mut d = Drawing::decode(&old).unwrap();
            assert!(d.matches_project(&Drawing::decode(original).unwrap()));
            d.rename_layer(0, "Original".into()).unwrap();
            let bytes = d.encode().unwrap();
            assert_eq!(&bytes[6..10], &3u32.to_le_bytes());
            assert!(d.matches_project(&Drawing::decode(&bytes).unwrap()));
            assert_eq!(old[6], version);
        }
        let mut with_effects = include_bytes!("../../fixtures/animation.crow").to_vec();
        with_effects[6] = version;
        assert!(Drawing::decode(&with_effects)
            .err()
            .unwrap()
            .contains("legacy filter"));
    }
    for version in [0u32, 4, 257, u32::MAX] {
        let mut unsupported = include_bytes!("../../fixtures/pressure.crow").to_vec();
        unsupported[6..10].copy_from_slice(&version.to_le_bytes());
        assert!(Drawing::decode(&unsupported).is_err());
    }
}

#[test]
fn repeated_pressure_samples_do_not_accumulate_edge_alpha() {
    let mut d = Drawing::new(160, 90).unwrap();
    d.set_brush(0x000000, 64.).unwrap();
    d.begin(10.5, 40., 0.5);
    for x in 11..150 {
        d.push(x as f32 + 0.5, 40., 0.5);
    }
    let live = d.pixels().to_vec();
    assert!(d.end());
    let pixels = d.layer_pixels(0);
    // Pixel centers are half-integral. An integer x has two equidistant
    // samples, so the outer scanline is a chord short of the full diameter.
    for y in 0..90 {
        let radius = 32.0_f32 * (0.15 + 0.85 * 0.5);
        let expected =
            ((radius + 0.5 - (y as f32 + 0.5 - 40.).abs()).clamp(0., 1.) * 255.).round() as u8;
        assert_eq!(pixels[(y * 160 + 80) * 4 + 3], expected);
    }
    let width = (0..90)
        .map(|y| f32::from(pixels[(y * 160 + 80) * 4 + 3]) / 255.)
        .sum::<f32>();
    assert!((width - 64. * (0.15 + 0.85 * 0.5)).abs() < 0.01, "{width}");
    let saved = d.encode().unwrap();
    let copy = Drawing::decode(&saved).unwrap();
    assert_eq!(copy.pixels(), live);
    assert_eq!(copy.layer_pixels(0), pixels);
    let mut invalid = payload(&saved);
    invalid["artboards"][0]["layers"][0]["stroke"]["inkCoverage"] = json!("other");
    assert!(Drawing::decode(&file(&rmp_serde::to_vec_named(&invalid).unwrap())).is_err());
}

fn points(d: &Drawing, layer: usize) -> Vec<(f32, f32, f32)> {
    (0..d.layer_point_count(layer))
        .map(|i| d.layer_point(layer, i).unwrap())
        .collect()
}

fn smoothed(d: &mut Drawing, samples: &[(f32, f32, f32)], level: u8) {
    let (x, y, p) = samples[0];
    d.begin_smoothed(x, y, p, level);
    for &(x, y, p) in &samples[1..] {
        d.push(x, y, p);
    }
}

// Mirrors updatePencilStroke and endPencilStroke in src/tools/pencil.ts: each later
// sample moves toward the previous kept point, then pen up appends the raw tip.
// Repeated coordinates are skipped, as the native engine does for raw ink.
fn web_pencil(samples: &[(f32, f32, f32)], level: u8) -> Vec<(f32, f32, f32)> {
    let s = f64::from(level) / 100.;
    let lerp = |r: f32, q: f32| (f64::from(r) + (f64::from(q) - f64::from(r)) * s) as f32;
    let mut out = vec![samples[0]];
    let mut tip = None;
    for &(x, y, p) in &samples[1..] {
        let &(px, py, _) = out.last().unwrap();
        tip = Some((x, y, p));
        let (fx, fy) = (lerp(x, px), lerp(y, py));
        if (fx, fy) != (px, py) {
            out.push((fx, fy, p));
        }
    }
    if let Some((x, y, p)) = tip {
        let &(px, py, _) = out.last().unwrap();
        if (x, y) != (px, py) {
            out.push((x, y, p));
        }
    }
    out
}

const WIGGLE: [(f32, f32, f32); 9] = [
    (12.25, 30., 0.1),
    (40.5, 18.75, 0.35),
    (71., 52.5, 0.8),
    (71., 52.5, 0.9),
    (96.125, 20., 0.55),
    (130., 64.5, 1.),
    (150.75, 101., 0.25),
    (118., 110.5, 0.6),
    (118.5, 110.5, 0.7),
];

#[test]
fn smoothed_ink_lags_live_then_lands_on_the_real_final_sample() {
    let mut d = Drawing::new(120, 80).unwrap();
    d.begin_smoothed(10., 40., 0.2, 50);
    d.push(90., 40., 0.6);
    d.push(90., 40., 1.);
    let dark = |d: &Drawing, x: usize| d.pixels()[4 * (120 * 40 + x)] < 128;
    // Live ink has reached 50 and then 70, never the pen at 90.
    assert!(dark(&d, 70) && !dark(&d, 85));
    assert_eq!(d.layer_count(), 0);
    assert!(d.end());
    assert!(dark(&d, 85));
    let got = points(&d, 0);
    let want = [(10., 0.2), (50., 0.6), (70., 1.), (90., 1.)];
    assert_eq!(got.len(), want.len());
    for ((x, y, p), (wx, wp)) in got.into_iter().zip(want) {
        assert_eq!((x, y), (wx, 40.));
        assert!((p - wp).abs() < 1e-6, "{p} {wp}");
    }
}

#[test]
fn smoothed_ink_matches_the_web_formula_point_for_point() {
    for level in [1, 20, 50, 90] {
        let mut d = Drawing::new(160, 120).unwrap();
        smoothed(&mut d, &WIGGLE, level);
        assert!(d.end());
        let expected = web_pencil(&WIGGLE, level);
        let mut reference = Drawing::new(160, 120).unwrap();
        reference.begin(expected[0].0, expected[0].1, expected[0].2);
        for &(x, y, p) in &expected[1..] {
            reference.push(x, y, p);
        }
        assert!(reference.end());
        assert_eq!(points(&d, 0), points(&reference, 0), "level {level}");
        assert_eq!(d.pixels(), reference.pixels(), "level {level}");
        let last = d.layer_point(0, d.layer_point_count(0) - 1).unwrap();
        assert_eq!((last.0, last.1), (118.5, 110.5));
        assert!((last.2 - 0.7).abs() < 1e-6);
    }
}

#[test]
fn zero_smoothing_is_plain_ink_and_high_values_clamp_to_ninety() {
    let mut plain = Drawing::new(160, 120).unwrap();
    plain.begin(WIGGLE[0].0, WIGGLE[0].1, WIGGLE[0].2);
    for &(x, y, p) in &WIGGLE[1..] {
        plain.push(x, y, p);
    }
    assert!(plain.end());
    let mut zero = Drawing::new(160, 120).unwrap();
    smoothed(&mut zero, &WIGGLE, 0);
    assert!(zero.end());
    assert_eq!(points(&zero, 0), points(&plain, 0));
    assert_eq!(zero.pixels(), plain.pixels());

    let mut ninety = Drawing::new(160, 120).unwrap();
    smoothed(&mut ninety, &WIGGLE, 90);
    assert!(ninety.end());
    assert_ne!(points(&ninety, 0), points(&plain, 0));
    for level in [91, 100, u8::MAX] {
        let mut high = Drawing::new(160, 120).unwrap();
        smoothed(&mut high, &WIGGLE, level);
        assert!(high.end());
        assert_eq!(points(&high, 0), points(&ninety, 0), "level {level}");
        assert_eq!(high.pixels(), ninety.pixels(), "level {level}");
    }
}

#[test]
fn cancelled_smoothing_leaves_no_ink_history_or_pending_tip() {
    let mut d = taper();
    assert!(d.undo());
    let pixels = d.pixels().to_vec();
    let revision = d.revision();
    d.begin_smoothed(10., 60., 0.5, 60);
    d.push(100., 60., 1.);
    assert_ne!(d.pixels(), pixels);
    assert!(d.encode().is_err());
    d.cancel();
    assert_eq!(d.pixels(), pixels);
    assert_eq!(d.revision(), revision);
    assert!(d.can_redo() && !d.can_undo());
    assert!(!d.end());
    // A later gesture must not inherit the cancelled tip at (100, 60).
    d.begin_smoothed(30., 10., 0.5, 60);
    assert!(d.end());
    assert_eq!(d.layer_point_count(0), 1);
    assert!(!d.can_redo());
    // Starting a new gesture also cancels a smoothed one in progress.
    d.begin_smoothed(5., 5., 0.5, 60);
    d.push(60., 5., 0.5);
    d.begin(50., 70., 1.);
    assert!(d.end());
    assert_eq!(d.layer_count(), 2);
    assert_eq!(d.layer_point_count(1), 1);
    let dot = d.layer_point(1, 0).unwrap();
    assert_eq!((dot.0, dot.1), (50., 70.));
}

#[test]
fn stationary_and_converging_pens_never_save_duplicate_points() {
    let mut d = Drawing::new(120, 80).unwrap();
    d.begin_smoothed(40., 40., 0.5, 50);
    for _ in 0..20 {
        d.push(40., 40., 0.9);
    }
    assert!(d.end());
    assert_eq!(d.layer_point_count(0), 1);
    // At 90% the filter stalls a rounding step short of the pen, then pen up lands on it.
    d.begin_smoothed(10., 20., 0.5, 90);
    for _ in 0..400 {
        d.push(41., 20., 0.5);
    }
    assert!(d.end());
    let path = points(&d, 1);
    assert!(path.len() > 2);
    assert_eq!((path.last().unwrap().0, path.last().unwrap().1), (41., 20.));
    for pair in path.windows(2) {
        assert_ne!((pair[0].0, pair[0].1), (pair[1].0, pair[1].1));
    }
    // Decoding refuses zero-length steps, so a clean reopen proves there are none.
    let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(points(&copy, 1), path);
    assert_eq!(copy.pixels(), d.pixels());
}

#[test]
fn stationary_smoothed_pressure_replaces_width_without_duplicate_geometry() {
    let mut d = Drawing::new(120, 80).unwrap();
    d.begin_smoothed(10., 40., 0.7, 50);
    d.push(10., 40., 0.2);
    d.push(90., 40., 1.);
    d.push(50., 40., 0.3);
    assert!(d.end());
    let mut reference = Drawing::new(120, 80).unwrap();
    reference.begin(10., 40., 0.2);
    reference.push(50., 40., 0.3);
    assert!(reference.end());
    assert_eq!(points(&d, 0), points(&reference, 0));
    assert_eq!(d.pixels(), reference.pixels());
    assert!(d.undo() && d.redo());
    let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(points(&copy, 0), points(&reference, 0));
    assert_eq!(copy.pixels(), reference.pixels());
}

#[test]
fn pen_up_sample_is_subject_to_travel_and_point_budgets() {
    // 61 crossings of 8192 pixels leave 288 pixels of document travel.
    let mut d = Drawing::new(8192, 1).unwrap();
    d.begin(0., 0., 0.1);
    for i in 1..=61 {
        d.push(if i % 2 == 0 { 0. } else { 8192. }, 0., 0.1);
    }
    assert!(d.end());
    let pixels = d.pixels().to_vec();
    let history = d.undo_len();
    // The first stroke already covers the row, so draw over it in another color.
    d.set_brush(0xff0000, 12.).unwrap();
    d.begin_smoothed(0., 0., 1., 50);
    d.push(400., 0., 1.);
    // The filtered point at 200 fits, so it shows live.
    assert_ne!(d.pixels(), pixels);
    // The real final sample at 400 would exceed the budget, so the whole gesture is rejected.
    assert!(!d.end());
    assert_eq!(d.pixels(), pixels);
    assert_eq!(d.undo_len(), history);
    assert_eq!(d.layer_count(), 1);

    // One stroke of 32766 points leaves room for exactly two more.
    let mut d = Drawing::new(3, 3).unwrap();
    d.begin(1., 1., 1.);
    for i in 1..32766 {
        d.push(if i % 2 == 0 { 1. } else { 2. }, 1., 1.);
    }
    assert!(d.end());
    let pixels = d.pixels().to_vec();
    d.begin_smoothed(1., 2., 1., 50);
    d.push(2., 2., 1.);
    assert!(!d.end());
    assert_eq!(d.pixels(), pixels);
    assert_eq!(d.layer_count(), 1);
    // The same raw input fits as two points. Only the lagging tip needed a third.
    d.begin(1., 2., 1.);
    d.push(2., 2., 1.);
    assert!(d.end());
    assert_eq!(d.layer_count(), 2);
}

#[test]
fn smoothed_ink_saves_reopens_undoes_and_stays_editable() {
    let mut d = taper();
    let before = d.pixels().to_vec();
    smoothed(
        &mut d,
        &[(10., 50., 0.3), (60., 70., 0.6), (110., 55., 0.9)],
        40,
    );
    assert!(d.end());
    assert_eq!(d.undo_len(), 2);
    let path = points(&d, 1);
    let drawn = d.pixels().to_vec();
    let saved = d.encode().unwrap();
    let segments = layers(&d)[1]["paths"][0]["segments"].clone();
    let kinds: Vec<_> = segments
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["type"].as_str().unwrap().to_owned())
        .collect();
    // Raw (10, 50), filtered (40, 62) and (82, 57.8), then the real tip (110, 55).
    assert_eq!(kinds, ["move", "line", "line", "line"]);
    assert_eq!(segments[1]["x"].as_f64(), Some(40.));
    assert_eq!(segments[1]["y"].as_f64(), Some(62.));
    assert_eq!(segments[2]["x"].as_f64(), Some(82.));
    assert_eq!(segments[3]["x"].as_f64(), Some(110.));
    assert_eq!(segments[3]["y"].as_f64(), Some(55.));

    let mut copy = Drawing::decode(&saved).unwrap();
    assert!(copy.matches_project(&d));
    assert_eq!(points(&copy, 1), path);
    assert!(copy.undo());
    assert_eq!(copy.pixels(), before);
    assert!(copy.redo());
    assert_eq!(copy.pixels(), drawn);
    assert!(d.undo());
    assert_eq!(d.pixels(), before);
    assert_eq!(d.layer_count(), 1);
    assert!(d.redo());
    assert_eq!(points(&d, 1), path);
    assert_eq!(d.pixels(), drawn);

    // The reopened stroke is ordinary vector ink whose points can be edited.
    copy.move_point(1, 2, 80., 20., 0.4).unwrap();
    let moved = copy.layer_point(1, 2).unwrap();
    assert_eq!((moved.0, moved.1), (80., 20.));
    assert!((moved.2 - 0.4).abs() < 1e-6);
    assert_ne!(copy.pixels(), drawn);
    copy.insert_point(1, 1, 30., 40., 0.5).unwrap();
    assert_eq!(copy.layer_point_count(1), path.len() + 1);
    let edited = Drawing::decode(&copy.encode().unwrap()).unwrap();
    assert_eq!(points(&edited, 1), points(&copy, 1));
    assert!(copy.undo());
    assert!(copy.undo());
    assert_eq!(points(&copy, 1), path);
    assert_eq!(copy.pixels(), drawn);
}
