use super::{
    Editor, FileAction, Format, toolbar_style,
    transform::{Mode, field},
};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    reactive::{Signal, signal},
    time,
    widgets::{button, label, row},
};
use std::{rc::Rc, time::Duration};

#[derive(PartialEq)]
pub(super) struct Frame {
    pub index: usize,
    pub pixels: Vec<u8>,
}

pub(super) struct Preview {
    pub frame: Signal<Rc<Frame>>,
    started: Option<Duration>,
}

impl PartialEq for Preview {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Preview {
    fn schedule(self: &Rc<Self>, editor: &Rc<Editor>, started: Duration, delay_ms: f64) {
        let preview = Rc::downgrade(self);
        let weak = Rc::downgrade(editor);
        // The scope that owns the controls cancels outstanding timers on dismissal.
        time::after(
            Duration::from_secs_f64(delay_ms.max(1.) / 1000.),
            move || {
                let (Some(preview), Some(editor)) = (preview.upgrade(), weak.upgrade()) else {
                    return;
                };
                if !matches!(editor.tools.peek(), Some(Mode::Frames(Some(ref active))) if Rc::ptr_eq(active,&preview))
                {
                    return;
                }
                if let Err(error) = preview.tick(&editor, started) {
                    editor.tools.set(Some(Mode::Frames(None)));
                    editor.notice(&error);
                }
            },
        );
    }

    fn tick(self: &Rc<Self>, editor: &Rc<Editor>, started: Duration) -> Result<(), String> {
        let drawing = editor.drawing.borrow();
        let timeline = drawing.animation().ok_or(tr!("Capture a frame first"))?;
        let elapsed = (time::now() - started).as_secs_f64() * 1000.;
        let index = timeline.frame_at(elapsed)?;
        if index != self.frame.peek().index {
            let pixels = drawing.frame_pixels(index)?;
            self.frame.set(Rc::new(Frame { index, pixels }));
        }
        let total = timeline.total_time();
        if !timeline.looping() && elapsed >= total {
            // A file chooser may be open. Finish the pass even while input is blocked.
            editor.tools.set(Some(Mode::Frames(Some(Rc::new(Preview {
                frame: self.frame.clone(),
                started: None,
            })))));
            editor.focus_paper.set(true);
            return Ok(());
        }
        // Use elapsed time so a delayed wake skips missed frames without slowing the loop.
        let boundary: f64 = (0..=index)
            .map(|i| timeline.duration(i).expect("playing frame"))
            .sum();
        self.schedule(editor, started, boundary - elapsed % total);
        Ok(())
    }
}

impl Editor {
    fn update_timeline(
        &self,
        apply: impl FnOnce(&mut crossdraw_engine::Timeline, &super::Drawing) -> Result<(), String>,
    ) {
        self.edit(|d| {
            let mut t = d.animation().ok_or(tr!("Capture a frame first"))?.clone();
            apply(&mut t, d)?;
            d.set_animation(Some(t))
        })
    }

    fn edit_frame(&self, index: usize, copy: bool) {
        let mut selected = false;
        self.edit(|d| {
            if copy {
                d.copy_frame(index)?;
            } else {
                d.select_frame(index)?;
            }
            selected = true;
            Ok(())
        });
        if selected {
            self.tools.set(None);
            self.focus_paper.set(true);
        }
    }

    pub(super) fn frame_status(&self) -> String {
        self.layers.changed.get();
        let d = self.drawing.borrow();
        let Some(t) = d.animation() else {
            return String::new();
        };
        let index = t.current();
        let cel = t.cel_id(index);
        let count = (0..t.frame_count()).filter(|i| t.cel_id(*i) == cel).count();
        let link = if count > 1 {
            translated!(
                "Art shared by {count} frames",
                "Obra compartida por {count} cuadros"
            )
        } else if cel.is_some() {
            tr!("Independent ink").into()
        } else {
            tr!("Shared artwork").into()
        };
        translated!(
            "Frame {} of {} · {link} · ",
            "Cuadro {} de {} · {link} · ",
            index + 1,
            t.frame_count()
        )
    }

    fn preview(&self, index: usize) {
        self.show_frame(index, false);
        self.focus_paper.set(true);
    }

