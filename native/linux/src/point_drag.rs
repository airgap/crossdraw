use super::{Drawing, Editor, Input, transform::Mode};
use gravitas_ui::{
    geometry::{Color, Point, Rect},
    paint::PaintCx,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Drag {
    layer: usize,
    index: usize,
    revision: u64,
    bounds: Rect,
    anchor: Point,
    original: Point,
    target: Point,
}

fn screen(d: &Drawing, bounds: Rect, p: Point) -> Point {
    Point {
        x: bounds.x + bounds.w * p.x / d.width() as f32,
        y: bounds.y + bounds.h * p.y / d.height() as f32,
    }
}

impl Editor {
    fn nearest(
        &self,
        d: &Drawing,
        layer: usize,
        bounds: Rect,
        at: Point,
    ) -> Option<(usize, Point)> {
        let Some(Mode::Point(selected)) = self.tools.peek() else {
            return None;
        };
        let mut hit = None;
        let mut best = 10. * 10.;
        for n in 0..d.layer_point_count(layer) {
            let (x, y, _) = d.layer_point(layer, n)?;
            let sample = Point { x, y };
            let p = screen(d, bounds, sample);
            let distance = (at.x - p.x).powi(2) + (at.y - p.y).powi(2);
            if (distance < best || (distance == best && hit.is_some() && n == selected))
                && self.viewport.contains(p)
            {
                hit = Some((n, sample));
                best = distance;
            }
        }
        hit
    }

    pub(super) fn drag_point(&self, source: Input, p: Point, start: bool) {
        if matches!(source, Input::Eraser(_)) {
            return;
        }
        let bounds = self.paper.get();
        if start {
            if self.owner.get().is_some() || !self.viewport.contains(p) || bounds.w <= 0. {
                return;
            }
            let d = self.drawing.borrow();
            let Some(layer) = self.layers.index(&d) else {
                return;
            };
            if d.layer_visible(layer) != Some(true) {
                return;
            }
            let Some((index, original)) = self.nearest(&d, layer, bounds, p) else {
                return;
            };
            self.paint.hover.set(None);
            self.owner.set(Some(source));
            self.focus_paper.set(true);
            self.point_drag.set(Some(Drag {
                layer,
                index,
                revision: d.revision(),
                bounds,
                anchor: p,
                original,
                target: original,
            }));
        } else if self.owner.get() == Some(source)
            && let Some(mut drag) = self.point_drag.peek()
        {
            if !self.viewport.contains(p) || drag.bounds != bounds {
                self.finish(source, true);
                return;
            }
            // Keep the grab offset. A tap, including slight pen jitter, only selects.
            let dx = p.x - drag.anchor.x;
            let dy = p.y - drag.anchor.y;
            let d = self.drawing.borrow();
            let (w, h) = (d.width() as f32, d.height() as f32);
            drag.target = if dx * dx + dy * dy < 4. {
                drag.original
            } else {
                Point {
                    x: (drag.original.x + dx * w / bounds.w).clamp(0., w),
                    y: (drag.original.y + dy * h / bounds.h).clamp(0., h),
                }
            };
            self.point_drag.set(Some(drag));
        }
    }

    pub(super) fn release_point(&self, drag: Drag) {
        let d = self.drawing.borrow();
        if !matches!(self.tools.peek(), Some(Mode::Point(_)))
            || drag.bounds != self.paper.get()
            || drag.revision != d.revision()
            || self.layers.index(&d) != Some(drag.layer)
        {
            return;
        }
        drop(d);
        if drag.original != drag.target {
            self.transform(|d, layer| {
                d.move_point_xy(layer, drag.index, drag.target.x, drag.target.y)
            });
        }
        self.tools.set(Some(Mode::Point(drag.index)));
    }

    pub(super) fn marker(&self, cx: &mut PaintCx<'_>, d: &Drawing, bounds: Rect) {
        let Some(Mode::Point(selected)) = self.tools.get() else {
            return;
        };
        let Some(layer) = self.layers.index(d) else {
            return;
        };
        let count = d.layer_point_count(layer);
        if count == 0 || d.layer_visible(layer) != Some(true) {
            return;
        }
        let at = |n| {
            let (x, y, _) = d.layer_point(layer, n).expect("ink sample");
            screen(d, bounds, Point { x, y })
        };
        let drag = self.point_drag.get();
        let hover = self
            .paint
            .hover
            .get()
            .filter(|h| {
                !matches!(h.source, Input::Eraser(_))
                    && self.owner.get().is_none()
                    && !self.busy.get()
            })
            .and_then(|h| self.nearest(d, layer, bounds, h.at));
        let ink = Color::from_rgba8(0, 0, 0, 255);
        let white = Color::from_rgba8(255, 255, 255, 255);
        let accent = cx.skin().colors.accent;
        // Avoid covering a dense freehand stroke with overlapping handles.
        {
            let mut last: Option<Point> = None;
            for n in (0..count).step_by(count.div_ceil(128)) {
                let p = at(n);
                if last.is_none_or(|a| (a.x - p.x).hypot(a.y - p.y) > 12.) {
                    cx.fill_circle(p, 3., ink);
                    cx.fill_circle(p, 2., white);
                    last = Some(p);
                }
            }
        }
        let selected = selected.min(count - 1);
        let mut target = at(selected);
        if let Some(drag) = drag
            && drag.layer == layer
            && drag.index < count
        {
            target = screen(d, bounds, drag.target);
            for n in [
                drag.index.checked_sub(1),
                (drag.index + 1 < count).then_some(drag.index + 1),
            ]
            .into_iter()
            .flatten()
            {
                let neighbor = at(n);
                let dx = neighbor.x - target.x;
                let dy = neighbor.y - target.y;
                let steps = (dx.hypot(dy) / 7.).ceil() as usize;
                for i in 1..steps {
                    let f = i as f32 / steps as f32;
                    let dot = Point {
                        x: target.x + dx * f,
                        y: target.y + dy * f,
                    };
                    cx.fill_circle(dot, 2., white);
                    cx.fill_circle(dot, 1.3, accent);
                }
            }
        }
        cx.fill_circle(target, 6., ink);
        cx.fill_circle(target, 5., white);
        cx.fill_circle(target, 3., accent);
        if let Some((n, _)) = hover {
            let p = at(n);
            cx.fill_circle(p, 8., ink);
            cx.fill_circle(p, 7., accent);
            cx.fill_circle(p, 4., white);
            cx.fill_circle(p, 2., accent);
        }
    }
}
