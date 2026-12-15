use super::*;

fn valid_new_name(name: &str) -> bool {
    name.len() <= 128
        && !name.chars().any(char::is_control)
        && name.chars().any(|c| {
            !c.is_whitespace()
                && !matches!(c,'\u{200B}'..='\u{200F}'|'\u{2060}'..='\u{2064}'|'\u{FEFF}')
        })
}

impl Stroke {
    pub(super) fn raster(name: String, rgba: Vec<u8>) -> Self {
        Self {
            brush: DEFAULT_BRUSH,
            single_coverage: false,
            id: Uuid::new_v4().to_string(),
            path_id: Uuid::new_v4().to_string(),
            name,
            points: Vec::new(),
            length: 0.,
            hidden: false,
            raster: Some(rgba),
            effects: Vec::new(),
            opacity: 1.,
            blend: Blend::Normal,
        }
    }

    pub(super) fn raster_bytes(&self) -> usize {
        self.raster.as_ref().map_or(0, Vec::len)
    }

    pub(super) fn render_ink(&self, pixels: &mut [u8], width: u32, clip: [usize; 4]) {
        let [left, top, right, bottom] = clip;
        let mut previous = self.points[0];
        for &point in &self.points {
            if previous.x.max(point.x) + self.brush.padding() >= left as f32
                && previous.x.min(point.x) - self.brush.padding() <= right as f32
                && previous.y.max(point.y) + self.brush.padding() >= top as f32
                && previous.y.min(point.y) - self.brush.padding() <= bottom as f32
            {
                paint(pixels, width, previous, point, self, clip, None);
            }
            previous = point;
        }
    }

    pub(super) fn bounds(&self) -> [usize; 4] {
        let pad = self.brush.padding();
        let mut bounds = [usize::MAX, usize::MAX, 0, 0];
        for p in &self.points {
            bounds[0] = bounds[0].min((p.x - pad) as usize);
            bounds[1] = bounds[1].min((p.y - pad) as usize);
            bounds[2] = bounds[2].max((p.x + pad) as usize);
            bounds[3] = bounds[3].max((p.y + pad) as usize);
        }
        bounds
    }

    pub(super) fn tile(&self, width: u32, clip: [usize; 4], dst: &mut Vec<u8>) {
        let [l, t, r, b] = clip;
        let start = dst.len();
        if let Some(data) = &self.raster {
            for y in t..b {
                let row = y * width as usize;
                dst.extend_from_slice(&data[(row + l) * 4..(row + r) * 4]);
            }
        } else {
            dst.resize(start + (b - t) * (r - l) * 4, 0);
            self.render_ink(&mut dst[start..], width, clip);
        }
        if !self.effects.is_empty() {
            for pixel in dst[start..].chunks_exact_mut(4) {
                if pixel[3] != 0 {
                    let color = u32::from_be_bytes([0, pixel[0], pixel[1], pixel[2]]);
                    pixel[..3].copy_from_slice(&self.adjusted(color).to_be_bytes()[1..]);
                }
            }
        }
    }

    pub(super) fn adjusted(&self, rgb: u32) -> u32 {
        self.effects.iter().fold(rgb, |color, e| e.apply(color))
    }

