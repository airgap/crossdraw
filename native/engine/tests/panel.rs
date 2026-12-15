//! Comic panels added to copies of browser .crow files, as src/tools/comic-frame.ts lays them out.
#![cfg(feature = "illustration")]

use crossdraw_color::Image;
use crossdraw_engine::comic_panel;
use crossdraw_engine::illustration::{export_svg, pdf::comic_pdf, render};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    doc: Value,
    #[serde(
        rename = "rasterChunks",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    chunks: BTreeMap<String, Pixels>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pixels {
    width: u32,
    height: u32,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

fn file(doc: &Value, chunks: &[(&str, &Pixels)]) -> Vec<u8> {
    let saved = Saved {
        doc: doc.clone(),
        chunks: chunks
            .iter()
            .map(|(id, p)| (id.to_string(), (*p).clone()))
            .collect(),
    };
    let payload = rmp_serde::to_vec_named(&saved).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn open(bytes: &[u8]) -> Saved {
    assert_eq!(&bytes[..12], b"DESIGN\x03\x00\x00\x00\x00\x00");
    assert_eq!(bytes[12..16], ((bytes.len() - 16) as u32).to_le_bytes());
    rmp_serde::from_slice(&bytes[16..]).unwrap()
}

fn paint() -> Pixels {
    Pixels {
        width: 4,
        height: 3,
        data: (0..48).map(|i| 5 * i as u8).collect(),
    }
}

// A red square in the page's bottom-right corner, clear of the first panel slot.
fn ink() -> Value {
    json!({
      "type":"vector","id":"ink","name":"Ink","visible":true,"opacity":1,"locked":false,
      "transform":{"x":90,"y":70,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fill":{"type":"solid","opacity":1,"color":"#ff0000"},"stroke":null,
      "paths":[{"id":"ink-box","closed":true,"segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":8,"y":0},
        {"type":"line","x":8,"y":8},{"type":"line","x":0,"y":8},{"type":"close"}]}]
    })
}

// A 100 x 80 page at the browser's default 96 dpi, and a cover with a raster layer.
fn book() -> Value {
    json!({"id":"book","extension":7,"metadata":{"title":"Book","colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":100,"height":80,"backgroundColor":"#ffffff",
       "layers":[ink()]},
      {"id":"cover","name":"Cover","x":120,"y":0,"width":4,"height":3,"backgroundColor":"#ffffff",
       "layers":[{"type":"raster","id":"paint","name":"Paint","visible":true,"opacity":1,
         "locked":false,"transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},
         "blendMode":"normal","imageChunkId":"paint","width":4,"height":3}]}
    ]})
}

fn saved_book() -> Vec<u8> {
    file(&book(), &[("paint", &paint())])
}

// The browser writes the unknown top-level `extension` as a fixint. Store it as a uint32
// instead, which no re-encoding would keep.
fn wide_extension(bytes: &[u8]) -> Vec<u8> {
    let key = [&[0xa9][..], b"extension", &[0x07]].concat();
    let at = bytes.windows(key.len()).position(|w| w == key).unwrap();
    let mut out = bytes[..at + key.len() - 1].to_vec();
    out.extend([0xce, 0, 0, 0, 7]);
    out.extend_from_slice(&bytes[at + key.len()..]);
    let size = (out.len() - 16) as u32;
    out[12..16].copy_from_slice(&size.to_le_bytes());
    out
}

