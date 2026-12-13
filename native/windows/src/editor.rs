use crossdraw_engine::Drawing;
use std::fs::File;
use std::io::{Read, Write};
#[cfg(windows)]
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::GENERIC_WRITE,
    Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    },
};

pub struct Page {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub struct Sample {
    pub x: i32,
    pub y: i32,
    pub pressure: Option<u32>,
    pub canceled: bool,
    pub contact: bool,
}

pub struct Editor {
    pub drawing: Drawing,
    pub dirty: bool,
    active: Option<u32>,
    started: bool,
}

impl Editor {
    pub fn new(drawing: Drawing) -> Self {
        Self {
            drawing,
            dirty: false,
            active: None,
            started: false,
        }
    }
    pub fn page(&self, w: i32, h: i32) -> Page {
        let width = self.drawing.width() as f64;
        let height = self.drawing.height() as f64;
        let scale = (w as f64 / width).min(h as f64 / height);
        let width = (width * scale).round() as i32;
        let height = (height * scale).round() as i32;
        Page {
            x: (w - width) / 2,
            y: (h - height) / 2,
            width,
            height,
        }
    }
    pub fn owns(&self, id: u32) -> bool {
        self.active == Some(id)
    }
    pub fn cancel(&mut self) {
        self.active = None;
        self.started = false;
        self.drawing.cancel();
    }
    pub fn pointer(
        &mut self,
        id: u32,
        down: bool,
        up: bool,
        page: &Page,
        newest_first: &[Sample],
    ) -> Result<(), String> {
        if self.active.is_none() && down {
            self.active = Some(id);
        }
        if !self.owns(id) {
            return Ok(());
        }
        if newest_first.iter().any(|p| p.canceled) {
            self.cancel();
            return Ok(());
        }
        // Windows coalesces pen updates in reverse time order and includes the latest sample.
        for p in newest_first.iter().rev() {
            if !p.contact || p.pressure == Some(0) {
                continue;
            }
            let x = p.x - page.x;
            let y = p.y - page.y;
            if !(0..page.width).contains(&x) || !(0..page.height).contains(&y) {
                // Stop at the page boundary so returning from the margin cannot draw a chord.
                return self.finish();
            }
            let x = x as f32 * self.drawing.width() as f32 / page.width as f32;
            let y = y as f32 * self.drawing.height() as f32 / page.height as f32;
            let pressure = p.pressure.map_or(0.5, |v| v.min(1024) as f32 / 1024.);
            if self.started {
                self.drawing.push(x, y, pressure);
            } else {
                self.drawing.begin(x, y, pressure);
                self.started = true;
            }
        }
        if up {
            self.finish()?;
        }
        Ok(())
    }
    pub fn finish(&mut self) -> Result<(), String> {
        self.active = None;
        if self.started {
            self.started = false;
            if !self.drawing.end() {
                return Err(
                    "The last stroke exceeded this preview’s drawing limit and was discarded."
                        .into(),
                );
            }
            self.dirty = true;
        }
        Ok(())
    }
    pub fn history(&mut self, redo: bool) {
        if self.active.is_some() {
            if !redo {
                self.cancel();
            }
            return;
        }
        self.dirty |= if redo {
            self.drawing.redo()
        } else {
            self.drawing.undo()
        };
    }
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let mut data = Vec::new();
        File::open(path)
            .and_then(|file| file.take(16 * 1024 * 1024 + 1).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        *self = Self::new(Drawing::decode(&data)?);
        Ok(())
    }
    pub fn save_copy(&mut self, path: &Path) -> Result<(), String> {
        let data = self.drawing.encode()?;
        // A failed save must never truncate a previous drawing.
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(windows)]
        options.access_mode(GENERIC_WRITE | DELETE).share_mode(0);
        let mut file = options.open(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                "Choose a new file name for the copy.".to_owned()
            } else {
                e.to_string()
            }
        })?;
        if let Err(error) = file.write_all(&data).and_then(|()| file.sync_all()) {
            // Deleting via the exclusive handle avoids a race with another file taking this name.
            #[cfg(windows)]
            let removed = {
                let info = FILE_DISPOSITION_INFO { DeleteFile: true };
                let ok = unsafe {
                    SetFileInformationByHandle(
                        file.as_raw_handle(),
                        FileDispositionInfo,
                        std::ptr::from_ref(&info).cast(),
                        std::mem::size_of_val(&info) as u32,
                    )
                };
                if ok == 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            };
            #[cfg(not(windows))]
            let removed = std::fs::remove_file(path);
            if let Err(cleanup) = removed {
                return Err(format!(
                    "Save failed ({error}). Could not remove incomplete copy at {} ({cleanup}).",
                    path.display()
                ));
            }
            return Err(format!(
                "Save failed ({error}). The incomplete copy was removed."
            ));
        }
        self.dirty = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(x: i32, p: u32) -> Sample {
        Sample {
            x,
            y: 40,
            pressure: Some(p),
            contact: true,
            canceled: false,
        }
    }
    fn editor() -> Editor {
        Editor::new(Drawing::new(64, 32).unwrap())
    }

    #[test]
    fn history_matches_direct_stroke_with_letterbox_and_pressure() {
        let mut e = editor();
        let page = e.page(128, 128);
        assert_eq!((page.x, page.y, page.width, page.height), (0, 32, 128, 64));
        e.pointer(7, true, false, &page, &[sample(4, 0)]).unwrap();
        e.pointer(
            7,
            false,
            false,
            &page,
            &[sample(112, 1024), sample(36, 512), sample(10, 128)],
        )
        .unwrap();
        e.pointer(9, false, true, &page, &[sample(90, 1024)])
            .unwrap();
        assert!(e.owns(7));
        e.pointer(7, false, true, &page, &[sample(126, 0)]).unwrap();
        let mut oracle = Drawing::new(64, 32).unwrap();
        oracle.begin(5., 4., 0.125);
        oracle.push(18., 4., 0.5);
        oracle.push(56., 4., 1.);
        assert!(oracle.end());
        assert_eq!(e.drawing.pixels(), oracle.pixels());
        e.history(false);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.history(true);
        assert_eq!(e.drawing.pixels(), oracle.pixels());
    }
    #[test]
    fn cancellation_and_margin_do_not_replace_redo() {
        let mut e = editor();
        let page = e.page(64, 64);
        e.pointer(1, true, true, &page, &[sample(24, 700)]).unwrap();
        e.history(false);
        e.pointer(2, true, false, &page, &[sample(44, 512)])
            .unwrap();
        assert!(e.drawing.pixels().contains(&27));
        e.pointer(
            2,
            false,
            true,
            &page,
            &[Sample {
                canceled: true,
                ..sample(12, 512)
            }],
        )
        .unwrap();
        e.pointer(3, true, false, &page, &[sample(-2, 1024)])
            .unwrap();
        e.pointer(3, false, true, &page, &[sample(8, 1024)])
            .unwrap();
        assert!(e.drawing.can_redo());
        assert!(!e.drawing.can_undo());
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
    }
    #[test]
    fn undo_during_stroke_preserves_previous_ink() {
        let mut e = editor();
        let page = e.page(64, 64);
        e.pointer(1, true, true, &page, &[sample(16, 512)]).unwrap();
        let first = e.drawing.pixels().to_vec();
        e.pointer(2, true, false, &page, &[sample(48, 512)])
            .unwrap();
        e.history(true);
        assert!(e.owns(2));
        assert_ne!(e.drawing.pixels(), first);
        e.history(false);
        e.pointer(2, false, true, &page, &[sample(40, 512)])
            .unwrap();
        assert_eq!(e.drawing.pixels(), first);
        e.history(false);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
    }

    #[test]
    fn rejected_stroke_preserves_saved_pixels_and_dirty_state() {
        let mut drawing = Drawing::new(64, 32).unwrap();
        for _ in 0..1024 {
            drawing.begin(5., 5., 0.5);
            assert!(drawing.end());
        }
        let saved = drawing.pixels().to_vec();
        let mut e = Editor::new(drawing);
        let page = e.page(64, 64);
        assert!(e.pointer(1, true, true, &page, &[sample(50, 512)]).is_err());
        assert!(!e.dirty);
        assert!(!e.owns(1));
        assert_eq!(e.drawing.pixels(), saved);
        e.history(false);
        e.pointer(2, true, true, &page, &[sample(50, 512)]).unwrap();
        assert_ne!(e.drawing.pixels(), saved);
        assert!(e.dirty);
        assert!(e.pointer(3, true, true, &page, &[sample(32, 512)]).is_err());
        assert!(e.dirty);
    }

    #[test]
    fn failed_open_keeps_unsaved_stroke_and_history() {
        let mut e = editor();
        e.pointer(1, true, true, &e.page(64, 64), &[sample(28, 816)])
            .unwrap();
        let ink = e.drawing.pixels().to_vec();
        let mut truncated = e.drawing.encode().unwrap();
        truncated.pop();
        let path =
            std::env::temp_dir().join(format!("crossdraw-{}-truncated.crow", std::process::id()));
        let mut file = File::create_new(&path).unwrap();
        file.write_all(&truncated).unwrap();
        drop(file);
        assert!(e.open(&path).is_err());
        assert_eq!(e.drawing.pixels(), ink);
        assert!(e.dirty);
        e.history(false);
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        e.history(true);
        assert_eq!(e.drawing.pixels(), ink);
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn failed_write_removes_only_the_new_copy() {
        const OUTPUT: &str = "CROSSDRAW_LIMITED_SAVE";
        if let Some(path) = std::env::var_os(OUTPUT) {
            let mut e = editor();
            for x in 5..15 {
                e.pointer(1, true, true, &e.page(64, 64), &[sample(x, 512)])
                    .unwrap();
            }
            assert!(e.drawing.encode().unwrap().len() > 1024);
            let error = e.save_copy(Path::new(&path)).unwrap_err();
            assert!(error.contains("incomplete copy was removed"), "{error}");
            assert!(e.dirty);
            return;
        }
        // Bound the output size in a child so this test causes a real short write
        // without changing other tests' signal dispositions or resource limits.
        let path =
            std::env::temp_dir().join(format!("crossdraw-{}-limited.crow", std::process::id()));
        let child = std::process::Command::new("sh")
            .args([
                "-c",
                r#"trap '' XFSZ && ulimit -f 1 && exec "$@""#,
                "save-copy",
            ])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(OUTPUT, &path)
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
        assert!(
            String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "{child:?}"
        );
        assert!(!path.try_exists().unwrap());
    }

    #[test]
    fn save_copy_reopens_without_replacing_original() {
        let mut e = editor();
        let path = std::env::temp_dir().join(format!("crossdraw-{}-copy.crow", std::process::id()));
        e.pointer(
            1,
            true,
            true,
            &e.page(128, 128),
            &[Sample {
                pressure: None,
                ..sample(40, 0)
            }],
        )
        .unwrap();
        e.save_copy(&path).unwrap();
        assert!(!e.dirty);
        let expected = e.drawing.pixels().to_vec();
        e.history(false);
        assert!(e.save_copy(&path).is_err());
        assert!(e.dirty);
        e.open(&path).unwrap();
        assert_eq!(e.drawing.pixels(), expected);
        std::fs::remove_file(path).unwrap();
    }
}
