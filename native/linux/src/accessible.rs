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
