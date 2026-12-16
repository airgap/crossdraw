//! Clipping runs (`clipToBelow`) in static illustration proofs, following the browser's
//! `compositeLayers`: the base renders alone, each clipped layer composites over the base's
//! opaque straight colors, and the result keeps only the base's coverage.
#![cfg(feature = "illustration")]

use crossdraw_color::Image;
use crossdraw_engine::illustration::render;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[derive(Serialize)]
struct Project<'a> {
    #[serde(flatten)]
    doc: &'a Value,
    #[serde(rename = "rasterChunks")]
    chunks: BTreeMap<&'a str, Pixels>,
}

#[derive(Serialize)]
struct Pixels {
    width: u32,
    height: u32,
    #[serde(with = "serde_bytes")]
    data: Vec<u8>,
}

fn crow(payload: Vec<u8>) -> Vec<u8> {
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

// A white 16 x 10 sRGB page holding `layers`.
fn page(layers: Vec<Value>) -> Value {
    json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":16,"height":10,
       "backgroundColor":"#ffffff","layers":layers}
    ]})
}

fn attempt(layers: Vec<Value>) -> Result<Vec<u8>, String> {
    let bytes = crow(rmp_serde::to_vec_named(&page(layers)).unwrap());
    render(&bytes, 0, &[], &[])
}

fn proof(layers: Vec<Value>) -> Result<Image, String> {
    Image::decode(&attempt(layers)?)
}

