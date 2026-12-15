//! Color adjustment effects on raster layers in the artboard proof. Expected pixels are
//! worked out by hand from src/filters/color-adjust.ts for the opaque input [10, 100, 250].
#![cfg(feature = "illustration")]

use crossdraw_color::Image;
use crossdraw_engine::illustration::render;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const IDS: [&str; 5] = [
    "1b4e28ba-2fa1-11d2-883f-0016d3cca427",
    "6fa459ea-ee8a-3ca4-894e-db77e160355e",
    "16fd2706-8baf-433b-82eb-8c7fada847da",
    "886313e1-3b8a-5372-9b90-0c9aee199e5d",
    "a8098c1a-f86e-11da-bd1a-00112444be1e",
];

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

fn crow(doc: &Value, chunk: &Pixels) -> Vec<u8> {
    let chunks = BTreeMap::from([("px", chunk.clone())]);
    let payload = rmp_serde::to_vec_named(&Project { doc, chunks }).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn opaque() -> Pixels {
    Pixels {
        width: 1,
        height: 1,
        data: vec![10, 100, 250, 255],
    }
}

fn raster(id: &str, x: u32, width: u32, effects: Value) -> Value {
    json!({
      "type":"raster","id":id,"name":"Paint","visible":true,"opacity":1,"locked":false,
      "transform":{"x":x,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "imageChunkId":"px","width":width,"height":1,"effects":effects
    })
}

fn board(width: usize, layers: Vec<Value>) -> Value {
    json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":width,"height":1,
       "backgroundColor":"#ffffff","layers":layers}]})
}

fn effect(id: &str, params: Value) -> Value {
    json!({"id":id,"type":params["kind"],"enabled":true,"opacity":1,"params":params})
}

fn invert(id: &str) -> Value {
    effect(id, json!({"kind":"color-adjust","adjustType":"invert"}))
}

fn proof(doc: &Value, chunk: &Pixels) -> Image {
    Image::decode(&render(&crow(doc, chunk), 0, &[], &[]).unwrap()).unwrap()
}

fn rgb(image: &Image, x: u32) -> [u8; 3] {
    let p = image.sample(x, 0).unwrap();
    assert_eq!(p[3], 255);
    [p[0], p[1], p[2]]
}

// Canvas and tiny-skia may round partial alpha differently by one.
fn near(got: [u8; 3], want: [u8; 3]) {
    for (g, w) in got.into_iter().zip(want) {
        assert!(g.abs_diff(w) <= 1, "{got:?} vs {want:?}");
    }
}

#[test]
fn every_supported_adjustment_matches_the_browser_formula() {
    let bw = |blues: i32| {
        json!({"kind":"black-white","reds":0,"yellows":0,"greens":0,"cyans":0,
               "blues":blues,"magentas":0})
    };
    let cases: Vec<(Value, [u8; 3])> = vec![
        (
            json!({"kind":"color-adjust","adjustType":"invert"}),
            [245, 155, 5],
        ),
        // 0.2126 * 10 + 0.7152 * 100 + 0.0722 * 250 = 91.696
        (
            json!({"kind":"color-adjust","adjustType":"desaturate"}),
            [92, 92, 92],
        ),
        (
            json!({"kind":"color-adjust","adjustType":"threshold","thresholdValue":91}),
            [255, 255, 255],
        ),
        (
            json!({"kind":"color-adjust","adjustType":"threshold","thresholdValue":92}),
            [0, 0, 0],
        ),
        (
            json!({"kind":"color-adjust","adjustType":"posterize","levels":4}),
            [0, 85, 255],
        ),
        // Average 120/255 and boost 1 push each channel its own distance from the average.
        (
            json!({"kind":"color-adjust","adjustType":"vibrance",
                   "vibranceAmount":0,"vibranceSaturation":100}),
            [0, 80, 255],
        ),
        (
            json!({"kind":"color-adjust","adjustType":"channel-mixer","channelGray":[0.5,0.25,0.1]}),
            [55, 55, 55],
        ),
        (
            json!({"kind":"color-adjust","adjustType":"channel-mixer","channelMatrix":
                {"rr":0,"rg":0,"rb":1,"gr":1,"gg":0,"gb":0,"br":0,"bg":1,"bb":0}}),
            [250, 10, 100],
        ),
        (
            json!({"kind":"brightness-contrast","brightness":20,"contrast":0}),
            [61, 151, 255],
        ),
        (
            json!({"kind":"brightness-contrast","brightness":0,"contrast":50}),
            [0, 72, 255],
        ),
        (
            json!({"kind":"exposure","exposure":1,"offset":0,"gamma":1}),
            [20, 200, 255],
        ),
        // Shadow weight 1 - 2.5 * 91.696 / 255 lifts every channel by about 8.08.
        (
            json!({"kind":"shadow-highlight","shadows":100,"highlights":0}),
            [18, 108, 255],
        ),
        // 10 * 0.5 + 255 * 0.5 = 132.5 rounds half up, as Math.round does.
        (
            json!({"kind":"photo-filter","color":"#ff0000","density":50,"preserveLuminosity":false}),
            [133, 50, 125],
        ),
        // Hue 3.625 gives 62.5% of blues, times chroma 240/255 and 0.5: 91.696 + 75.
        (bw(100), [167, 167, 167]),
        (bw(0), [92, 92, 92]),
    ];
    let layers = cases
        .iter()
        .enumerate()
        .map(|(i, (params, _))| {
            raster(
                &format!("l{i}"),
                i as u32,
                1,
                json!([effect(IDS[0], params.clone())]),
            )
        })
        .collect();
    let image = proof(&board(cases.len(), layers), &opaque());
    for (i, (params, want)) in cases.iter().enumerate() {
        assert_eq!(rgb(&image, i as u32), *want, "{params}");
    }
}

