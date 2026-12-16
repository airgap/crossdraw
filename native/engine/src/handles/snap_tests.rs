//! Snapping cubic handles to guides, grid and artboard edges, as the web `snapPoint` does.
use super::*;
use crate::checked::{Chunk, Project};
use serde_json::json;
use std::collections::BTreeMap;

const RGBA: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

fn file(document: Value) -> Vec<u8> {
    let chunk = Chunk {
        width: 2,
        height: 1,
        data: &RGBA,
    };
    let chunks = BTreeMap::from([("chunk", chunk)]);
    crate::crow::write(&Project { document, chunks }).unwrap()
}

// The artboard sits at (100, 50), 200 by 100, and the vector layer is translated by
// (10, 20), so layer (0, 0) is document (110, 70). Guides are artboard-relative:
// vertical at document x 140.5 and 195, horizontal at document y 80.
fn doc() -> Value {
    let vector = json!({"id":"v","type":"vector","name":"Curve","visible":true,"locked":false,
        "transform":{"x":10,"y":20,"scaleX":1,"scaleY":1,"rotation":0,"anchorX":0.5,"anchorY":0.5},
        "paths":[{"id":"p","closed":false,"segments":[
            {"type":"move","x":0,"y":0},
            {"type":"cubic","cp1x":1.5,"cp1y":2,"cp2x":3,"cp2y":4.25,"x":10,"y":12,
                "unknown":"keep"}]}],
        "fill":null,"stroke":{"width":2,"color":"#000000"}});
    json!({"id":"doc","future":{"keep":[1,2.5,"x"]},
        "artboards":[{"id":"board","name":"Page","x":100,"y":50,"width":200,"height":100,
            "guides":{"horizontal":[30],"vertical":[40.5,95]},
            "layers":[
                {"id":"panel","type":"group","name":"Panel","locked":false,
                    "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0,"skewX":0},
                    "children":[vector]},
                {"id":"paint","type":"raster","locked":true,"imageChunkId":"chunk",
                    "width":2,"height":1}]}]})
}

fn board(d: &mut Value) -> &mut Value {
    &mut d["artboards"][0]
}

fn group(d: &mut Value) -> &mut Value {
    &mut board(d)["layers"][0]
}

fn layer(d: &mut Value) -> &mut Value {
    &mut group(d)["children"][0]
}

fn cubic(d: &mut Value) -> &mut Value {
    &mut layer(d)["paths"][0]["segments"][1]
}

fn open(bytes: &[u8]) -> CubicHandles {
    CubicHandles::open(bytes, "board", "v", "p", 1).unwrap()
}

// Guides and artboard on, grid and pixel off, 5 screen pixels at 100%.
fn on() -> SnapOptions {
    SnapOptions {
        enabled: true,
        guides: true,
        grid: false,
        show_grid: false,
        artboard: true,
        pixel: false,
        grid_size: 8.,
        threshold: 5.,
        zoom: 1.,
    }
}

fn only_grid() -> SnapOptions {
    SnapOptions {
        guides: false,
        artboard: false,
        grid: true,
        show_grid: true,
        ..on()
    }
}

fn hit(vertical: Option<f64>, horizontal: Option<f64>) -> Result<Snapped, String> {
    Ok(Snapped {
        moved: true,
        vertical,
        horizontal,
    })
}

