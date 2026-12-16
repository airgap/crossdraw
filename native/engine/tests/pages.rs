use crossdraw_engine::{Drawing, Pages};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
struct File {
    #[serde(
        rename = "rasterChunks",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    chunks: BTreeMap<String, Pixels>,
    #[serde(flatten)]
    doc: BTreeMap<String, Value>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Pixels {
    width: u32,
    height: u32,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

fn file(f: &File) -> Vec<u8> {
    let mut bytes = b"DESIGN\x03\0\0\0\0\0".to_vec();
    let payload = rmp_serde::to_vec_named(f).unwrap();
    bytes.extend((payload.len() as u32).to_le_bytes());
    bytes.extend(payload);
    bytes
}

fn parse(bytes: &[u8]) -> File {
    rmp_serde::from_slice(&bytes[16..]).unwrap()
}

const RED: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [255, 255, 0, 128];

// A diagonal ink stroke under a full-page raster layer.
fn page(rgb: u32, texel: [u8; 4]) -> Drawing {
    let mut d = Drawing::new(4, 3).unwrap();
    d.set_brush(rgb, 2.).unwrap();
    d.begin(0.5, 0.5, 1.);
    d.push(3.5, 2.5, 1.);
    assert!(d.end());
    d.add_raster("Tone".into(), texel.repeat(12)).unwrap();
    d
}

// The first drawing's document with every drawing's board, named and placed apart.
fn set(pages: &[&Drawing]) -> File {
    let mut out = parse(&pages[0].encode().unwrap());
    let mut boards = Vec::new();
    for (i, d) in pages.iter().enumerate() {
        let f = parse(&d.encode().unwrap());
        let mut board = f.doc["artboards"][0].clone();
        board["name"] = json!(format!("Page {}", i + 1));
        board["x"] = json!(i * 100);
        boards.push(board);
        out.chunks.extend(f.chunks);
    }
    out.doc.insert("artboards".into(), Value::Array(boards));
    out
}

fn board(f: &mut File, index: usize) -> &mut Value {
    &mut f.doc.get_mut("artboards").unwrap()[index]
}

#[test]
fn two_pages_keep_ink_raster_and_identity_through_edits() {
    let (red, green) = (page(0xff0000, RED), page(0x00ff00, GREEN));
    let source = set(&[&red, &green]);
    let mut pages = Pages::open(&file(&source)).unwrap();
    assert_eq!(pages.names(), ["Page 1", "Page 2"]);
    assert!(pages.page(0).unwrap().matches_project(&red));
    let second = pages.page(1).unwrap();
    assert_eq!(second.layer_rgb(0), Some(0x00ff00));
    assert_eq!(second.pixels(), green.pixels());
    for i in 0..2 {
        assert_eq!(second.layer_id(i), green.layer_id(i));
        assert_eq!(second.layer_pixels(i), green.layer_pixels(i));
    }
    assert_ne!(pages.page(0).unwrap().pixels(), second.pixels());
    assert!(pages.page(2).is_err() && pages.page_mut(2).is_err());

    let untouched = pages.page(0).unwrap().revision();
    let d = pages.page_mut(1).unwrap();
    d.set_brush(0x0000ff, 3.).unwrap();
    d.begin(3.5, 0.5, 1.);
    d.push(0.5, 2.5, 0.5);
    assert!(d.end());
    assert_eq!(d.layer_count(), 3);
    assert!(d.undo());
    assert_eq!(d.layer_count(), 2);
    assert_eq!(d.pixels(), green.pixels());
    assert!(d.redo());
    assert_eq!(d.layer_rgb(2), Some(0x0000ff));
    d.toggle_layer(1).unwrap();
    assert_eq!(pages.page(0).unwrap().revision(), untouched);

    let bytes = pages.encode().unwrap();
    let reopened = Pages::open(&bytes).unwrap();
    assert_eq!(reopened.names(), pages.names());
    for i in 0..2 {
        assert!(reopened
            .page(i)
            .unwrap()
            .matches_project(pages.page(i).unwrap()));
    }
    // A second save of the reopened set is accepted as well.
    Pages::open(&reopened.encode().unwrap()).unwrap();

    let out = parse(&bytes);
    assert_eq!(out.doc["id"], source.doc["id"]);
    for key in ["title", "created", "width", "height"] {
        assert_eq!(out.doc["metadata"][key], source.doc["metadata"][key]);
    }
    let (before, after) = (&source.doc["artboards"], &out.doc["artboards"]);
    for i in 0..2 {
        for key in ["id", "name", "x", "y", "width", "height", "backgroundColor"] {
            assert_eq!(after[i][key], before[i][key], "{key}");
        }
        let (old, new) = (&before[i]["layers"], &after[i]["layers"]);
        assert_eq!(new[0]["id"], old[0]["id"]);
        assert_eq!(new[0]["paths"][0]["id"], old[0]["paths"][0]["id"]);
        assert_eq!(new[1]["imageChunkId"], old[1]["imageChunkId"]);
    }
    assert_eq!(after[1]["layers"][1]["visible"], false);
    assert_eq!(after[1]["layers"][2]["stroke"]["color"], "#0000ff");
    assert_eq!(out.chunks.len(), 2);
    for (id, pixels) in &source.chunks {
        assert_eq!(out.chunks[id].data, pixels.data);
    }
    // The single-board reader still refuses page sets.
    assert!(Drawing::decode(&bytes).is_err());
}

#[test]
fn ambiguous_lossy_or_oversized_sets_are_refused() {
    let (red, green) = (page(0xff0000, RED), page(0x00ff00, GREEN));
    let base = set(&[&red, &green]);
    Pages::open(&file(&base)).unwrap();

    const SHAPE: &str = "Page sets need";
    const CHUNKS: &str = "shared between pages or unused";
    const IDS: &str = "repeat across pages";
    const LOSSY: &str = "supports ink and full-canvas raster layers only";
    type Case = (fn(&mut File), &'static str);
    let cases: &[Case] = &[
        (
            |f| {
                f.doc
                    .get_mut("artboards")
                    .unwrap()
                    .as_array_mut()
                    .unwrap()
                    .pop();
            },
            SHAPE,
        ),
        (
            |f| {
                let boards = f.doc.get_mut("artboards").unwrap().as_array_mut().unwrap();
                let copy = boards[1].clone();
                boards.extend(std::iter::repeat_n(copy, 15));
            },
            SHAPE,
        ),
        (|f| board(f, 1)["name"] = json!("Page 1"), SHAPE),
        (
            |f| {
                board(f, 1).as_object_mut().unwrap().remove("name");
            },
            SHAPE,
        ),
        (|f| board(f, 1)["x"] = json!(0), SHAPE),
        (|f| board(f, 1)["width"] = json!(5), SHAPE),
        // Refused before any canvas is allocated.
        (
            |f| {
                for i in 0..2 {
                    board(f, i)["width"] = json!(4096);
                    board(f, i)["height"] = json!(4096);
                }
            },
            "canvas budget",
        ),
        (
            |f| {
                board(f, 1)["animation"] =
                    json!({"frames":[],"fps":12,"loop":true,"currentFrame":0})
            },
            "Animated",
        ),
        (
            |f| {
                board(f, 1)["layers"][1]["imageChunkId"] =
                    board(f, 0)["layers"][1]["imageChunkId"].clone()
            },
            CHUNKS,
        ),
        (
            |f| {
                let pixels = f.chunks.values().next().unwrap().clone();
                f.chunks.insert("orphan".into(), pixels);
            },
            CHUNKS,
        ),
        (|f| board(f, 1)["id"] = board(f, 0)["id"].clone(), IDS),
        (
            |f| board(f, 1)["layers"][0]["id"] = board(f, 0)["layers"][0]["id"].clone(),
            IDS,
        ),
        (
            |f| {
                board(f, 1)["layers"][0]["paths"][0]["id"] =
                    board(f, 0)["layers"][0]["paths"][0]["id"].clone()
            },
            IDS,
        ),
        (
            |f| {
                let group = json!({"id":"panel","type":"group","name":"Panel","visible":true,
                    "locked":false,"opacity":1,"blendMode":"normal","children":[]});
                board(f, 1)["layers"].as_array_mut().unwrap().push(group);
            },
            LOSSY,
        ),
        (|f| board(f, 1)["backgroundColor"] = json!("#000000"), LOSSY),
        (|f| board(f, 1)["isInfinite"] = json!(false), LOSSY),
        (|f| board(f, 1)["layers"][0]["locked"] = json!(true), LOSSY),
        (
            |f| {
                f.doc.insert("symbols".into(), json!([]));
            },
            LOSSY,
        ),
        (
            |f| f.doc.get_mut("metadata").unwrap()["author"] = json!("Ink"),
            LOSSY,
        ),
    ];
    for (i, (mutate, reason)) in cases.iter().enumerate() {
        let mut f = base.clone();
        mutate(&mut f);
        let error = Pages::open(&file(&f)).err().unwrap_or_default();
        assert!(error.contains(reason), "case {i}: {error:?}");
    }
}

// Image stream data of every image whose dictionary contains `marker`.
fn images<'a>(pdf: &'a [u8], marker: &str) -> Vec<&'a [u8]> {
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let mut found = Vec::new();
    let mut rest = pdf;
    while let Some(at) = find(rest, marker.as_bytes()) {
        rest = &rest[at..];
        let start = find(rest, b">>\nstream\n").unwrap() + 10;
        let end = start + find(&rest[start..], b"\nendstream").unwrap();
        found.push(&rest[start..end]);
        rest = &rest[end..];
    }
    found
}

#[test]
fn pdf_has_one_page_per_board_with_its_own_ink_and_raster() {
    let (red, green) = (page(0xff0000, RED), page(0x00ff00, GREEN));
    let mut pages = Pages::open(&file(&set(&[&red, &green]))).unwrap();
    let pdf = pages.pdf().unwrap();
    let has = |text: &str| pdf.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(pdf.starts_with(b"%PDF-1.4\n") && pdf.ends_with(b"%%EOF\n"));
    assert!(has("/Count 2 >>"));
    assert!(has("1 0 0 rg\n") && has("0 1 0 rg\n"));
    // Each page embeds its own board's raster, identical to that drawing's own PDF.
    for marker in ["/ColorSpace /DeviceGray", "/SMask "] {
        let embedded = images(&pdf, marker);
        assert_eq!(embedded.len(), 2);
        assert_eq!(embedded[0], images(&red.pdf().unwrap(), marker)[0]);
        assert_eq!(embedded[1], images(&green.pdf().unwrap(), marker)[0]);
        assert_ne!(embedded[0], embedded[1]);
    }

    pages.page_mut(1).unwrap().begin(1., 1., 1.);
    assert!(pages.pdf().is_err() && pages.encode().is_err());
    pages.page_mut(1).unwrap().cancel();
    // A timeline is outside the static subset until it is undone.
    pages.page_mut(0).unwrap().capture_frame(100).unwrap();
    assert!(pages.encode().is_err() && pages.pdf().is_err());
    assert!(pages.page_mut(0).unwrap().undo());
    assert_eq!(pages.pdf().unwrap(), pdf);
    pages.encode().unwrap();
}

#[test]
fn preserve_offsets_and_resolution_through_the_page_limit() {
    let drawings: Vec<_> = (0..17).map(|_| Drawing::new(4, 4).unwrap()).collect();
    let mut f = set(&drawings[..16].iter().collect::<Vec<_>>());
    f.doc.get_mut("metadata").unwrap()["unit"] = json!("in");
    f.doc.get_mut("metadata").unwrap()["dpi"] = json!(300);
    board(&mut f, 1)["x"] = json!(0);
    board(&mut f, 1)["y"] = json!(-40.25);
    let bytes = file(&f);
    let pages = Pages::open(&bytes).unwrap();
    assert_eq!(pages.names().len(), 16);
    let mut copy = parse(&pages.encode().unwrap());
    assert_eq!(board(&mut copy, 1)["y"], json!(-40.25));
    assert_eq!(copy.doc["metadata"]["unit"], "in");
    assert_eq!(copy.doc["metadata"]["dpi"].as_f64(), Some(300.0));
    let oversized = set(&drawings.iter().collect::<Vec<_>>());
    assert!(Pages::open(&file(&oversized)).is_err());
    for i in [0, 1, 2, 4] {
        let mut bad = bytes.clone();
        bad[6] = i;
        assert!(Pages::open(&bad).is_err());
    }
}

#[test]
fn aggregate_budget_applies_to_both_outputs_and_undo_restores_save() {
    let a = Drawing::new(1024, 1024).unwrap();
    let b = Drawing::new(1024, 1024).unwrap();
    let mut pages = Pages::open(&file(&set(&[&a, &b]))).unwrap();
    pages.page_mut(0).unwrap().new_raster().unwrap();
    pages.page_mut(1).unwrap().new_raster().unwrap();
    pages.page_mut(1).unwrap().new_raster().unwrap();
    assert!(pages.encode().unwrap_err().contains("paint limit"));
    assert!(pages.pdf().unwrap_err().contains("paint limit"));
    assert!(pages.page_mut(1).unwrap().undo());
    let reopened = Pages::open(&pages.encode().unwrap()).unwrap();
    assert_eq!(reopened.page(0).unwrap().layer_count(), 1);
    assert_eq!(reopened.page(1).unwrap().layer_count(), 1);
}
