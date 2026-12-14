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
        image::write_buffer_with_format(&mut out, &data, self.width, self.height, color, format)
            .map_err(|e| e.to_string())?;
        Ok(out.into_inner())
    }
}
