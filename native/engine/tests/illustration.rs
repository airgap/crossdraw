use crossdraw_color::Image;
use crossdraw_engine::illustration::{
    export_svg, pdf::comic_pdf, render, render_transparent, sketch,
};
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
fn guides_are_editor_only_and_do_not_change_proofs() -> Result<(), String> {
    let mut doc = document(rectangle(7, 8, "#007f89"));
    doc["metadata"]["colorspace"] = json!("srgb");
    let plain = file(&doc);
    doc["artboards"][0]["guides"] = json!({"vertical":[2.5],"horizontal":[1,4]});
    let guided = file(&doc);
    assert_eq!(export_svg(&guided, 0)?, export_svg(&plain, 0)?);
    assert_eq!(render(&guided, 0, &[], &[])?, render(&plain, 0, &[], &[])?);
    assert_eq!(
        comic_pdf(&guided, &[0], &[], &[])?,
        comic_pdf(&plain, &[0], &[], &[])?
    );
    for invalid in [
        json!({"vertical":["x"],"horizontal":[]}),
        json!({"horizontal":[]}),
        json!({"vertical":[],"horizontal":[],"unexpected":1}),
    ] {
        doc["artboards"][0]["guides"] = invalid;
        let bad = file(&doc);
        assert!(export_svg(&bad, 0).is_err());
        assert!(render(&bad, 0, &[], &[]).is_err());
        assert!(comic_pdf(&bad, &[0], &[], &[]).is_err());
    }
    Ok(())
}

#[test]
fn the_snap_fixture_exports_as_curves_and_pressure_outlines() -> Result<(), String> {
    let input = include_bytes!("../../fixtures/curves.crow");
    let svg = export_svg(input, 0)?;
    assert!(svg.contains("M80 380 C200 100 540 100 660 380 C700 510 840 510 910 380"));
    assert!(svg.contains("stroke-linecap=\"round\" stroke-linejoin=\"round\""));
    assert!(!svg.contains("<image"));
    assert!(!comic_pdf(input, &[0], &[], &[])?
        .windows(6)
        .any(|s| s == b"/Image"));
    let png = Image::decode(&render(input, 0, &[], &[])?)?;
    assert_eq!(png.sample(390, 190), Some(&[0, 127, 137, 255][..]));
    Ok(())
}

#[test]
fn implicit_mask_edges_clip_identically_at_every_export() -> Result<(), String> {
    let mut layer = rectangle(12, 9, "#007f89");
    let mut mask = rectangle(5, 4, "#ffffff");
    mask["id"] = json!("mask");
    mask["paths"][0]["id"] = json!("clip");
    layer["maskType"] = json!("vector");
    layer["mask"] = mask;
    let mut doc = document(layer);
    doc["metadata"]["colorspace"] = json!("srgb");
    let explicit = file(&doc);
    doc["artboards"][0]["layers"][0]["mask"]["paths"][0]["segments"]
        .as_array_mut()
        .unwrap()
        .pop();
    let implicit = file(&doc);
    assert_eq!(export_svg(&implicit, 0)?, export_svg(&explicit, 0)?);
    assert_eq!(
        comic_pdf(&implicit, &[0], &[], &[])?,
        comic_pdf(&explicit, &[0], &[], &[])?
    );
    let mut broken = doc.clone();
    broken["artboards"][0]["layers"][0]["paths"][0]["segments"]
        .as_array_mut()
        .unwrap()
        .pop();
    let broken = file(&broken);
    for error in [
        render(&broken, 0, &[], &[]).unwrap_err(),
        comic_pdf(&broken, &[0], &[], &[]).unwrap_err(),
        export_svg(&broken, 0).unwrap_err(),
    ] {
        assert!(error.contains("closed flag"), "{error}");
    }
    let image = render(&implicit, 0, &[], &[])?;
    assert_eq!(image, render(&explicit, 0, &[], &[])?);
    let pixels = Image::decode(&image)?;
    assert_eq!(pixels.sample(4, 3), Some(&[0, 127, 137, 255][..]));
    assert_eq!(pixels.sample(5, 3), Some(&[255, 255, 255, 255][..]));
    assert_eq!(pixels.sample(4, 4), Some(&[255, 255, 255, 255][..]));
    Ok(())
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
    let alpha = Image::decode(&render_transparent(&bytes, 0, &[], &[])?)?;
    assert_eq!(alpha.sample(2, 2), Some(&[0, 0, 0, 0][..]));
    assert_eq!(alpha.sample(8, 3), Some(&[0, 0, 0, 0][..]));
    assert_eq!(alpha.sample(3, 5), Some(&[0, 0, 0, 0][..]));
    near(alpha.sample(3, 3).unwrap(), [255, 0, 0, 128]);
    near(alpha.sample(6, 3).unwrap(), [0, 255, 0, 128]);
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
    let mut multiply = doc.clone();
    multiply["artboards"][0]["layers"][0]["blendMode"] = json!("multiply");
    assert_eq!(
        render(&file(&multiply), 0, &[], &[]).unwrap(),
        render(&bytes, 0, &[], &[]).unwrap()
    );
    for (path, invalid) in [
        ("/artboards/0/width", json!(9000)),
        ("/artboards/0/height", json!(0)),
        ("/artboards/0/layers/0/transform/rotation", json!(30)),
        ("/artboards/0/layers/0/blendMode", json!("overlay")),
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
    let multiplied = Image::decode(&render(&d.encode()?, 0, &[], &[])?)?;
    for y in 0..2 {
        for x in 0..4 {
            assert_eq!(multiplied.sample(x, y), proof.sample(x, y));
        }
    }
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
    let mut multiply = base.clone();
    multiply["blendMode"] = json!("multiply");
    let proof = |layer| {
        render(
            &raster_file(&document(layer), &[("tile", &tile)]),
            0,
            &[],
            &[],
        )
        .unwrap()
    };
    assert_eq!(proof(multiply), proof(base.clone()));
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
        ("blendMode", json!("overlay")),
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

// Big-endian 16-bit words. Negative values are two's complement and 32-bit fields are
// written as their high then low word.
fn words(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&v| (v as u16).to_be_bytes())
        .collect()
}

// A minimal TrueType face: a 1000-unit em, ascender 800, descender -200 and a 1000-unit
// advance for every glyph. "H" is a solid block from the baseline to the ascender, so at
// 10px each glyph fills a 10 x 8 pixel cell with whole-pixel edges.
fn block_font() -> Vec<u8> {
    #[rustfmt::skip]
    let tables: [(&[u8; 4], Vec<u8>); 7] = [
        // Format 12 Unicode map: space to empty glyph 1, "H" to block glyph 2.
        (b"cmap", words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 40, 0, 0, 0, 2,
            0, 0x20, 0, 0x20, 0, 1, 0, 0x48, 0, 0x48, 0, 2])),
        // One contour of four on-curve points with 16-bit coordinate deltas.
        (b"glyf", words(&[1, 0, 0, 1000, 800, 3, 0, 0x0101, 0x0101,
            0, 1000, 0, -1000, 0, 0, 800, 0])),
        (b"head", words(&[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 1000, 800, 0, 8, 2, 1, 0])),
        (b"hhea", words(&[1, 0, 800, -200, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, 3])),
        (b"hmtx", words(&[1000, 0, 1000, 0, 1000, 0])),
        // Long offsets: .notdef and space have no outline.
        (b"loca", words(&[0, 0, 0, 0, 0, 0, 0, 34])),
        (b"maxp", words(&[1, 0, 3, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])),
    ];
    let mut font = words(&[1, 0, tables.len() as i32, 64, 2, 48]);
    let mut data = Vec::new();
    for (tag, table) in &tables {
        let at = (12 + 16 * tables.len() + data.len()) as i32;
        font.extend(*tag);
        font.extend(words(&[0, 0, at >> 16, at & 0xffff, 0, table.len() as i32]));
        data.extend(table);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    font.extend(data);
    font
}