    fn show_frame(&self, index: usize, playing: bool) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        match self.drawing.borrow().frame_pixels(index) {
            Ok(pixels) => self.tools.set(Some(Mode::Frames(Some(Rc::new(Preview {
                frame: signal(Rc::new(Frame { index, pixels })),
                started: playing.then(time::now),
            }))))),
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
    if let Some(ref player) = preview
        && let Some(started) = player.started
    {
        let duration = d
            .animation()
            .and_then(|t| t.duration(0))
            .expect("playing timeline");
        player.schedule(&editor, started, duration);
        let status = player.frame.clone();
        let current = player.frame.clone();
        let stop = editor.clone();
        let back = editor.clone();
        return row((
            button(tr!("Stop"))
                .disabled(disabled(false))
                .on_click(move || stop.preview(current.peek().index))
                .into_element()
                .focus_when(true),
            label(Prop::compute(move || {
                let index = status.get().index + 1;
                translated!(
                    "Playing {index} / {count}",
                    "Reproduciendo {index} / {count}"
                )
            })),
            button(tr!("Back to artwork"))
                .disabled(disabled(false))
                .on_click(move || {
                    back.tools.set(Some(Mode::Frames(None)));
                    back.focus_paper.set(true);
                }),
        ))
        .style(toolbar_style)
        .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap);
    }
    let has_paint = (0..d.layer_count()).any(|i| d.is_raster(i));
    let copy = editor.clone();
    let copy_index = preview
        .as_ref()
        .map(|f| f.frame.peek().index)
        .or_else(|| d.animation().map(|t| t.current()));
    let duplicate = button(tr!("Copy ink"))
        .disabled(disabled(copy_index.is_none() || has_paint))
        .on_click(move || {
            if let Some(i) = copy_index {
                copy.edit_frame(i, true);
            }
        })
        .into_element()
        .tooltip(tr!(
            "Edit a new, independent copy of this frame. Requires vector layers only."
        ));
    let pages = editor.clone();
    let save_pages = choose.clone();
    let export_pdf = button(tr!("Timeline PDF…"))
        .disabled(disabled(count == 0))
        .on_click(move || pages.choose(FileAction::Write(Format::TimelinePdf), true, &*save_pages))
        .into_element()
        .tooltip(tr!(
            "Export one page per frame with its captured visibility and opacity"
        ));
    let apng = editor.clone();
    let save_apng = choose.clone();
    let export_apng = button(tr!("Export APNG…"))
        .disabled(disabled(count == 0))
        .on_click(move || {
            let result = apng.drawing.borrow().check_animated_png();
            match result {
                Ok(()) => apng.choose(FileAction::Write(Format::AnimatedPng), true, &*save_apng),
                Err(error) => apng.notice(&error),
            }
        })
        .into_element()
        .tooltip(tr!("Export all frames on white paper as an animated PNG"));
    let export = editor.clone();
    let export_gif = button(tr!("Export GIF…"))
        .disabled(disabled(count == 0))
        .on_click(move || {
            let result = export.drawing.borrow().check_animated_gif();
            match result {
                Ok(()) => export.choose(FileAction::Write(Format::AnimatedGif), true, &*choose),
                Err(error) => export.notice(&error),
            }
        })
        .into_element()
        .tooltip(tr!("Export all frames on white paper"));
    let bar = if let Some(frame) = preview {
        let i = frame.frame.peek().index;
        let duration = d
            .animation()
            .and_then(|t| t.duration(i))
            .expect("previewed frame");
        let earlier = editor.clone();
        let later = editor.clone();
        let live = editor.tools.clone();
        let edit = editor.clone();
        row((
            label(translated!(
                "Frame {} / {count}   {duration:.0} ms",
                "Cuadro {} / {count}   {duration:.0} ms",
                i + 1
            )),
            button(tr!("Previous frame"))
                .disabled(disabled(i == 0))
                .on_click(move || earlier.preview(i - 1)),
            button(tr!("Next frame"))
                .disabled(disabled(i + 1 >= count))
                .on_click(move || later.preview(i + 1)),
            button(tr!("Edit frame"))
                .disabled(disabled(false))
                .on_click(move || edit.edit_frame(i, false))
                .into_element()
                .tooltip(tr!(
                    "Edit the source artwork. Frames sharing this drawing also change."
                )),
            duplicate,
            button(tr!("Back to artwork"))
                .disabled(disabled(false))
                .on_click(move || live.set(Some(Mode::Frames(None)))),
            export_gif,
            export_apng,
            export_pdf,
        ))
    } else {
        let capture = editor.clone();
        let clear = editor.clone();
        let manage = editor.tools.clone();
        let other_art = d
            .animation()
            .is_some_and(|t| (0..count).any(|i| t.cel_id(i) != t.cel_id(t.current())));
        let play = editor.clone();
        let preview = editor.clone();
        row((
            label(translated!("Frames  {count}", "Cuadros  {count}")),
            row((
                label(tr!("Duration (ms)")),
                field(tr!("Frame duration"), &editor.frame_duration),
            )),
            button(tr!("Capture"))
                .disabled(disabled(false))
                .on_click(move || {
                    capture.edit(|d| {
                        let ms = capture
                            .frame_duration
                            .peek()
                            .trim()
                            .parse::<u32>()
                            .map_err(|_| tr!("Enter 20 to 600000 milliseconds"))?;
                        d.capture_frame(ms).map(|_| ())
                    })
                })
                .into_element()
                .tooltip(tr!(
                    "Append this visibility and opacity setting for each layer"
                )),
            button(tr!("Play"))
                .disabled(disabled(count < 2))
                .on_click(move || play.show_frame(0, true)),
            button(tr!("Preview"))
                .disabled(disabled(count == 0))
                .on_click(move || preview.preview(0)),
            duplicate,
            button(tr!("Clear frames"))
                .disabled(disabled(count == 0))
                .on_click(move || {
                    if other_art {
                        clear.tools.set(Some(Mode::RemoveFrames(None)));
                    } else {
                        clear.edit(|d| d.clear_frames());
                    }
                })
                .into_element()
                .tooltip(tr!(
                    "Keep the active artwork and remove the animation. Undo restores all frames."
                )),
            export_gif,
            export_apng,
            button(tr!("Manage"))
                .disabled(disabled(count == 0))
                .on_click(move || manage.set(Some(Mode::FrameSettings))),
            export_pdf,
        ))
    };
    bar.style(toolbar_style)
        .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}

pub(super) fn settings(editor: Rc<Editor>) -> Element {
    let d = editor.drawing.borrow();
    let timeline = d.animation().expect("active timeline");
    let index = timeline.current();
    let count = timeline.frame_count();
    let duration = signal(timeline.duration(index).expect("active frame").to_string());
    let apply = editor.clone();
    let recapture = editor.clone();
    let earlier = editor.clone();
    let later = editor.clone();
    let delete = editor.clone();
    let back = editor.tools.clone();
    row((
        label(translated!(
            "Frame {} / {count}",
            "Cuadro {} / {count}",
            index + 1
        )),
        label("ms"),
        field(tr!("Active duration"), &duration),
        button(tr!("Set time"))
            .disabled(editor.busy.clone())
            .on_click(move || {
                apply.update_timeline(|t, _| {
                    let ms = duration
                        .peek()
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| tr!("Enter milliseconds or 0 for the default"))?;
                    t.set_duration(index, ms)
                })
            })
            .into_element()
            .tooltip(tr!("Use 0 for the timeline's frame rate")),
        button(tr!("Recapture"))
            .disabled(editor.busy.clone())
            .on_click(move || recapture.update_timeline(|t, d| t.capture(index, d)))
            .into_element()
            .tooltip(tr!(
                "Replace this frame’s visibility and opacity from the current layers"
            )),
        button(tr!("Earlier"))
            .disabled({
                let busy = editor.busy.clone();
                Prop::compute(move || index == 0 || busy.get())
            })
            .on_click(move || earlier.update_timeline(|t, _| t.reorder(index, index - 1))),
        button(tr!("Later"))
            .disabled({
                let busy = editor.busy.clone();
                Prop::compute(move || index + 1 == count || busy.get())
            })
            .on_click(move || later.update_timeline(|t, _| t.reorder(index, index + 1))),
        button(tr!("Delete frame"))
            .disabled({
                let busy = editor.busy.clone();
                Prop::compute(move || count < 2 || busy.get())
            })
            .on_click(move || delete.tools.set(Some(Mode::RemoveFrames(Some(index))))),
        button(tr!("Back")).on_click(move || back.set(Some(Mode::Frames(None)))),
    ))
    .style(toolbar_style)
    .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}

pub(super) fn confirm(editor: Rc<Editor>, index: Option<usize>) -> Element {
    let back = editor.tools.clone();
    let (warning, action) = match index {
        Some(i) => (
            translated!(
                "Delete frame {} and any ink used only by it?",
                "¿Eliminar el cuadro {} y la tinta que solo usa este?",
                i + 1
            ),
            tr!("Confirm delete"),
        ),
        None => (
            tr!("Clear animation and keep only the active artwork?").to_owned(),
            tr!("Confirm clear"),
        ),
    };
    row((
        label(warning),
        button(tr!("Cancel")).on_click(move || back.set(Some(Mode::Frames(None)))),
        button(action)
            .disabled(editor.busy.clone())
            .on_click(move || match index {
                Some(i) => editor.update_timeline(|t, _| t.delete(i)),
                None => editor.edit(|d| d.clear_frames()),
            }),
    ))
    .style(toolbar_style)
    .style(|s| s.flex_wrap = taffy::FlexWrap::Wrap)
}
