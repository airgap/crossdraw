use super::{
    Editor, FileAction, Format, toolbar_style,
    transform::{Mode, field},
};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    widgets::{button, label, row},
};
use std::rc::Rc;

#[derive(PartialEq)]
pub(super) struct Preview {
    pub index: usize,
    pub pixels: Vec<u8>,
}

impl Editor {
    fn preview(&self, index: usize) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        match self.drawing.borrow().frame_pixels(index) {
            Ok(pixels) => self
                .tools
                .set(Some(Mode::Frames(Some(Rc::new(Preview { index, pixels }))))),
            Err(error) => self.notice(&error),
        }
    }
}

pub(super) fn controls(
    editor: Rc<Editor>,
    preview: Option<Rc<Preview>>,
    choose: Rc<dyn Fn(FileAction)>,
) -> Element {
    let d = editor.drawing.borrow();
    let count = d.frame_count();
    let disabled = |unavailable| {
        let busy = editor.busy.clone();
        Prop::compute(move || unavailable || busy.get())
    };
    let export = editor.clone();
    let export_gif = button("Export GIF…")
        .disabled(disabled(count == 0))
        .on_click(move || export.choose(FileAction::Write(Format::AnimatedGif), true, &*choose))
        .into_element()
        .tooltip("Export all frames on white paper");
    let bar = if let Some(frame) = preview {
        let i = frame.index;
        let duration = d
            .animation()
            .and_then(|t| t.duration(i))
            .expect("previewed frame");
        let earlier = editor.clone();
        let later = editor.clone();
        let live = editor.tools.clone();
        row((
            label(format!("Frame {} / {count}   {duration:.0} ms", i + 1)),
            button("Previous frame")
                .disabled(disabled(i == 0))
                .on_click(move || earlier.preview(i - 1)),
            button("Next frame")
                .disabled(disabled(i + 1 >= count))
                .on_click(move || later.preview(i + 1)),
            button("Back to artwork")
                .disabled(disabled(false))
                .on_click(move || live.set(Some(Mode::Frames(None)))),
            export_gif,
        ))
    } else {
        let capture = editor.clone();
        let clear = editor.clone();
        let preview = editor.clone();
        row((
            label(format!("Frames  {count}")),
            row((
                label("Duration (ms)"),
                field("Frame duration", &editor.frame_duration),
            )),
            button("Capture")
                .disabled(disabled(false))
                .on_click(move || {
                    capture.edit(|d| {
                        let ms = capture
                            .frame_duration
                            .peek()
                            .trim()
                            .parse::<u32>()
                            .map_err(|_| "Enter 20 to 600000 milliseconds")?;
                        d.capture_frame(ms).map(|_| ())
                    })
                })
                .into_element()
                .tooltip("Append this visibility and opacity setting for each layer"),
            button("Preview")
                .disabled(disabled(count == 0))
                .on_click(move || preview.preview(0)),
            button("Clear frames")
                .disabled(disabled(count == 0))
                .on_click(move || clear.edit(|d| d.clear_frames())),
            export_gif,
        ))
    };
    bar.style(toolbar_style)
        .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}
