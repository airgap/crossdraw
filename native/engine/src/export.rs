use super::Drawing;
use std::fmt::Write;

impl Drawing {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the stroke before exporting".into());
        }
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(&self.pixels)
            .map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        Ok(bytes)
    }

    pub fn svg(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the stroke before exporting".into());
        }
        let (w, h) = (self.width, self.height);
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><rect width="{w}" height="{h}" fill="white"/>"#
        );
        for stroke in self.strokes.iter().filter(|stroke| !stroke.hidden) {
            write!(svg, "<path fill=\"#{:06x}\" d=\"", stroke.brush.rgb).unwrap();
            let scale = stroke.brush.diameter * 0.5;
            // Give each stroke a single nonzero-winding outline with round caps at the samples.
            for (i, p) in stroke.points.iter().enumerate() {
                let r = p.width * scale;
                write!(
                    svg,
                    "M{} {}a{r} {r} 0 1 1 {} 0a{r} {r} 0 1 1 {} 0Z",
                    p.x - r,
                    p.y,
                    r * 2.,
                    -r * 2.
                )
                .unwrap();
                if i == 0 {
                    continue;
                }
                let a = stroke.points[i - 1];
                let radius = a.width * scale;
                let len = p.distance(a);
                let (nx, ny) = (
                    (f64::from(a.y - p.y) / len) as f32,
                    (f64::from(p.x - a.x) / len) as f32,
                );
                write!(
                    svg,
                    "M{} {}L{} {} {} {} {} {}Z",
                    a.x + nx * radius,
                    a.y + ny * radius,
                    a.x - nx * radius,
                    a.y - ny * radius,
                    p.x - nx * r,
                    p.y - ny * r,
                    p.x + nx * r,
                    p.y + ny * r
                )
                .unwrap();
            }
            svg.push_str("\"/>");
        }
        svg.push_str("</svg>");
        Ok(svg.into_bytes())
    }
}
