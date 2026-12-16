use crossdraw_engine::{Blend, Drawing};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(rename = "rasterChunks")]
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

fn file(doc: &File) -> Vec<u8> {
    let mut bytes = b"DESIGN\x03\0\0\0\0\0".to_vec();
    let payload = rmp_serde::to_vec_named(doc).unwrap();
    bytes.extend((payload.len() as u32).to_le_bytes());
    bytes.extend(payload);
    bytes
}

fn project() -> File {
    let mut d = Drawing::new(2, 1).unwrap();
    d.add_raster("Paint Layer".into(), vec![1, 2, 3, 0, 255, 0, 0, 255])
        .unwrap();
    let mut f: File = rmp_serde::from_slice(&d.encode().unwrap()[16..]).unwrap();
    let m = f.doc.get_mut("metadata").unwrap();
    m["title"] = json!("Sunset study 🌄");
    m["unit"] = json!("mm");
    m["dpi"] = json!(300);
    f
}

#[test]
fn browser_metadata_straight_rgba_and_hidden_pixels_survive_ink_edits() {
    let original = project();
    let mut d = Drawing::decode(&file(&original)).unwrap();
    assert_eq!(d.layer_pixels(0), [1, 2, 3, 0, 255, 0, 0, 255]);
    assert_eq!(d.pixels(), [255, 255, 255, 255, 255, 0, 0, 255]);
    d.toggle_layer(0).unwrap();
    d.set_layer_style(0, 0.3, Blend::Multiply).unwrap();
    d.begin(1., 0., 1.);
    assert!(d.end());
    d.set_layer_style(1, 0.7, Blend::Screen).unwrap();
    let bytes = d.encode().unwrap();
    let decoded = Drawing::decode(&bytes).unwrap();
    assert!(d.matches_project(&decoded));
    let out: File = rmp_serde::from_slice(&bytes[16..]).unwrap();
    for key in ["title", "unit", "created"] {
        assert_eq!(out.doc["metadata"][key], original.doc["metadata"][key]);
    }
    assert_eq!(out.doc["metadata"]["dpi"].as_f64(), Some(300.));
    let (id, pixels) = original.chunks.first_key_value().unwrap();
    assert_eq!(out.chunks[id].data, pixels.data);
    let layers = &out.doc["artboards"][0]["layers"];
    assert_eq!(layers[0]["visible"], false);
    assert_eq!(layers[0]["opacity"], 0.3);
    assert_eq!(layers[1]["blendMode"], "screen");
}

#[test]
fn exact_eight_mib_of_rasters_fit_and_extra_chunks_are_rejected() {
    let mut d = Drawing::new(1024, 1024).unwrap();
    d.new_raster().unwrap();
    d.new_raster().unwrap();
    let bytes = d.encode().unwrap();
    assert!(bytes.len() > 8 * 1024 * 1024 && bytes.len() < 9 * 1024 * 1024);
    assert!(d.matches_project(&Drawing::decode(&bytes).unwrap()));
    let mut f: File = rmp_serde::from_slice(&bytes[16..]).unwrap();
    f.chunks.insert(
        "extra".into(),
        Pixels {
            width: 1,
            height: 1,
            data: vec![0; 4],
        },
    );
    assert!(Drawing::decode(&file(&f)).err().unwrap().contains("8 MiB"));
}

#[test]
fn reject_missing_or_mismatched_chunks_and_unrepresented_features() {
    for (field, value) in [
        ("imageChunkId", json!("missing")),
        ("width", json!(3)),
        ("height", json!(0)),
        ("blendMode", json!("unsupported")),
        ("opacity", json!(1.1)),
        ("opacity", json!(0.99999999)),
        ("alphaLock", json!(true)),
        ("cropRegion", json!({"x":2})),
        ("effects", json!([{"type":"shadow"}])),
    ] {
        let mut f = project();
        f.doc.get_mut("artboards").unwrap()[0]["layers"][0][field] = value;
        assert!(Drawing::decode(&file(&f)).is_err(), "{field}");
    }
    for (field, value) in [
        ("unit", json!("bogus")),
        ("dpi", json!(0)),
        ("title", json!(null)),
    ] {
        let mut f = project();
        f.doc.get_mut("metadata").unwrap()[field] = value;
        assert!(Drawing::decode(&file(&f)).is_err(), "{field}");
    }
    let mut f = project();
    let mut chunk = f.chunks.first_key_value().unwrap().1.clone();
    f.chunks.insert("orphan".into(), chunk.clone());
    assert!(Drawing::decode(&file(&f)).is_err());
    f.chunks.remove("orphan");
    chunk.width = 1;
    chunk.height = 2;
    *f.chunks.values_mut().next().unwrap() = chunk;
    assert!(Drawing::decode(&file(&f)).is_err());
    let c = f.chunks.values_mut().next().unwrap();
    c.width = 2;
    c.height = 1;
    c.data.pop();
    assert!(Drawing::decode(&file(&f)).is_err());
}

#[test]
fn reject_utf8_or_duplicate_fields_in_place_of_binary_pixels() {
    let bytes = file(&project());
    let k = bytes.windows(6).position(|w| w == b"data\xc4\x08").unwrap();
    for marker in [0xd9, 0xc6, 0x98] {
        let mut corrupted = bytes.clone();
        corrupted[k + 4] = marker;
        assert!(Drawing::decode(&corrupted).is_err());
    }
    let mut duplicate = bytes;
    let width = duplicate.windows(5).position(|w| w == b"width").unwrap();
    duplicate.splice(width - 1..width + 5, *b"\xa6height");
    let payload_len = (duplicate.len() - 16) as u32;
    duplicate[12..16].copy_from_slice(&payload_len.to_le_bytes());
    assert!(Drawing::decode(&duplicate).is_err());
}

#[test]
fn physical_density_survives_paper_and_transparent_exports() {
    let mut doc = project();
    let d = Drawing::decode(&file(&doc)).unwrap();
    for bytes in [d.png().unwrap(), d.transparent_png().unwrap()] {
        let reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let dims = reader.info().pixel_dims.unwrap();
        assert_eq!(dims.unit, png::Unit::Meter);
        assert_eq!(dims.xppu, dims.yppu);
        assert!((f64::from(dims.xppu) * 0.0254 - 300.).abs() < 0.013);
    }
    let mut tiff = tiff::decoder::Decoder::new(std::io::Cursor::new(d.tiff().unwrap())).unwrap();
    use tiff::tags::Tag;
    assert_eq!(
        tiff.get_tag_unsigned::<u16>(Tag::ResolutionUnit).unwrap(),
        2
    );
    for tag in [Tag::XResolution, Tag::YResolution] {
        let v = tiff.get_tag_u32_vec(tag).unwrap();
        assert_eq!(v[0], 300 * v[1]);
    }
    assert_eq!(tiff.get_tag_u16_vec(Tag::ExtraSamples).unwrap(), [2]);
    let jpeg = d.jpeg().unwrap();
    assert_eq!(&jpeg[6..11], b"JFIF\0");
    assert_eq!(jpeg[13], 1);
    for i in [14, 16] {
        assert_eq!(u16::from_be_bytes([jpeg[i], jpeg[i + 1]]), 300);
    }
    for dpi in [0.001, 1e10] {
        doc.doc.get_mut("metadata").unwrap()["dpi"] = json!(dpi);
        let d = Drawing::decode(&file(&doc)).unwrap();
        assert!(d.jpeg().is_err());
        assert!(d.png().is_err());
        assert!(d.transparent_png().is_err());
    }
}
