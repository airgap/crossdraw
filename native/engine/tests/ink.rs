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