#[test]
fn guides_snap_within_the_zoom_scaled_tolerance() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    // Document (143, 83) is 2.5 and 3 from the guides.
    assert_eq!(
        h.snap(Handle::Control1, 33., 13., &on()),
        hit(Some(140.5), Some(80.))
    );
    assert_eq!(h.point(Handle::Control1), [30.5, 10.]);

    // At 400% the same 5 pixels are 1.25 units, so nothing is in reach.
    let near = SnapOptions { zoom: 4., ..on() };
    assert_eq!(h.snap(Handle::Control1, 33., 13., &near), hit(None, None));
    assert_eq!(h.point(Handle::Control1), [33., 13.]);

    // Exactly the tolerance away does not snap.
    assert_eq!(h.snap(Handle::Control1, 35.5, 15., &on()), hit(None, None));
    assert_eq!(h.point(Handle::Control1), [35.5, 15.]);

    // At 50% the reach is 10 units: document (148, 72) is 7.5 and 8 away.
    let far = SnapOptions { zoom: 0.5, ..on() };
    assert_eq!(
        h.snap(Handle::Control1, 38., 2., &far),
        hit(Some(140.5), Some(80.))
    );
    assert_eq!(h.point(Handle::Control1), [30.5, 10.]);
    // Other points keep their source values.
    assert_eq!(h.point(Handle::Control2), [3., 4.25]);
    assert_eq!(h.point(Handle::Anchor), [10., 12.]);
}

#[test]
fn nearest_target_wins_and_ties_keep_the_web_order() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    // Layer y 0 is document 70, out of reach of every horizontal target.
    // Document 197: guide 195 is 2 away, the artboard centre 200 is 3.
    assert_eq!(
        h.snap(Handle::Control2, 87., 0., &on()),
        hit(Some(195.), None)
    );
    assert_eq!(h.point(Handle::Control2), [85., 0.]);
    // Document 197.5 ties; guides come first, and the point is already there.
    assert_eq!(
        h.snap(Handle::Control2, 87.5, 0., &on()),
        Ok(Snapped {
            moved: false,
            vertical: Some(195.),
            horizontal: None
        })
    );
    // Document 198: the centre is nearer.
    assert_eq!(
        h.snap(Handle::Control2, 88., 0., &on()),
        hit(Some(200.), None)
    );
    assert_eq!(h.point(Handle::Control2), [90., 0.]);
    // Two moves, the tie made no history.
    assert!(h.undo() && h.undo() && !h.undo());
    assert_eq!(h.point(Handle::Control2), [3., 4.25]);
}

#[test]
fn grid_snaps_from_the_artboard_origin_only_when_shown() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    // Document (113, 72) rounds to grid (116, 74).
    assert_eq!(
        h.snap(Handle::Anchor, 3., 2., &only_grid()),
        hit(Some(116.), Some(74.))
    );
    assert_eq!(h.point(Handle::Anchor), [6., 4.]);

    let hidden = SnapOptions {
        show_grid: false,
        ..only_grid()
    };
    assert_eq!(h.snap(Handle::Anchor, 3., 2., &hidden), hit(None, None));
    assert_eq!(h.point(Handle::Anchor), [3., 2.]);

    // Document 96 is half a cell left of the origin. Math.round(-0.5) is 0, so the
    // line is 100; f64::round would pick 92, which is just as near.
    assert_eq!(
        h.snap(Handle::Anchor, -14., 0., &only_grid()),
        hit(Some(100.), Some(74.))
    );
    assert_eq!(h.point(Handle::Anchor), [-10., 4.]);

    // A coarse grid line out of reach leaves the point where it was put.
    let coarse = SnapOptions {
        grid_size: 32.,
        ..only_grid()
    };
    assert_eq!(h.snap(Handle::Anchor, 3., 2., &coarse), hit(None, None));
    assert_eq!(h.point(Handle::Anchor), [3., 2.]);
}

#[test]
fn artboard_edges_and_centre_snap() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    let edges = SnapOptions {
        guides: false,
        ..on()
    };
    for ((x, y), lines, point) in [
        ((-12., 78.), (100., 150.), [-10., 80.]),
        ((92., 33.), (200., 100.), [90., 30.]),
        ((188., -24.), (300., 50.), [190., -20.]),
    ] {
        assert_eq!(
            h.snap(Handle::Control1, x, y, &edges),
            hit(Some(lines.0), Some(lines.1))
        );
        assert_eq!(h.point(Handle::Control1), point);
    }
}