#[test]
fn stacks_apply_in_order_and_skip_disabled_effects() {
    let brighter = effect(
        IDS[1],
        json!({"kind":"brightness-contrast","brightness":20,"contrast":0}),
    );
    let desaturate = effect(
        IDS[2],
        json!({"kind":"color-adjust","adjustType":"desaturate"}),
    );
    let mut disabled = invert(IDS[0]);
    disabled["enabled"] = json!(false);
    let layers = vec![
        raster("plain", 0, 1, Value::Null),
        raster("forward", 1, 1, json!([brighter.clone(), invert(IDS[0])])),
        raster("reverse", 2, 1, json!([invert(IDS[0]), brighter])),
        raster("off", 3, 1, json!([disabled.clone()])),
        raster("mixed", 4, 1, json!([disabled, desaturate])),
    ];
    let image = proof(&board(5, layers), &opaque());
    assert_eq!(rgb(&image, 0), [10, 100, 250]);
    // +51 then invert, against invert then +51.
    assert_eq!(rgb(&image, 1), [194, 104, 0]);
    assert_eq!(rgb(&image, 2), [255, 206, 56]);
    assert_eq!(rgb(&image, 3), [10, 100, 250]);
    assert_eq!(rgb(&image, 4), [92, 92, 92]);
}

#[test]
fn alpha_is_kept_and_transparent_pixels_stay_hidden() {
    // A colored but fully transparent pixel, then half-transparent blue.
    let chunk = Pixels {
        width: 2,
        height: 1,
        data: vec![99, 99, 99, 0, 0, 0, 255, 128],
    };
    let doc = board(2, vec![raster("paint", 0, 2, json!([invert(IDS[0])]))]);
    let image = proof(&doc, &chunk);
    assert_eq!(rgb(&image, 0), [255, 255, 255]);
    // Straight [255, 255, 0] at alpha 128 over white.
    near(rgb(&image, 1), [255, 255, 127]);
}

#[test]
fn effects_apply_before_opacity_and_clipping() {
    let mut faded = raster("faded", 0, 1, json!([invert(IDS[0])]));
    faded["opacity"] = json!(0.5);
    let base = raster("base", 1, 1, json!([invert(IDS[0])]));
    let clipped = json!({
      "type":"vector","id":"tone","name":"Tone","visible":true,"opacity":1,"locked":false,
      "transform":{"x":1,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"multiply",
      "clipToBelow":true,"fill":{"type":"solid","opacity":1,"color":"#808080"},"stroke":null,
      "paths":[{"id":"box","closed":true,"segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":1,"y":0},
        {"type":"line","x":1,"y":1},{"type":"line","x":0,"y":1},{"type":"close"}]}]
    });
    let image = proof(&board(2, vec![faded, base, clipped]), &opaque());
    // Inverted [245, 155, 5] at half opacity over white.
    near(rgb(&image, 0), [250, 205, 130]);
    // Inverted, then multiplied by 128/255.
    near(rgb(&image, 1), [123, 78, 3]);
}

#[test]
fn effects_the_proof_cannot_reproduce_are_refused() {
    let refused = |effects: Value| {
        let doc = board(1, vec![raster("paint", 0, 1, effects)]);
        render(&crow(&doc, &opaque()), 0, &[], &[]).is_err()
    };
    assert!(!refused(json!([invert(IDS[0])])));
    assert!(!refused(json!([])));
    assert!(refused(json!([effect(
        IDS[0],
        json!({"kind":"blur","radius":2})
    )])));
    let mut disabled = effect(IDS[0], json!({"kind":"blur","radius":2}));
    disabled["enabled"] = json!(false);
    assert!(!refused(json!([disabled, invert(IDS[1])])));
    let mut half = invert(IDS[0]);
    half["opacity"] = json!(0.5);
    assert!(refused(json!([half])));
    assert!(refused(json!([invert("effect-1")])));
    assert!(refused(json!([invert(IDS[0]), invert(IDS[0])])));
    assert!(refused(json!(IDS.map(invert))));
    assert!(refused(json!({"id": IDS[0]})));

    // Effects on any other layer type stay unsupported.
    let group = json!({
      "type":"group","id":"panel","name":"Panel","visible":true,"opacity":1,"locked":false,
      "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "children":[raster("paint", 0, 1, Value::Null)],"effects":[invert(IDS[0])]
    });
    assert!(render(&crow(&board(1, vec![group]), &opaque()), 0, &[], &[]).is_err());
}
