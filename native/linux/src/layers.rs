use super::{Drawing, Editor};
use gravitas_ui::{
    element::{Element, IntoElement, Prop},
    event::{Event, Key, KeyEvent, NamedKey},
    geometry::{Color, Point, Rect},
    paint::PaintCx,
    reactive::{Signal, signal},
    widget::{EventCx, Widget},
    widgets::{button, canvas, column, dynamic, label, list, row, scroll_view},
};
use std::rc::Rc;

pub(super) struct Layers {
    pub(super) open: Signal<bool>,
    // The list starts at the top, while the engine paints bottom to top.
    selected: Signal<Option<usize>>,
    pub(super) changed: Signal<u64>,
    offset: Signal<f32>,
}

impl Layers {
    pub(super) fn new(drawing: &Drawing) -> Self {
        Self {
            open: signal(false),
            selected: signal((drawing.layer_count() != 0).then_some(0)),
            changed: signal(0),
            offset: signal(0.),
        }
    }

    pub(super) fn index(&self, d: &Drawing) -> Option<usize> {
        d.layer_count().checked_sub(self.selected.get()? + 1)
    }

    pub(super) fn select_paint(&self, drawing: &Drawing) -> bool {
        if self
            .index(drawing)
            .is_some_and(|i| drawing.is_raster(i) && drawing.layer_visible(i) == Some(true))
        {
            return true;
        }
        let row = (0..drawing.layer_count())
            .rev()
            .position(|i| drawing.is_raster(i) && drawing.layer_visible(i) == Some(true));
        if row.is_some() {
            self.selected.set(row);
        }
        row.is_some()
    }

    pub(super) fn selected_id(&self, drawing: &Drawing) -> Option<String> {
        drawing.layer_id(self.index(drawing)?).map(str::to_owned)
    }

    pub(super) fn sync(&self, drawing: &Drawing, keep: Option<String>) {
        let count = drawing.layer_count();
        let next = if count == 0 {
            None
        } else if let Some(id) = keep {
            let row = (0..count)
                .rev()
                .position(|i| drawing.layer_id(i) == Some(&id));
            row.or_else(|| self.selected.peek().map(|r| r.min(count - 1)))
        } else {
            self.offset.set(0.);
            Some(0)
        };
        self.selected.set(next);
        // Rebuild the list only after edits. Pointer samples invalidate the canvas much more often.
        self.changed.update(|n| n + 1);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Visibility,
    Up,
    Down,
    Delete,
}

impl Editor {
    pub(super) fn toggle_layers(&self) {
        if self.busy.peek() || self.owner.get().is_some() {
            return;
        }
        self.layers.open.update(|open| !open);
        self.remember_view();
        if !self.layers.open.peek() {
            self.focus_paper.set(true);
        }
    }

    fn can_edit(&self, action: Action) -> bool {
        self.revision.get();
        let d = self.drawing.borrow();
        let Some(i) = self.layers.index(&d) else {
            return false;
        };
        !self.busy.get()
            && self.owner.get().is_none()
            && match action {
                Action::Up => i + 1 < d.layer_count(),
                Action::Down => i > 0,
                _ => true,
            }
    }

    fn edit_layer(&self, action: Action) {
        if !self.can_edit(action) {
            return;
        }
        let mut d = self.drawing.borrow_mut();
        let i = self.layers.index(&d).expect("selected layer");
        let selected = self.layers.selected_id(&d);
        let result = match action {
            Action::Visibility => d.toggle_layer(i),
            Action::Up => d.move_layer(i, i + 1),
            Action::Down => d.move_layer(i, i - 1),
            Action::Delete => d.delete_layer(i),
        };
        drop(d);
        match result {
            Ok(()) => {
                self.checkpoint(selected);
                self.refresh();
            }
            Err(e) => self.message.set(e),
        }
    }