fn top(bytes: &[u8]) -> Value {
    open(bytes).doc["artboards"][0]["layers"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone()
}

fn at(x: Value, y: Value) -> Value {
    json!({"x":x,"y":y,"scaleX":1,"scaleY":1,"rotation":0})
}

#[test]
fn panel_matches_the_web_layout_and_keeps_everything_else() -> Result<(), String> {
    let before = wide_extension(&saved_book());
    let after = comic_panel(&before, 0, true)?;
    let wide = [&[0xa9][..], b"extension", &[0xce, 0, 0, 0, 7]].concat();
    assert!(after.windows(wide.len()).any(|w| w == wide));

    let old = open(&before);
    let mut new = open(&after);
    let panel = new.doc["artboards"][0]["layers"]
        .as_array_mut()
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(new.doc, old.doc);
    let tone = panel["children"][0]["patternImageId"]
        .as_str()
        .unwrap()
        .to_owned();
    let tile = new.chunks.remove(&tone).unwrap();
    assert_eq!(new.chunks, old.chunks);
    // The file grows by exactly the appended layer and chunk entry. Both container headers
    // keep their one-byte size, so nothing else was rewritten.
    let mut grown = rmp_serde::to_vec_named(&panel).unwrap();
    rmp::encode::write_str(&mut grown, &tone).unwrap();
    grown.extend(rmp_serde::to_vec_named(&tile).unwrap());
    assert_eq!(after.len(), before.len() + grown.len());

    // The browser's dotTile: black, opaque within radius 3.5 of the center, clear past 4.5.
    assert_eq!((tile.width, tile.height), (16, 16));
    let alpha = |x: usize, y: usize| tile.data[(y * 16 + x) * 4 + 3];
    assert!(tile.data.chunks(4).all(|p| p[..3] == [0, 0, 0]));
    // At (11, 7) the radius is sqrt(12.5), so alpha is 255 * 0.9645 = 245.94.
    #[rustfmt::skip]
    let expected = [
        (7, 7, 255), (8, 8, 255), (11, 7, 246), (4, 7, 246), (12, 7, 0), (0, 0, 0), (11, 11, 0),
    ];
    for (x, y, a) in expected {
        assert_eq!(alpha(x, y), a, "{x},{y}");
    }

    // Every ID is a fresh UUID; the border and mask share one path object, as in the browser.
    let mut layout = panel.clone();
    let path = layout["mask"]["paths"][0]["id"].clone();
    assert_eq!(layout["children"][1]["paths"][0]["id"], path);
    let mut fresh = HashSet::new();
    for id in [
        &layout["id"],
        &layout["mask"]["id"],
        &path,
        &layout["children"][0]["id"],
        &layout["children"][1]["id"],
        &layout["children"][2]["id"],
        &json!(tone),
    ] {
        let id = id.as_str().unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok() && fresh.insert(id.to_owned()));
    }
    for pointer in [
        "/id",
        "/mask/id",
        "/mask/paths/0/id",
        "/children/0/id",
        "/children/0/patternImageId",
        "/children/1/id",
        "/children/1/paths/0/id",
        "/children/2/id",
    ] {
        *layout.pointer_mut(pointer).unwrap() = json!("*");
    }
    // Half the page in the first slot, with a gutter of round(96 * 3 / 25.4) = 11.
    let rect = json!([{"id":"*","closed":true,"segments":[
      {"type":"move","x":5.5,"y":5.5},{"type":"line","x":44.5,"y":5.5},
      {"type":"line","x":44.5,"y":34.5},{"type":"line","x":5.5,"y":34.5},{"type":"close"}]}]);
    let common = |name: &str| {
        json!({"id":"*","name":name,"visible":true,"opacity":1,"locked":false,
          "transform":at(json!(0), json!(0)),"blendMode":"normal"})
    };
    let mut expected = common("Comic panel");
    expected["type"] = json!("group");
    expected["comicFrame"] = json!({"kind":"panel","width":50,"height":40,"gutter":11});
    expected["maskType"] = json!("vector");
    expected["mask"] = common("Panel bounds");
    expected["mask"]["type"] = json!("vector");
    expected["mask"]["paths"] = rect.clone();
    expected["mask"]["fill"] = json!({"type":"solid","opacity":1,"color":"#ffffff"});
    expected["mask"]["stroke"] = Value::Null;
    let mut screentone = common("Dot screentone");
    for (k, v) in [
        ("comicRole", json!("tone")),
        ("type", json!("fill")),
        ("fillType", json!("pattern")),
        ("patternImageId", json!("*")),
        ("patternScale", json!(1)),
        ("opacity", json!(0.55)),
    ] {
        screentone[k] = v;
    }
    let mut border = common("Border");
    border["type"] = json!("vector");
    border["comicRole"] = json!("frame");
    border["paths"] = rect;
    border["fill"] = Value::Null;
    border["stroke"] = json!({"color":"#111111","opacity":1,"width":4,"position":"center",
        "linecap":"round","linejoin":"round","miterLimit":4});
    let mut lettering = common("Lettering");
    for (k, v) in [
        ("type", json!("text")),
        ("comicRole", json!("lettering")),
        ("textMode", json!("area")),
        ("text", json!("")),
        ("color", json!("#111111")),
        ("fontSize", json!(8)),
        ("fontWeight", json!("normal")),
        ("fontStyle", json!("normal")),
        ("fontFamily", json!("sans-serif")),
        ("textAlign", json!("left")),
        ("lineHeight", json!(1.2)),
        ("letterSpacing", json!(0)),
        ("textWidth", json!(27)),
        ("textHeight", json!(17)),
        ("transform", at(json!(11.5), json!(11.5))),
    ] {
        lettering[k] = v;
    }
    expected["children"] = json!([screentone, border, lettering]);
    assert_eq!(layout, expected);
    Ok(())
}

