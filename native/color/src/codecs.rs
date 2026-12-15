use super::{pixel_count, Image, Model, Profile, MAX_FILE, MAX_ICC, MAX_PIXELS};
use std::{borrow::Cow, io::Cursor};
use tiff::{
    decoder::{Decoder, DecodingResult, Limits},
    encoder::{colortype, TiffEncoder, TiffValue},
    tags::{ExtraSamples, Tag, Type, ValueBuffer},
};

const PNG_COLOR: &str =
    "Expected one PNG ICC profile before the image data and no other color metadata";
const TIFF_META: &str = "TIFF metadata is truncated, duplicated or conflicts with the ICC profile";
// TransferFunction, WhitePoint, PrimaryChromaticities, YCbCrCoefficients, ReferenceBlackWhite
// and the Exif IFD (ColorSpace) can each redefine what the ICC profile describes.
const TIFF_COLOR_TAGS: [u16; 6] = [301, 318, 319, 529, 532, 34665];

const PNG_CICP: &str = "PNG cICP conflicts with the ICC profile";
const EXIF_MALFORMED: &str = "Malformed PNG eXIf";
const INK_SET: u16 = 332;
const DOT_RANGE: u16 = 336;

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

// Readers may apply eXIf orientation or color space over the stored pixels and
// ICC profile, so only values that agree with them are accepted.
fn check_exif(exif: &[u8]) -> Result<(), String> {
    let big = match exif.get(..4) {
        Some(b"MM\0*") => true,
        Some(b"II*\0") => false,
        _ => return Err(EXIF_MALFORMED.into()),
    };
    let field = |at: usize, len: usize| {
        at.checked_add(len)
            .and_then(|end| exif.get(at..end))
            .ok_or(EXIF_MALFORMED)
    };
    let u16_at = |at: usize| -> Result<u16, String> {
        let b = field(at, 2)?;
        let b = [b[0], b[1]];
        Ok(if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    };
    let u32_at = |at: usize| -> Result<u32, String> {
        let b = field(at, 4)?;
        let b = [b[0], b[1], b[2], b[3]];
        Ok(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let find = |ifd: usize, tag: u16| -> Result<Option<usize>, String> {
        let count = usize::from(u16_at(ifd)?);
        field(ifd, 6 + 12 * count)?;
        let mut found = None;
        for i in 0..count {
            let entry = ifd + 2 + i * 12;
            if u16_at(entry)? == tag && found.replace(entry).is_some() {
                return Err(EXIF_MALFORMED.into());
            }
        }
        Ok(found)
    };
    let short = |entry: usize| -> Result<u16, String> {
        if u16_at(entry + 2)? != 3 || u32_at(entry + 4)? != 1 {
            return Err(EXIF_MALFORMED.into());
        }
        u16_at(entry + 8)
    };
    let ifd0 = u32_at(4)? as usize;
    if let Some(entry) = find(ifd0, 0x0112)? {
        if short(entry)? != 1 {
            return Err("PNG eXIf orientation must be top-left".into());
        }
    }
    if let Some(entry) = find(ifd0, 0x8769)? {
        if !matches!(u16_at(entry + 2)?, 4 | 13) || u32_at(entry + 4)? != 1 {
            return Err(EXIF_MALFORMED.into());
        }
        // 0xFFFF (uncalibrated) is the only ColorSpace that defers to the ICC profile.
        if let Some(entry) = find(u32_at(entry + 8)? as usize, 0xA001)? {
            if short(entry)? != 0xFFFF {
                return Err("PNG eXIf color space conflicts with the ICC profile".into());
            }
        }
    }
    Ok(())
}

// read_info stops at the first IDAT, so later chunks are absent from the
// metadata checked before decoding.
fn check_png_metadata(bytes: &[u8]) -> Result<(), String> {
    let mut at = 8;
    let mut seen_exif = false;
    let mut profile = false;
    let mut data_started = false;
    loop {
        let header = bytes.get(at..at + 8).ok_or("Truncated PNG")?;
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let data = bytes
            .get(at + 8..)
            .and_then(|rest| rest.get(..len))
            .ok_or("Truncated PNG")?;
        match &header[4..] {
            b"IEND" if profile => return Ok(()),
            b"iCCP" if !profile && !data_started => profile = true,
            b"IDAT" => data_started = true,
            b"IEND" | b"iCCP" | b"sRGB" | b"cHRM" | b"gAMA" => return Err(PNG_COLOR.into()),
            b"cICP" => return Err(PNG_CICP.into()),
            b"eXIf" => {
                if seen_exif {
                    return Err("Multiple PNG eXIf chunks".into());
                }
                check_exif(data)?;
                seen_exif = true;
            }
            _ => {}
        }
        at += 12 + len;
    }
}

// The TIFF decoder collapses duplicate tags into one value before exposing the IFD.
// Other readers can select the opposite entry and interpret the same bytes differently.
fn check_tiff_metadata(bytes: &[u8]) -> Result<(), String> {
    let little = match bytes.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => return Err("Expected a tagged PNG or classic TIFF".into()),
    };
    let word = |b: &[u8]| {
        let bytes = [b[0], b[1]];
        if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    };
    let offset = bytes.get(4..8).ok_or(TIFF_META)?.try_into().unwrap();
    let ifd = if little {
        u32::from_le_bytes(offset)
    } else {
        u32::from_be_bytes(offset)
    };
    let directory = bytes.get(ifd as usize..).ok_or(TIFF_META)?;
    let count = usize::from(word(directory.get(..2).ok_or(TIFF_META)?));
    let entries = directory.get(2..2 + count * 12).ok_or(TIFF_META)?;
    let mut seen = std::collections::HashSet::new();
    for entry in entries.chunks_exact(12) {
        let tag = word(entry);
        if !seen.insert(tag) || TIFF_COLOR_TAGS.contains(&tag) {
            return Err(TIFF_META.into());
        }
    }
    Ok(())
}

// The ICC tag uses TIFF type UNDEFINED. A bare byte slice writes type BYTE,
// which strict print readers can discard.
struct IccTag<'a>(&'a [u8]);
impl TiffValue for IccTag<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: Type = Type::UNDEFINED;
    fn count(&self) -> usize {
        self.0.len()
    }
    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.0)
    }
}

