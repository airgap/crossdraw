use crossdraw_engine::{Drawing, Recovery};
use std::fs;
use std::path::{Path, PathBuf};

const LIMIT: usize = 36 * 1024 * 1024;

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("crossdraw-crash-{}", uuid::Uuid::new_v4()))
}

fn drawing() -> Drawing {
    Drawing::decode(include_bytes!("../../fixtures/pressure.crow")).unwrap()
}

fn stroke(d: &mut Drawing, x: f32) {
    d.begin(x, 300., 0.7);
    d.push(x + 60., 340., 0.7);
    assert!(d.end());
}

fn checkpoint(path: &Path, d: &Drawing) {
    Recovery::open(path).unwrap().checkpoint(d).unwrap();
}

fn restore(path: &Path) -> Drawing {
    Recovery::open(path).unwrap().restore().unwrap().unwrap()
}

// Pixels alone miss lost history, so compare both stacks and the change counter too.
fn same(a: &Drawing, b: &Drawing) -> bool {
    a.matches_project(b)
        && a.undo_len() == b.undo_len()
        && a.can_redo() == b.can_redo()
        && a.revision() == b.revision()
}

fn generation(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[8..16].try_into().unwrap())
}

fn reseal(bytes: &[u8], generation: u64) -> Vec<u8> {
    let mut out = bytes[..bytes.len() - 4].to_vec();
    out[8..16].copy_from_slice(&generation.to_le_bytes());
    out.extend(crc32fast::hash(&out).to_le_bytes());
    out
}

fn extra_files(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path)
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter(|n| !["session.lock", "draft-a", "draft-b"].contains(&n.as_str()))
        .collect();
    names.sort();
    names
}

// Two published generations: `older` (gen 1, draft-b) and `newer` (gen 2, draft-a).
fn two_generations(path: &Path) -> (Drawing, Drawing) {
    let older = drawing();
    checkpoint(path, &older);
    let mut newer = drawing();
    assert!(newer.undo());
    checkpoint(path, &newer);
    assert_eq!(generation(&fs::read(path.join("draft-b")).unwrap()), 1);
    assert_eq!(generation(&fs::read(path.join("draft-a")).unwrap()), 2);
    (older, newer)
}

