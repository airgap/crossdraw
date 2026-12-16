//! Rectangle and polygon lasso copy, cut, move, transform and duplicate on one layer's
//! straight-alpha RGBA raster.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionTransform {
    FlipHorizontal,
    FlipVertical,
    RotateClockwise,
    RotateCounterclockwise,
}

impl SelectionTransform {
    fn rotates(self) -> bool {
        matches!(self, Self::RotateClockwise | Self::RotateCounterclockwise)
    }

    fn apply(self, src: &[u8], w: usize, h: usize) -> Vec<u8> {
        let (out_w, out_h) = if self.rotates() { (h, w) } else { (w, h) };
        let mut out = Vec::with_capacity(src.len());
        for row in 0..out_h {
            for col in 0..out_w {
                let (r, c) = match self {
                    Self::FlipHorizontal => (row, w - 1 - col),
                    Self::FlipVertical => (h - 1 - row, col),
                    Self::RotateClockwise => (h - 1 - col, row),
                    Self::RotateCounterclockwise => (col, w - 1 - row),
                };
                out.extend_from_slice(&src[4 * (r * w + c)..][..4]);
            }
        }
        out
    }
}

impl Drawing {
    /// Straight RGBA of `[x, y, w, h]` as the layer displays it, without opacity or blend.
    pub fn copy_selection(&self, index: usize, rect: [u32; 4]) -> Result<Vec<u8>, String> {
        self.check_selection(rect)?;
        self.check_layer(index)?;
        let mut rgba = Vec::with_capacity(rect[2] as usize * rect[3] as usize * 4);
        self.append_layer_tile(index, rect, &mut rgba)?;
        Ok(rgba)
    }

    pub fn copy_selection_png(&self, index: usize, rect: [u32; 4]) -> Result<Vec<u8>, String> {
        let rgba = self.copy_selection(index, rect)?;
        super::export::encode_png(rect[2], rect[3], png::ColorType::Rgba, &rgba, self.dpi)
    }

    /// Returns what `copy_selection` would have, then clears the rectangle to transparent.
    pub fn cut_selection(&mut self, index: usize, rect: [u32; 4]) -> Result<Vec<u8>, String> {
        self.check_editable(index)?;
        let copied = self.copy_selection(index, rect)?;
        let mut layer = self.strokes[index].clone();
        for row in layer
            .raster
            .as_mut()
            .unwrap()
            .chunks_exact_mut(self.width as usize * 4)
            .skip(rect[1] as usize)
            .take(rect[3] as usize)
        {
            row[4 * rect[0] as usize..][..4 * rect[2] as usize].fill(0);
        }
        self.replace_layer(index, layer)?;
        Ok(copied)
    }

    /// The whole destination must stay on the canvas. Moved pixels land source-over.
    pub fn move_selection(
        &mut self,
        index: usize,
        rect: [u32; 4],
        dx: i32,
        dy: i32,
    ) -> Result<(), String> {
        self.check_editable(index)?;
        self.check_selection(rect)?;
        let tx = i64::from(rect[0]) + i64::from(dx);
        let ty = i64::from(rect[1]) + i64::from(dy);
        if tx < 0
            || ty < 0
            || tx + i64::from(rect[2]) > i64::from(self.width)
            || ty + i64::from(rect[3]) > i64::from(self.height)
        {
            return Err("Keep the moved selection inside the canvas".into());
        }
        let mut layer = self.strokes[index].clone();
        let rgba = layer.raster.as_mut().unwrap();
        // Lifting first makes overlapping source and destination behave like a separate floating copy.
        let floating = lift(rgba, self.width, rect);
        place(
            rgba,
            self.width,
            [tx as u32, ty as u32, rect[2], rect[3]],
            &floating,
        );
        self.replace_layer(index, layer)
    }

