//! PSD v1 stores the layer stack bottom first. Its merged preview is separate
//! from the unassociated RGB and transparency planes of the editable layers.
use super::{Blend, Drawing, Stroke, MAX_RASTER, MAX_STROKES};
use flate2::{Decompress, FlushDecompress, Status};

mod parts;

const LIMIT: &str = "PSD exceeds the native 8 MiB decoded layer budget";
const TRUNCATED: &str = "Truncated PSD section";
const INVALID: &str = "Invalid PSD section length or signature";
const CHANNEL: &str = "Malformed PSD channel";
const UNSUPPORTED: &str = "Only 8-bit RGB PSD files with ordinary pixel layers are supported";

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (prefix, rest) = self.0.split_at_checked(n).ok_or(TRUNCATED)?;
        self.0 = rest;
        Ok(prefix)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn size(&mut self) -> Result<usize, String> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }

    fn block(&mut self) -> Result<Self, String> {
        let n = self.size()?;
        Ok(Self(self.take(n)?))
    }

    fn expect(&mut self, tag: &[u8]) -> Result<(), String> {
        if self.take(tag.len())? != tag {
            return Err(INVALID.into());
        }
        Ok(())
    }

    fn pascal(&mut self, alignment: usize) -> Result<&'a [u8], String> {
        let n = self.byte()? as usize;
        let text = self.take(n)?;
        self.take((n + 1).next_multiple_of(alignment) - (n + 1))?;
        Ok(text)
    }

    fn finish(self) -> Result<(), String> {
        if !self.0.is_empty() {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

fn unpack_row(mut data: Reader, row: &mut [u8]) -> Result<(), String> {
    let mut filled = 0;
    while !data.0.is_empty() {
        let code = data.byte()?;
        if code == 128 {
            continue;
        }
        let n = if code < 128 {
            code as usize + 1
        } else {
            257 - code as usize
        };
        let dst = row.get_mut(filled..filled + n).ok_or(CHANNEL)?;
        if code < 128 {
            dst.copy_from_slice(data.take(n)?);
        } else {
            dst.fill(data.byte()?);
        }
        filled += n;
    }
    if filled != row.len() {
        return Err(CHANNEL.into());
    }
    Ok(())
}

fn planes(mut data: Reader, width: usize, rows: usize) -> Result<Vec<u8>, String> {
    let size = width
        .checked_mul(rows)
        .filter(|&n| n <= MAX_RASTER)
        .ok_or(LIMIT)?;
    if size == 0 && data.0.is_empty() {
        // ibisPaint omits the compression word for zero-length empty channels.
        return Ok(Vec::new());
    }
    let compression = data.word()?;
    let mut bytes = vec![0; size];
    match compression {
        0 => bytes.copy_from_slice(data.take(size)?),
        1 => {
            let mut lengths = Reader(data.take(rows * 2)?);
            for y in 0..rows {
                let row = &mut bytes[y * width..(y + 1) * width];
                unpack_row(Reader(data.take(lengths.word()? as usize)?), row)?;
            }
            lengths.finish()?;
        }
        2 | 3 => {
            let mut decoder = Decompress::new(true);
            let result = decoder
                .decompress(data.0, &mut bytes, FlushDecompress::Finish)
                .map_err(|_| CHANNEL)?;
            if result != Status::StreamEnd || decoder.total_out() != size as u64 {
                return Err(CHANNEL.into());
            }
            data.take(decoder.total_in() as usize)?;
            if compression == 3 {
                for row in bytes.chunks_exact_mut(width.max(1)) {
                    for i in 1..row.len() {
                        row[i] = row[i].wrapping_add(row[i - 1]);
                    }
                }
            }
        }
        _ => return Err("Unsupported PSD compression".into()),
    }
    data.finish()?;
    Ok(bytes)
}

struct Layer {
    top: usize,
    left: usize,
    width: usize,
    height: usize,
    channels: Vec<(usize, usize)>,
    name: String,
    blend: Blend,
    opacity: f32,
    hidden: bool,
    // lsct type: 1 or 2 opens a folder, 3 is its end marker below the children.
    section: Option<u32>,
}

fn layer_name(mut extra: Reader) -> Result<(String, Option<u32>), String> {
    if extra.size()? != 0 {
        return Err("PSD layer masks are unsupported".into());
    }
    let ranges = extra.block()?.0;
    if ranges.len() % 8 != 0
        || ranges
            .chunks_exact(4)
            .any(|range| range != [0, 0, 255, 255])
    {
        return Err("Custom PSD blending ranges are unsupported".into());
    }
    let legacy = extra.pascal(4)?;
    let mut name = None;
    let mut section = None;
    while !extra.0.is_empty() {
        extra.expect(b"8BIM")?;
        let key = extra.take(4)?;
        let mut tag = extra.block()?;
        extra.take(tag.0.len() % 2)?;
        match key {
            b"luni" if name.is_none() => {
                let count = tag.size()?;
                if count > 129 {
                    return Err("PSD layer name is too long".into());
                }
                let mut units = Vec::with_capacity(count);
                for _ in 0..count {
                    units.push(tag.word()?);
                }
                if units.last() == Some(&0) {
                    units.pop();
                }
                if !matches!(tag.0, [] | [0, 0]) {
                    return Err(INVALID.into());
                }
                name = Some(String::from_utf16(&units).map_err(|_| "Invalid PSD Unicode name")?);
            }
            b"lyid" if tag.0.len() == 4 => {}
            // A longer lsct carries its own blend mode, which the flat stack cannot honor.
            b"lsct" if section.is_none() && tag.0.len() == 4 => {
                let kind = tag.size()? as u32;
                if !(1..=3).contains(&kind) {
                    return Err("Unsupported PSD layer section".into());
                }
                section = Some(kind);
            }
            b"lsct" | b"lsdk" => return Err("PSD layer groups are unsupported".into()),
            _ => {
                return Err(format!(
                    "Unsupported PSD layer property {}",
                    String::from_utf8_lossy(key)
                ))
            }
        }
    }
    let name = match name {
        Some(s) => s,
        None if legacy.is_ascii() => String::from_utf8(legacy.to_vec()).unwrap(),
        None => return Err("Non-ASCII PSD layer names require a Unicode name tag".into()),
    };
    // ibisPaint leaves folder end markers unnamed.
    if (name.is_empty() && section != Some(3)) || name.len() > 128 || name.contains('\0') {
        return Err("Invalid PSD layer name or name exceeds 128 bytes".into());
    }
    Ok((name, section))
}

fn record(data: &mut Reader, w: usize, h: usize) -> Result<Layer, String> {
    let (top, left, bottom, right) = (data.size()?, data.size()?, data.size()?, data.size()?);
    if bottom < top || right < left || bottom > h || right > w {
        return Err("Invalid or off-canvas PSD layer bounds".into());
    }
    let count = data.word()?;
    if !(3..=4).contains(&count) {
        return Err("PSD layers require RGB and optional transparency without masks".into());
    }
    let mut channels = Vec::with_capacity(count as usize);
    let mut seen = [false; 4];
    for _ in 0..count {
        let id = match data.word()? as i16 {
            -1 => 3,
            id @ 0..=2 => id as usize,
            _ => return Err("Unsupported PSD mask or channel".into()),
        };
        if std::mem::replace(&mut seen[id], true) {
            return Err("Duplicate PSD channel".into());
        }
        channels.push((id, data.size()?));
    }
    if !seen[..3].iter().all(|&v| v) {
        return Err("Missing PSD RGB channel".into());
    }
    data.expect(b"8BIM")?;
    let blend = match data.take(4)? {
        b"norm" => Blend::Normal,
        b"mul " => Blend::Multiply,
        b"scrn" => Blend::Screen,
        b"dark" => Blend::Darken,
        b"lite" => Blend::Lighten,
        _ => return Err("Unsupported PSD blend mode".into()),
    };
    let opacity = data.byte()? as f32 / 255.;
    if data.byte()? != 0 {
        return Err("PSD clipping masks are unsupported".into());
    }
    let flags = data.byte()?;
    data.expect(&[0])?;
    let (name, section) = layer_name(data.block()?)?;
    if flags & !10 != 0 {
        return Err("Unsupported PSD layer flags or locks".into());
    }
    Ok(Layer {
        top,
        left,
        width: right - left,
        height: bottom - top,
        channels,
        name,
        blend,
        opacity,
        hidden: flags & 2 != 0,
        section,
    })
}

fn budget(width: usize, height: usize, count: usize) -> Result<usize, String> {
    if count == 0
        || count > MAX_STROKES
        || !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
    {
        return Err("Invalid PSD canvas dimensions or layer count".into());
    }
    let bytes = width * height * 4;
    if bytes > MAX_RASTER / count {
        return Err(LIMIT.into());
    }
    Ok(bytes)
}

struct Resources {
    dpi: Option<f64>,
    thumbnail: bool,
    // Lengths of every no-links 1026 group id list and every 1072 enabled list.
    groups: Vec<usize>,
    enabled: Vec<usize>,
    // Some 1072 marks layers enabled instead of holding only zeros.
    marked: bool,
}

impl Resources {
    /// 1026 holds a two-byte group id and 1072 one enabled byte per layer record.
    /// Marked enabled bytes are only kept verbatim while exactly one list of each
    /// describes exactly `count` records and no layer is linked, because a copy
    /// that edits pixels in place never changes the stack they describe.
    fn check_links(&self, count: usize) -> Result<(), String> {
        if self.marked && (self.groups != [2 * count] || self.enabled != [count]) {
            return Err("PSD layer group resources do not match the layer stack".into());
        }
        Ok(())
    }
}

fn resources(mut data: Reader) -> Result<Resources, String> {
    let mut dpi = None;
    let mut thumbnail = false;
    let mut profile = false;
    let mut groups = Vec::new();
    let mut enabled = Vec::new();
    let mut marked = false;
    while !data.0.is_empty() {
        data.expect(b"8BIM")?;
        let id = data.word()?;
        data.pascal(2)?;
        let mut value = data.block()?;
        data.take(value.0.len() % 2)?;
        match id {
            1005 if dpi.is_none() => {
                let x = value.size()?;
                value.take(4)?;
                let y = value.size()?;
                value.take(4)?;
                value.finish()?;
                if x == 0 || x != y {
                    return Err("Unsupported PSD print resolution".into());
                }
                dpi = Some(x as f64 / 65536.);
            }
            1039 if !profile => {
                // src/io/rgb-profile.ts emits a fixed sRGB v2 matrix and curves
                // with a varying 12-byte creation timestamp in the ICC header.
                if value.0.len() != 3556 || &value.0[36..40] != b"acsp" {
                    return Err("Unsupported PSD color profile".into());
                }
                let mut hash = crc32fast::Hasher::new();
                hash.update(&value.0[..24]);
                hash.update(&value.0[36..]);
                if hash.finalize() != 0xc7907fe4 {
                    return Err("Unsupported PSD color profile".into());
                }
                profile = true;
            }
            // Active layer, link lists without links, thumbnails and writer version
            // carry no editable artwork.
            1033 | 1036 => thumbnail = true,
            1024 | 1057 | 1069 => {}
            1026 if value.0.iter().all(|&v| v == 0) => groups.push(value.0.len()),
            1072 if value.0.iter().all(|&v| v == 0) => enabled.push(value.0.len()),
            // Every layer enabled, as Photoshop stores it. Callers match the counts.
            1072 if value.0.iter().all(|&v| v == 1) => {
                enabled.push(value.0.len());
                marked = true;
            }
            _ => return Err(format!("Unsupported PSD image resource {id}")),
        }
    }
    Ok(Resources {
        dpi,
        thumbnail,
        groups,
        enabled,
        marked,
    })
}

fn section(out: &mut [u8], start: usize) {
    let len = (out.len() - start - 4) as u32;
    out[start..start + 4].copy_from_slice(&len.to_be_bytes());
}

impl Drawing {
    pub fn decode_psd(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("PSD file exceeds 16 MiB".into());
        }
        let mut file = Reader(bytes);
        file.expect(b"8BPS")?;
        if file.word()? != 1 {
            return Err("Only PSD version 1 is supported".into());
        }
        file.expect(&[0; 6])?;
        let channels = file.word()? as usize;
        let h = file.size()?;
        let w = file.size()?;
        if !(3..=4).contains(&channels)
            || file.word()? != 8
            || file.word()? != 3
            || file.size()? != 0
        {
            return Err(UNSUPPORTED.into());
        }
        let resources = resources(file.block()?)?;
        // A flat copy writes no layer group resources, so it cannot keep them.
        if resources.marked {
            return Err("Unsupported PSD image resource 1072".into());
        }
        let dpi = resources.dpi;
        let mut masks = file.block()?;
        let mut info = if masks.0.is_empty() {
            Reader(&[])
        } else {
            masks.block()?
        };
        let info_size = info.0.len();
        let signed = if info.0.is_empty() {
            0
        } else {
            info.word()? as i16
        };
        let count = signed.unsigned_abs() as usize;
        if count > MAX_STROKES {
            return Err("Too many PSD layers".into());
        }
        let mut layers = Vec::with_capacity(count);
        for _ in 0..count {
            let layer = record(&mut info, w, h)?;
            if layer.section.is_some() {
                return Err("PSD layer groups are unsupported".into());
            }
            layers.push(layer);
        }
        let canvas = budget(w, h, count.max(1))?;
        if (signed < 0) != (channels == 4) {
            return Err("PSD extra alpha or spot channels are unsupported".into());
        }
        if !masks.0.is_empty() && (masks.size()? != 0 || !masks.0.is_empty()) {
            return Err("PSD global masks or additional document layers are unsupported".into());
        }
        let mut drawing = Self::new(w as u32, h as u32)?;
        drawing.dpi = dpi;
        for layer in layers {
            let mut rgba = vec![0; canvas];
            if layer.channels.len() == 3 {
                for row in layer.top..layer.top + layer.height {
                    for x in layer.left..layer.left + layer.width {
                        rgba[4 * (row * w + x) + 3] = 255;
                    }
                }
            }
            for (id, size) in layer.channels {
                let plane = planes(Reader(info.take(size)?), layer.width, layer.height)?;
                for (y, row) in plane.chunks_exact(layer.width.max(1)).enumerate() {
                    let start = 4 * ((layer.top + y) * w + layer.left);
                    for (x, &value) in row.iter().enumerate() {
                        rgba[start + 4 * x + id] = value;
                    }
                }
            }
            let mut stroke = Stroke::raster(layer.name, rgba);
            stroke.hidden = layer.hidden;
            stroke.opacity = layer.opacity;
            stroke.blend = layer.blend;
            drawing.strokes.push(stroke);
        }
        // Photoshop and psd-tools use two- or four-byte section alignment.
        let used = info_size - info.0.len();
        if !info.0.is_empty()
            && (info.0.iter().any(|&v| v != 0)
                || ![used.next_multiple_of(2), used.next_multiple_of(4)].contains(&info_size))
        {
            return Err(INVALID.into());
        }
        // Even a redundant preview must be complete. Otherwise a truncated save
        // could be mistaken for a verified project.
        let preview = planes(file, w, h * channels)?;
        if count == 0 {
            let mut rgba = vec![255; canvas];
            for (i, pixel) in rgba.chunks_exact_mut(4).enumerate() {
                for c in 0..3 {
                    pixel[c] = preview[i + c * w * h];
                }
            }
            drawing
                .strokes
                .push(Stroke::raster("Background".into(), rgba));
        }
        drawing.replay();
        Ok(drawing)
    }

    /// Vector ink becomes one transparent pixel layer per stroke in a PSD copy.
    pub fn encode_psd(&self) -> Result<Vec<u8>, String> {
        if self.has_pending() {
            return Err("Finish the stroke before exporting PSD".into());
        }
        let count = self.strokes.len();
        if count == 0 {
            return Err("Add a layer before exporting PSD".into());
        }
        let size = budget(self.width as usize, self.height as usize, count)?;
        let mut out = Vec::with_capacity(size * count + size * 3 / 4 + count * 512 + 128);
        out.extend_from_slice(b"8BPS\0\x01");
        out.extend_from_slice(&[0; 6]);
        out.extend_from_slice(&3u16.to_be_bytes());
        out.extend_from_slice(&self.height.to_be_bytes());
        out.extend_from_slice(&self.width.to_be_bytes());
        out.extend_from_slice(&[0, 8, 0, 3, 0, 0, 0, 0]);
        let resources = out.len();
        out.extend_from_slice(&[0; 4]);
        if let Some(dpi) = self.dpi {
            let fixed = (dpi * 65536.).round();
            if !(1.0..=u32::MAX as f64).contains(&fixed) {
                return Err("Unsupported PSD print resolution".into());
            }
            out.extend_from_slice(b"8BIM\x03\xed\0\0\0\0\0\x10");
            for _ in 0..2 {
                out.extend_from_slice(&(fixed as u32).to_be_bytes());
                out.extend_from_slice(&[0, 1, 0, 1]);
            }
        }
        section(&mut out, resources);
        let masks = out.len();
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&(count as u16).to_be_bytes());
        for stroke in &self.strokes {
            if stroke.name.is_empty() || stroke.name.len() > 128 || stroke.name.contains('\0') {
                return Err("Invalid PSD layer name".into());
            }
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&self.height.to_be_bytes());
            out.extend_from_slice(&self.width.to_be_bytes());
            out.extend_from_slice(&4u16.to_be_bytes());
            for c in [-1i16, 0, 1, 2] {
                out.extend_from_slice(&c.to_be_bytes());
                out.extend_from_slice(&((size / 4 + 2) as u32).to_be_bytes());
            }
            out.extend_from_slice(b"8BIM");
            out.extend_from_slice(match stroke.blend {
                Blend::Normal => b"norm",
                Blend::Multiply => b"mul ",
                Blend::Screen => b"scrn",
                Blend::Darken => b"dark",
                Blend::Lighten => b"lite",
            });
            out.extend_from_slice(&[
                (stroke.opacity * 255.).round() as u8,
                0,
                if stroke.hidden { 2 } else { 0 },
                0,
            ]);
            let extra = out.len();
            out.extend_from_slice(&[0; 12]);
            let n = stroke.name.chars().count();
            out.push(n as u8);
            out.extend(stroke.name.chars().map(|c| {
                if c.is_ascii_graphic() || c == ' ' {
                    c as u8
                } else {
                    b'?'
                }
            }));
            out.resize(out.len() + 3 - n % 4, 0);
            out.extend_from_slice(b"8BIMluni");
            let utf = stroke.name.encode_utf16();
            let units = utf.clone().count() as u32;
            out.extend_from_slice(&(4 + units * 2).to_be_bytes());
            out.extend_from_slice(&units.to_be_bytes());
            for unit in utf {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            section(&mut out, extra);
        }
        for i in 0..count {
            let rgba = self.layer_pixels(i);
            if rgba.len() != size {
                return Err("Invalid PSD layer pixel length".into());
            }
            for c in [3, 0, 1, 2] {
                out.extend_from_slice(&[0; 2]);
                out.extend(rgba.chunks_exact(4).map(|p| p[c]));
            }
        }
        section(&mut out, masks + 4);
        out.extend_from_slice(&[0; 4]);
        section(&mut out, masks);
        out.extend_from_slice(&[0; 2]);
        for c in 0..3 {
            out.extend(self.pixels.chunks_exact(4).map(|p| p[c]));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Drawing {
        let mut d = Drawing::new(3, 2).unwrap();
        d.dpi = Some(300.);
        for (i, blend) in [
            Blend::Normal,
            Blend::Multiply,
            Blend::Screen,
            Blend::Darken,
            Blend::Lighten,
        ]
        .into_iter()
        .enumerate()
        {
            d.add_raster(
                format!("色 🟠 {i}"),
                [10 + i as u8, 87, 251, 0, 200, 63, 10, 90, 4, 13, 27, 255].repeat(2),
            )
            .unwrap();
            d.set_layer_style(i, (191 + i) as f32 / 255., blend)
                .unwrap();
        }
        d.toggle_layer(2).unwrap();
        d
    }

    #[test]
    fn preserves_straight_rgba_unicode_order_styles_and_resolution() {
        let d = fixture();
        let data = d.encode_psd().unwrap();
        let mut copy = Drawing::decode_psd(&data).unwrap();
        assert_eq!(copy.layer_count(), d.layer_count());
        assert_eq!(copy.dpi, d.dpi);
        assert_eq!(copy.pixels(), d.pixels());
        assert!(!copy.can_undo());
        for i in 0..d.layer_count() {
            assert!(copy.is_raster(i));
            assert_eq!(copy.layer_pixels(i), d.layer_pixels(i));
            assert_eq!(copy.layer_name(i), d.layer_name(i));
            assert_eq!(copy.layer_opacity(i), d.layer_opacity(i));
            assert_eq!(copy.layer_visible(i), d.layer_visible(i));
            assert_eq!(copy.layer_blend(i), d.layer_blend(i));
        }
        copy.toggle_layer(2).unwrap();
        assert_ne!(copy.pixels(), d.pixels());
        assert!(copy.undo());
        assert_eq!(copy.encode_psd().unwrap(), data);
    }

    #[test]
    fn ink_export_leaves_original_vector_editable() {
        let mut d = Drawing::new(32, 24).unwrap();
        assert!(d.encode_psd().is_err());
        d.begin(5., 6., 1.);
        d.push(25., 18., 0.2);
        assert!(d.encode_psd().is_err());
        assert!(d.end());
        let copy = Drawing::decode_psd(&d.encode_psd().unwrap()).unwrap();
        assert!(copy.is_raster(0));
        assert!(!d.is_raster(0));
        assert_eq!(copy.layer_pixels(0), d.layer_pixels(0));
        assert_eq!(copy.pixels(), d.pixels());
        assert!(d.undo());
    }

    #[test]
    fn channel_lengths_rle_and_zip_are_strictly_bounded() {
        let zip = [
            0, 2, 120, 156, 99, 254, 207, 162, 195, 37, 6, 0, 5, 209, 1, 83,
        ];
        let predicted = [
            0, 3, 120, 156, 99, 254, 195, 170, 115, 143, 7, 0, 7, 100, 2, 27,
        ];
        for data in [zip, predicted] {
            assert_eq!(
                planes(Reader(&data), 3, 2).unwrap(),
                [3, 255, 4, 44, 10, 22]
            );
            assert!(planes(Reader(&data), 2, 2).is_err());
            assert!(planes(Reader(&data[..15]), 3, 2).is_err());
            assert!(planes(Reader(&data), 4, 2).is_err());
            let mut trailing = data.to_vec();
            trailing.push(0);
            assert!(planes(Reader(&trailing), 3, 2).is_err());
        }
        assert_eq!(
            planes(Reader(&[0, 1, 0, 2, 0, 5, 254, 55, 128, 2, 1, 2, 3]), 3, 2).unwrap(),
            [55, 55, 55, 1, 2, 3]
        );
        for bad in [
            &[0, 1, 0, 2, 253, 0][..],
            &[0, 1, 0, 2, 255, 0],
            &[0, 1, 0, 1, 254],
            &[0, 1, 0, 3, 2, 1, 2],
            &[0, 0, 1, 2],
            &[],
        ] {
            assert!(planes(Reader(bad), 3, 1).is_err());
        }
        assert!(planes(Reader(&[]), 0, 0).unwrap().is_empty());
    }

    #[test]
    fn rejects_truncation_oversized_layers_groups_and_duplicate_channels() {
        let mut d = Drawing::new(2, 1).unwrap();
        d.add_raster("Layer".into(), vec![255; 8]).unwrap();
        let bytes = d.encode_psd().unwrap();
        for n in 0..bytes.len() {
            assert!(
                Drawing::decode_psd(&bytes[..n]).is_err(),
                "truncated at {n}"
            );
        }
        let mut hostile = bytes.clone();
        hostile[14..22].fill(255);
        assert!(Drawing::decode_psd(&hostile).is_err());
        assert!(budget(1024, 768, 3).is_err());
        assert!(budget(8192, 8192, MAX_STROKES).is_err());
        let mut duplicate = bytes.clone();
        // Header + resource lengths + layer block lengths + count + bounds + channel count.
        let first_id = 26 + 8 + 8 + 2 + 16 + 2;
        duplicate[first_id..first_id + 2].fill(0);
        assert!(Drawing::decode_psd(&duplicate)
            .err()
            .unwrap()
            .contains("Duplicate"));
        for tag in [b"lsct", b"vmsk", b"TySh", b"lfx2", b"SoLd"] {
            let mut unsupported = bytes.clone();
            let pos = bytes.windows(8).position(|x| x == b"8BIMluni").unwrap();
            unsupported[pos + 4..pos + 8].copy_from_slice(tag);
            assert!(Drawing::decode_psd(&unsupported).is_err());
        }
    }
}
