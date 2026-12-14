use super::{Drawing, Edit, Stroke, MAX_POINTS, MAX_STROKES, MAX_TRAVEL};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"CROWDR05";

const LIMIT: u64 = 36 * 1024 * 1024;
const CORRUPT: &str = "Invalid draft. Keep the recovery directory for inspection.";

fn supported(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
        || bytes.starts_with(b"CROWDR04")
        || bytes.starts_with(b"CROWDR03")
        || bytes.starts_with(b"CROWDR01")
        || bytes.starts_with(b"CROWDR02")
}

/// The open file owns the OS lock until the last drawing window closes.
pub struct Recovery {
    dir: PathBuf,
    _lock: File,
    current: usize,
    generation: u64,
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
        let mut current = 0;
        let mut newest = 0;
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
                    if seq > newest {
                        if decode(&bytes).is_ok() {
                            newest = seq;
                            current = index;
                        } else {
                            unreadable = Some((index, seq));
                        }
                    }
                }
            }
        }
        if found && newest == 0 {
            return Err(CORRUPT.into());
        }
        let journal = Self {
            dir: dir.to_owned(),
            _lock: lock,
            current,
            generation: newest,
        };
        // A valid checksum with an unreadable payload may indicate an incompatible
        // writer. Keep that newer file before the next edit reuses its slot.
        if let Some((index, seq)) = unreadable.filter(|(_, seq)| *seq > newest) {
            let name = format!("unreadable-{seq}-{}", uuid::Uuid::new_v4());
            fs::rename(slot(dir, index), dir.join(name)).map_err(|e| e.to_string())?;
            journal.sync_dir()?;
        }
        Ok(journal)
    }

    pub fn restore(&self) -> Result<Option<Drawing>, String> {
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
        if drawing.pending.is_some() {
            return Err("Finish the stroke before checkpointing".into());
        }
        let next = self.generation.checked_add(1).ok_or(CORRUPT)?;
        let mut bytes = MAGIC.to_vec();
        bytes.extend(next.to_le_bytes());
        rmp_serde::encode::write(&mut bytes, drawing).map_err(|e| e.to_string())?;
        bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
        if bytes.len() as u64 > LIMIT {
            return Err("Draft exceeds the recovery limit".into());
        }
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
        if let Some(t) = self.animation() {
            t.validate()?;
        }
        for edit in self.undo.iter().chain(&self.redo) {
            if let Edit::Animation(Some(t)) = edit {
                t.validate()?;
            }
        }
        let mut ids = std::collections::HashSet::new();
        let mut unique = |id: &String| {
            !id.is_empty() && id != "__proto__" && id.len() <= 128 && ids.insert(id.clone())
        };
        if !unique(&self.id) || !unique(&self.board) {
            return Err(CORRUPT.into());
        }
        let mut total = 0;
        let mut bytes: usize = self
            .undo
            .iter()
            .chain(&self.redo)
            .filter_map(|e| match e {
                Edit::Pixels(_, _, _, patch) => Some(patch.len()),
                _ => None,
            })
            .sum();
        // Replacements reuse both IDs. The branch walk below verifies their owner.
        for (stroke, replacement) in self.strokes.iter().map(|s| (s, false)).chain(
            self.undo.iter().chain(&self.redo).flat_map(|op| {
                let paths: &[(usize, Stroke)] = match op {
                    Edit::Restore(paths) => paths,
                    _ => &[],
                };
                let previous = if let Edit::Replace(_, s) = op {
                    Some((s.as_ref(), true))
                } else {
                    None
                };
                paths.iter().map(|(_, s)| (s, false)).chain(previous)
            }),
        ) {
            stroke.brush.validate()?;
            super::effects::validate(&stroke.effects)?;
            total += stroke.points.len();
            bytes += stroke.raster_bytes();
            if total > 3 * MAX_POINTS
                || bytes > 3 * super::MAX_RASTER
                || (!replacement && (!unique(&stroke.id) || !unique(&stroke.path_id)))
                || stroke.name.len() > 128
                || !(0.0..=1.).contains(&stroke.opacity)
            {
                return Err(CORRUPT.into());
            }
            if let Some(rgba) = &stroke.raster {
                if rgba.len() != (self.width * self.height * 4) as usize
                    || !stroke.points.is_empty()
                    || stroke.length != 0.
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
        let base: Vec<_> = self.strokes.iter().collect();
        check_branch(
            self.width as usize * 4,
            base.clone(),
            self.undo.iter().rev(),
        )?;
        check_branch(self.width as usize * 4, base, self.redo.iter().rev())
    }
}

fn check_branch<'a>(
    stride: usize,
    mut live: Vec<&'a Stroke>,
    edits: impl Iterator<Item = &'a Edit>,
) -> Result<(), String> {
    let valid = |v: &[&Stroke]| {
        v.len() <= MAX_STROKES
            && v.iter().map(|s| s.raster_bytes()).sum::<usize>() <= super::MAX_RASTER
            && v.iter().map(|s| s.points.len()).sum::<usize>() <= MAX_POINTS
            && v.iter().map(|s| s.length).sum::<f64>() <= MAX_TRAVEL
    };
    if !valid(&live) {
        return Err(CORRUPT.into());
    }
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
            Edit::Animation(_) => {}
            Edit::Rename(i, name) => {
                if *i >= live.len() || name.len() > 128 {
                    return Err(CORRUPT.into());
                }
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
        if !valid(&live) {
            return Err(CORRUPT.into());
        }
    }
    Ok(())
}
