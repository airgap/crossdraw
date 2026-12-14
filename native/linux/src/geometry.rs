use super::{
    Drawing, Editor, Input, parse_color, toolbar_style,
    transform::{Mode, field, number},
};
use gravitas_ui::{
    element::Element,
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widgets::{button, column, label, row},
};
use std::{cell::RefCell, rc::Rc};

pub(super) struct Geometry {
    corners: [Signal<String>; 4],
    handles: [Signal<String>; 4],
    prior: RefCell<Option<[String; 4]>>,
}

impl Geometry {
    pub fn new() -> Self {
        Self {
            corners: std::array::from_fn(|_| signal(String::new())),
            handles: std::array::from_fn(|_| signal(String::new())),
            prior: RefCell::default(),
        }
    }

    fn coords(&self) -> Result<[f32; 4], String> {
        let [x, y, u, v] = &self.corners;
        Ok([number(x)?, number(y)?, number(u)?, number(v)?])
    }

    pub fn selection(&self, d: &Drawing) -> Result<[u32; 4], String> {
        let corners = self.coords()?;
        if corners
            .into_iter()
            .zip([d.width(), d.height(), d.width(), d.height()])
            .any(|(v, limit)| v.fract() != 0. || !(0.0..=limit as f32).contains(&v))
        {
            return Err("Use whole pixel coordinates within the canvas".into());
        }
        let [x, y, u, v] = corners.map(|v| v as u32);
        Ok([x.min(u), y.min(v), x.abs_diff(u), y.abs_diff(v)])
    }

    pub fn finish(&self, cancel: bool, area: bool) -> bool {
        let Some(prior) = self.prior.take() else {
            return false;
        };
        if cancel
            || self.coords().is_ok_and(|[x, y, u, v]| {
                if area {
                    x == u || y == v
                } else {
                    x == u && y == v
                }
            })
        {
            for (field, text) in self.corners.iter().zip(prior) {
                field.set(text)
            }
        }
        true
    }

    pub fn marker(&self, cx: &mut PaintCx<'_>, d: &Drawing, canvas: Rect, shape: bool) {
        for field in &self.corners {
            field.get();
        }
        let Ok([x, y, u, v]) = self.coords() else {
            return;
        };
        let width = d.width() as f32;
        let height = d.height() as f32;
        if x.min(u) < 0. || y.min(v) < 0. || x.max(u) > width || y.max(v) > height {
            return;
        }
        let sx = canvas.w / width;
        let sy = canvas.h / height;
        let bounds = Rect {
            x: canvas.x + x.min(u) * sx,
            y: canvas.y + y.min(v) * sy,
            w: (x - u).abs() * sx,
            h: (y - v).abs() * sy,
        };
        if bounds.w > 0. && bounds.h > 0. {
            cx.stroke_rounded_rect(bounds, 0., 3., Color::from_rgba8(0, 0, 0, 160));
            cx.stroke_rounded_rect(bounds, 0., 1., Color::from_rgba8(255, 255, 255, 255));
        }
        if shape {
            for handle in self.handles.chunks_exact(2) {
                let x = handle[0].get().trim().parse::<f32>();
                let y = handle[1].get().trim().parse::<f32>();
                if let (Ok(x), Ok(y)) = (x, y)
                    && (0.0..=width).contains(&x)
                    && (0.0..=height).contains(&y)
                {
                    let at = Point {
                        x: canvas.x + x * sx,
                        y: canvas.y + y * sy,
                    };
                    cx.fill_circle(at, 4., Color::from_rgba8(45, 32, 7, 255));
                    cx.fill_circle(at, 3., Color::from_rgba8(255, 185, 27, 255));
                }
            }
        }
        for (x, y) in [(x, y), (u, v)] {
            let at = Point {
                x: canvas.x + x * sx,
                y: canvas.y + y * sy,
            };
            cx.fill_circle(at, 5., Color::from_rgba8(255, 255, 255, 255));
            cx.fill_circle(at, 4., cx.skin().colors.accent);
        }
    }
}