    pub fn transform_selection(
        &mut self,
        index: usize,
        rect: [u32; 4],
        op: SelectionTransform,
    ) -> Result<[u32; 4], String> {
        self.check_editable(index)?;
        self.check_selection(rect)?;
        let [x, y, w, h] = rect;
        let target = if op.rotates() { [x, y, h, w] } else { rect };
        self.check_selection(target)
            .map_err(|_| "Keep the rotated selection inside the canvas".to_string())?;
        let mut layer = self.strokes[index].clone();
        let rgba = layer.raster.as_mut().unwrap();
        // Effects are display-only, so the raw pixels travel and stay adjustable afterwards.
        let floating = lift(rgba, self.width, rect);
        let turned = op.apply(&floating, w as usize, h as usize);
        place(rgba, self.width, target, &turned);
        self.replace_layer(index, layer)?;
        Ok(target)
    }

    pub fn duplicate_selection(&mut self, index: usize, rect: [u32; 4]) -> Result<usize, String> {
        self.check_editable(index)?;
        self.check_selection(rect)?;
        let mut copy = self.duplicate_of(index)?;
        let rgba = copy.raster.as_mut().unwrap();
        let [x, y, w, h] = rect.map(|v| v as usize);
        for (r, row) in rgba.chunks_exact_mut(self.width as usize * 4).enumerate() {
            if (y..y + h).contains(&r) {
                row[..x * 4].fill(0);
                row[(x + w) * 4..].fill(0);
            } else {
                row.fill(0);
            }
        }
        self.apply_layer_edit(Edit::Restore(vec![(index + 1, copy)]));
        Ok(index + 1)
    }

    /// Tight bounds of the pixels whose centers the polygon encloses by the even-odd rule,
    /// and their RGBA as `copy_selection` reads it with every other pixel transparent.
    /// Points must be finite and on the canvas, edges included.
    pub fn copy_lasso(
        &self,
        index: usize,
        points: &[[f32; 2]],
    ) -> Result<([u32; 4], Vec<u8>), String> {
        self.check_layer(index)?;
        let region = Region::new(points, self.width, self.height)?;
        Ok((region.rect, self.copy_region(index, &region)?))
    }

    pub fn copy_lasso_png(&self, index: usize, points: &[[f32; 2]]) -> Result<Vec<u8>, String> {
        let (rect, rgba) = self.copy_lasso(index, points)?;
        super::export::encode_png(rect[2], rect[3], png::ColorType::Rgba, &rgba, self.dpi)
    }

    /// Returns what `copy_lasso` would have, then clears the enclosed pixels to transparent.
    pub fn cut_lasso(
        &mut self,
        index: usize,
        points: &[[f32; 2]],
        alpha_lock: bool,
    ) -> Result<([u32; 4], Vec<u8>), String> {
        self.check_editable(index)?;
        let region = Region::new(points, self.width, self.height)?;
        let copied = self.copy_region(index, &region)?;
        let mut layer = self.strokes[index].clone();
        region.lift(layer.raster.as_mut().unwrap(), self.width);
        self.commit_lasso(index, layer, alpha_lock)?;
        Ok((region.rect, copied))
    }

    /// The enclosed pixels must stay on the canvas and land source-over, as in `move_selection`.
    pub fn move_lasso(
        &mut self,
        index: usize,
        points: &[[f32; 2]],
        dx: i32,
        dy: i32,
        alpha_lock: bool,
    ) -> Result<(), String> {
        self.check_editable(index)?;
        let region = Region::new(points, self.width, self.height)?;
        let [x, y, w, h] = region.rect;
        let tx = i64::from(x) + i64::from(dx);
        let ty = i64::from(y) + i64::from(dy);
        if tx < 0
            || ty < 0
            || tx + i64::from(w) > i64::from(self.width)
            || ty + i64::from(h) > i64::from(self.height)
        {
            return Err("Keep the moved selection inside the canvas".into());
        }
        let mut layer = self.strokes[index].clone();
        let rgba = layer.raster.as_mut().unwrap();
        // Lifting first makes overlapping source and destination behave like a separate floating copy.
        let floating = region.lift(rgba, self.width);
        region.place(rgba, self.width, [tx as u32, ty as u32], &floating);
        self.commit_lasso(index, layer, alpha_lock)
    }

    fn copy_region(&self, index: usize, region: &Region) -> Result<Vec<u8>, String> {
        let mut rgba = self.copy_selection(index, region.rect)?;
        for (pixel, &inside) in rgba.chunks_exact_mut(4).zip(&region.mask) {
            if !inside {
                pixel.fill(0);
            }
        }
        Ok(rgba)
    }

