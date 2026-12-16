// Cargo.toml lists no required features for this target, so it builds empty without them.
#![cfg(feature = "illustration")]

use crossdraw_engine::illustration::pdf::comic_pdf;
use flate2::read::ZlibDecoder;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Serialize)]
struct SheetProject<'a> {
    #[serde(flatten)]
    doc: &'a Value,
    #[serde(rename = "rasterChunks", skip_serializing_if = "BTreeMap::is_empty")]
    chunks: BTreeMap<&'a str, SheetPixels>,
}

#[derive(Clone, Serialize)]
struct SheetPixels {
    width: u32,
    height: u32,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

fn crow_file(doc: &Value, chunks: &[(&str, &SheetPixels)]) -> Vec<u8> {
    let chunks = chunks.iter().map(|(id, p)| (*id, (*p).clone())).collect();
    let payload = rmp_serde::to_vec_named(&SheetProject { doc, chunks }).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn vector_box(width: u32, height: u32, color: &str) -> Value {
    json!({
      "type":"vector","id":"ink","name":"Ink","visible":true,"opacity":1,"locked":false,
      "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fill":{"type":"solid","opacity":1,"color":color},"stroke":null,
      "paths":[{"id":"box","closed":true,"segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":width,"y":0},
        {"type":"line","x":width,"y":height},{"type":"line","x":0,"y":height},{"type":"close"}]}]
    })
}

fn two_boards(layer: Value) -> Value {
    json!({"id":"book","metadata":{"colorspace":"p3"},"artboards":[
    {"id":"first","name":"Opening","x":-30,"y":10,"width":16,"height":10,"backgroundColor":"#ffffff","layers":[layer]},
    {"id":"second","name":"Ending","x":21,"y":10,"width":16,"height":10,"backgroundColor":"#ffd211","layers":[]}
    ]})
}

fn raster_layer(id: &str, chunk: &str, x: f64, y: f64, width: u32, height: u32) -> Value {
    json!({
      "type":"raster","id":id,"name":"Paint","visible":true,"opacity":1,"locked":false,
      "transform":{"x":x,"y":y,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "imageChunkId":chunk,"width":width,"height":height
    })
}

fn tone_layer(chunk: &str, scale: f64) -> Value {
    json!({
      "type":"fill","id":"tone","name":"Tone","visible":true,"opacity":1,"locked":false,
      "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fillType":"pattern","patternImageId":chunk,"patternScale":scale
    })
}

// Straight RGBA where pixel (i, j) is [40i, 60j, 200, 255], except a fully transparent
// colored pixel at (0, 0) and a half-transparent blue one at (1, 0).
fn gradient() -> SheetPixels {
    let mut data = Vec::new();
    for j in 0..3u8 {
        for i in 0..4u8 {
            data.extend([40 * i, 60 * j, 200, 255]);
        }
    }
    data[..8].copy_from_slice(&[99, 99, 99, 0, 0, 0, 255, 128]);
    SheetPixels {
        width: 4,
        height: 3,
        data,
    }
}

// Big-endian 16-bit words, as in the proof tests.
fn words(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&v| (v as u16).to_be_bytes())
        .collect()
}

// A minimal TrueType face: a 1000-unit em, ascender 800, descender -200 and a 1000-unit
// advance for every glyph. "H" is a block from the baseline to the ascender; space is empty.
fn block_font() -> Vec<u8> {
    #[rustfmt::skip]
    let tables: [(&[u8; 4], Vec<u8>); 7] = [
        (b"cmap", words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 40, 0, 0, 0, 2,
            0, 0x20, 0, 0x20, 0, 1, 0, 0x48, 0, 0x48, 0, 2])),
        (b"glyf", words(&[1, 0, 0, 1000, 800, 3, 0, 0x0101, 0x0101,
            0, 1000, 0, -1000, 0, 0, 800, 0])),
        (b"head", words(&[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 1000, 800, 0, 8, 2, 1, 0])),
        (b"hhea", words(&[1, 0, 800, -200, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, 3])),
        (b"hmtx", words(&[1000, 0, 1000, 0, 1000, 0])),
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
fn words_layer(text: &str) -> Value {
    json!({
      "type":"text","id":"words","name":"Words","visible":true,"opacity":1,"locked":false,
      "transform":{"x":2,"y":3,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "text":text,"fontFamily":"sans-serif","fontSize":10,"fontWeight":"normal",
      "fontStyle":"normal","textAlign":"left","lineHeight":1,"letterSpacing":0,"color":"#000000"
    })
}

fn lettered(layer: &Value) -> Result<Vec<u8>, String> {
    let page = json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":40,"height":40,
       "backgroundColor":"#ffffff","layers":[layer]}
    ]});
    let font = block_font();
    comic_pdf(&crow_file(&page, &[]), &[0], &font, &font)
}

