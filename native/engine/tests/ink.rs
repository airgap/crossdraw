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
    ] {
        assert!(Drawing::decode(&file(invalid)).is_err());
    }
}
