use super::{Drawing, Editor, parse_color, toolbar_style};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widgets::{button, dynamic, label, row, text_field},
};
use std::rc::Rc;

#[derive(Clone, PartialEq)]
pub(super) enum Mode {
    Layer,
    Style,
    Preferences,
    Workspace,
    Hand,
    Shape,
    Area,
    Lasso,
    Rename,
    Adjustments,
    Mixer,
    BrushTip,
    WetMix,
    Frames(Option<Rc<super::frames::Preview>>),
    FrameSettings,
    RemoveFrames(Option<usize>),
    Point(usize),
}

impl Editor {
    pub(super) fn transform(&self, apply: impl FnOnce(&mut Drawing, usize) -> Result<(), String>) {
        self.edit(|d| {
            let i = self.layers.index(d).ok_or(tr!("Select a layer"))?;
            apply(d, i)
        });
    }

    pub(super) fn edit(&self, apply: impl FnOnce(&mut Drawing) -> Result<(), String>) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        let mut d = self.drawing.borrow_mut();
        let id = self.layers.selected_id(&d);
        let revision = d.revision();
        let result = apply(&mut d);
        let changed = revision != d.revision();
        drop(d);
        // Buttons don't transfer focus away from numeric fields. After submitting,
        // undo should act on the project even if the edit was refused.
        self.focus_paper.set(true);
        match result {
            Err(error) => self.notice(crate::locale::edit_error(&error)),
            Ok(()) if changed => {
                self.checkpoint(id);
                self.refresh();
            }
            Ok(()) => {}
        }
    }

    pub(super) fn marker(&self, cx: &mut PaintCx<'_>, d: &Drawing, bounds: Rect) {
        let Some(Mode::Point(n)) = self.tools.get() else {
            return;
        };
        let Some(i) = self.layers.index(d) else {
            return;
        };
        let n = n.min(d.layer_point_count(i).saturating_sub(1));
        if let Some((x, y, _)) = d.layer_point(i, n) {
            let at = Point {
                x: bounds.x + bounds.w * x / d.width() as f32,
                y: bounds.y + bounds.h * y / d.height() as f32,
            };
            cx.fill_circle(at, 6., Color::from_rgba8(0, 0, 0, 255));
            cx.fill_circle(at, 5., Color::from_rgba8(255, 255, 255, 255));
            cx.fill_circle(at, 3., cx.skin().colors.accent);
        }
    }
}

pub(super) fn number(value: &Signal<String>) -> Result<f32, String> {
    value
        .peek()
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| tr!("Enter finite numbers in the selected layer fields").to_owned())
}

pub(super) fn field(name: &str, value: &Signal<String>) -> Element {
    text_field(value.clone())
        .label(name)
        .into_element()
        .style(|s| s.size.width = taffy::Dimension::length(76.))
}

pub(super) fn trigger(state: Rc<Editor>) -> Element {
    let tools = state.tools.clone();
    let e = state.clone();
    button(Prop::compute(move || {
        if tools.get().is_some() {
            tr!("Done")
        } else {
            tr!("Transform")
        }
        .to_owned()
    }))
    .disabled(Prop::compute(move || {
        e.revision.get();
        e.busy.get()
            || e.owner.get().is_some()
            || (e.tools.get().is_none() && e.drawing.borrow().layer_count() == 0)
    }))
    .on_click(move || {
        state.tools.update(|mode| {
            if mode.is_none() {
                Some(Mode::Layer)
            } else {
                None
            }
        });
        if state.tools.peek().is_none() {
            state.focus_paper.set(true);
        }
    })
    .into_element()
    .tooltip(tr!("Edit the selected layer or its vector points"))
}

