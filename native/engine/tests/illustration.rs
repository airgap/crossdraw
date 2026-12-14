use crossdraw_color::Image;
use crossdraw_engine::illustration::render;
use serde_json::{json, Value};

fn file(doc: &Value) -> Vec<u8> {
    let payload = rmp_serde::to_vec_named(doc).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn rectangle(width: u32, height: u32, color: &str) -> Value {
    json!({
      "type":"vector","id":"ink","name":"Ink","visible":true,"opacity":1,"locked":false,
      "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fill":{"type":"solid","opacity":1,"color":color},"stroke":null,
      "paths":[{"id":"box","closed":true,"segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":width,"y":0},
        {"type":"line","x":width,"y":height},{"type":"line","x":0,"y":height},{"type":"close"}]}]
    })
}

fn document(layer: Value) -> Value {
    json!({"id":"book","metadata":{"colorspace":"p3"},"artboards":[
    {"id":"first","name":"Opening","x":-30,"y":10,"width":16,"height":10,"backgroundColor":"#ffffff","layers":[layer]},
    {"id":"second","name":"Ending","x":21,"y":10,"width":16,"height":10,"backgroundColor":"#ffd211","layers":[]}
    ]})
}

#[test]
fn translated_panel_mask_clips_the_group_before_opacity() -> Result<(), String> {
    let mut mask = rectangle(5, 3, "#ffffff");
    mask["id"] = json!("clip");
    mask["paths"][0]["id"] = json!("mask");
    let mut green = rectangle(5, 5, "#00ff00");
    green["transform"]["x"] = json!(2);
    green["id"] = json!("second-shape");
    green["paths"][0]["id"] = json!("second-box");
    let group = json!({
    "type":"group","id":"panel","visible":true,"locked":false,"opacity":0.5,
    "blendMode":"normal","maskType":"vector","mask":mask,"comicFrame":{"kind":"panel","width":8,"height":6,"gutter":0},
    "transform":{"x":3,"y":2,"scaleX":1,"scaleY":1,"rotation":0},
    "children":[rectangle(8,6,"#ff0000"),green]
    });
    let mut decorated = group.clone();
    decorated["comicFrame"]["border"] = json!("#ff0000");
    assert!(render(&file(&document(decorated)), 0, &[], &[]).is_err());
    let mut decorated = group.clone();
    decorated["mask"]["feather"] = json!(5);
    assert!(render(&file(&document(decorated)), 0, &[], &[]).is_err());
    let bytes = file(&document(group));
    let proof = Image::decode(&render(&bytes, 0, &[], &[])?)?;
    assert_eq!(proof.dimensions(), (16, 10));
    assert_eq!(proof.sample(2, 2), Some(&[255, 255, 255, 255][..]));
    assert_eq!(proof.sample(8, 3), Some(&[255, 255, 255, 255][..]));
    assert_eq!(proof.sample(3, 5), Some(&[255, 255, 255, 255][..]));
    for (x, channel) in [(3, 0), (6, 1)] {
        let sample = proof.sample(x, 3).unwrap();
        assert_eq!(sample[channel], 255);
        assert_eq!(sample[3], 255);
        assert!((127..=128).contains(&sample[2]));
        assert_eq!(sample[1 - channel], sample[2]);
    }
    let second = Image::decode(&render(&bytes, 1, &[], &[])?)?;
    assert_eq!(second.sample(0, 0), Some(&[255, 210, 17, 255][..]));
    assert!(render(&bytes, 2, &[], &[]).is_err());
    Ok(())
}

#[test]
fn custom_profiles_unknown_effects_and_malformed_inputs_refuse_proof() {
    let doc = document(rectangle(6, 5, "#7281c4"));
    let bytes = file(&doc);
    for end in [0, 6, 11, 15, 16, bytes.len() - 1] {
        assert!(render(&bytes[..end], 0, &[], &[]).is_err());
    }
    let mut old = bytes.clone();
    old[6] = 2;
    assert!(render(&old, 0, &[], &[]).is_err());
    for (path, invalid) in [
        ("/artboards/0/width", json!(9000)),
        ("/artboards/0/height", json!(0)),
        ("/artboards/0/layers/0/transform/rotation", json!(30)),
        ("/artboards/0/layers/0/blendMode", json!("multiply")),
        (
            "/artboards/0/layers/0/paths/0/segments/0/type",
            json!("arc"),
        ),
        ("/artboards/0/layers/0/fill/type", json!("gradient")),
        ("/metadata/colorspace", json!("cmyk")),
    ] {
        let mut copy = doc.clone();
        *copy.pointer_mut(path).unwrap() = invalid;
        assert!(render(&file(&copy), 0, &[], &[]).is_err(), "{path}");
    }
    let mut embedded = doc.clone();
    embedded["metadata"]["iccProfile"] = json!({"name":"custom"});
    assert!(render(&file(&embedded), 0, &[], &[]).is_err());
    let mut adjusted = doc.clone();
    adjusted["artboards"][0]["layers"][0]["effects"] = json!([{"type":"shadow"}]);
    assert!(render(&file(&adjusted), 0, &[], &[]).is_err());
}
