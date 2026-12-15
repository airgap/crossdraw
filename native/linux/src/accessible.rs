use super::*;
use gravitas_ui::{skin::SkinTokens, widget::MeasureCx, widgets::Label};

pub(super) struct Spoken(pub Label);

impl Widget for Spoken {
    fn style(&self, skin: &SkinTokens) -> taffy::Style {
        self.0.style(skin)
    }

    fn measure(
        &mut self,
        cx: &mut MeasureCx<'_>,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        self.0.measure(cx, known, available)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_>) {
        self.0.paint(cx);
    }

    fn role(&self) -> accesskit::Role {
        self.0.role()
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.0.access(node);
        // The pinned toolkit sets label, but AccessKit reads a Label's AT-SPI name from value.
        node.set_value(node.label().expect("Gravitas label text").to_owned());
    }
}

pub(super) struct SpokenField(pub gravitas_ui::widgets::TextField);

impl Widget for SpokenField {
    fn style(&self, skin: &SkinTokens) -> taffy::Style {
        self.0.style(skin)
    }

    fn measure(
        &mut self,
        cx: &mut MeasureCx<'_>,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> Size {
        self.0.measure(cx, known, available)
    }

    fn paint(&mut self, cx: &mut PaintCx<'_>) {
        self.0.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx<'_>, event: &Event) {
        if let Event::Access {
            action: accesskit::Action::SetValue,
            data: Some(accesskit::ActionData::Value(value)),
        } = event
        {
            // Route replacement through the field so its private selection and
            // preedit state follow the new text. These events stay in the widget.
            self.0.event(
                cx,
                &Event::Key(KeyEvent {
                    key: Key::Char('a'),
                    pressed: true,
                    repeat: false,
                    modifiers: gravitas_ui::event::Modifiers {
                        ctrl: true,
                        ..Default::default()
                    },
                    text: None,
                }),
            );
            let text = value.chars().filter(|c| !c.is_control()).collect();
            self.0
                .event(cx, &Event::Ime(gravitas_ui::event::ImeEvent::Commit(text)));
        } else {
            self.0.event(cx, event);
        }
    }

    fn focusable(&self) -> bool {
        self.0.focusable()
    }

    fn report_ime(&mut self, cx: &mut EventCx<'_>) {
        self.0.report_ime(cx);
    }

    fn role(&self) -> accesskit::Role {
        self.0.role()
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.0.access(node);
        node.add_action(accesskit::Action::SetValue);
    }

    fn access_parts(&self, owner: &mut accesskit::Node, parts: &mut gravitas_ui::AccessParts) {
        use unicode_segmentation::UnicodeSegmentation;

        // AT-SPI exposes Text only when the input owns a run, even when empty.
        // Gravitas keeps the selection private, so only expose the committed text.
        // Gravitas revalidates a part action with a fresh owner, before access().
        if owner.value().is_none() {
            self.0.access(owner);
        }
        let text = owner.value().expect("Gravitas text field value");
        let mut lengths = Vec::new();
        for mut cluster in text.graphemes(true) {
            // A run stores byte lengths in u8. Keep long combining sequences intact
            // in the value and split their lengths only at UTF-8 boundaries.
            while !cluster.is_empty() {
                let len = cluster.floor_char_boundary(usize::from(u8::MAX));
                lengths.push(len as u8);
                cluster = &cluster[len..];
            }
        }
        let mut run = accesskit::Node::new(accesskit::Role::TextRun);
        run.set_value(text);
        run.set_character_lengths(lengths);
        parts.push(0, run);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gravitas_ui::{event::Modifiers, testing::Harness};

    fn check_text(h: &mut Harness, value: &str, lengths: &[u8]) {
        h.frame();
        let tree = h.access_tree();
        let (_, field) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == accesskit::Role::TextInput)
            .unwrap();
        assert_eq!(field.label(), Some("Ink"));
        assert_eq!(field.value(), Some(value));
        assert_eq!(field.children().len(), 1);
        let (_, run) = tree
            .nodes
            .iter()
            .find(|(id, _)| *id == field.children()[0])
            .unwrap();
        assert_eq!(run.role(), accesskit::Role::TextRun);
        assert_eq!(run.value(), Some(value));
        assert_eq!(run.character_lengths(), lengths);
    }

    #[test]
    fn accessible_replacement_updates_the_real_field_and_resumes_at_the_end() {
        let text = signal("Ink".to_owned());
        let bound = text.clone();
        let mut h = Harness::new(Size { w: 400., h: 100. }, 1., move || {
            SpokenField(text_field(bound).label("Ink")).into_element()
        });
        h.frame();
        let update = h.access_tree();
        let (id, field) = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == accesskit::Role::TextInput)
            .unwrap();
        assert!(field.supports_action(accesskit::Action::SetValue));
        h.access_action(accesskit::ActionRequest {
            action: accesskit::Action::Focus,
            target_tree: accesskit::TreeId::ROOT,
            target_node: field.children()[0],
            data: None,
        });
        h.frame();
        assert_eq!(h.focused_name().as_deref(), Some("Ink"));
        let replace = |s: &str| accesskit::ActionRequest {
            action: accesskit::Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node: *id,
            data: Some(accesskit::ActionData::Value(s.into())),
        };
        h.key(Key::Named(NamedKey::Left), Modifiers::default());
        h.access_action(replace("Azul\n🌊"));
        check_text(&mut h, "Azul🌊", &[1, 1, 1, 1, 4]);
        assert_eq!(text.peek(), "Azul🌊");
        h.type_text("!");
        check_text(&mut h, "Azul🌊!", &[1, 1, 1, 1, 4, 1]);
        h.access_action(replace(""));
        check_text(&mut h, "", &[]);
        assert_eq!(text.peek(), "");
        assert_eq!(h.focused_name().as_deref(), Some("Ink"));
    }

    #[test]
    fn field_text_tracks_grapheme_edits_without_stealing_focus() {
        let mut h = Harness::new(Size { w: 400., h: 100. }, 2., || {
            SpokenField(text_field(signal(String::new())).label("Ink")).into_element()
        });
        check_text(&mut h, "", &[]);
        h.key(Key::Named(NamedKey::Tab), Modifiers::default());
        h.type_text("A\u{301}🌊");
        check_text(&mut h, "A\u{301}🌊", &[3, 4]);
        h.key(Key::Named(NamedKey::Backspace), Modifiers::default());
        check_text(&mut h, "A\u{301}", &[3]);
        h.type_text(&"\u{301}".repeat(127));
        check_text(&mut h, &format!("A{}", "\u{301}".repeat(128)), &[255, 2]);
        h.key(Key::Named(NamedKey::Backspace), Modifiers::default());
        check_text(&mut h, "", &[]);
        assert_eq!(h.focused_name().as_deref(), Some("Ink"));
    }
}