    fn layer_key(&self, key: &KeyEvent) -> bool {
        let m = key.modifiers;
        if !key.pressed || m.alt || m.logo || m.shift || self.busy.peek() {
            return false;
        }
        match (key.key, m.ctrl) {
            (Key::Named(NamedKey::Space | NamedKey::Enter), false) if !key.repeat => {
                self.edit_layer(Action::Visibility)
            }
            (Key::Named(NamedKey::Delete), false) if !key.repeat => self.edit_layer(Action::Delete),
            (Key::Named(NamedKey::Up), true) => self.edit_layer(Action::Up),
            (Key::Named(NamedKey::Down), true) => self.edit_layer(Action::Down),
            (Key::Named(k @ (NamedKey::Home | NamedKey::End)), false) => {
                let last = self.drawing.borrow().layer_count().checked_sub(1);
                self.layers
                    .selected
                    .set(last.map(|i| if k == NamedKey::Home { 0 } else { i }));
                // Let the list scroll even if the selection was already at this end.
                return false;
            }
            _ => return false,
        }
        true
    }
}

struct LayerRow {
    hovered: Signal<bool>,
}

impl Widget for LayerRow {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::GenericContainer
    }
    fn event(&mut self, _: &mut EventCx<'_>, event: &Event) {
        match event {
            Event::PointerEnter => self.hovered.set(true),
            Event::PointerLeave => self.hovered.set(false),
            _ => {}
        }
    }

    fn paint(&mut self, cx: &mut PaintCx<'_>) {
        if self.hovered.get() {
            let skin = cx.skin();
            let size = cx.size();
            let mut fill = skin.colors.foreground;
            fill.set_alpha(0.09);
            cx.fill_rounded_rect(
                Rect {
                    w: size.w,
                    h: size.h,
                    ..Rect::default()
                },
                skin.shape.radius_small,
                fill,
            );
        }
    }
}

fn layer_row(position: usize, name: &str, visible: bool, rgb: Option<u32>) -> Element {
    let title = match rgb {
        Some(rgb) => translated!("Stroke #{rgb:06x}", "Trazo #{rgb:06x}"),
        None => tr!("Paint layer").into(),
    };
    let swatch = canvas(&title, move |cx| {
        if let Some(rgb) = rgb {
            let [_, r, g, b] = rgb.to_be_bytes();
            let center = Point { x: 10., y: 10. };
            cx.fill_circle(center, 9., cx.skin().colors.foreground);
            cx.fill_circle(center, 8., Color::from_rgba8(r, g, b, 255));
        } else {
            for row in 0..4 {
                for col in 0..4 {
                    let tile = Rect {
                        x: 2. + col as f32 * 4.,
                        y: 2. + row as f32 * 4.,
                        w: 4.,
                        h: 4.,
                    };
                    let level = if (row + col) % 2 == 0 { 216 } else { 124 };
                    cx.fill_rect(tile, Color::from_rgba8(level, level, level, 255));
                }
            }
        }
    })
    .style(|s| {
        s.size = taffy::Size::length(20.);
        s.flex_shrink = 0.;
    });
    Element::new(LayerRow {
        hovered: signal(false),
    })
    .children((
        swatch,
        label(format!("{position}  {name}"))
            .single_line(true)
            .into_element()
            .style(|s| s.flex_grow = 1.),
        label(if visible { "Visible" } else { tr!("Hidden") }).small(),
    ))
    .style(|s| {
        s.padding = taffy::Rect::length(6.);
        s.gap = taffy::Size::length(6.);
        s.align_items = taffy::AlignItems::CENTER;
    })
}