/// A parsed indirect object: its dictionary text and, for streams, the inflated data.
struct PdfObject {
    dict: String,
    data: Vec<u8>,
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn number_at(bytes: &[u8]) -> usize {
    let end = bytes.iter().position(|b| !b.is_ascii_digit()).unwrap();
    std::str::from_utf8(&bytes[..end]).unwrap().parse().unwrap()
}

/// Checks the header, trailer and every cross-reference offset, then returns object `n` at
/// index `n - 1`.
fn parse(pdf: &[u8]) -> Vec<PdfObject> {
    assert!(pdf.starts_with(b"%PDF-1.7\n"));
    assert!(pdf.ends_with(b"%%EOF\n"));
    let marker = pdf
        .windows(10)
        .rposition(|w| w == b"startxref\n")
        .expect("startxref");
    let xref = number_at(&pdf[marker + 10..]);
    let table = &pdf[xref..];
    assert!(table.starts_with(b"xref\n0 "));
    let count = number_at(&table[7..]);
    let entries = &table[7 + count.to_string().len() + 1..];
    assert!(entries.starts_with(b"0000000000 65535 f \n"));
    let trailer = format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n");
    assert!(entries[20 * count..].starts_with(trailer.as_bytes()));
    let mut objects = Vec::new();
    for id in 1..count {
        let entry = &entries[20 * id..20 * id + 20];
        assert_eq!(&entry[10..], b" 00000 n \n");
        let head = format!("{id} 0 obj\n");
        let body = &pdf[number_at(entry)..];
        assert!(body.starts_with(head.as_bytes()), "object {id}");
        let body = &body[head.len()..];
        let end = find(body, b"\nendobj\n").expect("endobj");
        let object = match find(body, b">>\nstream\n").filter(|&s| s < end) {
            None => PdfObject {
                dict: String::from_utf8(body[..end].to_vec()).unwrap(),
                data: Vec::new(),
            },
            Some(s) => {
                let dict = String::from_utf8(body[..s + 2].to_vec()).unwrap();
                assert!(dict.contains("/Filter /FlateDecode /Length "), "{dict}");
                let at = dict.find("/Length ").unwrap() + 8;
                let len = number_at(&dict.as_bytes()[at..]);
                let raw = &body[s + 10..s + 10 + len];
                assert!(body[s + 10 + len..].starts_with(b"\nendstream\nendobj\n"));
                let mut data = Vec::new();
                ZlibDecoder::new(raw).read_to_end(&mut data).unwrap();
                PdfObject { dict, data }
            }
        };
        objects.push(object);
    }
    objects
}

fn text(object: &PdfObject) -> String {
    String::from_utf8(object.data.clone()).unwrap()
}

fn pages(objects: &[PdfObject]) -> Vec<&PdfObject> {
    objects
        .iter()
        .filter(|o| o.dict.starts_with("<< /Type /Page "))
        .collect()
}

fn contents(objects: &[PdfObject], page: &PdfObject) -> String {
    let at = page.dict.find("/Contents ").unwrap() + 10;
    text(&objects[number_at(&page.dict.as_bytes()[at..]) - 1])
}

/// Object numbers named by `prefix` (such as "/X") right before `operator` in `content`.
fn operands(content: &str, prefix: &str, operator: &str) -> Vec<usize> {
    let tokens: Vec<&str> = content.split_whitespace().collect();
    tokens
        .windows(2)
        .filter(|w| w[1] == operator && w[0].starts_with(prefix))
        .map(|w| w[0][prefix.len()..].parse().unwrap())
        .collect()
}

fn alphas(objects: &[PdfObject], content: &str) -> Vec<String> {
    operands(content, "/G", "gs")
        .into_iter()
        .map(|id| objects[id - 1].dict.clone())
        .collect()
}

#[test]
fn every_chosen_board_becomes_a_page_with_its_own_geometry() -> Result<(), String> {
    let mut doc = two_boards(vector_box(6, 5, "#7281c4"));
    doc["artboards"][1]["width"] = json!(30);
    doc["artboards"][1]["height"] = json!(20);
    let bytes = crow_file(&doc, &[]);
    let pdf = comic_pdf(&bytes, &[0, 1], &[], &[])?;
    assert_eq!(pdf, comic_pdf(&bytes, &[0, 1], &[], &[])?, "deterministic");
    let objects = parse(&pdf);
    assert_eq!(objects[0].dict, "<< /Type /Catalog /Pages 2 0 R >>");
    assert!(objects[1].dict.contains("/Count 2"), "{}", objects[1].dict);
    let list = pages(&objects);
    assert_eq!(list.len(), 2);
    assert!(list[0].dict.contains("/MediaBox [0 0 16 10]"));
    assert!(list[1].dict.contains("/MediaBox [0 0 30 20]"));
    let first = contents(&objects, list[0]);
    assert!(
        first.starts_with("q 1 0 0 -1 0 10 cm\n/CS0 cs 1 1 1 sc\n0 0 16 10 re f\n"),
        "{first}"
    );
    assert!(
        first.contains("/CS0 cs 0.447059 0.505882 0.768627 sc\n0 0 m\n6 0 l\n6 5 l\n0 5 l\nh\nf\n"),
        "{first}"
    );
    assert!(first.ends_with("Q\n"));
    let second = contents(&objects, list[1]);
    assert!(
        second.contains("/CS0 cs 1 0.823529 0.066667 sc\n0 0 30 20 re f\n"),
        "{second}"
    );
    // Pure vector pages: no images, fonts or lossy filters anywhere.
    for o in &objects {
        for word in ["/Image", "/Font", "/DCTDecode", "/JPXDecode"] {
            assert!(!o.dict.contains(word), "{}", o.dict);
        }
    }
    // Nominal colors are tagged with the document's Display P3 profile.
    let space = objects
        .iter()
        .position(|o| o.dict.starts_with("[/ICCBased "))
        .unwrap();
    assert!(list[0].dict.contains(&format!("/CS0 {} 0 R", space + 1)));
    let icc = objects.iter().find(|o| o.dict.contains("/N 3")).unwrap();
    assert_eq!(&icc.data[36..40], b"acsp");
    // Pages follow the requested order, and a board may repeat.
    let reordered = parse(&comic_pdf(&bytes, &[1, 0, 1], &[], &[])?);
    let list = pages(&reordered);
    assert_eq!(list.len(), 3);
    assert!(list[0].dict.contains("/MediaBox [0 0 30 20]"));
    assert!(list[1].dict.contains("/MediaBox [0 0 16 10]"));
    Ok(())
}

fn masked_panel() -> Value {
    let mut mask = vector_box(5, 3, "#ffffff");
    mask["id"] = json!("clip");
    mask["paths"][0]["id"] = json!("mask");
    let mut green = vector_box(5, 5, "#00ff00");
    green["transform"]["x"] = json!(2);
    green["id"] = json!("second-shape");
    green["paths"][0]["id"] = json!("second-box");
    json!({
      "type":"group","id":"panel","visible":true,"locked":false,"opacity":0.5,
      "blendMode":"normal","maskType":"vector","mask":mask,
      "comicFrame":{"kind":"panel","width":8,"height":6,"gutter":0},
      "transform":{"x":3,"y":2,"scaleX":1,"scaleY":1,"rotation":0},
      "children":[vector_box(8,6,"#ff0000"),green]
    })
}

#[test]
fn panel_masks_clip_an_isolated_group_drawn_once_with_its_opacity() -> Result<(), String> {
    let objects = parse(&comic_pdf(
        &crow_file(&two_boards(masked_panel()), &[]),
        &[0],
        &[],
        &[],
    )?);
    let page = contents(&objects, pages(&objects)[0]);
    // The comic frame's mask sits inside the frame's own transform.
    assert!(
        page.contains("q\n3 2 m\n8 2 l\n8 5 l\n3 5 l\nh\nW n\n/G"),
        "{page}"
    );
    let drawn = operands(&page, "/X", "Do");
    assert_eq!(drawn.len(), 1, "{page}");
    assert_eq!(
        alphas(&objects, &page),
        ["<< /Type /ExtGState /CA 0.5 /ca 0.5 >>"]
    );
    let form = &objects[drawn[0] - 1];
    assert!(
        form.dict.contains(
            "/Subtype /Form /BBox [0 0 16 10] /Group << /Type /Group /S /Transparency /I true /K false"
        ),
        "{}",
        form.dict
    );
    let inner = text(form);
    let red = inner
        .find("3 2 m\n11 2 l\n11 8 l\n3 8 l\nh\nf\n")
        .expect(&inner);
    let green = inner
        .find("5 2 m\n10 2 l\n10 7 l\n5 7 l\nh\nf\n")
        .expect(&inner);
    assert!(red < green);
    assert!(inner.contains("/CS0 cs 1 0 0 sc\n") && inner.contains("/CS0 cs 0 1 0 sc\n"));
    // Children paint at full strength inside the group.
    for state in alphas(&objects, &inner) {
        assert_eq!(state, "<< /Type /ExtGState /CA 1 /ca 1 >>");
    }

    // An empty mask path hides the panel instead of leaving it unclipped.
    let mut hidden = masked_panel();
    hidden["mask"]["paths"] =
        json!([{"id":"dot","closed":false,"segments":[{"type":"move","x":1,"y":1}]}]);
    let objects = parse(&comic_pdf(
        &crow_file(&two_boards(hidden), &[]),
        &[0],
        &[],
        &[],
    )?);
    let page = contents(&objects, pages(&objects)[0]);
    assert!(operands(&page, "/X", "Do").is_empty(), "{page}");
    assert!(!objects
        .iter()
        .any(|o| o.dict.contains("/S /Transparency /I true")));

    // Decorations and feathering the proof cannot express refuse the export.
    let mut decorated = masked_panel();
    decorated["comicFrame"]["border"] = json!("#ff0000");
    assert!(comic_pdf(&crow_file(&two_boards(decorated), &[]), &[0], &[], &[]).is_err());
    let mut feathered = masked_panel();
    feathered["mask"]["feather"] = json!(5);
    assert!(comic_pdf(&crow_file(&two_boards(feathered), &[]), &[0], &[], &[]).is_err());
    Ok(())
}

#[test]
fn strokes_keep_width_caps_joins_and_combined_opacity() -> Result<(), String> {
    let mut line = vector_box(6, 5, "#000000");
    line["fill"] = Value::Null;
    line["opacity"] = json!(0.5);
    line["stroke"] = json!({"color":"#ff0000","opacity":0.5,"width":3,"position":"center",
        "linecap":"round","linejoin":"bevel","miterLimit":4});
    let objects = parse(&comic_pdf(
        &crow_file(&two_boards(line.clone()), &[]),
        &[0],
        &[],
        &[],
    )?);
    let page = contents(&objects, pages(&objects)[0]);
    assert!(
        page.contains("/CS0 CS 1 0 0 SC\n3 w 1 J 2 j 10 M\n0 0 m\n6 0 l\n6 5 l\n0 5 l\nh\nS\n"),
        "{page}"
    );
    assert_eq!(
        alphas(&objects, &page),
        ["<< /Type /ExtGState /CA 0.25 /ca 0.25 >>"]
    );
    assert!(!page.contains("\nf\n"), "{page}");
    for (field, value) in [
        ("dasharray", json!([2, 2])),
        ("widthProfile", json!([[0, 1], [1, 0.5]])),
        ("position", json!("inside")),
        ("linecap", json!("hairline")),
    ] {
        let mut styled = line.clone();
        styled["stroke"][field] = value;
        let bytes = crow_file(&two_boards(styled), &[]);
        assert!(comic_pdf(&bytes, &[0], &[], &[]).is_err(), "{field}");
    }
    Ok(())
}

#[test]
fn lettering_is_written_as_shared_glyph_outlines() -> Result<(), String> {
    let mut faded = words_layer("H H");
    faded["opacity"] = json!(0.5);
    let objects = parse(&lettered(&faded)?);
    let page = contents(&objects, pages(&objects)[0]);
    assert!(page.contains("/CS0 cs 0 0 0 sc\n"), "{page}");
    // 10px over a 1000-unit em, baseline 8px below the line top at y = 3.
    assert!(page.contains("q 0.01 0 0 -0.01 2 11 cm /X"), "{page}");
    assert!(page.contains("q 0.01 0 0 -0.01 22 11 cm /X"), "{page}");
    let glyphs = operands(&page, "/X", "Do");
    assert_eq!(glyphs.len(), 2, "the space has no outline");
    assert_eq!(glyphs[0], glyphs[1], "one form per distinct glyph");
    let glyph = &objects[glyphs[0] - 1];
    assert!(glyph.dict.contains("/Subtype /Form") && !glyph.dict.contains("/Group"));
    assert_eq!(
        text(glyph),
        "0 0 m\n1000 0 l\n1000 800 l\n0 800 l\n0 0 l\nh\nf\n"
    );
    assert_eq!(
        alphas(&objects, &page),
        ["<< /Type /ExtGState /CA 0.5 /ca 0.5 >>"]
    );
    for o in &objects {
        assert!(
            !o.dict.contains("/Font") && !o.dict.contains("/Image"),
            "{}",
            o.dict
        );
    }

    // Area text keeps its box as a clip and drops lines below it, like the proof.
    let mut area = words_layer("H H H\nH H");
    area["textMode"] = json!("area");
    area["textWidth"] = json!(35);
    area["textHeight"] = json!(20);
    let objects = parse(&lettered(&area)?);
    let page = contents(&objects, pages(&objects)[0]);
    assert!(page.contains("q\n2 3 35 20 re W n\n"), "{page}");
    assert!(
        page.contains("-0.01 22 11 cm") && page.contains("-0.01 2 21 cm"),
        "{page}"
    );
    assert!(!page.contains(" 31 cm"), "{page}");

    // Text the shared layout cannot place refuses the export.
    let mut italic = words_layer("H");
    italic["fontStyle"] = json!("italic");
    let mut on_path = words_layer("H");
    on_path["pathReference"] = json!("guide");
    for layer in [italic, on_path, words_layer("H\r\nH")] {
        assert!(lettered(&layer).is_err(), "{layer}");
    }
    let page = json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":40,"height":40,
       "backgroundColor":"#ffffff","layers":[words_layer("H")]}
    ]});
    assert!(comic_pdf(&crow_file(&page, &[]), &[0], &[], &[]).is_err());
    Ok(())
}

