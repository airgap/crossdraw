use crossdraw_engine::{Drawing, PaintOptions};

const BACKGROUND: usize = 0;
const TOP: usize = 1;

fn paint(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .flat_map(|(x, y)| f(x, y))
        .collect()
}

fn background(x: u32, y: u32) -> [u8; 4] {
    [200, x as u8, y as u8, 255]
}

// Distinct opaque pixels make any misplaced or missing copy visible.
fn pattern(x: u32, y: u32) -> [u8; 4] {
    [x as u8 + 1, y as u8 + 1, 7, 255]
}

// Every edit targets TOP, so the opaque background beneath must never change.
fn drawing(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Drawing {
    let mut d = Drawing::new(w, h).unwrap();
    d.add_raster("Background".into(), paint(w, h, background))
        .unwrap();
    d.add_raster("Paint".into(), paint(w, h, f)).unwrap();
    d
}

// Independent crossing-number test at one pixel center.
fn inside(points: &[[f32; 2]], x: u32, y: u32) -> bool {
    let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    let mut odd = false;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let [ax, ay, bx, by] = [a[0], a[1], b[0], b[1]].map(f64::from);
        if (ay > cy) != (by > cy) && cx < ax + (cy - ay) * (bx - ax) / (by - ay) {
            odd = !odd;
        }
    }
    odd
}

fn mask(points: &[[f32; 2]], w: u32, h: u32) -> Vec<bool> {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| inside(points, x, y)))
        .collect()
}

fn expected_copy(layer: &[u8], w: u32, mask: &[bool]) -> ([u32; 4], Vec<u8>) {
    let hits: Vec<_> = (0..mask.len() as u32)
        .filter(|&i| mask[i as usize])
        .map(|i| (i % w, i / w))
        .collect();
    let l = hits.iter().map(|p| p.0).min().unwrap();
    let t = hits.iter().map(|p| p.1).min().unwrap();
    let r = hits.iter().map(|p| p.0).max().unwrap() + 1;
    let b = hits.iter().map(|p| p.1).max().unwrap() + 1;
    let mut rgba = Vec::new();
    for y in t..b {
        for x in l..r {
            let i = (y * w + x) as usize;
            if mask[i] {
                rgba.extend_from_slice(&layer[4 * i..4 * i + 4]);
            } else {
                rgba.extend_from_slice(&[0; 4]);
            }
        }
    }
    ([l, t, r - l, b - t], rgba)
}

// Reference move for opaque content, where source-over equals replacement.
fn moved(before: &[u8], w: u32, mask: &[bool], dx: i32, dy: i32) -> Vec<u8> {
    let mut after = before.to_vec();
    let selected: Vec<usize> = (0..mask.len()).filter(|&i| mask[i]).collect();
    for &i in &selected {
        after[4 * i..4 * i + 4].fill(0);
    }
    for &i in &selected {
        let (x, y) = ((i as u32 % w) as i32, (i as u32 / w) as i32);
        let t = ((y + dy) * w as i32 + x + dx) as usize;
        after[4 * t..4 * t + 4].copy_from_slice(&before[4 * i..4 * i + 4]);
    }
    after
}

fn at(([x, y, w, h], rgba): &([u32; 4], Vec<u8>), cx: u32, cy: u32) -> [u8; 4] {
    if cx < *x || cy < *y || cx >= x + w || cy >= y + h {
        return [0; 4];
    }
    let o = 4 * ((cy - y) * w + cx - x) as usize;
    rgba[o..o + 4].try_into().unwrap()
}

fn square(x: f32, y: f32, w: f32, h: f32) -> Vec<[f32; 2]> {
    vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
}