    pub(super) fn composite(&self, pixels: &mut [u8], width: u32, clip: [usize; 4], opacity: f32) {
        let mut clip = clip;
        if self.raster.is_none() {
            let [l, t, r, b] = self.bounds();
            clip = [
                clip[0].max(l),
                clip[1].max(t),
                clip[2].min(r),
                clip[3].min(b),
            ];
        }
        let [left, top, right, bottom] = clip;
        if left >= right || top >= bottom {
            return;
        }
        let stride = width as usize * 4;
        let span = (right - left) * 4;
        let mut ink = Vec::new();
        let (source, start, step) =
            if let Some(raster) = self.raster.as_ref().filter(|_| self.effects.is_empty()) {
                (raster, top * stride + left * 4, stride)
            } else {
                self.tile(width, clip, &mut ink);
                (&ink, 0, span)
            };
        for row in 0..bottom - top {
            let begin = start + row * step;
            let target = (row + top) * stride + left * 4;
            for (dst, src) in pixels[target..target + span]
                .chunks_exact_mut(4)
                .zip(source[begin..begin + span].chunks_exact(4))
            {
                if src[3] == 0 || opacity == 0. {
                    continue;
                }
                let a = opacity * f32::from(src[3]) / 255.;
                let base = f32::from(dst[3]) / 255.;
                let alpha = a + base * (1. - a);
                for i in 0..3 {
                    let d = f32::from(dst[i]);
                    let s = f32::from(src[i]);
                    let blended = match self.blend {
                        Blend::Normal => s,
                        Blend::Screen => 255. - (255. - d) * (255. - s) / 255.,
                        Blend::Multiply => d * s / 255.,
                        Blend::Darken => d.min(s),
                        Blend::Lighten => d.max(s),
                    };
                    let color = if base == 1. {
                        d + a * (blended - d)
                    } else {
                        (d * base * (1. - a) + a * ((1. - base) * s + base * blended)) / alpha
                    };
                    dst[i] = color.round() as u8;
                }
                dst[3] = (alpha * 255.).round() as u8;
            }
        }
    }
}

impl Drawing {
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn is_raster(&self, index: usize) -> bool {
        self.strokes.get(index).is_some_and(|s| s.raster.is_some())
    }
    pub fn layer_blend(&self, index: usize) -> Option<Blend> {
        self.strokes.get(index).map(|s| s.blend)
    }
    pub fn layer_opacity(&self, index: usize) -> Option<f32> {
        self.strokes.get(index).map(|s| s.opacity)
    }

    pub fn set_layer_style(
        &mut self,
        index: usize,
        opacity: f32,
        blend: Blend,
    ) -> Result<(), String> {
        self.check_layer(index)?;
        if !(0.0..=1.).contains(&opacity) {
            return Err("Opacity must be between 0 and 1".into());
        }
        let layer = &self.strokes[index];
        if layer.opacity != opacity || layer.blend != blend {
            self.apply_layer_edit(Edit::Style(index, opacity, blend));
        }
        Ok(())
    }

    pub fn layer_bounds(&self, index: usize) -> Option<[u32; 4]> {
        let s = self.strokes.get(index)?;
        if s.raster.is_some() {
            return Some([0, 0, self.width, self.height]);
        }
        let [l, t, r, b] = s.bounds();
        Some([
            l as u32,
            t as u32,
            self.width.min(r as u32),
            self.height.min(b as u32),
        ])
    }

    /// Append directly to the batch so a large project needs no per-layer staging buffer.
    pub fn append_layer_tile(
        &self,
        index: usize,
        [x, y, w, h]: [u32; 4],
        batch: &mut Vec<u8>,
    ) -> Result<(), String> {
        let layer = self.strokes.get(index).ok_or("Invalid tile layer")?;
        if x > self.width || y > self.height || w > self.width - x || h > self.height - y {
            return Err("Tile outside document".into());
        }
        layer.tile(
            self.width,
            [x as usize, y as usize, (x + w) as usize, (y + h) as usize],
            batch,
        );
        Ok(())
    }