impl Editor {
    pub fn geometry_mode(&self, mode: Mode) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let d = self.drawing.borrow();
        let (w, h) = (d.width(), d.height());
        for (field, n) in self
            .geometry
            .corners
            .iter()
            .zip([w / 4, h / 4, w - w / 4, h - h / 4])
        {
            field.set(n.to_string());
        }
        for (field, n) in self
            .geometry
            .handles
            .iter()
            .zip([w / 4, h / 8, w * 3 / 4, h * 7 / 8])
        {
            field.set(n.to_string());
        }
        self.tools.set(Some(mode));
        self.focus_paper.set(true);
    }

    pub fn drag_corners(&self, source: Input, p: Point, start: bool) {
        let canvas = self.paper.get();
        if start {
            if self.owner.get().is_some() || !canvas.contains(p) {
                return;
            }
            self.geometry
                .prior
                .replace(Some(self.geometry.corners.each_ref().map(Signal::peek)));
            self.owner.set(Some(source));
            self.focus_paper.set(true);
        } else if self.owner.get() != Some(source) {
            return;
        }
        let d = self.drawing.borrow();
        let x = ((p.x - canvas.x) / canvas.w).clamp(0., 1.) * d.width() as f32;
        let y = ((p.y - canvas.y) / canvas.h).clamp(0., 1.) * d.height() as f32;
        for pair in self
            .geometry
            .corners
            .chunks_exact(2)
            .skip(usize::from(!start))
        {
            pair[0].set(x.round().to_string());
            pair[1].set(y.round().to_string());
        }
        self.refresh();
    }

    pub fn insert_layer(&self, apply: impl FnOnce(&mut Drawing) -> Result<usize, String>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let mut d = self.drawing.borrow_mut();
        let result = apply(&mut d).map(|i| d.layer_id(i).expect("inserted layer").to_owned());
        drop(d);
        self.focus_paper.set(true);
        match result {
            Ok(id) => {
                self.checkpoint(Some(id));
                self.refresh();
            }
            Err(e) => self.notice(&e),
        }
    }
}

pub(super) fn controls(editor: Rc<Editor>, selection: bool) -> Element {
    let [x, y, u, v] = &editor.geometry.corners;
    let wrap = |s: &mut taffy::Style| {
        toolbar_style(s);
        s.flex_wrap = taffy::FlexWrap::Wrap;
    };
    let corners = row((
        label("Drag or enter corners"),
        label("X"),
        field("Start X", x),
        label("Y"),
        field("Start Y", y),
        label("to X"),
        field("End X", u),
        label("Y"),
        field("End Y", v),
    ))
    .style(wrap);
    if selection {
        let dx = signal("0".to_string());
        let dy = signal("0".to_string());
        let clear = editor.clone();
        let shift = editor.clone();
        let copy = editor.clone();
        let offset = |s: &Signal<String>| {
            s.peek()
                .trim()
                .parse::<i32>()
                .map_err(|_| "Enter a whole pixel offset")
        };
        return column((
            corners,
            row((
                button("Copy area").on_click(move || copy.copy_png()),
                button("Clear area").on_click(move || {
                    clear.transform(|d, i| {
                        d.cut_selection(i, clear.geometry.selection(d)?).map(drop)
                    })
                }),
                label("ΔX"),
                field("Area offset X", &dx),
                label("ΔY"),
                field("Area offset Y", &dy),
                button("Move area").on_click(move || {
                    shift.transform(|d, i| {
                        let rect = shift.geometry.selection(d)?;
                        let (dx, dy) = (offset(&dx)?, offset(&dy)?);
                        d.move_selection(i, rect, dx, dy)
                    })
                }),
            ))
            .style(wrap),
        ));
    }
    let handles = editor.geometry.handles.clone();
    let [a, b, c, f] = &handles;
    use Shape::*;
    #[derive(Clone, Copy, Debug)]
    enum Shape {
        Line,
        Rectangle,
        Ellipse,
        Curve,
    }
    let shape = |kind: Shape| {
        let e = editor.clone();
        let handles = handles.clone();
        button(format!("{kind:?}")).on_click(move || {
            e.insert_layer(|d| {
                let [x, y, u, v] = e.geometry.coords()?;
                let old = d.brush();
                d.set_brush(
                    parse_color(&e.color.peek()).ok_or("Enter a six-digit ink color")?,
                    e.diameter.peek().round() as f32,
                )?;
                let result = (|| match kind {
                    Line => d.add_line(x, y, u, v),
                    Rectangle => d.add_rectangle(x, y, u, v),
                    Ellipse => d.add_ellipse(
                        (x + u) / 2.,
                        (y + v) / 2.,
                        (u - x).abs() / 2.,
                        (v - y).abs() / 2.,
                    ),
                    Curve => {
                        let [a, b, c, f] = &handles;
                        d.add_bezier(
                            (x, y),
                            (number(a)?, number(b)?),
                            (number(c)?, number(f)?),
                            (u, v),
                        )
                    }
                })();
                if result.is_err() {
                    d.set_brush(old.0, old.1).expect("previous brush was valid");
                }
                result
            })
        })
    };
    column((
        corners,
        row((
            shape(Line),
            shape(Rectangle),
            shape(Ellipse),
            label("C1"),
            field("First handle X", a),
            field("First handle Y", b),
            label("C2"),
            field("Second handle X", c),
            field("Second handle Y", f),
            shape(Curve),
        ))
        .style(wrap),
    ))
}