    fn commit_lasso(
        &mut self,
        index: usize,
        layer: Stroke,
        alpha_lock: bool,
    ) -> Result<(), String> {
        let old = self.strokes[index].raster.as_ref().unwrap();
        let new = layer.raster.as_ref().unwrap();
        // The lock protects coverage, so a change confined to color may still proceed.
        if alpha_lock
            && old
                .iter()
                .skip(3)
                .step_by(4)
                .ne(new.iter().skip(3).step_by(4))
        {
            return Err("Alpha lock keeps the layer's transparency unchanged".into());
        }
        self.replace_layer(index, layer)
    }

    fn check_editable(&self, index: usize) -> Result<(), String> {
        self.check_layer(index)?;
        if !self.is_raster(index) || self.strokes[index].hidden {
            return Err("Select a visible paint layer".into());
        }
        Ok(())
    }

    fn check_selection(&self, [x, y, w, h]: [u32; 4]) -> Result<(), String> {
        if w == 0
            || h == 0
            || x >= self.width
            || y >= self.height
            || w > self.width - x
            || h > self.height - y
        {
            return Err("Select a nonempty rectangle inside the canvas".into());
        }
        Ok(())
    }
}

/// Returns the raw rectangle and leaves canonical transparent pixels behind.
fn lift(rgba: &mut [u8], width: u32, [x, y, w, h]: [u32; 4]) -> Vec<u8> {
    let stride = width as usize * 4;
    let span = w as usize * 4;
    let mut lifted = Vec::with_capacity(span * h as usize);
    for row in y as usize..(y + h) as usize {
        let start = row * stride + x as usize * 4;
        lifted.extend_from_slice(&rgba[start..start + span]);
        rgba[start..start + span].fill(0);
    }
    lifted
}

fn place(rgba: &mut [u8], width: u32, [x, y, w, _]: [u32; 4], floating: &[u8]) {
    let stride = width as usize * 4;
    let span = w as usize * 4;
    for (row, source) in floating.chunks_exact(span).enumerate() {
        let start = (y as usize + row) * stride + x as usize * 4;
        for (dst, src) in rgba[start..start + span]
            .chunks_exact_mut(4)
            .zip(source.chunks_exact(4))
        {
            over(dst, src);
        }
    }
}

// Polygon lassos are clicked point by point. The cap keeps every row's edge scan interactive.
const MAX_LASSO_POINTS: usize = 2048;

/// Pixels whose centers a polygon encloses by the even-odd rule.
struct Region {
    rect: [u32; 4],
    // Row-major over `rect`.
    mask: Vec<bool>,
}

impl Region {
    fn new(points: &[[f32; 2]], width: u32, height: u32) -> Result<Self, String> {
        if !(3..=MAX_LASSO_POINTS).contains(&points.len()) {
            return Err(format!("Draw a lasso with 3 to {MAX_LASSO_POINTS} points"));
        }
        let (w, h) = (width as f32, height as f32);
        // Range checks also reject NaN and infinities.
        if points
            .iter()
            .any(|&[x, y]| !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y))
        {
            return Err("Keep every lasso point finite and on the canvas".into());
        }
        let lo = points
            .iter()
            .fold([w, h], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
        let hi = points
            .iter()
            .fold([0f32; 2], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
        let [left, top] = lo.map(|v| v.floor() as u32);
        let right = (hi[0].ceil() as u32).min(width);
        let bottom = (hi[1].ceil() as u32).min(height);
        // Bounded by the canvas, unlike a span list that an adversarial zigzag could inflate.
        let stride = (right - left) as usize;
        let mut full = vec![false; stride * (bottom - top) as usize];
        let [mut l, mut t, mut r, mut b] = [right, bottom, left, top];
        let mut crossings = Vec::new();
        for row in top..bottom {
            let center = f64::from(row) + 0.5;
            crossings.clear();
            for (i, a) in points.iter().enumerate() {
                let next = points[(i + 1) % points.len()];
                let [ax, ay, bx, by] = [a[0], a[1], next[0], next[1]].map(f64::from);
                // Half-open edges count a vertex on the center line once, keeping pairs.
                if (ay <= center) != (by <= center) {
                    crossings.push(ax + (center - ay) * (bx - ax) / (by - ay));
                }
            }
            crossings.sort_by(f64::total_cmp);
            for pair in crossings.chunks_exact(2) {
                // Inclusive start and exclusive end let polygons sharing an edge partition pixels.
                let [start, end] =
                    [pair[0], pair[1]].map(|x| ((x - 0.5).ceil() as u32).clamp(left, right));
                if start < end {
                    let offset = (row - top) as usize * stride;
                    full[offset + (start - left) as usize..offset + (end - left) as usize]
                        .fill(true);
                    [l, t, r, b] = [l.min(start), t.min(row), r.max(end), row + 1];
                }
            }
        }
        if l >= r {
            return Err("The lasso encloses no pixel centers".into());
        }
        let span = (r - l) as usize;
        let mut mask = Vec::with_capacity(span * (b - t) as usize);
        for row in t..b {
            let offset = (row - top) as usize * stride + (l - left) as usize;
            mask.extend_from_slice(&full[offset..offset + span]);
        }
        Ok(Self {
            rect: [l, t, r - l, b - t],
            mask,
        })
    }

    fn selected(&self) -> impl Iterator<Item = usize> + '_ {
        self.mask
            .iter()
            .enumerate()
            .filter_map(|(i, &inside)| inside.then_some(i))
    }

