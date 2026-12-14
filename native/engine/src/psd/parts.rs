//! Grouped PSD stacks can exceed the single Drawing raster budget, so each pixel
//! layer is edited as its own Drawing and spliced back into a copy of the file.
use super::{planes, record, resources, Layer, Reader, INVALID, LIMIT, UNSUPPORTED};
use crate::{Blend, Drawing, Stroke, MAX_RASTER, MAX_STROKES};
use sha2::{Digest, Sha256};

// Checked from record bounds before any channel is decoded.
const MAX_STACK: usize = 64 * 1024 * 1024;
// Raw channels of a full stack and preview, plus record and RLE row overhead.
const MAX_FILE: usize = 80 * 1024 * 1024;
const STACK: &str = "PSD layers exceed the 64 MiB decoded stack budget";
const UNBALANCED: &str = "Unbalanced PSD layer groups";

/// One layer record, bottom first. `section` is the PSD lsct code: 0 pixel layer,
/// 1 open folder, 2 closed folder, 3 the end marker below a folder's children.
#[derive(Debug)]
pub struct PsdPart {
    pub name: String,
    pub section: u32,
    pub parent: Option<usize>,
    pub hidden: bool,
    pub opacity: u8,
    pub bounds: [u32; 4],
}

struct Stack<'a> {
    bytes: &'a [u8],
    width: usize,
    height: usize,
    channels: usize,
    dpi: Option<f64>,
    layers: Vec<Layer>,
    parents: Vec<Option<usize>>,
    records: Vec<usize>,
    data: Vec<usize>,
    masks: usize,
    info: usize,
    info_size: usize,
    used: usize,
    composite: usize,
}

// Sub-readers borrow the file, so a position is the distance from its start.
fn offset(bytes: &[u8], at: &Reader) -> usize {
    at.0.as_ptr() as usize - bytes.as_ptr() as usize
}

fn parse(bytes: &[u8]) -> Result<Stack<'_>, String> {
    if bytes.len() > MAX_FILE {
        return Err("PSD file exceeds 80 MiB".into());
    }
    let mut file = Reader(bytes);
    file.expect(b"8BPS")?;
    if file.word()? != 1 {
        return Err("Only PSD version 1 is supported".into());
    }
    file.expect(&[0; 6])?;
    let channels = file.word()? as usize;
    let height = file.size()?;
    let width = file.size()?;
    if !(3..=4).contains(&channels) || file.word()? != 8 || file.word()? != 3 || file.size()? != 0 {
        return Err(UNSUPPORTED.into());
    }
    if !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || width * height * 4 > MAX_RASTER
    {
        return Err(LIMIT.into());
    }
    let (dpi, thumbnail) = resources(file.block()?)?;
    if thumbnail {
        return Err("Cannot refresh embedded PSD thumbnails in a layered copy".into());
    }
    let masks = offset(bytes, &file);
    let mut tail = file.block()?;
    let mut info = tail.block()?;
    let info_size = info.0.len();
    let start = offset(bytes, &info);
    let count = info.word()? as i16;
    if !(1..=MAX_STROKES as i16).contains(&count) {
        return Err("PSD merged transparency or layer count is unsupported".into());
    }
    let mut layers = Vec::with_capacity(count as usize);
    let mut records = Vec::with_capacity(count as usize);
    let mut stack = 0;
    for _ in 0..count {
        records.push(offset(bytes, &info));
        let layer = record(&mut info, width, height)?;
        stack += layer.width * layer.height * 4;
        if stack > MAX_STACK {
            return Err(STACK.into());
        }
        // `record` refuses duplicate ids and missing RGB, so four entries are exactly
        // A, R, G and B in any order; every later step places planes by id.
        if layer.channels.len() != 4 {
            return Err("PSD layers must store transparency, red, green and blue channels".into());
        }
        if layer.blend != Blend::Normal {
            return Err("Layered PSD copies support normal blending only".into());
        }
        // Only such folders composite the same as the flat stack.
        if layer.section.is_some()
            && (layer.width * layer.height != 0 || layer.hidden || layer.opacity != 1.)
        {
            return Err("PSD folders must be visible, opaque and empty".into());
        }
        layers.push(layer);
    }
    let mut parents = vec![None; layers.len()];
    let mut open = Vec::new();
    for i in (0..layers.len()).rev() {
        parents[i] = open.last().copied();
        match layers[i].section {
            Some(1 | 2) => open.push(i),
            Some(_) => {
                open.pop().ok_or(UNBALANCED)?;
            }
            None => {}
        }
    }
    if !open.is_empty() {
        return Err(UNBALANCED.into());
    }
    let mut data = Vec::with_capacity(layers.len());
    for layer in &layers {
        data.push(offset(bytes, &info));
        for &(_, size) in &layer.channels {
            planes(Reader(info.take(size)?), layer.width, layer.height)?;
        }
    }
    let used = offset(bytes, &info);
    let n = used - start;
    if !info.0.is_empty()
        && (info.0.iter().any(|&v| v != 0)
            || ![n.next_multiple_of(2), n.next_multiple_of(4)].contains(&info_size))
    {
        return Err(INVALID.into());
    }
    if !tail.0.is_empty() && (tail.size()? != 0 || !tail.0.is_empty()) {
        return Err("PSD global masks or additional document layers are unsupported".into());
    }
    let composite = offset(bytes, &file);
    let preview = planes(file, width, height * channels)?;
    // A constant opaque fourth channel is all the regenerated preview can reproduce.
    if preview[3 * width * height..].iter().any(|&v| v != 255) {
        return Err("PSD extra alpha or spot channels are unsupported".into());
    }
    Ok(Stack {
        bytes,
        width,
        height,
        channels,
        dpi,
        layers,
        parents,
        records,
        data,
        masks,
        info: start,
        info_size,
        used,
        composite,
    })
}