#[test]
fn pixel_snapping_rounds_document_positions_like_math_round() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    let pixel = SnapOptions {
        guides: false,
        artboard: false,
        pixel: true,
        ..on()
    };
    assert_eq!(
        h.snap(Handle::Control1, 3.4, 2.5, &pixel),
        hit(Some(113.), Some(73.))
    );
    assert_eq!(h.point(Handle::Control1), [3., 3.]);
    // Document (-2.5, -2.5) rounds up to -2, not away from zero.
    assert_eq!(
        h.snap(Handle::Control1, -112.5, -72.5, &pixel),
        hit(Some(-2.), Some(-2.))
    );
    assert_eq!(h.point(Handle::Control1), [-112., -72.]);
    // Pixel rounding applies after a guide snap.
    let both = SnapOptions {
        pixel: true,
        ..on()
    };
    assert_eq!(
        h.snap(Handle::Control1, 33., 13., &both),
        hit(Some(141.), Some(80.))
    );
    assert_eq!(h.point(Handle::Control1), [31., 10.]);
}

#[test]
fn disabled_snapping_moves_exactly_and_needs_no_placement() {
    let mut d = doc();
    layer(&mut d)["transform"]["rotation"] = json!(30);
    let bytes = file(d.clone());
    let mut h = open(&bytes);
    let disabled = SnapOptions {
        enabled: false,
        zoom: 0.,
        threshold: f64::NAN,
        grid_size: 0.,
        ..on()
    };
    assert_eq!(
        h.snap(Handle::Control1, 33.25, 13.5, &disabled),
        hit(None, None)
    );
    assert_eq!(h.point(Handle::Control1), [33.25, 13.5]);
    // Enabled with every target off, or a grid that is not shown, also moves exactly.
    let idle = SnapOptions {
        enabled: true,
        guides: false,
        artboard: false,
        grid: true,
        show_grid: false,
        ..disabled
    };
    assert_eq!(h.snap(Handle::Anchor, 40., 41., &idle), hit(None, None));
    assert_eq!(h.point(Handle::Anchor), [40., 41.]);

    // The rotation, and everything but the moved coordinates, is saved unchanged.
    let out = h.save().unwrap();
    cubic(&mut d)["cp1x"] = json!(33.25);
    cubic(&mut d)["cp1y"] = json!(13.5);
    cubic(&mut d)["x"] = json!(40);
    cubic(&mut d)["y"] = json!(41);
    assert_eq!(checked::read(&out[16..]).unwrap().document, d);
    assert!(h.undo() && h.undo() && !h.undo());
    assert_eq!(h.save().unwrap(), bytes);
}

#[test]
fn guides_are_optional_and_only_checked_when_used() {
    let edges = SnapOptions {
        guides: false,
        ..on()
    };
    // Without guides, artboard snapping still works with guides enabled.
    let mut missing = doc();
    board(&mut missing)
        .as_object_mut()
        .unwrap()
        .remove("guides");
    let mut h = open(&file(missing));
    assert_eq!(
        h.snap(Handle::Anchor, 92., 33., &on()),
        hit(Some(200.), Some(100.))
    );
    assert_eq!(h.point(Handle::Anchor), [90., 30.]);

    // Malformed guides refuse only while guide snapping is on.
    let mut broken = doc();
    board(&mut broken)["guides"] = json!({"horizontal":[30]});
    let mut h = open(&file(broken));
    assert_eq!(
        h.snap(Handle::Anchor, 92., 33., &on()).err().as_deref(),
        Some(GUIDES)
    );
    assert_eq!(h.point(Handle::Anchor), [10., 12.]);
    assert!(!h.undo());
    assert_eq!(
        h.snap(Handle::Anchor, 92., 33., &edges),
        hit(Some(200.), Some(100.))
    );
    assert_eq!(h.point(Handle::Anchor), [90., 30.]);
}

