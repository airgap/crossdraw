use super::{Editor, Input, toolbar_style};
use crossdraw_engine::{Blend, PaintOptions};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widgets::{MenuItem, button, column, dynamic, label, menu, row, slider, toggle},
};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tool {
    Vector,
    Brush,
    Fill,
    FillVisible,
    Smudge,
    WebSmudge,
    Mixer,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Hover {
    pub source: Input,
    pub at: Point,
    pub tilt: Point,
}

pub(super) struct Paint {
    pub tool: Signal<Tool>,
    pub mixer: Signal<crossdraw_engine::MixerBrush>,
    pub dynamics: Signal<Option<crossdraw_engine::Dynamics>>,
    pub hover: Signal<Option<Hover>>,
    pub(super) softness: Signal<f64>,
    pub(super) opacity: Signal<f64>,
    pub(super) alpha_lock: Signal<bool>,
    pub(super) tolerance: Signal<u8>,
    pub(super) gap: Signal<u8>,
    pub(super) expand: Signal<u8>,
}

impl Paint {
    pub fn new() -> Self {
        Self {
            tool: signal(Tool::Brush),
            dynamics: signal(None),
            mixer: signal(crossdraw_engine::MixerBrush::default()),
            hover: signal(None),
            softness: signal(0.),
            opacity: signal(100.),
            alpha_lock: signal(false),
            tolerance: signal(0),
            gap: signal(0),
            expand: signal(0),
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
    pub(super) fn set_paint_tool(&self, tool: Tool) {
        if self.owner.get().is_some() || self.busy.peek() {
            return;
        }
        if tool != Tool::Vector && !self.layers.select_paint(&self.drawing.borrow()) {
            self.message
                .set(tr!("Show a paint layer or create one with + Paint").into());
            return;
        }
        self.paint.tool.set(tool);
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
                self.paint.tool.set(Tool::Brush);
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
        if let Some(Hover { at, tilt, .. }) = self.paint.hover.get()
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
            if tilt != Point::default() {
                // Keep the tilt cue inside the brush footprint even at high inclinations.
                let scale = r * 0.62 / tilt.x.hypot(tilt.y).max(45.);
                let dot = Point {
                    x: at.x + tilt.x * scale,
                    y: at.y + tilt.y * scale,
                };
                let size = (r * 0.36).min(3.);
                cx.fill_circle(dot, size, Color::from_rgba8(0, 0, 0, 255));
                cx.fill_circle(dot, size * 0.58, Color::from_rgba8(255, 255, 255, 255));
            }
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
            .style(|s| s.size.width = taffy::Dimension::length(80.)),
        label(Prop::compute(move || format!("{:.0}%", text.get())))
            .into_element()
            .style(|s| s.size.width = taffy::Dimension::length(40.)),
    ))
}

fn choice(
    editor: &Rc<Editor>,
    name: &'static str,
    value: &Signal<u8>,
    steps: &[u8],
    hint: &'static str,
) -> Element {
    let open = signal(false);
    let trigger = open.clone();
    let text = value.clone();
    let inspect = editor.clone();
    let entries = steps
        .iter()
        .map(|&t| {
            let editor = editor.clone();
            let value = value.clone();
            MenuItem::new(format!("{name} {t}"), move || {
                if editor.owner.get().is_none() && !editor.busy.peek() {
                    value.set(t);
                }
            })
        })
        .collect();
    column((
        button(Prop::compute(move || format!("{name} {}", text.get())))
            .disabled(Prop::compute(move || {
                inspect.busy.get() || inspect.owner.get().is_some()
            }))
            .on_click(move || trigger.set(true))
            .into_element()
            .tooltip(hint),
        menu(open, entries),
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
        let current = editor.paint.tool.get();
        if current == Tool::Vector {
            let paint = editor.clone();
            return vec![
                row((
                    label(tr!("Vector ink")),
                    button(tr!("Use paint layer"))
                        .on_click(move || paint.set_paint_tool(Tool::Brush)),
                ))
                .style(toolbar_style),
            ];
        }
        // Keep the paint controls within two rows at the minimum window width.
        let tool_padding = |s: &mut taffy::Style| {
            s.padding.left = taffy::LengthPercentage::length(5.);
            s.padding.right = s.padding.left;
        };
        let select = |name, tool| {
            let action = editor.clone();
            let erase = editor.eraser.clone();
            let busy = editor.busy.clone();
            button(name)
                .disabled(Prop::compute(move || {
                    busy.get() || (current == tool && !erase.get())
                }))
                .on_click(move || action.set_paint_tool(tool))
        };
        let mixing = current == Tool::Mixer && !editor.eraser.get();
        let setup = editor.clone();
        let smudge = matches!(current, Tool::Smudge | Tool::WebSmudge) && !editor.eraser.get();
        let fill = matches!(current, Tool::Fill | Tool::FillVisible) && !editor.eraser.get();
        vec![
            row((
                select(tr!("Vector ink"), Tool::Vector).into_element().style(tool_padding).tooltip(tr!("Draw new vector strokes (V)")),
                if current==Tool::Brush && !editor.eraser.get() {
                    super::brush_tip::button_for(&editor).style(tool_padding).tooltip(tr!("Adjust pressure, texture and spacing"))
                }else{
                    select(tr!("Brush"), Tool::Brush)
                        .into_element().style(tool_padding)
                        .tooltip(tr!("Paint in the selected ink color (B)"))
                },
                select(tr!("Flood fill"), Tool::Fill)
                    .into_element().style(tool_padding)
                    .tooltip(tr!("Fill a connected region (G)")),
                select(tr!("Fill visible"), Tool::FillVisible)
                    .into_element().style(tool_padding)
                    .tooltip(tr!("Use boundaries from all visible layers and fill only the selected paint layer")),
                select(tr!("Smudge"), Tool::Smudge)
                    .into_element().style(tool_padding)
                    .tooltip(tr!("Smudge with pen pressure (M)")),
                select(tr!("Web smudge"), Tool::WebSmudge)
                    .into_element().style(tool_padding)
                    .tooltip(tr!("Smudge at constant strength as in the web editor (Shift+M)")),
                button(if mixing {tr!("Mix settings…")}else{tr!("Wet mix…")})
                    .disabled(editor.busy.clone())
                    .on_click(move||{
                        if setup.owner.get().is_none() {
                            setup.tools.set(Some(super::transform::Mode::WetMix));
                        }
                    })
                    .into_element().style(tool_padding).tooltip(tr!("Blend the selected ink with paint on this layer (W)")),
                if mixing {
                    let m=editor.paint.mixer.get();
                    row((label(translated!("Wet {:.0}%", "Humedad {:.0}%",m.wet)),))
                } else if fill {
                    let visible = current == Tool::FillVisible;
                    row((
                        choice(
                            &editor,
                            tr!("Tolerance"),
                            &editor.paint.tolerance,
                            &[0, 24, 64],
                            if visible {
                                tr!("With Gap and Expand 0, Tolerance 0 matches on white paper. Other settings compare visible layers on a transparent background.")
                            } else {
                                tr!("Allow connected colors within this difference from the starting pixel.")
                            },
                        ),
                        choice(
                            &editor,
                            tr!("Gap"),
                            &editor.paint.gap,
                            &[0, 1, 2, 4],
                            if visible {
                                tr!("Bridge horizontal or vertical gaps up to this many pixels. Above 0 compares visible layers on a transparent background.")
                            } else {
                                tr!("Bridge horizontal or vertical gaps up to this many pixels.")
                            },
                        ),
                        choice(
                            &editor,
                            tr!("Expand"),
                            &editor.paint.expand,
                            &[0, 1, 2, 4],
                            if visible {
                                tr!("Grow the fill this many pixels under boundary lines. Above 0 compares visible layers on a transparent background.")
                            } else {
                                tr!("Grow the fill this many pixels under boundary lines.")
                            },
                        ),
                    ))
                    .style(|s| {s.flex_wrap = taffy::FlexWrap::Wrap; s.gap = taffy::Size::length(5.);})
                } else {
                    row((
                        label(tr!("Softness")),
                        percent(tr!("Brush softness"), &editor.paint.softness),
                    ))
                },
                if mixing {
                    row((label(translated!("Load {:.0}%", "Carga {:.0}%",editor.paint.mixer.get().load)),))
                } else {row((
                    label(if smudge { tr!("Strength") } else { tr!("Opacity") }),
                    percent(
                        if smudge {
                            tr!("Smudge strength")
                        } else {
                            tr!("Paint opacity")
                        },
                        &editor.paint.opacity,
                    ),
                ))},
                row((
                    label(tr!("Lock alpha")),
                    toggle(tr!("Protect painted alpha"), editor.paint.alpha_lock.clone()),
                )),
            ))
            .style(toolbar_style)
            .style(|s| {
                s.flex_wrap = taffy::FlexWrap::Wrap;
                s.gap = taffy::Size::length(4.);
            }),
        ]
    })
}

pub(super) const MODES: [Blend; 5] = [
    Blend::Normal,
    Blend::Multiply,
    Blend::Screen,
    Blend::Darken,
    Blend::Lighten,
];

pub(super) fn blend_name(mode: Blend) -> &'static str {
    match mode {
        Blend::Normal => "Normal",
        Blend::Multiply => tr!("Multiply"),
        Blend::Screen => tr!("Screen"),
        Blend::Darken => tr!("Darken"),
        Blend::Lighten => tr!("Lighten"),
    }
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
    let entries = MODES
        .into_iter()
        .map(|m| {
            let selected = blend.clone();
            MenuItem::new(blend_name(m), move || selected.set(m))
        })
        .collect();
    row((
        name,
        label(tr!("Opacity")),
        percent(tr!("Layer opacity"), &value),
        label(tr!("Blend")),
        column((
            button(Prop::compute(move || blend_name(active.get()).to_owned()))
                .on_click(move || trigger.set(true)),
            menu(open, entries),
        )),
        button(tr!("Apply style")).on_click(move || {
            editor
                .transform(|d, i| d.set_layer_style(i, (value.peek() / 100.) as f32, blend.peek()))
        }),
    ))
    .style(toolbar_style)
    .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}
