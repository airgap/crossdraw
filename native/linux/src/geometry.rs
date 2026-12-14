use super::{
    Drawing, Editor, Input, parse_color, toolbar_style,
    transform::{Mode, field, number},
};
use crossdraw_engine::SelectionTransform;
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widgets::{button, column, label, row},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

#[derive(Clone, Copy)]
struct Area {
    layer: usize,
    rect: [u32; 4],
}

enum SelectionEdit {
    Area([Area; 2]),
    Lasso {
        layer: usize,
        points: [Vec<[f32; 2]>; 2],
    },
}

pub(super) struct Geometry {
    corners: [Signal<String>; 4],
    handles: [Signal<String>; 4],
    prior: RefCell<Option<[String; 4]>>,
    edits: RefCell<VecDeque<Option<SelectionEdit>>>,
    position: Cell<(usize, u64)>,
}

impl Geometry {
    pub fn new() -> Self {
        Self {
            corners: std::array::from_fn(|_| signal(String::new())),
            handles: std::array::from_fn(|_| signal(String::new())),
            prior: RefCell::default(),
            edits: RefCell::default(),
            position: Cell::default(),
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
            return Err(tr!("Use whole pixel coordinates within the canvas").into());
        }
        let [x, y, u, v] = corners.map(|v| v as u32);
        Ok([x.min(u), y.min(v), x.abs_diff(u), y.abs_diff(v)])
    }

    fn show_area(&self, [x, y, w, h]: [u32; 4]) {
        for (field, n) in self.corners.iter().zip([x, y, x + w, y + h]) {
            field.set(n.to_string());
        }
    }

    // The engine may evict several old edits for one large patch. Keep the box
    // and target layer aligned with its surviving history during this selection.
    fn record(&self, d: &Drawing, edit: Option<SelectionEdit>) {
        let (cursor, revision) = self.position.replace((d.undo_len(), d.revision()));
        let pushes = (d.revision() - revision) as usize;
        if pushes == 0 {
            return;
        }
        let mut edits = self.edits.borrow_mut();
        edits.resize_with(cursor, || None);
        edits.resize_with(cursor + pushes - 1, || None);
        edits.push_back(edit);
        let expired = edits.len() - d.undo_len();
        edits.drain(..expired);
    }

