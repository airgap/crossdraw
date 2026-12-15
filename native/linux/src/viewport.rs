use super::{Drawing, Editor, Input, SpokenField, transform::Mode};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    event::NamedKey,
    geometry::{Point, Rect, Size},
    reactive::{Signal, signal},
    widgets::{button, row, text_field},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    fs::File,
    io::{ErrorKind, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    rc::Rc,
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

#[derive(Clone, Copy)]
struct Pinch {
    at: Point,
    doc: Point,
    prior: View,
}

pub(super) struct Viewport {
    path: PathBuf,
    pub current: Signal<View>,
    size: Cell<Size>,
    drag: Cell<Option<(Point, View)>>,
    pinch: Cell<Option<Pinch>>,
}

impl Viewport {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("view.json"),
            current: signal(FIT),
            size: Cell::default(),
            drag: Cell::default(),
            pinch: Cell::default(),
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

    pub fn panning(&self) -> bool {
        self.drag.get().is_some()
    }

    pub fn finish(&self, cancel: bool) {
        let (_, prior) = self.drag.take().expect("active pan");
        if cancel {
            self.current.set(prior);
        }
    }

    pub fn finish_pinch(&self, cancel: bool) {
        let Pinch { prior, .. } = self.pinch.take().expect("active pinch");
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
        self.zoom_to(
            (self.viewport.current.peek().zoom * factor).clamp(1., 16.),
            position,
        );
    }

    fn zoom_to(&self, zoom: f32, position: Option<Point>) {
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

    pub fn toggle_hand(&self) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        self.tools
            .update(|mode| (mode != &Some(Mode::Hand)).then_some(Mode::Hand));
        self.focus_paper.set(true);
    }

    fn zoom_percent(&self, text: &str) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let text = text.trim();
        let value = text
            .strip_suffix('%')
            .unwrap_or(text)
            .trim_end()
            .replace(',', ".");
        let Some(percent) = value.parse::<f32>().ok().filter(|n| {
            (100.0..=1600.0).contains(n) && value.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        }) else {
            self.notice(tr!("Enter a zoom between 100% and 1600%"));
            return;
        };
        self.zoom_to(percent / 100., None);
        self.notice(tr!("Zoom applied"));
        self.focus_paper.set(true);
    }

    pub fn zoom_selection(&self) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let size = self.viewport.size.get();
        if size.w <= 16. || size.h <= 16. {
            return;
        }
        let d = self.drawing.borrow();
        let (w, h) = (d.width() as f32, d.height() as f32);
        let [left, top, right, bottom] = match self.tools.peek() {
            Some(Mode::Area) => match self.geometry.selection(&d) {
                Ok([x, y, width, height]) => [x, y, x + width, y + height].map(|v| v as f32),
                Err(err) => return self.notice(&err),
            },
            Some(Mode::Lasso) => {
                let points = self.lasso.points.peek();
                if points.len() < 3 {
                    return self.notice(tr!("Add at least three lasso points"));
                }
                points
                    .into_iter()
                    .fold([w, h, 0., 0.], |[l, t, r, b], [x, y]| {
                        [l.min(x), t.min(y), r.max(x), b.max(y)]
                    })
            }
            _ => {
                let Some(rect) = self.layers.index(&d).and_then(|i| d.layer_bounds(i)) else {
                    return self.notice(tr!("Select a layer first"));
                };
                rect.map(|v| v as f32)
            }
        };
        if left >= right || top >= bottom {
            return self.notice(tr!("Selection has no visible bounds"));
        }
        let fit = |width: f32, height: f32| ((size.w - 16.) / width).min((size.h - 16.) / height);
        let zoom = (fit(right - left, bottom - top) / fit(w, h)).clamp(1., 16.);
        let view = View {
            zoom,
            x: (left + right) / (2. * w),
            y: (top + bottom) / (2. * h),
        };
        self.viewport
            .current
            .set(if zoom == 1. { FIT } else { view });
        self.sync_view();
        self.remember_view();
        self.focus_paper.set(true);
    }

    pub fn pan_key(&self, key: NamedKey) {
        if self.busy.peek() || self.owner.get().is_some() || self.viewport.current.peek().zoom == 1.
        {
            return;
        }
        let (dx, dy) = match key {
            NamedKey::Left => (-1., 0.),
            NamedKey::Right => (1., 0.),
            NamedKey::Up => (0., -1.),
            NamedKey::Down => (0., 1.),
            _ => return,
        };
        let r = self.paper.get();
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        let size = self.viewport.size.get();
        self.viewport.current.update(|v| View {
            x: ((size.w * (0.5 + dx * 0.1) - r.x) / r.w).clamp(0., 1.),
            y: ((size.h * (0.5 + dy * 0.1) - r.y) / r.h).clamp(0., 1.),
            ..*v
        });
        self.sync_view();
        self.remember_view();
    }

    pub fn begin_pan(&self, source: Input, pos: Point) -> bool {
        if self.busy.peek()
            || self.owner.get().is_some()
            || self.viewport.current.peek().zoom <= 1.
            || !self.paper.get().contains(pos)
        {
            return false;
        }
        let rect = self.paper.get();
        if rect.w <= 0. || rect.h <= 0. {
            return false;
        }
        let anchor = Point {
            x: (pos.x - rect.x) / rect.w,
            y: (pos.y - rect.y) / rect.h,
        };
        self.viewport
            .drag
            .set(Some((anchor, self.viewport.current.peek())));
        self.owner.set(Some(source));
        if matches!(source, Input::Pen(_) | Input::Eraser(_)) {
            self.focus_paper.set(true);
        }
        self.paint.hover.set(None);
        self.refresh();
        true
    }

    pub fn pan(&self, pos: Point) {
        let (anchor, prior) = self.viewport.drag.get().expect("active pan");
        let r = self.paper.get();
        if r.w <= 0. || r.h <= 0. {
            return;
        }
        let size = self.viewport.size.get();
        self.viewport.current.set(View {
            zoom: prior.zoom,
            x: (anchor.x + (size.w / 2. - pos.x) / r.w).clamp(0., 1.),
            y: (anchor.y + (size.h / 2. - pos.y) / r.h).clamp(0., 1.),
        });
        self.sync_view();
    }

    pub fn begin_pinch(&self, pos: Point) -> bool {
        let r = self.paper.get();
        if self.busy.peek()
            || self.owner.get().is_some()
            || !(pos.x.is_finite() && pos.y.is_finite())
            || r.w <= 0.
            || r.h <= 0.
            || !self.viewport.contains(pos)
        {
            return false;
        }
        let prior = self.viewport.current.peek();
        // The document point under the fingers is fixed at begin so later updates cannot drift.
        self.viewport.pinch.set(Some(Pinch {
            at: pos,
            doc: Point {
                x: (pos.x - r.x) / r.w,
                y: (pos.y - r.y) / r.h,
            },
            prior,
        }));
        self.owner.set(Some(Input::Pinch));
        self.paint.hover.set(None);
        self.refresh();
        true
    }

    pub fn pinch(&self, delta: Point, scale: f64) {
        let Some(p) = self.viewport.pinch.get() else {
            return;
        };
        let at = Point {
            x: p.at.x + delta.x,
            y: p.at.y + delta.y,
        };
        let r = self.paper.get();
        if self.busy.peek()
            || !(scale.is_finite() && scale > 0.)
            || !(at.x.is_finite() && at.y.is_finite())
            || r.w <= 0.
            || r.h <= 0.
        {
            return;
        }
        // Scaling from the zoom at begin keeps rounding from compounding across updates.
        let zoom = (p.prior.zoom * scale as f32).clamp(1., 16.);
        // The live paper gives the span so a resize during the gesture keeps the anchor true.
        let now = self.viewport.current.peek().zoom;
        let size = self.viewport.size.get();
        let center = |frame: f32, at: f32, doc: f32, span: f32| {
            let c = (frame / 2. - at) / (span * zoom / now) + doc;
            (!c.is_nan()).then(|| c.clamp(0., 1.))
        };
        let (Some(x), Some(y)) = (
            center(size.w, at.x, p.doc.x, r.w),
            center(size.h, at.y, p.doc.y, r.h),
        ) else {
            return;
        };
        self.viewport.pinch.set(Some(Pinch { at, ..p }));
        self.viewport
            .current
            .set(if zoom == 1. { FIT } else { View { zoom, x, y } });
        self.sync_view();
    }
}

