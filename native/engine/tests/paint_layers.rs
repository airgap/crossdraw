use crossdraw_engine::{Blend, Drawing, PaintOptions, Recovery};

#[test]
fn partial_repaint_cancel_undo_restart_and_branch() {
    let mut d = Drawing::new(128, 64).unwrap();
    let paint = d.new_raster().unwrap();
    d.set_brush(0x552211, 8.).unwrap();
    d.begin(12., 18., 0.4);
    d.push(124., 16., 1.);
    assert!(d.end());
    d.set_layer_style(1, 0.6, Blend::Multiply).unwrap();
    let ink = d.pixels().to_vec();
    d.set_brush(0x1144ee, 19.).unwrap();
    let soft = PaintOptions {
        softness: 0.35,
        opacity: 0.6,
        ..Default::default()
    };
    for commit in [false, true] {
        d.begin_raster(paint, 0., 0., 0.5, soft).unwrap();
        d.push(47., 16., 1.);
        d.push(104., 39., 0.3);
        assert!(d.encode().is_err() && d.transparent_png().is_err());
        assert!(d.move_layer(0, 1).is_err());
        assert_ne!(ink, d.pixels());
        if commit {
            assert!(d.end());
        } else {
            d.cancel();
            assert_eq!(ink, d.pixels());
        }
    }
    let colored = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(d.matches_project(&colored));
    assert!(d.undo());
    assert_eq!(ink, d.pixels());
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    Recovery::open(&root).unwrap().checkpoint(&d).unwrap();
    let mut reopened = Recovery::open(&root).unwrap().restore().unwrap().unwrap();
    assert!(reopened.matches_project(&d));
    assert!(reopened.redo());
    assert!(reopened.matches_project(&colored));
    reopened
        .begin_raster(
            0,
            47.,
            16.,
            1.,
            PaintOptions {
                erase: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(reopened.end());
    assert_ne!(reopened.pixels(), colored.pixels());
    assert!(reopened.undo() && reopened.matches_project(&colored));
    reopened
        .fill_raster(0, 126, 60, PaintOptions::default())
        .unwrap();
    assert!(!reopened.can_redo());
    let mut journal = Recovery::open(&root).unwrap();
    journal.checkpoint(&reopened).unwrap();
    let mut branch = journal.restore().unwrap().unwrap();
    assert!(branch.matches_project(&reopened));
    assert!(branch.undo() && branch.matches_project(&colored));
    assert!(branch.undo());
    assert_eq!(branch.pixels(), ink);
    drop(journal);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn styles_preserve_unblended_pixels_and_erase_skips_paint() {
    let mut d = Drawing::new(2, 2).unwrap();
    d.add_raster("Base".into(), [160, 192, 64, 255].repeat(4))
        .unwrap();
    let top = [64, 128, 255, 255].repeat(4);
    d.add_raster("Top".into(), top.clone()).unwrap();
    for (blend, rgb) in [
        (Blend::Normal, [64, 128, 255]),
        (Blend::Multiply, [40, 96, 64]),
        (Blend::Screen, [184, 224, 255]),
        (Blend::Lighten, [160, 192, 255]),
        (Blend::Darken, [64, 128, 64]),
    ] {
        d.set_layer_style(1, 1., blend).unwrap();
        assert_eq!(&d.pixels()[..3], &rgb);
        assert_eq!(d.layer_pixels(1), top);
        assert!(Drawing::decode(&d.encode().unwrap())
            .unwrap()
            .matches_project(&d));
    }
    d.set_layer_style(1, 0.5, Blend::Normal).unwrap();
    assert_eq!(&d.pixels()[..4], &[112, 160, 160, 255]);
    let revision = d.revision();
    d.begin_erase(0., 0.);
    assert!(d.end());
    assert_eq!(d.revision(), revision);
    assert!(d.set_layer_style(1, f32::NAN, Blend::Normal).is_err());
    d.toggle_layer(1).unwrap();
    assert!(d
        .begin_raster(1, 0., 0., 1., PaintOptions::default())
        .is_err());
    assert!(d.fill_raster(0, 2, 1, PaintOptions::default()).is_err());
}

#[test]
fn paint_history_budget_retains_the_last_edits_after_recovery() {
    let mut d = Drawing::new(1024, 1024).unwrap();
    let index = d.new_raster().unwrap();
    d.new_raster().unwrap();
    assert!(d.new_raster().is_err());
    for i in 1..=6 {
        d.set_brush(0x111111 * i, 10.).unwrap();
        d.fill_raster(index, 0, 0, PaintOptions::default()).unwrap();
    }
    let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(copy.matches_project(&d));
    for _ in 0..4 {
        assert!(d.undo());
    }
    assert!(!d.can_undo());
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    Recovery::open(&root).unwrap().checkpoint(&d).unwrap();
    let mut check = Recovery::open(&root).unwrap().restore().unwrap().unwrap();
    for _ in 0..4 {
        assert!(check.redo());
    }
    assert!(check.matches_project(&copy));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn small_edits_keep_more_than_a_handful_of_undo_steps() {
    let mut d = Drawing::new(1024, 1024).unwrap();
    let index = d.new_raster().unwrap();
    let blank = d.pixels().to_vec();
    for i in 1..=32 {
        d.begin_raster(index, 20. * i as f32, 5., 1., PaintOptions::default())
            .unwrap();
        assert!(d.end());
    }
    for _ in 0..32 {
        assert!(d.undo());
    }
    assert_eq!(blank, d.pixels());
    assert!(d.undo());
    assert_eq!(d.layer_count(), 0);
}

#[test]
fn live_ink_on_paint_matches_committed_and_reopened_edges() {
    let mut d = Drawing::new(341, 126).unwrap();
    d.add_raster("Underpainting".into(), [45, 12, 223, 142].repeat(341 * 126))
        .unwrap();
    d.set_brush(0xf95329, 13.).unwrap();
    d.begin(30., 40., 0.18);
    d.push(320., 40., 0.18);
    d.push(1., 91., 0.93);
    d.push(320., 40., 0.73);
    let live = d.pixels().to_vec();
    assert!(d.end());
    assert_eq!(d.pixels(), live);
    let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(copy.pixels(), live);
    assert!(d.undo() && d.redo());
    assert_eq!(d.pixels(), live);
}

#[test]
fn opacity_limits_the_whole_drag_and_transparent_ink_is_protected() {
    let mut d = Drawing::new(64, 64).unwrap();
    let i = d.new_raster().unwrap();
    for (erase, opacity, alpha) in [(false, 0.5, 128), (true, 0.4, 77)] {
        d.begin_raster(
            i,
            10.,
            32.,
            1.,
            PaintOptions {
                erase,
                opacity,
                ..Default::default()
            },
        )
        .unwrap();
        d.push(50., 32., 1.);
        d.push(10., 32., 1.);
        assert!(d.end());
        assert_eq!(d.layer_pixels(i)[4 * (32 * 64 + 30) + 3], alpha);
    }
    d.begin(30., 32., 1.);
    assert!(d.end());
    d.set_layer_style(1, 0., Blend::Normal).unwrap();
    let revision = d.revision();
    d.begin_erase(30., 32.);
    assert!(d.end());
    assert_eq!(revision, d.revision());
    assert_eq!(d.layer_count(), 2);
}

#[test]
fn thin_full_height_lines_keep_prior_vector_edits_and_reopen() {
    let mut d = Drawing::new(512, 1024).unwrap();
    d.set_brush(0x123456, 2.).unwrap();
    d.begin(40., 22., 1.);
    assert!(d.end());
    let ink = d.pixels().to_vec();
    let paint = d.new_raster().unwrap();
    for i in 1..=12 {
        let x = 8. * i as f32;
        d.begin_raster(paint, x, 0., 1., PaintOptions::default())
            .unwrap();
        d.push(x, 1024., 1.);
        assert!(d.end());
    }
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    Recovery::open(&root).unwrap().checkpoint(&d).unwrap();
    let mut check = Recovery::open(&root).unwrap().restore().unwrap().unwrap();
    assert!(check.matches_project(&d));
    for _ in 0..13 {
        assert!(check.undo());
    }
    assert_eq!(check.pixels(), ink);
    assert!(check.undo());
    assert_eq!(check.layer_count(), 0);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn visible_fill_stops_at_ink_and_only_changes_the_paint_layer() {
    let mut d = Drawing::new(64, 48).unwrap();
    let layer = d.new_raster().unwrap();
    d.set_brush(0x111111, 4.).unwrap();
    let ink = d.add_line(32., 0., 32., 48.).unwrap();
    let line = d.layer_pixels(ink);
    let before = d.pixels().to_vec();
    d.set_brush(0x4050e0, 12.).unwrap();
    d.fill_visible(layer, 5, 5, PaintOptions::default())
        .unwrap();
    let result = d.layer_pixels(layer);
    assert_eq!(&result[0..4], &[64, 80, 224, 255]);
    for row in result.chunks_exact(64 * 4) {
        assert!(row[32 * 4..].iter().all(|&v| v == 0));
    }
    assert_eq!(d.layer_pixels(ink), line);
    let saved = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(saved.layer_pixels(layer), result);
    assert_eq!(saved.layer_pixels(ink), line);
    assert!(d.undo());
    assert_eq!(d.pixels(), before);
    assert!(d.redo());
    assert_eq!(d.layer_pixels(layer), result);
    assert!(d.undo());
    d.fill_raster(layer, 5, 5, PaintOptions::default()).unwrap();
    assert!(d
        .layer_pixels(layer)
        .chunks_exact(4)
        .all(|p| p == [64, 80, 224, 255]));
    assert!(d.undo());
    d.toggle_layer(ink).unwrap();
    d.fill_visible(layer, 5, 5, PaintOptions::default())
        .unwrap();
    assert!(d
        .layer_pixels(layer)
        .chunks_exact(4)
        .all(|p| p == [64, 80, 224, 255]));
    assert_eq!(d.layer_pixels(ink), line);
}

#[test]
fn smudging_carries_layer_pigment_and_replays_one_edit() {
    let mut d = Drawing::new(96, 48).unwrap();
    let mut rgba = vec![0; 96 * 48 * 4];
    for pixel in rgba
        .chunks_exact_mut(4)
        .enumerate()
        .filter(|(i, _)| i % 96 < 32)
        .map(|(_, pixel)| pixel)
    {
        pixel.copy_from_slice(&[195, 41, 29, 255]);
    }
    let layer = d.add_raster("Red".into(), rgba.clone()).unwrap();
    d.set_brush(0x00ff00, 18.).unwrap();
    d.add_line(0., 4., 90., 4.).unwrap();
    let foreground = d.layer_pixels(1);
    let before = d.pixels().to_vec();
    let opts = PaintOptions {
        softness: 0.3,
        opacity: 0.85,
        ..Default::default()
    };
    let revision = d.revision();
    assert!(d.begin_smudge(1, 12., 24., 1., opts).is_err());
    assert!(d
        .begin_smudge(
            layer,
            12.,
            24.,
            1.,
            PaintOptions {
                erase: true,
                ..opts
            }
        )
        .is_err());
    assert!(d.begin_smudge(layer, f32::NAN, 24., 1., opts).is_err());
    assert!(d
        .begin_smudge(
            layer,
            12.,
            24.,
            1.,
            PaintOptions {
                opacity: f32::INFINITY,
                ..opts
            }
        )
        .is_err());
    for commit in [false, true] {
        d.begin_smudge(layer, 22., 24., 1., opts).unwrap();
        assert_eq!(d.pixels(), before);
        d.push(34., 24., 1.);
        d.push(40., 24., 0.85);
        assert!(d.encode().is_err());
        assert_ne!(d.pixels(), before);
        assert_eq!(d.layer_pixels(1), foreground);
        assert!(!d.can_undo());
        if commit {
            assert!(d.end());
        } else {
            d.cancel();
            assert_eq!(d.revision(), revision);
            assert_eq!(d.layer_pixels(layer), rgba);
        }
    }
    assert_eq!(d.revision(), revision + 1);
    let smeared = d.layer_pixels(layer);
    let index = 4 * (24 * 96 + 34);
    assert!(smeared[index + 3] > 0);
    assert_eq!(&smeared[index..index + 3], &[195, 41, 29]);
    assert_eq!(&smeared[0..96 * 4], &rgba[0..96 * 4]);
    let committed = d.pixels().to_vec();
    let reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(reopened.pixels(), committed);
    assert_eq!(reopened.layer_pixels(layer), smeared);
    assert!(d.undo());
    assert_eq!(d.pixels(), before);
    assert_eq!(d.layer_pixels(layer), rgba);
    d.begin_smudge(layer, 22., 24., 1., opts).unwrap();
    assert!(d.end());
    assert!(d.can_redo());
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    Recovery::open(&path).unwrap().checkpoint(&d).unwrap();
    let mut restored = Recovery::open(&path).unwrap().restore().unwrap().unwrap();
    assert!(restored.redo());
    assert_eq!(restored.pixels(), committed);
    assert_eq!(restored.layer_pixels(layer), smeared);
    assert!(restored.undo());
    assert_eq!(restored.layer_pixels(layer), rgba);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn smudge_mixes_opaque_colors_without_changing_locked_alpha() {
    let mut d = Drawing::new(72, 48).unwrap();
    let original: Vec<u8> = (0..72 * 48)
        .flat_map(|i| match i % 72 {
            0..=29 => [255, 0, 0, 255],
            30..=41 => [0, 0, 255, 128],
            _ => [0, 0, 0, 0],
        })
        .collect();
    let layer = d.add_raster("Paint".into(), original.clone()).unwrap();
    d.set_brush(0x00ff00, 14.).unwrap();
    d.begin_smudge(
        layer,
        22.,
        24.,
        1.,
        PaintOptions {
            alpha_lock: true,
            opacity: 0.6,
            ..Default::default()
        },
    )
    .unwrap();
    d.push(50., 24., 1.);
    assert!(d.end());
    let mixed = d.layer_pixels(layer);
    assert!(mixed.chunks_exact(4).any(|p| p[0] > 0 && p[2] > 0));
    for (was, now) in original.chunks_exact(4).zip(mixed.chunks_exact(4)) {
        assert_eq!(was[3], now[3]);
        assert_eq!(now[1], 0);
        if was[3] == 0 {
            assert_eq!(was, now);
        }
    }
}

#[test]
fn growing_smudge_cannot_pick_up_ink_outside_initial_contact() {
    let mut d = Drawing::new(144, 96).unwrap();
    let mut rgba = vec![0; 144 * 96 * 4];
    for x in 8..24 {
        for y in 63..71 {
            let i = (y * 144 + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[192, 12, 54, 255]);
        }
    }
    let layer = d.add_raster("Spot".into(), rgba.clone()).unwrap();
    d.set_brush(0, 64.).unwrap();
    d.begin_smudge(layer, 16., 44., 0., PaintOptions::default())
        .unwrap();
    d.push(85., 44., 0.);
    d.push(111., 44., 1.);
    assert!(d.end());
    assert!(
        d.layer_pixels(layer) == rgba,
        "Paint outside the starting footprint travelled with the pen"
    );
}

#[test]
fn starting_off_the_page_does_not_pull_transparency_into_uniform_ink() {
    let mut d = Drawing::new(48, 48).unwrap();
    let rgba = [30, 70, 120, 202].repeat(48 * 48);
    let layer = d.add_raster("Blue".into(), rgba.clone()).unwrap();
    d.set_brush(0, 20.).unwrap();
    d.begin_smudge(layer, 0., 14., 1., PaintOptions::default())
        .unwrap();
    d.push(36., 14., 1.);
    assert!(d.end());
    assert!(
        d.layer_pixels(layer) == rgba,
        "An edge should not contribute transparent black"
    );
}

#[test]
fn decimal_spacing_includes_contact_at_exact_step_and_zero_depth_leaves_no_texture() {
    use crossdraw_engine::{Calibration, Dynamics, Texture};
    let trail = |texture: Option<Texture>, depth: f32, dx: f32| {
        let mut d = Drawing::new(48, 48).unwrap();
        let layer = d.new_raster().unwrap();
        d.set_brush(0x1a2543, 20.).unwrap();
        let preset = Dynamics {
            spacing: 0.2,
            smoothing: 0.,
            calibration: Calibration::Linear,
            tilt_boost: 0.,
            texture,
            texture_scale: 100.,
            texture_depth: depth,
        };
        d.begin_preset(
            layer,
            [20.5 + dx, 20.5, 1., 0., 0.],
            PaintOptions::default(),
            preset,
        )
        .unwrap();
        d.push(24.5 + dx, 20.5, 1.);
        assert!(d.end());
        let result = d.layer_pixels(layer);
        assert!(d.undo());
        assert!(d.layer_pixels(layer).iter().all(|&c| c == 0));
        assert!(d.redo());
        assert_eq!(result, d.layer_pixels(layer));
        result
    };
    for texture in [None, Some(Texture::Canvas)] {
        let pixels = trail(texture, 100., 0.);
        assert!(pixels[(20 * 48 + 33) * 4 + 3] > 0);
    }
    assert_eq!(trail(None, 0., 0.25), trail(Some(Texture::Brick), 0., 0.25));
}