// A solid rectangle with whole-pixel edges, so its coverage is exact.
fn rect(id: &str, (x, y): (i32, i32), (w, h): (i32, i32), color: &str) -> Value {
    json!({
      "type":"vector","id":id,"name":id,"visible":true,"opacity":1,"locked":false,
      "transform":{"x":x,"y":y,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "fill":{"type":"solid","opacity":1,"color":color},"stroke":null,
      "paths":[{"id":format!("{id}-path"),"closed":true,"segments":[
        {"type":"move","x":0,"y":0},{"type":"line","x":w,"y":0},
        {"type":"line","x":w,"y":h},{"type":"line","x":0,"y":h},{"type":"close"}]}]
    })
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

// A vector mask showing only the rectangle at `at` of size `size`.
fn masked(mut layer: Value, at: (i32, i32), size: (i32, i32)) -> Value {
    layer["mask"] = rect("mask", at, size, "#ffffff");
    layer["maskType"] = json!("vector");
    layer
}

// The red panel every test clips to: x 2..8, y 2..6.
fn panel() -> Value {
    rect("panel", (2, 2), (6, 4), "#ff0000")
}

fn tone() -> Value {
    clipped(rect("tone", (0, 0), (16, 10), "#0000ff"))
}

fn check(image: &Image, marks: &[(u32, u32, [u8; 4])]) {
    for &(x, y, want) in marks {
        assert_eq!(image.sample(x, y), Some(&want[..]), "{x},{y}");
    }
}

// Rounding of partial alpha may differ by one between renderers.
fn near(image: &Image, x: u32, y: u32, want: [u8; 4]) {
    let got = image.sample(x, y).unwrap();
    for (g, w) in got.iter().zip(want) {
        assert!(g.abs_diff(w) <= 1, "{x},{y}: {got:?} vs {want:?}");
    }
}

#[test]
fn clipped_layers_show_only_inside_their_base() -> Result<(), String> {
    let image = proof(vec![
        panel(),
        clipped(rect("left", (0, 0), (5, 10), "#0000ff")),
        // Clips to the panel too, not to the clipped layer below it.
        clipped(rect("right", (6, 0), (10, 10), "#00ff00")),
        // The first unclipped layer ends the run and draws everywhere.
        rect("free", (12, 7), (2, 2), "#000000"),
    ])?;
    assert_eq!(image.dimensions(), (16, 10));
    #[rustfmt::skip]
    let marks = [
        (3, 3, BLUE), (5, 3, RED), (7, 5, GREEN),
        (1, 3, WHITE), (3, 1, WHITE), (3, 7, WHITE), (10, 3, WHITE), (7, 8, WHITE),
        (12, 7, BLACK), (13, 8, BLACK),
    ];
    check(&image, &marks);
    Ok(())
}

#[test]
fn clipped_colors_replace_the_base_color_but_keep_its_coverage() -> Result<(), String> {
    // The browser restores the base's alpha under the clipped colors, so a half-covered base
    // shows half blue over the page, not blue over half red.
    let mut faint = panel();
    faint["fill"]["opacity"] = json!(0.5);
    let image = proof(vec![faint, tone()])?;
    near(&image, 3, 3, [127, 127, 255, 255]);
    check(&image, &[(1, 1, WHITE), (9, 3, WHITE)]);
    // A translucent clipped layer blends with the base's own color.
    let mut half = tone();
    half["opacity"] = json!(0.5);
    let image = proof(vec![panel(), half])?;
    near(&image, 3, 3, [127, 0, 128, 255]);
    check(&image, &[(1, 1, WHITE)]);
    // The base's opacity applies once, to the clipped result.
    let mut faded = panel();
    faded["opacity"] = json!(0.5);
    let image = proof(vec![faded, tone()])?;
    near(&image, 3, 3, [127, 127, 255, 255]);
    check(&image, &[(1, 1, WHITE)]);
    Ok(())
}

#[test]
fn hidden_transparent_and_missing_bases_hide_their_run() -> Result<(), String> {
    let mut hidden = panel();
    hidden["visible"] = json!(false);
    let mut clear = panel();
    clear["opacity"] = json!(0);
    let mut multiply = tone();
    multiply["blendMode"] = json!("multiply");
    for base in [hidden, clear] {
        // Like other hidden layers, a hidden run is skipped before its compositing is checked.
        for run in [tone(), multiply.clone()] {
            let image = proof(vec![base.clone(), run])?;
            check(&image, &[(3, 3, WHITE), (0, 0, WHITE), (12, 8, WHITE)]);
        }
    }
    // A hidden clipped layer leaves its base as it was.
    let mut quiet = multiply.clone();
    quiet["visible"] = json!(false);
    let image = proof(vec![panel(), quiet])?;
    check(&image, &[(3, 3, RED), (1, 1, WHITE)]);
    // Clipped layers with nothing below them in their own list never draw.
    let more = clipped(rect("more", (0, 0), (4, 4), "#00ff00"));
    let image = proof(vec![tone(), more, panel()])?;
    check(&image, &[(3, 3, RED), (0, 0, WHITE), (10, 8, WHITE)]);
    let image = proof(vec![panel(), group("frame", (0, 0), vec![tone(), panel()])])?;
    check(&image, &[(3, 3, RED), (0, 0, WHITE)]);
    Ok(())
}

#[test]
fn direct_blending_uses_the_fill_as_the_stroke_backdrop() -> Result<(), String> {
    let mut box_layer = rect("outline", (2, 2), (10, 6), "#0000ff");
    box_layer["blendMode"] = json!("multiply");
    box_layer["stroke"] = json!({"color":"#ff0000","width":4,"opacity":1,"position":"center","linecap":"butt","linejoin":"round"});
    check(
        &proof(vec![box_layer.clone()])?,
        &[(1, 5, RED), (3, 5, BLACK), (6, 5, BLUE)],
    );
    let isolated = masked(box_layer, (0, 0), (16, 10));
    check(
        &proof(vec![isolated])?,
        &[(1, 5, RED), (3, 5, RED), (6, 5, BLUE)],
    );
    Ok(())
}

#[test]
fn blended_clips_and_groups_use_their_own_backdrop() -> Result<(), String> {
    for (mode, expected) in [
        ("multiply", BLACK),
        ("screen", [255, 0, 255, 255]),
        ("darken", BLACK),
        ("lighten", [255, 0, 255, 255]),
    ] {
        let mut top = tone();
        top["blendMode"] = json!(mode);
        check(
            &proof(vec![panel(), top.clone()])?,
            &[(3, 3, expected), (0, 0, WHITE)],
        );
        top["clipToBelow"] = json!(false);
        let isolated = group("ink", (0, 0), vec![top.clone()]);
        check(&proof(vec![panel(), isolated])?, &[(3, 3, BLUE)]);
        top["blendMode"] = json!("normal");
        let mut blended = group("ink", (0, 0), vec![top]);
        blended["blendMode"] = json!(mode);
        check(&proof(vec![panel(), blended.clone()])?, &[(3, 3, expected)]);
        let masked = masked(blended, (2, 2), (2, 2));
        check(
            &proof(vec![panel(), masked])?,
            &[(3, 3, expected), (5, 3, RED), (0, 0, WHITE)],
        );
    }
    Ok(())
}

#[test]
fn unsupported_clipped_layers_still_refuse_proof() {
    let mut overlay = tone();
    overlay["blendMode"] = json!("overlay");
    let mut styled = tone();
    styled["effects"] = json!([{"type":"shadow"}]);
    let mut scaled = tone();
    scaled["transform"]["scaleX"] = json!(2);
    let mut alpha = masked(tone(), (0, 0), (4, 4));
    alpha["maskType"] = json!("alpha");
    for run in [overlay, styled, scaled, alpha] {
        assert!(attempt(vec![panel(), run.clone()]).is_err(), "{run}");
    }
    for flag in [json!("yes"), json!(1), json!({})] {
        let mut odd = tone();
        odd["clipToBelow"] = flag.clone();
        assert!(attempt(vec![panel(), odd]).is_err(), "{flag}");
    }
    for flag in [json!(false), Value::Null] {
        let mut plain = tone();
        plain["clipToBelow"] = flag.clone();
        assert!(attempt(vec![panel(), plain]).is_ok(), "{flag}");
    }
}

#[test]
fn group_bases_and_clipped_groups_keep_browser_nesting() -> Result<(), String> {
    // Clipped layers belong to the base's parent, so the group's offset does not move them.
    let base = group(
        "frame",
        (4, 2),
        vec![rect("fill", (0, 0), (4, 4), "#ff0000")],
    );
    let image = proof(vec![
        base,
        clipped(rect("tone", (6, 0), (10, 10), "#0000ff")),
    ])?;
    #[rustfmt::skip]
    let marks = [
        (5, 3, RED), (7, 3, BLUE), (7, 5, BLUE),
        (10, 3, WHITE), (5, 1, WHITE), (3, 3, WHITE),
    ];
    check(&image, &marks);
    // A clipped group renders alone first: its overlapping children show once at half opacity.
    let mut layered = clipped(group(
        "tones",
        (0, 0),
        vec![tone(), rect("again", (0, 0), (16, 10), "#0000ff")],
    ));
    layered["children"][0]["clipToBelow"] = json!(false);
    layered["opacity"] = json!(0.5);
    let image = proof(vec![panel(), layered])?;
    near(&image, 3, 3, [127, 0, 128, 255]);
    check(&image, &[(1, 1, WHITE)]);
    // A run inside a group clips there, then the group composites with its own opacity.
    let mut faded = group("frame", (0, 0), vec![panel(), tone()]);
    faded["opacity"] = json!(0.5);
    let image = proof(vec![faded])?;
    near(&image, 3, 3, [127, 127, 255, 255]);
    check(&image, &[(0, 0, WHITE), (9, 7, WHITE)]);
    Ok(())
}

#[test]
fn base_masks_follow_the_run_and_clipped_masks_stay_their_own() -> Result<(), String> {
    let image = proof(vec![masked(panel(), (0, 0), (5, 10)), tone()])?;
    check(&image, &[(3, 3, BLUE), (6, 3, WHITE), (1, 3, WHITE)]);
    let image = proof(vec![panel(), masked(tone(), (0, 0), (5, 10))])?;
    check(&image, &[(3, 3, BLUE), (6, 3, RED), (1, 3, WHITE)]);
    // A hidden mask leaves the base whole.
    let mut open = masked(panel(), (0, 0), (5, 10));
    open["mask"]["visible"] = json!(false);
    let image = proof(vec![open, tone()])?;
    check(&image, &[(3, 3, BLUE), (6, 3, BLUE), (1, 3, WHITE)]);
    Ok(())
}

#[test]
fn pattern_tones_blend_over_their_panel() -> Result<(), String> {
    let layers = vec![
        panel(),
        json!({
          "type":"fill","id":"dots","name":"Dots","visible":true,"opacity":1,"locked":false,
          "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
          "fillType":"pattern","patternImageId":"tone","clipToBelow":true
        }),
    ];
    // One straight half-transparent blue texel tiles the whole page.
    let chunks = BTreeMap::from([(
        "tone",
        Pixels {
            width: 1,
            height: 1,
            data: vec![0, 0, 255, 128],
        },
    )]);
    let doc = page(layers);
    let bytes = crow(rmp_serde::to_vec_named(&Project { doc: &doc, chunks }).unwrap());
    let image = Image::decode(&render(&bytes, 0, &[], &[])?)?;
    near(&image, 3, 3, [127, 0, 128, 255]);
    check(&image, &[(1, 1, WHITE), (12, 8, WHITE)]);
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
    // Each clipping base is one more nested isolated buffer.
    let image = proof(nest(3))?;
    check(&image, &[(3, 3, BLUE), (0, 0, WHITE)]);
    assert_eq!(attempt(nest(4)).unwrap_err(), "depth limit exceeded");
    // Empty groups keep the MessagePack tree shallow enough to reach the compositor.
    let mut nested = vec![
        group("base", (0, 0), vec![]),
        clipped(group("clip", (0, 0), vec![])),
    ];
    for level in 0..4 {
        nested = vec![group(&format!("shallow-{level}"), (0, 0), nested)];
    }
    let error = attempt(nested).unwrap_err();
    assert!(error.contains("compositing limits"), "{error}");
    // The base buffer and the clip each take one of the 64 full-canvas passes.
    let runs = |count: usize| {
        (0..count)
            .flat_map(|_| [panel(), tone()])
            .collect::<Vec<_>>()
    };
    let image = proof(runs(32))?;
    check(&image, &[(3, 3, BLUE), (0, 0, WHITE)]);
    let error = attempt(runs(33)).unwrap_err();
    assert!(error.contains("compositing limits"), "{error}");
    Ok(())
}