#[test]
fn translucent_screentone_applies_opacity_only_to_the_finished_pattern() -> Result<(), String> {
    let mut tone = tone_layer("tile", 1.);
    tone["opacity"] = json!(0.55);
    let (objects, page) = clip_page(vec![tone], &[("tile", &gradient())])?;
    assert_eq!(
        alphas(&objects, &page),
        ["<< /Type /ExtGState /CA 0.55 /ca 0.55 >>"]
    );
    let form = only_form(&objects, &page);
    assert!(form.dict.contains(ISOLATED));
    let inner = text(form);
    assert_eq!(alphas(&objects, &inner), [OPAQUE]);
    let tile = operands(&inner, "/P", "scn");
    assert_eq!(tile.len(), 1);
    assert!(objects[tile[0] - 1].dict.contains("/Matrix [1 0 0 1 0 0]"));
    Ok(())
}

#[test]
fn raster_adjustments_do_not_recolor_other_uses_of_the_chunk() -> Result<(), String> {
    let tile = gradient();
    let mut inverted = raster_layer("negative", "tile", 0., 0., 4, 3);
    inverted["effects"] = json!([{
        "type":"color-adjust", "id":"1b4e28ba-2fa1-11d2-883f-0016d3cca427",
        "params":{"kind":"color-adjust","adjustType":"invert"},
        "enabled":true, "opacity":1
    }]);
    let mut doc = two_boards(inverted);
    let layers = doc["artboards"][0]["layers"].as_array_mut().unwrap();
    layers.push(raster_layer("original", "tile", 4., 0., 4, 3));
    let encode = |doc: &Value| crow_file(doc, &[("tile", &tile)]);
    let objects = parse(&comic_pdf(&encode(&doc), &[0], &[], &[])?);
    let drawn = operands(&contents(&objects, pages(&objects)[0]), "/X", "Do");
    assert_eq!(drawn.len(), 2);
    assert_ne!(drawn[0], drawn[1]);
    for (i, id) in drawn.iter().enumerate() {
        let image = &objects[*id - 1];
        let at = image.dict.find("/SMask ").unwrap() + 7;
        let alpha = &objects[number_at(&image.dict.as_bytes()[at..]) - 1].data;
        assert_eq!(alpha.len() * 3, image.data.len());
        assert_eq!(alpha.len() * 4, tile.data.len());
        for (j, rgba) in tile.data.chunks_exact(4).enumerate() {
            assert_eq!(alpha[j], rgba[3]);
            let rgb = &image.data[3 * j..3 * j + 3];
            if i == 1 {
                assert_eq!(rgb, &rgba[..3]);
            } else if rgba[3] == 0 {
                assert_eq!(rgb, &[0; 3]);
            } else {
                assert_eq!(rgb, &[255 - rgba[0], 255 - rgba[1], 255 - rgba[2]]);
            }
        }
    }
    doc["artboards"][0]["layers"][0]["effects"][0]["type"] = json!("blur");
    assert!(comic_pdf(&encode(&doc), &[0], &[], &[]).is_err());
    Ok(())
}

#[test]
fn rasters_and_pattern_fills_embed_their_chunks_losslessly() -> Result<(), String> {
    let tile = gradient();
    let mut faded = raster_layer("paint", "tile", 2., 1., 4, 3);
    faded["opacity"] = json!(0.5);
    let panel = json!({
      "type":"group","id":"panel","visible":true,"locked":false,"opacity":1,
      "blendMode":"normal","transform":{"x":3,"y":2,"scaleX":1,"scaleY":1,"rotation":0},
      "children":[tone_layer("tile", 2.)]
    });
    let mut doc = two_boards(tone_layer("tile", 2.));
    let layers = doc["artboards"][0]["layers"].as_array_mut().unwrap();
    layers.push(faded);
    layers.push(panel);
    let objects = parse(&comic_pdf(
        &crow_file(&doc, &[("tile", &tile)]),
        &[0],
        &[],
        &[],
    )?);
    let page = contents(&objects, pages(&objects)[0]);

    // The raster layer is the chunk itself, placed with its top-left at (2, 1).
    assert!(page.contains("4 0 0 -3 2 4 cm\n/X"), "{page}");
    let drawn = operands(&page, "/X", "Do");
    assert_eq!(drawn.len(), 2, "raster and group");
    let image = &objects[drawn[0] - 1];
    assert!(
        image
            .dict
            .contains("/Subtype /Image /Width 4 /Height 3 /ColorSpace "),
        "{}",
        image.dict
    );
    assert!(image
        .dict
        .contains("/BitsPerComponent 8 /Interpolate false"));
    let rgb: Vec<u8> = tile
        .data
        .chunks_exact(4)
        .flat_map(|p| p[..3].to_vec())
        .collect();
    assert_eq!(image.data, rgb);
    let at = image.dict.find("/SMask ").unwrap() + 7;
    let soft = &objects[number_at(&image.dict.as_bytes()[at..]) - 1];
    assert!(soft.dict.contains("/ColorSpace /DeviceGray"));
    let alpha: Vec<u8> = tile.data.chunks_exact(4).map(|p| p[3]).collect();
    assert_eq!(soft.data, alpha);

    // The page-level pattern repeats the flip, since a pattern maps to its stream's default space.
    assert!(page.contains("scn\n0 0 16 10 re f\n"), "{page}");
    let pattern = &objects[operands(&page, "/P", "scn")[0] - 1];
    assert!(
        pattern.dict.contains(
            "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 4 3] /XStep 4 /YStep 3 \
             /Matrix [2 0 0 -2 0 10]"
        ),
        "{}",
        pattern.dict
    );
    assert!(text(pattern).starts_with("q 4 0 0 -3 0 3 cm /X"));
    let smooth = &objects[operands(&text(pattern), "/X", "Do")[0] - 1];
    assert!(smooth.dict.contains("/Interpolate true"));
    assert_eq!(smooth.data, rgb);

    // Inside a group the pattern starts at the group origin, under the page's flip.
    let group = text(&objects[drawn[1] - 1]);
    assert!(group.contains("scn\n3 2 16 10 re f\n"), "{group}");
    let pattern = &objects[operands(&group, "/P", "scn")[0] - 1];
    assert!(
        pattern.dict.contains("/Matrix [2 0 0 2 3 2]"),
        "{}",
        pattern.dict
    );

    doc["metadata"]["dpi"] = json!(144);
    let printed = parse(&crossdraw_engine::illustration::pdf::print_pdf(
        &crow_file(&doc, &[("tile", &tile)]),
        &[0],
        &[],
        &[],
    )?);
    let top = contents(&printed, pages(&printed)[0]);
    let outer = &printed[operands(&top, "/P", "scn")[0] - 1];
    assert!(
        outer.dict.contains("/Matrix [1 0 0 -1 0 5]"),
        "{}",
        outer.dict
    );
    let group = text(&printed[operands(&top, "/X", "Do")[1] - 1]);
    let inner = &printed[operands(&group, "/P", "scn")[0] - 1];
    assert!(
        inner.dict.contains("/Matrix [2 0 0 2 3 2]"),
        "{}",
        inner.dict
    );

    // Lossless only: no lossy image filters anywhere.
    for o in &objects {
        assert!(!o.dict.contains("/DCTDecode") && !o.dict.contains("/JPXDecode"));
    }
    Ok(())
}

