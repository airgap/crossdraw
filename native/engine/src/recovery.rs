use super::timeline::{check_state, recel};
use super::{Drawing, Edit, Stroke, MAX_POINTS, MAX_RASTER, MAX_STROKES};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"CROWDR07";
const RASTER_CELS: &[u8; 8] = b"CROWDR08";

const LIMIT: u64 = 36 * 1024 * 1024;
const CORRUPT: &str = "Invalid draft. Keep the recovery directory for inspection.";

fn supported(bytes: &[u8]) -> bool {
    bytes.starts_with(RASTER_CELS)
        || bytes.starts_with(MAGIC)
        || bytes.starts_with(b"CROWDR06")
        || bytes.starts_with(b"CROWDR05")
        || bytes.starts_with(b"CROWDR04")
        || bytes.starts_with(b"CROWDR03")
        || bytes.starts_with(b"CROWDR01")
        || bytes.starts_with(b"CROWDR02")
}

/// The open file owns the OS lock until the last drawing window closes.
pub struct Recovery {
    dir: PathBuf,
    _lock: File,
    #[cfg(target_os = "linux")]
    owner: u32,
    current: usize,
    generation: u64,
}

#[cfg(target_os = "linux")]
impl Drop for Recovery {
    fn drop(&mut self) {
        // Forked descriptors share this flock until exec. Release it explicitly in
        // the owner only, so a child can neither delay reopen nor unlock its parent.
        if self.owner == std::process::id() {
            if let Err(error) = self._lock.unlock() {
                eprintln!("Could not release recovery lock: {error}");
            }
        }
    }
}