impl Stack<'_> {
    fn pixel_layer(&self, index: usize) -> Result<&Layer, String> {
        self.layers
            .get(index)
            .filter(|l| l.section.is_none())
            .ok_or_else(|| "Choose a PSD pixel layer".into())
    }

    // A project may be reopened against a newer file or a different same-named layer.
    fn source_id(&self, index: usize, isolated: bool) -> String {
        let digest = Sha256::new()
            .chain_update(b"crossdraw-psd-part-v1")
            .chain_update([isolated as u8])
            .chain_update((index as u32).to_be_bytes())
            .chain_update(self.bytes)
            .finalize();
        uuid::Builder::from_custom_bytes(digest[..16].try_into().unwrap())
            .into_uuid()
            .to_string()
    }

    fn read_pixels(&self, index: usize, rgba: &mut [u8]) -> Result<(), String> {
        let layer = &self.layers[index];
        let mut data = Reader(&self.bytes[self.data[index]..]);
        for &(id, size) in &layer.channels {
            let plane = planes(Reader(data.take(size)?), layer.width, layer.height)?;
            for (y, row) in plane.chunks_exact(layer.width.max(1)).enumerate() {
                let start = 4 * ((layer.top + y) * self.width + layer.left);
                for (x, &value) in row.iter().enumerate() {
                    rgba[start + 4 * x + id] = value;
                }
            }
        }
        Ok(())
    }
}