// Black 10px block text with 10px lines, its first line top at (2, 3).
fn text_layer(text: &str) -> Value {
    json!({
      "type":"text","id":"words","name":"Words","visible":true,"opacity":1,"locked":false,
      "transform":{"x":2,"y":3,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "text":text,"fontFamily":"sans-serif","fontSize":10,"fontWeight":"normal",
      "fontStyle":"normal","textAlign":"left","lineHeight":1,"letterSpacing":0,"color":"#000000"
    })
}

// Renders `layer` alone on a white 40 x 40 page with the block font as both weights.
fn typeset(layer: &Value) -> Result<Vec<u8>, String> {
    let page = json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":40,"height":40,
       "backgroundColor":"#ffffff","layers":[layer]}
    ]});
    let font = block_font();
    render(&file(&page), 0, &font, &font)
}

// Each mark is a pixel that must be solid black ink or the untouched white page.
fn marks(png: &[u8], marks: &[(u32, u32, bool)]) -> Result<(), String> {
    let page = Image::decode(png)?;
    for &(x, y, ink) in marks {
        let want: &[u8] = if ink { &[0, 0, 0, 255] } else { &[255; 4] };
        assert_eq!(page.sample(x, y), Some(want), "{x},{y}");
    }
    Ok(())
}

#[test]
fn explicit_newlines_start_aligned_lines_and_keep_empty_paragraphs() -> Result<(), String> {
    // Blocks cover rows 3..11, then 13..21 and 23..31; the middle paragraph is empty.
    #[rustfmt::skip]
    let lines = [
        (5, 7, true), (15, 7, false),
        (5, 12, false), (5, 17, false), (25, 17, false),
        (5, 27, true), (15, 27, false), (25, 27, true), (35, 27, false), (5, 35, false),
    ];
    marks(&typeset(&text_layer("H\n\nH H"))?, &lines)?;
    // Point text centers each line on its own width around the layer origin.
    let mut centered = text_layer("HH\nH");
    centered["textAlign"] = json!("center");
    centered["transform"]["x"] = json!(20);
    #[rustfmt::skip]
    let lines = [
        (8, 7, false), (12, 7, true), (27, 7, true), (32, 7, false),
        (12, 17, false), (17, 17, true), (22, 17, true), (27, 17, false),
    ];
    marks(&typeset(&centered)?, &lines)?;
    // Other line breaks would be drawn as spaces or glyphs by the browser, not as new lines.
    for (text, code) in [
        ("H\r\nH", "U+000D"),
        ("H\u{2029}H", "U+2029"),
        ("H\u{85}H", "U+0085"),
    ] {
        let error = typeset(&text_layer(text)).unwrap_err();
        assert!(error.contains(code), "{error}");
    }
    Ok(())
}

#[test]
fn area_paragraphs_wrap_and_their_last_lines_stay_unjustified() -> Result<(), String> {
    let mut area = text_layer("H H H\nH H");
    area["textMode"] = json!("area");
    area["textWidth"] = json!(35);
    area["textAlign"] = json!("justify");
    // "H H H" wraps after "H H", whose one space takes the 5px of slack. "H H" after the
    // newline ends its paragraph, so it keeps its natural spacing like the browser.
    #[rustfmt::skip]
    let lines = [
        (5, 7, true), (15, 7, false), (24, 7, false), (30, 7, true), (36, 7, true),
        (5, 17, true), (15, 17, false), (30, 17, false),
        (5, 27, true), (15, 27, false), (24, 27, true), (30, 27, true), (34, 27, false),
    ];
    marks(&typeset(&area)?, &lines)?;
    // A 20px tall box holds two lines, so the second paragraph is not drawn.
    area["textHeight"] = json!(20);
    let lines = [
        (30, 7, true),
        (5, 17, true),
        (5, 27, false),
        (24, 27, false),
    ];
    marks(&typeset(&area)?, &lines)?;
    Ok(())
}

