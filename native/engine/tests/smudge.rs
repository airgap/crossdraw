use crossdraw_engine::{Drawing, PaintOptions};
const W: u32 = 24;
fn at(pixels: &[u8], width: u32, x: usize, y: usize) -> [u8; 4] {
    let i = 4 * (y * width as usize + x);
    pixels[i..i + 4].try_into().unwrap()
}
fn opacity(opacity: f32) -> PaintOptions {
    PaintOptions {
        opacity,
        ..Default::default()
    }
}
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn split(left: [u8; 4], right: [u8; 4], at: u32) -> Vec<u8> {
    (0..W * W)
        .flat_map(|i| if i % W < at { left } else { right })
        .collect()
}

fn smear(pixels: &mut [u8], path: &[[f32; 3]], diameter: f32, options: PaintOptions) {
    let mut d = Drawing::new(W, W).unwrap();
    let layer = d.add_raster("Paint".into(), pixels.to_vec()).unwrap();
    // Green would expose any brush color mixed into the sampled paint.
    d.set_brush(0x00ff00, diameter).unwrap();
    let [x, y, pressure] = path[0];
    d.begin_smudge(layer, x, y, pressure, options).unwrap();
    for &[x, y, pressure] in &path[1..] {
        d.push(x, y, pressure);
    }
    assert!(d.end());
    pixels.copy_from_slice(&d.layer_pixels(layer));
}
fn across(pressure: f32) -> [[f32; 3]; 2] {
    [[4.5, 10.5, pressure], [18.5, 10.5, pressure]]
}

#[test]
fn smudge_drags_picked_up_paint_along_the_path() {
    let mut px = split(RED, BLUE, 12);
    smear(&mut px, &across(1.), 12., PaintOptions::default());
    let carried = at(&px, W, 14, 10);
    assert!(carried[0] > carried[2] && carried[3] == 255, "{carried:?}");
    assert_eq!(at(&px, W, 14, 20), BLUE);
    assert_eq!(at(&px, W, 2, 20), RED);
    assert!(px.chunks_exact(4).all(|p| p[1] == 0), "brush color leaked");
}

#[test]
fn pressure_narrows_the_smudge() {
    let mut full = split(RED, BLUE, 12);
    smear(&mut full, &across(1.), 12., PaintOptions::default());
    let mut light = split(RED, BLUE, 12);
    smear(&mut light, &across(0.3), 12., PaintOptions::default());
    assert_ne!(at(&full, W, 14, 14), BLUE);
    assert_eq!(at(&light, W, 14, 14), BLUE);
    assert_ne!(at(&light, W, 14, 10), BLUE);
}

#[test]
fn opacity_sets_how_far_paint_is_carried() {
    let mut strong = split(RED, BLUE, 12);
    smear(&mut strong, &across(1.), 12., PaintOptions::default());
    let mut weak = split(RED, BLUE, 12);
    smear(&mut weak, &across(1.), 12., opacity(0.2));
    let (strong, weak) = (at(&strong, W, 16, 10)[0], at(&weak, W, 16, 10)[0]);
    assert!(weak > 0 && weak < strong, "{weak} {strong}");
}

#[test]
fn mirrored_drags_give_mirrored_results() {
    let mut forward = split(RED, BLUE, 12);
    smear(&mut forward, &across(1.), 12., PaintOptions::default());
    let mut backward = split(BLUE, RED, 12);
    let path = [[19.5, 10.5, 1.], [5.5, 10.5, 1.]];
    smear(&mut backward, &path, 12., PaintOptions::default());
    let last = W as usize - 1;
    for y in 0..W as usize {
        for x in 0..W as usize {
            let (f, b) = (at(&forward, W, x, y), at(&backward, W, last - x, y));
            assert!(
                f.iter().zip(b).all(|(f, b)| f.abs_diff(b) <= 2),
                "({x}, {y}) {f:?} {b:?}"
            );
        }
    }
}

#[test]
fn uniform_empty_still_or_zero_opacity_smudges_change_nothing() {
    let n = (W * W) as usize;
    let zigzag = [[3., 3., 1.], [20., 8., 0.4], [5., 20., 1.], [21., 21., 0.7]];
    let still = [zigzag[0]; 3];
    let soft = PaintOptions {
        softness: 1.,
        ..PaintOptions::default()
    };
    let cases = [
        ([200, 100, 50, 128].repeat(n), &zigzag[..], soft),
        ([9, 9, 9, 0].repeat(n), &zigzag[..], soft),
        (split(RED, BLUE, 12), &zigzag[..], opacity(0.)),
        (split(RED, BLUE, 12), &still[..], PaintOptions::default()),
    ];
    for (i, (canvas, path, options)) in cases.into_iter().enumerate() {
        let mut px = canvas.clone();
        smear(&mut px, path, 12., options);
        assert!(px == canvas, "case {i}");
    }
}

#[test]
fn transparency_moves_without_dark_or_stale_fringes() {
    let stale = [0, 255, 0, 0];
    let mut spread = split(RED, stale, 12);
    smear(&mut spread, &across(1.), 12., PaintOptions::default());
    assert!(at(&spread, W, 14, 10)[3] > 0);
    let mut wiped = split(stale, RED, 12);
    smear(&mut wiped, &across(1.), 12., PaintOptions::default());
    assert!(at(&wiped, W, 14, 10)[3] < 255);
    for p in spread.chunks_exact(4).chain(wiped.chunks_exact(4)) {
        assert!(
            p == stale || p == [0; 4] || (p[3] > 0 && p[..3] == [255, 0, 0]),
            "{p:?}"
        );
    }
}

