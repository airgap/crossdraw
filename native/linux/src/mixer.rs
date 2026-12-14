use super::{
    Drawing, Editor, Spoken,
    transform::{Mode, field},
};
use crossdraw_engine::Adjustment;
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    reactive::{Signal, signal},
    widgets::{MenuItem, button, column, dynamic, label, menu, row},
};
use std::rc::Rc;

pub(super) fn controls(editor: Rc<Editor>, name: Element, d: &Drawing, layer: usize) -> Element {
    let mut choices = vec![
        (
            tr!("New RGB mixer").to_string(),
            None,
            Adjustment::ChannelMatrix {
                rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            },
        ),
        (
            tr!("New gray mixer").to_string(),
            None,
            Adjustment::ChannelGray {
                weights: [0.2126, 0.7152, 0.0722],
            },
        ),
        (
            tr!("New black and white").to_string(),
            None,
            Adjustment::BlackWhite {
                reds: 0.,
                yellows: 0.,
                greens: 0.,
                cyans: 0.,
                blues: 0.,
                magentas: 0.,
            },
        ),
    ];
    for slot in 0..d.adjustment_count(layer) {
        let adjustment = d.adjustment(layer, slot).expect("listed effect");
        let n = slot + 1;
        let text = match adjustment {
            Adjustment::ChannelGray { .. } => {
                translated!("Edit gray mixer {n}", "Editar mezcla gris {n}")
            }
            Adjustment::ChannelMatrix { .. } => {
                translated!("Edit RGB mixer {n}", "Editar mezcla RGB {n}")
            }
            _ => continue,
        };
        choices.push((text, Some(slot), adjustment));
    }
    let current = signal(choices[0].clone());
    let entries = choices
        .into_iter()
        .map(|item| {
            let active = current.clone();
            MenuItem::new(item.0.clone(), move || active.set(item.clone()))
        })
        .collect();
    let caption = current.clone();
    let open = signal(false);
    let trigger = open.clone();
    let back = editor.clone();
    let revision = d.revision();
    let params = dynamic(move || {
        let (_, slot, initial) = current.get();
        let (inputs, fields) = inputs(initial);
        let apply = editor.clone();
        let action = if slot.is_some() {
            tr!("Update mixer")
        } else {
            tr!("Add effect")
        };
        vec![
            row((
                inputs,
                button(action).on_click(move || {
                    let mut applied = false;
                    apply.transform(|d, i| {
                        if i != layer || d.revision() != revision {
                            return Err(tr!("Choose the mixer again for this layer").into());
                        }
                        let mix = parse(initial, &fields)?;
                        if let Some(slot) = slot {
                            d.set_channel_mixer(i, slot, mix)?;
                        } else {
                            d.add_adjustment(i, mix)?;
                        }
                        applied = true;
                        Ok(())
                    });
                    if applied {
                        apply.tools.set(Some(Mode::Adjustments));
                    }
                }),
            ))
            .style(|s| {
                s.gap = taffy::Size::length(8.);
                s.align_items = taffy::AlignItems::CENTER;
            }),
        ]
    });
    column((
        row((
            name,
            column((
                button(Prop::compute(move || caption.get().0))
                    .on_click(move || trigger.set(true))
                    .into_element()
                    .focus_when(true),
                menu(open, entries),
            )),
            button(tr!("Back to FX")).on_click(move || {
                back.tools.set(Some(Mode::Adjustments));
                back.focus_paper.set(true);
            }),
        ))
        .style(|s| {
            s.gap = taffy::Size::length(8.);
            s.align_items = taffy::AlignItems::CENTER;
        }),
        params,
    ))
    .style(|s| {
        s.padding = taffy::Rect::length(8.);
        s.gap = taffy::Size::length(4.);
    })
}

fn inputs(initial: Adjustment) -> (Element, Vec<Signal<String>>) {
    let gap = |s: &mut taffy::Style| s.gap = taffy::Size::length(5.);
    let mut fields = Vec::new();
    let mut rows = Vec::new();
    let colors = [tr!("Red"), tr!("Green"), tr!("Blue")];
    let mut weights = |output: &str, values: [f64; 3]| {
        let inputs = values.map(|v| signal(v.to_string()));
        let input = |n: usize| {
            field(
                &translated!("{output} from {}", "{output} desde {}", colors[n]),
                &inputs[n],
            )
        };
        rows.push(
            row((
                Spoken(label(output))
                    .into_element()
                    .style(|s| s.size.width = taffy::Dimension::length(70.)),
                input(0),
                input(1),
                input(2),
            ))
            .style(gap),
        );
        fields.extend(inputs);
    };
    let hint = match initial {
        Adjustment::ChannelMatrix { rows } => {
            for (name, row) in colors.into_iter().zip(rows) {
                weights(name, row);
            }
            tr!("Input weights · Red / Green / Blue")
        }
        Adjustment::ChannelGray { weights: gray } => {
            weights(tr!("Gray"), gray);
            tr!("Input weights · Red / Green / Blue")
        }
        Adjustment::BlackWhite {
            reds,
            yellows,
            greens,
            cyans,
            blues,
            magentas,
        } => {
            let names = [
                tr!("Reds"),
                tr!("Yellows"),
                tr!("Greens"),
                tr!("Cyans"),
                tr!("Blues"),
                tr!("Magentas"),
            ];
            for (i, pair) in [[reds, yellows], [greens, cyans], [blues, magentas]]
                .into_iter()
                .enumerate()
            {
                let values = pair.map(|v| signal(v.to_string()));
                let hue = |n: usize| {
                    let name = names[i * 2 + n];
                    row((
                        label(name)
                            .into_element()
                            .style(|s| s.size.width = taffy::Dimension::length(85.)),
                        field(&format!("{name} (%)"), &values[n]),
                    ))
                };
                rows.push(row((hue(0), hue(1))).style(gap));
                fields.extend(values);
            }
            tr!("Hue adjustments · −200 to 300%")
        }
        _ => unreachable!("mixer choice"),
    };
    (
        column((Spoken(label(hint).small()), column(rows).style(gap))).style(gap),
        fields,
    )
}

fn parse(initial: Adjustment, fields: &[Signal<String>]) -> Result<Adjustment, String> {
    let value = |i: usize| {
        fields[i]
            .peek()
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or(tr!("Enter finite numbers in the mixer"))
    };
    let triple = |i| -> Result<[f64; 3], String> { Ok([value(i)?, value(i + 1)?, value(i + 2)?]) };
    Ok(match initial {
        Adjustment::ChannelMatrix { .. } => Adjustment::ChannelMatrix {
            rows: [triple(0)?, triple(3)?, triple(6)?],
        },
        Adjustment::ChannelGray { .. } => Adjustment::ChannelGray {
            weights: triple(0)?,
        },
        Adjustment::BlackWhite { .. } => Adjustment::BlackWhite {
            reds: value(0)?,
            yellows: value(1)?,
            greens: value(2)?,
            cyans: value(3)?,
            blues: value(4)?,
            magentas: value(5)?,
        },
        _ => unreachable!("mixer choice"),
    })
}