#[test]
fn paragraph_spacing_adds_no_space_like_the_browser_layout() -> Result<(), String> {
    let mut area = text_layer("H H H\nH H");
    area["textMode"] = json!("area");
    area["textWidth"] = json!(35);
    area["textAlign"] = json!("justify");
    for base in [text_layer("H\n\nH H"), area] {
        let plain = typeset(&base)?;
        marks(&plain, &[(5, 7, true), (5, 27, true), (15, 27, false)])?;
        for spacing in [json!(0), json!(24), json!(-3.5), json!(null)] {
            let mut spaced = base.clone();
            spaced["paragraphSpacing"] = spacing.clone();
            assert_eq!(typeset(&spaced)?, plain, "{spacing}");
        }
    }
    for (spacing, message) in [
        (json!("12"), "paragraphSpacing must be a number"),
        (json!([12]), "paragraphSpacing must be a number"),
        (json!(2.0e6), "paragraphSpacing is out of range"),
        (json!(-2.0e6), "paragraphSpacing is out of range"),
    ] {
        let mut layer = text_layer("H\nH");
        layer["paragraphSpacing"] = spacing;
        let error = typeset(&layer).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
    // Only paragraph spacing is accepted; indents still refuse the proof.
    let mut indented = text_layer("H\nH");
    indented["paragraphIndent"] = json!(8);
    let error = typeset(&indented).unwrap_err();
    assert!(error.contains("paragraphIndent"), "{error}");
    Ok(())
}

// A 40 x 30 sRGB page: SVG hex colors are sRGB.
fn page(layers: Value) -> Value {
    json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":40,"height":30,
       "backgroundColor":"#FFFFFF","layers":layers}
    ]})
}

#[test]
fn svg_keeps_exact_cubic_handles_groups_and_browser_opacity() -> Result<(), String> {
    let curve = json!({
      "type":"vector","id":"curve","name":"Curve","visible":true,"opacity":0.5,"locked":false,
      "transform":{"x":1.5,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fill":{"type":"solid","opacity":0.5,"color":"#FF0000"},
      "stroke":{"color":"#0000ff","opacity":1,"width":1.5,"position":"center",
        "linecap":"round","linejoin":"miter","miterLimit":4},
      "paths":[{"id":"bend","closed":true,"segments":[
        {"type":"move","x":0,"y":0},
        {"type":"cubic","cp1x":1.25,"cp1y":-0.5,"cp2x":7.125,"cp2y":3.0000001,"x":8,"y":6},
        {"type":"line","x":0,"y":6},{"type":"close"}]}]
    });
    let rule = json!({
      "type":"vector","id":"rule","name":"Rule","visible":true,"opacity":1,"locked":false,
      "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fill":null,
      "stroke":{"color":"#000000","opacity":1,"width":2,"position":"center",
        "linecap":"butt","linejoin":"bevel","miterLimit":10},
      "paths":[{"id":"stem","closed":false,"segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":4,"y":0}]}]
    });
    let group = json!({
      "type":"group","id":"panel","name":"Panel","visible":true,"locked":false,"opacity":0.5,
      "blendMode":"normal","transform":{"x":3,"y":2,"scaleX":1,"scaleY":1,"rotation":0},
      "children":[rule]
    });
    let mut hidden = rectangle(2, 2, "#00ff00");
    hidden["visible"] = json!(false);
    let bytes = file(&page(json!([curve, group, hidden])));
    // An ungrouped layer's opacity multiplies each paint, as on the browser canvas; a group
    // composites once. Hidden layers stay editable but undisplayed.
    assert_eq!(
        export_svg(&bytes, 0)?,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30" viewBox="0 0 40 30">
  <rect width="40" height="30" fill="#ffffff"/>
  <g transform="translate(1.5 0)">
    <path d="M0 0 C1.25 -0.5 7.125 3.0000001 8 6 L0 6 Z" fill="#ff0000" fill-opacity="0.25" stroke="#0000ff" stroke-width="1.5" stroke-opacity="0.5" stroke-linecap="round" stroke-linejoin="miter" stroke-miterlimit="10"/>
  </g>
  <g transform="translate(3 2)" opacity="0.5">
    <g>
      <path d="M0 0 L4 0" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="butt" stroke-linejoin="bevel"/>
    </g>
  </g>
  <g display="none">
    <path d="M0 0 L2 0 L2 2 L0 2 Z" fill="#00ff00"/>
  </g>
</svg>
"##
    );
    let error = export_svg(&bytes, 1).unwrap_err();
    assert!(error.contains("existing artboard"), "{error}");
    Ok(())
}

