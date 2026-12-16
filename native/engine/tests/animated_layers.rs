use crossdraw_engine::{Adjustment, Blend, Drawing, PaintOptions, Recovery};

#[derive(PartialEq)]
struct State {
    pixels: Vec<u8>,
    layers: Vec<Vec<u8>>,
    frames: Vec<Vec<u8>>,
}

fn state(d: &Drawing) -> State {
    State {
        pixels: d.pixels().to_vec(),
        layers: (0..d.layer_count()).map(|i| d.layer_pixels(i)).collect(),
        frames: (0..d.frame_count())
            .map(|i| d.frame_pixels(i).unwrap())
            .collect(),
    }
}

fn walk(d: &mut Drawing, states: &[State]) {
    let last = states.len() - 1;
    assert!(state(d) == states[last], "live state");
    for i in (0..last).rev() {
        assert!(d.undo(), "undo to {i}");
        assert!(state(d) == states[i], "undo to {i}");
    }
    assert!(!d.can_undo());
    for (i, expected) in states.iter().enumerate().skip(1) {
        assert!(d.redo(), "redo to {i}");
        assert!(state(d) == *expected, "redo to {i}");
    }
    assert!(!d.can_redo());
}

fn reopen(d: &Drawing) -> Drawing {
    let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(copy.matches_project(d) && state(&copy) == state(d));
    let root = std::env::temp_dir().join(format!("crossdraw-test-{}", uuid::Uuid::new_v4()));
    Recovery::open(&root).unwrap().checkpoint(d).unwrap();
    let restored = Recovery::open(&root).unwrap().restore().unwrap().unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(restored.matches_project(d) && state(&restored) == state(d));
    restored
}

#[test]
fn mixed_edits_with_frames_survive_crow_restart_undo_and_redo() {
    let (w, h) = (32, 24);
    // Bottom left pixel, outside the ink, paste and paint dab.
    let corner = 4 * 23 * w;
    let mut d = Drawing::new(w as u32, h as u32).unwrap();
    let mut states = vec![state(&d)];
    let base = d
        .add_raster("Base".into(), [160, 192, 64, 255].repeat(w * h))
        .unwrap();
    states.push(state(&d));
    assert_eq!(&d.pixels()[corner..][..4], &[160, 192, 64, 255]);

    d.set_brush(0x552211, 6.).unwrap();
    d.begin(2., 2., 1.);
    d.push(30., 20., 0.5);
    assert!(d.end());
    states.push(state(&d));

    let mut source = Drawing::new(16, 12).unwrap();
    let copied = [55, 83, 91, 172].repeat(16 * 12);
    source.add_raster("Copied".into(), copied.clone()).unwrap();
    let paste = d.paste_png(&source.transparent_png().unwrap()).unwrap();
    assert_eq!(paste, 2);
    states.push(state(&d));
    let mut pasted = vec![0; w * h * 4];
    for row in 0..12 {
        pasted[row * w * 4..][..64].copy_from_slice(&copied[row * 64..][..64]);
    }
    assert_eq!(d.layer_pixels(paste), pasted);

    assert_eq!(d.capture_frame(100).unwrap(), 0);
    states.push(state(&d));
    d.set_layer_style(paste, 0.5, Blend::Multiply).unwrap();
    states.push(state(&d));
    assert_eq!(d.layer_pixels(paste), pasted);
    d.add_adjustment(paste, Adjustment::Invert).unwrap();
    states.push(state(&d));
    d.toggle_layer(1).unwrap();
    states.push(state(&d));
    assert_eq!(d.capture_frame(250).unwrap(), 1);
    states.push(state(&d));
    assert!(d.frame_pixels(1).unwrap() == d.pixels());
    assert!(d.frame_pixels(0).unwrap() != d.pixels());

    d.add_adjustment(base, Adjustment::Posterize { levels: 4 })
        .unwrap();
    states.push(state(&d));
    // Frames override visibility and opacity only, so adjustments reach every frame.
    for f in [
        d.pixels().to_vec(),
        d.frame_pixels(0).unwrap(),
        d.frame_pixels(1).unwrap(),
    ] {
        assert_eq!(&f[corner..][..4], &[170, 170, 85, 255]);
    }

    d.move_layer(paste, 0).unwrap();
    states.push(state(&d));
    d.begin_raster(0, 4., 4., 1., PaintOptions::default())
        .unwrap();
    d.push(20., 4., 1.);
    assert!(d.end());
    states.push(state(&d));
    assert!(d.layer_pixels(0) != pasted);

    assert_eq!(d.capture_frame(40).unwrap(), 2);
    states.push(state(&d));
    let third = d.pixels().to_vec();
    let mut timeline = d.animation().unwrap().clone();
    timeline.reorder(2, 0).unwrap();
    d.set_animation(Some(timeline)).unwrap();
    states.push(state(&d));
    assert!(d.frame_pixels(0).unwrap() == third);

    d.clear_adjustments(0).unwrap();
    states.push(state(&d));
    d.delete_layer(2).unwrap();
    states.push(state(&d));

    walk(&mut d, &states);
    walk(&mut reopen(&d), &states);
}