pub(super) fn zoom_button(editor: &Rc<Editor>, caption: &str) -> Element {
    let e = editor.clone();
    let state = editor.clone();
    button(caption)
        .disabled(Prop::compute(move || {
            state.revision.get();
            state.busy.get()
                || state.owner.get().is_some()
                || match state.tools.get() {
                    Some(Mode::Lasso) => state.lasso.points.get().len() < 3,
                    Some(Mode::Area) => false,
                    _ => state.drawing.borrow().layer_count() == 0,
                }
        }))
        .on_click(move || e.zoom_selection())
        .into_element()
        .tooltip(tr!(
            "Fit the selected area, polygon or layer (Ctrl+Shift+0)"
        ))
}

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    let value = signal(String::new());
    let preset = |percent: &'static str| {
        let e = editor.clone();
        button(percent)
            .disabled(editor.busy.clone())
            .on_click(move || e.zoom_percent(percent))
    };
    let submit = editor.clone();
    let apply = editor.clone();
    row((
        preset("100%"),
        preset("200%"),
        preset("400%"),
        preset("800%"),
        preset("1600%"),
        SpokenField(
            text_field(value.clone())
                .label(tr!("Zoom as a percentage of fit"))
                .placeholder("100–1600%")
                .on_submit(move |s| submit.zoom_percent(s)),
        )
        .into_element()
        .style(|s| s.size.width = taffy::Dimension::length(112.)),
        button(tr!("Apply zoom"))
            .disabled(editor.busy.clone())
            .on_click(move || apply.zoom_percent(&value.peek())),
        zoom_button(&editor, tr!("Zoom to selection")),
    ))
    .style(|s| {
        super::toolbar_style(s);
        s.flex_wrap = taffy::FlexWrap::Wrap;
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FileAction, test_editor, view};
    use gravitas_ui::{
        event::{Key, Modifiers, MouseButton},
        testing::Harness,
    };
    use std::rc::Rc;

    fn harness(e: &Rc<Editor>) -> Harness {
        let e = e.clone();
        Harness::new(Size { w: 800., h: 590. }, 1., move || {
            view(e, Rc::new(|_| panic!("unexpected chooser")), || {
                panic!("unexpected quit")
            })
        })
    }

    fn fraction(r: Rect, p: Point) -> Point {
        Point {
            x: (p.x - r.x) / r.w,
            y: (p.y - r.y) / r.h,
        }
    }

    fn press(h: &mut Harness, name: &str) {
        let r = h.find(name);
        assert!(
            r.x >= 0. && r.y >= 0. && r.x + r.w <= h.size().w && r.y + r.h <= h.size().h,
            "{name}: {r:?}"
        );
        h.click(Point {
            x: r.x + r.w / 2.,
            y: r.y + r.h / 2.,
        });
        h.frame();
    }

    #[test]
    fn hand_zoom_field_arrows_drag_cancel_and_resume_ink() {
        let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
        h.frame();
        h.type_text("h");
        h.frame();
        assert!(e.tools.peek() == Some(Mode::Hand));
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        let revision = e.drawing.borrow().revision();
        let zoom_field = "Zoom as a percentage of fit";
        press(&mut h, zoom_field);
        h.type_text("h");
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some(zoom_field));
        assert!(e.tools.peek() == Some(Mode::Hand));
        assert!(e.viewport.current.peek() == FIT);
        assert!(e.message.peek().contains("1600%"));
        h.key(Key::Named(NamedKey::Backspace), Modifiers::default());
        h.type_text("217,5%");
        h.key(Key::Named(NamedKey::Enter), Modifiers::default());
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        assert!((e.viewport.current.peek().zoom - 2.175).abs() < 0.0001);
        press(&mut h, "400%");
        assert_eq!(e.viewport.current.peek().zoom, 4.);
        h.key(Key::Named(NamedKey::Right), Modifiers::default());
        h.frame();
        let before = e.viewport.current.peek();
        assert!(before.x > 0.5);
        let canvas = h.find("Drawing");
        let at = Point {
            x: canvas.x + canvas.w / 2.,
            y: canvas.y + canvas.h / 2.,
        };
        let moved = Point {
            x: at.x + 24.,
            y: at.y - 18.,
        };
        h.pointer_move(at);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(Point {
            x: at.x,
            y: canvas.y + canvas.h + 15.,
        });
        assert!(e.owner.get() == Some(Input::Pointer));
        h.pointer_move(moved);
        h.frame();
        assert!(e.viewport.current.peek().x < before.x);
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        assert!(e.viewport.current.peek() == before);
        assert!(e.tools.peek() == Some(Mode::Hand));
        h.pointer_move(at);
        h.pointer_button(MouseButton::Left, true);
        h.pointer_move(moved);
        h.pointer_button(MouseButton::Left, false);
        h.frame();
        let after = e.viewport.current.peek();
        assert!(after.x < before.x && after.y > before.y);
        assert!(e.owner.get().is_none());
        assert_eq!(e.drawing.borrow().revision(), revision);
        assert!(!e.dirty.get());
        press(&mut h, "100%");
        assert!(e.viewport.current.peek() == FIT);
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        assert!(e.tools.peek().is_none());
        press(&mut h, "Drawing");
        assert_eq!(e.drawing.borrow().layer_count(), 1);
    }

    #[test]
    fn hand_pen_and_eraser_pan_off_center_without_drawing_or_losing_cancel_anchor() {
        let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
        h.frame();
        h.type_text("h");
        h.frame();
        for text in ["-100", "NaN", "99", "1600.1", "100%%", "5e2", "2.5,5", ""] {
            e.zoom_percent(text);
            assert!(e.viewport.current.peek() == FIT);
        }
        e.zoom_percent("225.5");
        let original = View {
            zoom: 2.255,
            x: 0.,
            y: 1.,
        };
        e.viewport.current.set(original);
        h.frame();
        for input in [Input::Pen(1), Input::Eraser(2)] {
            e.sample(input, Point { x: 130., y: 100. }, 0.6, true);
            e.sample(input, Point { x: -25., y: 120. }, 0.2, false);
            assert!(e.owner.get() == Some(input));
            e.sample(input, Point { x: 100., y: 120. }, 0.2, false);
            assert!(e.viewport.current.peek() != original);
            e.zoom_percent("800");
            e.toggle_hand();
            assert!(e.tools.peek() == Some(Mode::Hand));
            assert_eq!(e.viewport.current.peek().zoom, original.zoom);
            e.finish(input, true);
            assert!(e.viewport.current.peek() == original);
            assert!(e.owner.get().is_none());
        }
        assert_eq!(e.drawing.borrow().layer_count(), 0);
        assert!(!e.dirty.get());
    }

    #[test]
    fn zoom_to_selection_uses_current_rectangle_polygon_or_layer_without_changing_artwork() {
        let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
        h.frame();
        press(&mut h, "Drawing");
        h.key(
            Key::Char(')'),
            Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
        );
        h.frame();
        assert!(e.viewport.current.peek().zoom > 1.);
        e.add_paint();
        let original = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
        let revision = e.drawing.borrow().revision();
        let brush = e.drawing.borrow().brush();
        let undo = e.drawing.borrow().undo_len();
        e.geometry_mode(Mode::Area);
        h.frame();
        h.key(
            Key::Char('!'),
            Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
        );
        h.frame();
        assert_eq!(e.viewport.current.peek().zoom, 2.);
        e.zoom(0., None);
        press(&mut h, "Zoom");
        let area = e.viewport.current.peek();
        assert_eq!((area.zoom, area.x, area.y), (2., 0.5, 0.5));
        assert!(e.tools.peek() == Some(Mode::Area));
        assert_eq!(h.focused_name().as_deref(), Some("Drawing"));
        e.start_lasso();
        h.frame();
        e.add_vertex(15., 17.);
        e.add_vertex(23., 17.);
        h.frame();
        let disabled = |h: &mut Harness| {
            h.access_tree()
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some("Zoom"))
                .expect("zoom button")
                .1
                .is_disabled()
        };
        assert!(disabled(&mut h));
        e.zoom_selection();
        assert!(e.viewport.current.peek() == area);
        e.add_vertex(23., 21.);
        h.frame();
        assert!(!disabled(&mut h));
        h.key(
            Key::Char('0'),
            Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::default()
            },
        );
        h.frame();
        let zoom = e.viewport.current.peek();
        assert_eq!((zoom.zoom, zoom.x, zoom.y), (16., 19. / 128., 19. / 96.));
        assert!(e.tools.peek() == Some(Mode::Lasso));
        assert_eq!(e.lasso.points.peek(), [[15., 17.], [23., 17.], [23., 21.]]);
        h.key(Key::Named(NamedKey::Escape), Modifiers::default());
        h.frame();
        e.zoom_selection();
        assert!(e.viewport.current.peek() == FIT);
        assert_eq!(e.drawing.borrow().undo_len(), undo);
        assert_eq!(e.drawing.borrow().revision(), revision);
        assert_eq!(e.drawing.borrow().brush(), brush);
        assert!(e.drawing.borrow().matches_project(&original));
        let reopened = Drawing::decode(&e.drawing.borrow().encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&original));
    }

    #[test]
    fn wheel_anchor_pan_ink_and_recovery_use_document_coordinates() {
        let (dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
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

    #[test]
    fn pinch_zooms_about_the_fingers_and_cancel_restores_exactly() {
        let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
        h.frame();
        let fit = e.paper.get();
        let at = Point {
            x: fit.x + fit.w * 0.25,
            y: fit.y + fit.h * 0.4,
        };
        let revision = e.drawing.borrow().revision();
        h.pinch(at, 3., Point { x: 0., y: 0. }, false);
        h.frame();
        let zoomed = e.paper.get();
        let kept = e.viewport.current.peek();
        assert!(kept.zoom == 3. && (zoomed.w / fit.w - 3.).abs() < 0.001);
        let f = fraction(zoomed, at);
        assert!((f.x - 0.25).abs() < 0.001 && (f.y - 0.4).abs() < 0.001);
        assert!(e.owner.get().is_none());
        h.pinch(at, 2., Point { x: 30., y: -20. }, true);
        h.frame();
        assert!(e.viewport.current.peek() == kept);
        let back = e.paper.get();
        assert!(back.x == zoomed.x && back.y == zoomed.y && back.w == zoomed.w);
        assert!(e.owner.get().is_none());
        assert_eq!(e.drawing.borrow().revision(), revision);
    }

    #[test]
    fn pinch_is_refused_during_a_stroke_or_while_busy() {
        let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
        h.frame();
        let fit = e.paper.get();
        let at = Point {
            x: fit.x + fit.w * 0.5,
            y: fit.y + fit.h * 0.5,
        };
        h.pointer_move(at);
        h.pointer_button(MouseButton::Left, true);
        assert!(e.owner.get() == Some(Input::Pointer));
        h.pinch(at, 4., Point { x: 12., y: 9. }, false);
        h.frame();
        assert!(e.viewport.current.peek() == FIT);
        assert!(e.owner.get() == Some(Input::Pointer));
        assert!(!e.begin_pinch(at));
        h.pointer_button(MouseButton::Left, false);
        assert!(e.owner.get().is_none());
        e.busy.set(true);
        assert!(!e.begin_pinch(at));
        e.pinch(Point { x: 0., y: 0. }, 4.);
        e.busy.set(false);
        assert!(e.viewport.current.peek() == FIT && e.owner.get().is_none());
        assert!(e.begin_pinch(at));
        e.busy.set(true);
        e.pinch(Point::default(), 4.);
        e.finish(Input::Pinch, false);
        assert!(e.viewport.current.peek() == FIT && e.owner.get().is_none());
    }

    #[test]
    fn pinch_updates_keep_the_document_point_under_the_moving_fingers() {
        let (_dir, e) = test_editor(Drawing::new(128, 96).unwrap());
        let mut h = harness(&e);
        h.frame();
        let fit = e.paper.get();
        let at = Point {
            x: fit.x + fit.w * 0.25,
            y: fit.y + fit.h * 0.4,
        };
        let anchored = |p: Point| {
            let f = fraction(e.paper.get(), p);
            (f.x - 0.25).abs() < 0.001 && (f.y - 0.4).abs() < 0.001
        };
        assert!(e.begin_pinch(at));
        let mut moved = at;
        for (dx, dy, scale) in [(0., 0., 2.), (10., -6., 3.), (-4., 2., 4.)] {
            e.pinch(Point { x: dx, y: dy }, scale);
            moved = Point {
                x: moved.x + dx,
                y: moved.y + dy,
            };
            assert!(anchored(moved));
        }
        assert!((e.paper.get().w / fit.w - 4.).abs() < 0.001);
        let before = e.viewport.current.peek();
        e.pinch(Point { x: f32::NAN, y: 0. }, 2.);
        e.pinch(
            Point {
                x: 0.,
                y: f32::INFINITY,
            },
            2.,
        );
        for scale in [f64::NAN, f64::INFINITY, 0., -2.] {
            e.pinch(Point { x: 0., y: 0. }, scale);
        }
        assert!(e.viewport.current.peek() == before && anchored(moved));
        e.pinch(Point { x: 0., y: 0. }, 1e9);
        assert!(e.viewport.current.peek().zoom == 16. && anchored(moved));
        e.pinch(Point { x: 0., y: 0. }, 1e-9);
        assert!(e.viewport.current.peek() == FIT);
        e.pinch(Point { x: 5., y: 3. }, 4.);
        moved = Point {
            x: moved.x + 5.,
            y: moved.y + 3.,
        };
        assert!(anchored(moved));
        let committed = e.viewport.current.peek();
        e.finish(Input::Pinch, false);
        h.frame();
        assert!(e.owner.get().is_none());
        assert!(e.viewport.current.peek() == committed && anchored(moved));
    }
}