#[test]
fn svg_masks_intersect_each_path_in_the_browser_placement() -> Result<(), String> {
    let mut clip = rectangle(5, 3, "#ffffff");
    clip["transform"]["x"] = json!(1);
    clip["transform"]["y"] = json!(1);
    clip["paths"].as_array_mut().unwrap().push(json!({
      "id":"hole","closed":true,"fillRule":"evenodd","segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":4,"y":0},
        {"type":"line","x":0,"y":4},{"type":"close"}]
    }));
    let mut masked = rectangle(8, 6, "#ff0000");
    masked["transform"]["x"] = json!(2);
    masked["transform"]["y"] = json!(1);
    masked["opacity"] = json!(0.5);
    masked["maskType"] = json!("vector");
    masked["mask"] = clip;
    // A comic frame's mask sits inside the frame's transform; other masks sit outside.
    let frame = json!({
      "type":"group","id":"panel","name":"Panel","visible":true,"locked":false,"opacity":1,
      "blendMode":"normal","comicFrame":{"kind":"panel","width":8,"height":6,"gutter":0},
      "transform":{"x":3,"y":2,"scaleX":1,"scaleY":1,"rotation":0},
      "mask":rectangle(8, 6, "#ffffff"),"children":[rectangle(8, 6, "#00ff00")]
    });
    let doc = page(json!([masked, frame]));
    assert_eq!(
        export_svg(&file(&doc), 0)?,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30" viewBox="0 0 40 30">
  <rect width="40" height="30" fill="#ffffff"/>
  <defs><clipPath id="clip-1"><path d="M0 0 L5 0 L5 3 L0 3 Z" transform="translate(1 1)"/></clipPath></defs>
  <defs><clipPath id="clip-2"><path d="M0 0 L4 0 L0 4 Z" transform="translate(1 1)" clip-rule="evenodd"/></clipPath></defs>
  <g clip-path="url(#clip-1)">
    <g clip-path="url(#clip-2)">
      <g transform="translate(2 1)" opacity="0.5">
        <path d="M0 0 L8 0 L8 6 L0 6 Z" fill="#ff0000"/>
      </g>
    </g>
  </g>
  <defs><clipPath id="clip-3"><path d="M0 0 L8 0 L8 6 L0 6 Z" transform="translate(3 2)"/></clipPath></defs>
  <g clip-path="url(#clip-3)">
    <g transform="translate(3 2)">
      <g>
        <path d="M0 0 L8 0 L8 6 L0 6 Z" fill="#00ff00"/>
      </g>
    </g>
  </g>
</svg>
"##
    );
    let mut hidden = doc.clone();
    hidden["artboards"][0]["layers"][0]["visible"] = json!(false);
    let svg = export_svg(&file(&hidden), 0)?;
    assert!(
        svg.contains("<g display=\"none\" clip-path=\"url(#clip-1)\">"),
        "{svg}"
    );
    for (path, value, message) in [
        ("/mask/visible", json!(false), "Hidden masks"),
        ("/mask/paths", json!([]), "without paths"),
        ("/mask/type", json!("raster"), "vector clip masks"),
        ("/maskType", json!("alpha"), "vector clip masks"),
        ("/mask/transform/scaleX", json!(2), "Scaled"),
        (
            "/paths/0/fillRule",
            json!("winding"),
            "Invalid path fill rule",
        ),
    ] {
        let mut copy = doc.clone();
        let layer = &mut copy["artboards"][0]["layers"][0];
        match layer.pointer_mut(path) {
            Some(slot) => *slot = value,
            None => layer["paths"][0]["fillRule"] = value,
        }
        let error = export_svg(&file(&copy), 0).unwrap_err();
        assert!(error.contains(message), "{path}: {error}");
    }
    Ok(())
}

#[test]
fn svg_patterns_keep_unscaled_tile_pixels_as_rectangles() -> Result<(), String> {
    let tile = Pixels {
        width: 3,
        height: 1,
        data: vec![255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 128],
    };
    let tone = json!({
      "type":"fill","id":"tone","name":"Tone","visible":true,"opacity":0.5,"locked":false,
      "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fillType":"pattern","patternImageId":"dots","patternScale":1,"patternRotation":0
    });
    let panel = |x: f64, tone: &Value| {
        page(json!([{
          "type":"group","id":"panel","name":"Panel","visible":true,"locked":false,"opacity":1,
          "blendMode":"normal","transform":{"x":x,"y":3,"scaleX":1,"scaleY":1,"rotation":0},
          "children":[tone]
        }]))
    };
    let svg = export_svg(&raster_file(&panel(2., &tone), &[("dots", &tile)]), 0)?;
    // Tiling starts at the group origin and the fill covers a board-sized rectangle there.
    assert_eq!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30" viewBox="0 0 40 30">
  <rect width="40" height="30" fill="#ffffff"/>
  <g transform="translate(2 3)">
    <defs><pattern id="pattern-1" patternUnits="userSpaceOnUse" width="3" height="1">
      <rect x="0" y="0" width="2" height="1" fill="#ff0000"/>
      <rect x="2" y="0" width="1" height="1" fill="#0000ff" fill-opacity="0.5019607843137255"/>
    </pattern></defs>
    <rect width="40" height="30" fill="url(#pattern-1)" fill-opacity="0.5"/>
  </g>
</svg>
"##
    );
    for (x, field, value, message) in [
        (2., "patternScale", json!(2), "unscaled"),
        (2., "patternRotation", json!(45), "Rotated"),
        (
            2.,
            "patternImageId",
            json!("missing"),
            "Missing pattern raster",
        ),
        (2.5, "patternScale", json!(1), "whole pixels"),
    ] {
        let mut changed = tone.clone();
        changed[field] = value;
        let bytes = raster_file(&panel(x, &changed), &[("dots", &tile)]);
        let error = export_svg(&bytes, 0).unwrap_err();
        assert!(error.contains(message), "{field}: {error}");
    }
    let mut short = tile.clone();
    short.data.truncate(8);
    let error = export_svg(&raster_file(&panel(2., &tone), &[("dots", &short)]), 0).unwrap_err();
    assert!(error.contains("Invalid raster chunk"), "{error}");
    let paint = page(json!([raster("paint", "dots", 0., 0., 3, 1)]));
    let error = export_svg(&raster_file(&paint, &[("dots", &tile)]), 0).unwrap_err();
    assert!(error.contains("Raster layers"), "{error}");
    Ok(())
}