    pub fn layer_pixels(&self, index: usize) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(self.pixels.len());
        self.append_layer_tile(index, [0, 0, self.width, self.height], &mut pixels)
            .expect("existing layer index");
        pixels
    }

    pub fn transparent_pixels(&self) -> Vec<u8> {
        let mut rgba = vec![0; self.pixels.len()];
        for layer in self.strokes.iter().filter(|s| !s.hidden) {
            layer.composite(
                &mut rgba,
                self.width,
                [0, 0, self.width as usize, self.height as usize],
                layer.opacity,
            );
        }
        rgba
    }

    pub(super) fn raster_bytes(&self) -> usize {
        self.strokes
            .iter()
            .chain(self.cels.values().flatten())
            .map(Stroke::raster_bytes)
            .sum()
    }

    pub fn add_raster(&mut self, name: String, rgba: Vec<u8>) -> Result<usize, String> {
        if self.has_pending()
            || self.layer_count() + self.cels.values().map(Vec::len).sum::<usize>() >= MAX_STROKES
            || !valid_new_name(&name)
            || rgba.len() != self.pixels.len()
        {
            return Err(
                "Finish painting and supply a named full-page RGBA layer within the layer limit"
                    .into(),
            );
        }
        if self.raster_bytes() + rgba.len() > MAX_RASTER {
            return Err("Raster layers exceed the 8 MiB pixel budget".into());
        }
        let index = self.layer_count();
        self.strokes.push(Stroke::raster(name, rgba));
        self.record(Edit::Remove(vec![index]));
        self.replay();
        Ok(index)
    }

    pub(super) fn next_name(&self, prefix: &str) -> String {
        let mut ordinal = self.layer_count() + 1;
        loop {
            let name = format!("{prefix} {ordinal}");
            if !self.strokes.iter().any(|s| s.name == name) {
                return name;
            }
            ordinal += 1;
        }
    }

    pub fn rename_layer(&mut self, index: usize, name: String) -> Result<(), String> {
        self.check_layer(index)?;
        if !valid_new_name(&name) {
            return Err(
                "Choose a visible name of at most 128 UTF-8 bytes without control characters"
                    .into(),
            );
        }
        if self.strokes[index].name != name {
            let inverse = Edit::Rename(index, name).apply(self);
            self.record(inverse);
        }
        Ok(())
    }

    pub fn duplicate_layer(&mut self, index: usize) -> Result<usize, String> {
        self.check_layer(index)?;
        let copy = self.duplicate_of(index)?;
        self.apply_layer_edit(Edit::Restore(vec![(index + 1, copy)]));
        Ok(index + 1)
    }

    pub(super) fn duplicate_of(&self, index: usize) -> Result<Stroke, String> {
        let source = &self.strokes[index];
        let (count, points, travel) = super::timeline::usage(
            self.strokes[..=index]
                .iter()
                .chain(&self.strokes[index..])
                .chain(self.cels.values().flatten()),
        );
        if count > MAX_STROKES
            || self.raster_bytes() + source.raster_bytes() > MAX_RASTER
            || points > MAX_POINTS
            || travel > MAX_TRAVEL
        {
            return Err("The duplicate would exceed the drawing limits".into());
        }
        let mut copy = source.clone();
        copy.id = Uuid::new_v4().to_string();
        copy.path_id = Uuid::new_v4().to_string();
        for effect in &mut copy.effects {
            effect.id = Uuid::new_v4().to_string();
        }
        let mut name = format!("{} copy", source.name);
        let mut ordinal = 2;
        while name.len() <= 128 && self.strokes.iter().any(|s| s.name == name) {
            name = format!("{} copy {ordinal}", source.name);
            ordinal += 1;
        }
        copy.name = if valid_new_name(&name) {
            name
        } else {
            self.next_name("Copy")
        };
        Ok(copy)
    }

    pub fn new_raster(&mut self) -> Result<usize, String> {
        if self.pixels.len() > MAX_RASTER {
            return Err("Raster layer exceeds 8 MiB".into());
        }
        self.add_raster(self.next_name("Paint"), vec![0; self.pixels.len()])
    }

    pub(super) fn replace_layer(&mut self, index: usize, stroke: Stroke) -> Result<(), String> {
        self.check_layer(index)?;
        let current = &self.strokes[index];
        if current.id != stroke.id
            || current.path_id != stroke.path_id
            || current.raster_bytes() != stroke.raster_bytes()
        {
            return Err("Layer identity or dimensions changed".into());
        }
        if current != &stroke {
            let edit = if let (Some(old), Some(new)) = (&current.raster, &stroke.raster) {
                // The smaller patch cannot encode a simultaneous change to layer metadata.
                if current.name != stroke.name
                    || current.hidden != stroke.hidden
                    || current.effects != stroke.effects
                    || current.opacity != stroke.opacity
                    || current.blend != stroke.blend
                    || old == new
                {
                    return Err("A raster replacement can only change pixels".into());
                }
                Edit::pixels(index, self.width, new, old)
            } else {
                Edit::Replace(index, Box::new(stroke))
            };
            self.apply_layer_edit(edit);
        }
        Ok(())
    }
}