#[test]
fn canvas_edges_neither_leak_transparency_nor_shift_color() {
    let teal = [10, 200, 30, 255];
    let uniform = teal.repeat((W * W) as usize);
    let mut px = uniform.clone();
    let w = W as f32;
    let border = [
        [0., 0., 1.],
        [w, 0., 1.],
        [w, w, 1.],
        [0., w, 0.5],
        [0., 0., 1.],
    ];
    let soft = PaintOptions {
        softness: 0.5,
        ..PaintOptions::default()
    };
    smear(&mut px, &border, 16., soft);
    assert!(px == uniform);

    let mut px = split(RED, BLUE, 12);
    smear(
        &mut px,
        &[[2., 0., 1.], [22., 0., 1.]],
        12.,
        PaintOptions::default(),
    );
    assert!(at(&px, W, 14, 0)[0] > 0);
    assert!(px.chunks_exact(4).all(|p| p[3] == 255));
}

#[test]
fn alpha_lock_keeps_every_alpha_and_skips_transparent_pixels() {
    let original: Vec<u8> = (0..W * W)
        .flat_map(|i| match i % W {
            0..=7 => [255, 0, 0, 128],
            8..=11 => [9, 9, 9, 0],
            _ => [0, 0, 255, 200],
        })
        .collect();
    let mut px = original.clone();
    let locked = PaintOptions {
        alpha_lock: true,
        ..PaintOptions::default()
    };
    smear(&mut px, &[[4.5, 10.5, 1.], [20.5, 10.5, 1.]], 12., locked);
    for (p, o) in px.chunks_exact(4).zip(original.chunks_exact(4)) {
        assert_eq!(p[3], o[3]);
        if o[3] == 0 {
            assert_eq!(p, o);
        }
    }
    assert!(at(&px, W, 14, 10)[0] > 0);
}

#[test]
fn web_smudge_carries_half_the_previous_color_independently_of_pressure() {
    let mut d = Drawing::new(4, 1).unwrap();
    let pixels = [RED, BLUE, BLUE, BLUE].concat();
    let layer = d.add_raster("Edges".into(), pixels.clone()).unwrap();
    d.set_brush(0x00ff00, 1.).unwrap();
    let before = d.undo_len();
    for pressure in [0., 0.75] {
        d.begin_web_smudge(layer, 0.5, 0.5, PaintOptions::default(), 0.25)
            .unwrap();
        assert_eq!(d.layer_pixels(layer), pixels);
        d.push(1.25, 0.5, pressure);
        d.push(3.5, 0.5, pressure);
        assert!(d.encode().is_err());
        assert!(d.end());
        assert_eq!(d.undo_len(), before + 1);
        let carried = [RED, RED, [128, 0, 128, 255], [64, 0, 191, 255]].concat();
        assert_eq!(d.layer_pixels(layer), carried);
        assert_eq!(
            Drawing::decode(&d.encode().unwrap())
                .unwrap()
                .layer_pixels(layer),
            carried
        );
        assert!(d.undo());
        assert_eq!(d.layer_pixels(layer), pixels);
        assert!(d.redo());
        assert_eq!(d.layer_pixels(layer), carried);
        assert!(d.undo());
    }
}

#[test]
fn invalid_or_interrupted_web_smudge_preserves_redo_and_alpha() {
    let mut d = Drawing::new(4, 1).unwrap();
    let pixels = [RED, [0; 4], [0, 0, 255, 128], BLUE].concat();
    let layer = d.add_raster("Edges".into(), pixels.clone()).unwrap();
    d.set_brush(0x00ff00, 1.).unwrap();
    let options = PaintOptions {
        alpha_lock: true,
        ..Default::default()
    };
    d.begin_web_smudge(layer, 0.5, 0.5, options, 0.25).unwrap();
    d.push(3.5, 0.5, 1.);
    assert!(d.end());
    let edited = d.layer_pixels(layer);
    assert_eq!(&edited[4..12], &[0, 0, 0, 0, 255, 0, 0, 128]);
    assert!(d.undo());
    for spacing in [f64::NAN, f64::INFINITY, 0., -1., 2.1] {
        assert!(d
            .begin_web_smudge(layer, 0.5, 0.5, options, spacing)
            .is_err());
    }
    assert!(d
        .begin_web_smudge(
            layer,
            0.5,
            0.5,
            PaintOptions {
                erase: true,
                ..options
            },
            0.25
        )
        .is_err());
    d.begin_web_smudge(layer, 0.5, 0.5, options, 0.25).unwrap();
    d.push(3.5, 0.5, 1.);
    d.cancel();
    assert_eq!(d.layer_pixels(layer), pixels);
    assert!(d.redo());
    assert_eq!(d.layer_pixels(layer), edited);
}

#[test]
fn web_strength_keeps_half_channel_rounding_after_pickup() {
    let mut d = Drawing::new(3, 1).unwrap();
    let pixels = [[250, 255, 250, 255], [255; 4], [255, 250, 255, 255]].concat();
    let layer = d.add_raster("Grays".into(), pixels).unwrap();
    d.set_brush(0, 1.).unwrap();
    let options = PaintOptions {
        opacity: 0.6,
        ..Default::default()
    };
    d.begin_web_smudge(layer, 0.5, 0.5, options, 0.25).unwrap();
    d.push(2.5, 0.5, 1.);
    assert!(d.end());
    // After pickup the red and blue channels carry 252.5. At 60%,
    // 255 loses exactly 1.5 levels and the browser rounds 253.5 upward.
    assert_eq!(&d.layer_pixels(layer)[8..], &[254, 253, 254, 255]);
}