// Rounding of partial alpha may differ by one between renderers.
fn near(sample: &[u8], expected: [u8; 4]) {
    for (got, want) in sample.iter().zip(expected) {
        assert!(got.abs_diff(want) <= 1, "{sample:?} vs {expected:?}");
    }
}

#[test]
fn a_bare_panel_exports_to_png_svg_and_pdf_without_fonts() -> Result<(), String> {
    let bytes = comic_panel(&saved_book(), 0, false)?;
    let panel = top(&bytes);
    let roles: Vec<_> = panel["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["comicRole"].clone())
        .collect();
    assert_eq!(roles, [json!("tone"), json!("frame")]);

    let white: &[u8] = &[255, 255, 255, 255];
    let proof = Image::decode(&render(&bytes, 0, &[], &[])?)?;
    // Outside the panel mask, the border, a gap between dots, a dot center and the old ink.
    assert_eq!(proof.sample(2, 2), Some(white));
    assert_eq!(proof.sample(6, 20), Some(&[17, 17, 17, 255][..]));
    assert_eq!(proof.sample(16, 16), Some(white));
    near(proof.sample(23, 23).unwrap(), [115, 115, 115, 255]);
    assert_eq!(proof.sample(94, 74), Some(&[255, 0, 0, 255][..]));

    let svg = export_svg(&bytes, 0)?;
    for part in [
        "<pattern ",
        "clip-path=\"url(#clip-",
        "<path d=\"M5.5 5.5 L44.5 5.5 L44.5 34.5 L5.5 34.5 Z\" fill=\"none\" stroke=\"#111111\" stroke-width=\"4\"",
        "fill-opacity=\"0.55\"",
    ] {
        assert!(svg.contains(part), "{part} in {svg}");
    }

    let pdf = comic_pdf(&bytes, &[0, 1], &[], &[])?;
    assert!(pdf.starts_with(b"%PDF-"));
    Ok(())
}

#[test]
fn browser_lettering_needs_fonts_and_has_no_svg_form() -> Result<(), String> {
    let bytes = comic_panel(&saved_book(), 0, true)?;
    let error = export_svg(&bytes, 0).unwrap_err();
    assert!(error.contains("Text layers are not supported"), "{error}");
    assert!(render(&bytes, 0, &[], &[]).is_err());
    assert!(comic_pdf(&bytes, &[0], &[], &[]).is_err());
    Ok(())
}

#[test]
fn later_panels_fill_the_next_quarter_and_share_the_tone() -> Result<(), String> {
    let mut bytes = saved_book();
    let mut slots = Vec::new();
    let mut tones = HashSet::new();
    for n in 0..5 {
        let next = comic_panel(&bytes, 0, n % 2 == 0)?;
        let panel = top(&next);
        if n > 0 {
            // Only the layer is appended: the chunk table is untouched.
            let layer = rmp_serde::to_vec_named(&panel).unwrap();
            assert_eq!(next.len(), bytes.len() + layer.len());
        }
        slots.push((
            panel["transform"]["x"].clone(),
            panel["transform"]["y"].clone(),
        ));
        tones.insert(panel["children"][0]["patternImageId"].clone());
        bytes = next;
    }
    let slot = |x: u32, y: u32| (json!(x), json!(y));
    assert_eq!(
        slots,
        [
            slot(0, 0),
            slot(50, 0),
            slot(0, 40),
            slot(50, 40),
            slot(0, 0)
        ]
    );
    assert_eq!(tones.len(), 1);
    assert_eq!(open(&bytes).chunks.len(), 2);
    Ok(())
}

#[test]
fn the_first_chunk_adds_the_table_and_small_boards_keep_the_web_minimums() -> Result<(), String> {
    let doc = json!({"id":"strip","metadata":{"colorspace":"srgb","dpi":300},"artboards":[
      {"id":"only","name":"Only","x":0,"y":0,"width":20,"height":180,"backgroundColor":"#ffffff",
       "layers":[]}]});
    let before = file(&doc, &[]);
    let after = comic_panel(&before, 0, true)?;
    let saved = open(&after);
    assert_eq!(saved.chunks.len(), 1);
    let panel = &saved.doc["artboards"][0]["layers"][0];
    // Width rises to 32; the 3 mm gutter of round(35.43) stops 16 short of that width.
    assert_eq!(
        panel["comicFrame"],
        json!({"kind":"panel","width":32,"height":90,"gutter":16})
    );
    let text = &panel["children"][2];
    assert_eq!(text["transform"], at(json!(14), json!(14)));
    assert_eq!(
        (&text["textWidth"], &text["textHeight"], &text["fontSize"]),
        (&json!(4), &json!(62), &json!(11.25))
    );
    let mut rest = saved.doc.clone();
    rest["artboards"][0]["layers"] = json!([]);
    assert_eq!(rest, doc);
    Ok(())
}

#[test]
fn malformed_projects_and_unsuitable_boards_are_refused() {
    let bytes = saved_book();
    assert!(comic_panel(&bytes, 2, true).is_err());
    for end in [0, 15, 16, bytes.len() - 1] {
        assert!(comic_panel(&bytes[..end], 0, true).is_err());
    }
    let mut old = bytes.clone();
    old[6] = 2;
    assert!(comic_panel(&old, 0, true).is_err());

    let refused = |change: fn(&mut Value), message: &str| {
        let mut doc = book();
        change(&mut doc);
        let error = comic_panel(&file(&doc, &[("paint", &paint())]), 0, true).unwrap_err();
        assert!(error.contains(message), "{error} should mention {message}");
    };
    refused(
        |d| d["artboards"][0]["animation"] = json!({"frames":[]}),
        "static artboard",
    );
    refused(|d| d["artboards"][1]["id"] = json!("page"), "unique ID");
    refused(|d| d["metadata"]["dpi"] = json!("high"), "resolution");
    refused(|d| d["metadata"]["dpi"] = json!(0), "resolution");
    refused(
        |d| {
            let tone = json!({"type":"fill","id":"old-tone","name":"Tone","comicRole":"tone",
              "fillType":"pattern","patternImageId":"gone"});
            let group = json!({"type":"group","id":"old","name":"Old",
              "comicFrame":{"kind":"panel","width":40,"height":40,"gutter":0},"children":[tone]});
            d["artboards"][0]["layers"]
                .as_array_mut()
                .unwrap()
                .push(group);
        },
        "Missing pattern raster",
    );
}

#[test]
fn panel_copy_keeps_pending_edits_and_the_original_history() -> Result<(), String> {
    use crossdraw_engine::{list_text_layers, Blend, LayerVisibility};
    let original = include_bytes!("../../fixtures/masks.crow");
    let mut editor = LayerVisibility::open(original)?;
    let target = &editor.layers()[1];
    editor.set_blend_mode(&target.board_id, &target.path, Blend::Screen)?;
    editor.set_opacity(&target.board_id, &target.path, 0.375)?;
    assert!(editor.undo());
    let before = editor.save()?;
    assert!(editor.panel_copy("missing").is_err());
    let copy = editor.panel_copy("page")?;
    assert_eq!(list_text_layers(&copy)?.len(), 1);
    let mut document = open(&copy).doc;
    let panel = document["artboards"][1]["layers"]
        .as_array_mut()
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(panel["comicFrame"]["kind"], "panel");
    assert_eq!(document, open(&before).doc);
    assert_eq!(editor.save()?, before);
    assert!(editor.redo());
    assert_eq!(editor.opacity(&target.board_id, &target.path)?, Some(0.375));
    assert!(editor.undo() && editor.undo());
    assert_eq!(editor.save()?, original);
    Ok(())
}
