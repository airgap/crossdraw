use super::{Drawing, Editor, Input};
use gravitas_ui::{
    geometry::{Point, Rect, Size},
    reactive::{Signal, signal},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    fs::File,
    io::{ErrorKind, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) struct View {
    pub zoom: f32,
    x: f32,
    y: f32,
}

const FIT: View = View {
    zoom: 1.,
    x: 0.5,
    y: 0.5,
};

#[derive(Serialize, Deserialize)]
struct Saved {
    id: String,
    width: u32,
    height: u32,
    view: View,
    layers: bool,
}

pub(super) struct Viewport {
    path: PathBuf,
    pub current: Signal<View>,
    size: Cell<Size>,
    drag: Cell<Option<(Point, View)>>,
}

impl Viewport {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("view.json"),
            current: signal(FIT),
            size: Cell::default(),
            drag: Cell::default(),
        }
    }

    pub fn contains(&self, p: Point) -> bool {
        let Size { w, h } = self.size.get();
        self.current.peek().zoom == 1. || Rect { x: 0., y: 0., w, h }.contains(p)
    }

    pub fn reset(&self) {
        self.current.set(FIT);
    }

    pub fn bounds(&self, d: &Drawing, size: Size) -> Rect {
        self.size.set(size);
        let v = self.current.get();
        let scale = ((size.w - 16.) / d.width() as f32)
            .min((size.h - 16.) / d.height() as f32)
            .max(0.)
            * v.zoom;
        let (w, h) = (d.width() as f32 * scale, d.height() as f32 * scale);
        let origin = |frame: f32, span: f32, center: f32| {
            if span <= frame {
                (frame - span) / 2.
            } else {
                (frame / 2. - span * center).clamp(frame - span, 0.)
            }
        };
        Rect {
            x: origin(size.w, w, v.x),
            y: origin(size.h, h, v.y),
            w,
            h,
        }
    }

    pub fn restore(&self, d: &Drawing) -> Result<Option<bool>, String> {
        let file = match File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
        {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
            Ok(file) => file,
        };
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > 4096 {
            return Err(tr!("Invalid saved view").into());
        }
        let saved: Saved = serde_json::from_reader(file.take(4097)).map_err(|e| e.to_string())?;
        if saved.id != d.document_id() || saved.width != d.width() || saved.height != d.height() {
            return Ok(None);
        }
        let v = saved.view;
        if !(1.0..=16.).contains(&v.zoom)
            || !(0.0..=1.).contains(&v.x)
            || !(0.0..=1.).contains(&v.y)
        {
            return Err(tr!("Invalid saved zoom or pan").into());
        }
        self.current.set(v);
        Ok(Some(saved.layers))
    }

    pub fn finish(&self, cancel: bool) {
        let (_, prior) = self.drag.take().expect("active pan");
        if cancel {
            self.current.set(prior);
        }
    }
}

impl Editor {
    pub fn sync_view(&self) {
        // A burst of input can arrive between two compositor frames.
        self.paper.set(
            self.viewport
                .bounds(&self.drawing.borrow(), self.viewport.size.get()),
        );
    }

    pub fn remember_view(&self) {
        if !self.dirty.get() {
            return;
        }
        let path = &self.viewport.path;
        let d = self.drawing.borrow();
        let saved = Saved {
            id: d.document_id().to_owned(),
            width: d.width(),
            height: d.height(),
            view: self.viewport.current.peek(),
            layers: self.layers.open.peek(),
        };
        drop(d);
        let write = || -> std::io::Result<()> {
            let mut file =
                tempfile::NamedTempFile::new_in(path.parent().expect("state directory"))?;
            serde_json::to_writer(&mut file, &saved)?;
            file.flush()?;
            file.persist(path)?;
            Ok(())
        };
        if let Err(e) = write() {
            self.notice(&translated!(
                "View could not be saved · {e}",
                "No se pudo guardar la vista · {e}"
            ));
        }
    }