impl Image {
    pub fn png(&self) -> Result<Vec<u8>, String> {
        self.png_with_dimensions(None)
    }

    pub fn png_with_dimensions(
        &self,
        dimensions: Option<png::PixelDimensions>,
    ) -> Result<Vec<u8>, String> {
        if self.profile.model != Model::Rgb {
            return Err("CMYK output requires TIFF".into());
        }
        let mut info = png::Info::with_size(self.width, self.height);
        info.color_type = png::ColorType::Rgba;
        info.bit_depth = png::BitDepth::Eight;
        info.pixel_dims = dimensions;
        info.icc_profile = Some(Cow::Borrowed(self.profile.icc()));
        let mut bytes = Vec::new();
        let mut writer = png::Encoder::with_info(&mut bytes, info)
            .map_err(message)?
            .write_header()
            .map_err(message)?;
        writer.write_image_data(&self.pixels).map_err(message)?;
        writer.finish().map_err(message)?;
        Ok(bytes)
    }

    pub fn tiff(&self) -> Result<Vec<u8>, String> {
        match self.profile.model {
            Model::Rgb => self.encode_tiff::<colortype::RGB8>(),
            Model::Cmyk => self.encode_tiff::<colortype::CMYK8>(),
        }
    }

    fn encode_tiff<C: colortype::ColorType<Inner = u8>>(&self) -> Result<Vec<u8>, String> {
        let mut bytes = Cursor::new(Vec::new());
        let mut writer = TiffEncoder::new(&mut bytes).map_err(message)?;
        let mut image = writer
            .new_image::<C>(self.width, self.height)
            .map_err(message)?;
        image
            .extra_samples(&[ExtraSamples::UnassociatedAlpha])
            .map_err(message)?;
        image
            .encoder()
            .write_tag(Tag::IccProfile, IccTag(self.profile.icc()))
            .map_err(message)?;
        image.write_data(&self.pixels).map_err(message)?;
        Ok(bytes.into_inner())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        Self::decode_within(bytes, u32::MAX, u32::MAX)
    }