// Sets a JSON pointer target, adding the last object key when it is missing.
fn set(doc: &mut Value, path: &str, value: Value) {
    let mut at = doc;
    for key in path.trim_start_matches('/').split('/') {
        at = match key.parse::<usize>() {
            Ok(i) => &mut at[i],
            Err(_) => &mut at[key],
        };
    }
    *at = value;
}

#[test]
fn unsupported_content_refuses_the_whole_export() {
    let tile = gradient();
    let doc = two_boards(vector_box(6, 5, "#7281c4"));
    let bytes = crow_file(&doc, &[]);
    assert!(comic_pdf(&bytes, &[0, 1], &[], &[]).is_ok());
    let choices: [&[usize]; 3] = [&[], &[2], &[0, 7]];
    for boards in choices {
        assert!(comic_pdf(&bytes, boards, &[], &[]).is_err(), "{boards:?}");
    }
    for end in [0, 6, 15, bytes.len() - 1] {
        assert!(comic_pdf(&bytes[..end], &[0], &[], &[]).is_err());
    }
    for (path, invalid) in [
        ("/artboards/0/width", json!(9000)),
        ("/artboards/0/height", json!(0)),
        ("/artboards/0/layers/0/transform/rotation", json!(30)),
        ("/artboards/0/layers/0/transform/scaleX", json!(2)),
        ("/artboards/0/layers/0/blendMode", json!("overlay")),
        ("/artboards/0/layers/0/effects", json!([{"type":"shadow"}])),
        // A lone `true` is an orphan run the proof skips; only non-boolean flags refuse.
        ("/artboards/0/layers/0/clipToBelow", json!("yes")),
        ("/artboards/0/layers/0/maskType", json!("alpha")),
        ("/artboards/0/layers/0/paths/0/fillRule", json!("winding")),
        (
            "/artboards/0/layers/0/paths/0/segments/0/type",
            json!("arc"),
        ),
        ("/artboards/0/layers/0/paths/0/closed", json!(false)),
        ("/artboards/0/layers/0/fill/type", json!("gradient")),
        ("/artboards/0/layers/0/type", json!("adjustment")),
        ("/artboards/0/backgroundColor", json!("red")),
        ("/metadata/colorspace", json!("cmyk")),
    ] {
        let mut copy = doc.clone();
        set(&mut copy, path, invalid);
        assert!(
            comic_pdf(&crow_file(&copy, &[]), &[0], &[], &[]).is_err(),
            "{path}"
        );
    }
    let mut embedded = doc.clone();
    embedded["metadata"]["iccProfile"] = json!({"name":"custom"});
    assert!(comic_pdf(&crow_file(&embedded, &[]), &[0], &[], &[]).is_err());
    let mut animated = doc.clone();
    animated["artboards"][0]["animation"] = json!({"frames":[]});
    assert!(comic_pdf(&crow_file(&animated, &[]), &[0], &[], &[]).is_err());

    // One unsupported board refuses every page: no partial document.
    let mut mixed = doc.clone();
    mixed["artboards"][1]["layers"] = json!([raster_layer("paint", "tile", 2.5, 1., 4, 3)]);
    let bytes = crow_file(&mixed, &[("tile", &tile)]);
    assert!(comic_pdf(&bytes, &[0], &[], &[]).is_ok());
    let error = comic_pdf(&bytes, &[0, 1], &[], &[]).unwrap_err();
    assert!(error.contains("whole pixels"), "{error}");

    for (field, value) in [
        ("width", json!(5)),
        ("imageChunkId", json!("missing")),
        ("cropRegion", json!({"x":0,"y":0,"width":2,"height":2})),
    ] {
        let mut layer = raster_layer("paint", "tile", 2., 1., 4, 3);
        layer[field] = value;
        let bytes = crow_file(&two_boards(layer), &[("tile", &tile)]);
        assert!(comic_pdf(&bytes, &[0], &[], &[]).is_err(), "{field}");
    }
    for (field, value) in [
        ("patternRotation", json!(45)),
        ("patternScale", json!(0)),
        ("patternImageId", json!("missing")),
        ("fillType", json!("solid")),
    ] {
        let mut layer = tone_layer("tile", 1.);
        layer[field] = value;
        let bytes = crow_file(&two_boards(layer), &[("tile", &tile)]);
        assert!(comic_pdf(&bytes, &[0], &[], &[]).is_err(), "{field}");
    }
    // A malformed chunk refuses the file even when no layer uses it.
    let mut short = tile.clone();
    short.data.truncate(44);
    let bytes = crow_file(&doc, &[("unused", &short)]);
    assert!(comic_pdf(&bytes, &[0], &[], &[]).is_err());

    // Hidden layers are skipped before their compositing is checked, as in the proof.
    let mut hidden = vector_box(6, 5, "#7281c4");
    hidden["visible"] = json!(false);
    hidden["blendMode"] = json!("multiply");
    let objects = parse(&comic_pdf(&crow_file(&two_boards(hidden), &[]), &[0], &[], &[]).unwrap());
    let page = contents(&objects, pages(&objects)[0]);
    assert!(!page.contains(" m\n"), "{page}");
}

// Clipping runs (`clipToBelow`), on the same 16 x 10 page and layers as the proof's own
// clipping tests in tests/clipping.rs.

fn clip_pdf(layers: Vec<Value>, chunks: &[(&str, &SheetPixels)]) -> Result<Vec<u8>, String> {
    let doc = json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":16,"height":10,
       "backgroundColor":"#ffffff","layers":layers}
    ]});
    comic_pdf(&crow_file(&doc, chunks), &[0], &[], &[])
}

/// The parsed objects and the page's content stream.
fn clip_page(
    layers: Vec<Value>,
    chunks: &[(&str, &SheetPixels)],
) -> Result<(Vec<PdfObject>, String), String> {
    let objects = parse(&clip_pdf(layers, chunks)?);
    let page = contents(&objects, pages(&objects)[0]);
    Ok((objects, page))
}

fn rect(id: &str, (x, y): (i32, i32), (w, h): (u32, u32), color: &str) -> Value {
    let mut layer = vector_box(w, h, color);
    layer["id"] = json!(id);
    layer["paths"][0]["id"] = json!(format!("{id}-path"));
    layer["transform"]["x"] = json!(x);
    layer["transform"]["y"] = json!(y);
    layer
}