#[test]
fn every_checkpoint_leaves_the_previous_generation_byte_for_byte() {
    let path = directory();
    let edits: [fn(&mut Drawing); 6] = [
        |_| {},
        |d| assert!(d.undo()),
        |d| assert!(d.redo()),
        |d| stroke(d, 300.),
        |d| assert!(d.undo()),
        |d| stroke(d, 420.),
    ];
    let mut d = drawing();
    let mut previous: Option<(&str, Vec<u8>)> = None;
    for (step, edit) in (1u64..).zip(edits) {
        edit(&mut d);
        checkpoint(&path, &d);
        let (written, other) = if step % 2 == 1 {
            ("draft-b", "draft-a")
        } else {
            ("draft-a", "draft-b")
        };
        let bytes = fs::read(path.join(written)).unwrap();
        assert_eq!(generation(&bytes), step);
        if let Some((name, kept)) = &previous {
            assert_eq!(*name, other);
            assert_eq!(&fs::read(path.join(other)).unwrap(), kept);
        }
        assert!(same(&restore(&path), &d), "step {step}");
        assert!(extra_files(&path).is_empty());
        previous = Some((written, bytes));
    }
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn newest_generation_wins_whichever_slot_holds_it() {
    let path = directory();
    let (_, newer) = two_generations(&path);
    let first = fs::read(path.join("draft-b")).unwrap();
    let second = fs::read(path.join("draft-a")).unwrap();
    fs::write(path.join("draft-a"), &first).unwrap();
    fs::write(path.join("draft-b"), &second).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    assert!(same(&journal.restore().unwrap().unwrap(), &newer));
    let mut next = newer;
    stroke(&mut next, 500.);
    journal.checkpoint(&next).unwrap();
    drop(journal);
    // Only the slot holding generation 1 may be replaced.
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), second);
    assert_eq!(generation(&fs::read(path.join("draft-a")).unwrap()), 3);
    assert!(same(&restore(&path), &next));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn damaged_newer_slot_falls_back_without_touching_the_older_one() {
    let path = directory();
    let (older, newer) = two_generations(&path);
    let full = fs::read(path.join("draft-a")).unwrap();
    let kept = fs::read(path.join("draft-b")).unwrap();
    let mut variants: Vec<Vec<u8>> = [0, 6, 7, 8, 16, 20, 21, full.len() / 2]
        .into_iter()
        .chain([full.len() - 4, full.len() - 1])
        .map(|len| full[..len].to_vec())
        .collect();
    // Past the magic, any single flipped bit must fail the checksum.
    for at in [8, 15, 16, full.len() / 2, full.len() - 5, full.len() - 1] {
        let mut flipped = full.clone();
        flipped[at] ^= 0x10;
        variants.push(flipped);
    }
    let mut longer = full.clone();
    longer.push(0);
    variants.push(longer);
    for damaged in &variants {
        fs::write(path.join("draft-a"), damaged).unwrap();
        let journal = Recovery::open(&path).unwrap();
        assert!(same(&journal.restore().unwrap().unwrap(), &older));
        drop(journal);
        assert_eq!(&fs::read(path.join("draft-a")).unwrap(), damaged);
        assert_eq!(fs::read(path.join("draft-b")).unwrap(), kept);
        assert!(extra_files(&path).is_empty());
    }
    let mut journal = Recovery::open(&path).unwrap();
    journal.checkpoint(&newer).unwrap();
    drop(journal);
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), kept);
    assert_eq!(fs::read(path.join("draft-a")).unwrap(), full);
    assert!(same(&restore(&path), &newer));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn unknown_draft_version_in_either_slot_blocks_open_and_changes_nothing() {
    let path = directory();
    let mut newer = Drawing::new(16, 16).unwrap();
    newer.new_raster().unwrap();
    newer.capture_frame(120).unwrap();
    checkpoint(&path, &newer);
    newer.copy_frame(0).unwrap();
    checkpoint(&path, &newer);
    // The shared drawing still writes 07. The independent copy uses the newest format.
    let latest = fs::read(path.join("draft-a")).unwrap();
    let version: u8 = std::str::from_utf8(&latest[6..8]).unwrap().parse().unwrap();
    assert!(latest.starts_with(b"CROWDR08"));
    assert!(fs::read(path.join("draft-b"))
        .unwrap()
        .starts_with(b"CROWDR07"));
    for (slot, other) in [("draft-a", "draft-b"), ("draft-b", "draft-a")] {
        let original = fs::read(path.join(slot)).unwrap();
        let kept = fs::read(path.join(other)).unwrap();
        let mut future = original.clone();
        future[6..8].copy_from_slice(format!("{:02}", version + 1).as_bytes());
        let future = reseal(&future, 9);
        fs::write(path.join(slot), &future).unwrap();
        assert!(Recovery::open(&path).is_err());
        assert_eq!(fs::read(path.join(slot)).unwrap(), future);
        assert_eq!(fs::read(path.join(other)).unwrap(), kept);
        assert!(extra_files(&path).is_empty());
        fs::write(path.join(slot), &original).unwrap();
        assert!(same(&restore(&path), &newer));
    }
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn newer_unreadable_draft_in_the_second_slot_is_set_aside_before_reuse() {
    let path = directory();
    let (older, newer) = two_generations(&path);
    let good = fs::read(path.join("draft-b")).unwrap();
    let mut bad = fs::read(path.join("draft-a")).unwrap();
    bad.truncate(bad.len() - 4);
    bad.push(0xc0);
    bad.extend(crc32fast::hash(&bad).to_le_bytes());
    // Slot order reversed from the published layout: good gen 1 first, bad gen 2 second.
    fs::write(path.join("draft-a"), &good).unwrap();
    fs::write(path.join("draft-b"), &bad).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    assert!(!path.join("draft-b").exists());
    let aside = extra_files(&path);
    assert_eq!(aside.len(), 1);
    assert!(aside[0].starts_with("unreadable-2-"));
    assert_eq!(fs::read(path.join(&aside[0])).unwrap(), bad);
    assert!(same(&journal.restore().unwrap().unwrap(), &older));
    journal.checkpoint(&newer).unwrap();
    drop(journal);
    assert_eq!(fs::read(path.join("draft-a")).unwrap(), good);
    assert_eq!(generation(&fs::read(path.join("draft-b")).unwrap()), 2);
    assert_eq!(extra_files(&path), aside);
    assert_eq!(fs::read(path.join(&aside[0])).unwrap(), bad);
    assert!(same(&restore(&path), &newer));
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn complete_but_unpublished_write_is_never_restored() {
    let path = directory();
    let staging = directory();
    let older = drawing();
    checkpoint(&path, &older);
    let published = fs::read(path.join("draft-b")).unwrap();
    let mut ahead = drawing();
    stroke(&mut ahead, 200.);
    checkpoint(&staging, &ahead);
    // A crash after syncing the temporary file but before the rename.
    let pending = reseal(&fs::read(staging.join("draft-b")).unwrap(), 2);
    fs::write(path.join("writing"), &pending).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    assert!(same(&journal.restore().unwrap().unwrap(), &older));
    let mut next = drawing();
    assert!(next.undo());
    journal.checkpoint(&next).unwrap();
    drop(journal);
    assert!(extra_files(&path).is_empty());
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), published);
    assert_eq!(generation(&fs::read(path.join("draft-a")).unwrap()), 2);
    assert!(same(&restore(&path), &next));
    fs::remove_dir_all(path).unwrap();
    fs::remove_dir_all(staging).unwrap();
}