fn slot(dir: &Path, index: usize) -> PathBuf {
    dir.join(["draft-a", "draft-b"][index])
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => (),
        Ok(_) => return Err("Expected a regular recovery file".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let f = File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    f.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(Some(bytes))
}

fn generation(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 21 || bytes.len() as u64 > LIMIT || !supported(bytes) {
        return None;
    }
    let end = bytes.len() - 4;
    if bytes[end..] != crc32fast::hash(&bytes[..end]).to_le_bytes() {
        return None;
    }
    Some(u64::from_le_bytes(bytes[8..16].try_into().unwrap()))
}

fn decode(bytes: &[u8]) -> Result<Drawing, String> {
    let payload = &bytes[16..bytes.len() - 4];
    let mut reader = rmp_serde::Deserializer::new(std::io::Cursor::new(payload));
    reader.set_max_depth(16);
    let drawing: Drawing = serde::Deserialize::deserialize(&mut reader).map_err(|_| CORRUPT)?;
    if reader.position() != payload.len() as u64 {
        return Err(CORRUPT.into());
    }
    drawing.validate_draft()?;
    Ok(drawing)
}

impl Recovery {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .recursive(true)
            .create(dir)
            .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
            if !meta.is_dir() || meta.permissions().mode() & 0o002 != 0 {
                return Err("Choose a private recovery directory".into());
            }
        }
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("session.lock"))
            .map_err(|e| e.to_string())?;
        #[cfg(target_os = "android")]
        {
            use std::os::fd::AsRawFd;
            // Android lacks std's file locking backend. The owned descriptor stays open
            // for the session and the kernel releases its flock on close or process death.
            if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == -1 {
                return Err(format!(
                    "Cannot lock recovery folder. {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        #[cfg(not(target_os = "android"))]
        lock.try_lock().map_err(|e| {
            format!("Cannot lock recovery folder. Close other preview windows. {e}")
        })?;
        let mut journal = Self {
            dir: dir.to_owned(),
            _lock: lock,
            #[cfg(target_os = "linux")]
            owner: std::process::id(),
            current: 0,
            generation: 0,
        };
        let mut found = false;
        let mut unreadable = None;
        for index in 0..2 {
            if let Some(bytes) = read(&slot(dir, index))? {
                found = true;
                if bytes.starts_with(b"CROWDR") && bytes.len() >= 8 && !supported(&bytes) {
                    return Err(
                        "Unknown draft version. Open it with the version that created it.".into(),
                    );
                }
                if let Some(seq) = generation(&bytes) {
                    if seq > journal.generation {
                        if decode(&bytes).is_ok() {
                            journal.generation = seq;
                            journal.current = index;
                        } else {
                            unreadable = Some((index, seq));
                        }
                    }
                }
            }
        }
        if found && journal.generation == 0 {
            return Err(CORRUPT.into());
        }
        // A valid checksum with an unreadable payload may indicate an incompatible
        // writer. Keep that newer file before the next edit reuses its slot.
        if let Some((index, seq)) = unreadable.filter(|(_, seq)| *seq > journal.generation) {
            let name = format!("unreadable-{seq}-{}", uuid::Uuid::new_v4());
            fs::rename(slot(dir, index), dir.join(name)).map_err(|e| e.to_string())?;
            journal.sync_dir()?;
        }
        Ok(journal)
    }

    fn check_owner(&self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if self.owner != std::process::id() {
            return Err("Cannot use another process's recovery session".into());
        }
        Ok(())
    }

    pub fn restore(&self) -> Result<Option<Drawing>, String> {
        self.check_owner()?;
        if self.generation == 0 {
            return Ok(None);
        }
        let bytes = read(&slot(&self.dir, self.current))?.ok_or(CORRUPT)?;
        if generation(&bytes) != Some(self.generation) {
            return Err(CORRUPT.into());
        }
        let mut d = decode(&bytes)?;
        d.pixels = vec![255; d.width as usize * d.height as usize * 4];
        d.replay();
        Ok(Some(d))
    }

    pub fn checkpoint(&mut self, drawing: &Drawing) -> Result<(), String> {
        self.check_owner()?;
        if drawing.pending.is_some() {
            return Err("Finish the stroke before checkpointing".into());
        }
        let next = self.generation.checked_add(1).ok_or(CORRUPT)?;
        let bytes = draft(drawing, next)?;
        // Replace only the older generation. Interrupted writes never truncate the last good file.
        let index = 1 - self.current;
        let path = slot(&self.dir, index);
        let temp = self.dir.join("writing");
        remove(&temp)?;
        let mut options = File::options();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        if read(&temp)?.as_ref() != Some(&bytes) {
            return Err("Draft verification failed".into());
        }
        fs::rename(&temp, &path).map_err(|e| e.to_string())?;

        self.current = index;
        self.generation = next;
        self.sync_dir()
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.check_owner()?;
        remove(&self.dir.join("writing"))?;
        remove(&slot(&self.dir, 1 - self.current))?;
        remove(&slot(&self.dir, self.current))?;
        self.generation = 0;
        self.sync_dir()
    }

    fn sync_dir(&self) -> Result<(), String> {
        #[cfg(unix)]
        File::open(&self.dir)
            .and_then(|file| file.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn draft(drawing: &Drawing, generation: u64) -> Result<Vec<u8>, String> {
    // Old readers quarantine a checksummed 07 draft they cannot replay and may
    // resume an older slot. An unknown version stops them before either slot moves.
    let history = || drawing.undo.iter().chain(&drawing.redo);
    let has_cels = drawing.animation().and_then(|t| t.cel_id(0)).is_some()
        || history().any(|edit| match edit {
            Edit::Animation(Some(t)) | Edit::Cels(Some(t), _) => t.cel_id(0).is_some(),
            _ => false,
        });
    let magic = if has_cels
        && (drawing.raster_bytes() != 0 || history().any(|edit| edit.raster_bytes() != 0))
    {
        RASTER_CELS
    } else {
        MAGIC
    };
    let mut bytes = magic.to_vec();
    bytes.extend(generation.to_le_bytes());
    // Named fields: positional arrays cannot tell which of a frame's optional
    // opacity table and cel ID was omitted. Earlier array drafts still decode.
    rmp_serde::encode::write_named(&mut bytes, drawing).map_err(|e| e.to_string())?;
    bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
    if bytes.len() as u64 > LIMIT {
        return Err("Draft exceeds the recovery limit".into());
    }
    Ok(bytes)
}

fn remove(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

impl Drawing {
    fn validate_draft(&self) -> Result<(), String> {
        if self.width == 0
            || self.height == 0
            || self.width > 8192
            || self.height > 8192
            || self.width * self.height > 4096 * 4096
            || self.undo.len() + self.redo.len() > MAX_STROKES
            || self.revision > u64::MAX / 2
            || self.created.len() > 128
            || !self.valid_metadata()
        {
            return Err(CORRUPT.into());
        }
        self.brush.validate()?;
        let history = || self.undo.iter().chain(&self.redo);
        if let Some(t) = self.animation() {
            t.validate()?;
        }
        for edit in history() {
            if let Edit::Animation(Some(t)) | Edit::Cels(Some(t), _) = edit {
                t.validate()?;
            }
        }
        let text = |id: &str| !id.is_empty() && id != "__proto__" && id.len() <= 128;
        if !text(&self.id) || !text(&self.board) || self.id == self.board {
            return Err(CORRUPT.into());
        }
        // ID uniqueness depends on the state, since cel copies repeat layer IDs.
        // The branch walk below checks it for every reachable state.
        let mut held: Vec<&Stroke> = self
            .strokes
            .iter()
            .chain(self.cels.values().flatten())
            .collect();
        for edit in history() {
            match edit {
                Edit::Restore(paths) => held.extend(paths.iter().map(|(_, s)| s)),
                Edit::Replace(_, s) => held.push(s),
                Edit::Cels(_, cels) => held.extend(cels.iter().flat_map(|(_, layers)| layers)),
                _ => {}
            }
        }
        let mut total = 0;
        let mut bytes: usize = history()
            .filter_map(|e| match e {
                Edit::Pixels(_, _, _, patch) => Some(patch.len()),
                _ => None,
            })
            .sum();
        for stroke in held {
            stroke.brush.validate()?;
            super::effects::validate(&stroke.effects)?;
            total += stroke.points.len();
            bytes += stroke.raster_bytes();
            if total > 3 * MAX_POINTS
                || bytes > 3 * MAX_RASTER
                || !text(&stroke.id)
                || !text(&stroke.path_id)
                || stroke.name.len() > 128
                || !(0.0..=1.).contains(&stroke.opacity)
            {
                return Err(CORRUPT.into());
            }
            if let Some(rgba) = &stroke.raster {
                if rgba.len() != (self.width * self.height * 4) as usize
                    || !stroke.points.is_empty()
                    || stroke.length != 0.
                    || stroke.single_coverage
                    || stroke.brush != super::DEFAULT_BRUSH
                {
                    return Err(CORRUPT.into());
                }
                continue;
            }
            if stroke.points.is_empty() {
                return Err(CORRUPT.into());
            }
            let mut previous = stroke.points[0];
            let mut length = 0.;
            for (i, &p) in stroke.points.iter().enumerate() {
                if !(0.0..=self.width as f32).contains(&p.x)
                    || !(0.0..=self.height as f32).contains(&p.y)
                    || !(0.15..=1.).contains(&p.width)
                {
                    return Err(CORRUPT.into());
                }
                let step = p.distance(previous);
                if i > 0 && step == 0. {
                    return Err(CORRUPT.into());
                }
                length += step;
                previous = p;
            }
            if length != stroke.length {
                return Err(CORRUPT.into());
            }
        }
        // Check both branches before any restored index is used in a destructive edit.
        check_branch(self, self.undo.iter().rev())?;
        check_branch(self, self.redo.iter().rev())
    }
}

// Walks the board, the inactive cels and the timeline together, because a
// timeline edit may swap which cel later index-based edits address.
fn check_branch<'a>(d: &'a Drawing, edits: impl Iterator<Item = &'a Edit>) -> Result<(), String> {
    let stride = d.width as usize * 4;
    let reserved = [d.id.as_str(), d.board.as_str()];
    let mut timeline = d.animation();
    let mut live: Vec<&Stroke> = d.strokes.iter().collect();
    let mut cels: BTreeMap<&str, Vec<&Stroke>> = d
        .cels
        .iter()
        .map(|(id, layers)| (id.as_str(), layers.iter().collect()))
        .collect();
    check_state(timeline, &live, &cels, reserved).map_err(|_| CORRUPT)?;
    for edit in edits {
        match edit {
            Edit::Pixels(index, start, span, patch) => {
                let len = live.get(*index).ok_or(CORRUPT)?.raster_bytes();
                if patch.is_empty()
                    || *span == 0
                    || *span > stride
                    || !span.is_multiple_of(4)
                    || !start.is_multiple_of(4)
                    || *start >= len
                    || start % stride + span > stride
                    || !patch.len().is_multiple_of(*span)
                    || patch.len() / span > (len / stride - start / stride)
                {
                    return Err(CORRUPT.into());
                }
            }
            Edit::Replace(index, stroke) => {
                let current = live.get_mut(*index).ok_or(CORRUPT)?;
                if current.id != stroke.id
                    || current.path_id != stroke.path_id
                    || current.raster.is_some() != stroke.raster.is_some()
                {
                    return Err(CORRUPT.into());
                }
                *current = stroke;
            }
            Edit::Style(i, opacity, _) => {
                if *i >= live.len() || !(0.0..=1.).contains(opacity) {
                    return Err(CORRUPT.into());
                }
            }
            Edit::Effects(index, effects) => {
                if *index >= live.len() {
                    return Err(CORRUPT.into());
                }
                super::effects::validate(effects)?;
            }
            Edit::Rename(i, name) => {
                if *i >= live.len() || name.len() > 128 {
                    return Err(CORRUPT.into());
                }
            }
            Edit::Animation(next) | Edit::Cels(next, _) => {
                let added: &[(String, Vec<Stroke>)] = match edit {
                    Edit::Cels(_, added) => added,
                    _ => &[],
                };
                let next = next.as_deref();
                match recel(timeline, next) {
                    None if !added.is_empty() => return Err(CORRUPT.into()),
                    None => {}
                    Some(r) => {
                        let ids: BTreeSet<&str> = added.iter().map(|(id, _)| id.as_str()).collect();
                        if ids.len() != added.len() || ids != r.added {
                            return Err(CORRUPT.into());
                        }
                        cels.insert(r.from, std::mem::take(&mut live));
                        cels.extend(
                            added
                                .iter()
                                .map(|(id, layers)| (id.as_str(), layers.iter().collect())),
                        );
                        for id in &r.removed {
                            cels.remove(id);
                        }
                        live = cels.remove(r.to).ok_or(CORRUPT)?;
                    }
                }
                timeline = next;
            }
            Edit::Toggle(i) => {
                if *i >= live.len() {
                    return Err(CORRUPT.into());
                }
            }
            Edit::Move(from, to) => {
                if *from >= live.len() || *to >= live.len() {
                    return Err(CORRUPT.into());
                }
                let stroke = live.remove(*from);
                live.insert(*to, stroke);
            }
            Edit::Remove(indices) => {
                for &i in indices.iter().rev() {
                    if i >= live.len() {
                        return Err(CORRUPT.into());
                    }
                    live.remove(i);
                }
            }
            Edit::Restore(paths) => {
                for (i, s) in paths.iter().rev() {
                    if *i > live.len() {
                        return Err(CORRUPT.into());
                    }
                    live.insert(*i, s);
                }
            }
        }
        check_state(timeline, &live, &cels, reserved).map_err(|_| CORRUPT)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::fixtures::{animated, line};

    fn reopen(bytes: &[u8]) -> Result<Drawing, String> {
        let mut d = decode(bytes)?;
        d.pixels = vec![255; d.width as usize * d.height as usize * 4];
        d.replay();
        Ok(d)
    }

    #[test]
    fn cel_drafts_keep_their_history() {
        let mut d = animated();
        let bytes = draft(&d, 3).unwrap();
        assert!(bytes.starts_with(MAGIC));
        assert_eq!(generation(&bytes), Some(3));
        let mut r = reopen(&bytes).unwrap();
        assert!(r.matches_project(&d));
        while d.undo() {
            assert!(r.undo());
            assert!(r.matches_project(&d));
        }
        assert!(!r.undo());
        while d.redo() {
            assert!(r.redo());
            assert!(r.matches_project(&d));
        }
        assert!(!r.redo());
    }

    #[test]
    fn version_4_array_drafts_still_open() {
        let mut d = Drawing::new(16, 16).unwrap();
        line(&mut d, 2.);
        d.capture_frame(100).unwrap();
        // Replay so the comparison covers composited pixels rather than live ink.
        assert!(d.undo() && d.redo());
        let mut bytes = b"CROWDR04".to_vec();
        bytes.extend(1u64.to_le_bytes());
        rmp_serde::encode::write(&mut bytes, &d).unwrap();
        // Version 4 drawings were 14-field arrays that ended before the cel table.
        assert_eq!(bytes[16], 0x9f);
        assert_eq!(bytes.pop(), Some(0x80));
        bytes[16] = 0x9e;
        bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
        assert_eq!(generation(&bytes), Some(1));
        let mut r = reopen(&bytes).unwrap();
        assert!(r.matches_project(&d));
        assert!(r.undo() && d.undo());
        assert!(r.matches_project(&d));
    }

    #[test]
    fn raster_cels_recover_independent_pixels_and_history() {
        let mut d = Drawing::new(16, 16).unwrap();
        let paint = d
            .add_raster("Sky".into(), [20, 30, 80, 255].repeat(256))
            .unwrap();
        d.capture_frame(120).unwrap();
        let original = d.frame_pixels(0).unwrap();
        let id = d.layer_id(paint).unwrap().to_owned();
        assert_eq!(d.copy_frame(0).unwrap(), 1);
        assert_eq!(d.layer_id(paint), Some(id.as_str()));
        d.set_brush(0xee8800, 2.).unwrap();
        d.fill_raster(paint, 0, 0, Default::default()).unwrap();
        let sunset = d.frame_pixels(1).unwrap();
        assert_ne!(original, sunset);
        assert_eq!(original, d.frame_pixels(0).unwrap());
        let bytes = draft(&d, 1).unwrap();
        assert!(bytes.starts_with(RASTER_CELS));
        let mut r = reopen(&bytes).unwrap();
        assert!(r.matches_project(&d));
        assert!(r.undo());
        assert_eq!(r.frame_pixels(1).unwrap(), original);
        assert!(r.undo());
        assert_eq!(r.frame_count(), 1);
        let redo_only = draft(&r, 2).unwrap();
        assert!(redo_only.starts_with(RASTER_CELS));
        r = reopen(&redo_only).unwrap();
        assert_eq!(r.frame_pixels(0).unwrap(), original);
        assert!(r.redo() && r.redo());
        assert!(r.matches_project(&d));
        assert_eq!(r.copy_frame(0).unwrap(), 1);
        assert_eq!(r.frame_pixels(1).unwrap(), original);
        assert_eq!(r.frame_pixels(2).unwrap(), sunset);
        r.select_frame(2).unwrap();
        let mut reopened = Drawing::decode(&r.encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&r));
        for (i, color) in [&original, &original, &sunset].into_iter().enumerate() {
            reopened.select_frame(i).unwrap();
            assert_eq!(reopened.pixels(), color);
        }
    }

    #[test]
    fn inactive_raster_cels_count_toward_every_pixel_limit() {
        let mut d = Drawing::new(1024, 1024).unwrap();
        d.new_raster().unwrap();
        d.capture_frame(100).unwrap();
        d.copy_frame(0).unwrap();
        let revision = d.revision();
        assert!(d.new_raster().is_err());
        assert!(d.duplicate_layer(0).is_err());
        assert!(d.copy_frame(0).is_err());
        assert_eq!(d.revision(), revision);
        assert!(Drawing::decode(&d.encode().unwrap())
            .unwrap()
            .matches_project(&d));
        assert!(d.undo());
        assert_eq!(d.frame_count(), 1);
        d.new_raster().unwrap();
        assert!(d.copy_frame(0).is_err());
        assert!(d.animation().unwrap().cel_id(0).is_none());
        assert_eq!(d.frame_count(), 1);
    }

    #[test]
    fn drafts_with_inconsistent_cels_are_rejected() {
        let cases: &[fn(&mut Drawing)] = &[
            |d| {
                d.cels.insert("orphan".into(), Vec::new());
            },
            |d| {
                let active = d.animation().unwrap().cel_id(0).unwrap().to_owned();
                d.cels.insert(active, Vec::new());
            },
            |d| {
                let repeated = d.strokes[0].clone();
                d.cels.values_mut().next().unwrap().push(repeated);
            },
            |d| {
                let mut paint = Drawing::new(16, 16).unwrap();
                let index = paint.add_raster("Paint".into(), vec![0; 1024]).unwrap();
                let layer = paint.strokes.remove(index);
                d.cels.values_mut().next().unwrap().push(layer.clone());
                d.strokes.push(layer);
            },
            |d| {
                let Some(Edit::Animation(t)) = d.undo.pop_back() else {
                    panic!("selection is the last edit");
                };
                d.undo
                    .push_back(Edit::Cels(t, vec![("bogus".into(), Vec::new())]));
            },
        ];
        for case in cases {
            let mut d = animated();
            case(&mut d);
            assert!(decode(&draft(&d, 1).unwrap()).is_err());
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_descriptor_inherited_during_spawn_does_not_delay_reopening() {
    let path = std::env::temp_dir().join(format!("crossdraw-lock-{}", uuid::Uuid::new_v4()));
    let mut session = Recovery::open(&path).unwrap();
    let drawing = Drawing::new(160, 80).unwrap();
    session.checkpoint(&drawing).unwrap();
    // fork and dup both share the original open file description.
    let inherited = session._lock.try_clone().unwrap();
    assert!(Recovery::open(&path).is_err());
    drop(session);
    let next = Recovery::open(&path).unwrap();
    assert_eq!(next.restore().unwrap().unwrap().pixels(), drawing.pixels());
    drop(inherited);
    assert!(Recovery::open(&path).is_err());
    drop(next);
    fs::remove_dir_all(path).unwrap();
}