fn group(id: &str, (x, y): (i32, i32), children: Vec<Value>) -> Value {
    json!({
      "type":"group","id":id,"name":id,"visible":true,"opacity":1,"locked":false,
      "transform":{"x":x,"y":y,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "children":children
    })
}

fn clipped(mut layer: Value) -> Value {
    layer["clipToBelow"] = json!(true);
    layer
}

fn masked(mut layer: Value, at: (i32, i32), size: (u32, u32)) -> Value {
    layer["mask"] = rect("mask", at, size, "#ffffff");
    layer["maskType"] = json!("vector");
    layer
}

// The red base every test clips to: x 2..8, y 2..6.
fn panel() -> Value {
    rect("panel", (2, 2), (6, 4), "#ff0000")
}

// A blue clipped layer over the whole page.
fn tone() -> Value {
    clipped(rect("tone", (0, 0), (16, 10), "#0000ff"))
}

const PANEL: &str = "2 2 m\n8 2 l\n8 6 l\n2 6 l\nh\nf\n";
const TONE: &str = "0 0 m\n16 0 l\n16 10 l\n0 10 l\nh\nf\n";
const OPAQUE: &str = "<< /Type /ExtGState /CA 1 /ca 1 >>";
const ISOLATED: &str = "/Group << /Type /Group /S /Transparency /I true /K false";

fn soft_mask(group: usize) -> String {
    format!("<< /Type /ExtGState /CA 1 /ca 1 /SMask << /Type /Mask /S /Alpha /G {group} 0 R >> >>")
}

/// The one form `content` draws.
fn only_form<'a>(objects: &'a [PdfObject], content: &str) -> &'a PdfObject {
    let drawn = operands(content, "/X", "Do");
    assert_eq!(drawn.len(), 1, "{content}");
    &objects[drawn[0] - 1]
}

/// Checks a clipping base's form for a base that is opaque or empty everywhere: the base as a
/// group, then the run as a group through a soft mask of that same group's alpha. Returns the
/// base and run forms.
fn solid_atop<'a>(objects: &'a [PdfObject], form: &PdfObject) -> (&'a PdfObject, &'a PdfObject) {
    assert!(form.dict.contains(ISOLATED), "{}", form.dict);
    let content = text(form);
    let xs = operands(&content, "/X", "Do");
    let gs = operands(&content, "/G", "gs");
    assert!(xs.len() == 2 && gs.len() == 2, "{content}");
    assert_eq!(
        content,
        format!(
            "/G{} gs\n/X{} Do\nq\n/G{} gs\n/X{} Do\nQ\n",
            gs[0], xs[0], gs[1], xs[1]
        )
    );
    assert_eq!(objects[gs[0] - 1].dict, OPAQUE);
    assert_eq!(objects[gs[1] - 1].dict, soft_mask(xs[0]));
    let (shape, run) = (&objects[xs[0] - 1], &objects[xs[1] - 1]);
    assert!(shape.dict.contains(ISOLATED) && run.dict.contains(ISOLATED));
    (shape, run)
}

/// Checks a clipping base's form for a partly transparent base: one group of the run over an
/// opaque copy of the base, through a soft mask of the base's alpha. Returns the base form,
/// the copy's content and the run form.
fn matte_atop<'a>(
    objects: &'a [PdfObject],
    form: &PdfObject,
) -> (&'a PdfObject, String, &'a PdfObject) {
    assert!(form.dict.contains(ISOLATED), "{}", form.dict);
    let content = text(form);
    let xs = operands(&content, "/X", "Do");
    let gs = operands(&content, "/G", "gs");
    assert!(xs.len() == 1 && gs.len() == 1, "{content}");
    assert_eq!(content, format!("q\n/G{} gs\n/X{} Do\nQ\n", gs[0], xs[0]));
    let mask = &objects[gs[0] - 1].dict;
    let at = mask.find("/G ").expect(mask) + 3;
    let shape = number_at(&mask.as_bytes()[at..]);
    assert_eq!(*mask, soft_mask(shape));
    let lit = &objects[xs[0] - 1];
    assert!(lit.dict.contains(ISOLATED), "{}", lit.dict);
    let copy = text(lit);
    // The copy paints at full alpha, and the run comes last, over it.
    for state in alphas(objects, &copy) {
        assert_eq!(state, OPAQUE);
    }
    let run = *operands(&copy, "/X", "Do").last().expect(&copy);
    assert!(copy.ends_with(&format!("/X{run} Do\n")), "{copy}");
    let run = &objects[run - 1];
    assert!(run.dict.contains(ISOLATED));
    (&objects[shape - 1], copy, run)
}

#[test]
fn clipped_layers_paint_through_their_base_as_vectors() -> Result<(), String> {
    let (objects, page) = clip_page(
        vec![
            panel(),
            clipped(rect("left", (0, 0), (5, 10), "#0000ff")),
            // Clips to the panel too, not to the clipped layer below it.
            clipped(rect("right", (6, 0), (10, 10), "#00ff00")),
            // The first unclipped layer ends the run and draws on the page itself.
            rect("free", (12, 7), (2, 2), "#000000"),
        ],
        &[],
    )?;
    assert!(
        page.contains("12 7 m\n14 7 l\n14 9 l\n12 9 l\nh\nf\n"),
        "{page}"
    );
    assert!(!page.contains("0 0 m") && !page.contains("6 0 m"), "{page}");
    for state in alphas(&objects, &page) {
        assert_eq!(state, OPAQUE);
    }
    let (shape, run) = solid_atop(&objects, only_form(&objects, &page));
    let base = text(shape);
    assert!(
        base.ends_with(&format!("/CS0 cs 1 0 0 sc\n{PANEL}")),
        "{base}"
    );
    let inner = text(run);
    let left = inner
        .find("0 0 m\n5 0 l\n5 10 l\n0 10 l\nh\nf\n")
        .expect(&inner);
    let right = inner
        .find("6 0 m\n16 0 l\n16 10 l\n6 10 l\nh\nf\n")
        .expect(&inner);
    assert!(left < right);
    assert!(inner.contains("/CS0 cs 0 0 1 sc\n") && inner.contains("/CS0 cs 0 1 0 sc\n"));
    // True vectors: nothing is rasterized to clip.
    for o in &objects {
        assert!(!o.dict.contains("/Image"), "{}", o.dict);
    }
    Ok(())
}

#[test]
fn hidden_transparent_and_missing_bases_hide_their_run() -> Result<(), String> {
    // The review's repro: a hidden clipped layer leaves its base as it was. Like other hidden
    // layers, it is skipped before its compositing is checked.
    let mut quiet = tone();
    quiet["visible"] = json!(false);
    quiet["blendMode"] = json!("multiply");
    let (objects, page) = clip_page(vec![panel(), quiet], &[])?;
    let (shape, run) = solid_atop(&objects, only_form(&objects, &page));
    assert!(text(shape).contains(PANEL));
    assert_eq!(text(run), "");

    let mut hidden = panel();
    hidden["visible"] = json!(false);
    let mut clear = panel();
    clear["opacity"] = json!(0);
    let mut multiply = tone();
    multiply["blendMode"] = json!("multiply");
    for base in [hidden, clear] {
        for run in [tone(), multiply.clone()] {
            let (_, page) = clip_page(vec![base.clone(), run], &[])?;
            assert!(!page.contains(" m\n") && !page.contains("Do"), "{page}");
        }
    }

    // Clipped layers with nothing below them in their own list never draw.
    let more = clipped(rect("more", (0, 0), (4, 4), "#00ff00"));
    let (_, page) = clip_page(vec![tone(), more, panel()], &[])?;
    assert!(page.contains(PANEL) && !page.contains("0 0 m"), "{page}");
    assert!(!page.contains("Do"), "{page}");
    let (_, page) = clip_page(vec![tone()], &[])?;
    assert!(!page.contains(" m\n"), "{page}");
    let (objects, page) = clip_page(
        vec![panel(), group("frame", (0, 0), vec![tone(), panel()])],
        &[],
    )?;
    let inner = text(only_form(&objects, &page));
    assert!(inner.contains(PANEL) && !inner.contains("0 0 m"), "{inner}");
    Ok(())
}

