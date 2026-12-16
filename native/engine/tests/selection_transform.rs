use crossdraw_engine::{Adjustment, Blend, Drawing, Recovery, SelectionTransform::*};

fn block() -> Drawing {
    let mut d = Drawing::new(5, 4).unwrap();
    let mut pixels = vec![0; 80];
    for (i, offset) in [6, 7, 8, 11, 12, 13].into_iter().enumerate() {
        pixels[4 * offset..][..4].copy_from_slice(&[1 + i as u8, 40, 60, 255]);
    }
    d.add_raster("水".into(), pixels).unwrap();
    d
}

#[test]
fn asymmetric_region_reorders_exactly_in_one_edit() {
    let rect = [1, 1, 3, 2];
    for (op, bounds, order) in [
        (FlipHorizontal, rect, [3, 2, 1, 6, 5, 4]),
        (FlipVertical, rect, [4, 5, 6, 1, 2, 3]),
        (RotateClockwise, [1, 1, 2, 3], [4, 1, 5, 2, 6, 3]),
        (RotateCounterclockwise, [1, 1, 2, 3], [3, 6, 2, 5, 1, 4]),
    ] {
        let mut d = block();
        let start = d.layer_pixels(0);
        let depth = d.undo_len();
        assert_eq!(d.transform_selection(0, rect, op).unwrap(), bounds);
        assert_eq!(d.undo_len(), depth + 1);
        let mut want = vec![0; 80];
        let width = bounds[2] as usize;
        for (i, red) in order.into_iter().enumerate() {
            let off = (6 + i % width + 5 * (i / width)) * 4;
            want[off..off + 4].copy_from_slice(&[red, 40, 60, 255]);
        }
        assert_eq!(d.layer_pixels(0), want);
        assert!(d.undo());
        assert_eq!(d.undo_len(), depth);
        assert_eq!(d.layer_pixels(0), start);
        assert!(d.redo());
        assert_eq!(d.layer_pixels(0), want);
        let opened = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert_eq!(opened.layer_pixels(0), want);
    }
}

#[test]
fn rotation_composites_the_overhang_and_keeps_invisible_color() {
    let mut d = Drawing::new(2, 2).unwrap();
    let original = vec![
        10, 20, 30, 0, 255, 0, 0, 128, 0, 0, 255, 255, 10, 50, 75, 20,
    ];
    let layer = d.add_raster("Raw".into(), original.clone()).unwrap();
    d.transform_selection(layer, [0, 0, 2, 1], RotateClockwise)
        .unwrap();
    assert_eq!(
        d.layer_pixels(layer),
        [10, 20, 30, 0, 0, 0, 0, 0, 128, 0, 127, 255, 10, 50, 75, 20]
    );
    assert!(d.undo());
    assert_eq!(d.layer_pixels(layer), original);
}

#[test]
fn duplicated_region_retains_a_separate_adjustable_layer_through_recovery() {
    let mut d = block();
    d.set_layer_style(0, 0.5, Blend::Screen).unwrap();
    d.add_adjustment(0, Adjustment::Invert).unwrap();
    let top = d.new_raster().unwrap();
    let top_id = d.layer_id(top).unwrap().to_owned();
    let before = d.layer_pixels(0);
    let depth = d.undo_len();
    let i = d.duplicate_selection(0, [2, 1, 2, 1]).unwrap();
    let copy_id = d.layer_id(i).unwrap().to_owned();
    assert_ne!(d.layer_id(0), Some(copy_id.as_str()));
    assert_eq!(i, 1);
    assert_eq!(d.undo_len(), depth + 1);
    assert_eq!(d.layer_id(i + 1), Some(top_id.as_str()));
    let dir = std::env::temp_dir().join(format!("crossdraw-region-{}", uuid::Uuid::new_v4()));
    let mut journal = Recovery::open(&dir).unwrap();
    journal.checkpoint(&d).unwrap();
    let mut restored = journal.restore().unwrap().unwrap();
    assert!(restored.undo());
    assert_eq!(restored.layer_count(), 2);
    assert_eq!(restored.layer_id(1), Some(top_id.as_str()));
    assert!(restored.redo());
    let mut saved = Drawing::decode(&restored.encode().unwrap()).unwrap();
    assert_eq!(saved.layer_id(i), Some(copy_id.as_str()));
    assert_eq!(saved.layer_opacity(i), Some(0.5));
    assert_eq!(saved.layer_blend(i), Some(Blend::Screen));
    assert_eq!(saved.adjustment_count(i), 1);
    assert_eq!(&saved.layer_pixels(i)[28..36], &before[28..36]);
    saved.clear_adjustments(i).unwrap();
    let mut want = vec![0; 80];
    want[28..36].copy_from_slice(&[2, 40, 60, 255, 3, 40, 60, 255]);
    assert_eq!(saved.layer_pixels(i), want);
    assert_eq!(saved.layer_pixels(0), before);
    drop(journal);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejected_edits_and_symmetric_flips_leave_redo_available() {
    let mut d = block();
    d.begin(1., 1., 1.);
    assert!(d.duplicate_selection(0, [0, 0, 1, 1]).is_err());
    assert!(d
        .transform_selection(0, [0, 0, 1, 1], FlipVertical)
        .is_err());
    assert!(d.end());
    assert!(d.duplicate_selection(1, [0, 0, 1, 1]).is_err());
    d.toggle_layer(0).unwrap();
    assert!(d
        .transform_selection(0, [0, 0, 1, 1], FlipVertical)
        .is_err());
    assert!(d.duplicate_selection(0, [0, 0, 1, 1]).is_err());
    assert!(d.undo());
    let revision = d.revision();
    let pixels = d.layer_pixels(0);
    assert!(d
        .transform_selection(0, [1, 2, 3, 1], RotateClockwise)
        .is_err());
    assert!(d
        .transform_selection(0, [0, 0, u32::MAX, 1], FlipHorizontal)
        .is_err());
    assert!(d.duplicate_selection(0, [0, 0, 0, 1]).is_err());
    d.transform_selection(0, [1, 1, 1, 1], FlipHorizontal)
        .unwrap();
    assert_eq!(d.revision(), revision);
    assert_eq!(d.layer_pixels(0), pixels);
    assert!(d.redo());
}

#[test]
fn region_copy_rejects_over_budget_without_changing_the_document() {
    let mut d = Drawing::new(1024, 1024).unwrap();
    d.new_raster().unwrap();
    d.new_raster().unwrap();
    let revision = d.revision();
    assert!(d.duplicate_selection(0, [0, 0, 1, 1]).is_err());
    assert_eq!(d.revision(), revision);
    assert_eq!(d.layer_count(), 2);
}
