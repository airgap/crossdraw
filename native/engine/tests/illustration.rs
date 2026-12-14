use crossdraw_color::Image;
use crossdraw_engine::illustration::render;
use crossdraw_engine::{Blend, Drawing};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn file(doc: &Value) -> Vec<u8> {
    let payload = rmp_serde::to_vec_named(doc).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

#[derive(Serialize)]
struct Project<'a> {
    #[serde(flatten)]
    doc: &'a Value,
    #[serde(rename = "rasterChunks")]
    chunks: BTreeMap<&'a str, Pixels>,
}

#[derive(Clone, Serialize)]
struct Pixels {
    width: u32,
    height: u32,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

fn raster_file(doc: &Value, chunks: &[(&str, &Pixels)]) -> Vec<u8> {
    let chunks = chunks.iter().map(|(id, p)| (*id, (*p).clone())).collect();
    let payload = rmp_serde::to_vec_named(&Project { doc, chunks }).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn raster(id: &str, chunk: &str, x: f64, y: f64, width: u32, height: u32) -> Value {
    json!({
      "type":"raster","id":id,"name":"Paint","visible":true,"opacity":1,"locked":false,
      "transform":{"x":x,"y":y,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "imageChunkId":chunk,"width":width,"height":height
    })
}

// Straight RGBA where pixel (i, j) is [40i, 60j, 200, 255], except a fully transparent
// colored pixel at (0, 0) and a half-transparent blue one at (1, 0).
fn gradient() -> Pixels {
    let mut data = Vec::new();
    for j in 0..3u8 {
        for i in 0..4u8 {
            data.extend([40 * i, 60 * j, 200, 255]);
        }
    }
    data[..8].copy_from_slice(&[99, 99, 99, 0, 0, 0, 255, 128]);
    Pixels {
        width: 4,
        height: 3,
        data,
    }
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

// Rounding of partial alpha may differ by one between renderers.
fn near(sample: &[u8], expected: [u8; 4]) {
    for (got, want) in sample.iter().zip(expected) {
        assert!(got.abs_diff(want) <= 1, "{sample:?} vs {expected:?}");
    }
}

#[test]
fn translated_browser_rasters_keep_nominal_rgba_and_clip_to_the_board() -> Result<(), String> {
    let tile = gradient();
    let mut doc = document(raster("paint", "inside", 13., 8., 4, 3));
    let mut faded = raster("faded", "faded", 6., 4., 4, 3);
    faded["opacity"] = json!(0.5);
    let layers = doc["artboards"][0]["layers"].as_array_mut().unwrap();
    layers.push(raster("edge", "edge", -2., -1., 4, 3));
    layers.push(faded);
    let bytes = raster_file(
        &doc,
        &[("inside", &tile), ("edge", &tile), ("faded", &tile)],
    );
    let proof = Image::decode(&render(&bytes, 0, &[], &[])?)?;
    assert_eq!(proof.dimensions(), (16, 10));
    // A transparent chunk pixel keeps the background, whatever its straight color.
    assert_eq!(proof.sample(13, 8), Some(&[255, 255, 255, 255][..]));
    near(proof.sample(14, 8).unwrap(), [127, 127, 255, 255]);
    assert_eq!(proof.sample(15, 9), Some(&[80, 60, 200, 255][..]));
    for (x, y) in [(12, 8), (13, 7), (2, 0), (0, 2), (5, 4), (6, 3)] {
        assert_eq!(
            proof.sample(x, y),
            Some(&[255, 255, 255, 255][..]),
            "{x},{y}"
        );
    }
    // Chunk pixels (2, 1) and (3, 2) land at the board's top-left corner.
    assert_eq!(proof.sample(0, 0), Some(&[80, 60, 200, 255][..]));
    assert_eq!(proof.sample(1, 1), Some(&[120, 120, 200, 255][..]));
    near(proof.sample(8, 5).unwrap(), [167, 157, 227, 255]);
    let second = Image::decode(&render(&bytes, 1, &[], &[])?)?;
    assert_eq!(second.sample(0, 0), Some(&[255, 210, 17, 255][..]));
    Ok(())
}

#[test]
fn grouped_rasters_render_isolated_under_the_group_mask() -> Result<(), String> {
    let red = Pixels {
        width: 8,
        height: 6,
        data: [255, 0, 0, 255].repeat(48),
    };
    let green = Pixels {
        width: 2,
        height: 2,
        data: [0, 255, 0, 255].repeat(4),
    };
    let mut mask = rectangle(5, 3, "#ffffff");
    mask["id"] = json!("clip");
    mask["paths"][0]["id"] = json!("mask");
    mask["transform"]["x"] = json!(3);
    mask["transform"]["y"] = json!(2);
    let group = json!({
      "type":"group","id":"panel","visible":true,"locked":false,"opacity":0.5,
      "blendMode":"normal","maskType":"vector","mask":mask,
      "transform":{"x":3,"y":2,"scaleX":1,"scaleY":1,"rotation":0},
      "children":[raster("base","red",0.,0.,8,6),raster("top","green",1.,0.,2,2)]
    });
    let chunks = [("red", &red), ("green", &green)];
    let proof = Image::decode(&render(
        &raster_file(&document(group.clone()), &chunks),
        0,
        &[],
        &[],
    )?)?;
    near(proof.sample(3, 4).unwrap(), [255, 127, 127, 255]);
    // Green covers red inside the group, so only green shows through the group opacity.
    near(proof.sample(4, 2).unwrap(), [127, 255, 127, 255]);
    for (x, y) in [(8, 3), (4, 5), (2, 3), (10, 7)] {
        assert_eq!(
            proof.sample(x, y),
            Some(&[255, 255, 255, 255][..]),
            "{x},{y}"
        );
    }
    let mut alpha = group.clone();
    alpha["maskType"] = json!("alpha");
    assert!(render(&raster_file(&document(alpha), &chunks), 0, &[], &[]).is_err());
    let mut half = group;
    half["transform"]["x"] = json!(3.5);
    let error = render(&raster_file(&document(half), &chunks), 0, &[], &[]).unwrap_err();
    assert!(error.contains("whole pixels"), "{error}");
    Ok(())
}

#[test]
fn native_raster_layers_render_their_saved_pixels() -> Result<(), String> {
    let mut d = Drawing::new(4, 2)?;
    #[rustfmt::skip]
    let rgba = vec![
        255, 0, 0, 255,  0, 0, 255, 128,  9, 9, 9, 0,  0, 255, 0, 255,
        1, 2, 3, 255,  0, 0, 0, 0,  0, 0, 0, 0,  250, 251, 252, 255,
    ];
    let index = d.add_raster("Paint".into(), rgba)?;
    let proof = Image::decode(&render(&d.encode()?, 0, &[], &[])?)?;
    assert_eq!(proof.dimensions(), (4, 2));
    assert_eq!(proof.sample(0, 0), Some(&[255, 0, 0, 255][..]));
    near(proof.sample(1, 0).unwrap(), [127, 127, 255, 255]);
    assert_eq!(proof.sample(2, 0), Some(&[255, 255, 255, 255][..]));
    assert_eq!(proof.sample(3, 0), Some(&[0, 255, 0, 255][..]));
    assert_eq!(proof.sample(0, 1), Some(&[1, 2, 3, 255][..]));
    assert_eq!(proof.sample(3, 1), Some(&[250, 251, 252, 255][..]));

    d.set_layer_style(index, 1., Blend::Multiply)?;
    assert!(render(&d.encode()?, 0, &[], &[]).is_err());
    // Hidden layers are skipped before their compositing is checked.
    d.toggle_layer(index)?;
    let hidden = Image::decode(&render(&d.encode()?, 0, &[], &[])?)?;
    assert_eq!(hidden.sample(0, 0), Some(&[255, 255, 255, 255][..]));
    d.toggle_layer(index)?;
    d.set_layer_style(index, 0.5, Blend::Normal)?;
    let faded = Image::decode(&render(&d.encode()?, 0, &[], &[])?)?;
    near(faded.sample(0, 0).unwrap(), [255, 127, 127, 255]);
    assert_eq!(faded.sample(2, 0), Some(&[255, 255, 255, 255][..]));
    Ok(())
}

#[test]
fn unsupported_raster_semantics_refuse_proof() {
    let tile = gradient();
    let base = raster("paint", "tile", 2., 1., 4, 3);
    let mut locked = base.clone();
    locked["alphaLock"] = json!(true);
    for layer in [&base, &locked] {
        let bytes = raster_file(&document(layer.clone()), &[("tile", &tile)]);
        assert!(render(&bytes, 0, &[], &[]).is_ok());
    }
    for (field, value) in [
        (
            "transform",
            json!({"x":2.5,"y":1,"scaleX":1,"scaleY":1,"rotation":0}),
        ),
        (
            "transform",
            json!({"x":2,"y":1,"scaleX":2,"scaleY":1,"rotation":0}),
        ),
        ("width", json!(5)),
        ("height", json!(2)),
        ("width", json!(null)),
        ("imageChunkId", json!("missing")),
        ("imageChunkId", json!(7)),
        ("alphaLock", json!("yes")),
        ("cropRegion", json!({"x":0,"y":0,"width":2,"height":2})),
        (
            "meshWarp",
            json!({"sourceChunkId":"tile","grid":[],"renderedChecksum":0}),
        ),
        ("blendMode", json!("multiply")),
        ("effects", json!([{"type":"shadow"}])),
        ("maskType", json!("alpha")),
    ] {
        let mut layer = base.clone();
        layer[field] = value;
        let bytes = raster_file(&document(layer), &[("tile", &tile)]);
        assert!(render(&bytes, 0, &[], &[]).is_err(), "{field}");
    }
    let mut short = tile.clone();
    short.data.truncate(44);
    let bytes = raster_file(&document(base), &[("tile", &short)]);
    assert!(render(&bytes, 0, &[], &[]).is_err());
}