#[test]
fn unsupported_placement_is_refused_and_leaves_the_original() {
    type Case = (fn(&mut Value), &'static str);
    let cases: &[Case] = &[
        (
            |d| layer(d)["transform"]["rotation"] = json!(15),
            TRANSFORMED,
        ),
        (|d| layer(d)["transform"]["x"] = json!(1e17), TRANSFORMED),
        (|d| d["artboards"][0]["x"] = json!(1e17), PLACEMENT),
        (|d| layer(d)["transform"]["scaleX"] = json!(2), TRANSFORMED),
        (|d| layer(d)["transform"]["scaleY"] = json!(-1), TRANSFORMED),
        (
            |d| layer(d)["transform"]["skewY"] = json!(0.25),
            TRANSFORMED,
        ),
        (
            |d| layer(d)["transform"]["anchorX"] = json!("centre"),
            TRANSFORMED,
        ),
        (|d| layer(d)["transform"]["x"] = json!("10"), TRANSFORMED),
        (
            |d| layer(d)["transform"]["matrix"] = json!([1, 0, 0, 1, 0, 0]),
            TRANSFORMED,
        ),
        (
            |d| {
                layer(d).as_object_mut().unwrap().remove("transform");
            },
            TRANSFORMED,
        ),
        (|d| group(d)["transform"]["x"] = json!(5), TRANSFORMED),
        (
            |d| group(d)["transform"]["rotation"] = json!(90),
            TRANSFORMED,
        ),
        (
            |d| {
                group(d).as_object_mut().unwrap().remove("transform");
            },
            TRANSFORMED,
        ),
        (
            |d| {
                board(d).as_object_mut().unwrap().remove("x");
            },
            PLACEMENT,
        ),
        (|d| board(d)["height"] = json!("100"), PLACEMENT),
        (|d| board(d)["guides"]["horizontal"] = json!(["30"]), GUIDES),
        (|d| board(d)["guides"]["vertical"] = Value::Null, GUIDES),
        (|d| board(d)["guides"] = json!([]), GUIDES),
    ];
    for (mutate, reason) in cases {
        let mut d = doc();
        mutate(&mut d);
        let bytes = file(d);
        // Plain editing stays available; only snapping is refused.
        let mut h = open(&bytes);
        for handle in [Handle::Control1, Handle::Control2, Handle::Anchor] {
            assert_eq!(
                h.snap(handle, 33., 13., &on()).err().as_deref(),
                Some(*reason),
                "{reason}"
            );
        }
        assert_eq!(h.point(Handle::Control1), [1.5, 2.], "{reason}");
        assert!(!h.is_modified() && !h.undo(), "{reason}");
        assert_eq!(h.save().unwrap(), bytes, "{reason}");
    }
}

#[test]
fn invalid_options_and_coordinates_are_refused_without_history() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    assert!(h.snap(Handle::Control2, 87., 0., &on()).unwrap().moved);
    assert!(h.undo());
    let bad = [
        SnapOptions { zoom: 0., ..on() },
        SnapOptions { zoom: -1., ..on() },
        SnapOptions {
            zoom: f64::NAN,
            ..on()
        },
        SnapOptions {
            zoom: f64::INFINITY,
            ..on()
        },
        SnapOptions {
            threshold: 0.,
            ..on()
        },
        SnapOptions {
            threshold: -5.,
            ..on()
        },
        SnapOptions {
            threshold: f64::NAN,
            ..on()
        },
        SnapOptions {
            grid_size: 0.5,
            ..only_grid()
        },
        SnapOptions {
            grid_size: f64::NAN,
            ..only_grid()
        },
        SnapOptions {
            grid_size: f64::INFINITY,
            ..only_grid()
        },
        SnapOptions {
            zoom: 0.,
            guides: false,
            artboard: false,
            pixel: true,
            ..on()
        },
    ];
    for options in bad {
        assert_eq!(
            h.snap(Handle::Control1, 33., 13., &options)
                .err()
                .as_deref(),
            Some(OPTIONS),
            "{options:?}"
        );
    }
    let off = SnapOptions {
        enabled: false,
        ..on()
    };
    for (x, y) in [(f64::NAN, 0.), (0., f64::INFINITY), (65536.5, 0.)] {
        for options in [on(), off] {
            assert_eq!(
                h.snap(Handle::Anchor, x, y, &options).err().as_deref(),
                Some(RANGE)
            );
        }
    }
    // The refusals kept the redo branch and changed nothing.
    assert!(!h.is_modified());
    assert!(h.redo() && !h.redo());
    assert!(h.undo());
    assert_eq!(h.save().unwrap(), bytes);
    // A grid size only matters while the grid is used.
    let unused = SnapOptions {
        grid_size: 0.,
        ..on()
    };
    assert_eq!(
        h.snap(Handle::Control1, 33., 13., &unused),
        hit(Some(140.5), Some(80.))
    );
}