#[test]
fn clipped_layers_are_checked_like_the_proof() {
    let mut multiply = tone();
    multiply["blendMode"] = json!("multiply");
    let mut styled = tone();
    styled["effects"] = json!([{"type":"shadow"}]);
    let mut scaled = tone();
    scaled["transform"]["scaleX"] = json!(2);
    let mut alpha = masked(tone(), (0, 0), (4, 4));
    alpha["maskType"] = json!("alpha");
    for run in [multiply, styled, scaled, alpha] {
        assert!(clip_pdf(vec![panel(), run.clone()], &[]).is_err(), "{run}");
    }
    for flag in [json!("yes"), json!(1), json!({})] {
        let mut odd = tone();
        odd["clipToBelow"] = flag.clone();
        assert!(clip_pdf(vec![panel(), odd], &[]).is_err(), "{flag}");
    }
    // Unclipped layers draw straight onto the page.
    for flag in [json!(false), Value::Null] {
        let mut plain = tone();
        plain["clipToBelow"] = flag.clone();
        let (_, page) = clip_page(vec![panel(), plain], &[]).unwrap();
        assert!(
            page.contains(PANEL) && page.contains(TONE),
            "{flag}: {page}"
        );
        assert!(!page.contains("Do"), "{page}");
    }
}

// The proof's blend tests in tests/clipping.rs, on the same page and layers.
#[test]
fn blend_modes_follow_the_proofs_paints_and_groups() -> Result<(), String> {
    const INK: &str = "2 2 m\n12 2 l\n12 8 l\n2 8 l\nh\n";
    let opaque = |name: &str| format!("<< /Type /ExtGState /CA 1 /ca 1 /BM /{name} >>");
    for (mode, name) in [
        ("multiply", "Multiply"),
        ("screen", "Screen"),
        ("darken", "Darken"),
        ("lighten", "Lighten"),
    ] {
        // An unclipped vector blends each fill and stroke on the page, so its stroke blends over
        // its own fill. The saved state ends the mode before the next layer.
        let mut ink = rect("ink", (2, 2), (10, 6), "#0000ff");
        ink["blendMode"] = json!(mode);
        ink["opacity"] = json!(0.5);
        ink["stroke"] = json!({"color":"#ff0000","width":4,"opacity":1,"position":"center",
            "linecap":"butt","linejoin":"round"});
        let after = rect("after", (12, 7), (2, 2), "#000000");
        let (objects, page) = clip_page(vec![panel(), ink, after], &[])?;
        let state = format!("<< /Type /ExtGState /CA 0.5 /ca 0.5 /BM /{name} >>");
        assert_eq!(
            alphas(&objects, &page),
            [OPAQUE.into(), state.clone(), state, OPAQUE.to_string()]
        );
        let gs = operands(&page, "/G", "gs");
        let painted = format!(
            "{PANEL}q\n/G{0} gs\n/CS0 cs 0 0 1 sc\n{INK}f\n/G{0} gs\n/CS0 CS 1 0 0 SC\n\
             4 w 0 J 1 j 10 M\n{INK}S\nQ\n/G{1} gs\n/CS0 cs 0 0 0 sc\n12 7 m\n",
            gs[1], gs[3]
        );
        assert!(page.contains(&painted), "{page}");
        assert!(operands(&page, "/X", "Do").is_empty(), "{page}");

        // The real files' panel: a masked normal group isolates a translucent blended child,
        // which blends with the group's empty backdrop, then the group composites normally.
        let mut blended_child = rect("blended_child", (0, 0), (16, 10), "#0000ff");
        blended_child["blendMode"] = json!(mode);
        blended_child["opacity"] = json!(0.6);
        let frame = masked(group("frame", (0, 0), vec![blended_child]), (2, 2), (4, 4));
        let (objects, page) = clip_page(vec![panel(), frame], &[])?;
        assert_eq!(alphas(&objects, &page), [OPAQUE, OPAQUE]);
        assert!(
            page.contains("q\n2 2 m\n6 2 l\n6 6 l\n2 6 l\nh\nW n\n/G"),
            "{page}"
        );
        let form = only_form(&objects, &page);
        assert!(form.dict.contains(ISOLATED), "{}", form.dict);
        let inner = text(form);
        let g = operands(&inner, "/G", "gs")[0];
        assert_eq!(inner, format!("q\n/G{g} gs\n/CS0 cs 0 0 1 sc\n{TONE}Q\n"));
        assert_eq!(
            alphas(&objects, &inner),
            [format!(
                "<< /Type /ExtGState /CA 0.6 /ca 0.6 /BM /{name} >>"
            )]
        );

        // A blended group or mask blends once, as its isolated result, inside the clip's state.
        let mut blended = masked(group("frame", (0, 0), vec![tone_rect()]), (2, 2), (4, 4));
        blended["blendMode"] = json!(mode);
        blended["opacity"] = json!(0.5);
        let (objects, page) = clip_page(vec![panel(), blended], &[])?;
        let gs = operands(&page, "/G", "gs");
        assert_eq!(
            alphas(&objects, &page),
            [
                OPAQUE.into(),
                format!("<< /Type /ExtGState /CA 0.5 /ca 0.5 /BM /{name} >>")
            ]
        );
        let form = only_form(&objects, &page);
        let drawn = operands(&page, "/X", "Do")[0];
        assert!(
            page.contains(&format!("h\nW n\n/G{} gs\n/X{drawn} Do\nQ\n", gs[1])),
            "{page}"
        );
        for state in alphas(&objects, &text(form)) {
            assert_eq!(state, OPAQUE);
        }
        let tile = gradient();
        let mut paint = masked(
            raster_layer("paint", "tile", 2., 1., 4, 3),
            (0, 0),
            (16, 10),
        );
        paint["blendMode"] = json!(mode);
        let (objects, page) = clip_page(vec![paint], &[("tile", &tile)])?;
        assert_eq!(alphas(&objects, &page), [opaque(name)]);

        // A blended clipping base blends its clipped result, which itself stays normal.
        let mut base = panel();
        base["blendMode"] = json!(mode);
        let (objects, page) = clip_page(vec![base, tone()], &[])?;
        assert_eq!(alphas(&objects, &page), [opaque(name)]);
        let (shape, run) = solid_atop(&objects, only_form(&objects, &page));
        assert!(text(shape).contains(PANEL) && text(run).contains(TONE));

        // A normal clipped group isolates its blended child, as in the proof.
        let mut child = tone_rect();
        child["blendMode"] = json!(mode);
        let wrapped = clipped(group("ink", (0, 0), vec![child]));
        assert!(clip_pdf(vec![panel(), wrapped], &[]).is_ok());
    }
    Ok(())
}

// A blue layer over the whole page that clips to nothing.
fn tone_rect() -> Value {
    rect("tone", (0, 0), (16, 10), "#0000ff")
}

#[test]
fn image_blends_apply_to_the_image_and_the_finished_pattern() -> Result<(), String> {
    let mut paint = raster_layer("paint", "tile", 2., 1., 4, 3);
    paint["blendMode"] = json!("multiply");
    paint["opacity"] = json!(0.5);
    let mut toned = tone_layer("tile", 1.);
    toned["blendMode"] = json!("darken");
    let (objects, page) = clip_page(vec![paint, toned], &[("tile", &gradient())])?;
    assert_eq!(
        alphas(&objects, &page),
        [
            "<< /Type /ExtGState /CA 0.5 /ca 0.5 /BM /Multiply >>",
            "<< /Type /ExtGState /CA 1 /ca 1 /BM /Darken >>",
        ]
    );
    let drawn = operands(&page, "/X", "Do");
    assert_eq!(drawn.len(), 2);
    assert!(objects[drawn[0] - 1].dict.contains("/Subtype /Image"));
    let group = &objects[drawn[1] - 1];
    assert!(group.dict.contains(ISOLATED));
    assert_eq!(alphas(&objects, &text(group)), [OPAQUE]);
    Ok(())
}

