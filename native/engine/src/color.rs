//! Explicit ICC import, profiled export and CMYK soft proofing. Documents stay in sRGB, and
//! `paste_png`, `png`, `tiff` and the other exports remain untagged.
use super::Drawing;
pub use crossdraw_color::{Image, Model, Profile};

// The same budget as a pasted PNG, below the color crate's 64 MiB.
const MAX_IMPORT: usize = 16 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Container {
    Png,
    Tiff,
}

impl Drawing {
    /// Adds a paint layer at the page origin from an RGB PNG or RGB/CMYK TIFF with one embedded
    /// ICC profile, converted to sRGB. Alpha bypasses the conversion and stays straight.
    pub fn import_profiled(&mut self, bytes: &[u8]) -> Result<usize, String> {
        if self.has_pending() || bytes.len() > MAX_IMPORT || self.pixels.len() > super::MAX_RASTER {
            return Err(
                "Finish the gesture and import a file up to 16 MiB on a page within the paint limit"
                    .into(),
            );
        }
        let image = Image::decode_within(bytes, self.width, self.height)?;
        let width = image.dimensions().0 as usize;
        let image = image.convert(&Profile::srgb()?)?;
        let mut pixels = vec![0; self.pixels.len()];
        for (dest, src) in pixels
            .chunks_exact_mut(self.width as usize * 4)
            .zip(image.pixels().chunks_exact(width * 4))
        {
            dest[..src.len()].copy_from_slice(src);
        }
        self.add_raster(self.next_name("Import"), pixels)
    }

    /// The composite on its opaque paper, converted from sRGB to `target` with the profile
    /// embedded verbatim. CMYK needs TIFF and a printer profile.
    pub fn export_profiled(
        &self,
        target: &Profile,
        container: Container,
    ) -> Result<Vec<u8>, String> {
        let image = self
            .paper(self.width, self.height, &self.pixels)?
            .convert(target)?;
        let bytes = match container {
            Container::Png => image.png()?,
            Container::Tiff => image.tiff()?,
        };
        let reopened = Image::decode(&bytes)?;
        if reopened.dimensions() != image.dimensions()
            || reopened.profile().icc() != target.icc()
            || reopened.pixels() != image.pixels()
        {
            return Err("Encoded pixels or profile failed the reopen check".into());
        }
        Ok(bytes)
    }

    /// Opaque sRGB RGBA of the composite printed on `printer`, through the same separation as a
    /// CMYK `export_profiled`. Paper white is not simulated. The drawing is not modified.
    pub fn soft_proof(&self, printer: &Profile) -> Result<Vec<u8>, String> {
        let paper = self.paper(self.width, self.height, &self.pixels)?;
        Ok(proof(paper, printer)?.into_pixels())
    }

    /// Source and proofed sRGB RGBA at one pixel, through the `soft_proof` pipeline.
    pub fn proof_sample(&self, printer: &Profile, x: u32, y: u32) -> Result<[[u8; 4]; 2], String> {
        if x >= self.width || y >= self.height {
            return Err("Sample outside the page".into());
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        let source = &self.pixels[at..at + 4];
        let proofed = proof(self.paper(1, 1, source)?, printer)?;
        let rgba = |p: &[u8]| <[u8; 4]>::try_from(p).unwrap();
        Ok([rgba(source), rgba(proofed.pixels())])
    }

    fn paper(&self, width: u32, height: u32, pixels: &[u8]) -> Result<Image, String> {
        if self.has_pending() {
            return Err("Finish painting before color export or proofing".into());
        }
        if pixels.len() / 4 > crossdraw_color::MAX_PIXELS {
            return Err("Profile conversion is limited to 8,388,608 pixels".into());
        }
        Image::new(width, height, pixels.to_vec(), Profile::srgb()?)
    }
}

fn proof(image: Image, printer: &Profile) -> Result<Image, String> {
    image.soft_proof(printer, &Profile::srgb()?)
}