    pub fn decode_within(bytes: &[u8], width: u32, height: u32) -> Result<Self, String> {
        if bytes.len() > MAX_FILE {
            return Err("Input exceeds 64 MiB".into());
        }
        match bytes {
            [137, 80, 78, 71, ..] => Self::decode_png(bytes, width, height),
            [73, 73, ..] | [77, 77, ..] => Self::decode_tiff(bytes, width, height),
            _ => Err("Expected a tagged PNG or TIFF".into()),
        }
    }

    fn decode_png(bytes: &[u8], width: u32, height: u32) -> Result<Self, String> {
        check_png_metadata(bytes)?;
        let mut options = png::DecodeOptions::default();
        options.set_ignore_checksums(false);
        options.set_ignore_text_chunk(true);
        let mut decoder = png::Decoder::new_with_options(Cursor::new(bytes), options);
        decoder.set_limits(png::Limits { bytes: MAX_FILE });
        let mut reader = decoder.read_info().map_err(message)?;
        let info = reader.info();
        let (w, h) = (info.width, info.height);
        if w > width || h > height {
            return Err("The image does not fit on this page".into());
        }
        let count = pixel_count(w, h)?;
        if info.animation_control.is_some()
            || info.bit_depth != png::BitDepth::Eight
            || !matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
            || info.trns.is_some()
            || info.srgb.is_some()
        {
            return Err(
                "Expected one 8-bit RGB or RGBA image with an unambiguous ICC profile".into(),
            );
        }
        let profile = Profile::from_icc(
            info.icc_profile
                .as_deref()
                .ok_or("Missing embedded PNG ICC profile")?,
        )?;
        if profile.model != Model::Rgb {
            return Err("PNG requires an RGB profile".into());
        }
        let alpha = info.color_type == png::ColorType::Rgba;
        let mut pixels = vec![0; count * if alpha { 4 } else { 3 }];
        reader.next_frame(&mut pixels).map_err(message)?;
        reader.finish().map_err(message)?;
        Self::from_channels(w, h, profile, alpha, pixels)
    }

    fn decode_tiff(bytes: &[u8], width: u32, height: u32) -> Result<Self, String> {
        check_tiff_metadata(bytes)?;
        let mut limits = Limits::default();
        limits.decoding_buffer_size = MAX_PIXELS * 5;
        limits.ifd_value_size = MAX_ICC;
        limits.intermediate_buffer_size = MAX_FILE;
        let mut decoder = Decoder::new(Cursor::new(bytes))
            .map_err(message)?
            .with_limits(limits);
        let (w, h) = decoder.dimensions().map_err(message)?;
        if w > width || h > height {
            return Err("The image does not fit on this page".into());
        }
        pixel_count(w, h)?;
        if matches!(decoder.find_tag_unsigned::<u16>(Tag::FillOrder).map_err(message)?, Some(n) if n != 1)
        {
            return Err("TIFF requires high-order bits first".into());
        }
        if decoder.more_images()
            || matches!(decoder.find_tag_unsigned::<u16>(Tag::Orientation).map_err(message)?, Some(n) if n != 1)
            || matches!(decoder.find_tag_unsigned::<u16>(Tag::PlanarConfiguration).map_err(message)?, Some(n) if n != 1)
        {
            return Err("Expected one top-left, interleaved TIFF frame".into());
        }
        use tiff::ColorType::*;
        let (model, alpha) = match decoder.colortype().map_err(message)? {
            RGB(8) => (Model::Rgb, false),
            RGBA(8) => (Model::Rgb, true),
            CMYK(8) => (Model::Cmyk, false),
            CMYKA(8) => (Model::Cmyk, true),
            _ => return Err("Expected 8-bit RGB or CMYK TIFF".into()),
        };
        if model == Model::Cmyk
            && matches!(decoder.find_tag_unsigned::<u16>(Tag::from_u16_exhaustive(INK_SET)).map_err(message)?, Some(n) if n != 1)
        {
            return Err("CMYK TIFF InkSet must be CMYK".into());
        }
        let extra = decoder
            .find_tag_unsigned::<u16>(Tag::ExtraSamples)
            .map_err(message)?;
        if extra != alpha.then_some(ExtraSamples::UnassociatedAlpha.to_u16()) {
            return Err("TIFF alpha must be explicitly unassociated".into());
        }
        let mut ifd = decoder.image_ifd();
        // DotRange rescales ink values, which the ICC conversion would ignore.
        if model == Model::Cmyk
            && ifd
                .find_entry(Tag::from_u16_exhaustive(DOT_RANGE))
                .is_some()
        {
            return Err("CMYK TIFF DotRange is unsupported".into());
        }
        let tag = ifd
            .find_entry(Tag::IccProfile)
            .ok_or("Missing TIFF ICC profile")?;
        if !matches!(tag.field_type(), Type::BYTE | Type::UNDEFINED) || tag.count() > MAX_ICC as u64
        {
            return Err("Invalid TIFF ICC tag".into());
        }
        let mut icc = ValueBuffer::empty(Type::UNDEFINED);
        ifd.find_tag_buf(Tag::IccProfile, &mut icc)
            .map_err(message)?;
        let profile = Profile::from_icc(icc.as_bytes())?;
        if profile.model != model {
            return Err("TIFF and ICC color spaces differ".into());
        }
        let DecodingResult::U8(pixels) = decoder.read_image().map_err(message)? else {
            return Err("Expected unsigned 8-bit TIFF".into());
        };
        Self::from_channels(w, h, profile, alpha, pixels)
    }

