use super::{Editor, toolbar_style, transform::field};
use crossdraw_engine::Adjustment;
use gravitas_ui::{
    element::{Element, Prop},
    reactive::{Signal, signal},
    widgets::{MenuItem, button, column, dynamic, label, menu, row},
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Invert,
    Desaturate,
    Threshold,
    Posterize,
    Tone,
    Vibrance,
    Exposure(i8),
}

pub(super) struct Settings {
    selected: Signal<(&'static str, Kind)>,
    threshold: Signal<String>,
    levels: Signal<String>,
    brightness: Signal<String>,
    contrast: Signal<String>,
}

const CHOICES: [(&str, Kind); 8] = [
    ("Invert", Kind::Invert),
    ("Desaturate", Kind::Desaturate),
    ("Threshold", Kind::Threshold),
    ("Posterize", Kind::Posterize),
    ("Brightness / contrast", Kind::Tone),
    ("Vibrance +50%", Kind::Vibrance),
    ("Exposure +1 EV", Kind::Exposure(1)),
    ("Exposure −1 EV", Kind::Exposure(-1)),
];

impl Settings {
    pub fn new() -> Self {
        Self {
            selected: signal(CHOICES[0]),
            threshold: signal("128".into()),
            levels: signal("4".into()),
            brightness: signal("0".into()),
            contrast: signal("0".into()),
        }
    }

    fn adjustment(&self) -> Result<Adjustment, String> {
        Ok(match self.selected.peek().1 {
            Kind::Invert => Adjustment::Invert,
            Kind::Desaturate => Adjustment::Desaturate,
            Kind::Threshold => Adjustment::Threshold {
                value: self
                    .threshold
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a threshold from 0 to 255")?,
            },
            Kind::Posterize => Adjustment::Posterize {
                levels: self
                    .levels
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| "Enter 2 to 256 levels")?,
            },
            Kind::Vibrance => Adjustment::Vibrance {
                amount: 50.,
                saturation: 0.,
            },
            Kind::Exposure(stops) => Adjustment::Exposure {
                exposure: f64::from(stops),
                offset: 0.,
                gamma: 1.,
            },
            Kind::Tone => Adjustment::BrightnessContrast {
                brightness: self
                    .brightness
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| "Enter brightness from -100 to 100")?,
                contrast: self
                    .contrast
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| "Enter contrast from -100 to 100")?,
            },
        })
    }
}

pub(super) fn controls(editor: Rc<Editor>, name: Element, count: usize) -> Element {
    let show = signal(false);
    let trigger = show.clone();
    let entries = CHOICES
        .into_iter()
        .map(|choice| {
            let selected = editor.adjustments.selected.clone();
            MenuItem::new(choice.0, move || selected.set(choice))
        })
        .collect();
    let active = editor.adjustments.selected.clone();
    let options = editor.clone();
    let params = dynamic(move || {
        let s = &options.adjustments;
        match s.selected.get().1 {
            Kind::Threshold => vec![row((
                label("0–255"),
                field("Threshold value", &s.threshold),
            ))],
            Kind::Posterize => vec![row((
                label("Levels 2–256"),
                field("Posterize levels", &s.levels),
            ))],
            Kind::Tone => vec![row((
                label("Brightness"),
                field("Brightness value", &s.brightness),
                label("Contrast"),
                field("Contrast value", &s.contrast),
            ))],
            Kind::Invert | Kind::Desaturate | Kind::Vibrance | Kind::Exposure(_) => vec![],
        }
    });
    let apply = editor.clone();
    row((
        name,
        label(format!("Effects  {count}")),
        column((
            button(Prop::compute(move || active.get().0.to_owned()))
                .on_click(move || trigger.set(true)),
            menu(show, entries),
        )),
        params,
        button("Add effect").on_click(move || {
            apply.transform(|d, i| d.add_adjustment(i, apply.adjustments.adjustment()?))
        }),
        button("Clear effects")
            .disabled(count == 0)
            .on_click(move || editor.transform(|d, i| d.clear_adjustments(i))),
    ))
    .style(toolbar_style)
    .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}
