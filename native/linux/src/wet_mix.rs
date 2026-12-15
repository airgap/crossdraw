use super::{Editor, Tool, transform::field};
use crossdraw_engine::MixerBrush;
use gravitas_ui::{
    element::Element,
    reactive::{Signal, signal},
    widgets::{button, column, label, row},
};
use std::rc::Rc;

pub(super) fn controls(editor: Rc<Editor>) -> Element {
    let m = editor.paint.mixer.peek();
    let [wet, load, mix, flow, hardness, spacing] =
        [m.wet, m.load, m.mix, m.flow, m.hardness * 100., m.spacing]
            .map(|value| signal(value.to_string()));
    let gap = |s: &mut taffy::Style| {
        s.flex_wrap = taffy::FlexWrap::Wrap;
        s.gap = taffy::Size::length(6.);
        s.align_items = taffy::AlignItems::CENTER;
    };
    let control = |name: &str, title: &str, input: &Signal<String>, first: bool| {
        row((
            label(name.to_owned()),
            field(title, input).focus_when(first),
        ))
        .style(gap)
    };
    let error = tr!("Use 0–100% and spacing above 0 through 2");
    let back = editor.tools.clone();
    let focus = editor.focus_paper.clone();
    column((
        row((
            control(tr!("Wet %"), tr!("Wetness (%)"), &wet, true),
            control(tr!("Load %"), tr!("Paint load (%)"), &load, false),
            control(tr!("Mix %"), tr!("Mix ratio (%)"), &mix, false),
        ))
        .style(gap),
        row((
            control(tr!("Flow %"), tr!("Paint flow (%)"), &flow, false),
            control(
                tr!("Hardness %"),
                tr!("Brush hardness (%)"),
                &hardness,
                false,
            ),
            control(
                tr!("Spacing ×"),
                tr!("Spacing in brush diameters"),
                &spacing,
                false,
            ),
        ))
        .style(gap),
        row((
            button(tr!("Apply mix")).on_click(move || {
                if editor.owner.get().is_some() || editor.busy.peek() {
                    return;
                }
                let parse = |v: &Signal<String>| {
                    v.peek()
                        .trim()
                        .replace(',', ".")
                        .parse::<f64>()
                        .map_err(|_| error)
                };
                let settings = || {
                    let m = MixerBrush {
                        wet: parse(&wet)?,
                        load: parse(&load)?,
                        mix: parse(&mix)?,
                        flow: parse(&flow)?,
                        hardness: parse(&hardness)? / 100.,
                        spacing: parse(&spacing)?,
                    };
                    m.validate().map_err(|_| error)?;
                    Ok::<_, &str>(m)
                };
                match settings() {
                    Ok(m) => {
                        editor.set_paint_tool(Tool::Mixer);
                        if editor.tools.peek().is_none() {
                            editor.paint.mixer.set(m);
                            editor.notice(tr!("Wet brush active"));
                        }
                    }
                    Err(error) => editor.notice(error),
                }
            }),
            button(tr!("Cancel")).on_click(move || {
                back.set(None);
                focus.set(true);
            }),
        ))
        .style(gap),
    ))
    .style(gap)
}
