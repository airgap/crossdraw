use super::{
    Drawing, Editor, toolbar_style,
    transform::{Mode, field},
};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widgets::{button, column, label, row, toggle},
};
use std::rc::Rc;

const MAX_POINTS: usize = 2048;

pub(super) struct Lasso {
    pub points: Signal<Vec<[f32; 2]>>,
    vertex: [Signal<String>; 2],
    offset: [Signal<String>; 2],
}

impl Lasso {
    pub fn new() -> Self {
        Self {
            points: signal(Vec::new()),
            vertex: std::array::from_fn(|_| signal(String::new())),
            offset: std::array::from_fn(|_| signal("0".to_owned())),
        }
    }
}

impl Editor {
    pub(super) fn start_lasso(&self) {
        if self.busy.peek() || self.owner.get().is_some() || self.tools.peek() == Some(Mode::Lasso)
        {
            return;
        }
        let d = self.drawing.borrow();
        if !self
            .layers
            .index(&d)
            .is_some_and(|i| d.is_raster(i) && d.layer_visible(i) == Some(true))
        {
            self.notice(tr!("Select a visible paint layer first"));
            return;
        }
        drop(d);
        self.lasso.points.set(Vec::new());
        for field in &self.lasso.vertex {
            field.set(String::new());
        }
        for field in &self.lasso.offset {
            field.set("0".into());
        }
        self.geometry_mode(Mode::Lasso);
    }

    pub(super) fn lasso_ready(&self) -> bool {
        !self.busy.peek() && self.owner.get().is_none() && self.tools.peek() == Some(Mode::Lasso)
    }

    pub(super) fn lasso_point(&self, p: Point) {
        let canvas = self.paper.get();
        if !self.lasso_ready() || !canvas.contains(p) {
            return;
        }
        let d = self.drawing.borrow();
        let x = ((p.x - canvas.x) / canvas.w).clamp(0., 1.) * d.width() as f32;
        let y = ((p.y - canvas.y) / canvas.h).clamp(0., 1.) * d.height() as f32;
        drop(d);
        self.add_vertex(x.round(), y.round());
    }

    pub(super) fn add_vertex(&self, x: f32, y: f32) {
        if !self.lasso_ready() {
            return;
        }
        self.focus_paper.set(true);
        let d = self.drawing.borrow();
        let limits = [d.width() as f32, d.height() as f32];
        drop(d);
        if [x, y]
            .into_iter()
            .zip(limits)
            .any(|(v, limit)| v.fract() != 0. || !(0.0..=limit).contains(&v))
        {
            self.notice(tr!("Use whole pixel coordinates within the canvas"));
            return;
        }
        let mut points = self.lasso.points.peek();
        if points.last() == Some(&[x, y]) {
            return;
        }
        if points.len() >= MAX_POINTS {
            self.notice(tr!("A lasso can have at most 2048 points"));
            return;
        }
        points.push([x, y]);
        self.lasso.points.set(points);
    }

    pub(super) fn undo_vertex(&self) {
        if !self.lasso_ready() {
            return;
        }
        self.focus_paper.set(true);
        let mut points = self.lasso.points.peek();
        if points.pop().is_some() {
            self.lasso.points.set(points);
        }
    }

