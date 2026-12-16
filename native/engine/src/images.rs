use super::Drawing;
use image::{ColorType, ImageFormat};
use std::io::Cursor;

impl Drawing {
    pub fn jpeg(&self) -> Result<Vec<u8>, String> {
        self.image(ImageFormat::Jpeg)
    }
    pub fn gif(&self) -> Result<Vec<u8>, String> {
        self.image(ImageFormat::Gif)
    }
    pub fn webp(&self) -> Result<Vec<u8>, String> {
        self.image(ImageFormat::WebP)
    }
    pub fn tiff(&self) -> Result<Vec<u8>, String> {
        self.image(ImageFormat::Tiff)
    }

    fn image(&self, format: ImageFormat) -> Result<Vec<u8>, String> {
        if self.has_pending() {
            return Err("Finish painting before export".into());
        }
        // A GIF palette cannot retain soft alpha. Use the preview paper for antialiased edges.
        let (data, color) = if matches!(format, ImageFormat::Jpeg | ImageFormat::Gif) {
            (
                self.pixels
                    .chunks_exact(4)
                    .flat_map(|p| [p[0], p[1], p[2]])
                    .collect::<Vec<u8>>(),
                ColorType::Rgb8,
            )
        } else {
            (self.transparent_pixels(), ColorType::Rgba8)
        };
        let mut out = Cursor::new(Vec::new());
        if let (ImageFormat::Tiff, Some(dpi)) = (format, self.dpi) {
            use tiff::encoder::{colortype::RGB8, Rational, TiffEncoder};
            use tiff::tags::{ExtraSamples, ResolutionUnit};
            // A rational retains fractional print densities instead of rounding to a whole inch.
            let n = (dpi * 1000.).round();
            if !(1.0..=f64::from(u32::MAX)).contains(&n) {
                return Err("Document resolution cannot be represented in TIFF".into());
            }
            let mut encoder = TiffEncoder::new(&mut out).map_err(|e| e.to_string())?;
            let mut page = encoder
                .new_image::<RGB8>(self.width, self.height)
                .map_err(|e| e.to_string())?;
            page.extra_samples(&[ExtraSamples::UnassociatedAlpha])
                .map_err(|e| e.to_string())?;
            page.resolution(
                ResolutionUnit::Inch,
                Rational {
                    n: n as u32,
                    d: 1000,
                },
            );
            page.write_data(&data).map_err(|e| e.to_string())?;
        } else if let (ImageFormat::Jpeg, Some(dpi)) = (format, self.dpi) {
            use image::codecs::jpeg::{JpegEncoder, PixelDensity};
            let density = dpi.round();
            if !(1.0..=f64::from(u16::MAX)).contains(&density) {
                return Err("Document resolution cannot be represented in JPEG".into());
            }
            let mut encoder = JpegEncoder::new(&mut out);
            encoder.set_pixel_density(PixelDensity::dpi(density as u16));
            encoder
                .encode(&data, self.width, self.height, color.into())
                .map_err(|e| e.to_string())?;
        } else {
            image::write_buffer_with_format(
                &mut out,
                &data,
                self.width,
                self.height,
                color,
                format,
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(out.into_inner())
    }
}

impl Drawing {
    /// Paste at the page origin. Clipping or discarding a profile could lose copied artwork.
    pub fn paste_png(&mut self, bytes: &[u8]) -> Result<usize, String> {
        if self.has_pending()
            || bytes.len() > 16 * 1024 * 1024
            || self.pixels.len() > super::MAX_RASTER
        {
            return Err(
                "Finish the gesture and use a PNG up to 16 MiB on a page within the paint limit"
                    .into(),
            );
        }
        // The decoder silently skips malformed iCCP and late color tags. Reject those
        // chunks by presence before dropping metadata the editor cannot preserve.
        let mut has_color_data = false;
        let mut chunks = bytes.get(8..).ok_or("Incomplete PNG")?;
        while let Some(header) = chunks.get(..8) {
            let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
            match &header[4..] {
                b"iCCP" | b"cICP" | b"eXIf" => {
                    return Err("Paste a PNG without a profile or orientation metadata".into())
                }
                b"gAMA" | b"cHRM" => has_color_data = true,
                b"IEND" => break,
                _ => {}
            }
            chunks = chunks
                .get(12..)
                .and_then(|data| data.get(size..))
                .ok_or("Truncated PNG chunk")?;
        }
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_limits(png::Limits {
            bytes: 16 * 1024 * 1024,
        });
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
        let info = reader.info();
        if info.width > self.width || info.height > self.height {
            return Err("The PNG does not fit on this page".into());
        }
        if info.bit_depth == png::BitDepth::Sixteen
            || info.animation_control.is_some()
            || (info.srgb.is_none() && has_color_data)
        {
            return Err("Paste a static, 8-bit sRGB PNG without an embedded profile".into());
        }
        let size = reader
            .output_buffer_size()
            .ok_or("Invalid PNG dimensions")?;
        let mut data = vec![0; size];
        let frame = reader.next_frame(&mut data).map_err(|e| e.to_string())?;
        reader.finish().map_err(|e| e.to_string())?;
        let stride = self.width as usize * 4;
        let bpp = frame.color_type.samples();
        let mut pixels = vec![0; self.pixels.len()];
        for (dest, src) in pixels
            .chunks_exact_mut(stride)
            .zip(data.chunks_exact(frame.line_size))
        {
            for (output, input) in dest.chunks_exact_mut(4).zip(src.chunks_exact(bpp)) {
                let rgba = match *input {
                    [gray] => [gray, gray, gray, 255],
                    [gray, a] => [gray, gray, gray, a],
                    [r, g, b] => [r, g, b, 255],
                    [r, g, b, a] => [r, g, b, a],
                    _ => return Err("Unsupported PNG channels".into()),
                };
                output.copy_from_slice(&rgba);
            }
        }
        self.add_raster(self.next_name("Paste"), pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_preserves_alpha_and_undo_on_a_larger_page() {
        let mut source = Drawing::new(2, 3).unwrap();
        let rgba = [55, 83, 91, 172].repeat(6);
        source.add_raster("Paint".into(), rgba.clone()).unwrap();
        let png = source.transparent_png().unwrap();
        let mut d = Drawing::new(3, 4).unwrap();
        assert_eq!(d.paste_png(&png).unwrap(), 0);
        let mut expected = vec![0; 48];
        for row in 0..3 {
            expected[row * 12..row * 12 + 8].copy_from_slice(&rgba[row * 8..row * 8 + 8]);
        }
        assert_eq!(d.layer_pixels(0), expected);
        let saved = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(d.undo());
        assert_eq!(d.layer_count(), 0);
        assert!(d.paste_png(&png[..png.len() - 8]).is_err());
        assert!(d.redo());
        assert!(d.matches_project(&saved));
        assert!(Drawing::new(1, 2).unwrap().paste_png(&png).is_err());
    }

    #[test]
    fn paste_refuses_conflicting_color_or_orientation_without_mutating_the_drawing() {
        let mut d = Drawing::new(1, 1).unwrap();
        for (tag, data) in [
            (b"iCCP", &b"broken"[..]),
            (b"eXIf", b"II"),
            (b"cICP", &[12, 13, 0, 1]),
        ] {
            let mut bytes = d.transparent_png().unwrap();
            let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
            chunk.extend(tag);
            chunk.extend(data);
            chunk.extend(crc32fast::hash(&chunk[4..]).to_be_bytes());
            let at = if tag == b"eXIf" { bytes.len() - 12 } else { 33 };
            bytes.splice(at..at, chunk);
            assert!(d
                .paste_png(&bytes)
                .unwrap_err()
                .contains("profile or orientation"));
            assert!(!d.can_undo());
        }
    }

    #[test]
    fn paste_refuses_gamma_without_srgb_and_keeps_existing_history() {
        let mut d = Drawing::new(1, 1).unwrap();
        let mut bytes = d.transparent_png().unwrap();
        d.paste_png(&bytes).unwrap();
        let mut chunk = 4u32.to_be_bytes().to_vec();
        chunk.extend(b"gAMA");
        chunk.extend(100_000u32.to_be_bytes());
        chunk.extend(crc32fast::hash(&chunk[4..]).to_be_bytes());
        bytes.splice(33..33, chunk);
        assert!(d.paste_png(&bytes).unwrap_err().contains("sRGB"));
        assert_eq!(d.layer_count(), 1);
        assert!(d.undo());
        assert!(!d.can_undo());
    }

    #[test]
    fn paste_expands_palette_and_gray_without_reinterpreting_transparency() {
        for (color, bytes) in [
            (png::ColorType::Indexed, vec![0, 1]),
            (png::ColorType::GrayscaleAlpha, vec![6, 75, 92, 255]),
        ] {
            let mut data = Vec::new();
            let mut encoder = png::Encoder::new(&mut data, 2, 1);
            encoder.set_color(color);
            if color == png::ColorType::Indexed {
                encoder.set_palette([6, 6, 6, 92, 92, 92].as_slice());
                encoder.set_trns([75, 255].as_slice());
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&bytes).unwrap();
            writer.finish().unwrap();
            let mut drawing = Drawing::new(2, 1).unwrap();
            drawing.paste_png(&data).unwrap();
            assert_eq!(drawing.layer_pixels(0), [6, 6, 6, 75, 92, 92, 92, 255]);
        }
    }
}
