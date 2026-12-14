use crossdraw_engine::{Drawing, FloodOptions, PaintOptions};

// Region expectations below match the web `floodRegion`; tests/flood_oracle.mjs
// runs a verbatim copy of it on the same inputs.

const A: [u8; 4] = [100, 100, 100, 255];
// Within 10 of A on every channel.
const B: [u8; 4] = [110, 92, 100, 255];
// 25 from A in alpha; 2500 / 255, under 10, in alpha-weighted color.
const C: [u8; 4] = [100, 100, 100, 230];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [64, 80, 224, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const CLEAR: [u8; 4] = [0; 4];

fn rows(row: &[[u8; 4]], height: usize) -> Vec<u8> {
    row.concat().repeat(height)
}

/// `#` is opaque black line art, anything else transparent.
fn art(rows: &[&str]) -> Vec<u8> {
    rows.iter()
        .flat_map(|r| r.bytes())
        .flat_map(|c| if c == b'#' { [0, 0, 0, 255] } else { CLEAR })
        .collect()
}

/// `x` marks pixels painted with `ink`; the rest keep `before`.
fn covered(before: &[u8], mask: &[&str], ink: [u8; 4]) -> Vec<u8> {
    before
        .chunks_exact(4)
        .zip(mask.iter().flat_map(|r| r.bytes()))
        .flat_map(|(p, m)| {
            if m == b'x' {
                ink
            } else {
                [p[0], p[1], p[2], p[3]]
            }
        })
        .collect()
}

#[test]
fn raster_tolerance_is_inclusive_seed_relative_and_contiguous() {
    let mut d = Drawing::new(8, 4).unwrap();
    let source = rows(&[A, A, B, B, C, A, A, A], 4);
    let layer = d.add_raster("Flats".into(), source.clone()).unwrap();
    d.set_brush(0x00ff00, 4.).unwrap();
    let before = d.pixels().to_vec();
    for (tolerance, row) in [
        (9, [GREEN, GREEN, B, B, C, A, A, A]),
        (10, [GREEN, GREEN, GREEN, GREEN, C, A, A, A]),
        // The web default. Exact matches beyond the wall are not contiguous.
        (24, [GREEN, GREEN, GREEN, GREEN, C, A, A, A]),
        (25, [GREEN; 8]),
    ] {
        d.fill_raster_within(layer, 0, 3, tolerance, PaintOptions::default())
            .unwrap();
        assert_eq!(
            d.layer_pixels(layer),
            rows(&row, 4),
            "tolerance {tolerance}"
        );
        assert_eq!(d.undo_len(), 2, "tolerance {tolerance}");
        assert!(d.undo());
        assert_eq!(d.layer_pixels(layer), source);
        assert_eq!(d.pixels(), before);
    }
    assert!(d.redo());
    assert_eq!(d.layer_pixels(layer), rows(&[GREEN; 8], 4));
    assert!(!d.can_redo());
    let saved = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(saved.matches_project(&d));
}

#[test]
fn zero_tolerance_matches_the_existing_raster_fill() {
    let source: Vec<u8> = (0..16 * 9u32)
        .flat_map(|i| {
            [
                (i * 37 % 3) as u8 * 90,
                0,
                0,
                if i % 5 == 0 { 0 } else { 255 },
            ]
        })
        .collect();
    let mut exact = Drawing::new(16, 9).unwrap();
    let mut within = Drawing::new(16, 9).unwrap();
    for d in [&mut exact, &mut within] {
        d.add_raster("Flats".into(), source.clone()).unwrap();
        d.set_brush(0x123456, 4.).unwrap();
    }
    let half = PaintOptions {
        opacity: 0.5,
        ..Default::default()
    };
    for (x, y) in [(0, 0), (7, 4), (15, 8)] {
        exact.fill_raster(0, x, y, half).unwrap();
        within.fill_raster_within(0, x, y, 0, half).unwrap();
        assert_eq!(exact.layer_pixels(0), within.layer_pixels(0), "({x}, {y})");
        assert_eq!(exact.pixels(), within.pixels());
        assert_eq!(exact.undo_len(), within.undo_len());
    }
}

// The comparison above shares one implementation, so this pins the region by hand.
#[test]
fn zero_tolerance_fills_a_fixed_exact_region_through_every_entry_point() {
    const INK: [u8; 4] = [0x12, 0x34, 0x56, 255];
    let p = [10, 20, 30, 128];
    // One unit from `p` in blue, then in alpha. Transparent RGB is not shown, so ignored.
    let (blue, alpha, junk) = ([10, 20, 31, 128], [10, 20, 30, 129], [9, 9, 9, 0]);
    let source = [
        [p, p, blue, junk],
        [alpha, p, CLEAR, junk],
        [p, alpha, junk, p],
    ]
    .concat()
    .concat();
    type Fill = fn(&mut Drawing, usize, u32, u32) -> Result<(), String>;
    let exact: [Fill; 3] = [
        |d, i, x, y| d.fill_raster(i, x, y, PaintOptions::default()),
        |d, i, x, y| d.fill_raster_within(i, x, y, 0, PaintOptions::default()),
        |d, i, x, y| {
            let options = PaintOptions::default();
            d.fill_region(i, x, y, false, FloodOptions::default(), options)
        },
    ];
    // The diagonal from (1, 1) to (0, 2) and the exact match at (3, 2) stay unfilled.
    for ((x, y), mask) in [
        ((0, 0), ["xx..", ".x..", "...."]),
        ((3, 0), ["...x", "..xx", "..x."]),
        ((3, 2), ["....", "....", "...x"]),
    ] {
        for fill in exact {
            let mut d = Drawing::new(4, 3).unwrap();
            let layer = d.add_raster("Flats".into(), source.clone()).unwrap();
            d.set_brush(0x123456, 4.).unwrap();
            let before = d.layer_pixels(layer);
            fill(&mut d, layer, x, y).unwrap();
            assert_eq!(
                d.layer_pixels(layer),
                covered(&before, &mask, INK),
                "seed ({x}, {y})"
            );
            assert_eq!(d.undo_len(), 2);
        }
    }
    // One unit of tolerance crosses both, but not the transparent pixels around (3, 2).
    let mut d = Drawing::new(4, 3).unwrap();
    let layer = d.add_raster("Flats".into(), source).unwrap();
    d.set_brush(0x123456, 4.).unwrap();
    let before = d.layer_pixels(layer);
    d.fill_raster_within(layer, 0, 0, 1, PaintOptions::default())
        .unwrap();
    assert_eq!(
        d.layer_pixels(layer),
        covered(&before, &["xxx.", "xx..", "xx.."], INK)
    );
}

// Review case: a raw RGB comparison stopped at faint red but crossed faint black.
#[test]
fn faint_edges_are_crossed_whatever_their_colour() {
    for edge in [
        [0, 0, 0, 12],
        [255, 0, 0, 12],
        [255, 255, 255, 12],
        [0, 255, 0, 12],
    ] {
        let mut d = Drawing::new(3, 1).unwrap();
        let paint = d.add_raster("Flats".into(), vec![0; 12]).unwrap();
        d.add_raster("Lines".into(), [CLEAR, edge, CLEAR].concat())
            .unwrap();
        d.set_brush(0x4050e0, 4.).unwrap();
        d.fill_visible_within(paint, 0, 0, 24, PaintOptions::default())
            .unwrap();
        assert_eq!(d.layer_pixels(paint), [BLUE; 3].concat(), "{edge:?}");
    }
}

#[test]
fn alpha_weighted_tolerance_bounds_are_inclusive_like_the_web_bucket() {
    let (faint_red, faint_blue) = ([255, 0, 0, 12], [0, 0, 255, 12]);
    // 24 apart per straight channel, but 255² - 231² = 11664 apart when weighted.
    let (dim, full) = ([231, 0, 0, 231], [255, 0, 0, 255]);
    for (pair, tolerance, crossed) in [
        ([CLEAR, [255, 0, 0, 24]], 24, true),
        ([CLEAR, [255, 0, 0, 25]], 24, false),
        // Opposite hues at alpha 12 differ by 255 * 12 = 12 * 255.
        ([faint_red, faint_blue], 11, false),
        ([faint_red, faint_blue], 12, true),
        // 45 * 255 = 11475 and 46 * 255 = 11730.
        ([dim, full], 24, false),
        ([dim, full], 45, false),
        ([dim, full], 46, true),
    ] {
        let mut d = Drawing::new(2, 1).unwrap();
        let layer = d.add_raster("Flats".into(), pair.concat()).unwrap();
        d.set_brush(0x4050e0, 4.).unwrap();
        d.fill_raster_within(layer, 0, 0, tolerance, PaintOptions::default())
            .unwrap();
        let second = if crossed { BLUE } else { pair[1] };
        assert_eq!(
            d.layer_pixels(layer),
            [BLUE, second].concat(),
            "{pair:?} at {tolerance}"
        );
    }
}

const BOX: [&str; 7] = [
    ".........",
    ".#######.",
    ".#.....#.",
    ".#.....#.",
    ".#.....#.",
    ".###.###.",
    ".........",
];
const INSIDE: [&str; 7] = [
    ".........",
    ".........",
    "..xxxxx..",
    "..xxxxx..",
    "..xxxxx..",
    ".........",
    ".........",
];
// One ring of line art and bridge, but no corners: rings are four-connected.
const RING: [&str; 7] = [
    ".........",
    "..xxxxx..",
    ".xxxxxxx.",
    ".xxxxxxx.",
    ".xxxxxxx.",
    "..xxxxx..",
    ".........",
];
const WHOLE: [&str; 7] = [
    ".........",
    ".xxxxxxx.",
    ".xxxxxxx.",
    ".xxxxxxx.",
    ".xxxxxxx.",
    ".xxxxxxx.",
    ".........",
];

#[test]
fn gap_and_expand_close_line_art_like_the_web_bucket() {
    let mut wide = BOX;
    wide[5] = ".##..###.";
    let leak = [
        "xxxxxxxxx",
        "x.......x",
        "x.xxxxx.x",
        "x.xxxxx.x",
        "x.xxxxx.x",
        "x...x...x",
        "xxxxxxxxx",
    ];
    let mut wide_leak = leak;
    wide_leak[5] = "x..xx...x";
    for (lines, gap, expand, mask) in [
        (BOX, 0, 0, leak),
        (BOX, 1, 0, INSIDE),
        // The web defaults: gap 1, expand 1.
        (BOX, 1, 1, RING),
        // Expansion reaches the corners but never the open exterior past the bridge.
        (BOX, 1, 2, WHOLE),
        // Growth stops once a round adds nothing, so the largest value costs no more.
        (BOX, 1, 255, WHOLE),
        (wide, 1, 0, wide_leak),
        (wide, 2, 0, INSIDE),
        (wide, 2, 1, RING),
    ] {
        let mut d = Drawing::new(9, 7).unwrap();
        let paint = d.add_raster("Flats".into(), vec![0; 9 * 7 * 4]).unwrap();
        let ink = d.add_raster("Lines".into(), art(&lines)).unwrap();
        d.set_brush(0x4050e0, 4.).unwrap();
        let flood = FloodOptions {
            tolerance: 24,
            gap,
            expand,
        };
        d.fill_region(paint, 4, 3, true, flood, PaintOptions::default())
            .unwrap();
        assert_eq!(
            d.layer_pixels(paint),
            covered(&[0; 9 * 7 * 4], &mask, BLUE),
            "{flood:?} on {lines:?}"
        );
        assert_eq!(d.layer_pixels(ink), art(&lines));
        assert_eq!(d.undo_len(), 3);
        assert!(d.undo());
        assert!(d.layer_pixels(paint).iter().all(|&v| v == 0));
        assert!(d.redo());
        assert_eq!(d.layer_pixels(paint), covered(&[0; 9 * 7 * 4], &mask, BLUE));
    }

    // On its own layer, expansion paints over the line art it sampled.
    let mut d = Drawing::new(9, 7).unwrap();
    let layer = d.add_raster("Inked".into(), art(&BOX)).unwrap();
    d.set_brush(0x4050e0, 4.).unwrap();
    let flood = FloodOptions {
        tolerance: 24,
        gap: 1,
        expand: 2,
    };
    d.fill_region(layer, 4, 3, false, flood, PaintOptions::default())
        .unwrap();
    assert_eq!(d.layer_pixels(layer), covered(&art(&BOX), &WHOLE, BLUE));

    // A seed on a bridged gap pixel has no region on the web, so nothing changes.
    let mut d = Drawing::new(9, 7).unwrap();
    let paint = d.add_raster("Flats".into(), vec![0; 9 * 7 * 4]).unwrap();
    d.add_raster("Lines".into(), art(&BOX)).unwrap();
    let (revision, undo) = (d.revision(), d.undo_len());
    let flood = FloodOptions {
        tolerance: 24,
        gap: 1,
        expand: 1,
    };
    d.fill_region(paint, 4, 5, true, flood, PaintOptions::default())
        .unwrap();
    assert_eq!((d.revision(), d.undo_len()), (revision, undo));
    assert!(d.layer_pixels(paint).iter().all(|&v| v == 0));
}

#[test]
fn visible_tolerance_samples_the_merged_transparent_board_and_edits_only_the_target() {
    let target = rows(&[CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, RED, CLEAR], 2);
    // White ink would vanish against the opaque preview but must still bound the fill.
    let white = [255; 4];
    let faint = [0, 0, 0, 20];
    let lines = rows(&[CLEAR, CLEAR, faint, CLEAR, white, CLEAR, CLEAR, CLEAR], 2);
    let mut d = Drawing::new(8, 2).unwrap();
    let paint = d.add_raster("Flats".into(), target.clone()).unwrap();
    let ink = d.add_raster("Lines".into(), lines.clone()).unwrap();
    d.set_brush(0x4050e0, 4.).unwrap();
    let before = d.pixels().to_vec();
    for (tolerance, row) in [
        (0, [BLUE, BLUE, CLEAR, CLEAR, CLEAR, CLEAR, RED, CLEAR]),
        (24, [BLUE, BLUE, BLUE, BLUE, CLEAR, CLEAR, RED, CLEAR]),
    ] {
        d.fill_visible_within(paint, 0, 1, tolerance, PaintOptions::default())
            .unwrap();
        assert_eq!(
            d.layer_pixels(paint),
            rows(&row, 2),
            "tolerance {tolerance}"
        );
        assert_eq!(d.layer_pixels(ink), lines);
        assert!(d.undo());
        assert_eq!(d.pixels(), before);
    }
    // Hidden layers do not bound the region, but the target's own pixels still do.
    d.toggle_layer(ink).unwrap();
    d.fill_visible_within(paint, 0, 0, 24, PaintOptions::default())
        .unwrap();
    assert_eq!(
        d.layer_pixels(paint),
        rows(&[BLUE, BLUE, BLUE, BLUE, BLUE, BLUE, RED, CLEAR], 2)
    );
    assert_eq!(d.layer_pixels(ink), lines);
    assert!(d.undo() && d.undo());
    assert_eq!(d.pixels(), before);
    assert_eq!(d.layer_pixels(paint), target);
}

#[test]
fn tolerance_fill_keeps_alpha_lock_and_source_over_blending() {
    let source = [[255, 0, 0, 153], [255, 0, 0, 151], CLEAR, [255, 0, 0, 153]].concat();
    let mut d = Drawing::new(4, 1).unwrap();
    let layer = d.add_raster("Flats".into(), source.clone()).unwrap();
    d.set_brush(0x0000ff, 4.).unwrap();
    let half = PaintOptions {
        opacity: 0.5,
        ..Default::default()
    };
    d.fill_raster_within(layer, 0, 0, 2, half).unwrap();
    // Each covered pixel composites on its own alpha; the last is cut off by transparency.
    assert_eq!(
        d.layer_pixels(layer),
        [
            [96, 0, 159, 204],
            [95, 0, 160, 203],
            CLEAR,
            [255, 0, 0, 153]
        ]
        .concat()
    );
    assert!(d.undo());
    let locked = PaintOptions {
        alpha_lock: true,
        ..Default::default()
    };
    d.fill_raster_within(layer, 2, 0, 255, locked).unwrap();
    assert_eq!(
        d.layer_pixels(layer),
        [[0, 0, 255, 153], [0, 0, 255, 151], CLEAR, [0, 0, 255, 153]].concat()
    );
    assert!(d.undo());
    // A locked fill of transparency changes nothing, so it must not clear redo.
    let (revision, undo) = (d.revision(), d.undo_len());
    d.fill_raster_within(layer, 2, 0, 0, locked).unwrap();
    assert_eq!((d.revision(), d.undo_len()), (revision, undo));
    assert!(d.can_redo());
    assert_eq!(d.layer_pixels(layer), source);
}

#[test]
fn serpentine_corridor_fills_completely_from_either_end() {
    const N: usize = 512;
    let wall = |x: usize, y: usize| {
        let gap = if (y / 4).is_multiple_of(2) { N - 1 } else { 0 };
        y % 4 == 3 && x != gap
    };
    let source: Vec<u8> = (0..N * N)
        .flat_map(|i| match (i % N, i / N) {
            (x, y) if wall(x, y) => [10, 10, 10, 255],
            (x, y) => [200 + ((x + y) % 8) as u8, 200, 200, 255],
        })
        .collect();
    let expected: Vec<u8> = (0..N * N)
        .flat_map(|i| {
            if wall(i % N, i / N) {
                [10, 10, 10, 255]
            } else {
                BLUE
            }
        })
        .collect();
    for (x, y) in [(0, 0), (3, N as u32 - 2)] {
        let mut d = Drawing::new(N as u32, N as u32).unwrap();
        let layer = d.add_raster("Maze".into(), source.clone()).unwrap();
        d.set_brush(0x4050e0, 4.).unwrap();
        d.fill_raster_within(layer, x, y, 7, PaintOptions::default())
            .unwrap();
        // Plain asserts avoid printing megabyte diffs.
        assert!(
            d.layer_pixels(layer) == expected,
            "seed ({x}, {y}) missed part of the corridor or crossed a wall"
        );
        assert_eq!(d.undo_len(), 2);
        assert!(d.undo());
        assert!(d.layer_pixels(layer) == source);
        assert!(d.redo());
        assert!(d.layer_pixels(layer) == expected);
    }
}

#[test]
fn rejected_fills_leave_pixels_and_history_untouched() {
    type Fill = fn(&mut Drawing, usize, u32, u32, u8, PaintOptions) -> Result<(), String>;
    let mut d = Drawing::new(6, 4).unwrap();
    let layer = d.new_raster().unwrap();
    d.begin(3., 2., 1.);
    assert!(d.end());
    let ink = 1;
    d.set_brush(0x00ff00, 4.).unwrap();
    d.fill_raster_within(layer, 0, 0, 24, PaintOptions::default())
        .unwrap();
    assert!(d.undo());
    let pixels = d.pixels().to_vec();
    let paint = d.layer_pixels(layer);
    let (revision, undo) = (d.revision(), d.undo_len());
    let unchanged = |d: &Drawing| {
        d.pixels() == pixels
            && d.layer_pixels(layer) == paint
            && d.revision() == revision
            && d.undo_len() == undo
            && d.can_redo()
    };
    let with = |opacity: f32, softness: f32| PaintOptions {
        opacity,
        softness,
        ..Default::default()
    };
    let web: Fill = |d, index, x, y, tolerance, options| {
        let flood = FloodOptions {
            tolerance,
            gap: 1,
            expand: 1,
        };
        d.fill_region(index, x, y, true, flood, options)
    };
    for fill in [
        Drawing::fill_raster_within as Fill,
        Drawing::fill_visible_within,
        web,
    ] {
        for (index, x, y, options) in [
            (layer, 6, 0, with(1., 0.)),
            (layer, 0, 4, with(1., 0.)),
            (layer, u32::MAX, u32::MAX, with(1., 0.)),
            (ink, 0, 0, with(1., 0.)),
            (7, 0, 0, with(1., 0.)),
            (layer, 0, 0, with(f32::NAN, 0.)),
            (layer, 0, 0, with(1.5, 0.)),
            (layer, 0, 0, with(1., -0.1)),
        ] {
            assert!(
                fill(&mut d, index, x, y, 24, options).is_err(),
                "layer {index} at ({x}, {y})"
            );
            assert!(unchanged(&d), "layer {index} at ({x}, {y})");
        }
        d.begin(1., 1., 1.);
        assert!(fill(&mut d, layer, 0, 0, 24, PaintOptions::default()).is_err());
        d.cancel();
        assert!(unchanged(&d));
    }
    d.toggle_layer(layer).unwrap();
    let toggled = d.undo_len();
    for fill in [
        Drawing::fill_raster_within as Fill,
        Drawing::fill_visible_within,
        web,
    ] {
        assert!(fill(&mut d, layer, 0, 0, 24, PaintOptions::default()).is_err());
        assert_eq!(d.layer_pixels(layer), paint);
        assert_eq!(d.undo_len(), toggled);
    }
}