    fn offset(&self, i: usize, width: u32, [x, y]: [u32; 2]) -> usize {
        let w = self.rect[2] as usize;
        4 * ((y as usize + i / w) * width as usize + x as usize + i % w)
    }

    /// Returns the enclosed pixels over `rect`, transparent elsewhere, and clears them.
    fn lift(&self, rgba: &mut [u8], width: u32) -> Vec<u8> {
        let mut lifted = vec![0; self.mask.len() * 4];
        for i in self.selected() {
            let o = self.offset(i, width, [self.rect[0], self.rect[1]]);
            lifted[4 * i..4 * i + 4].copy_from_slice(&rgba[o..o + 4]);
            rgba[o..o + 4].fill(0);
        }
        lifted
    }

    // Only enclosed pixels land, so hidden color outside the lasso survives a move.
    fn place(&self, rgba: &mut [u8], width: u32, at: [u32; 2], floating: &[u8]) {
        for i in self.selected() {
            let o = self.offset(i, width, at);
            over(&mut rgba[o..o + 4], &floating[4 * i..4 * i + 4]);
        }
    }
}

// Straight values pass through bit for bit unless partial coverage overlaps existing ink.
fn over(dst: &mut [u8], src: &[u8]) {
    match (src[3], dst[3]) {
        (_, 0) | (255, _) => dst.copy_from_slice(src),
        (0, _) => {}
        (sa, da) => {
            let s = f32::from(sa) / 255.;
            let d = f32::from(da) / 255.;
            let out = s + d * (1. - s);
            for i in 0..3 {
                let kept = f32::from(dst[i]) * d * (1. - s);
                dst[i] = ((f32::from(src[i]) * s + kept) / out).round() as u8;
            }
            dst[3] = (out * 255.).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer_of(d: &Drawing, f: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        let width = d.width as usize;
        (0..d.height as usize)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| f(x, y))
            .collect()
    }

    fn layer(d: &mut Drawing, f: impl Fn(usize, usize) -> [u8; 4]) -> usize {
        let rgba = layer_of(d, f);
        d.add_raster("Pixels".into(), rgba).unwrap()
    }

    fn raster(d: &Drawing, index: usize) -> Vec<u8> {
        d.strokes[index].raster.clone().unwrap()
    }

    fn at(d: &Drawing, index: usize, x: usize, y: usize) -> [u8; 4] {
        let o = 4 * (y * d.width as usize + x);
        d.strokes[index].raster.as_ref().unwrap()[o..o + 4]
            .try_into()
            .unwrap()
    }

    // Distinct opaque pixels make any misplaced copy visible.
    fn pattern(x: usize, y: usize) -> [u8; 4] {
        [x as u8, y as u8, 7, 255]
    }

    // Reference move for opaque content, where source-over equals replacement.
    fn moved(
        before: &[u8],
        width: usize,
        [x, y, w, h]: [usize; 4],
        dx: isize,
        dy: isize,
    ) -> Vec<u8> {
        let mut after = before.to_vec();
        for row in y..y + h {
            for col in x..x + w {
                after[4 * (row * width + col)..][..4].fill(0);
            }
        }
        for row in y..y + h {
            for col in x..x + w {
                let s = 4 * (row * width + col);
                let t = 4 * ((row as isize + dy) as usize * width + (col as isize + dx) as usize);
                after[t..t + 4].copy_from_slice(&before[s..s + 4]);
            }
        }
        after
    }

    fn unpng(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut rgba = vec![0; decoder.output_buffer_size().unwrap()];
        let info = decoder.next_frame(&mut rgba).unwrap();
        decoder.finish().unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        (info.width, info.height, rgba)
    }

    #[test]
    fn copy_returns_straight_rgba_including_edges() {
        let mut d = Drawing::new(6, 4).unwrap();
        let r = layer(&mut d, |x, y| {
            [x as u8 * 40, y as u8 * 60, 9, (x + y) as u8 * 30]
        });
        let full = d.layer_pixels(r);
        let copied = d.copy_selection(r, [3, 2, 3, 2]).unwrap();
        let mut expected = Vec::new();
        for y in 2..4 {
            expected.extend_from_slice(&full[4 * (y * 6 + 3)..4 * (y * 6 + 6)]);
        }
        assert_eq!(copied, expected);
        assert_eq!(d.copy_selection(r, [0, 0, 6, 4]).unwrap(), full);
        assert_eq!(d.copy_selection(r, [5, 3, 1, 1]).unwrap(), at(&d, r, 5, 3));
    }

    #[test]
    fn copy_reads_vector_layers_as_displayed() {
        let mut d = Drawing::new(32, 32).unwrap();
        d.begin(16., 16., 1.);
        assert!(d.end());
        let full = d.layer_pixels(0);
        let copied = d.copy_selection(0, [10, 10, 12, 12]).unwrap();
        assert_eq!(
            copied[..4 * 12],
            full[4 * (10 * 32 + 10)..4 * (10 * 32 + 22)]
        );
        assert!(copied.chunks_exact(4).any(|p| p[3] == 255));
    }

    #[test]
    fn copy_rejects_empty_and_out_of_bounds_rectangles() {
        let mut d = Drawing::new(6, 4).unwrap();
        let r = layer(&mut d, pattern);
        for rect in [
            [0, 0, 0, 1],
            [0, 0, 1, 0],
            [6, 0, 1, 1],
            [0, 4, 1, 1],
            [5, 0, 2, 1],
            [0, 3, 1, 2],
            [1, 0, u32::MAX, 1],
            [u32::MAX, 0, 2, 1],
        ] {
            assert!(d.copy_selection(r, rect).is_err(), "{rect:?}");
            assert!(d.copy_selection_png(r, rect).is_err(), "{rect:?}");
        }
        assert!(d.copy_selection(r + 1, [0, 0, 1, 1]).is_err());
    }

    #[test]
    fn png_round_trips_straight_alpha_exactly() {
        let mut d = Drawing::new(5, 3).unwrap();
        let r = layer(&mut d, |x, y| {
            [200, 100 + x as u8, 50 + y as u8, (x * 3 + y) as u8]
        });
        let (w, h, rgba) = unpng(&d.copy_selection_png(r, [1, 1, 4, 2]).unwrap());
        assert_eq!((w, h), (4, 2));
        assert_eq!(rgba, d.copy_selection(r, [1, 1, 4, 2]).unwrap());
        assert_eq!(rgba[..4], [200, 101, 51, 4]);
    }

    #[test]
    fn lasso_png_is_tightly_cropped_and_does_not_disturb_redo() {
        let mut drawing = Drawing::new(7, 5).unwrap();
        let index = layer(&mut drawing, |x, y| [201, x as u8, y as u8, 128]);
        let points = [[1., 1.], [5., 1.], [1., 5.]];
        let (rect, selected) = drawing.cut_lasso(index, &points, false).unwrap();
        let cut = drawing.layer_pixels(index);
        assert!(drawing.undo());
        let bytes = drawing.copy_lasso_png(index, &points).unwrap();
        let (width, height, pixels) = unpng(&bytes);
        assert_eq!([width, height], [rect[2], rect[3]]);
        assert_eq!(pixels, selected);
        assert_eq!(pixels[..4], [201, 1, 1, 128]);
        assert_eq!(pixels[pixels.len() - 4..], [0; 4]);
        assert!(drawing.copy_lasso_png(index, &points[..2]).is_err());
        assert!(drawing.redo());
        assert_eq!(drawing.layer_pixels(index), cut);
    }

    #[test]
    fn png_round_trips_large_selections() {
        let mut d = Drawing::new(200, 100).unwrap();
        let r = layer(&mut d, |x, y| {
            [x as u8, y as u8, (x ^ y) as u8, (x + y) as u8]
        });
        let png = d.copy_selection_png(r, [0, 0, 200, 100]).unwrap();
        let (w, h, rgba) = unpng(&png);
        assert_eq!((w, h), (200, 100));
        assert_eq!(rgba, d.layer_pixels(r));
    }

    #[test]
    fn cut_clears_and_undo_redo_are_exact() {
        let mut d = Drawing::new(6, 4).unwrap();
        let r = layer(&mut d, |x, y| [x as u8, y as u8, 3, 100 + x as u8]);
        let before = raster(&d, r);
        let composite = d.pixels().to_vec();
        let revision = d.revision();
        let copied = d.copy_selection(r, [4, 1, 2, 3]).unwrap();
        assert_eq!(d.cut_selection(r, [4, 1, 2, 3]).unwrap(), copied);
        assert_eq!(d.revision(), revision + 1);
        let after = raster(&d, r);
        for y in 0..4 {
            for x in 0..6 {
                let o = 4 * (y * 6 + x);
                let expected: [u8; 4] = if x >= 4 && y >= 1 {
                    [0; 4]
                } else {
                    before[o..o + 4].try_into().unwrap()
                };
                assert_eq!(after[o..o + 4], expected, "({x}, {y})");
            }
        }
        assert!(d.undo());
        assert_eq!(raster(&d, r), before);
        assert_eq!(d.pixels(), composite);
        assert!(d.redo());
        assert_eq!(raster(&d, r), after);
        assert!(d.undo());
        assert!(d.undo());
        assert_eq!(d.layer_count(), 0);
    }

    #[test]
    fn cutting_transparent_pixels_records_nothing() {
        let mut d = Drawing::new(6, 4).unwrap();
        let r = d.new_raster().unwrap();
        let revision = d.revision();
        assert_eq!(d.cut_selection(r, [0, 0, 2, 2]).unwrap(), vec![0; 16]);
        assert_eq!(d.revision(), revision);
    }

    #[test]
    fn move_without_overlap_clears_source() {
        let mut d = Drawing::new(8, 6).unwrap();
        let r = layer(&mut d, pattern);
        let before = raster(&d, r);
        d.move_selection(r, [0, 0, 2, 2], 5, 3).unwrap();
        assert_eq!(raster(&d, r), moved(&before, 8, [0, 0, 2, 2], 5, 3));
        assert_eq!(at(&d, r, 0, 0), [0; 4]);
        assert_eq!(at(&d, r, 5, 3), pattern(0, 0));
    }

    #[test]
    fn overlapping_moves_match_a_floating_copy_in_every_direction() {
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-2, -1),
            (2, -1),
            (-1, 2),
        ] {
            let mut d = Drawing::new(9, 7).unwrap();
            let r = layer(&mut d, pattern);
            let before = raster(&d, r);
            d.move_selection(r, [2, 2, 4, 3], dx, dy).unwrap();
            let after = raster(&d, r);
            assert_eq!(
                after,
                moved(&before, 9, [2, 2, 4, 3], dx as isize, dy as isize),
                "({dx}, {dy})"
            );
            assert!(d.undo());
            assert_eq!(raster(&d, r), before, "({dx}, {dy})");
            assert!(d.redo());
            assert_eq!(raster(&d, r), after, "({dx}, {dy})");
        }
    }

    #[test]
    fn moves_may_touch_but_not_cross_canvas_edges() {
        let mut d = Drawing::new(8, 8).unwrap();
        let r = layer(&mut d, pattern);
        let revision = d.revision();
        for (rect, dx, dy) in [
            ([0, 0, 3, 2], 6, 0),
            ([0, 0, 3, 2], 0, 7),
            ([5, 6, 3, 2], -6, 0),
            ([5, 6, 3, 2], 0, -7),
            ([0, 0, 8, 8], 1, 0),
            ([0, 0, 1, 1], i32::MAX, 0),
            ([7, 7, 1, 1], i32::MIN, i32::MIN),
            ([7, 7, 2, 1], -1, 0),
        ] {
            assert!(
                d.move_selection(r, rect, dx, dy).is_err(),
                "{rect:?} {dx} {dy}"
            );
        }
        assert_eq!(d.revision(), revision);
        assert_eq!(raster(&d, r), layer_of(&d, pattern));

        let before = raster(&d, r);
        d.move_selection(r, [0, 0, 3, 2], 5, 6).unwrap();
        let corner = moved(&before, 8, [0, 0, 3, 2], 5, 6);
        assert_eq!(raster(&d, r), corner);
        d.move_selection(r, [5, 6, 3, 2], -5, -6).unwrap();
        assert_eq!(raster(&d, r), moved(&corner, 8, [5, 6, 3, 2], -5, -6));
    }

    #[test]
    fn zero_move_is_exact_and_records_nothing() {
        let mut d = Drawing::new(4, 4).unwrap();
        // Hidden color under zero alpha must survive too.
        let r = layer(&mut d, |x, y| {
            [x as u8 + 1, y as u8 + 1, 5, if x == 1 { 0 } else { 77 }]
        });
        let before = raster(&d, r);
        let revision = d.revision();
        d.move_selection(r, [0, 0, 4, 4], 0, 0).unwrap();
        assert_eq!(raster(&d, r), before);
        assert_eq!(d.revision(), revision);
    }

    #[test]
    fn moved_pixels_composite_source_over_in_straight_alpha() {
        let mut d = Drawing::new(4, 1).unwrap();
        let r = layer(&mut d, |x, _| match x {
            0 => [255, 0, 0, 128],
            1 => [10, 20, 30, 77],
            2 => [0, 0, 255, 255],
            _ => [0; 4],
        });
        d.move_selection(r, [0, 0, 2, 1], 2, 0).unwrap();
        assert_eq!(at(&d, r, 2, 0), [128, 0, 127, 255]);
        assert_eq!(at(&d, r, 3, 0), [10, 20, 30, 77]);
        assert_eq!(at(&d, r, 0, 0), [0; 4]);
        assert_eq!(at(&d, r, 1, 0), [0; 4]);

        let mut d = Drawing::new(2, 1).unwrap();
        let r = layer(&mut d, |x, _| if x == 0 { [0; 4] } else { [1, 2, 3, 200] });
        d.move_selection(r, [0, 0, 1, 1], 1, 0).unwrap();
        assert_eq!(at(&d, r, 1, 0), [1, 2, 3, 200]);
    }

    #[test]
    fn edits_require_a_visible_raster_layer_and_no_gesture() {
        let mut d = Drawing::new(32, 32).unwrap();
        d.begin(5., 5., 1.);
        assert!(d.end());
        let r = layer(&mut d, pattern);
        let hidden = layer(&mut d, pattern);
        d.toggle_layer(hidden).unwrap();
        let revision = d.revision();
        let before = raster(&d, r);
        for index in [0, hidden, 9] {
            assert!(d.cut_selection(index, [0, 0, 2, 2]).is_err());
            assert!(d.move_selection(index, [0, 0, 2, 2], 1, 1).is_err());
        }
        d.begin(20., 20., 1.);
        assert!(d.cut_selection(r, [0, 0, 2, 2]).is_err());
        assert!(d.move_selection(r, [0, 0, 2, 2], 1, 1).is_err());
        d.cancel();
        assert!(d.cut_selection(r, [31, 31, 2, 1]).is_err());
        assert!(d.move_selection(r, [0, 0, 0, 2], 1, 1).is_err());
        assert_eq!(d.revision(), revision);
        assert_eq!(raster(&d, r), before);
        assert_eq!(
            d.copy_selection(hidden, [0, 0, 1, 1]).unwrap(),
            pattern(0, 0)
        );
    }
}