    pub fn zoom(&self, factor: f32, position: Option<Point>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let bounds = self.paper.get();
        if bounds.w <= 0. || bounds.h <= 0. {
            return;
        }
        let size = self.viewport.size.get();
        let center = Point {
            x: size.w / 2.,
            y: size.h / 2.,
        };
        let pos = position.unwrap_or(center);
        let old = self.viewport.current.peek().zoom;
        let zoom = (old * factor).clamp(1., 16.);
        if zoom == old {
            return;
        }
        if zoom == 1. {
            self.viewport.reset()
        } else {
            let anchor = |at: f32, mid: f32, start: f32, extent: f32| {
                ((at - start + (mid - at) * old / zoom) / extent).clamp(0., 1.)
            };
            self.viewport.current.set(View {
                zoom,
                x: anchor(pos.x, center.x, bounds.x, bounds.w),
                y: anchor(pos.y, center.y, bounds.y, bounds.h),
            });
        }
        self.sync_view();
        self.remember_view();
    }

    pub fn begin_pan(&self, pos: Point) -> bool {
        if self.busy.peek()
            || self.owner.get().is_some()
            || self.viewport.current.peek().zoom <= 1.
            || !self.paper.get().contains(pos)
        {
            return false;
        }
        let rect = self.paper.get();
        let size = self.viewport.size.get();
        let current = self.viewport.current.peek();
        let origin = View {
            zoom: current.zoom,
            x: (size.w / 2. - rect.x) / rect.w,
            y: (size.h / 2. - rect.y) / rect.h,
        };
        self.viewport.drag.set(Some((pos, origin)));
        self.owner.set(Some(Input::Pan));
        self.paint.hover.set(None);
        self.refresh();
        true
    }

    pub fn pan(&self, pos: Point) {
        let (start, prior) = self.viewport.drag.get().expect("active pan");
        let r = self.paper.get();
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        self.viewport.current.set(View {
            zoom: prior.zoom,
            x: (prior.x + (start.x - pos.x) / r.w).clamp(0., 1.),
            y: (prior.y + (start.y - pos.y) / r.h).clamp(0., 1.),
        });
        self.sync_view();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileAction, test_editor, view};
    use gravitas_ui::{event::MouseButton, testing::Harness};
    use std::rc::Rc;

    #[test]
    fn wheel_anchor_pan_ink_and_recovery_use_document_coordinates() {
        let (dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = Harness::new(Size { w: 800., h: 590. }, 1., {
            let e = e.clone();
            move || {
                view(e, Rc::new(|_| panic!("unexpected chooser")), || {
                    panic!("unexpected quit")
                })
            }
        });
        h.frame();
        let fit = e.paper.get();
        let at = Point {
            x: fit.x + fit.w * 0.5,
            y: fit.y + fit.h * 0.6,
        };
        for _ in 0..6 {
            h.scroll(at, Point { x: 0., y: -30. });
        }
        h.frame();
        let zoom = e.paper.get();
        assert!(zoom.w > fit.w * 2.);
        assert!(((at.y - zoom.y) / zoom.h - 0.6).abs() < 0.001);
        h.pointer_button(MouseButton::Middle, true);
        let p = Point {
            x: at.x + 26.,
            y: at.y - 32.,
        };
        h.pointer_move(p);
        h.pointer_button(MouseButton::Middle, false);
        h.frame();
        let shifted = e.paper.get();
        assert!((shifted.x - zoom.x - 26.).abs() < 0.01);
        assert!((shifted.y - zoom.y + 32.).abs() < 0.01);
        assert!(!e.dirty.get());
        h.click(p);
        h.frame();
        let (x, y, _) = e.drawing.borrow().layer_point(0, 0).unwrap();
        assert!((x - 64.).abs() < 0.01 && (y - 57.6).abs() < 0.01);
        e.toggle_layers();
        let saved = e.viewport.current.peek();
        drop(h);
        drop(e);
        let e = Editor::launch(dir.path(), None).unwrap();
        assert!(e.viewport.current.peek() == saved && e.layers.open.peek());
        let view = Viewport::new(dir.path());
        assert_eq!(view.restore(&Drawing::new(128, 96).unwrap()).unwrap(), None);
        assert!(view.current.peek() == FIT);
        let path = dir.path().join("new.crow");
        std::fs::write(&path, Drawing::new(128, 96).unwrap().encode().unwrap()).unwrap();
        e.chosen(FileAction::Open, Ok(Some(path)));
        assert!(e.viewport.current.peek() == FIT);
        assert!(!e.dirty.get());
    }
}