pub(super) fn panel(editor: Rc<Editor>) -> Element {
    dynamic(move || {
        if !editor.layers.open.get() {
            return vec![];
        }
        let state = editor.clone();
        let items = Prop::compute(move || {
            state.layers.changed.get();
            let d = state.drawing.borrow();
            (0..d.layer_count())
                .rev()
                .map(|i| {
                    let name = d.layer_name(i).expect("layer name");
                    let visible = d.layer_visible(i).expect("layer visibility");
                    (
                        i + 1,
                        name.chars().take(160).collect::<String>(),
                        visible,
                        d.layer_rgb(i).filter(|_| !d.is_raster(i)),
                    )
                })
                .collect::<Vec<_>>()
        });
        let keys = editor.clone();
        const ROW_HEIGHT: f32 = 34.;
        let stack = list(
            tr!("Ink layers"),
            items,
            ROW_HEIGHT,
            |(position, name, visible, rgb), _| layer_row(*position, name, *visible, *rgb),
        )
        .selected(editor.layers.selected.clone())
        .offset(editor.layers.offset.clone())
        .on_key(move |key, _| keys.layer_key(key))
        .into_element()
        .focus_when(true)
        .style(|s| {
            s.flex_grow = 1.;
            // Wrapped toolbars must leave at least one selectable layer visible.
            s.min_size.height = taffy::LengthPercentageAuto::length(ROW_HEIGHT);
        });
        let control = |action, text: Prop<String>, hint| {
            let inspect = editor.clone();
            let target = editor.clone();
            button(text)
                .disabled(Prop::compute(move || !inspect.can_edit(action)))
                .on_click(move || target.edit_layer(action))
                .into_element()
                .tooltip(hint)
                .style(|s| s.size.width = taffy::Dimension::length(106.))
        };
        let visibility = editor.clone();
        let visibility = Prop::compute(move || {
            visibility.layers.changed.get();
            let d = visibility.drawing.borrow();
            if visibility.layers.index(&d).and_then(|i| d.layer_visible(i)) == Some(false) {
                tr!("Show").to_owned()
            } else {
                tr!("Hide").to_owned()
            }
        });
        let title = editor.clone();
        let title = label(Prop::compute(move || {
            title.layers.changed.get();
            let d = title.drawing.borrow();
            match title.layers.index(&d) {
                Some(i) => translated!(
                    "Layers   {} of {}",
                    "Capas   {} de {}",
                    i + 1,
                    d.layer_count()
                ),
                None => tr!("No layers yet").to_owned(),
            }
        }))
        .live(accesskit::Live::Polite);
        let style = editor.clone();
        let inspect = editor.clone();
        let panel = column((
            row((
                title
                    .single_line(true)
                    .into_element()
                    .style(|s| s.flex_grow = 1.),
                button(tr!("Style"))
                    .disabled(Prop::compute(move || !inspect.can_edit(Action::Visibility)))
                    .on_click(move || style.tools.set(Some(super::transform::Mode::Style))),
            )),
            stack,
            row((
                control(
                    Action::Up,
                    tr!("Move up").into(),
                    tr!("Move layer up (Ctrl+Up)"),
                ),
                control(
                    Action::Down,
                    tr!("Move down").into(),
                    tr!("Move layer down (Ctrl+Down)"),
                ),
            ))
            .style(|s| s.gap = taffy::Size::length(8.)),
            row((
                control(
                    Action::Visibility,
                    visibility,
                    tr!("Toggle visibility (Space)"),
                ),
                control(
                    Action::Delete,
                    tr!("Delete").into(),
                    tr!("Delete selected layer (Delete)"),
                ),
            ))
            .style(|s| s.gap = taffy::Size::length(8.)),
        ))
        .style(|s| {
            s.flex_grow = 1.;
            s.padding = taffy::Rect::length(1.);
            s.padding.left = taffy::LengthPercentage::length(8.);
            s.padding.right = taffy::LengthPercentage::length(8.);
            s.gap = taffy::Size::length(2.);
        });
        vec![
            scroll_view(tr!("Layer controls"), panel)
                .into_element()
                .style(|s| {
                    s.flex_grow = 1.;
                    s.size.width = taffy::Dimension::length(236.);
                }),
        ]
    })
    .style(|s| s.flex_shrink = 0.)
}

#[cfg(test)]
mod tests;