#[test]
fn a_snap_past_the_coordinate_range_is_refused() {
    // Layer (0, 0) is document (-65540, 70), so layer x 65536 is document -4, 4 from
    // the artboard's left edge at 0. Snapping would need layer x 65540.
    let mut d = doc();
    board(&mut d)["x"] = json!(0);
    layer(&mut d)["transform"]["x"] = json!(-65540);
    let bytes = file(d);
    let mut h = open(&bytes);
    assert_eq!(
        h.snap(Handle::Anchor, 65536., 0., &on()).err().as_deref(),
        Some(RANGE)
    );
    assert_eq!(h.point(Handle::Anchor), [10., 12.]);
    assert!(!h.undo());
    assert_eq!(h.save().unwrap(), bytes);
    // Out of reach, the same point is accepted as given.
    let near = SnapOptions { zoom: 2., ..on() };
    assert_eq!(h.snap(Handle::Anchor, 65536., 0., &near), hit(None, None));
}

#[test]
fn snapped_edits_save_reopen_undo_and_redo_exactly() {
    let bytes = file(doc());
    let mut h = open(&bytes);
    assert_eq!(
        h.snap(Handle::Control1, 33., 13., &on()),
        hit(Some(140.5), Some(80.))
    );
    assert_eq!(
        h.snap(Handle::Anchor, 92., 33., &on()),
        hit(Some(200.), Some(100.))
    );
    // Snapping onto the same spot again reports the lines but records nothing.
    assert_eq!(
        h.snap(Handle::Anchor, 91., 32., &on()),
        Ok(Snapped {
            moved: false,
            vertical: Some(200.),
            horizontal: Some(100.)
        })
    );
    let out = h.save().unwrap();

    let mut both = doc();
    cubic(&mut both)["cp1x"] = json!(30.5);
    cubic(&mut both)["cp1y"] = json!(10);
    cubic(&mut both)["x"] = json!(90);
    cubic(&mut both)["y"] = json!(30);
    let project = checked::read(&out[16..]).unwrap();
    // Transforms, guides, unknown fields and the other points are untouched.
    assert_eq!(project.document, both);
    assert_eq!(project.chunks["chunk"].data, &RGBA[..]);

    assert_eq!(
        list_cubic_segments(&out).unwrap()[0].points,
        [[30.5, 10.], [3., 4.25], [90., 30.]]
    );
    let mut reopened = open(&out);
    assert_eq!(reopened.point(Handle::Control1), [30.5, 10.]);
    assert_eq!(reopened.point(Handle::Anchor), [90., 30.]);
    assert_eq!(reopened.save().unwrap(), out);
    assert!(
        !reopened
            .snap(Handle::Control1, 32., 12., &on())
            .unwrap()
            .moved
    );
    assert!(!reopened.is_modified() && !reopened.undo());
    assert_eq!(reopened.save().unwrap(), out);

    assert!(h.undo());
    assert_eq!(h.point(Handle::Anchor), [10., 12.]);
    let mut first = doc();
    cubic(&mut first)["cp1x"] = json!(30.5);
    cubic(&mut first)["cp1y"] = json!(10);
    assert_eq!(
        checked::read(&h.save().unwrap()[16..]).unwrap().document,
        first
    );
    assert!(h.undo() && !h.undo() && !h.is_modified());
    assert_eq!(h.save().unwrap(), bytes);

    // A refused snap keeps the redo branch.
    let broken = SnapOptions { zoom: 0., ..on() };
    assert!(h.snap(Handle::Control2, 0., 0., &broken).is_err());
    assert!(h.redo() && h.redo() && !h.redo());
    assert_eq!(h.save().unwrap(), out);

    // A new snapped edit after undo drops it.
    assert!(h.undo());
    assert!(h.snap(Handle::Control2, 87., 0., &on()).unwrap().moved);
    assert!(!h.redo());
    assert_eq!(h.point(Handle::Control2), [85., 0.]);
    assert_eq!(h.point(Handle::Anchor), [10., 12.]);
}

