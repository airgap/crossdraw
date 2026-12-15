use crossdraw_engine::{Drawing, MixerBrush, Recovery};

#[test]
fn wet_mixer_picks_up_paint_and_keeps_brush_and_redo_independent() {
    let mut d = Drawing::new(16, 8).unwrap();
    let mut canvas = vec![0; 16 * 8 * 4];
    canvas[0..4].copy_from_slice(&[255, 0, 0, 255]);
    let layer = d.add_raster("Pigment".into(), canvas.clone()).unwrap();
    d.set_brush(0x0000ff, 1.).unwrap();
    let settings = MixerBrush {
        wet: 50.,
        mix: 0.,
        flow: 100.,
        load: 100.,
        ..MixerBrush::default()
    };
    let count = d.undo_len();
    for save in [false, true] {
        d.begin_mixer(layer, 0.5, 0.5, false, settings).unwrap();
        d.push(1.5, 0.5, 0.25);
        assert_eq!(
            &d.layer_pixels(layer)[..8],
            &[128, 0, 128, 255, 64, 0, 64, 128]
        );
        assert!(d.encode().is_err());
        if save {
            assert!(d.end());
        } else {
            d.cancel();
            assert_eq!(d.layer_pixels(layer), canvas);
        }
    }
    assert_eq!(d.undo_len(), count + 1);
    let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert!(copy.matches_project(&d));
    assert!(d.undo());
    assert_eq!(d.layer_pixels(layer), canvas);
    let revision = d.revision();
    d.begin_mixer(
        layer,
        0.5,
        0.5,
        false,
        MixerBrush {
            flow: 0.,
            ..settings
        },
    )
    .unwrap();
    d.push(4., 0.5, 0.2);
    assert!(d.end());
    assert_eq!(d.revision(), revision);
    assert!(d.can_redo());
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    Recovery::open(&root).unwrap().checkpoint(&d).unwrap();
    let mut restored = Recovery::open(&root).unwrap().restore().unwrap().unwrap();
    std::fs::remove_dir_all(root).unwrap();
    assert!(restored.redo());
    assert!(restored.matches_project(&copy));
    assert!(restored.undo());
    restored
        .begin_mixer(layer, 0.5, 0.5, true, settings)
        .unwrap();
    restored.push(1.5, 0.5, 1.);
    assert!(restored.end());
    assert_eq!(
        &restored.layer_pixels(layer)[..8],
        &[128, 0, 128, 255, 0, 0, 0, 0]
    );
    assert!(!restored.can_redo());
}

#[test]
fn invalid_mixer_parameters_leave_the_drawing_untouched() {
    let mut d = Drawing::new(12, 12).unwrap();
    let layer = d.new_raster().unwrap();
    let before = Drawing::decode(&d.encode().unwrap()).unwrap();
    let state = (d.revision(), d.undo_len(), d.can_redo(), d.brush());
    let brush = MixerBrush::default();
    for bad in [
        MixerBrush {
            wet: f64::NAN,
            ..brush
        },
        MixerBrush { load: -1., ..brush },
        MixerBrush {
            mix: 100.01,
            ..brush
        },
        MixerBrush {
            flow: f64::INFINITY,
            ..brush
        },
        MixerBrush {
            hardness: 1.01,
            ..brush
        },
        MixerBrush {
            spacing: 0.,
            ..brush
        },
    ] {
        assert!(d.begin_mixer(layer, 1., 1., false, bad).is_err());
    }
    assert!(d.begin_mixer(layer, 1., f32::NAN, false, brush).is_err());
    assert!(d.begin_mixer(layer + 1, 1., 1., false, brush).is_err());
    assert!(d.matches_project(&before));
    assert!(Drawing::decode(&d.encode().unwrap())
        .unwrap()
        .matches_project(&before));
    assert_eq!(state, (d.revision(), d.undo_len(), d.can_redo(), d.brush()));
}
