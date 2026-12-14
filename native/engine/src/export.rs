use super::{Blend, Drawing, Stroke};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::fmt::Write;

impl Blend {
    // PDF blend mode names lowercase to the matching CSS mix-blend-mode keywords.
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Darken => "Darken",
            Self::Lighten => "Lighten",
        }
    }
}

impl Drawing {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the stroke before exporting".into());
        }
        encode_png(self.width, self.height, png::ColorType::Rgba, &self.pixels)
    }

    pub fn transparent_png(&self) -> Result<Vec<u8>, String> {
        if self.has_pending() {
            return Err("Finish painting before export".into());
        }
        encode_png(
            self.width,
            self.height,
            png::ColorType::Rgba,
            &self.transparent_pixels(),
        )
    }

    pub fn svg(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the stroke before exporting".into());
        }
        let (w, h) = (self.width, self.height);
        let mut svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><rect width="{w}" height="{h}" fill="white"/>"#
        );
        for (index, stroke) in self
            .strokes
            .iter()
            .enumerate()
            .filter(|(_, stroke)| !stroke.hidden)
        {
            write!(
                svg,
                r#"<g opacity="{}" style="mix-blend-mode:{}">"#,
                stroke.opacity,
                stroke.blend.name().to_ascii_lowercase()
            )
            .unwrap();
            if stroke.raster.is_some() {
                let raster = &self.layer_pixels(index);
                write!(
                    svg,
                    r#"<image width="{w}" height="{h}" href="data:image/png;base64,{}"/>"#,
                    STANDARD.encode(encode_png(w, h, png::ColorType::Rgba, raster)?)
                )
                .unwrap();
                svg.push_str("</g>");
                continue;
            }
            write!(
                svg,
                "<path fill=\"#{:06x}\" d=\"",
                stroke.adjusted(stroke.brush.rgb)
            )
            .unwrap();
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
            svg.push_str("\"/></g>");
        }
        svg.push_str("</svg>");
        Ok(svg.into_bytes())
    }

    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the stroke before exporting".into());
        }
        let (w, h) = (self.width, self.height);
        // The catalog, page tree and page reference later objects, so they are filled in last.
        let mut objects = vec![Vec::new(); 3];
        let scale = 72.0 / self.dpi.unwrap_or(72.);
        let (page_width, page_height) = (f64::from(w) * scale, f64::from(h) * scale);
        if page_width.min(page_height) < 0.01 || page_width.max(page_height) > 14400. {
            return Err("PDF page dimensions must be between 0.01 and 14400 points".into());
        }
        let mut page = format!("{scale} 0 0 {scale} 0 0 cm 1 1 1 rg 0 0 {w} {h} re f\n");
        let mut forms = String::new();
        let mut states = String::new();
        for (index, stroke) in self.strokes.iter().enumerate().filter(|(_, s)| !s.hidden) {
            let mut content = String::new();
            let mut resources = String::new();
            if stroke.raster.is_some() {
                let raster = &self.layer_pixels(index);
                let alpha: Vec<u8> = raster.iter().skip(3).step_by(4).copied().collect();
                let rgb: Vec<u8> = raster
                    .chunks_exact(4)
                    .flat_map(|p| &p[..3])
                    .copied()
                    .collect();
                let mask = add(
                    &mut objects,
                    image(
                        w,
                        h,
                        png::ColorType::Grayscale,
                        &alpha,
                        "/ColorSpace /DeviceGray",
                    )?,
                );
                let picture = add(
                    &mut objects,
                    image(
                        w,
                        h,
                        png::ColorType::Rgb,
                        &rgb,
                        &format!("/ColorSpace /DeviceRGB /SMask {mask} 0 R"),
                    )?,
                );
                resources = format!("/XObject << /Im {picture} 0 R >>");
                writeln!(content, "q {w} 0 0 {h} 0 0 cm /Im Do Q").unwrap();
            }
            // A fill operator without a path is a content stream error.
            if !stroke.points.is_empty() {
                let [_, red, green, blue] = stroke.adjusted(stroke.brush.rgb).to_be_bytes();
                writeln!(
                    content,
                    "{} {} {} rg",
                    f32::from(red) / 255.,
                    f32::from(green) / 255.,
                    f32::from(blue) / 255.
                )
                .unwrap();
                outline(stroke, h, &mut content);
                content.push_str("f\n");
            }
            let form = add(
                &mut objects,
                stream(
                    &format!("/Type /XObject /Subtype /Form /BBox [0 0 {w} {h}] /Group << /S /Transparency /I true /CS /DeviceRGB >> /Resources << {resources} >>"),
                    content.as_bytes(),
                ),
            );
            // Readers disagree on which alpha applies to a group XObject, so set both.
            let state = add(
                &mut objects,
                format!(
                    "<< /Type /ExtGState /ca {0} /CA {0} /BM /{1} >>",
                    stroke.opacity,
                    stroke.blend.name()
                )
                .into_bytes(),
            );
            write!(forms, " /L{index} {form} 0 R").unwrap();
            write!(states, " /G{index} {state} 0 R").unwrap();
            writeln!(page, "q /G{index} gs /L{index} Do Q").unwrap();
        }
        let contents = add(&mut objects, stream("", page.as_bytes()));
        objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
        objects[1] = b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec();
        objects[2] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_width} {page_height}] /Group << /S /Transparency /CS /DeviceRGB >> /Resources << /XObject <<{forms} >> /ExtGState <<{states} >> >> /Contents {contents} 0 R >>"
        )
        .into_bytes();

        let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::with_capacity(objects.len());
        for (number, body) in (1..).zip(&objects) {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
            pdf.extend_from_slice(body);
            pdf.extend_from_slice(b"\nendobj\n");
        }
        let xref = pdf.len();
        let size = objects.len() + 1;
        let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for offset in offsets {
            writeln!(table, "{offset:010} 00000 n ").unwrap();
        }
        write!(
            table,
            "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .unwrap();
        pdf.extend_from_slice(table.as_bytes());
        Ok(pdf)
    }
}