    pub fn restore(&self, d: &Drawing, redo: bool, lasso: &super::lasso::Lasso) -> Option<String> {
        let depth = d.undo_len();
        self.position.set((depth, d.revision()));
        let edits = self.edits.borrow();
        let edit = edits.get(depth - usize::from(redo))?.as_ref()?;
        let step = usize::from(redo);
        let layer = match edit {
            SelectionEdit::Area(pair) => {
                let area = pair[step];
                self.show_area(area.rect);
                area.layer
            }
            SelectionEdit::Lasso { layer, points } => {
                lasso.points.set(points[step].clone());
                *layer
            }
        };
        Some(
            d.layer_id(layer)
                .expect("restored selection layer")
                .to_owned(),
        )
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
        self.geometry.edits.borrow_mut().clear();
        self.geometry.position.set((d.undo_len(), d.revision()));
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

    fn edit_area(&self, apply: impl FnOnce(&mut Drawing, Area) -> Result<Area, String>) {
        if self.busy.peek() || self.owner.get().is_some() || self.tools.peek() != Some(Mode::Area) {
            return;
        }
        self.focus_paper.set(true);
        let mut d = self.drawing.borrow_mut();
        let revision = d.revision();
        let result = (|| {
            let before = Area {
                layer: self.layers.index(&d).ok_or(tr!("Select a layer"))?,
                rect: self.geometry.selection(&d)?,
            };
            let after = apply(&mut d, before)?;
            Ok::<_, String>([before, after])
        })();
        match result {
            Err(e) => self.notice(&e),
            Ok([before, after]) if d.revision() != revision => {
                let id = d.layer_id(after.layer).expect("edited layer").to_owned();
                self.geometry
                    .record(&d, Some(SelectionEdit::Area([before, after])));
                drop(d);
                self.geometry.show_area(after.rect);
                self.persist(Some(id));
                self.refresh();
            }
            Ok([before, after]) => {
                drop(d);
                if before.rect != after.rect {
                    self.geometry.show_area(after.rect);
                }
            }
        }
    }

    pub(super) fn apply_lasso(&self, offset: Option<[i32; 2]>) {
        if !self.lasso_ready() {
            return;
        }
        self.focus_paper.set(true);
        let mut d = self.drawing.borrow_mut();
        let Some(layer) = self.layers.index(&d) else {
            drop(d);
            self.notice(tr!("Select a paint layer"));
            return;
        };
        let revision = d.revision();
        let before = self.lasso.points.peek();
        let mut after = before.clone();
        let locked = self.paint.alpha_lock.peek();
        let result = if let Some([dx, dy]) = offset {
            for [x, y] in &mut after {
                *x += dx as f32;
                *y += dy as f32;
                if !(0.0..=d.width() as f32).contains(x) || !(0.0..=d.height() as f32).contains(y) {
                    drop(d);
                    self.notice(tr!("Keep all lasso corners within the canvas"));
                    return;
                }
            }
            d.move_lasso(layer, &before, dx, dy, locked)
        } else {
            d.cut_lasso(layer, &before, locked).map(|_| ())
        };
        if let Err(error) = result {
            drop(d);
            self.notice(&error);
            return;
        }
        if d.revision() != revision {
            let selected = self.layers.selected_id(&d);
            self.geometry.record(
                &d,
                Some(SelectionEdit::Lasso {
                    layer,
                    points: [before, after.clone()],
                }),
            );
            drop(d);
            self.lasso.points.set(after);
            self.persist(selected);
            self.refresh();
        } else {
            drop(d);
            self.notice(tr!("No pixels changed"));
        }
    }

    pub fn record_other_edit(&self) {
        if matches!(self.tools.peek(), Some(Mode::Area | Mode::Lasso)) {
            self.geometry.record(&self.drawing.borrow(), None);
        }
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
    let wrap = move |s: &mut taffy::Style| {
        toolbar_style(s);
        if selection {
            s.padding.top = taffy::LengthPercentage::length(3.);
            s.padding.bottom = taffy::LengthPercentage::length(3.);
        }
        s.flex_wrap = taffy::FlexWrap::Wrap;
    };
    let corners = row((
        if selection {
            row((
                super::history_button(&editor, false),
                super::history_button(&editor, true),
            ))
            .style(|s| s.gap = taffy::Size::length(8.))
        } else {
            label(tr!("Drag or enter corners")).into_element()
        },
        label("X"),
        field(tr!("Start X"), x),
        label("Y"),
        field(tr!("Start Y"), y),
        label(tr!("to X")),
        field(tr!("End X"), u),
        label("Y"),
        field(tr!("End Y"), v),
    ))
    .style(wrap);
    if selection {
        let dx = signal("0".to_string());
        let dy = signal("0".to_string());
        let clear = editor.clone();
        let shift = editor.clone();
        let copy = editor.clone();
        let duplicate = editor.clone();
        let disabled = || {
            let e = editor.clone();
            Prop::compute(move || {
                e.revision.get();
                let d = e.drawing.borrow();
                e.busy.get()
                    || e.owner.get().is_some()
                    || !e
                        .layers
                        .index(&d)
                        .is_some_and(|i| d.is_raster(i) && d.layer_visible(i) == Some(true))
            })
        };
        let transform = |name: &str, op, tip: &'static str| {
            let e = editor.clone();
            button(name)
                .disabled(disabled())
                .on_click(move || {
                    e.edit_area(|d, area| {
                        let rect = d.transform_selection(area.layer, area.rect, op)?;
                        Ok(Area { rect, ..area })
                    })
                })
                .into_element()
                .tooltip(tip)
        };
        let offset = |s: &Signal<String>| {
            s.peek()
                .trim()
                .parse::<i32>()
                .map_err(|_| tr!("Enter a whole pixel offset"))
        };
        return column((
            corners,
            row((
                super::viewport::zoom_button(&editor, "Zoom"),
                button(tr!("Copy area")).on_click(move || copy.copy_png()),
                button(tr!("Clear area"))
                    .disabled(disabled())
                    .on_click(move || {
                        clear.edit_area(|d, area| {
                            d.cut_selection(area.layer, area.rect)?;
                            Ok(area)
                        })
                    }),
                label("ΔX"),
                field(tr!("Area offset X"), &dx),
                label("ΔY"),
                field(tr!("Area offset Y"), &dy),
                button(tr!("Move area"))
                    .disabled(disabled())
                    .on_click(move || {
                        shift.edit_area(|d, area| {
                            d.move_selection(area.layer, area.rect, offset(&dx)?, offset(&dy)?)?;
                            Ok(area)
                        })
                    }),
            ))
            .style(wrap),
            row((
                transform(
                    tr!("Flip horizontal"),
                    SelectionTransform::FlipHorizontal,
                    tr!("Mirror the selected pixels left to right"),
                ),
                transform(
                    tr!("Flip vertical"),
                    SelectionTransform::FlipVertical,
                    tr!("Mirror the selected pixels top to bottom"),
                ),
                transform(
                    tr!("90° left"),
                    SelectionTransform::RotateCounterclockwise,
                    tr!("Rotate counterclockwise, keeping the top-left corner fixed"),
                ),
                transform(
                    tr!("90° right"),
                    SelectionTransform::RotateClockwise,
                    tr!("Rotate clockwise, keeping the top-left corner fixed"),
                ),
                button(tr!("Copy to layer"))
                    .disabled(disabled())
                    .on_click(move || {
                        duplicate.edit_area(|d, area| {
                            let layer = d.duplicate_selection(area.layer, area.rect)?;
                            Ok(Area { layer, ..area })
                        })
                    })
                    .into_element()
                    .tooltip(tr!(
                        "Copy the selected pixels in place to a new paint layer"
                    )),
            ))
            .style(wrap),
        ));
    }
    let handles = editor.geometry.handles.clone();
    let [a, b, c, f] = &handles;
    use Shape::*;
    #[derive(Clone, Copy)]
    enum Shape {
        Line,
        Rectangle,
        Ellipse,
        Curve,
    }
    let shape = |kind: Shape| {
        let e = editor.clone();
        let handles = handles.clone();
        button(match kind {
            Line => tr!("Line"),
            Ellipse => tr!("Ellipse"),
            Curve => tr!("Curve"),
            Rectangle => tr!("Rectangle"),
        })
        .on_click(move || {
            e.insert_layer(|d| {
                let [x, y, u, v] = e.geometry.coords()?;
                let old = d.brush();
                d.set_brush(
                    parse_color(&e.color.peek()).ok_or(tr!("Enter a six-digit ink color"))?,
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
            field(tr!("First handle X"), a),
            field(tr!("First handle Y"), b),
            label("C2"),
            field(tr!("Second handle X"), c),
            field(tr!("Second handle Y"), f),
            shape(Curve),
        ))
        .style(wrap),
    ))
}
