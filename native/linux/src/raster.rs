use super::{Editor, toolbar_style};
use crossdraw_engine::{Blend, PaintOptions};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widgets::{MenuItem, button, column, dynamic, label, menu, row, slider, toggle},
};
use std::rc::Rc;

pub(super) struct Paint {
    pub enabled: Signal<bool>,
    pub fill: Signal<bool>,
    pub hover: Signal<Option<Point>>,
    pub(super) softness: Signal<f64>,
    pub(super) opacity: Signal<f64>,
    pub(super) alpha_lock: Signal<bool>,
}

impl Paint {
    pub fn new() -> Self {
        Self {
            enabled: signal(true),
            fill: signal(false),
            hover: signal(None),
            softness: signal(0.),
            opacity: signal(100.),
            alpha_lock: signal(false),
        }
    }

    pub fn options(&self, erase: bool) -> PaintOptions {
        PaintOptions {
            erase,
            softness: (self.softness.peek() / 100.) as f32,
            opacity: (self.opacity.peek() / 100.) as f32,
            alpha_lock: self.alpha_lock.peek(),
        }
    }
}

impl Editor {
    pub(super) fn set_paint_tool(&self, paint: bool, fill: bool) {
        if self.owner.get().is_some() || self.busy.peek() {
            return;
        }
        if paint && !self.layers.select_paint(&self.drawing.borrow()) {
            self.message
                .set("Show a paint layer or create one with + Paint".into());
            return;
        }
        self.paint.enabled.set(paint);
        self.paint.fill.set(fill);
        self.eraser.set(false);
        self.tools.set(None);
        self.focus_paper.set(true);
    }

    pub(super) fn add_paint(&self) {
        if self.owner.get().is_some() || self.busy.peek() {
            return;
        }
        let result = self.drawing.borrow_mut().new_raster();
        self.finish_paint_layer(result);
    }

    pub(super) fn finish_paint_layer(&self, result: Result<usize, String>) {
        match result {
            Ok(_) => {
                self.paint.enabled.set(true);
                self.paint.fill.set(false);
                self.eraser.set(false);
                self.tools.set(None);
                self.checkpoint(None);
                self.refresh();
                self.focus_paper.set(true);
            }
            Err(error) => self.notice(&error),
        }
    }
    pub(super) fn hover_ring(&self, cx: &mut PaintCx<'_>, paper: Rect, scale: f32) {
        if let Some(at) = self.paint.hover.get()
            && self.owner.get().is_none()
            && !self.busy.get()
            && self.tools.get().is_none()
            && paper.contains(at)
        {
            let r = (self.diameter.get() as f32 * scale / 2.).max(3.);
            let bounds = Rect {
                x: at.x - r,
                y: at.y - r,
                w: r * 2.,
                h: r * 2.,
            };
            cx.stroke_rounded_rect(bounds, r, 2.5, Color::from_rgba8(0, 0, 0, 175));
            cx.stroke_rounded_rect(bounds, r, 1., Color::from_rgba8(255, 255, 255, 255));
        }
    }
}

fn percent(name: &str, value: &Signal<f64>) -> Element {
    let text = value.clone();
    row((
        slider(name, value.clone(), 0.0..=100.0)
            .step(1.)
            .value_text(|v| format!("{v:.0}%"))
            .into_element()
            .style(|s| s.size.width = taffy::Dimension::length(102.)),
        label(Prop::compute(move || format!("{:.0}%", text.get())))
            .into_element()
            .style(|s| s.size.width = taffy::Dimension::length(46.)),
    ))
}

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    dynamic(move || {
        editor.layers.changed.get();
        let d = editor.drawing.borrow();
        let Some(i) = editor.layers.index(&d) else {
            return vec![];
        };
        if !d.is_raster(i) || editor.tools.get().is_some() {
            return vec![];
        }
        let mode = editor.paint.enabled.clone();
        let enabled = mode.clone();
        let action = editor.clone();
        let switch = button(Prop::compute(move || {
            if mode.get() {
                "Use vector ink"
            } else {
                "Use paint layer"
            }
            .to_owned()
        }))
        .on_click(move || {
            action.set_paint_tool(!action.paint.enabled.peek(), false);
        });
        if !enabled.get() {
            return vec![row((label("Vector ink"), switch)).style(toolbar_style)];
        }
        vec![
            row((
                label("Paint"),
                switch,
                label("Fill"),
                toggle("Flood fill", editor.paint.fill.clone()),
                label("Softness"),
                percent("Brush softness", &editor.paint.softness),
                label("Opacity"),
                percent("Paint opacity", &editor.paint.opacity),
                label("Lock alpha"),
                toggle("Protect painted alpha", editor.paint.alpha_lock.clone()),
            ))
            .style(toolbar_style)
            .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap),
        ]
    })
}

pub(super) fn style_controls(
    editor: Rc<Editor>,
    name: Element,
    opacity: f32,
    mode: Blend,
) -> Element {
    let value = signal(f64::from(opacity) * 100.);
    let blend = signal(mode);
    let open = signal(false);
    let trigger = open.clone();
    let active = blend.clone();
    let entries = [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Darken,
        Blend::Lighten,
    ]
    .into_iter()
    .map(|m| {
        let selected = blend.clone();
        MenuItem::new(format!("{m:?}"), move || selected.set(m))
    })
    .collect();
    row((
        name,
        label("Opacity"),
        percent("Layer opacity", &value),
        label("Blend"),
        column((
            button(Prop::compute(move || format!("{:?}", active.get())))
                .on_click(move || trigger.set(true)),
            menu(open, entries),
        )),
        button("Apply style").on_click(move || {
            editor
                .transform(|d, i| d.set_layer_style(i, (value.peek() / 100.) as f32, blend.peek()))
        }),
    ))
    .style(toolbar_style)
    .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}
