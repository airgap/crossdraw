#![forbid(unsafe_code)]

mod codecs;

use moxcms::{
    ColorProfile, DataColorSpace, InterpolationMethod, Layout, ProfileClass, RenderingIntent,
    TransformOptions,
};
use std::sync::Arc;

pub const MAX_ICC: usize = 8 * 1024 * 1024;
pub const MAX_FILE: usize = 64 * 1024 * 1024;
pub const MAX_PIXELS: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    Rgb,
    Cmyk,
}

impl Model {
    fn channels(self) -> usize {
        match self {
            Self::Rgb => 3,
            Self::Cmyk => 4,
        }
    }

    fn layout(self) -> Layout {
        match self {
            Self::Rgb => Layout::Rgb,
            // moxcms uses the fourth input channel for black in CMYK transforms.
            Self::Cmyk => Layout::Rgba,
        }
    }
}

#[derive(Clone)]
pub struct Profile {
    bytes: Arc<[u8]>,
    data: Arc<ColorProfile>,
    model: Model,
}

fn word(bytes: &[u8]) -> usize {
    u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize
}

impl Profile {
    pub fn from_icc(bytes: &[u8]) -> Result<Self, String> {
        if !(132..=MAX_ICC).contains(&bytes.len())
            || word(bytes) != bytes.len()
            || &bytes[36..40] != b"acsp"
            || !matches!(bytes[8], 2 | 4)
        {
            return Err("Expected a complete ICC v2 or v4 profile up to 8 MiB".into());
        }
        let count = word(&bytes[128..]);
        if !(1..=512).contains(&count) || 132 + count * 12 > bytes.len() {
            return Err("Invalid ICC tag count".into());
        }
        let end = 132 + count * 12;
        let mut signatures = std::collections::HashSet::new();
        for tag in bytes[132..end].chunks_exact(12) {
            let offset = word(&tag[4..]);
            let size = word(&tag[8..]);
            if !signatures.insert(&tag[..4])
                || offset < end
                || !offset.is_multiple_of(4)
                || size < 8
                || offset.saturating_add(size) > bytes.len()
            {
                return Err("Invalid ICC tag table".into());
            }
        }
        let data = ColorProfile::new_from_slice_with_options(
            bytes,
            moxcms::ParsingOptions {
                max_profile_size: MAX_ICC + 1,
                max_allowed_clut_size: MAX_ICC,
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
        if !matches!(
            data.profile_class,
            ProfileClass::InputDevice
                | ProfileClass::DisplayDevice
                | ProfileClass::OutputDevice
                | ProfileClass::ColorSpace
        ) || !matches!(data.pcs, DataColorSpace::Lab | DataColorSpace::Xyz)
        {
            return Err("Unsupported ICC profile class or connection space".into());
        }
        let model = match data.color_space {
            DataColorSpace::Rgb
                if data.pcs == DataColorSpace::Xyz
                    && data.colorant_matrix().determinant().is_some()
                    && data.red_trc.is_some()
                    && data.green_trc.is_some()
                    && data.blue_trc.is_some()
                    && data.lut_a_to_b_perceptual.is_none()
                    && data.lut_b_to_a_perceptual.is_none()
                    && data.lut_a_to_b_colorimetric.is_none()
                    && data.lut_b_to_a_colorimetric.is_none() =>
            {
                Model::Rgb
            }
            DataColorSpace::Cmyk
                if data.lut_a_to_b_colorimetric.is_some()
                    || data.lut_a_to_b_perceptual.is_some() =>
            {
                Model::Cmyk
            }
            _ => return Err(
                "Expected a matrix/TRC RGB profile or a CMYK profile with a device-to-PCS table"
                    .into(),
            ),
        };
        Ok(Self {
            bytes: Arc::from(bytes),
            data: Arc::new(data),
            model,
        })
    }

    pub fn icc(&self) -> &[u8] {
        &self.bytes
    }

    pub fn model(&self) -> Model {
        self.model
    }

    // moxcms 0.8.1 writes adjacent variable-length tags without ICC alignment.
    // Repack only generated profiles. An imported profile is always preserved verbatim.
    fn generated(profile: ColorProfile) -> Result<Self, String> {
        let encoded = profile.encode().map_err(|e| e.to_string())?;
        let end = 132 + word(&encoded[128..]) * 12;
        let mut bytes = encoded[..end].to_vec();
        for pos in (132..end).step_by(12) {
            let offset = word(&encoded[pos + 4..]);
            let size = word(&encoded[pos + 8..]);
            let start = bytes.len() as u32;
            bytes[pos + 4..pos + 8].copy_from_slice(&start.to_be_bytes());
            bytes.extend_from_slice(&encoded[offset..offset + size]);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
        let size = bytes.len() as u32;
        bytes[..4].copy_from_slice(&size.to_be_bytes());
        // moxcms 0.8.1 always stamps the current time during encode. Built-ins share
        // their definition date so identical working spaces compare byte-for-byte.
        for (field, value) in bytes[24..36]
            .chunks_exact_mut(2)
            .zip([2026_u16, 12, 13, 0, 0, 0])
        {
            field.copy_from_slice(&value.to_be_bytes());
        }
        // moxcms writes the measured white instead of ICC's fixed D50 header.
        // Strict PNG readers discard the entire profile on that discrepancy.
        for (field, value) in
            bytes[68..80]
                .chunks_exact_mut(4)
                .zip([0x0000f6d6_u32, 0x00010000, 0x0000d32d])
        {
            field.copy_from_slice(&value.to_be_bytes());
        }
        bytes[84..100].fill(0);
        Self::from_icc(&bytes)
    }

    pub fn srgb() -> Result<Self, String> {
        Self::generated(ColorProfile::new_srgb())
    }

    pub fn display_p3() -> Result<Self, String> {
        Self::generated(ColorProfile::new_display_p3())
    }

    pub fn adobe_rgb() -> Result<Self, String> {
        Self::generated(ColorProfile::new_adobe_rgb())
    }
}

pub struct Image {
    width: u32,
    height: u32,
    profile: Profile,
    pixels: Vec<u8>,
}

fn pixel_count(width: u32, height: u32) -> Result<usize, String> {
    let count = u64::from(width) * u64::from(height);
    if !(1..=MAX_PIXELS as u64).contains(&count) {
        return Err("Image dimensions exceed the color conversion budget or are empty".into());
    }
    Ok(count as usize)
}

impl Image {
    /// Straight RGBA or CMYKA. Ink values range from zero (no ink) to 255 (solid).
    pub fn new(width: u32, height: u32, pixels: Vec<u8>, profile: Profile) -> Result<Self, String> {
        if pixels.len() != pixel_count(width, height)? * (profile.model.channels() + 1) {
            return Err("Pixel length does not match dimensions and ICC color space".into());
        }
        Ok(Self {
            width,
            height,
            profile,
            pixels,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub fn sample(&self, x: u32, y: u32) -> Option<&[u8]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let n = self.profile.model.channels() + 1;
        let start = (y * self.width + x) as usize * n;
        Some(&self.pixels[start..start + n])
    }

    pub fn convert(&self, target: &Profile) -> Result<Self, String> {
        let source = &self.profile;
        if source.icc() == target.icc() {
            return Self::new(self.width, self.height, self.pixels.clone(), target.clone());
        }
        if target.model == Model::Cmyk {
            if source.model == Model::Cmyk {
                return Err("Direct ink reseparation is unsupported".into());
            }
            if target.data.profile_class != ProfileClass::OutputDevice
                || target.data.lut_b_to_a_colorimetric.is_none()
                || target.data.lut_a_to_b_colorimetric.is_none()
            {
                return Err("CMYK output needs a printer profile with A2B1 and B2A1 tables".into());
            }
        }
        // Input-only CMYK profiles may contain just the perceptual A2B0 table.
        let rendering_intent =
            if source.model == Model::Cmyk && source.data.lut_a_to_b_colorimetric.is_none() {
                RenderingIntent::Perceptual
            } else {
                RenderingIntent::RelativeColorimetric
            };
        let transform = source
            .data
            .create_transform_8bit(
                source.model.layout(),
                &target.data,
                target.model.layout(),
                TransformOptions {
                    rendering_intent,
                    allow_use_cicp_transfer: false,
                    prefer_fixed_point: false,
                    interpolation_method: InterpolationMethod::Tetrahedral,
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
        let src = source.model.channels();
        let dst = target.model.channels();
        let mut pixels = Vec::with_capacity(self.pixels.len() / (src + 1) * (dst + 1));
        // Alpha bypasses the CMM. Keeping K and coverage separate prevents transparent
        // black ink from being interpreted as opaque white during a proof.
        const BLOCK: usize = 4096;
        let mut input = Vec::with_capacity(src * BLOCK);
        let mut output = vec![0; dst * BLOCK];
        for block in self.pixels.chunks(BLOCK * (src + 1)) {
            input.clear();
            for pixel in block.chunks_exact(src + 1) {
                input.extend_from_slice(&pixel[..src]);
            }
            let converted = &mut output[..block.len() / (src + 1) * dst];
            transform
                .transform(&input, converted)
                .map_err(|e| e.to_string())?;
            for (pixel, color) in block.chunks_exact(src + 1).zip(converted.chunks_exact(dst)) {
                pixels.extend_from_slice(color);
                pixels.push(pixel[src]);
            }
        }
        Self::new(self.width, self.height, pixels, target.clone())
    }

    /// Simulate the same 8-bit separation as print export, without paper white simulation.
    pub fn soft_proof(&self, printer: &Profile, display: &Profile) -> Result<Self, String> {
        if self.profile.model != Model::Rgb
            || printer.model != Model::Cmyk
            || display.model != Model::Rgb
        {
            return Err("Proofing needs an RGB image, a CMYK printer and an RGB display".into());
        }
        self.convert(printer)?.convert(display)
    }
}
