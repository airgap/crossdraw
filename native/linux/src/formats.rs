use super::{Editor, FileAction};
use gravitas_ui::{
    element::{Element, Prop},
    reactive::signal,
    widgets::{MenuItem, button, column, menu},
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Format {
    Crow,
    Png,
    Svg,
    TransparentPng,
    Psd,
    Pdf,
    TimelinePdf,
    Jpeg,
    Gif,
    AnimatedGif,
    AnimatedPng,
    WebP,
    Tiff,
}

impl Format {
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Crow => "crow",
            Self::Png | Self::TransparentPng | Self::AnimatedPng => "png",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Pdf | Self::TimelinePdf => "pdf",
            Self::Jpeg => "jpg",
            Self::Gif | Self::AnimatedGif => "gif",
            Self::WebP => "webp",
            Self::Tiff => "tiff",
        }
    }
    pub(super) fn glob(self) -> String {
        let mut pattern = String::from("*.");
        for c in self.extension().chars() {
            pattern.extend(['[', c, c.to_ascii_uppercase(), ']']);
        }
        pattern
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Crow => "Crossdraw",
            Self::Png => "PNG",
            Self::Svg => "SVG",
            Self::TransparentPng => tr!("Transparent PNG"),
            Self::Psd => "PSD",
            Self::Pdf => "PDF",
            Self::TimelinePdf => tr!("Timeline PDF"),
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::AnimatedGif => tr!("Animated GIF"),
            Self::AnimatedPng => tr!("Animated PNG"),
            Self::WebP => "WebP",
            Self::Tiff => "TIFF",
        }
    }
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Crow => tr!("Save a new Crossdraw copy"),
            Self::Png => tr!("Export PNG"),
            Self::Svg => tr!("Export SVG"),
            Self::TransparentPng => tr!("Transparent PNG"),
            Self::Psd => tr!("PSD · Converts vector strokes to pixels and bakes effects"),
            Self::Pdf => "PDF",
            Self::TimelinePdf => tr!("Timeline PDF · One page per frame"),
            Self::Jpeg => tr!("JPEG · White background"),
            Self::Gif => tr!("GIF · White background"),
            Self::AnimatedGif => tr!("Animated GIF · White background"),
            Self::AnimatedPng => tr!("Animated PNG · White background"),
            Self::WebP => tr!("WebP · Transparent"),
            Self::Tiff => tr!("TIFF · Transparent"),
        }
    }
}

pub(super) fn exports(
    editor: Rc<Editor>,
    choose: Rc<dyn Fn(FileAction)>,
    disabled: Prop<bool>,
) -> Element {
    let open = signal(false);
    let trigger = open.clone();
    let entries = [
        Format::Png,
        Format::Svg,
        Format::TransparentPng,
        Format::Psd,
        Format::Pdf,
        Format::Jpeg,
        Format::Gif,
        Format::WebP,
        Format::Tiff,
    ]
    .into_iter()
    .map(|format| {
        let state = editor.clone();
        let choose = choose.clone();
        MenuItem::new(format.title(), move || {
            state.choose(FileAction::Write(format), true, &*choose)
        })
    })
    .collect();
    column((
        button(tr!("Export…"))
            .disabled(disabled)
            .on_click(move || trigger.set(true)),
        menu(open, entries),
    ))
}