#[test]
fn blend_modes_the_pdf_cannot_place_refuse_the_export() {
    let refused = |layers: Vec<Value>, message: &str| {
        let error = clip_pdf(layers, &[("tile", &gradient())]).unwrap_err();
        assert!(error.contains(message), "{error}");
    };
    // The proof's own refusal for every mode it does not composite.
    for mode in [
        json!("overlay"),
        json!("color-burn"),
        json!("hue"),
        json!("Multiply"),
        json!(" multiply"),
        json!(""),
        json!(1),
        Value::Null,
    ] {
        let mut odd = tone_rect();
        odd["blendMode"] = mode.clone();
        refused(vec![odd.clone()], "Unsupported blend mode");
        refused(
            vec![group("g", (0, 0), vec![odd])],
            "Unsupported blend mode",
        );
    }
    // A clipped layer here blends over an empty run, not over its base as in the proof.
    let mut screen = tone();
    screen["blendMode"] = json!("screen");
    refused(vec![panel(), screen], "clipping runs");
    let mut wrapped = clipped(group("ink", (0, 0), vec![tone_rect()]));
    wrapped["blendMode"] = json!("multiply");
    refused(vec![panel(), wrapped], "clipping runs");
    // Text refuses every blend mode, as in the proof.
    let mut words = words_layer("H");
    words["blendMode"] = json!("multiply");
    assert!(lettered(&words).is_err());
}

#[test]
fn base_opacity_masks_and_groups_keep_the_proofs_nesting() -> Result<(), String> {
    // The base's opacity applies once, to the clipped result.
    let mut faded = panel();
    faded["opacity"] = json!(0.5);
    let (objects, page) = clip_page(vec![faded, tone()], &[])?;
    assert_eq!(
        alphas(&objects, &page),
        ["<< /Type /ExtGState /CA 0.5 /ca 0.5 >>"]
    );
    let (_, run) = solid_atop(&objects, only_form(&objects, &page));
    assert!(text(run).contains(TONE));

    // The base's mask clips after its run, around the whole result.
    let (objects, page) = clip_page(vec![masked(panel(), (0, 0), (5, 10)), tone()], &[])?;
    assert!(
        page.contains("q\n0 0 m\n5 0 l\n5 10 l\n0 10 l\nh\nW n\n/G"),
        "{page}"
    );
    solid_atop(&objects, only_form(&objects, &page));
    // A clipped layer's own mask stays its own, inside the run.
    let (objects, page) = clip_page(vec![panel(), masked(tone(), (0, 0), (5, 10))], &[])?;
    let (_, run) = solid_atop(&objects, only_form(&objects, &page));
    let run = text(run);
    assert!(
        run.contains("q\n0 0 m\n5 0 l\n5 10 l\n0 10 l\nh\nW n\n/G"),
        "{run}"
    );

    // Clipped layers belong to the base's parent, so a group base's offset does not move them.
    let base = group(
        "frame",
        (4, 2),
        vec![rect("fill", (0, 0), (4, 4), "#ff0000")],
    );
    let (objects, page) = clip_page(
        vec![base, clipped(rect("tone", (6, 0), (10, 10), "#0000ff"))],
        &[],
    )?;
    let (shape, run) = solid_atop(&objects, only_form(&objects, &page));
    assert!(text(shape).contains("4 2 m\n8 2 l\n8 6 l\n4 6 l\nh\nf\n"));
    assert!(text(run).contains("6 0 m\n16 0 l\n16 10 l\n6 10 l\nh\nf\n"));
    // A group base's own opacity applies outside the clip, so its content stays opaque.
    let mut faded = group("frame", (0, 0), vec![panel()]);
    faded["opacity"] = json!(0.5);
    let (objects, page) = clip_page(vec![faded, tone()], &[])?;
    solid_atop(&objects, only_form(&objects, &page));

    // A run inside a group clips there, then the group composites with its own opacity.
    let mut outer = group("frame", (0, 0), vec![panel(), tone()]);
    outer["opacity"] = json!(0.5);
    let (objects, page) = clip_page(vec![outer], &[])?;
    assert_eq!(
        alphas(&objects, &page),
        ["<< /Type /ExtGState /CA 0.5 /ca 0.5 >>"]
    );
    let inner = text(only_form(&objects, &page));
    solid_atop(&objects, only_form(&objects, &inner));

    // Translucent clipped layers blend inside the run, over an opaque base.
    let mut half = tone();
    half["opacity"] = json!(0.5);
    let (objects, page) = clip_page(vec![panel(), half], &[])?;
    let (_, run) = solid_atop(&objects, only_form(&objects, &page));
    assert_eq!(
        alphas(&objects, &text(run)),
        ["<< /Type /ExtGState /CA 0.5 /ca 0.5 >>"]
    );

    // A clipped pattern tiles from the base's parent origin, in board space.
    let texel = SheetPixels {
        width: 1,
        height: 1,
        data: vec![0, 0, 255, 128],
    };
    let (objects, page) = clip_page(
        vec![panel(), clipped(tone_layer("texel", 1.))],
        &[("texel", &texel)],
    )?;
    let (_, run) = solid_atop(&objects, only_form(&objects, &page));
    let run = text(run);
    assert!(run.contains("scn\n0 0 16 10 re f\n"), "{run}");
    let pattern = &objects[operands(&run, "/P", "scn")[0] - 1];
    assert!(
        pattern.dict.contains("/Matrix [1 0 0 1 0 0]"),
        "{}",
        pattern.dict
    );
    Ok(())
}

#[test]
fn partly_transparent_bases_clip_over_an_opaque_copy_or_refuse() -> Result<(), String> {
    // A half-covered base shows the run at the base's alpha, as the proof's restored coverage.
    let mut faint = panel();
    faint["fill"]["opacity"] = json!(0.5);
    let (objects, page) = clip_page(vec![faint.clone(), tone()], &[])?;
    let (shape, copy, run) = matte_atop(&objects, only_form(&objects, &page));
    let base = text(shape);
    assert!(base.contains(PANEL), "{base}");
    assert_eq!(
        alphas(&objects, &base),
        ["<< /Type /ExtGState /CA 0.5 /ca 0.5 >>"]
    );
    let painted = copy
        .find(&format!("/CS0 cs 1 0 0 sc\n{PANEL}"))
        .expect(&copy);
    assert!(painted < copy.rfind("Do").unwrap());
    assert!(text(run).contains(TONE));
    // A stroke in the fill's color keeps one straight color; another color mixes and refuses.
    let mut lined = faint.clone();
    lined["stroke"] = json!({"color":"#ff0000","opacity":1,"width":1,"position":"center",
        "linecap":"butt","linejoin":"miter"});
    let (objects, page) = clip_page(vec![lined.clone(), tone()], &[])?;
    matte_atop(&objects, only_form(&objects, &page));
    lined["stroke"]["color"] = json!("#000000");
    let error = clip_pdf(vec![lined, tone()], &[]).unwrap_err();
    assert!(error.contains("partly transparent"), "{error}");
    // So does a group with translucent content.
    let error = clip_pdf(vec![group("frame", (0, 0), vec![faint]), tone()], &[]).unwrap_err();
    assert!(error.contains("partly transparent group"), "{error}");

    // A raster base with partial alpha: the copy is its RGB without the soft mask.
    let tile = gradient();
    let rgb: Vec<u8> = tile
        .data
        .chunks_exact(4)
        .flat_map(|p| p[..3].to_vec())
        .collect();
    let paint = raster_layer("paint", "tile", 2., 1., 4, 3);
    let (objects, page) = clip_page(vec![paint.clone(), tone()], &[("tile", &tile)])?;
    let (shape, copy, _) = matte_atop(&objects, only_form(&objects, &page));
    let shape = text(shape);
    assert!(shape.contains("4 0 0 -3 2 4 cm\n/X"), "{shape}");
    assert!(copy.contains("4 0 0 -3 2 4 cm\n/X"), "{copy}");
    let masked = &objects[operands(&shape, "/X", "Do")[0] - 1];
    let opaque = &objects[operands(&copy, "/X", "Do")[0] - 1];
    assert!(masked.dict.contains("/SMask "), "{}", masked.dict);
    assert!(!opaque.dict.contains("/SMask"), "{}", opaque.dict);
    assert!(opaque.dict.contains("/Interpolate false"));
    assert_eq!(masked.data, rgb);
    assert_eq!(opaque.data, rgb);
    // Alpha of only 0 and 255 is opaque or empty everywhere, so no copy is needed.
    let mut binary = gradient();
    binary.data[7] = 255;
    let (objects, page) = clip_page(vec![paint, tone()], &[("tile", &binary)])?;
    solid_atop(&objects, only_form(&objects, &page));

    // An unscaled translucent pattern base copies exactly; interpolation would not.
    let ink = clipped(rect("ink", (0, 0), (16, 10), "#000000"));
    let (objects, page) = clip_page(
        vec![tone_layer("tile", 1.), ink.clone()],
        &[("tile", &tile)],
    )?;
    matte_atop(&objects, only_form(&objects, &page));
    let error = clip_pdf(
        vec![tone_layer("tile", 2.), ink.clone()],
        &[("tile", &tile)],
    )
    .unwrap_err();
    assert!(error.contains("scaled pattern"), "{error}");
    let solid = SheetPixels {
        width: 1,
        height: 1,
        data: vec![0, 0, 255, 255],
    };
    let (objects, page) = clip_page(vec![tone_layer("tile", 2.), ink], &[("tile", &solid)])?;
    solid_atop(&objects, only_form(&objects, &page));
    Ok(())
}

