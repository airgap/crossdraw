#![recursion_limit = "256"]
//! Moving nested layers through `LayerVisibility`, as the web move tool and arrow nudge
//! rewrite only the target layer's own `transform.x` and `transform.y`.
use crossdraw_engine::{list_visibility_layers, LayerVisibility};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const LOCKED: &str = "The layer or an enclosing group is locked";
const TIMELINE: &str = "Visibility editing supports static boards only";
const NO_TRANSFORM: &str = "Layer has no numeric transform x and y within ±65536";
const ARRANGED: &str = "Auto-layout positions this layer in the web editor";
const RANGE: &str = "Moves must be finite and keep the layer within ±65536";
const LEAF: &[&str] = &["panel", "inner", "v"];

#[derive(Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    doc: Value,
    #[serde(rename = "rasterChunks")]
    chunks: BTreeMap<String, Pixels>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pixels {
    width: u32,
    height: u32,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

fn pixels() -> Pixels {
    Pixels {
        width: 2,
        height: 1,
        data: vec![1, 2, 3, 4, 5, 6, 7, 8],
    }
}

fn file(doc: &Value) -> Vec<u8> {
    let saved = Saved {
        doc: doc.clone(),
        chunks: BTreeMap::from([("chunk".to_owned(), pixels())]),
    };
    let payload = rmp_serde::to_vec_named(&saved).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

fn open(bytes: &[u8]) -> Saved {
    assert_eq!(bytes[12..16], ((bytes.len() - 16) as u32).to_le_bytes());
    rmp_serde::from_slice(&bytes[16..]).unwrap()
}

fn p(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|&id| id.to_owned()).collect()
}

fn t(x: Value, y: Value) -> Value {
    json!({"x":x,"y":y,"scaleX":1,"scaleY":1,"rotation":0})
}

// A masked, anchored group holding an untransformed group (a rotated, scaled vector with
// an unknown transform field, and a text layer) and a raster; a locked fill; an auto-layout
// stack; a layer without a transform; a second board reusing nothing; an animated board.
fn base() -> Value {
    json!({"id":"doc","metadata":{"title":"Move"},"future":{"keep":[1,2.5,"x"]},
        "artboards":[
            {"id":"board","name":"Page","x":-40,"y":30,"width":2,"height":1,"layers":[
                {"id":"panel","type":"group","name":"Panel","visible":true,"locked":false,
                    "opacity":1,"blendMode":"normal","extension":{"opaque":[1,2]},
                    "transform":{"x":10,"y":20,"scaleX":1,"scaleY":1,"rotation":0,
                        "anchorX":0.25,"anchorY":0.75},
                    "mask":{"id":"pm","type":"vector","name":"Mask","visible":true,
                        "locked":false,"transform":t(json!(3),json!(4)),"paths":[]},
                    "children":[
                        {"id":"inner","type":"group","name":"Inner","visible":false,
                            "locked":false,"transform":t(json!(0),json!(0)),"children":[
                            {"id":"v","type":"vector","name":"Ink","visible":true,
                                "locked":false,"opacity":0.5,"paths":[],"unknown":{"a":1},
                                "transform":{"x":1.5,"y":-2,"scaleX":2,"scaleY":1,
                                    "rotation":30,"skewX":0.25,"future":"keep"}},
                            {"id":"h","type":"text","name":"Note","visible":false,
                                "locked":false,"text":"Hi","transform":t(json!(5.0),json!(-7))}]},
                        {"id":"paint","type":"raster","name":"Paint","visible":true,
                            "locked":false,"imageChunkId":"chunk","width":2,"height":1,
                            "transform":t(json!(0),json!(0))}]},
                {"id":"bg","type":"fill","name":"Back","visible":true,"locked":true,
                    "transform":t(json!(0),json!(0))},
                {"id":"stack","type":"group","name":"Stack","visible":true,"locked":false,
                    "transform":t(json!(0),json!(0)),
                    "autoLayout":{"direction":"horizontal","gap":4,"paddingTop":0,
                        "paddingRight":0,"paddingBottom":0,"paddingLeft":0},
                    "children":[
                        {"id":"cell","type":"group","name":"Cell","visible":true,
                            "locked":false,"transform":t(json!(0),json!(0)),"children":[
                            {"id":"dot","type":"vector","name":"Dot","visible":true,
                                "locked":false,"paths":[],"transform":t(json!(1),json!(1))}]}]},
                {"id":"bare","type":"vector","name":"Bare","visible":true,"locked":false,
                    "paths":[]},
                {"id":"far","type":"vector","name":"Far","visible":true,"locked":false,
                    "paths":[],"transform":t(json!(70000),json!(0))}]},
            {"id":"second","name":"Cover","layers":[
                {"id":"c","type":"vector","name":"Cover ink","visible":true,"locked":false,
                    "paths":[],"transform":t(json!(100),json!(100))}]},
            {"id":"anim","name":"Anim","animation":{"frames":[]},"layers":[
                {"id":"a","type":"vector","name":"A","visible":true,"locked":false,
                    "paths":[],"transform":t(json!(0),json!(0))}]}]})
}

fn panel(d: &mut Value) -> &mut Value {
    &mut d["artboards"][0]["layers"][0]
}

fn leaf(d: &mut Value) -> &mut Value {
    &mut panel(d)["children"][0]["children"][0]
}

#[test]
fn nested_move_rewrites_only_its_coordinates_and_round_trips_history() {
    let bytes = file(&base());
    let listed = list_visibility_layers(&bytes).unwrap();
    let mut v = LayerVisibility::open(&bytes).unwrap();
    assert_eq!(v.position("board", &p(LEAF)), Ok(Some([1.5, -2.])));
    assert!(!v.can_undo() && !v.is_modified());

    assert_eq!(v.translate("board", &p(LEAF), 2.5, 3.), Ok(true));
    assert_eq!(v.position("board", &p(LEAF)), Ok(Some([4., 1.])));
    assert!(v.is_modified() && v.can_undo() && !v.can_redo());
    assert_eq!(v.history_target(false).unwrap().path, p(LEAF));

    let out = v.save().unwrap();
    let saved = open(&out);
    let mut expected = base();
    // Integral results use integer markers, as msgpackr writes them.
    leaf(&mut expected)["transform"]["x"] = json!(4);
    leaf(&mut expected)["transform"]["y"] = json!(1);
    assert_eq!(saved.doc, expected);
    assert!(
        saved.doc["artboards"][0]["layers"][0]["children"][0]["children"][0]["transform"]["x"]
            .is_u64()
    );
    assert_eq!(
        saved.chunks,
        BTreeMap::from([("chunk".to_owned(), pixels())])
    );
    // A 1.5 float64 became a one-byte integer; -2 and 1 are both one byte.
    assert_eq!(out.len() + 8, bytes.len());
    // The listing, visibility and other values are unchanged.
    assert_eq!(list_visibility_layers(&out).unwrap(), listed);

    let cold = LayerVisibility::open(&out).unwrap();
    assert_eq!(cold.position("board", &p(LEAF)), Ok(Some([4., 1.])));
    assert_eq!(cold.save().unwrap(), out);

    assert!(v.undo() && !v.undo());
    assert!(!v.is_modified() && v.can_redo());
    assert_eq!(v.history_target(true).unwrap().path, p(LEAF));
    assert_eq!(v.position("board", &p(LEAF)), Ok(Some([1.5, -2.])));
    assert_eq!(v.save().unwrap(), bytes);
    assert!(v.redo() && !v.redo());
    assert_eq!(v.save().unwrap(), out);
}

#[test]
fn moving_a_group_keeps_its_children_mask_anchor_and_siblings() {
    let bytes = file(&base());
    let mut v = LayerVisibility::open(&bytes).unwrap();
    assert_eq!(v.translate("board", &p(&["panel"]), -10., 0.25), Ok(true));
    let out = v.save().unwrap();
    let mut expected = base();
    panel(&mut expected)["transform"]["x"] = json!(0);
    panel(&mut expected)["transform"]["y"] = json!(20.25);
    let doc = open(&out).doc;
    assert_eq!(doc, expected);
    let group = &doc["artboards"][0]["layers"][0];
    assert_eq!(group["mask"]["transform"], t(json!(3), json!(4)));
    assert_eq!(
        (
            &group["transform"]["anchorX"],
            &group["transform"]["anchorY"]
        ),
        (&json!(0.25), &json!(0.75))
    );
    assert_eq!(
        group["children"],
        base()["artboards"][0]["layers"][0]["children"]
    );
    // The board origin is not a layer coordinate.
    assert_eq!(
        (&doc["artboards"][0]["x"], &doc["artboards"][0]["y"]),
        (&json!(-40), &json!(30))
    );
    // x stays a one-byte integer; y grows from one byte to a nine-byte float64.
    assert_eq!(out.len(), bytes.len() + 8);
    // Children keep their own positions; the renderer offsets them by the group.
    assert_eq!(v.position("board", &p(LEAF)), Ok(Some([1.5, -2.])));

    // A nested group inside an auto-layout child is not arranged itself.
    assert_eq!(
        v.translate("board", &p(&["stack", "cell", "dot"]), 2., 0.),
        Ok(true)
    );
    assert_eq!(v.translate("board", &p(&["stack"]), 0., 3.), Ok(true));
    let both = open(&v.save().unwrap()).doc;
    expected["artboards"][0]["layers"][2]["children"][0]["children"][0]["transform"]["x"] =
        json!(3);
    expected["artboards"][0]["layers"][2]["transform"]["y"] = json!(3);
    assert_eq!(both, expected);
    assert!(v.undo() && v.undo() && v.undo() && !v.undo());
    assert_eq!(v.save().unwrap(), bytes);
}

#[test]
fn moving_back_restores_the_original_encodings() {
    let bytes = file(&base());
    let mut v = LayerVisibility::open(&bytes).unwrap();
    let note = p(&["panel", "inner", "h"]);
    // 5.0 is stored as a float64; an integer marker would be equivalent but not identical.
    assert_eq!(v.position("board", &note), Ok(Some([5., -7.])));
    assert_eq!(v.translate("board", &note, 1., 0.5), Ok(true));
    assert_eq!(v.translate("board", &note, -1., 0.), Ok(true));
    let half = open(&v.save().unwrap()).doc;
    let mut expected = base();
    panel(&mut expected)["children"][0]["children"][1]["transform"]["y"] = json!(-6.5);
    assert_eq!(half, expected);
    assert_eq!(v.translate("board", &note, 0., -0.5), Ok(true));
    assert!(!v.is_modified() && v.can_undo());
    assert_eq!(v.save().unwrap(), bytes);
}

#[test]
fn opposite_nudges_preserve_decimal_positions_and_the_saved_encoding() {
    let mut doc = base();
    leaf(&mut doc)["transform"] = t(json!(0.1), json!(-0.7));
    let bytes = file(&doc);
    let mut v = LayerVisibility::open(&bytes).unwrap();
    let path = p(LEAF);
    for (dx, dy) in [(1., -10.), (10., -1.), (-1., 10.), (-10., 1.)] {
        assert!(v.translate("board", &path, dx, dy).unwrap());
    }
    assert!(!v.is_modified());
    assert_eq!(v.save().unwrap(), bytes);
    assert!(v.undo());
    assert_eq!(v.position("board", &path), Ok(Some([10.1, -1.7])));
    assert!(v.redo());
    assert_eq!(v.save().unwrap(), bytes);
    assert!(v.translate("board", &path, 0.125, 0.).unwrap());
    assert!(v.translate("board", &path, 1., 0.).unwrap());
    assert_eq!(v.position("board", &path), Ok(Some([1.225, -0.7])));
}

#[test]
fn zero_and_vanishing_moves_leave_history_untouched() {
    let bytes = file(&base());
    let mut v = LayerVisibility::open(&bytes).unwrap();
    assert_eq!(v.translate("board", &p(&["panel"]), 0., 0.), Ok(false));
    assert_eq!(v.translate("board", &p(&["panel"]), 1e-20, -0.), Ok(false));
    assert!(!v.can_undo() && !v.is_modified());
    assert_eq!(v.save().unwrap(), bytes);
}

#[test]
fn locked_arranged_animated_untransformed_and_out_of_range_moves_are_refused() {
    let bytes = file(&base());
    let mut v = LayerVisibility::open(&bytes).unwrap();
    // A pending redo must survive every refusal.
    assert_eq!(v.set_visible("second", &p(&["c"]), false), Ok(true));
    assert!(v.undo() && v.can_redo());

    let cases: &[(&str, &[&str], f64, f64, &str)] = &[
        ("board", &["bg"], 1., 0., LOCKED),
        ("anim", &["a"], 1., 0., TIMELINE),
        ("board", &["stack", "cell"], 1., 0., ARRANGED),
        ("board", &["bare"], 1., 0., NO_TRANSFORM),
        ("board", &["far"], -1., 0., NO_TRANSFORM),
        ("board", LEAF, 65_536., 0., RANGE),
        ("board", LEAF, 0., -65_535., RANGE),
        ("board", LEAF, f64::NAN, 0., RANGE),
        ("board", LEAF, 0., f64::INFINITY, RANGE),
        ("board", LEAF, f64::NEG_INFINITY, f64::INFINITY, RANGE),
    ];
    for &(board, path, dx, dy, reason) in cases {
        assert_eq!(
            v.translate(board, &p(path), dx, dy).err().as_deref(),
            Some(reason),
            "{board} {path:?} {dx} {dy}"
        );
    }
    assert_eq!(v.position("board", &p(&["bare"])), Ok(None));
    assert_eq!(v.position("board", &p(&["far"])), Ok(None));
    assert_eq!(
        v.position("board", &p(&["bg"])).err().as_deref(),
        Some(LOCKED)
    );
    assert_eq!(v.can_translate("board", &p(&["stack", "cell"])), Ok(false));
    assert_eq!(v.can_translate("board", &p(&["bare"])), Ok(false));
    assert_eq!(v.can_translate("board", &p(LEAF)), Ok(true));
    assert_eq!(
        v.can_translate("board", &p(&["bg"])).err().as_deref(),
        Some(LOCKED)
    );
    assert_eq!(
        v.position("board", &p(&["stack", "cell"])),
        Ok(Some([0., 0.]))
    );
    assert!(!v.can_undo() && v.can_redo() && !v.is_modified());
    assert_eq!(v.save().unwrap(), bytes);

    // Both range ends are inclusive.
    assert_eq!(v.translate("board", &p(LEAF), 65_534.5, 65_538.), Ok(true));
    assert_eq!(v.position("board", &p(LEAF)), Ok(Some([65_536., 65_536.])));
    assert_eq!(
        v.translate("board", &p(LEAF), -131_072., -131_072.),
        Ok(true)
    );
    assert_eq!(
        v.position("board", &p(LEAF)),
        Ok(Some([-65_536., -65_536.]))
    );
    let out = v.save().unwrap();
    let mut expected = base();
    leaf(&mut expected)["transform"]["x"] = json!(-65_536);
    leaf(&mut expected)["transform"]["y"] = json!(-65_536);
    assert_eq!(open(&out).doc, expected);
}

#[test]
fn moves_share_history_with_visibility_opacity_and_blend_edits() {
    let bytes = file(&base());
    let mut v = LayerVisibility::open(&bytes).unwrap();
    let cover = p(&["c"]);
    assert_eq!(v.set_visible("board", &p(LEAF), false), Ok(true));
    assert_eq!(v.translate("board", &p(LEAF), -0.5, 0.), Ok(true));
    assert_eq!(v.set_opacity("board", &p(LEAF), 0.75), Ok(true));
    assert_eq!(v.translate("second", &cover, 0., -100.), Ok(true));
    assert_eq!(
        v.set_blend_mode("board", &p(&["panel"]), crossdraw_engine::Blend::Screen),
        Ok(true)
    );
    let all = v.save().unwrap();
    let mut expected = base();
    leaf(&mut expected)["visible"] = json!(false);
    leaf(&mut expected)["transform"]["x"] = json!(1);
    leaf(&mut expected)["opacity"] = json!(0.75);
    expected["artboards"][1]["layers"][0]["transform"]["y"] = json!(0);
    panel(&mut expected)["blendMode"] = json!("screen");
    assert_eq!(open(&all).doc, expected);

    // Undo walks back blend, the cover move, opacity, then the leaf move.
    assert!(v.undo());
    assert_eq!(v.history_target(false).unwrap().path, cover);
    assert!(v.undo());
    assert_eq!(v.position("second", &cover), Ok(Some([100., 100.])));
    assert!(v.undo());
    assert_eq!(v.history_target(false).unwrap().path, p(LEAF));
    assert!(v.undo());
    assert_eq!(v.position("board", &p(LEAF)), Ok(Some([1.5, -2.])));
    assert_eq!(v.visible("board", &p(LEAF)), Ok(false));
    assert!(v.undo() && !v.undo() && !v.is_modified());
    assert_eq!(v.save().unwrap(), bytes);
    while v.redo() {}
    assert_eq!(v.save().unwrap(), all);

    // A new edit after undo drops the redo branch.
    assert!(v.undo() && v.undo());
    assert_eq!(
        v.translate("board", &p(&["panel", "paint"]), 1., 1.),
        Ok(true)
    );
    assert!(!v.can_redo());
    expected["artboards"][1]["layers"][0]["transform"]["y"] = json!(100);
    panel(&mut expected)["blendMode"] = json!("normal");
    panel(&mut expected)["children"][1]["transform"] = t(json!(1), json!(1));
    assert_eq!(open(&v.save().unwrap()).doc, expected);
}

#[test]
fn move_history_is_bounded_and_drops_the_oldest_step() {
    let bytes = file(&base());
    let mut v = LayerVisibility::open(&bytes).unwrap();
    let cover = p(&["c"]);
    for _ in 0..=1024 {
        assert_eq!(v.translate("second", &cover, 1., 0.), Ok(true));
    }
    assert_eq!(v.position("second", &cover), Ok(Some([1125., 100.])));
    let mut undone = 0;
    while v.undo() {
        undone += 1;
    }
    assert_eq!(undone, 1024);
    // The first move fell out of history and remains.
    assert_eq!(v.position("second", &cover), Ok(Some([101., 100.])));
    assert!(v.is_modified());
    let mut expected = base();
    expected["artboards"][1]["layers"][0]["transform"]["x"] = json!(101);
    assert_eq!(open(&v.save().unwrap()).doc, expected);
    let mut redone = 0;
    while v.redo() {
        redone += 1;
    }
    assert_eq!(redone, 1024);
    assert_eq!(v.position("second", &cover), Ok(Some([1125., 100.])));
}