// PackBits as `unpack_row` reads it.
fn pack(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let run = row[i..]
            .iter()
            .take(128)
            .take_while(|&&v| v == row[i])
            .count();
        if run > 1 {
            out.extend_from_slice(&[(257 - run) as u8, row[i]]);
            i += run;
            continue;
        }
        let start = i;
        while i < row.len() && i - start < 128 && row.get(i + 1) != Some(&row[i]) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

fn rle(out: &mut Vec<u8>, rows: usize, mut row: impl FnMut(usize, &mut Vec<u8>)) {
    out.extend_from_slice(&[0, 1]);
    let table = out.len();
    out.resize(table + rows * 2, 0);
    let mut line = Vec::new();
    for y in 0..rows {
        line.clear();
        row(y, &mut line);
        let start = out.len();
        pack(&line, out);
        let n = (out.len() - start) as u16;
        out[table + 2 * y..][..2].copy_from_slice(&n.to_be_bytes());
    }
}

impl Drawing {
    pub fn psd_parts(bytes: &[u8]) -> Result<Vec<PsdPart>, String> {
        let stack = parse(bytes)?;
        Ok(stack
            .layers
            .iter()
            .zip(&stack.parents)
            .map(|(l, &parent)| PsdPart {
                name: l.name.clone(),
                section: l.section.unwrap_or(0),
                parent,
                hidden: l.hidden,
                opacity: (l.opacity * 255.).round() as u8,
                bounds: [l.left, l.top, l.left + l.width, l.top + l.height].map(|v| v as u32),
            })
            .collect())
    }

    pub fn decode_psd_part(bytes: &[u8], index: usize) -> Result<Self, String> {
        Self::extract_part(bytes, index, false)
    }

    // The interactive canvas should stop at the writable bounds and show hidden pixels.
    pub fn decode_psd_region(bytes: &[u8], index: usize) -> Result<Self, String> {
        Self::extract_part(bytes, index, true)
    }

    fn extract_part(bytes: &[u8], index: usize, isolated: bool) -> Result<Self, String> {
        let stack = parse(bytes)?;
        let layer = stack.pixel_layer(index)?;
        let (w, h) = if isolated {
            (layer.width, layer.height)
        } else {
            (stack.width, stack.height)
        };
        let mut drawing = Self::new(w as u32, h as u32)?;
        drawing.dpi = stack.dpi;
        let mut rgba = vec![0; stack.width * stack.height * 4];
        stack.read_pixels(index, &mut rgba)?;
        if isolated && (w, h) != (stack.width, stack.height) {
            for y in 0..h {
                let at = 4 * ((layer.top + y) * stack.width + layer.left);
                rgba.copy_within(at..at + 4 * w, 4 * y * w);
            }
            rgba.truncate(4 * w * h);
        }
        let mut stroke = Stroke::raster(layer.name.clone(), rgba);
        stroke.id = stack.source_id(index, isolated);
        if !isolated {
            stroke.hidden = layer.hidden;
            stroke.opacity = layer.opacity;
        }
        drawing.strokes.push(stroke);
        drawing.replay();
        Ok(drawing)
    }

    pub fn encode_psd_part(&self, original: &[u8], index: usize) -> Result<Vec<u8>, String> {
        self.replace_part(original, index, false)
    }

    pub fn encode_psd_region(&self, original: &[u8], index: usize) -> Result<Vec<u8>, String> {
        self.replace_part(original, index, true)
    }

    fn replace_part(
        &self,
        original: &[u8],
        index: usize,
        isolated: bool,
    ) -> Result<Vec<u8>, String> {
        let stack = parse(original)?;
        let layer = stack.pixel_layer(index)?;
        let (w, h) = (stack.width, stack.height);
        if self.has_pending() {
            return Err("Finish the stroke before saving PSD".into());
        }
        let [stroke] = &self.strokes[..] else {
            return Err("Save exactly one PSD layer".into());
        };
        let (width, height, hidden, opacity) = if isolated {
            (layer.width, layer.height, false, 1.)
        } else {
            (w, h, layer.hidden, layer.opacity)
        };
        let rgba = match &stroke.raster {
            Some(rgba) if stroke.effects.is_empty() && rgba.len() == width * height * 4 => rgba,
            _ => return Err("Save a plain pixel layer without adjustments".into()),
        };
        if self.width as usize != width
            || self.height as usize != height
            || self.dpi != stack.dpi
            || self.animation.is_some()
            || !self.cels.is_empty()
        {
            return Err("Keep the PSD canvas size and resolution without animation".into());
        }
        // These record bytes are copied unchanged.
        if stroke.name != layer.name
            || stroke.hidden != hidden
            || stroke.opacity != opacity
            || stroke.blend != Blend::Normal
        {
            return Err(
                "PSD layer name, visibility, opacity or blend changes cannot be saved".into(),
            );
        }
        if stroke.id != stack.source_id(index, isolated) {
            return Err("Choose the original PSD file and layer used for this edit".into());
        }
        let expanded;
        let (stroke, rgba) = if isolated && (w, h) != (width, height) {
            let mut full = vec![0; w * h * 4];
            for (y, row) in rgba.chunks_exact(4 * width).enumerate() {
                let at = 4 * ((layer.top + y) * w + layer.left);
                full[at..at + row.len()].copy_from_slice(row);
            }
            expanded = Stroke::raster(String::new(), full);
            (&expanded, expanded.raster.as_ref().unwrap())
        } else {
            (stroke, rgba)
        };
        let mut scratch = vec![0; w * h * 4];
        stack.read_pixels(index, &mut scratch)?;
        if rgba == &scratch {
            return Ok(original.to_vec());
        }
        let inside = |i: usize| {
            (layer.left..layer.left + layer.width).contains(&(i % w))
                && (layer.top..layer.top + layer.height).contains(&(i / w))
        };
        if rgba
            .chunks_exact(4)
            .enumerate()
            .any(|(i, p)| !inside(i) && p.iter().any(|&v| v != 0))
        {
            return Err("Edits outside the original PSD layer bounds cannot be saved".into());
        }
        let mut fresh = Vec::new();
        let mut lengths = Vec::with_capacity(4);
        for &(id, _) in &layer.channels {
            let start = fresh.len();
            rle(&mut fresh, layer.height, |y, line| {
                let at = 4 * ((layer.top + y) * w + layer.left);
                line.extend(
                    rgba[at..at + 4 * layer.width]
                        .chunks_exact(4)
                        .map(|p| p[id]),
                );
            });
            lengths.push((fresh.len() - start) as u32);
        }
        let mut preview = vec![255; w * h * 4];
        let mut other = Stroke::raster(String::new(), scratch);
        for (i, l) in stack.layers.iter().enumerate() {
            if l.section.is_some() || l.hidden || l.width == 0 || l.height == 0 {
                continue;
            }
            let clip = [l.left, l.top, l.left + l.width, l.top + l.height];
            let src = if i == index {
                stroke
            } else {
                // Every channel inside the clip is replaced, so adjacent layers can reuse memory.
                stack.read_pixels(i, other.raster.as_mut().unwrap())?;
                &other
            };
            src.composite(&mut preview, w as u32, clip, l.opacity);
        }
        let b = stack.bytes;
        let old: usize = layer.channels.iter().map(|c| c.1).sum();
        let used = stack.used - stack.info - old + fresh.len();
        let align = [4, 2, 1]
            .into_iter()
            .find(|a| stack.info_size % a == 0)
            .unwrap();
        let info_size = used.next_multiple_of(align);
        let tail = &b[stack.info + stack.info_size..stack.composite];
        let masks = u32::try_from(4 + info_size + tail.len()).map_err(|_| LIMIT)?;
        let mut out = Vec::with_capacity(b.len() + fresh.len() + w * h * stack.channels / 2);
        out.extend_from_slice(&b[..stack.masks]);
        out.extend_from_slice(&masks.to_be_bytes());
        out.extend_from_slice(&(info_size as u32).to_be_bytes());
        let info = out.len();
        out.extend_from_slice(&b[stack.info..stack.data[index]]);
        // Each channel entry is a 2-byte id and a 4-byte length after bounds and count.
        let fields = info + stack.records[index] - stack.info + 18;
        for (k, n) in lengths.iter().enumerate() {
            out[fields + 6 * k + 2..][..4].copy_from_slice(&n.to_be_bytes());
        }
        out.extend_from_slice(&fresh);
        out.extend_from_slice(&b[stack.data[index] + old..stack.used]);
        out.resize(info + info_size, 0);
        out.extend_from_slice(tail);
        rle(&mut out, h * stack.channels, |y, line| match y / h {
            3 => line.resize(w, 255),
            c => line.extend(
                preview[4 * w * (y % h)..][..4 * w]
                    .chunks_exact(4)
                    .map(|p| p[c]),
            ),
        });
        // A copy this workflow cannot reopen must never reach disk.
        parse(&out)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::section as close;
    use super::*;

    const W: usize = 5;
    const H: usize = 4;
    // Header, color mode length, resource length, 42 resource bytes, two section lengths.
    const COUNT: usize = 26 + 4 + 4 + 42 + 8;
    const FULL: [usize; 4] = [0, 0, W, H];
    const NONE: [usize; 4] = [0; 4];

    type Spec = (&'static str, Option<u32>, [usize; 4]);

    // Mirrors the ibisPaint sample: two layers, end marker, a layer, then its folder.
    const SAMPLE: [Spec; 5] = [
        ("背景", None, FULL),
        ("レイヤー 1", None, FULL),
        ("", Some(3), NONE),
        ("レイヤー 2", None, [1, 1, 4, 3]),
        ("フォルダ 1", Some(1), NONE),
    ];

    // Includes zero alpha under nonzero color, which must survive unchanged.
    fn paint(i: usize, x: usize, y: usize) -> [u8; 4] {
        [
            (i * 50 + x * 9) as u8,
            (y * 31) as u8,
            (200 - i * 7) as u8,
            ((x + 2 * y + i) * 53 % 256) as u8,
        ]
    }

    // PSD channel id, RGBA index, and whether the plane is stored raw instead of RLE.
    type Channel = (i16, usize, bool);
    const ORDER: [Channel; 4] = [(-1, 3, false), (0, 0, false), (1, 1, false), (2, 2, false)];

    fn build(w: usize, h: usize, specs: &[Spec], pixels: bool) -> Vec<u8> {
        build_with(w, h, specs, pixels, &ORDER)
    }

    fn build_with(w: usize, h: usize, specs: &[Spec], pixels: bool, order: &[Channel]) -> Vec<u8> {
        let mut out = b"8BPS\0\x01\0\0\0\0\0\0\0\x04".to_vec();
        out.extend_from_slice(&(h as u32).to_be_bytes());
        out.extend_from_slice(&(w as u32).to_be_bytes());
        out.extend_from_slice(&[0, 8, 0, 3, 0, 0, 0, 0, 0, 0, 0, 42]);
        // The sample's 350 dpi and active layer resources.
        out.extend_from_slice(
            b"8BIM\x03\xed\0\0\0\0\0\x10\x01\x5e\0\0\0\x01\0\x02\x01\x5e\0\0\0\x01\0\x02",
        );
        out.extend_from_slice(b"8BIM\x04\x00\0\0\0\0\0\x02\0\x03");
        let masks = out.len();
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&(specs.len() as u16).to_be_bytes());
        let mut data = Vec::new();
        for (i, &(name, section, [l, t, r, b])) in specs.iter().enumerate() {
            for v in [t, l, b, r] {
                out.extend_from_slice(&(v as u32).to_be_bytes());
            }
            out.extend_from_slice(&(order.len() as u16).to_be_bytes());
            for &(id, c, raw) in order {
                let start = data.len();
                // Empty records omit even the compression word, as ibisPaint does.
                if pixels && r > l && b > t && raw {
                    data.extend_from_slice(&[0, 0]);
                    for y in t..b {
                        data.extend((l..r).map(|x| paint(i, x, y)[c]));
                    }
                } else if pixels && r > l && b > t {
                    rle(&mut data, b - t, |y, line| {
                        line.extend((l..r).map(|x| paint(i, x, t + y)[c]))
                    });
                }
                out.extend_from_slice(&id.to_be_bytes());
                out.extend_from_slice(&((data.len() - start) as u32).to_be_bytes());
            }
            out.extend_from_slice(b"8BIMnorm\xff\0\x08\0");
            let extra = out.len();
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 40]);
            for _ in 0..10 {
                out.extend_from_slice(&[0, 0, 255, 255]);
            }
            let n = name.chars().count();
            out.push(n as u8);
            out.extend(
                name.chars()
                    .map(|c| if c.is_ascii() { c as u8 } else { b'?' }),
            );
            out.resize(out.len() + (n + 1).next_multiple_of(4) - (n + 1), 0);
            if n > 0 {
                let units: Vec<u16> = name.encode_utf16().collect();
                out.extend_from_slice(b"8BIMluni");
                out.extend_from_slice(&(4 + 2 * units.len() as u32).to_be_bytes());
                out.extend_from_slice(&(units.len() as u32).to_be_bytes());
                for unit in units {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
            }
            if let Some(kind) = section {
                out.extend_from_slice(b"8BIMlsct\0\0\0\x04");
                out.extend_from_slice(&kind.to_be_bytes());
            }
            close(&mut out, extra);
        }
        out.extend_from_slice(&data);
        if (out.len() - masks - 8) % 2 == 1 {
            out.push(0);
        }
        close(&mut out, masks + 4);
        out.extend_from_slice(&[0; 4]);
        close(&mut out, masks);
        if pixels {
            out.extend_from_slice(&[0, 0]);
            out.resize(out.len() + w * h * 4, 255);
        }
        out
    }

    // Opacity byte of record k; its flags are two bytes later.
    fn style(bytes: &[u8], k: usize) -> usize {
        let mut hits = bytes
            .windows(8)
            .enumerate()
            .filter(|(_, x)| x == b"8BIMnorm");
        hits.nth(k).unwrap().0 + 8
    }

    fn last(bytes: &[u8], tag: &[u8]) -> usize {
        bytes.windows(4).rposition(|x| x == tag).unwrap()
    }

    #[test]
    fn packbits_round_trips_through_the_reader() {
        let rows: [Vec<u8>; 5] = [
            vec![7; 300],
            (0..300).map(|v| v as u8).collect(),
            vec![1, 1, 2, 3, 3, 3, 4],
            vec![9],
            Vec::new(),
        ];
        for row in rows {
            let mut data = Vec::new();
            rle(&mut data, 2, |_, line| line.extend_from_slice(&row));
            assert_eq!(
                planes(Reader(&data), row.len(), 2).unwrap(),
                [row.clone(), row].concat()
            );
        }
    }

    #[test]
    fn lists_sample_shaped_groups_and_extracts_unicode_layers() {
        let psd = build(W, H, &SAMPLE, true);
        assert!(Drawing::decode_psd(&psd).err().unwrap().contains("groups"));
        let parts = Drawing::psd_parts(&psd).unwrap();
        let sections: Vec<_> = parts.iter().map(|p| p.section).collect();
        assert_eq!(sections, [0, 0, 3, 0, 1]);
        let parents: Vec<_> = parts.iter().map(|p| p.parent).collect();
        assert_eq!(parents, [None, None, Some(4), Some(4), None]);
        assert_eq!(parts[2].name, "");
        assert_eq!(parts[4].name, "フォルダ 1");
        assert_eq!(parts[3].bounds, [1, 1, 4, 3]);
        assert_eq!(parts[0].opacity, 255);
        for i in [0, 1, 3] {
            let d = Drawing::decode_psd_part(&psd, i).unwrap();
            assert_eq!(d.layer_count(), 1);
            assert_eq!(d.layer_name(0), Some(SAMPLE[i].0));
            assert_eq!(d.dpi, Some(350.));
            let [l, t, r, b] = SAMPLE[i].2;
            for (p, px) in d.layer_pixels(0).chunks_exact(4).enumerate() {
                let (x, y) = (p % W, p / W);
                let inside = (l..r).contains(&x) && (t..b).contains(&y);
                let want = if inside { paint(i, x, y) } else { [0; 4] };
                assert_eq!(px, &want[..]);
            }
        }
        for i in [2, 4, 5] {
            assert!(Drawing::decode_psd_part(&psd, i).is_err());
        }
        let nested: [Spec; 5] = [
            ("", Some(3), NONE),
            ("", Some(3), NONE),
            ("a", None, FULL),
            ("inner", Some(2), NONE),
            ("outer", Some(1), NONE),
        ];
        let parts = Drawing::psd_parts(&build(W, H, &nested, true)).unwrap();
        let parents: Vec<_> = parts.iter().map(|p| p.parent).collect();
        assert_eq!(parents, [Some(4), Some(3), Some(3), Some(4), None]);
    }

    #[test]
    fn saving_splices_one_layer_and_regenerates_the_native_preview() {
        let mut psd = build(W, H, &SAMPLE, true);
        let s = style(&psd, 0);
        psd[s] = 128;
        let s = style(&psd, 1);
        psd[s + 2] |= 2;
        let composite = psd.len() - (2 + W * H * 4);
        let mut d = Drawing::decode_psd_part(&psd, 3).unwrap();
        let same = d.encode_psd_part(&psd, 3).unwrap();
        assert_eq!(same[..composite], psd[..composite]);

        let raster = d.strokes[0].raster.as_mut().unwrap();
        raster[4 * (2 * W + 3)..][..4].copy_from_slice(&[1, 2, 3, 4]);
        raster[4 * (W + 1)..][..4].fill(0);
        d.replay();
        let out = d.encode_psd_part(&psd, 3).unwrap();
        let (before, after) = (parse(&psd).unwrap(), parse(&out).unwrap());
        assert_eq!(out[..COUNT - 8], psd[..COUNT - 8]);
        assert_eq!(
            u32::from_be_bytes(out[COUNT - 8..COUNT - 4].try_into().unwrap()) as usize,
            after.composite - (COUNT - 4)
        );
        assert_eq!(
            u32::from_be_bytes(out[COUNT - 4..COUNT].try_into().unwrap()) as usize,
            after.info_size
        );
        let fields = before.records[3] + 18;
        assert_eq!(out[COUNT..fields], psd[COUNT..fields]);
        assert_eq!(after.data[3], before.data[3]);
        assert_eq!(
            out[fields + 24..after.data[3]],
            psd[fields + 24..before.data[3]]
        );
        assert_eq!(
            Drawing::decode_psd_part(&out, 3).unwrap().layer_pixels(0),
            d.layer_pixels(0)
        );
        for i in [0, 1] {
            let old = Drawing::decode_psd_part(&psd, i).unwrap();
            let new = Drawing::decode_psd_part(&out, i).unwrap();
            assert_eq!(new.layer_pixels(0), old.layer_pixels(0));
            assert_eq!(new.layer_opacity(0), old.layer_opacity(0));
            assert_eq!(new.layer_visible(0), old.layer_visible(0));
        }

        let preview = planes(Reader(&out[after.composite..]), W, H * 4).unwrap();
        let mut native = Drawing::new(W as u32, H as u32).unwrap();
        for i in [0, 1, 3] {
            let part = Drawing::decode_psd_part(&out, i).unwrap();
            native.add_raster("x".into(), part.layer_pixels(0)).unwrap();
        }
        native
            .set_layer_style(0, 128. / 255., Blend::Normal)
            .unwrap();
        native.toggle_layer(1).unwrap();
        for (p, px) in native.pixels().chunks_exact(4).enumerate() {
            for c in 0..3 {
                assert_eq!(preview[c * W * H + p], px[c]);
            }
            assert_eq!(preview[3 * W * H + p], 255);
        }
    }

    #[test]
    fn binds_extractions_to_the_source_and_record_across_project_reopen() {
        let psd = build(W, H, &[("same", None, FULL); 2], true);
        let layer = Drawing::decode_psd_part(&psd, 0).unwrap();
        let reopened = Drawing::decode(&layer.encode().unwrap()).unwrap();
        assert!(reopened.encode_psd_part(&psd, 1).is_err());
        let mut stale = psd.clone();
        let end = parse(&psd).unwrap().data[1];
        stale[end - 1] ^= 1;
        assert!(Drawing::decode_psd_part(&stale, 0).is_ok());
        assert!(reopened.encode_psd_part(&stale, 0).is_err());
        assert_eq!(reopened.encode_psd_part(&psd, 0).unwrap(), psd);
        let empty = build(W, H, &[("empty", None, NONE)], true);
        let d = Drawing::decode_psd_part(&empty, 0).unwrap();
        assert_eq!(d.encode_psd_part(&empty, 0).unwrap(), empty);
    }

    #[test]
    fn isolation_limits_strokes_to_the_record_and_preserves_style() {
        for hidden in [false, true] {
            let mut psd = build(W, H, &SAMPLE, true);
            let at = style(&psd, 3);
            psd[at] = 153;
            if hidden {
                psd[at + 2] |= 2;
            }
            let mut d = Drawing::decode_psd_region(&psd, 3).unwrap();
            assert_eq!((d.width, d.height), (3, 2));
            assert_eq!(&d.layer_pixels(0)[..4], &paint(3, 1, 1));
            assert_eq!(d.layer_visible(0), Some(true));
            assert_eq!(d.layer_opacity(0), Some(1.));
            assert_eq!(d.encode_psd_region(&psd, 3).unwrap(), psd);
            d.strokes[0].raster.as_mut().unwrap()[..4].copy_from_slice(&[0, 255, 0, 255]);
            d.replay();
            let edited = d.encode_psd_region(&psd, 3).unwrap();
            let layer = Drawing::decode_psd_part(&edited, 3).unwrap();
            assert_eq!(layer.layer_visible(0), Some(!hidden));
            assert_eq!(layer.layer_opacity(0), Some(0.6));
            assert_eq!(
                &layer.layer_pixels(0)[4 * (W + 1)..][..4],
                &[0, 255, 0, 255]
            );
            let preview = planes(
                Reader(&edited[parse(&edited).unwrap().composite..]),
                W,
                H * 4,
            )
            .unwrap();
            let mut composite = Drawing::new(W as u32, H as u32).unwrap();
            for i in [0, 1, 3] {
                let source = Drawing::decode_psd_part(&edited, i).unwrap();
                composite.strokes.extend(source.strokes);
            }
            composite.replay();
            for (p, px) in composite.pixels().chunks_exact(4).enumerate() {
                for c in 0..3 {
                    assert_eq!(preview[c * W * H + p], px[c]);
                }
            }
        }
    }

    #[test]
    fn refuses_stale_thumbnails_before_editing() {
        let mut psd = build(W, H, &SAMPLE, true);
        psd[66..68].copy_from_slice(&1036u16.to_be_bytes());
        assert!(Drawing::psd_parts(&psd).unwrap_err().contains("thumbnail"));
    }

    #[test]
    fn rejects_edits_the_copy_cannot_hold() {
        let psd = build(W, H, &SAMPLE, true);
        let part = || Drawing::decode_psd_part(&psd, 3).unwrap();
        assert!(part().encode_psd_part(&psd, 1).is_err());
        assert!(part().encode_psd_part(&psd, 2).is_err());
        assert!(part().encode_psd_part(&psd, 9).is_err());
        let mut outside = part();
        outside.strokes[0].raster.as_mut().unwrap()[3] = 1;
        assert!(outside
            .encode_psd_part(&psd, 3)
            .unwrap_err()
            .contains("bounds"));
        let mut renamed = part();
        renamed.rename_layer(0, "other".into()).unwrap();
        let mut faded = part();
        faded.set_layer_style(0, 0.5, Blend::Normal).unwrap();
        let mut multiply = part();
        multiply.set_layer_style(0, 1., Blend::Multiply).unwrap();
        let mut hidden = part();
        hidden.toggle_layer(0).unwrap();
        let mut extra = part();
        extra.new_raster().unwrap();
        let mut dpi = part();
        dpi.dpi = Some(72.);
        let wider = Drawing::decode_psd_part(&build(W + 1, H, &SAMPLE, true), 3).unwrap();
        for d in [renamed, faded, multiply, hidden, extra, dpi, wider] {
            assert!(d.encode_psd_part(&psd, 3).is_err());
        }
    }

    #[test]
    fn rejects_malformed_and_unsupported_structures() {
        let psd = build(W, H, &SAMPLE, true);
        for n in 0..psd.len() {
            assert!(Drawing::psd_parts(&psd[..n]).is_err(), "truncated at {n}");
        }
        let mut cases = Vec::new();
        let mut v = psd.clone();
        v.push(0);
        cases.push(v);
        let mut v = psd.clone();
        v[COUNT..COUNT + 2].copy_from_slice(&(-5i16).to_be_bytes());
        cases.push(v);
        let mut v = psd.clone();
        *v.last_mut().unwrap() = 0;
        cases.push(v);
        for (k, at, value) in [(4, 2, 2), (4, 0, 254), (2, 2, 2), (0, 2, 0x18)] {
            let mut v = psd.clone();
            let s = style(&v, k) + at;
            v[s] = value;
            cases.push(v);
        }
        let mut v = psd.clone();
        let s = style(&v, 0);
        v[s - 4..s].copy_from_slice(b"mul ");
        cases.push(v);
        let first = COUNT + 2 + 18;
        let mut v = psd.clone();
        v[first..first + 2].copy_from_slice(&[0, 0]);
        cases.push(v);
        let mut v = psd.clone();
        v[first..first + 2].copy_from_slice(&(-2i16).to_be_bytes());
        cases.push(v);
        for kind in [0u32, 4] {
            let mut v = psd.clone();
            let p = last(&v, b"lsct") + 8;
            v[p..p + 4].copy_from_slice(&kind.to_be_bytes());
            cases.push(v);
        }
        let mut v = psd.clone();
        let p = last(&v, b"lsct");
        v[p..p + 4].copy_from_slice(b"lsdk");
        cases.push(v);
        let mut v = psd.clone();
        let row = parse(&psd).unwrap().data[0] + 3;
        v[row] += 1;
        cases.push(v);
        for (i, case) in cases.iter().enumerate() {
            assert!(Drawing::psd_parts(case).is_err(), "case {i}");
        }
        for specs in [
            &[("a", None, FULL), ("f", Some(1), NONE)][..],
            &[("", Some(3), NONE), ("a", None, FULL)],
            &[
                ("", Some(3), [0, 0, 1, 1]),
                ("a", None, FULL),
                ("f", Some(1), NONE),
            ],
            &[("", None, FULL)],
        ] {
            assert!(Drawing::psd_parts(&build(W, H, specs, true)).is_err());
        }
    }

    #[test]
    fn reordered_raw_and_rle_channels_round_trip_by_id() {
        let orders: [[Channel; 4]; 3] = [
            [(0, 0, true), (1, 1, true), (2, 2, true), (-1, 3, true)],
            [(2, 2, false), (-1, 3, true), (1, 1, false), (0, 0, true)],
            [(1, 1, false), (0, 0, false), (-1, 3, false), (2, 2, false)],
        ];
        for order in &orders {
            let psd = build_with(W, H, &SAMPLE, true, order);
            assert_eq!(Drawing::psd_parts(&psd).unwrap().len(), SAMPLE.len());
            for i in [0, 1, 3] {
                let [l, t, r, b] = SAMPLE[i].2;
                let d = Drawing::decode_psd_part(&psd, i).unwrap();
                for (p, px) in d.layer_pixels(0).chunks_exact(4).enumerate() {
                    let (x, y) = (p % W, p / W);
                    let inside = (l..r).contains(&x) && (t..b).contains(&y);
                    let want = if inside { paint(i, x, y) } else { [0; 4] };
                    assert_eq!(px, &want[..]);
                }
            }

            let mut d = Drawing::decode_psd_part(&psd, 1).unwrap();
            assert_eq!(d.encode_psd_part(&psd, 1).unwrap(), psd);
            let raster = d.strokes[0].raster.as_mut().unwrap();
            raster[4 * (2 * W + 3)..][..4].copy_from_slice(&[1, 2, 3, 4]);
            raster[4 * (W + 1)..][..4].fill(0);
            d.replay();
            let edited = d.layer_pixels(0);
            let out = d.encode_psd_part(&psd, 1).unwrap();
            let (before, after) = (parse(&psd).unwrap(), parse(&out).unwrap());
            assert_eq!(out[..COUNT - 8], psd[..COUNT - 8]);
            let fields = before.records[1] + 18;
            assert_eq!(out[COUNT..fields], psd[COUNT..fields]);
            // Each length must land beside its own id, whatever the stored order.
            for (k, &(_, c, _)) in order.iter().enumerate() {
                let mut plane = Vec::new();
                rle(&mut plane, H, |y, line| {
                    line.extend(edited[4 * W * y..][..4 * W].chunks_exact(4).map(|p| p[c]))
                });
                let at = fields + 6 * k;
                assert_eq!(out[at..at + 2], psd[at..at + 2]);
                assert_eq!(out[at + 2..at + 6], (plane.len() as u32).to_be_bytes());
            }
            assert_eq!(
                out[fields + 24..after.data[0]],
                psd[fields + 24..before.data[0]]
            );
            // Neighbouring layers keep their exact raw or RLE bytes.
            assert_eq!(
                out[after.data[0]..after.data[1]],
                psd[before.data[0]..before.data[1]]
            );
            assert_eq!(
                out[after.data[2]..after.used],
                psd[before.data[2]..before.used]
            );
            assert_eq!(
                Drawing::decode_psd_part(&out, 1).unwrap().layer_pixels(0),
                edited
            );

            let preview = planes(Reader(&out[after.composite..]), W, H * 4).unwrap();
            let mut composite = Drawing::new(W as u32, H as u32).unwrap();
            for i in [0, 1, 3] {
                let source = Drawing::decode_psd_part(&out, i).unwrap();
                composite.strokes.extend(source.strokes);
            }
            composite.replay();
            for (p, px) in composite.pixels().chunks_exact(4).enumerate() {
                for c in 0..3 {
                    assert_eq!(preview[c * W * H + p], px[c]);
                }
                assert_eq!(preview[3 * W * H + p], 255);
            }

            let mut region = Drawing::decode_psd_region(&psd, 3).unwrap();
            assert_eq!(region.encode_psd_region(&psd, 3).unwrap(), psd);
            region.strokes[0].raster.as_mut().unwrap()[..4].copy_from_slice(&[9, 8, 7, 6]);
            region.replay();
            let out = region.encode_psd_region(&psd, 3).unwrap();
            let layer = Drawing::decode_psd_part(&out, 3).unwrap();
            assert_eq!(&layer.layer_pixels(0)[4 * (W + 1)..][..4], &[9, 8, 7, 6]);
            for i in [0, 1] {
                assert_eq!(
                    Drawing::decode_psd_part(&out, i).unwrap().layer_pixels(0),
                    Drawing::decode_psd_part(&psd, i).unwrap().layer_pixels(0)
                );
            }
        }
    }

    #[test]
    fn swapped_channel_ids_reassign_planes_in_place() {
        let psd = build(W, H, &SAMPLE, true);
        let first = COUNT + 2 + 18;
        let mut swapped = psd.clone();
        swapped[first..first + 2].copy_from_slice(&[0, 0]);
        swapped[first + 6..first + 8].copy_from_slice(&[255, 255]);
        let d = Drawing::decode_psd_part(&swapped, 0).unwrap();
        for (p, px) in d.layer_pixels(0).chunks_exact(4).enumerate() {
            let [r, g, b, a] = paint(0, p % W, p / W);
            assert_eq!(px, &[a, g, b, r]);
        }
        assert_eq!(d.encode_psd_part(&swapped, 0).unwrap(), swapped);
        assert!(d.encode_psd_part(&psd, 0).is_err());
    }

    #[test]
    fn rejects_channel_sets_other_than_four_distinct_ids() {
        let cases: [(&[Channel], &str); 5] = [
            (
                &[(2, 2, false), (0, 0, true), (1, 1, false)],
                "must store transparency",
            ),
            (
                &[(0, 0, false), (1, 1, false), (2, 2, false)],
                "must store transparency",
            ),
            (
                &[(0, 0, false), (-1, 3, false), (0, 0, false), (2, 2, false)],
                "Duplicate",
            ),
            (
                &[(-1, 3, true), (-1, 3, false), (1, 1, false), (2, 2, false)],
                "Duplicate",
            ),
            (
                &[ORDER[0], ORDER[1], ORDER[2], ORDER[3], ORDER[1]],
                "optional transparency without masks",
            ),
        ];
        for (order, want) in cases {
            let psd = build_with(W, H, &SAMPLE, true, order);
            let err = Drawing::psd_parts(&psd).unwrap_err();
            assert!(err.contains(want), "{err}");
            assert!(Drawing::decode_psd_part(&psd, 0).is_err());
            assert!(Drawing::decode_psd_region(&psd, 0).is_err());
        }
    }

    #[test]
    fn decoded_stack_and_canvas_are_bounded() {
        // 1024x2048 RGBA is exactly one 8 MiB layer, so eight fill the stack budget.
        let specs = vec![("a", None, [0, 0, 1024, 2048]); 9];
        let err = Drawing::psd_parts(&build(1024, 2048, &specs, false)).unwrap_err();
        assert!(err.contains("64 MiB"));
        let err = Drawing::psd_parts(&build(1024, 2048, &specs[..8], false)).unwrap_err();
        assert!(!err.contains("64 MiB"));
        let err = Drawing::psd_parts(&build(1024, 2049, &specs[..1], false)).unwrap_err();
        assert!(err.contains("8 MiB"));
        assert!(Drawing::psd_parts(&vec![0; MAX_FILE + 1]).is_err());
    }
}