pub(super) fn controls(editor: Rc<Editor>, choose: Rc<dyn Fn(super::FileAction)>) -> Element {
    dynamic(move || {
        let Some(mode) = editor.tools.get() else {
            return vec![];
        };
        if matches!(mode, Mode::Shape | Mode::Area) {
            return vec![super::geometry::controls(
                editor.clone(),
                mode == Mode::Area,
            )];
        }
        if mode == Mode::Lasso {
            return vec![super::lasso::controls(editor.clone())];
        }
        if mode == Mode::WetMix {
            return vec![super::wet_mix::controls(editor.clone())];
        }
        if mode == Mode::BrushTip {
            return vec![super::brush_tip::controls(editor.clone())];
        }
        if mode == Mode::Hand {
            return vec![super::viewport::controls(editor.clone())];
        }
        if mode == Mode::Workspace {
            return vec![super::workspace::controls(editor.clone())];
        }
        if mode == Mode::Preferences {
            return vec![super::preferences::controls(editor.clone())];
        }
        editor.layers.changed.get();
        if mode == Mode::FrameSettings {
            return vec![super::frames::settings(editor.clone())];
        }
        if let Mode::RemoveFrames(index) = mode {
            return vec![super::frames::confirm(editor.clone(), index)];
        }
        if let Mode::Frames(preview) = mode {
            return vec![super::frames::controls(
                editor.clone(),
                preview,
                choose.clone(),
            )];
        }
        let d = editor.drawing.borrow();
        let Some(i) = editor.layers.index(&d) else {
            return vec![];
        };
        if mode == Mode::Rename {
            let text = signal(d.layer_name(i).expect("selected layer").to_owned());
            let e = editor.clone();
            return vec![
                row((
                    label(tr!("Layer")),
                    text_field(text.clone())
                        .label(tr!("New layer name"))
                        .into_element()
                        .style(|s| s.size.width = taffy::Dimension::length(255.)),
                    button(tr!("Apply name")).on_click(move || {
                        e.transform(|d, i| d.rename_layer(i, text.peek()));
                    }),
                ))
                .style(toolbar_style),
            ];
        }
        let count = d.layer_point_count(i);
        let name = label(format!(
            "{}  {}",
            i + 1,
            d.layer_name(i)
                .expect("selected layer")
                .chars()
                .take(30)
                .collect::<String>()
        ))
        .single_line(true)
        .into_element()
        .style(|s| s.size.width = taffy::Dimension::length(110.));
        if mode == Mode::Mixer {
            return vec![super::mixer::controls(editor.clone(), name, &d, i)];
        }
        if mode == Mode::Adjustments {
            return vec![super::adjustments::controls(
                editor.clone(),
                name,
                d.adjustment_count(i),
            )];
        }
        if mode == Mode::Style {
            return vec![super::raster::style_controls(
                editor.clone(),
                name,
                d.layer_opacity(i).expect("opacity"),
                d.layer_blend(i).expect("blend"),
            )];
        }
        let bar = if let Mode::Point(n) = mode
            && count > 0
        {
            let n = n.min(count - 1);
            let (x, y, p) = d.layer_point(i, n).expect("selected point");
            let x = signal(x.to_string());
            let y = signal(y.to_string());
            let pressure = signal(p.to_string());
            let update = |insert| {
                let e = editor.clone();
                let (x, y, p) = (x.clone(), y.clone(), pressure.clone());
                move || {
                    e.transform(|d, i| {
                        let (x, y, p) = (number(&x)?, number(&y)?, number(&p)?);
                        if !(0.0..=1.0).contains(&p) {
                            return Err(tr!("Enter a pressure from 0 to 1").into());
                        }
                        if insert {
                            d.insert_point(i, n + 1, x, y, p)
                        } else {
                            d.move_point(i, n, x, y, p)
                        }
                    })
                }
            };
            let prev = editor.tools.clone();
            let next = prev.clone();
            let remove = editor.clone();
            let back = prev.clone();
            row((
                name,
                button(tr!("Layer")).on_click(move || back.set(Some(Mode::Layer))),
                button(tr!("Prev"))
                    .disabled(n == 0)
                    .on_click(move || prev.set(Some(Mode::Point(n - 1)))),
                label(format!("{} / {count}", n + 1)),
                button(tr!("Next"))
                    .disabled(n + 1 == count)
                    .on_click(move || next.set(Some(Mode::Point(n + 1)))),
                row((label("X"), field(tr!("Point X"), &x)))
                    .style(|s| s.gap = taffy::Size::length(4.)),
                row((label("Y"), field(tr!("Point Y"), &y)))
                    .style(|s| s.gap = taffy::Size::length(4.)),
                row((
                    label(tr!("Pressure")),
                    field(tr!("Point pressure"), &pressure),
                ))
                .style(|s| s.gap = taffy::Size::length(4.)),
                button(tr!("Move")).on_click(update(false)),
                button(tr!("Insert"))
                    .on_click(update(true))
                    .into_element()
                    .tooltip(tr!("Insert after this point")),
                button(tr!("Remove"))
                    .disabled(count == 1)
                    .on_click(move || remove.transform(|d, i| d.delete_point(i, n))),
            ))
        } else {
            let dx = signal("0".to_owned());
            let dy = signal("0".to_owned());
            let angle = signal("15".to_owned());
            let scale = signal("100".to_owned());
            let translate = editor.clone();
            let rotate = editor.clone();
            let resize = editor.clone();
            let style = editor.clone();
            let points = editor.tools.clone();
            let center = (d.width() as f32 * 0.5, d.height() as f32 * 0.5);
            row((
                name,
                label("X"),
                field(tr!("Horizontal offset"), &dx),
                label("Y"),
                field(tr!("Vertical offset"), &dy),
                button(tr!("Shift"))
                    .on_click(move || {
                        translate.transform(|d, i| d.translate_layer(i, number(&dx)?, number(&dy)?))
                    })
                    .into_element()
                    .tooltip(tr!("Move in pixels. Off-page raster pixels are cropped.")),
                field(tr!("Clockwise degrees"), &angle),
                button(tr!("Rotate °"))
                    .on_click(move || {
                        rotate.transform(|d, i| {
                            d.rotate_layer(i, number(&angle)?.to_radians(), center.0, center.1)
                        })
                    })
                    .into_element()
                    .tooltip(tr!("Clockwise around the page center")),
                field(tr!("Scale percent"), &scale),
                button(tr!("Scale %"))
                    .on_click(move || {
                        resize.transform(|d, i| {
                            d.scale_layer(i, number(&scale)? / 100., center.0, center.1)
                        })
                    })
                    .into_element()
                    .tooltip(tr!("Resize about the page center")),
                button(tr!("Apply ink"))
                    .disabled(count == 0)
                    .on_click(move || {
                        style.transform(|d, i| {
                            d.set_layer_brush(
                                i,
                                parse_color(&style.color.peek())
                                    .ok_or(tr!("Enter a six-digit ink color"))?,
                                style.diameter.peek().round() as f32,
                            )
                        })
                    }),
                button(tr!("Points"))
                    .disabled(count == 0)
                    .on_click(move || points.set(Some(Mode::Point(0)))),
            ))
        };
        vec![
            bar.style(toolbar_style)
                .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap),
        ]
    })
}