#[test]
fn svg_refuses_content_it_would_lose_or_restyle() {
    let doc = page(json!([rectangle(6, 5, "#7281c4")]));
    assert!(export_svg(&file(&doc), 0).is_ok());
    let dashed = json!({"color":"#000000","opacity":1,"width":2,"position":"center",
      "linecap":"butt","linejoin":"miter","miterLimit":10,"dasharray":[2,1]});
    let mut inside = dashed.clone();
    inside["dasharray"] = json!(null);
    inside["position"] = json!("inside");
    #[rustfmt::skip]
    let cases = [
        ("/metadata/colorspace", json!("p3"), "sRGB documents"),
        ("/metadata/iccProfile", json!({"name":"custom"}), "Embedded working profiles"),
        ("~/transform/rotation", json!(30), "Scaled, rotated or skewed"),
        ("~/fill/type", json!("gradient"), "solid vector fills"),
        ("~/stroke", dashed, "plain centered strokes"),
        ("~/stroke", inside, "plain centered strokes"),
        ("~/paths/0/segments/1/type", json!("quadratic"), "move, line, cubic and close"),
        ("~/paths/0/closed", json!(false), "closed flag"),
        ("~/shapeParams", json!({"shapeType":"rectangle","width":6,"height":5}), "shapeParams"),
        ("~/blendMode", json!("multiply"), "Blend modes"),
        ("~/effects", json!([{"type":"shadow"}]), "layer effects"),
        ("~/clipToBelow", json!(true), "Clipping groups"),
        ("~/type", json!("text"), "Text layers"),
        ("~/type", json!("adjustment"), "group, vector and fill layers only"),
    ];
    for (path, value, message) in cases {
        let mut copy = doc.clone();
        // "~" stands for the only layer; missing fields are added.
        let target = match path.strip_prefix('~') {
            Some(rest) => (&mut copy["artboards"][0]["layers"][0], rest),
            None => (&mut copy, path),
        };
        let (parent, key) = target.1.rsplit_once('/').unwrap();
        target.0.pointer_mut(parent).unwrap()[key] = value;
        let error = export_svg(&file(&copy), 0).unwrap_err();
        assert!(error.contains(message), "{path}: {error}");
    }
    // Hidden layers are written, so they must be exportable too.
    let mut hidden = doc.clone();
    hidden["artboards"][0]["layers"][0]["visible"] = json!(false);
    hidden["artboards"][0]["layers"][0]["fill"]["type"] = json!("gradient");
    let error = export_svg(&file(&hidden), 0).unwrap_err();
    assert!(error.contains("solid vector fills"), "{error}");
}

#[test]
fn svg_mask_paths_share_the_proofs_pass_limit() -> Result<(), String> {
    // One-point paths cost a single segment each, so only the pass limit bounds how deeply
    // their clips nest around the layer.
    let dot = json!({"id":"dot","closed":false,"segments":[{"type":"move","x":0,"y":0}]});
    let masked = |paths: usize| {
        let mut layer = rectangle(8, 6, "#ff0000");
        let mut mask = rectangle(5, 3, "#ffffff");
        mask["paths"] = Value::Array(vec![dot.clone(); paths]);
        layer["maskType"] = json!("vector");
        layer["mask"] = mask;
        layer
    };
    let svg = export_svg(&file(&page(json!([masked(32), masked(32)]))), 0)?;
    assert_eq!(svg.matches("<clipPath ").count(), 64);
    // Each layer's 32 clips nest below the root, then its group and its path.
    let indent = svg.lines().map(|l| l.len() - l.trim_start().len()).max();
    assert_eq!(indent, Some(2 * 34));
    // The limit covers the whole artboard, not each mask.
    for layers in [json!([masked(65)]), json!([masked(32), masked(33)])] {
        let error = export_svg(&file(&page(layers)), 0).unwrap_err();
        assert!(error.contains("limits"), "{error}");
    }
    let error = render(&file(&page(json!([masked(65)]))), 0, &[], &[]).unwrap_err();
    assert!(error.contains("limits"), "{error}");
    Ok(())
}

#[test]
fn svg_writes_tiny_values_exactly_in_their_shortest_form() -> Result<(), String> {
    // Plain decimals would spell the smallest subnormal with over 300 digits.
    let tiny = 5e-324_f64;
    let mut layer = rectangle(6, 5, "#7281c4");
    layer["transform"]["x"] = json!(tiny);
    layer["transform"]["y"] = json!(-1e-7);
    layer["fill"]["opacity"] = json!(tiny);
    layer["stroke"] = json!({"color":"#000000","opacity":2.5e-308,"width":tiny,
      "position":"center","linecap":"butt","linejoin":"bevel"});
    layer["paths"][0]["segments"] = json!([
      {"type":"move","x":tiny,"y":-tiny},
      {"type":"cubic","cp1x":tiny,"cp1y":tiny,"cp2x":1.5e-10,"cp2y":0.001,"x":65536,"y":0.25},
      {"type":"close"}
    ]);
    assert_eq!(
        export_svg(&file(&page(json!([layer.clone()]))), 0)?,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30" viewBox="0 0 40 30">
  <rect width="40" height="30" fill="#ffffff"/>
  <g transform="translate(5e-324 -1e-7)">
    <path d="M5e-324 -5e-324 C5e-324 5e-324 1.5e-10 1e-3 65536 0.25 Z" fill="#7281c4" fill-opacity="5e-324" stroke="#000000" stroke-width="5e-324" stroke-opacity="2.5e-308" stroke-linecap="butt" stroke-linejoin="bevel"/>
  </g>
</svg>
"##
    );
    // The written text reads back as the saved values, not as zero.
    for (text, value) in [("5e-324", tiny), ("-1e-7", -1e-7), ("1e-3", 0.001)] {
        assert_eq!(text.parse::<f64>(), Ok(value), "{text}");
    }
    // Path data stays proportional to the segment count.
    let cubic = json!({"type":"cubic","cp1x":tiny,"cp1y":tiny,"cp2x":tiny,"cp2y":tiny,
      "x":tiny,"y":tiny});
    let mut segments = vec![json!({"type":"move","x":tiny,"y":tiny})];
    segments.extend(vec![cubic; 1000]);
    segments.push(json!({"type":"close"}));
    layer["paths"][0]["segments"] = Value::Array(segments);
    let svg = export_svg(&file(&page(json!([layer]))), 0)?;
    assert!(svg.len() < 64 * 1000, "{} bytes", svg.len());
    Ok(())
}

