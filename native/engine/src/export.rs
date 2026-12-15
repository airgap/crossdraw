use super::timeline::MISSING;
use super::{Blend, Drawing, Stroke};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::collections::hash_map::{Entry, HashMap};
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
        encode_png(
            self.width,
            self.height,
            png::ColorType::Rgba,
            &self.pixels,
            self.dpi,
        )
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
            self.dpi,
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
                    STANDARD.encode(encode_png(w, h, png::ColorType::Rgba, raster, None)?)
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
        self.write_pdf(&[self.visible_layers()])
    }

    pub(super) fn visible_layers(&self) -> Vec<(usize, &Stroke, f32)> {
        self.strokes
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.hidden)
            .map(|(index, s)| (index, s, s.opacity))
            .collect()
    }

    /// One page per timeline frame, showing the layers of that frame's cel with
    /// the frame's visibility and opacity overrides, as `frame_pixels` renders them.
    pub fn animation_pdf(&self) -> Result<Vec<u8>, String> {
        let t = self.animation().ok_or(MISSING)?;
        let pages = (0..t.frame_count())
            .map(|frame| -> Result<Vec<_>, String> {
                let layers = self.frame_layers(t, frame)?;
                Ok(layers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, stroke)| {
                        let (visible, opacity) = t.layer_state(frame, stroke);
                        visible.then_some((index, stroke, opacity))
                    })
                    .collect())
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.write_pdf(&pages)
    }

    /// Each page lists its visible layers bottom first as (index within the page's
    /// layer list, layer, opacity). Pages may hold layers of other drawings with
    /// this drawing's size and resolution.
    pub(super) fn write_pdf(
        &self,
        pages: &[Vec<(usize, &Stroke, f32)>],
    ) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the stroke before exporting".into());
        }
        let (w, h) = (self.width, self.height);
        // The catalog and page tree reference later objects, so they are filled in last.
        let mut objects = vec![Vec::new(); 2];
        let scale = 72.0 / self.dpi.unwrap_or(72.);
        let (page_width, page_height) = (f64::from(w) * scale, f64::from(h) * scale);
        if page_width.min(page_height) < 0.01 || page_width.max(page_height) > 14400. {
            return Err("PDF page dimensions must be between 0.01 and 14400 points".into());
        }
        // Frames showing the same cel share its forms, so a raster layer is embedded once
        // however many pages show it. Cel copies repeat layer IDs, so the layer's
        // address identifies it.
        let mut forms: HashMap<*const Stroke, usize> = HashMap::new();
        let mut states: HashMap<(u32, &str), usize> = HashMap::new();
        let mut kids = Vec::with_capacity(pages.len());
        for layers in pages {
            let mut page = format!("{scale} 0 0 {scale} 0 0 cm 1 1 1 rg 0 0 {w} {h} re f\n");
            let mut xobjects = String::new();
            let mut gstates = String::new();
            for &(index, stroke, opacity) in layers {
                let form = match forms.entry(stroke as *const Stroke) {
                    Entry::Occupied(e) => *e.get(),
                    Entry::Vacant(e) => *e.insert(self.layer_form(&mut objects, stroke)?),
                };
                let blend = stroke.blend.name();
                let state = *states.entry((opacity.to_bits(), blend)).or_insert_with(|| {
                    // Readers disagree on which alpha applies to a group XObject, so set both.
                    add(
                        &mut objects,
                        format!("<< /Type /ExtGState /ca {opacity} /CA {opacity} /BM /{blend} >>")
                            .into_bytes(),
                    )
                });
                write!(xobjects, " /L{index} {form} 0 R").unwrap();
                write!(gstates, " /G{index} {state} 0 R").unwrap();
                writeln!(page, "q /G{index} gs /L{index} Do Q").unwrap();
            }
            let contents = add(&mut objects, stream("", page.as_bytes()));
            let page = add(
                &mut objects,
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_width} {page_height}] /Group << /S /Transparency /CS /DeviceRGB >> /Resources << /XObject <<{xobjects} >> /ExtGState <<{gstates} >> >> /Contents {contents} 0 R >>"
                )
                .into_bytes(),
            );
            kids.push(format!("{page} 0 R"));
        }
        objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
        objects[1] = format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            kids.len()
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

    /// Adds the layer's transparency group form and returns its object number.
    fn layer_form(&self, objects: &mut Vec<Vec<u8>>, stroke: &Stroke) -> Result<usize, String> {
        let (w, h) = (self.width, self.height);
        let mut content = String::new();
        let mut resources = String::new();
        if stroke.raster.is_some() {
            // Read the layer itself: it may belong to another page's drawing.
            let mut raster = Vec::with_capacity(self.pixels.len());
            stroke.tile(w, [0, 0, w as usize, h as usize], &mut raster);
            let alpha: Vec<u8> = raster.iter().skip(3).step_by(4).copied().collect();
            let rgb: Vec<u8> = raster
                .chunks_exact(4)
                .flat_map(|p| &p[..3])
                .copied()
                .collect();
            let mask = add(
                objects,
                image(
                    w,
                    h,
                    png::ColorType::Grayscale,
                    &alpha,
                    "/ColorSpace /DeviceGray",
                )?,
            );
            let picture = add(
                objects,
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
        Ok(add(
            objects,
            stream(
                &format!("/Type /XObject /Subtype /Form /BBox [0 0 {w} {h}] /Group << /S /Transparency /I true /CS /DeviceRGB >> /Resources << {resources} >>"),
                content.as_bytes(),
            ),
        ))
    }
}

pub(super) fn pixel_dimensions(dpi: Option<f64>) -> Result<Option<png::PixelDimensions>, String> {
    let Some(dpi) = dpi else { return Ok(None) };
    // PNG pHYs stores whole pixels per metre, so round only at the format boundary.
    let ppm = (dpi / 0.0254).round();
    if !(1.0..=f64::from(u32::MAX)).contains(&ppm) {
        return Err("Document resolution cannot be represented in PNG".into());
    }
    Ok(Some(png::PixelDimensions {
        xppu: ppm as u32,
        yppu: ppm as u32,
        unit: png::Unit::Meter,
    }))
}

pub(super) fn encode_png(
    width: u32,
    height: u32,
    color: png::ColorType,
    pixels: &[u8],
    dpi: Option<f64>,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_pixel_dims(pixel_dimensions(dpi)?);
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
    let encoded = encode_png(width, height, color, pixels, None)?;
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
    use crate::timeline::fixtures::animated;
    use crate::{Blend, Drawing, Timeline};
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use serde_json::json;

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

    // Resolves an indirect object through the cross-reference table.
    fn object(pdf: &[u8], number: usize) -> String {
        let marker = pdf.windows(10).rposition(|w| w == b"startxref\n").unwrap();
        let tail = std::str::from_utf8(&pdf[marker + 10..]).unwrap();
        let xref: usize = tail.lines().next().unwrap().parse().unwrap();
        // 20-byte entries follow the free entry for object zero.
        let entries = xref + position(&pdf[xref..], b" f \n").unwrap() + 4;
        let entry = &pdf[entries + (number - 1) * 20..][..10];
        let offset: usize = std::str::from_utf8(entry).unwrap().parse().unwrap();
        let header = format!("{number} 0 obj\n");
        assert!(pdf[offset..].starts_with(header.as_bytes()));
        let body = &pdf[offset + header.len()..];
        let end = position(body, b"\nendobj\n").unwrap();
        String::from_utf8(body[..end].to_vec()).unwrap()
    }

    fn content(pdf: &[u8], number: usize) -> String {
        let body = object(pdf, number);
        let data = body.split_once(">>\nstream\n").unwrap().1;
        data.strip_suffix("\nendstream").unwrap().to_owned()
    }

    fn reference(dict: &str, key: &str) -> usize {
        let after = dict.split(&format!("{key} ")).nth(1).unwrap();
        after.split(' ').next().unwrap().parse().unwrap()
    }

    // Each page's dictionary and content stream, in page tree order.
    fn pages(pdf: &[u8]) -> Vec<(String, String)> {
        let tree = object(pdf, reference(&object(pdf, 1), "/Pages"));
        let kids = tree
            .split_once("/Kids [")
            .unwrap()
            .1
            .split_once(']')
            .unwrap()
            .0;
        let numbers: Vec<usize> = kids
            .split(" 0 R")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(|n| n.parse().unwrap())
            .collect();
        assert!(tree.contains(&format!("/Count {} ", numbers.len())));
        numbers
            .into_iter()
            .map(|n| {
                let page = object(pdf, n);
                let stream = content(pdf, reference(&page, "/Contents"));
                (page, stream)
            })
            .collect()
    }

    #[test]
    fn animation_pdf_pages_apply_frame_overrides() {
        let mut d = drawing();
        let ink = d.layer_id(0).unwrap().to_owned();
        let paint = d.layer_id(1).unwrap().to_owned();
        let timeline: Timeline = serde_json::from_value(json!({
            "frames": [
                {"id": "a", "name": "Both", "duration": 0,
                    "layerVisibility": {ink.as_str(): true, paint.as_str(): true},
                    "layerOpacity": {ink.as_str(): 0.75}},
                {"id": "b", "name": "Ink", "duration": 0,
                    "layerVisibility": {paint.as_str(): false, "deleted": true}},
                {"id": "c", "name": "Blank", "duration": 0,
                    "layerVisibility": {ink.as_str(): false, paint.as_str(): false}}
            ],
            "fps": 12, "loop": true, "currentFrame": 0
        }))
        .unwrap();
        d.set_animation(Some(timeline)).unwrap();
        // Frame overrides win over the live visibility.
        d.toggle_layer(1).unwrap();

        let pdf = d.animation_pdf().unwrap();
        let pages = pages(&pdf);
        assert_eq!(pages.len(), 3);
        let paper = "1 0 0 1 0 0 cm 1 1 1 rg 0 0 2 2 re f\n";
        let state = |page: &str, name: &str| object(&pdf, reference(page, name));

        let (both, stream) = &pages[0];
        assert_eq!(
            *stream,
            format!("{paper}q /G0 gs /L0 Do Q\nq /G1 gs /L1 Do Q\n")
        );
        assert_eq!(
            state(both, " /G0"),
            "<< /Type /ExtGState /ca 0.75 /CA 0.75 /BM /Multiply >>"
        );
        assert_eq!(
            state(both, " /G1"),
            "<< /Type /ExtGState /ca 0.5 /CA 0.5 /BM /Screen >>"
        );

        // Without an override the ink keeps its own opacity.
        let (only_ink, stream) = &pages[1];
        assert_eq!(*stream, format!("{paper}q /G0 gs /L0 Do Q\n"));
        assert_eq!(
            state(only_ink, " /G0"),
            "<< /Type /ExtGState /ca 0.25 /CA 0.25 /BM /Multiply >>"
        );
        assert_eq!(reference(only_ink, " /L0"), reference(both, " /L0"));

        assert_eq!(pages[2].1, paper);
        assert!(pages[2].0.contains("/XObject << >> /ExtGState << >>"));
        // Every page shares one embedded copy of the raster.
        let images = pdf
            .windows(16)
            .filter(|w| *w == b"/Subtype /Image ")
            .count();
        assert_eq!(images, 2);
    }

    #[test]
    fn animation_pdf_reads_inactive_cels_and_shared_overrides() {
        let mut d = animated();
        let first = d.layer_id(0).unwrap().to_owned();
        let mut t = d.animation().unwrap().clone();
        // Frame 2 exposes the copy's cel and hides the line both cels share by ID.
        t.duplicate(1).unwrap();
        t.set_current(0).unwrap();
        let mut web = serde_json::to_value(&t).unwrap();
        web["frames"][2]["layerVisibility"] = json!({ first.as_str(): false });
        d.set_animation(Some(serde_json::from_value(web).unwrap()))
            .unwrap();
        assert_eq!(d.layer_count(), 1);

        let pdf = d.animation_pdf().unwrap();
        let pages = pages(&pdf);
        assert_eq!(pages.len(), 3);
        let paper = "1 0 0 1 0 0 cm 1 1 1 rg 0 0 16 16 re f\n";
        assert_eq!(pages[0].1, format!("{paper}q /G0 gs /L0 Do Q\n"));
        assert_eq!(
            pages[1].1,
            format!("{paper}q /G0 gs /L0 Do Q\nq /G1 gs /L1 Do Q\n")
        );
        assert_eq!(pages[2].1, format!("{paper}q /G1 gs /L1 Do Q\n"));

        let form = |page: usize, name: &str| reference(&pages[page].0, name);
        // Exposures of one cel share its forms. The copy has forms of its own.
        assert_eq!(form(1, " /L1"), form(2, " /L1"));
        assert_ne!(form(0, " /L0"), form(1, " /L0"));
        let board = content(&pdf, form(0, " /L0"));
        assert_eq!(content(&pdf, form(1, " /L0")), board);
        // Lines at y 2 and 12 start at PDF y 14 and 4 on a 16 px page.
        assert!(board.contains(" 14 m\n") && !board.contains(" 4 m\n"));
        let added = content(&pdf, form(1, " /L1"));
        assert!(added.contains(" 4 m\n") && !added.contains(" 14 m\n"));
    }

    #[test]
    fn animation_pdf_of_a_captured_frame_matches_pdf() {
        let mut d = drawing();
        assert_eq!(
            d.animation_pdf().err().as_deref(),
            Some("Select an existing frame")
        );
        d.capture_frame(100).unwrap();
        assert_eq!(d.animation_pdf().unwrap(), d.pdf().unwrap());
        d.begin(1., 1., 1.);
        assert!(d.animation_pdf().is_err());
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