#[test]
fn tone_opacity_keeps_the_same_work_limits_as_an_opaque_pattern() -> Result<(), String> {
    let tile = gradient();
    for opacity in [1., 0.55] {
        let mut tone = tone_layer("tile", 1.);
        tone["opacity"] = json!(opacity);
        clip_pdf(vec![tone.clone(); 64], &[("tile", &tile)])?;
        let error = clip_pdf(vec![tone.clone(); 65], &[("tile", &tile)]).unwrap_err();
        assert!(error.contains("compositing limits"), "{error}");
        let mut nested = tone;
        for i in 0..4 {
            nested = group(&format!("frame-{i}"), (0, 0), vec![nested]);
        }
        clip_pdf(vec![nested], &[("tile", &tile)])?;
    }
    Ok(())
}

#[test]
fn clipping_runs_stay_within_depth_and_pass_limits() -> Result<(), String> {
    let nest = |levels: usize| {
        let mut layers = vec![panel(), tone()];
        for level in 0..levels {
            layers = vec![group(&format!("level-{level}"), (0, 0), layers)];
        }
        layers
    };
    // Each clipping base is one more nested isolated group, as in the proof.
    clip_pdf(nest(3), &[])?;
    assert_eq!(clip_pdf(nest(4), &[]).unwrap_err(), "depth limit exceeded");
    let mut nested = vec![
        group("base", (0, 0), vec![]),
        clipped(group("clip", (0, 0), vec![])),
    ];
    for level in 0..4 {
        nested = vec![group(&format!("shallow-{level}"), (0, 0), nested)];
    }
    let error = clip_pdf(nested, &[]).unwrap_err();
    assert!(error.contains("compositing limits"), "{error}");
    // The base and the clip each take one of the 64 passes; an opaque copy takes none.
    let runs = |count: usize, base: &Value| {
        (0..count)
            .flat_map(|_| [base.clone(), tone()])
            .collect::<Vec<_>>()
    };
    clip_pdf(runs(32, &panel()), &[])?;
    let error = clip_pdf(runs(33, &panel()), &[]).unwrap_err();
    assert!(error.contains("compositing limits"), "{error}");
    let mut faint = panel();
    faint["fill"]["opacity"] = json!(0.5);
    clip_pdf(runs(32, &faint), &[])?;
    Ok(())
}

// Fill rules, on the same 40 x 30 page and compound paths as the proof's fill rule tests in
// tests/illustration.rs.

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

const LEFT_OPS: &str = "0 0 m\n20 0 l\n20 30 l\n0 30 l\nh\n4 4 m\n16 4 l\n16 26 l\n4 26 l\nh\n";
const RIGHT_OPS: &str =
    "20 0 m\n40 0 l\n40 30 l\n20 30 l\nh\n24 4 m\n36 4 l\n36 26 l\n24 26 l\nh\n";
const SEAM_OPS: &str = "0 0 m\n40 0 l\n40 30 l\n0 30 l\nh\n17 11 m\n23 11 l\n23 19 l\n17 19 l\nh\n";

fn evenodd(rule: Option<&str>) -> bool {
    rule == Some("evenodd")
}

// A black layer covering the page with two compound paths, each with its own rule, clipped by
// a compound mask path with a third.
fn ruled(left: Option<&str>, right: Option<&str>, clip: Option<&str>) -> Value {
    let mut mask = vector_box(40, 30, "#ffffff");
    mask["id"] = json!("clip");
    mask["paths"] = json!([compound("seam", SEAM, clip)]);
    let mut layer = vector_box(40, 30, "#000000");
    layer["paths"] = json!([
        compound("left", LEFT, left),
        compound("right", RIGHT, right)
    ]);
    layer["maskType"] = json!("vector");
    layer["mask"] = mask;
    layer
}

fn ruled_pdf(layer: Value) -> Result<Vec<u8>, String> {
    let doc = json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":40,"height":30,
       "backgroundColor":"#ffffff","layers":[layer]}
    ]});
    comic_pdf(&crow_file(&doc, &[]), &[0], &[], &[])
}

#[test]
fn compound_paths_fill_with_f_star_and_clip_with_w_star_per_path() -> Result<(), String> {
    for left in RULES {
        for right in RULES {
            for clip in RULES {
                let combo = format!("fill {left:?} {right:?}, clip {clip:?}");
                let objects = parse(&ruled_pdf(ruled(left, right, clip))?);
                let page = contents(&objects, pages(&objects)[0]);
                // The mask clips on the page with its own path's rule.
                let w = if evenodd(clip) { "W* n\n" } else { "W n\n" };
                assert!(
                    page.contains(&format!("q\n{SEAM_OPS}{w}/G")),
                    "{combo}: {page}"
                );
                assert_eq!(
                    page.matches("W* n\n").count(),
                    usize::from(evenodd(clip)),
                    "{combo}: {page}"
                );
                // Each fill inside the masked group keeps its own path's rule.
                let form = text(only_form(&objects, &page));
                for (ops, rule) in [(LEFT_OPS, left), (RIGHT_OPS, right)] {
                    let f = if evenodd(rule) { "f*\n" } else { "f\n" };
                    assert!(
                        form.contains(&format!("/CS0 cs 0 0 0 sc\n{ops}{f}")),
                        "{combo}: {form}"
                    );
                }
                let even = [left, right].into_iter().filter(|r| evenodd(*r)).count();
                assert_eq!(form.matches("\nf*\n").count(), even, "{combo}: {form}");
                assert_eq!(form.matches("\nf\n").count(), 2 - even, "{combo}: {form}");
                assert!(
                    !form.contains("W n\n") && !form.contains("W* n\n"),
                    "{combo}: {form}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn unknown_fill_rules_refuse_the_pdf() {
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
            let error = ruled_pdf(layer).unwrap_err();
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

#[test]
fn physical_page_scale_is_applied_once_and_checked_for_every_page() -> Result<(), String> {
    use crossdraw_engine::illustration::pdf::print_pdf;
    let mut doc = two_boards(vector_box(6, 5, "#7281c4"));
    let printed = |document: &Value| print_pdf(&crow_file(document, &[]), &[0, 1], &[], &[]);
    let objects = parse(&printed(&doc)?);
    assert!(pages(&objects)[0].dict.contains("/MediaBox [0 0 12 7.5]"));
    doc["metadata"]["dpi"] = json!(300);
    doc["artboards"][0]["width"] = json!(1200);
    doc["artboards"][0]["height"] = json!(1800);
    assert!(printed(&doc).is_err());
    doc["artboards"][1]["height"] = json!(100);
    let objects = parse(&printed(&doc)?);
    let list = pages(&objects);
    assert!(list[0].dict.contains("/MediaBox [0 0 288 432]"));
    assert!(list[1].dict.contains("/MediaBox [0 0 3.84 24]"));
    assert!(contents(&objects, list[0]).starts_with("q 0.24 0 0 -0.24 0 432 cm"));
    for value in [json!(0), json!(-1), json!("72"), json!(1), json!(1e8)] {
        doc["metadata"]["dpi"] = value;
        assert!(printed(&doc).is_err());
    }
    Ok(())
}