// One path of two squares wound the same way, each [left, top, right, bottom]: nonzero fills
// the inner square too, while even-odd leaves it a hole. `None` leaves fillRule unset.
fn compound(id: &str, (outer, inner): ([u32; 4], [u32; 4]), rule: Option<&str>) -> Value {
    let square = |[l, t, r, b]: [u32; 4]| {
        [
            json!({"type":"move","x":l,"y":t}),
            json!({"type":"line","x":r,"y":t}),
            json!({"type":"line","x":r,"y":b}),
            json!({"type":"line","x":l,"y":b}),
            json!({"type":"close"}),
        ]
    };
    let segments: Vec<Value> = square(outer).into_iter().chain(square(inner)).collect();
    let mut path = json!({"id":id,"closed":true,"segments":segments});
    if let Some(rule) = rule {
        path["fillRule"] = json!(rule);
    }
    path
}

const LEFT: ([u32; 4], [u32; 4]) = ([0, 0, 20, 30], [4, 4, 16, 26]);
const RIGHT: ([u32; 4], [u32; 4]) = ([20, 0, 40, 30], [24, 4, 36, 26]);
// The mask covers the page but for a hole across the seam of the two fills, inside both rings.
const SEAM: ([u32; 4], [u32; 4]) = ([0, 0, 40, 30], [17, 11, 23, 19]);
const RULES: [Option<&str>; 3] = [None, Some("nonzero"), Some("evenodd")];

fn evenodd(rule: Option<&str>) -> bool {
    rule == Some("evenodd")
}

// A black layer covering the 40 x 30 page with two compound paths, each with its own rule,
// clipped by a compound mask path with a third.
fn ruled(left: Option<&str>, right: Option<&str>, clip: Option<&str>) -> Value {
    let mut mask = rectangle(40, 30, "#ffffff");
    mask["id"] = json!("clip");
    mask["paths"] = json!([compound("seam", SEAM, clip)]);
    let mut layer = rectangle(40, 30, "#000000");
    layer["paths"] = json!([
        compound("left", LEFT, left),
        compound("right", RIGHT, right)
    ]);
    layer["maskType"] = json!("vector");
    layer["mask"] = mask;
    layer
}