#[test]
fn pointer_preview_agrees_with_release_without_changing_the_undo_branch() {
    let bytes = include_bytes!("../../../fixtures/curves.crow");
    let list = list_cubic_segments(bytes).unwrap();
    assert_eq!(list.len(), 2);
    let edit = |info: &CubicSegmentInfo| {
        CubicHandles::open(
            bytes,
            &info.board_id,
            &info.layer_id,
            &info.path_id,
            info.segment,
        )
        .unwrap()
    };
    let mut h = edit(&list[0]);
    assert_eq!(h.start().unwrap(), [80., 380.]);
    assert_eq!(edit(&list[1]).start().unwrap(), h.point(Handle::Anchor));
    assert_eq!(h.origin().unwrap(), [120., 70.]);
    assert_eq!(h.grid_origin().unwrap(), [-20., -20.]);
    assert_eq!(
        h.snap_lines(true).unwrap(),
        [vec![240., 480., 720.], vec![160., 380.]]
    );
    assert_eq!(
        h.snap_lines(false).unwrap(),
        [vec![-20., 492., 1004.], vec![-20., 364., 748.]]
    );
    assert!(h.set(Handle::Anchor, 650., 372.).unwrap());
    assert!(h.undo());
    let (target, lines) = h.preview_snap(242., 157., &on()).unwrap();
    assert_eq!(target, [240., 160.]);
    assert_eq!(lines, [Some(360.), Some(230.)]);
    assert!(h.preview_snap(f64::NAN, 157., &on()).is_err());
    assert!(h.can_redo() && !h.can_undo());
    assert_eq!(h.save().unwrap(), bytes);
    let committed = h.snap(Handle::Control1, 242., 157., &on()).unwrap();
    assert_eq!([committed.vertical, committed.horizontal], lines);
    assert_eq!(h.point(Handle::Control1), target);
    assert!(!h.can_redo());
    let changed = h.save().unwrap();
    let saved = list_cubic_segments(&changed).unwrap();
    assert_eq!(saved[0].points[0], target);
    assert_eq!(saved[1], list[1]);
    assert!(h.undo());
    assert_eq!(h.save().unwrap(), bytes);
    assert!(h.redo());
    assert_eq!(h.save().unwrap(), changed);
}

#[test]
fn subdivision_uses_integer_markers_for_integral_geometry() {
    let mut d = doc();
    *cubic(&mut d) = json!({"type":"cubic","cp1x":8,"cp1y":16,"cp2x":24,"cp2y":16,"x":32,"y":0});
    let bytes = open(&file(d)).subdivide().unwrap();
    let first = open(&bytes);
    let second = CubicHandles::open(&bytes, "board", "v", "p", 2).unwrap();
    assert_eq!(first.point(Handle::Anchor), second.start().unwrap());
    for part in [first, second] {
        for (i, span) in part.spans.iter().enumerate() {
            let number = part.points[i / 2][i % 2];
            assert_eq!(number.fract(), 0.);
            assert_eq!(&bytes[16 + span.start..16 + span.end], &[number as u8]);
        }
    }
}
