use super::{Editor, toolbar_style, transform::field};
use crossdraw_engine::Adjustment;
use gravitas_ui::{
    element::{Element, Prop},
    reactive::{Signal, signal},
    widgets::{MenuItem, button, column, dynamic, label, menu, row, toggle},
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
    ShadowHighlight,
    PhotoFilter,
}

pub(super) struct Settings {
    selected: Signal<(&'static str, Kind)>,
    threshold: Signal<String>,
    levels: Signal<String>,
    brightness: Signal<String>,
    contrast: Signal<String>,
    shadows: Signal<String>,
    highlights: Signal<String>,
    filter_color: Signal<String>,
    density: Signal<String>,
    preserve: Signal<bool>,
}

fn choices() -> [(&'static str, Kind); 10] {
    [
        (tr!("Invert"), Kind::Invert),
        (tr!("Desaturate"), Kind::Desaturate),
        (tr!("Threshold"), Kind::Threshold),
        (tr!("Posterize"), Kind::Posterize),
        (tr!("Brightness / contrast"), Kind::Tone),
        (tr!("Vibrance +50%"), Kind::Vibrance),
        (tr!("Exposure +1 EV"), Kind::Exposure(1)),
        (tr!("Exposure −1 EV"), Kind::Exposure(-1)),
        (tr!("Shadows / highlights"), Kind::ShadowHighlight),
        (tr!("Photo filter"), Kind::PhotoFilter),
    ]
}

impl Settings {
    pub fn new() -> Self {
        Self {
            selected: signal(choices()[0]),
            threshold: signal("128".into()),
            levels: signal("4".into()),
            brightness: signal("0".into()),
            contrast: signal("0".into()),
            shadows: signal("25".into()),
            highlights: signal("25".into()),
            filter_color: signal("#ec8a28".into()),
            density: signal("25".into()),
            preserve: signal(true),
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
                    .map_err(|_| tr!("Enter a threshold from 0 to 255"))?,
            },
            Kind::Posterize => Adjustment::Posterize {
                levels: self
                    .levels
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| tr!("Enter 2 to 256 levels"))?,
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
                    .map_err(|_| tr!("Enter brightness from -100 to 100"))?,
                contrast: self
                    .contrast
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| tr!("Enter contrast from -100 to 100"))?,
            },
            Kind::ShadowHighlight => Adjustment::ShadowHighlight {
                shadows: self
                    .shadows
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| tr!("Enter shadows from -100 to 100%"))?,
                highlights: self
                    .highlights
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| tr!("Enter highlights from -100 to 100%"))?,
            },
            Kind::PhotoFilter => Adjustment::PhotoFilter {
                color: crate::parse_color(&self.filter_color.peek()).ok_or(tr!(
                    "Enter the filter color as six hex digits, like #ec8a28"
                ))?,
                density: self
                    .density
                    .peek()
                    .trim()
                    .parse()
                    .map_err(|_| tr!("Enter filter density from 0 to 100%"))?,
                preserve_luminosity: self.preserve.peek(),
            },
        })
    }
}

pub(super) fn controls(editor: Rc<Editor>, name: Element, count: usize) -> Element {
    let show = signal(false);
    let trigger = show.clone();
    let entries = choices()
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
                field(tr!("Threshold value"), &s.threshold),
            ))],
            Kind::Posterize => vec![row((
                label(tr!("Levels 2–256")),
                field(tr!("Posterize levels"), &s.levels),
            ))],
            Kind::Tone => vec![row((
                label(tr!("Brightness")),
                field(tr!("Brightness value"), &s.brightness),
                label(tr!("Contrast")),
                field(tr!("Contrast value"), &s.contrast),
            ))],
            Kind::ShadowHighlight => vec![
                row((
                    label(tr!("Shadows %")),
                    field(tr!("Shadows value"), &s.shadows),
                    label(tr!("Highlights %")),
                    field(tr!("Highlights value"), &s.highlights),
                ))
                .style(|s| s.gap = taffy::Size::length(4.)),
            ],
            Kind::PhotoFilter => vec![
                row((
                    label("Color"),
                    field(tr!("Filter color"), &s.filter_color),
                    label(tr!("Density %")),
                    field(tr!("Filter density"), &s.density),
                ))
                .style(|s| s.gap = taffy::Size::length(4.)),
                row((
                    label(tr!("Preserve luminosity")),
                    toggle(
                        tr!("Preserve luminosity in photo filter"),
                        s.preserve.clone(),
                    ),
                )),
            ],
            Kind::Invert | Kind::Desaturate | Kind::Vibrance | Kind::Exposure(_) => vec![],
        }
    });
    let apply = editor.clone();
    let mix = editor.tools.clone();
    row((
        name,
        super::Spoken(
            label(translated!("Effects  {count}", "Efectos  {count}"))
                .live(accesskit::Live::Polite),
        ),
        column((
            button(Prop::compute(move || active.get().0.to_owned()))
                .on_click(move || trigger.set(true)),
            menu(show, entries),
        )),
        params,
        button(tr!("Add effect")).on_click(move || {
            apply.transform(|d, i| d.add_adjustment(i, apply.adjustments.adjustment()?))
        }),
        button(tr!("Channel mixer…"))
            .on_click(move || mix.set(Some(super::transform::Mode::Mixer))),
        button(tr!("Clear effects"))
            .disabled(count == 0)
            .on_click(move || editor.transform(|d, i| d.clear_adjustments(i))),
    ))
    .style(toolbar_style)
    .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}