#[test]
fn capture_frame_across_forty_layers() {
    let color = |i: usize| [i as u8 * 6, 250 - i as u8 * 6, 40 + i as u8 * 5, 255];
    let mut d = Drawing::new(16, 16).unwrap();
    let mut states = vec![state(&d)];
    for i in 0..40 {
        // One opaque pixel per layer keeps every layer visible in the composite.
        let mut rgba = vec![0; 16 * 16 * 4];
        rgba[i * 4..][..4].copy_from_slice(&color(i));
        assert_eq!(d.add_raster(format!("Layer {i}"), rgba.clone()).unwrap(), i);
        states.push(state(&d));
        assert_eq!(d.layer_pixels(i), rgba);
    }
    assert_eq!(d.capture_frame(100).unwrap(), 0);
    states.push(state(&d));
    for i in (0..40).step_by(2) {
        d.toggle_layer(i).unwrap();
        states.push(state(&d));
    }
    d.add_adjustment(3, Adjustment::Invert).unwrap();
    states.push(state(&d));
    assert_eq!(d.capture_frame(250).unwrap(), 1);
    states.push(state(&d));

    let frames = [d.frame_pixels(0).unwrap(), d.frame_pixels(1).unwrap()];
    assert!(frames[1] == d.pixels());
    for i in 0..40 {
        let shown = if i == 3 {
            [237, 23, 200, 255]
        } else {
            color(i)
        };
        assert_eq!(&frames[0][i * 4..][..4], &shown, "frame 0 layer {i}");
        let live = if i % 2 == 0 { [255; 4] } else { shown };
        assert_eq!(&frames[1][i * 4..][..4], &live, "frame 1 layer {i}");
    }

    // Overrides follow layer IDs through reordering and deletion.
    d.move_layer(39, 0).unwrap();
    states.push(state(&d));
    assert!(d.frame_pixels(0).unwrap() == frames[0] && d.frame_pixels(1).unwrap() == frames[1]);
    d.delete_layer(6).unwrap();
    states.push(state(&d));
    for f in 0..2 {
        assert_eq!(&d.frame_pixels(f).unwrap()[20..24], &[255; 4]);
    }

    walk(&mut d, &states);
    walk(&mut reopen(&d), &states);
}

#[test]
fn forty_frames_of_two_layers_replay_their_capture() {
    let mut d = Drawing::new(8, 8).unwrap();
    let mut states = vec![state(&d)];
    d.add_raster("Ground".into(), [200, 40, 30, 255].repeat(64))
        .unwrap();
    states.push(state(&d));
    d.add_raster("Glaze".into(), [20, 90, 220, 255].repeat(64))
        .unwrap();
    states.push(state(&d));
    let mut captured = Vec::new();
    for f in 0..40u32 {
        // Eighths survive the f32 to f64 timeline round trip exactly.
        d.set_layer_style(1, (f % 7 + 1) as f32 / 8., Blend::Normal)
            .unwrap();
        states.push(state(&d));
        if f % 5 == 4 {
            d.toggle_layer(0).unwrap();
            states.push(state(&d));
        }
        assert_eq!(d.capture_frame(20 + f).unwrap(), f as usize);
        states.push(state(&d));
        captured.push(d.pixels().to_vec());
    }
    assert!(captured.windows(2).all(|p| p[0] != p[1]));
    let t = d.animation().unwrap();
    assert_eq!(t.frame_count(), 40);
    for (f, pixels) in captured.iter().enumerate() {
        assert_eq!(t.duration(f), Some((20 + f) as f64));
        assert!(d.frame_pixels(f).unwrap() == *pixels, "frame {f}");
    }

    walk(&mut d, &states);
    walk(&mut reopen(&d), &states);
}
