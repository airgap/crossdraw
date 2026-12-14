use super::{
    Editor, Tool,
    transform::{Mode, field},
};
use crossdraw_engine::{Calibration, Dynamics, Texture};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    reactive::{Signal, signal},
    widgets::{MenuItem, button, column, label, menu, row},
};
use std::rc::Rc;

pub(super) fn button_for(editor: &Rc<Editor>) -> Element {
    let edit = editor.clone();
    let active = editor.paint.dynamics.clone();
    let text = Prop::compute(move || {
        if active.get().is_some() {
            tr!("Custom tip…")
        } else {
            tr!("Brush tip…")
        }
        .to_string()
    });
    button(text)
        .disabled(editor.busy.clone())
        .on_click(move || {
            if edit.owner.get().is_none() {
                edit.tools.set(Some(Mode::BrushTip));
            }
        })
        .into_element()
        .tooltip(tr!("Adjust pressure, texture and spacing"))
}

fn number(input: &Signal<String>, hint: &str) -> Result<f32, String> {
    input
        .peek()
        .trim()
        .replace(',', ".")
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| hint.to_string())
}

fn set(editor: &Editor, tip: Option<Dynamics>) {
    if editor.busy.peek() || editor.owner.get().is_some() {
        return;
    }
    if !editor.layers.select_paint(&editor.drawing.borrow()) {
        editor.notice(tr!("Show a paint layer or create one with + Paint"));
        return;
    }
    editor.paint.dynamics.set(tip);
    editor.set_paint_tool(Tool::Brush);
    editor.notice(if tip.is_some() {
        tr!("Custom brush tip active")
    } else {
        tr!("Classic brush active")
    });
}

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    let initial = editor.paint.dynamics.peek().unwrap_or(Dynamics {
        spacing: 0.2,
        smoothing: 20.,
        calibration: Calibration::Linear,
        tilt_boost: 50.,
        texture: Some(Texture::Canvas),
        texture_scale: 100.,
        texture_depth: 80.,
    });
    let spacing = signal(initial.spacing.to_string());
    let smoothing = signal(initial.smoothing.to_string());
    let tilt = signal(initial.tilt_boost.to_string());
    let scale = signal(initial.texture_scale.to_string());
    let depth = signal(initial.texture_depth.to_string());
    let tips = [
        (tr!("No texture"), None),
        (tr!("Noise"), Some(Texture::Noise)),
        (tr!("Canvas"), Some(Texture::Canvas)),
        (tr!("Burlap"), Some(Texture::Burlap)),
        (tr!("Brick"), Some(Texture::Brick)),
        (tr!("Crosshatch"), Some(Texture::Crosshatch)),
    ];
    let curves = [
        (tr!("Light"), Calibration::Light),
        (tr!("Linear"), Calibration::Linear),
        (tr!("Heavy"), Calibration::Heavy),
    ];
    let tip = signal(
        tips.iter()
            .position(|&(_, t)| t == initial.texture)
            .expect("known texture"),
    );
    let pressure = signal(
        curves
            .iter()
            .position(|&(_, c)| c == initial.calibration)
            .expect("known pressure curve"),
    );
    let picker = |title: &'static str, options: Vec<_>, selected: &Signal<usize>, first: bool| {
        let open = signal(false);
        let trigger = open.clone();
        let active = selected.clone();
        let entries = options
            .iter()
            .enumerate()
            .map(|(i, &label)| {
                let value = selected.clone();
                MenuItem::new(label, move || value.set(i))
            })
            .collect();
        column((
            button(Prop::compute(move || {
                format!("{title} · {}", options[active.get()])
            }))
            .on_click(move || trigger.set(true))
            .into_element()
            .focus_when(first),
            menu(open, entries),
        ))
    };
    let apply = editor.clone();
    let limits =
        tr!("Spacing above 0 through 2, smoothing 0–90%, tilt and depth 0–100%, scale 10–1000%");
    let gap = |s: &mut taffy::Style| {
        s.gap = taffy::Size::length(6.);
        s.align_items = taffy::AlignItems::CENTER;
        s.flex_wrap = taffy::FlexWrap::Wrap;
    };
    column((
        row((
            picker(tr!("Texture"), tips.map(|t| t.0).to_vec(), &tip, true),
            picker(
                tr!("Pressure"),
                curves.map(|c| c.0).to_vec(),
                &pressure,
                false,
            ),
        ))
        .style(gap),
        row((
            row((
                label(tr!("Spacing ×")),
                field(tr!("Spacing in brush diameters"), &spacing),
            ))
            .style(gap),
            row((
                label(tr!("Smooth %")),
                field(tr!("Stroke smoothing"), &smoothing),
            ))
            .style(gap),
            row((label(tr!("Tilt %")), field(tr!("Tilt boost"), &tilt))).style(gap),
        ))
        .style(gap),
        row((
            row((label(tr!("Scale %")), field(tr!("Texture scale"), &scale))).style(gap),
            row((label(tr!("Depth %")), field(tr!("Texture depth"), &depth))).style(gap),
        ))
        .style(gap),
        row((
            button(tr!("Apply tip")).on_click(move || {
                let params = || -> Result<Dynamics, String> {
                    let dynamics = Dynamics {
                        spacing: number(&spacing, limits)?,
                        smoothing: number(&smoothing, limits)?,
                        calibration: curves[pressure.peek()].1,
                        tilt_boost: number(&tilt, limits)?,
                        texture: tips[tip.peek()].1,
                        texture_scale: number(&scale, limits)?,
                        texture_depth: number(&depth, limits)?,
                    };
                    dynamics.validate().map_err(|_| limits)?;
                    Ok(dynamics)
                };
                match params() {
                    Ok(tip) => set(&apply, Some(tip)),
                    Err(e) => apply.notice(&e),
                }
            }),
            button(tr!("Classic brush")).on_click(move || set(&editor, None)),
        ))
        .style(gap),
    ))
    .style(|s| {
        s.gap = taffy::Size::length(5.);
        s.padding = taffy::Rect::length(8.);
    })
}