#[test]
fn proof_fills_and_clips_compound_paths_with_each_paths_own_rule() -> Result<(), String> {
    for left in RULES {
        for right in RULES {
            for clip in RULES {
                let bytes = file(&page(json!([ruled(left, right, clip)])));
                let proof = Image::decode(&render(&bytes, 0, &[], &[])?)?;
                assert_eq!(proof.dimensions(), (40, 30));
                // Rings are ink under every rule; a hole shows the page only under even-odd.
                for (x, y, ink) in [
                    (2, 2, true),
                    (18, 5, true),
                    (37, 27, true),
                    (10, 15, !evenodd(left)),
                    (30, 15, !evenodd(right)),
                    (20, 15, !evenodd(clip)),
                ] {
                    let want: &[u8] = if ink { &[0, 0, 0, 255] } else { &[255; 4] };
                    assert_eq!(
                        proof.sample(x, y),
                        Some(want),
                        "{x},{y}: fill {left:?} {right:?}, clip {clip:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

// The one line of `svg` drawing path data `d`.
fn svg_line<'a>(svg: &'a str, d: &str) -> &'a str {
    let attribute = format!(" d=\"{d}\"");
    let lines: Vec<&str> = svg.lines().filter(|l| l.contains(&attribute)).collect();
    assert_eq!(lines.len(), 1, "{d}: {svg}");
    lines[0]
}

#[test]
fn svg_writes_each_paths_fill_rule_apart_from_its_clip_rule() -> Result<(), String> {
    const LEFT_D: &str = "M0 0 L20 0 L20 30 L0 30 Z M4 4 L16 4 L16 26 L4 26 Z";
    const RIGHT_D: &str = "M20 0 L40 0 L40 30 L20 30 Z M24 4 L36 4 L36 26 L24 26 Z";
    const SEAM_D: &str = "M0 0 L40 0 L40 30 L0 30 Z M17 11 L23 11 L23 19 L17 19 Z";
    for left in RULES {
        for right in RULES {
            for clip in RULES {
                let combo = format!("fill {left:?} {right:?}, clip {clip:?}");
                let svg = export_svg(&file(&page(json!([ruled(left, right, clip)]))), 0)?;
                for (d, rule) in [(LEFT_D, left), (RIGHT_D, right)] {
                    let line = svg_line(&svg, d);
                    assert!(line.trim_start().starts_with("<path "), "{combo}: {line}");
                    assert_eq!(
                        line.contains(" fill-rule=\"evenodd\""),
                        evenodd(rule),
                        "{combo}: {line}"
                    );
                    assert_eq!(line.contains("evenodd"), evenodd(rule), "{combo}: {line}");
                    assert!(!line.contains("clip-rule"), "{combo}: {line}");
                }
                let line = svg_line(&svg, SEAM_D);
                assert!(
                    line.trim_start().starts_with("<defs><clipPath "),
                    "{combo}: {line}"
                );
                assert_eq!(
                    line.contains(" clip-rule=\"evenodd\""),
                    evenodd(clip),
                    "{combo}: {line}"
                );
                assert_eq!(line.contains("evenodd"), evenodd(clip), "{combo}: {line}");
                assert!(!line.contains("fill-rule"), "{combo}: {line}");
                let fills = [left, right].into_iter().filter(|r| evenodd(*r)).count();
                assert_eq!(svg.matches("fill-rule=\"evenodd\"").count(), fills, "{svg}");
                assert_eq!(
                    svg.matches("clip-rule=\"evenodd\"").count(),
                    usize::from(evenodd(clip)),
                    "{svg}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn unknown_fill_rules_refuse_the_proof_and_svg() {
    let named = [
        "winding", "EvenOdd", "evenOdd", "even-odd", "nonZero", "non-zero", "", " evenodd",
        "evenodd ",
    ];
    let other = [
        json!(0),
        json!(1),
        json!(true),
        json!({}),
        json!(["evenodd"]),
    ];
    for target in ["/paths/0", "/paths/1", "/mask/paths/0"] {
        for rule in named.map(|r| json!(r)).into_iter().chain(other.clone()) {
            let mut layer = ruled(None, None, None);
            layer.pointer_mut(target).unwrap()["fillRule"] = rule.clone();
            let bytes = file(&page(json!([layer])));
            let errors = [
                render(&bytes, 0, &[], &[]).unwrap_err(),
                export_svg(&bytes, 0).unwrap_err(),
            ];
            for error in errors {
                if rule.is_string() {
                    assert!(
                        error.contains("Invalid path fill rule"),
                        "{target} {rule}: {error}"
                    );
                }
                assert!(!error.contains("Even-odd"), "{target} {rule}: {error}");
            }
        }
    }
}

#[test]
fn shared_symbol_edits_repaint_nested_and_direct_instances() -> Result<(), String> {
    use crossdraw_engine::SymbolFill;
    let instance = |id: &str, symbol: &str, x: i32| {
        json!({
            "type":"symbol-instance","id":id,"name":id,"visible":true,"locked":false,"opacity":1,
            "blendMode":"normal","symbolId":symbol,
            "transform":{"x":x,"y":1,"scaleX":1,"scaleY":1,"rotation":0}
        })
    };
    let mut doc = document(instance("direct", "swatch", 1));
    doc["artboards"][0]["layers"]
        .as_array_mut()
        .unwrap()
        .push(instance("nested", "badge", 7));
    doc["symbols"] = json!([
        {"id":"swatch","name":"Accent","layers":[rectangle(3,3,"#ff0000")]},
        {"id":"badge","name":"Badge","layers":[instance("inner","swatch",2)]}
    ]);
    doc["metadata"]["colorspace"] = json!("srgb");
    let source = file(&doc);
    let mut edit = SymbolFill::open(&source, "swatch", "ink")?;
    let proof = |bytes: &[u8]| Image::decode(&render(bytes, 0, &[], &[])?);
    let original = proof(&source)?;
    assert!(edit.set_rgb(0x1234ef)?);
    let copy = edit.save()?;
    let changed = proof(&copy)?;
    let svg = export_svg(&copy, 0)?;
    assert_eq!(svg.matches("fill=\"#1234ef\"").count(), 2);
    assert!(!svg.contains("<image"));
    let pages = comic_pdf(&copy, &[1, 0, 1], &[], &[])?;
    assert!(!String::from_utf8_lossy(&pages).contains("/Subtype /Image"));
    for x in [2, 10] {
        assert_eq!(original.sample(x, 2), Some(&[255, 0, 0, 255][..]));
        assert_eq!(changed.sample(x, 2), Some(&[18, 52, 239, 255][..]));
    }
    assert_eq!(original.sample(7, 2), changed.sample(7, 2));
    assert!(edit.undo());
    assert_eq!(edit.save()?, source);
    assert!(edit.redo());
    assert_eq!(edit.save()?, copy);
    let reject = |doc: &Value| assert!(render(&file(doc), 0, &[], &[]).is_err());
    for (key, value) in [
        ("activeVariant", json!("Hover")),
        ("overrides", json!({"ink":{"visible":false}})),
        ("symbolId", json!("missing")),
    ] {
        let mut bad = doc.clone();
        bad["artboards"][0]["layers"][0][key] = value;
        reject(&bad);
    }
    let mut duplicate = doc.clone();
    duplicate["symbols"][1]["id"] = json!("swatch");
    reject(&duplicate);
    doc["symbols"][1]["layers"][0]["symbolId"] = json!("badge");
    reject(&doc);
    assert!(export_svg(&file(&doc), 0).is_err());
    assert!(comic_pdf(&file(&doc), &[0], &[], &[]).is_err());
    Ok(())
}

#[test]
fn embedded_rgba_is_proofed_after_replacement_and_undo() -> Result<(), String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use crossdraw_engine::SmartPng;
    let data = STANDARD.encode([0, 255, 0, 255].repeat(40));
    let smart = json!({
        "type":"smart-object","id":"logo","name":"Logo","visible":true,"locked":false,"opacity":1,
        "blendMode":"normal","sourceType":"embedded","cachedWidth":8,"cachedHeight":5,"smartFilters":[],
        "transform":{"x":2,"y":3,"scaleX":1,"scaleY":1,"rotation":0},
        "embeddedData":{"format":"png","data":data,"originalWidth":8,"originalHeight":5}
    });
    let mut doc = document(smart.clone());
    assert!(SmartPng::open(&file(&doc), "logo").is_err());
    doc["metadata"]["colorspace"] = json!("srgb");
    let source = file(&doc);
    let proof = |bytes: &[u8]| Image::decode(&render(bytes, 0, &[], &[])?);
    let original = proof(&source)?;
    let mut edit = SmartPng::open(&source, "logo")?;
    let mut replacement = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut replacement, 8, 5);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(&[255, 0, 0, 128].repeat(40))
            .map_err(|e| e.to_string())?;
    }
    assert!(edit.replace_png(&replacement)?);
    let copy = edit.export()?;
    let changed = proof(&copy)?;
    let svg = export_svg(&copy, 0)?;
    let data = svg
        .split_once("data:image/png;base64,")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let encoded = STANDARD.decode(data).unwrap();
    let mut png = png::Decoder::new(std::io::Cursor::new(encoded))
        .read_info()
        .unwrap();
    let mut restored = vec![0; png.output_buffer_size().unwrap()];
    let image = png.next_frame(&mut restored).unwrap();
    assert_eq!(
        &restored[..image.buffer_size()],
        &[255, 0, 0, 128].repeat(40)
    );
    let pages = comic_pdf(&copy, &[0, 0], &[], &[])?;
    assert_eq!(
        String::from_utf8_lossy(&pages).matches("/SMask ").count(),
        2
    );
    assert_eq!(original.sample(2, 3), Some(&[0, 255, 0, 255][..]));
    assert_eq!(changed.sample(2, 3), Some(&[255, 127, 127, 255][..]));
    assert_eq!(original.sample(1, 2), changed.sample(1, 2));
    assert!(edit.undo());
    assert_eq!(edit.export()?, source);
    assert!(edit.redo());
    assert_eq!(edit.export()?, copy);
    for (k, v) in [
        ("sourceType", json!("linked")),
        ("cachedWidth", json!(7)),
        ("sourceWarp", json!({})),
        ("smartFilters", json!([{"type":"blur"}])),
    ] {
        let mut bad = smart.clone();
        bad[k] = v;
        assert!(proof(&file(&document(bad))).is_err());
    }
    let mut bad = smart;
    bad["embeddedData"]["data"] = json!("!".repeat(data.len()));
    assert!(proof(&file(&document(bad))).is_err());
    let mut other = document(rectangle(1, 1, "#ffffff"));
    other["metadata"]["data"] = json!(data);
    assert!(proof(&file(&other)).is_err());
    Ok(())
}

#[test]
fn sketch_reopens_in_the_drawing_editor_with_editable_pressure() -> Result<(), String> {
    let source = Drawing::new(96, 64)?.encode()?;
    let samples = [[10., 20., 0.0], [32., 20., 0.5], [80., 20., 1.]];
    let marked = sketch(&source, 0, 0x00aa33, 10., &samples)?;
    let mut hand = Drawing::decode(&source)?;
    hand.set_brush(0x00aa33, 10.)?;
    hand.begin(10., 20., 0.);
    hand.push(32., 20., 0.5);
    hand.push(80., 20., 1.);
    assert!(hand.end());
    let mut reopened = Drawing::decode(&marked)?;
    assert_eq!(reopened.pixels(), hand.pixels());
    let png = Image::decode(&render(&marked, 0, &[], &[])?)?;
    assert_eq!(png.sample(10, 23), Some(&[255, 255, 255, 255][..]));
    assert_eq!(png.sample(80, 23), Some(&[0, 170, 51, 255][..]));
    let svg = export_svg(&marked, 0)?;
    assert!(svg.contains("<path ") && !svg.contains("<image"));
    reopened.begin_erase(32., 20.);
    assert!(reopened.end());
    assert_ne!(reopened.pixels(), hand.pixels());
    assert!(reopened.undo());
    assert_eq!(reopened.pixels(), hand.pixels());
    assert!(reopened.redo());
    assert_eq!(
        Drawing::decode(&reopened.encode()?)?.pixels(),
        reopened.pixels()
    );
    assert!(sketch(&source, 1, 0, 1., &samples).is_err());
    assert!(sketch(&source, 0, 0, 1., &[[1., 1., f32::NAN]]).is_err());
    Ok(())
}

#[test]
fn pressure_inside_symbol() -> Result<(), String> {
    let source = Drawing::new(96, 64)?.encode()?;
    let marked = sketch(
        &source,
        0,
        0x00aa33,
        10.,
        &[[10., 20., 0.1], [32., 20., 0.5], [80., 20., 1.]],
    )?;
    let original = render(&marked, 0, &[], &[])?;
    let mut doc: Value = rmp_serde::from_slice(&marked[16..]).unwrap();
    let layer = doc["artboards"][0]["layers"][0].take();
    doc["symbols"] = json!([{"id":"symbol","name":"Sample","layers":[layer]}]);
    doc["artboards"][0]["layers"][0] = json!({"type":"symbol-instance","id":"direct","name":"test","visible":true,"locked":false,"opacity":1,"blendMode":"normal","symbolId":"symbol","transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0}});
    let proof = render(&file(&doc), 0, &[], &[])?;
    let mut group = doc.clone();
    let children = group["symbols"][0]["layers"].take();
    let outer = group["artboards"][0]["layers"][0].as_object_mut().unwrap();
    outer.remove("symbolId");
    outer.insert("type".into(), json!("group"));
    outer.insert("children".into(), children);
    let resolved = render(&file(&group), 0, &[], &[])?;
    assert_eq!(proof, resolved);
    assert_eq!(proof, original);
    Ok(())
}

#[test]
fn tiny_step_is_still_renderable() -> Result<(), String> {
    let source = Drawing::new(96, 64)?.encode()?;
    let marked = sketch(
        &source,
        0,
        0x00aa33,
        10.,
        &[[10., 20., 0.1], [0., 20., 0.5], [1e-18, 20., 1.]],
    )?;
    Drawing::decode(&marked)?;
    export_svg(&marked, 0)?;
    Ok(())
}

#[test]
fn fractional_tap_keeps_a_renderable_round_dot() -> Result<(), String> {
    let source = Drawing::new(96, 64)?.encode()?;
    let marked = sketch(
        &source,
        0,
        0x00aa33,
        10.,
        &[[0., 20., 0.1], [1e-12, 20., 0.1]],
    )?;
    Drawing::decode(&marked)?;
    export_svg(&marked, 0)?;
    Ok(())
}

#[test]
fn transparent_levels_operate_on_straight_color_and_preserve_alpha() -> Result<(), String> {
    let mut shape = rectangle(4, 4, "#804000");
    shape["opacity"] = json!(0.5);
    let mut doc = document(shape);
    doc["artboards"][0]["layers"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "type":"filter","id":"levels","name":"Adjust","visible":true,"opacity":1,"locked":false,
            "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
            "filterParams":{"kind":"levels","blackPoint":32,"whitePoint":112,"gamma":1}
        }));
    let alpha = Image::decode(&render_transparent(&file(&doc), 0, &[], &[])?)?;
    assert_eq!(alpha.sample(10, 2), Some(&[0, 0, 0, 0][..]));
    near(alpha.sample(2, 2).unwrap(), [255, 102, 0, 128]);
    Ok(())
}