#[test]
fn exhausted_generation_counter_refuses_to_replace_any_draft() {
    let path = directory();
    let d = drawing();
    checkpoint(&path, &d);
    let last = reseal(&fs::read(path.join("draft-b")).unwrap(), u64::MAX);
    fs::write(path.join("draft-b"), &last).unwrap();
    let mut journal = Recovery::open(&path).unwrap();
    assert!(same(&journal.restore().unwrap().unwrap(), &d));
    let mut next = drawing();
    assert!(next.undo());
    assert!(journal.checkpoint(&next).is_err());
    assert!(same(&journal.restore().unwrap().unwrap(), &d));
    drop(journal);
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), last);
    assert!(!path.join("draft-a").exists());
    assert!(extra_files(&path).is_empty());
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn oversized_slot_is_ignored_even_with_a_valid_checksum() {
    let path = directory();
    let older = drawing();
    checkpoint(&path, &older);
    let kept = fs::read(path.join("draft-b")).unwrap();
    // One byte over the bound is still read whole and its checksum holds, so only the
    // size check keeps it from being set aside as an unreadable newer draft.
    let mut huge = kept[..8].to_vec();
    huge.extend(99u64.to_le_bytes());
    huge.resize(LIMIT + 1 - 4, 0);
    huge.extend(crc32fast::hash(&huge).to_le_bytes());
    fs::write(path.join("draft-a"), &huge).unwrap();
    drop(huge);
    let mut journal = Recovery::open(&path).unwrap();
    assert!(same(&journal.restore().unwrap().unwrap(), &older));
    assert!(extra_files(&path).is_empty());
    let mut next = drawing();
    assert!(next.undo());
    journal.checkpoint(&next).unwrap();
    drop(journal);
    let replaced = fs::read(path.join("draft-a")).unwrap();
    assert!(replaced.len() < LIMIT);
    assert_eq!(generation(&replaced), 2);
    assert_eq!(fs::read(path.join("draft-b")).unwrap(), kept);
    assert!(same(&restore(&path), &next));
    fs::remove_dir_all(path).unwrap();
}