    fn from_channels(
        w: u32,
        h: u32,
        profile: Profile,
        alpha: bool,
        mut pixels: Vec<u8>,
    ) -> Result<Self, String> {
        if !alpha {
            let n = profile.model.channels();
            if pixels.len() != pixel_count(w, h)? * n {
                return Err("Unexpected image data length".into());
            }
            pixels.resize(pixel_count(w, h)? * (n + 1), 0);
            for i in (0..pixel_count(w, h)?).rev() {
                pixels.copy_within(i * n..i * n + n, i * (n + 1));
                pixels[i * (n + 1) + n] = 255;
            }
        }
        Self::new(w, h, pixels, profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CICP: [u8; 4] = [1, 13, 0, 1];

    fn png_fixture(early: Option<(&[u8; 4], &[u8])>, late: Option<(&[u8; 4], &[u8])>) -> Vec<u8> {
        let mut info = png::Info::with_size(1, 1);
        info.color_type = png::ColorType::Rgb;
        info.bit_depth = png::BitDepth::Eight;
        info.icc_profile = Some(Cow::Owned(Profile::srgb().unwrap().icc().to_vec()));
        let mut bytes = Vec::new();
        let mut writer = png::Encoder::with_info(&mut bytes, info)
            .unwrap()
            .write_header()
            .unwrap();
        if let Some((kind, data)) = early {
            writer
                .write_chunk(png::chunk::ChunkType(*kind), data)
                .unwrap();
        }
        writer.write_image_data(&[0, 0, 0]).unwrap();
        if let Some((kind, data)) = late {
            writer
                .write_chunk(png::chunk::ChunkType(*kind), data)
                .unwrap();
        }
        writer.finish().unwrap();
        bytes
    }

    fn exif_orientation(n: u16) -> Vec<u8> {
        let mut exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        exif.extend(n.to_be_bytes());
        exif.extend([0; 6]);
        exif
    }

    // IFD0 holds only the Exif IFD pointer (offset 26), which holds ColorSpace.
    fn exif_color_space(n: u16) -> Vec<u8> {
        let mut exif = b"MM\0*\0\0\0\x08\0\x01\x87\x69\0\x04\0\0\0\x01\0\0\0\x1a\0\0\0\0".to_vec();
        exif.extend(b"\0\x01\xa0\x01\0\x03\0\0\0\x01");
        exif.extend(n.to_be_bytes());
        exif.extend([0; 6]);
        exif
    }

    fn cmyk_tiff(tag: u16, value: impl TiffValue) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let mut writer = TiffEncoder::new(&mut bytes).unwrap();
        let mut image = writer.new_image::<colortype::CMYK8>(1, 1).unwrap();
        image
            .encoder()
            .write_tag(Tag::from_u16_exhaustive(tag), value)
            .unwrap();
        image.write_data(&[0, 0, 0, 0]).unwrap();
        bytes.into_inner()
    }

    fn error(bytes: &[u8]) -> String {
        Image::decode(bytes).err().expect("fixture must not decode")
    }

    fn passes_metadata(bytes: &[u8]) {
        let decoded = Image::decode(bytes).unwrap();
        assert_eq!(decoded.pixels(), &[0, 0, 0, 255]);
    }

    #[test]
    fn ambiguous_color_metadata_is_rejected_before_conversion() {
        assert_eq!(
            error(&png_fixture(Some((b"gAMA", &45455u32.to_be_bytes())), None)),
            PNG_COLOR
        );
        assert_eq!(error(&png_fixture(None, Some((b"sRGB", &[0])))), PNG_COLOR);
        assert_eq!(
            error(&png_fixture(None, Some((b"iCCP", b"late")))),
            PNG_COLOR
        );
        assert_eq!(error(&cmyk_tiff(301, 1u16)), TIFF_META);
        assert_eq!(
            error(&cmyk_tiff(266, 2u16)),
            "TIFF requires high-order bits first"
        );
    }

    #[test]
    fn png_rejects_cicp_before_and_after_idat() {
        assert_eq!(
            error(&png_fixture(Some((b"cICP", &CICP[..])), None)),
            PNG_CICP
        );
        assert_eq!(
            error(&png_fixture(None, Some((b"cICP", &CICP[..])))),
            PNG_CICP
        );
    }

    #[test]
    fn png_rejects_rotated_exif_before_and_after_idat() {
        let exif = exif_orientation(6);
        let expected = "PNG eXIf orientation must be top-left";
        assert_eq!(
            error(&png_fixture(Some((b"eXIf", &exif[..])), None)),
            expected
        );
        assert_eq!(
            error(&png_fixture(None, Some((b"eXIf", &exif[..])))),
            expected
        );
    }

    #[test]
    fn png_rejects_exif_color_space_claim() {
        let exif = exif_color_space(1);
        let expected = "PNG eXIf color space conflicts with the ICC profile";
        assert_eq!(
            error(&png_fixture(Some((b"eXIf", &exif[..])), None)),
            expected
        );
        assert_eq!(
            error(&png_fixture(None, Some((b"eXIf", &exif[..])))),
            expected
        );
    }

    #[test]
    fn png_rejects_malformed_exif() {
        let exif = &b"MM\0*\0\0\0\x40"[..];
        assert_eq!(
            error(&png_fixture(Some((b"eXIf", exif)), None)),
            EXIF_MALFORMED
        );
        assert_eq!(
            error(&png_fixture(None, Some((b"eXIf", exif)))),
            EXIF_MALFORMED
        );
    }

    #[test]
    fn png_accepts_agreeing_exif() {
        passes_metadata(&png_fixture(None, None));
        passes_metadata(&png_fixture(
            Some((b"eXIf", &exif_orientation(1)[..])),
            None,
        ));
        passes_metadata(&png_fixture(
            None,
            Some((b"eXIf", &exif_color_space(0xFFFF)[..])),
        ));
    }

    #[test]
    fn tiff_rejects_non_cmyk_ink_set() {
        assert_eq!(
            error(&cmyk_tiff(INK_SET, 2u16)),
            "CMYK TIFF InkSet must be CMYK"
        );
        assert_eq!(error(&cmyk_tiff(INK_SET, 1u16)), "Missing TIFF ICC profile");
    }

    #[test]
    fn tiff_rejects_cmyk_dot_range() {
        assert_eq!(
            error(&cmyk_tiff(DOT_RANGE, &[0u8, 255][..])),
            "CMYK TIFF DotRange is unsupported"
        );
    }
}