    fn clear_lasso(&self) {
        if !self.lasso_ready() {
            return;
        }
        self.focus_paper.set(true);
        self.lasso.points.set(Vec::new());
    }
}

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    let [vx, vy] = &editor.lasso.vertex;
    let [dx, dy] = &editor.lasso.offset;
    let wrap = |s: &mut taffy::Style| {
        toolbar_style(s);
        s.padding.top = taffy::LengthPercentage::length(3.);
        s.padding.bottom = taffy::LengthPercentage::length(3.);
        s.gap = taffy::Size::length(5.);
        s.flex_wrap = taffy::FlexWrap::Wrap;
    };
    let disabled = |cut: bool| {
        let e = editor.clone();
        Prop::compute(move || {
            e.revision.get();
            e.layers.changed.get();
            let few = e.lasso.points.get().len() < 3;
            let locked = cut && e.paint.alpha_lock.get();
            let d = e.drawing.borrow();
            e.busy.get()
                || e.owner.get().is_some()
                || few
                || locked
                || !e
                    .layers
                    .index(&d)
                    .is_some_and(|i| d.is_raster(i) && d.layer_visible(i) == Some(true))
        })
    };
    let add = {
        let e = editor.clone();
        let (x, y) = (vx.clone(), vy.clone());
        move || match (
            x.peek().trim().parse::<f32>(),
            y.peek().trim().parse::<f32>(),
        ) {
            (Ok(x), Ok(y)) => e.add_vertex(x, y),
            _ => {
                e.focus_paper.set(true);
                e.notice(tr!("Enter whole pixel vertex coordinates"));
            }
        }
    };
    let shift = {
        let e = editor.clone();
        let (x, y) = (dx.clone(), dy.clone());
        move || {
            e.focus_paper.set(true);
            match (
                x.peek().trim().parse::<i32>(),
                y.peek().trim().parse::<i32>(),
            ) {
                (Ok(x), Ok(y)) => e.apply_lasso(Some([x, y])),
                _ => e.notice(tr!("Enter a whole pixel lasso offset")),
            }
        }
    };
    let back = editor.clone();
    let clear = editor.clone();
    let copy = editor.clone();
    let cut = editor.clone();
    let count = editor.lasso.points.clone();
    column((
        row((
            super::history_button(&editor, false),
            super::history_button(&editor, true),
            label("X"),
            field(tr!("Vertex X"), vx),
            label("Y"),
            field(tr!("Vertex Y"), vy),
            button(tr!("Add point"))
                .on_click(add)
                .into_element()
                .tooltip(tr!(
                    "Add a vertex at these coordinates, or click the canvas"
                )),
            button(tr!("Back"))
                .on_click(move || back.undo_vertex())
                .into_element()
                .tooltip(tr!("Remove the last vertex (Backspace)")),
            button(tr!("Clear")).on_click(move || clear.clear_lasso()),
            super::Spoken(label(Prop::compute(move || match count.get().len() {
                1 => tr!("1 point").to_owned(),
                n => translated!("{n} points", "{n} puntos"),
            }))),
            row((
                label(tr!("Lock alpha")),
                toggle(
                    tr!("Protect painted alpha"),
                    editor.paint.alpha_lock.clone(),
                ),
            ))
            .style(|s| s.gap = taffy::Size::length(4.)),
        ))
        .style(wrap),
        row((
            button(tr!("Copy lasso"))
                .disabled(disabled(false))
                .on_click(move || {
                    copy.focus_paper.set(true);
                    copy.copy_png();
                })
                .into_element()
                .tooltip(tr!("Copy the enclosed pixels (Ctrl+C)")),
            button(tr!("Cut lasso"))
                .disabled(disabled(true))
                .on_click(move || {
                    cut.focus_paper.set(true);
                    cut.cut_lasso();
                })
                .into_element()
                .tooltip(tr!("Copy and clear the enclosed pixels (Ctrl+X)")),
            label("ΔX"),
            field(tr!("Lasso offset X"), dx),
            label("ΔY"),
            field(tr!("Lasso offset Y"), dy),
            button(tr!("Move lasso"))
                .disabled(disabled(false))
                .on_click(shift)
                .into_element()
                .tooltip(tr!("Move the enclosed pixels by whole pixels")),
            super::viewport::zoom_button(&editor, "Zoom"),
        ))
        .style(wrap),
    ))
}

impl Lasso {
    pub(super) fn marker(&self, cx: &mut PaintCx<'_>, d: &Drawing, bounds: Rect) {
        let points = self.points.get();
        let Some(first) = points.first() else {
            return;
        };
        let screen = |&[x, y]: &[f32; 2]| Point {
            x: bounds.x + x * bounds.w / d.width() as f32,
            y: bounds.y + y * bounds.h / d.height() as f32,
        };
        let start = screen(first);
        let scale = cx.scale();
        if points.len() > 1 {
            let mut path = tiny_skia::PathBuilder::new();
            path.move_to(start.x * scale, start.y * scale);
            for p in &points[1..] {
                let at = screen(p);
                path.line_to(at.x * scale, at.y * scale);
            }
            if points.len() > 2 {
                path.close();
            }
            let (w, h) = cx.physical_size();
            if let Some(path) = path.finish()
                && let Some(mut overlay) = tiny_skia::Pixmap::new(w as u32, h as u32)
            {
                let mut paint = tiny_skia::Paint::default();
                for (width, value) in [(3., 0), (1., 255)] {
                    paint.set_color_rgba8(value, value, value, 235);
                    overlay.stroke_path(
                        &path,
                        &paint,
                        &tiny_skia::Stroke {
                            width: width * scale,
                            ..Default::default()
                        },
                        tiny_skia::Transform::identity(),
                        None,
                    );
                }
                cx.draw_pixmap_with(
                    overlay.as_ref(),
                    tiny_skia::Transform::from_scale(1. / scale, 1. / scale),
                    tiny_skia::FilterQuality::Nearest,
                );
            }
        }
        for p in &points {
            let at = screen(p);
            cx.fill_circle(at, 4., Color::from_rgba8(255, 255, 255, 255));
            cx.fill_circle(at, 3., cx.skin().colors.accent);
        }
    }
}
