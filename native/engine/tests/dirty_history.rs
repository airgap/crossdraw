use crossdraw_engine::{Adjustment, Blend, Drawing, PaintOptions};

const W: u32 = 257;
const H: u32 = 193;

// Decoding a saved copy composites every layer from scratch, independent of history.
fn check(d: &Drawing, step: &str) {
    let fresh = Drawing::decode(&d.encode().unwrap()).unwrap();
    if let Some(i) = d
        .pixels()
        .iter()
        .zip(fresh.pixels())
        .position(|(a, b)| a != b)
    {
        let p = i / 4;
        panic!(
            "{step}: pixel ({}, {}) is {:?}, full replay gives {:?}",
            p as u32 % W,
            p as u32 / W,
            &d.pixels()[p * 4..p * 4 + 4],
            &fresh.pixels()[p * 4..p * 4 + 4]
        );
    }
    assert!(d.matches_project(&fresh), "{step}");
}

// Opaque and translucent checkers in the middle, transparent at the edges.
fn glaze() -> Vec<u8> {
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H as usize {
        for x in 0..W as usize {
            let alpha = if (40..200).contains(&x) && (30..160).contains(&y) {
                if (x / 16 + y / 16) % 2 == 0 {
                    255
                } else {
                    96
                }
            } else {
                0
            };
            rgba.extend([(x * 3) as u8, (y * 5) as u8, ((x + y) * 2) as u8, alpha]);
        }
    }
    rgba
}

fn ink(d: &mut Drawing, rgb: u32, diameter: f32, points: &[(f32, f32, f32)]) {
    d.set_brush(rgb, diameter).unwrap();
    let (x, y, p) = points[0];
    d.begin(x, y, p);
    for &(x, y, p) in &points[1..] {
        d.push(x, y, p);
    }
    assert!(d.end());
}

fn raster(d: &mut Drawing, index: usize, smudge: bool, options: PaintOptions, path: &[(f32, f32)]) {
    let (x, y) = path[0];
    if smudge {
        d.begin_smudge(index, x, y, 1., options).unwrap();
    } else {
        d.begin_raster(index, x, y, 0.8, options).unwrap();
    }
    for &(x, y) in &path[1..] {
        d.push(x, y, 1.);
    }
    assert!(d.end());
}

#[test]
fn partial_undo_redo_matches_full_replay() {
    let mut d = Drawing::new(W, H).unwrap();
    let ground = d.new_raster().unwrap();
    check(&d, "new raster");
    // Corner tap at maximum diameter, partly off the page.
    ink(&mut d, 0xd02040, 64., &[(0., 0., 1.)]);
    ink(
        &mut d,
        0x2050f0,
        7.5,
        &[
            (0., 0., 0.3),
            (128., 96., 1.),
            (256., 192., 0.6),
            (257., 193., 0.15),
        ],
    );
    // Hairline clamped to the full height.
    ink(&mut d, 0x10a010, 1., &[(3., -5., 1.), (3., 250., 1.)]);
    ink(
        &mut d,
        0xffcc00,
        23.,
        &[(257., 193., 1.), (200., 193., 0.), (-40., 150., 0.5)],
    );
    d.add_line(10., 180., 250., 12.).unwrap();
    check(&d, "ink");
    let soft = PaintOptions {
        softness: 0.6,
        opacity: 0.7,
        ..Default::default()
    };
    d.set_brush(0x7030c0, 41.).unwrap();
    raster(
        &mut d,
        ground,
        false,
        soft,
        &[(-30., 96.), (128., -10.), (300., 200.)],
    );
    check(&d, "soft paint");

    let top = d.add_raster("Glaze".into(), glaze()).unwrap();
    d.set_layer_style(top, 0.7, Blend::Multiply).unwrap();
    d.add_adjustment(2, Adjustment::Invert).unwrap();
    d.add_adjustment(top, Adjustment::Posterize { levels: 4 })
        .unwrap();
    d.set_layer_style(4, 0.45, Blend::Screen).unwrap();
    check(&d, "styles");

    d.set_brush(0x000000, 30.).unwrap();
    let erase = PaintOptions {
        erase: true,
        softness: 0.5,
        ..Default::default()
    };
    raster(
        &mut d,
        top,
        false,
        erase,
        &[(0., 190.), (256., 150.), (257., 40.)],
    );
    let locked = PaintOptions {
        alpha_lock: true,
        opacity: 0.9,
        ..Default::default()
    };
    d.set_brush(0x20e0e0, 17.).unwrap();
    raster(&mut d, top, false, locked, &[(30., 20.), (220., 170.)]);
    d.set_brush(0, 25.).unwrap();
    raster(
        &mut d,
        ground,
        true,
        soft,
        &[(120., 60.), (180., 75.), (256., 80.)],
    );
    d.fill_raster(top, 0, 0, PaintOptions::default()).unwrap();
    check(&d, "paint");

    // Ink above the glaze, then a vector eraser sweep hitting several layers at once.
    ink(&mut d, 0x000000, 40., &[(60., 20., 1.), (200., 170., 0.8)]);
    check(&d, "ink over glaze");
    let before = d.layer_count();
    d.begin_erase(0., 96.);
    d.push(128., 96., 1.);
    d.push(257., 96., 1.);
    assert!(d.end());
    assert!(d.layer_count() + 2 <= before);
    check(&d, "vector erase");

    d.rename_layer(ground, "Ground".into()).unwrap();
    d.toggle_layer(1).unwrap();
    d.delete_layer(1).unwrap();
    check(&d, "hidden delete");
    let first_ink = (0..d.layer_count()).find(|&i| !d.is_raster(i)).unwrap();
    d.duplicate_layer(first_ink).unwrap();
    d.move_layer(first_ink + 1, d.layer_count() - 1).unwrap();
    let last = d.layer_count() - 1;
    d.set_layer_style(last, 0.8, Blend::Darken).unwrap();
    ink(&mut d, 0xff00ff, 12., &[(250., 5., 1.), (257., 0., 1.)]);
    check(&d, "layer edits");

    let mut undone = 0;
    while d.undo() {
        undone += 1;
        check(&d, &format!("undo {undone}"));
    }
    assert_eq!(d.layer_count(), 0);
    let mut redone = 0;
    while d.redo() {
        redone += 1;
        check(&d, &format!("redo {redone}"));
    }
    assert_eq!(undone, redone);

    // Alternate directions so edits are reversed against a canvas changed by others.
    for round in 0..6 {
        for i in 0..=round {
            assert!(d.undo());
            check(&d, &format!("round {round} undo {i}"));
        }
        for i in 0..round {
            assert!(d.redo());
            check(&d, &format!("round {round} redo {i}"));
        }
    }
    ink(&mut d, 0x123456, 9., &[(256., 1., 1.), (1., 192., 0.2)]);
    check(&d, "branch");
    assert!(d.undo() && d.undo());
    check(&d, "branch undo");
    assert!(d.redo() && d.redo());
    check(&d, "branch redo");
}
