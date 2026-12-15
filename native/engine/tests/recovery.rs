use crossdraw_engine::{Drawing, Recovery};
use std::fs;
use std::path::PathBuf;

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("crossdraw-test-{}", uuid::Uuid::new_v4()))
}

fn drawing() -> Drawing {
    Drawing::decode(include_bytes!("../../fixtures/pressure.crow")).unwrap()
}

#[test]
fn restart_restores_both_history_branches_and_latched_brush() {
    let path = directory();
    let mut ink = drawing();
    let mut journal = Recovery::open(&path).unwrap();
    assert!(journal.restore().unwrap().is_none());
    assert!(Recovery::open(&path).is_err());
    ink.set_brush(0xd03b28, 25.).unwrap();
    ink.begin(160., 25., 1.);
    ink.set_brush(0x3eb7bd, 4.).unwrap();
    ink.push(220., 25., 1.);
    assert!(ink.end());
    let red = ink.pixels().to_vec();
    assert_eq!(&red[4 * (25 * 1024 + 185)..][..4], &[208, 59, 40, 255]);
    ink.begin_erase(256., 400.);
    assert!(ink.end());
    let erased = ink.pixels().to_vec();
    ink.begin(380., 660., 0.6);
    assert!(ink.end());
    let blue = ink.pixels().to_vec();
    assert!(ink.undo());
    journal.checkpoint(&ink).unwrap();
    drop(journal);
    let mut journal = Recovery::open(&path).unwrap();
    let mut restored = journal.restore().unwrap().unwrap();
    assert_eq!(restored.brush(), ink.brush());
    assert_eq!(restored.revision(), ink.revision());
    assert_eq!(restored.pixels(), erased);
    assert!(restored.redo());
    assert_eq!(restored.pixels(), blue);
    assert!(restored.undo());
    assert!(restored.undo());
    assert_eq!(restored.pixels(), red);
    restored.begin(10., 10., 0.6);
    assert!(journal.checkpoint(&restored).is_err());
    restored.cancel();
    assert_eq!(journal.restore().unwrap().unwrap().pixels(), erased);
    assert!(restored.can_redo());
    restored.begin(830., 620., 0.4);
    assert!(restored.end());
    assert!(!restored.can_redo());
    journal.checkpoint(&restored).unwrap();
    assert!(!journal.restore().unwrap().unwrap().can_redo());
    journal.clear().unwrap();
    drop(journal);
    assert!(Recovery::open(&path).unwrap().restore().unwrap().is_none());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn recover_previous_generation_after_truncation_and_abandoned_write() {
    let path = directory();
    let mut journal = Recovery::open(&path).unwrap();
    let mut d = drawing();
    journal.checkpoint(&d).unwrap();
    let previous = d.pixels().to_vec();
    assert!(d.undo());
    journal.checkpoint(&d).unwrap();
    drop(journal);
    fs::write(path.join("draft-a"), b"incomplete").unwrap();
    fs::write(path.join("writing"), b"abandoned").unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    assert_eq!(journal.restore().unwrap().unwrap().pixels(), previous);
    journal.checkpoint(&d).unwrap();
    drop(journal);
    assert_eq!(
        Recovery::open(&path)
            .unwrap()
            .restore()
            .unwrap()
            .unwrap()
            .pixels(),
        d.pixels()
    );
    fs::write(path.join("draft-b"), b"damaged").unwrap();
    let mut bad = fs::read(path.join("draft-a")).unwrap();
    bad[18] ^= 0x40;
    fs::write(path.join("draft-a"), &bad).unwrap();
    assert!(Recovery::open(&path).is_err());
    assert_eq!(fs::read(path.join("draft-a")).unwrap(), bad);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn failed_publication_keeps_last_checkpoint_and_current_session() {
    let path = directory();
    let mut journal = Recovery::open(&path).unwrap();
    let mut d = drawing();
    journal.checkpoint(&d).unwrap();
    let first = d.pixels().to_vec();
    assert!(d.undo());
    fs::create_dir(path.join("draft-a")).unwrap();
    assert!(journal.checkpoint(&d).is_err());
    assert_eq!(journal.restore().unwrap().unwrap().pixels(), first);
    assert!(d.can_redo());
    fs::remove_dir(path.join("draft-a")).unwrap();
    journal.checkpoint(&d).unwrap();
    journal.clear().unwrap();
    drop(journal);
    fs::remove_dir_all(path).unwrap();
}

#[cfg(unix)]
#[test]
fn short_write_keeps_prior_draft() {
    const CHILD: &str = "CROSSDRAW_JOURNAL_TEST";
    if let Some(path) = std::env::var_os(CHILD) {
        let mut journal = Recovery::open(&PathBuf::from(path)).unwrap();
        let mut d = drawing();
        d.begin(20., 20., 0.5);
        for i in 21..450 {
            d.push(i as f32, 20., 0.5)
        }
        assert!(d.end());
        assert!(journal.checkpoint(&d).is_err());
        return;
    }
    let path = directory();
    let d = drawing();
    Recovery::open(&path).unwrap().checkpoint(&d).unwrap();
    let child = std::process::Command::new("bash")
        .args([
            "-ec",
            r#"trap '' XFSZ; ulimit -f 1; exec "$1" --exact short_write_keeps_prior_draft"#,
            "test",
        ])
        .arg(std::env::current_exe().unwrap())
        .env(CHILD, &path)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stderr)
    );
    assert_eq!(fs::metadata(path.join("writing")).unwrap().len(), 1024);
    assert_eq!(
        Recovery::open(&path)
            .unwrap()
            .restore()
            .unwrap()
            .unwrap()
            .pixels(),
        d.pixels()
    );
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn checksummed_but_unreadable_draft_cannot_replace_the_last_good_copy() {
    let path = directory();
    let mut journal = Recovery::open(&path).unwrap();
    let mut d = drawing();
    journal.checkpoint(&d).unwrap();
    let good = fs::read(path.join("draft-b")).unwrap();
    assert!(d.undo());
    journal.checkpoint(&d).unwrap();
    drop(journal);
    let mut bad = fs::read(path.join("draft-a")).unwrap();
    bad.truncate(bad.len() - 4);
    bad.push(0xc0);
    bad.extend(crc32fast::hash(&bad).to_le_bytes());
    fs::write(path.join("draft-a"), &bad).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    assert_eq!(
        journal.restore().unwrap().unwrap().pixels(),
        drawing().pixels()
    );
    journal.checkpoint(&d).unwrap();
    drop(journal);
    assert_eq!(good, fs::read(path.join("draft-b")).unwrap());
    let preserved = fs::read_dir(&path)
        .unwrap()
        .map(Result::unwrap)
        .find(|f| f.file_name().to_str().unwrap().starts_with("unreadable-2-"))
        .unwrap();
    assert_eq!(bad, fs::read(preserved.path()).unwrap());
    fs::write(path.join("draft-a"), &bad).unwrap();
    fs::write(path.join("draft-b"), &bad).unwrap();
    assert!(Recovery::open(&path).is_err());
    assert_eq!(bad, fs::read(path.join("draft-a")).unwrap());
    fs::remove_dir_all(path).unwrap();
}

#[cfg(unix)]
#[test]
fn private_draft_rejects_linked_slots() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let path = directory();
    Recovery::open(&path)
        .unwrap()
        .checkpoint(&drawing())
        .unwrap();
    for p in [&path, &path.join("draft-b")] {
        assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o077, 0);
    }
    symlink(path.join("draft-b"), path.join("draft-a")).unwrap();
    assert!(Recovery::open(&path).is_err());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn recovery_keeps_retained_history_at_the_erased_point_limit() {
    let path = directory();
    let mut d = Drawing::new(4, 4).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    let mut snapshots = Vec::new();
    for color in [0x003366, 0x880022, 0x00afca] {
        d.set_brush(color, 1.).unwrap();
        d.begin(1., 1., 1.);
        for i in 1..32768 {
            d.push(1. + (i % 2) as f32, 1., 1.);
        }
        assert!(d.end());
        snapshots.push(d.pixels().to_vec());
        d.begin_erase(1., 1.);
        assert!(d.end());
    }
    assert!(d.undo());
    journal.checkpoint(&d).unwrap();
    drop(journal);
    let mut d = Recovery::open(&path).unwrap().restore().unwrap().unwrap();
    assert_eq!(d.pixels(), snapshots[2]);
    assert!(d.redo());
    assert!(d.undo());
    assert!(d.undo());
    assert!(d.undo());
    assert_eq!(d.pixels(), snapshots[1]);
    assert!(d.undo());
    assert!(!d.can_undo());
    assert!(d.pixels().iter().all(|&x| x == 255));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn earlier_draft_upgrades_with_visible_ink_and_undo_redo_intact() {
    let path = directory();
    fs::create_dir(&path).unwrap();
    // Captured at 5c117b4 after erasing the fixture dot, adding another, then Undo.
    let old = include_bytes!("../../fixtures/pressure-v1.draft");
    fs::write(path.join("draft-b"), old).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    let mut d = journal.restore().unwrap().unwrap();
    let mut expected = drawing();
    expected.begin_erase(256., 400.);
    assert!(expected.end());
    assert_eq!(d.pixels(), expected.pixels());
    assert!(d.redo());
    expected.begin(211., 423., 1.);
    assert!(expected.end());
    assert_eq!(d.pixels(), expected.pixels());
    assert!(d.undo());
    assert!(d.undo());
    assert_eq!(d.pixels(), drawing().pixels());
    assert!((0..d.layer_count()).all(|i| d.layer_visible(i) == Some(true)));

    d.toggle_layer(1).unwrap();
    d.move_layer(1, 0).unwrap();
    d.delete_layer(1).unwrap();
    assert!(d.undo());
    journal.checkpoint(&d).unwrap();
    drop(journal);
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), old);
    assert!(fs::read(path.join("draft-a"))
        .unwrap()
        .starts_with(b"CROWDR07"));
    let mut recovered = Recovery::open(&path).unwrap().restore().unwrap().unwrap();
    assert_eq!(recovered.layer_visible(0), Some(false));
    assert_eq!(recovered.layer_id(0), d.layer_id(0));
    assert!(recovered.redo());
    assert!(d.redo());
    assert_eq!(recovered.pixels(), d.pixels());
    for _ in 0..3 {
        assert!(recovered.undo());
    }
    assert_eq!(recovered.pixels(), drawing().pixels());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn restored_layer_commands_must_target_existing_strokes_on_both_branches() {
    use serde_json::{json, Value};

    let path = directory();
    let mut d = drawing();
    d.toggle_layer(1).unwrap();
    d.move_layer(1, 2).unwrap();
    assert!(d.undo());
    Recovery::open(&path).unwrap().checkpoint(&d).unwrap();
    let file = path.join("draft-b");
    let bytes = fs::read(&file).unwrap();
    let payload: Value = rmp_serde::from_slice(&bytes[16..bytes.len() - 4]).unwrap();
    assert_eq!(payload["undo"][3], json!({"Toggle":1}));
    assert_eq!(payload["redo"][0], json!({"Move":[1,2]}));
    let write = |value: &Value| {
        let mut encoded = bytes[..16].to_vec();
        rmp_serde::encode::write(&mut encoded, value).unwrap();
        encoded.extend(crc32fast::hash(&encoded).to_le_bytes());
        fs::write(&file, encoded).unwrap();
    };
    write(&payload);
    let mut valid = Recovery::open(&path).unwrap().restore().unwrap().unwrap();
    assert!(valid.redo());
    assert_eq!(valid.layer_visible(2), Some(false));
    for (branch, slot, edit) in [
        ("undo", 3, json!({"Toggle":3})),
        ("redo", 0, json!({"Move":[3,0]})),
        ("redo", 0, json!({"Move":[0,3]})),
    ] {
        let mut bad = payload.clone();
        bad[branch][slot] = edit;
        write(&bad);
        assert!(Recovery::open(&path).is_err());
    }
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn layer_history_eviction_survives_recovery_at_both_ends_of_the_stack() {
    let path = directory();
    let mut d = Drawing::new(16, 16).unwrap();
    d.begin(8., 8., 1.);
    assert!(d.end());
    let ink = d.pixels().to_vec();
    for _ in 0..1025 {
        d.toggle_layer(0).unwrap();
    }
    let mut r = Recovery::open(&path).unwrap();
    for redo in [false, true] {
        r.checkpoint(&d).unwrap();
        d = r.restore().unwrap().unwrap();
        for i in 0..1024 {
            assert!(if redo { d.redo() } else { d.undo() });
            assert_eq!(d.layer_visible(0), Some(i % 2 == 0));
            assert_eq!(d.pixels() == ink, i % 2 == 0);
        }
        assert!(!if redo { d.redo() } else { d.undo() });
    }
    drop(r);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn upgrade_animation_draft_restores_both_branches_before_a_rename() {
    let dir = directory();
    fs::create_dir(&dir).unwrap();
    // The prior preview cleared Invert, captured a third frame, then undid the capture.
    let old = include_bytes!("../../fixtures/animation-v4.draft");
    fs::write(dir.join("draft-b"), old).unwrap();
    let mut journal = Recovery::open(&dir).unwrap();
    let mut d = journal.restore().unwrap().unwrap();
    assert_eq!(d.frame_count(), 2);
    assert_eq!(d.adjustment_count(0), 0);
    assert!(d.undo());
    let original = Drawing::decode(include_bytes!("../../fixtures/animation.crow")).unwrap();
    assert!(d.matches_project(&original));
    assert!(d.redo());
    assert!(d.redo());
    assert_eq!(d.animation().unwrap().duration(2), Some(370.));
    d.rename_layer(0, "Shadows".into()).unwrap();
    journal.checkpoint(&d).unwrap();
    drop(journal);
    assert_eq!(fs::read(dir.join("draft-b")).unwrap(), old);
    let mut reopened = Recovery::open(&dir).unwrap().restore().unwrap().unwrap();
    assert!(reopened.matches_project(&d));
    for _ in 0..3 {
        assert!(reopened.undo());
    }
    assert!(reopened.matches_project(&original));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copied_frame_is_one_undo_and_survives_a_selected_frame_restart() {
    let mut d = Drawing::new(64, 64).unwrap();
    d.begin(10., 15., 1.);
    d.push(50., 15., 1.);
    assert!(d.end());
    d.capture_frame(120).unwrap();
    let first = d.frame_pixels(0).unwrap();
    let original_name = d.layer_name(0).unwrap().to_owned();
    assert_eq!(d.copy_frame(0).unwrap(), 1);
    assert!(d.undo());
    assert_eq!(d.frame_count(), 1);
    assert_eq!(d.animation().unwrap().cel_id(0), None);
    assert!(d.redo());
    assert_eq!(d.animation().unwrap().current(), 1);
    d.rename_layer(0, "Copy".to_owned()).unwrap();
    d.begin(10., 45., 1.);
    d.push(50., 45., 1.);
    assert!(d.end());
    let second = d.frame_pixels(1).unwrap();
    assert_ne!(first, second);
    assert_eq!(d.frame_pixels(0).unwrap(), first);
    d.select_frame(0).unwrap();
    assert_eq!(d.layer_name(0), Some(original_name.as_str()));
    assert_eq!(d.pixels(), first);
    d.clear_frames().unwrap();
    assert!(d.undo());
    let path = directory();
    Recovery::open(&path).unwrap().checkpoint(&d).unwrap();
    let mut restored = Recovery::open(&path).unwrap().restore().unwrap().unwrap();
    assert!(restored.redo());
    assert_eq!(restored.frame_count(), 0);
    assert!(restored.undo());
    assert!(restored.undo());
    assert_eq!(restored.layer_name(0), Some("Copy"));
    assert_eq!(restored.pixels(), second);
    let mut reopened = Drawing::decode(&restored.encode().unwrap()).unwrap();
    assert_eq!(reopened.frame_pixels(0).unwrap(), first);
    assert_eq!(reopened.frame_pixels(1).unwrap(), second);
    reopened.select_frame(0).unwrap();
    assert_eq!(reopened.layer_count(), 1);
    assert_eq!(reopened.copy_frame(1).unwrap(), 2);
    assert_eq!(reopened.pixels(), second);
    assert_eq!(reopened.layer_count(), 2);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn web_cel_drawing_round_trips_without_an_opacity_map() {
    let bytes = include_bytes!("../../fixtures/web-cels.crow");
    let mut d = Drawing::decode(bytes).unwrap();
    let path = directory();
    let t = d.animation().unwrap();
    assert_ne!(t.cel_id(0), t.cel_id(1));
    let other = 1 - t.current();
    d.select_frame(other).unwrap();
    Recovery::open(&path).unwrap().checkpoint(&d).unwrap();
    let restored = Recovery::open(&path).unwrap().restore().unwrap().unwrap();
    assert_eq!(restored.animation().unwrap().current(), other);
    assert_eq!(restored.animation(), d.animation());
    assert!(Drawing::decode(&restored.encode().unwrap())
        .unwrap()
        .matches_project(&d));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn rename_v5_draft_migrates_both_history_stacks() {
    let path = directory();
    let mut journal = Recovery::open(&path).unwrap();
    let old = include_bytes!("../../fixtures/rename-v5.draft");
    fs::write(path.join("draft-b"), old).unwrap();
    drop(journal);
    journal = Recovery::open(&path).unwrap();
    let mut d = journal.restore().unwrap().unwrap();
    assert_eq!(d.layer_name(0), Some("From v5"));
    assert_eq!(d.layer_count(), 1);
    assert!(d.redo());
    assert_eq!(d.layer_count(), 2);
    assert!(d.undo() && d.undo());
    assert_ne!(d.layer_name(0), Some("From v5"));
    d.copy_frame(0).unwrap();
    journal.checkpoint(&d).unwrap();
    assert!(fs::read(path.join("draft-a"))
        .unwrap()
        .starts_with(b"CROWDR07"));
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), old);
    assert_eq!(journal.restore().unwrap().unwrap().frame_count(), 2);
    drop(journal);
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn older_drafts_keep_original_ink_when_mixed_with_new_pressure_lines() {
    // Captured together from the pre-coverage engine, with five overlapping passes.
    let saved = Drawing::decode(include_bytes!("../../fixtures/overlap.crow")).unwrap();
    for (raw, header) in [
        (
            include_bytes!("../../fixtures/ink-v4.draft").as_slice(),
            b"CROWDR04",
        ),
        (
            include_bytes!("../../fixtures/ink-v6.draft").as_slice(),
            b"CROWDR06",
        ),
    ] {
        let dir = directory();
        fs::create_dir_all(&dir).unwrap();
        assert!(raw.starts_with(header));
        fs::write(dir.join("draft-b"), raw).unwrap();
        let mut journal = Recovery::open(&dir).unwrap();
        let mut original = journal.restore().unwrap().unwrap();
        assert!(original.matches_project(&saved));
        assert_eq!(original.pixels(), saved.pixels());
        let legacy = original.pixels().to_vec();
        let prior = original.layer_pixels(0);
        original.begin(5., 14., 0.5);
        original.push(72., 14., 0.5);
        assert!(original.end());
        journal.checkpoint(&original).unwrap();
        assert_eq!(fs::read(dir.join("draft-b")).unwrap(), raw);
        assert!(fs::read(dir.join("draft-a"))
            .unwrap()
            .starts_with(b"CROWDR07"));
        drop(journal);
        let mut mixed = Recovery::open(&dir).unwrap().restore().unwrap().unwrap();
        assert_eq!(mixed.pixels(), original.pixels());
        assert_eq!(mixed.layer_pixels(0), prior);
        let copy = Drawing::decode(&mixed.encode().unwrap()).unwrap();
        assert_eq!(copy.pixels(), mixed.pixels());
        assert!(mixed.undo());
        assert_eq!(mixed.pixels(), legacy);
        assert!(mixed.redo());
        assert_eq!(mixed.pixels(), original.pixels());
        fs::remove_dir_all(dir).unwrap();
    }
}