fn ring(cx: f32, cy: f32, r: f32, n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|k| {
            let a = k as f32 * std::f32::consts::TAU / n as f32;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

fn star(cx: f32, cy: f32, r: f32) -> Vec<[f32; 2]> {
    (0..5)
        .map(|k| {
            let a = (-90. + 144. * k as f32).to_radians();
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

fn bowtie() -> Vec<[f32; 2]> {
    vec![[1., 1.], [9., 9.], [9., 1.], [1., 9.]]
}

#[test]
fn pixel_centers_decide_membership_and_shared_edges_partition_pixels() {
    let d = drawing(8, 6, pattern);
    let (rect, rgba) = d.copy_lasso(TOP, &[[0., 0.], [4., 0.], [0., 4.]]).unwrap();
    assert_eq!(rect, [0, 0, 3, 3]);
    let mut want = Vec::new();
    for y in 0..3 {
        for x in 0..3 {
            // Centers on the hypotenuse x + y = 3 sit on its trailing side.
            want.extend(if x + y < 3 { pattern(x, y) } else { [0; 4] });
        }
    }
    assert_eq!(rgba, want);

    let left = d.copy_lasso(TOP, &square(0.5, 0.5, 2., 2.)).unwrap();
    let right = d.copy_lasso(TOP, &square(2.5, 0.5, 2., 2.)).unwrap();
    assert_eq!(left.0, [0, 0, 2, 2]);
    assert_eq!(right.0, [2, 0, 2, 2]);
    assert!(left.1.chunks_exact(4).all(|p| p[3] == 255));
    assert!(right.1.chunks_exact(4).all(|p| p[3] == 255));

    let full = d.copy_lasso(TOP, &square(0., 0., 8., 6.)).unwrap();
    assert_eq!(full, ([0, 0, 8, 6], d.layer_pixels(TOP)));
}

#[test]
fn simple_concave_and_self_crossing_polygons_follow_the_even_odd_rule() {
    let d = drawing(12, 10, pattern);
    let layer = d.layer_pixels(TOP);
    let shapes = [
        vec![[1., 1.], [11., 5.], [1., 9.], [5., 5.]],
        bowtie(),
        star(6., 5., 4.75),
        vec![
            [2., 2.],
            [2., 2.],
            [6., 2.],
            [10., 2.],
            [10., 8.25],
            [2., 8.25],
        ],
        vec![[0.25, 3.75], [7.5, 0.], [11.75, 6.25], [3.25, 9.5]],
        ring(6., 5., 4.5, 2048),
    ];
    for shape in &shapes {
        let m = mask(shape, 12, 10);
        assert_eq!(
            d.copy_lasso(TOP, shape).unwrap(),
            expected_copy(&layer, 12, &m),
            "{shape:?}"
        );
    }

    let crossed = d.copy_lasso(TOP, &bowtie()).unwrap();
    assert_eq!(crossed.0, [1, 1, 8, 8]);
    assert_eq!(at(&crossed, 5, 1), [0; 4]);
    assert_eq!(at(&crossed, 1, 4), pattern(1, 4));
    assert_eq!(at(&crossed, 8, 4), pattern(8, 4));

    // Nonzero winding would fill the pentagon at the star's center.
    let star = d.copy_lasso(TOP, &star(6., 5., 4.75)).unwrap();
    assert_eq!(at(&star, 5, 4), [0; 4]);
    assert_eq!(at(&star, 5, 2), pattern(5, 2));
    assert_eq!(at(&star, 3, 4), pattern(3, 4));
}

#[test]
fn invalid_or_empty_polygons_and_layers_change_nothing() {
    let mut d = drawing(8, 6, pattern);
    let before = d.layer_pixels(TOP);
    let composite = d.pixels().to_vec();
    let revision = d.revision();
    let mut twice = square(1., 1., 4., 4.);
    twice.extend(square(1., 1., 4., 4.));
    let bad = [
        vec![],
        vec![[1., 1.]],
        vec![[1., 1.], [5., 5.]],
        vec![[1., 1.], [f32::NAN, 1.], [1., 5.]],
        vec![[1., 1.], [f32::INFINITY, 1.], [1., 5.]],
        vec![[1., f32::NEG_INFINITY], [5., 1.], [1., 5.]],
        vec![[-0.01, 1.], [5., 1.], [5., 5.]],
        vec![[1., 1.], [8.01, 1.], [5., 5.]],
        vec![[1., 1.], [5., 1.], [5., 6.01]],
        // Encloses no pixel center.
        vec![[0., 0.], [1., 0.], [1., 0.4]],
        // Collinear, so it has no area.
        vec![[0., 0.], [4., 3.], [8., 6.]],
        // A loop traced twice is even everywhere.
        twice,
        ring(4., 3., 2.5, 2049),
    ];
    for points in &bad {
        assert!(d.copy_lasso(TOP, points).is_err(), "{points:?}");
        assert!(d.cut_lasso(TOP, points, false).is_err(), "{points:?}");
        assert!(
            d.move_lasso(TOP, points, 1, 0, false).is_err(),
            "{points:?}"
        );
    }
    let ok = square(1., 1., 2., 2.);
    assert!(d.copy_lasso(2, &ok).is_err());
    assert!(d.cut_lasso(2, &ok, false).is_err());
    assert!(d.move_lasso(2, &ok, 1, 0, false).is_err());
    assert_eq!(d.revision(), revision);
    assert_eq!(d.layer_pixels(TOP), before);
    assert_eq!(d.pixels(), composite);
}

#[test]
fn edits_need_a_visible_paint_layer_and_no_pending_gesture() {
    let mut d = drawing(16, 16, pattern);
    d.begin(3., 3., 1.);
    assert!(d.end());
    let ink = 2;
    let hidden = d
        .add_raster("Hidden".into(), paint(16, 16, pattern))
        .unwrap();
    d.toggle_layer(hidden).unwrap();
    let shape = square(1., 1., 4., 4.);
    let revision = d.revision();
    let layers: Vec<_> = (0..d.layer_count()).map(|i| d.layer_pixels(i)).collect();
    for index in [ink, hidden, 9] {
        assert!(d.cut_lasso(index, &shape, false).is_err());
        assert!(d.move_lasso(index, &shape, 1, 1, false).is_err());
    }
    let hidden_copy = d.copy_lasso(hidden, &shape).unwrap();
    assert_eq!(hidden_copy, d.copy_lasso(TOP, &shape).unwrap());
    let ink_copy = d.copy_lasso(ink, &shape).unwrap();
    assert!(ink_copy.1.chunks_exact(4).any(|p| p[3] > 0));

    d.begin_raster(TOP, 8., 8., 1., PaintOptions::default())
        .unwrap();
    assert!(d.copy_lasso(TOP, &shape).is_err());
    assert!(d.cut_lasso(TOP, &shape, false).is_err());
    assert!(d.move_lasso(TOP, &shape, 1, 1, false).is_err());
    d.cancel();
    assert_eq!(d.revision(), revision);
    for (i, pixels) in layers.iter().enumerate() {
        assert_eq!(&d.layer_pixels(i), pixels, "layer {i}");
    }
    d.cut_lasso(TOP, &shape, false).unwrap();
    assert_eq!(d.revision(), revision + 1);
}

#[test]
fn cut_clears_only_enclosed_pixels_with_exact_history_and_save() {
    // Partial alpha and hidden color under zero alpha must survive outside the lasso.
    let mut d = drawing(12, 10, |x, y| {
        let alpha = if (x + y) % 5 == 0 {
            0
        } else {
            40 + 18 * x as u8
        };
        [x as u8 * 9, y as u8 * 13, 77, alpha]
    });
    let shape = star(6., 5., 4.75);
    let m = mask(&shape, 12, 10);
    let before = d.layer_pixels(TOP);
    let under = d.layer_pixels(BACKGROUND);
    let composite = d.pixels().to_vec();
    let depth = d.undo_len();
    let revision = d.revision();
    let copied = d.copy_lasso(TOP, &shape).unwrap();
    assert_eq!(copied, expected_copy(&before, 12, &m));
    assert_eq!(d.cut_lasso(TOP, &shape, false).unwrap(), copied);
    assert_eq!(d.revision(), revision + 1);
    assert_eq!(d.undo_len(), depth + 1);
    let after = d.layer_pixels(TOP);
    for (i, &enclosed) in m.iter().enumerate() {
        let want = if enclosed {
            &[0; 4][..]
        } else {
            &before[4 * i..4 * i + 4]
        };
        assert_eq!(&after[4 * i..4 * i + 4], want, "pixel {i}");
    }
    assert_eq!(d.layer_pixels(BACKGROUND), under);

    let mut alone = Drawing::new(12, 10).unwrap();
    alone
        .add_raster("Background".into(), paint(12, 10, background))
        .unwrap();
    for i in (0..m.len()).filter(|&i| m[i]) {
        assert_eq!(
            d.pixels()[4 * i..4 * i + 4],
            alone.pixels()[4 * i..4 * i + 4]
        );
    }

    let reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(reopened.matches_project(&d));
    assert_eq!(reopened.layer_pixels(TOP), after);
    assert_eq!(reopened.layer_pixels(BACKGROUND), under);

    assert!(d.undo());
    assert_eq!(d.layer_pixels(TOP), before);
    assert_eq!(d.layer_pixels(BACKGROUND), under);
    assert_eq!(d.pixels(), composite);
    assert!(d.redo());
    assert_eq!(d.layer_pixels(TOP), after);
    assert!(d.undo());
    assert!(d.undo());
    assert!(d.undo());
    assert_eq!(d.layer_count(), 0);
}

#[test]
fn overlapping_moves_lift_a_floating_copy_and_keep_the_rest() {
    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (3, 1), (-1, -1)] {
        let mut d = drawing(12, 10, pattern);
        let m = mask(&bowtie(), 12, 10);
        let before = d.layer_pixels(TOP);
        let under = d.layer_pixels(BACKGROUND);
        let revision = d.revision();
        d.move_lasso(TOP, &bowtie(), dx, dy, false).unwrap();
        assert_eq!(d.revision(), revision + 1);
        let after = d.layer_pixels(TOP);
        assert_eq!(after, moved(&before, 12, &m, dx, dy), "({dx}, {dy})");
        assert_eq!(d.layer_pixels(BACKGROUND), under);
        let reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&d));
        assert!(d.undo());
        assert_eq!(d.layer_pixels(TOP), before, "({dx}, {dy})");
        assert!(d.redo());
        assert_eq!(d.layer_pixels(TOP), after, "({dx}, {dy})");
        assert_eq!(d.layer_pixels(BACKGROUND), under);
    }
}

#[test]
fn moves_keep_the_enclosed_pixels_not_the_polygon_on_the_canvas() {
    let mut d = drawing(12, 10, pattern);
    let before = d.layer_pixels(TOP);
    let revision = d.revision();
    // The enclosed pixels span [1, 1, 8, 8] although the polygon reaches x = 9.
    for (dx, dy) in [
        (4, 0),
        (0, 2),
        (-2, 0),
        (0, -2),
        (i32::MAX, 0),
        (i32::MIN, i32::MIN),
    ] {
        assert!(
            d.move_lasso(TOP, &bowtie(), dx, dy, false).is_err(),
            "({dx}, {dy})"
        );
    }
    assert_eq!(d.revision(), revision);
    assert_eq!(d.layer_pixels(TOP), before);
    let triangle = [[0., 0.], [4., 0.], [0., 4.]];
    d.move_lasso(TOP, &triangle, 9, 7, false).unwrap();
    assert_eq!(
        d.layer_pixels(TOP),
        moved(&before, 12, &mask(&triangle, 12, 10), 9, 7)
    );
}

#[test]
fn rectangular_lasso_matches_the_rectangle_tools_with_partial_alpha() {
    let content = |x: u32, y: u32| {
        [
            x as u8 * 30,
            255 - y as u8 * 40,
            90,
            (x * 50 + y * 20) as u8,
        ]
    };
    let rect = [1, 1, 3, 2];
    let shape = square(1., 1., 3., 2.);
    let lasso = drawing(6, 4, content);
    assert_eq!(
        lasso.copy_lasso(TOP, &shape).unwrap(),
        (rect, lasso.copy_selection(TOP, rect).unwrap())
    );
    for (dx, dy) in [(1, 0), (-1, 1), (2, 1), (0, 0)] {
        let mut lasso = drawing(6, 4, content);
        let mut plain = drawing(6, 4, content);
        lasso.move_lasso(TOP, &shape, dx, dy, false).unwrap();
        plain.move_selection(TOP, rect, dx, dy).unwrap();
        assert_eq!(
            lasso.layer_pixels(TOP),
            plain.layer_pixels(TOP),
            "({dx}, {dy})"
        );
        assert_eq!(lasso.revision(), plain.revision(), "({dx}, {dy})");
    }
    let mut lasso = drawing(6, 4, content);
    let mut plain = drawing(6, 4, content);
    assert_eq!(
        lasso.cut_lasso(TOP, &shape, false).unwrap().1,
        plain.cut_selection(TOP, rect).unwrap()
    );
    assert_eq!(lasso.layer_pixels(TOP), plain.layer_pixels(TOP));
}

#[test]
fn unchanged_pixels_record_nothing_and_keep_redo() {
    // Hidden color under zero alpha must survive a zero move too.
    let mut d = drawing(8, 6, |x, y| {
        [
            x as u8 + 1,
            y as u8 + 1,
            5,
            if x == 2 { 0 } else { 77 + y as u8 },
        ]
    });
    let before = d.layer_pixels(TOP);
    let revision = d.revision();
    d.move_lasso(TOP, &bowtie_small(), 0, 0, false).unwrap();
    d.move_lasso(TOP, &bowtie_small(), 0, 0, true).unwrap();
    assert_eq!(d.layer_pixels(TOP), before);
    assert_eq!(d.revision(), revision);

    let mut d = drawing(8, 6, |_, _| [0; 4]);
    d.toggle_layer(BACKGROUND).unwrap();
    assert!(d.undo());
    let revision = d.revision();
    let (rect, rgba) = d.cut_lasso(TOP, &bowtie_small(), false).unwrap();
    assert_eq!(rgba.len(), 4 * (rect[2] * rect[3]) as usize);
    assert!(rgba.iter().all(|&v| v == 0));
    d.move_lasso(TOP, &bowtie_small(), 2, 1, false).unwrap();
    assert_eq!(d.revision(), revision);
    assert!(d.can_redo());
    assert!(d.redo());
    assert_eq!(d.layer_visible(BACKGROUND), Some(false));
}

fn bowtie_small() -> Vec<[f32; 2]> {
    vec![[0.5, 0.5], [5., 5.], [5., 0.5], [0.5, 5.]]
}

#[test]
fn alpha_lock_refuses_coverage_changes_but_allows_color_only_edits() {
    let mut d = drawing(8, 6, pattern);
    let shape = square(1., 1., 3., 3.);
    let before = d.layer_pixels(TOP);
    let revision = d.revision();
    assert!(d.cut_lasso(TOP, &shape, true).is_err());
    assert!(d.move_lasso(TOP, &shape, 2, 1, true).is_err());
    assert_eq!(d.revision(), revision);
    assert_eq!(d.layer_pixels(TOP), before);

    // Color hidden under zero alpha changes no coverage, so the lock permits clearing it.
    let mut d = drawing(8, 6, |x, y| [x as u8 + 1, y as u8 + 1, 5, 0]);
    let before = d.layer_pixels(TOP);
    let revision = d.revision();
    let hidden = d.copy_selection(TOP, [1, 1, 3, 3]).unwrap();
    assert_eq!(
        d.cut_lasso(TOP, &shape, true).unwrap(),
        ([1, 1, 3, 3], hidden)
    );
    assert_eq!(d.revision(), revision + 1);
    assert!(d.layer_pixels(TOP).chunks_exact(4).all(|p| p[3] == 0));
    assert!(d.undo());
    assert_eq!(d.layer_pixels(TOP), before);
}

#[test]
fn the_largest_lasso_on_a_large_layer_stays_exact() {
    let (w, h) = (512, 512);
    let mut d = drawing(w, h, |x, y| [x as u8, y as u8, (x ^ y) as u8, 255]);
    // The maximum vertex count, every edge crossing every row.
    let zigzag: Vec<[f32; 2]> = (0..2048)
        .map(|k| [k as f32 * 0.25, if k % 2 == 0 { 0. } else { h as f32 }])
        .collect();
    let before = d.layer_pixels(TOP);
    let copied = d.copy_lasso(TOP, &zigzag).unwrap();
    for y in [0, 255, 511] {
        for x in 0..w {
            let want = if inside(&zigzag, x, y) {
                [x as u8, y as u8, (x ^ y) as u8, 255]
            } else {
                [0; 4]
            };
            assert_eq!(at(&copied, x, y), want, "({x}, {y})");
        }
    }
    assert_eq!(d.cut_lasso(TOP, &zigzag, false).unwrap(), copied);
    assert!(d.undo());
    assert_eq!(d.layer_pixels(TOP), before);
}