pub(super) fn encode_png(
    width: u32,
    height: u32,
    color: png::ColorType,
    pixels: &[u8],
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(pixels).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn add(objects: &mut Vec<Vec<u8>>, body: Vec<u8>) -> usize {
    objects.push(body);
    objects.len()
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(b"\nendstream");
    body
}

// PNG IDAT chunks form one zlib stream whose per-row filters are PDF's PNG predictors,
// which keeps images lossless without another compressor.
fn image(
    width: u32,
    height: u32,
    color: png::ColorType,
    pixels: &[u8],
    dict: &str,
) -> Result<Vec<u8>, String> {
    let colors = pixels.len() / (width as usize * height as usize);
    let encoded = encode_png(width, height, color, pixels)?;
    let mut data = Vec::new();
    let mut chunks = &encoded[8..];
    while !chunks.is_empty() {
        let len = u32::from_be_bytes(chunks[..4].try_into().unwrap()) as usize;
        if chunks[4..8] == *b"IDAT" {
            data.extend_from_slice(&chunks[8..8 + len]);
        }
        chunks = &chunks[12 + len..];
    }
    Ok(stream(
        &format!("/Type /XObject /Subtype /Image /Width {width} /Height {height} {dict} /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors {colors} /BitsPerComponent 8 /Columns {width} >>"),
        &data,
    ))
}

// Same geometry as the SVG outline. PDF user space has its origin at the bottom left.
fn outline(stroke: &Stroke, height: u32, path: &mut String) {
    let flip = |y: f32| height as f32 - y;
    let scale = stroke.brush.diameter * 0.5;
    for (i, p) in stroke.points.iter().enumerate() {
        let (x, y) = (p.x, p.y);
        let r = p.width * scale;
        // Cubic quarter arcs, wound the same way as the segment quads for nonzero fill.
        let k = r * 0.552_284_8;
        writeln!(path, "{} {} m", x - r, flip(y)).unwrap();
        for [(ax, ay), (bx, by), (cx, cy)] in [
            [(x - r, y - k), (x - k, y - r), (x, y - r)],
            [(x + k, y - r), (x + r, y - k), (x + r, y)],
            [(x + r, y + k), (x + k, y + r), (x, y + r)],
            [(x - k, y + r), (x - r, y + k), (x - r, y)],
        ] {
            writeln!(
                path,
                "{ax} {} {bx} {} {cx} {} c",
                flip(ay),
                flip(by),
                flip(cy)
            )
            .unwrap();
        }
        path.push_str("h\n");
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
        writeln!(
            path,
            "{} {} m {} {} l {} {} l {} {} l h",
            a.x + nx * radius,
            flip(a.y + ny * radius),
            a.x - nx * radius,
            flip(a.y - ny * radius),
            x - nx * r,
            flip(y - ny * r),
            x + nx * r,
            flip(y + ny * r)
        )
        .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use crate::{Blend, Drawing};
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    // Opaque, translucent, fully transparent and mostly opaque texels.
    const RASTER: [u8; 16] = [
        255, 0, 0, 255, 0, 128, 255, 64, 10, 20, 30, 0, 250, 250, 0, 200,
    ];

    fn drawing() -> Drawing {
        let mut drawing = Drawing::new(2, 2).unwrap();
        drawing.begin(0.5, 0.5, 1.);
        drawing.push(1.5, 1.5, 0.5);
        assert!(drawing.end());
        drawing.set_layer_style(0, 0.25, Blend::Multiply).unwrap();
        let raster = drawing
            .add_raster("Raster".into(), RASTER.to_vec())
            .unwrap();
        drawing.set_layer_style(raster, 0.5, Blend::Screen).unwrap();
        assert!(drawing.matches_project(&Drawing::decode(&drawing.encode().unwrap()).unwrap()));
        drawing
    }

    fn position(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    fn streams(pdf: &[u8]) -> Vec<(String, &[u8])> {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(start) = position(&pdf[at..], b">>\nstream\n") {
            let start = at + start;
            let header = pdf[..start]
                .windows(4)
                .rposition(|w| w == b"obj\n")
                .unwrap()
                + 4;
            let dict = std::str::from_utf8(&pdf[header..start]).unwrap().to_owned();
            let length: usize = dict
                .split("/Length ")
                .nth(1)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let data = start + 10;
            found.push((dict, &pdf[data..data + length]));
            at = data + length;
        }
        found
    }

    fn decode(file: Vec<u8>, len: usize) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; len];
        reader.next_frame(&mut pixels).unwrap();
        pixels
    }

    // Wraps a 2x2 PDF image stream back into a PNG so an independent decoder checks it.
    fn unpack(color_type: u8, channels: usize, idat: &[u8]) -> Vec<u8> {
        let mut header = 2u32.to_be_bytes().to_vec();
        header.extend(2u32.to_be_bytes());
        header.extend([8, color_type, 0, 0, 0]);
        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        let empty: &[u8] = &[];
        for (kind, data) in [(b"IHDR", &header[..]), (b"IDAT", idat), (b"IEND", empty)] {
            let mut chunk = kind.to_vec();
            chunk.extend_from_slice(data);
            file.extend((data.len() as u32).to_be_bytes());
            file.extend_from_slice(&chunk);
            file.extend(crc32fast::hash(&chunk).to_be_bytes());
        }
        decode(file, 4 * channels)
    }

    #[test]
    fn pdf_cross_references_every_object() {
        let pdf = drawing().pdf().unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        let marker = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap();
        let tail = std::str::from_utf8(&pdf[marker + 10..]).unwrap();
        let start: usize = tail.lines().next().unwrap().parse().unwrap();
        let trailer = position(&pdf[start..], b"trailer\n").unwrap();
        let table = std::str::from_utf8(&pdf[start..start + trailer]).unwrap();
        let mut lines = table.lines();
        assert_eq!(lines.next(), Some("xref"));
        let size: usize = lines
            .next()
            .unwrap()
            .strip_prefix("0 ")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(lines.next(), Some("0000000000 65535 f "));
        for number in 1..size {
            let entry = lines.next().unwrap();
            assert_eq!(entry.len(), 19);
            let offset: usize = entry[..10].parse().unwrap();
            assert!(pdf[offset..].starts_with(format!("{number} 0 obj\n").as_bytes()));
        }
        assert_eq!(lines.next(), None);
        assert!(position(
            &pdf[start..],
            format!("/Size {size} /Root 1 0 R").as_bytes()
        )
        .is_some());
    }

    #[test]
    fn pdf_keeps_raster_alpha_lossless() {
        let pdf = drawing().pdf().unwrap();
        let streams = streams(&pdf);
        let (_, rgb) = streams
            .iter()
            .find(|(dict, _)| dict.contains("/ColorSpace /DeviceRGB /SMask "))
            .unwrap();
        let (_, alpha) = streams
            .iter()
            .find(|(dict, _)| dict.contains("/ColorSpace /DeviceGray"))
            .unwrap();
        let expected_rgb: Vec<u8> = RASTER
            .chunks_exact(4)
            .flat_map(|p| &p[..3])
            .copied()
            .collect();
        assert_eq!(unpack(2, 3, rgb), expected_rgb);
        assert_eq!(unpack(0, 1, alpha), [255, 64, 0, 200]);
    }

    #[test]
    fn pdf_groups_layers_with_opacity_and_blend() {
        let mut drawing = drawing();
        let pdf = drawing.pdf().unwrap();
        let has = |pdf: &[u8], text: &str| position(pdf, text.as_bytes()).is_some();
        assert!(has(&pdf, "/ca 0.25 /CA 0.25 /BM /Multiply"));
        assert!(has(&pdf, "/ca 0.5 /CA 0.5 /BM /Screen"));
        assert!(has(&pdf, "q /G0 gs /L0 Do Q\nq /G1 gs /L1 Do Q\n"));
        let streams = streams(&pdf);
        let forms: Vec<_> = streams
            .iter()
            .filter(|(dict, _)| dict.contains("/Group << /S /Transparency /I true"))
            .collect();
        assert_eq!(forms.len(), 2);
        let ink = std::str::from_utf8(forms[0].1).unwrap();
        assert!(ink.starts_with("0.105882354 0.15294118 0.23921569 rg\n"));
        assert!(ink.ends_with(" l h\nf\n"));
        let raster = std::str::from_utf8(forms[1].1).unwrap();
        assert_eq!(raster, "q 2 0 0 2 0 0 cm /Im Do Q\n");

        drawing.strokes[1].hidden = true;
        let pdf = drawing.pdf().unwrap();
        assert!(!has(&pdf, "/L1"));
        assert!(!has(&pdf, "/Subtype /Image"));
    }

    #[test]
    fn svg_embeds_raster_and_composites_every_layer() {
        let mut drawing = drawing();
        let svg = String::from_utf8(drawing.svg().unwrap()).unwrap();
        assert!(svg.contains(
            r##"<g opacity="0.25" style="mix-blend-mode:multiply"><path fill="#1b273d" d="M"##
        ));
        assert!(svg.contains(
            r#"<g opacity="0.5" style="mix-blend-mode:screen"><image width="2" height="2" href="data:image/png;base64,"#
        ));
        let encoded = svg
            .split("base64,")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert_eq!(decode(STANDARD.decode(encoded).unwrap(), 16), RASTER);

        drawing.strokes[1].hidden = true;
        let svg = String::from_utf8(drawing.svg().unwrap()).unwrap();
        assert!(!svg.contains("<image"));
        assert_eq!(svg.matches("<g ").count(), 1);
    }

    #[test]
    fn exports_wait_for_the_active_gesture() {
        let mut drawing = drawing();
        drawing.begin(1., 1., 1.);
        assert!(drawing.pdf().is_err());
        assert!(drawing.svg().is_err());
    }

    #[test]
    fn layer_pixels_are_straight_and_ignore_opacity() {
        let mut drawing = Drawing::new(16, 16).unwrap();
        drawing.set_brush(0x336699, 4.).unwrap();
        drawing.begin(8., 8., 1.);
        assert!(drawing.end());
        drawing.strokes[0].opacity = 0.5;
        drawing.strokes[0].blend = Blend::Darken;
        let center = 4 * (8 * 16 + 8);
        let ink = drawing.layer_pixels(0);
        assert_eq!(ink[center..center + 4], [0x33, 0x66, 0x99, 255]);
        assert_eq!(ink[..4], [0, 0, 0, 0]);

        let mut raster = vec![0; 16 * 16 * 4];
        raster[..4].copy_from_slice(&[200, 100, 50, 128]);
        raster[center..center + 4].copy_from_slice(&[1, 2, 3, 255]);
        let index = drawing.add_raster("Paint".into(), raster).unwrap();
        drawing.set_layer_style(index, 0.5, Blend::Darken).unwrap();
        drawing.move_layer(index, 0).unwrap();
        let paint = drawing.layer_pixels(0);
        assert_eq!(paint[..4], [200, 100, 50, 128]);
        assert_eq!(paint[center..center + 4], [1, 2, 3, 255]);
        assert_eq!(drawing.layer_pixels(1), ink);
    }
}
