use super::{Brush, Drawing, Point, Stroke, MAX_POINTS, MAX_TRAVEL};

impl Drawing {
    pub fn layer_point_count(&self, index: usize) -> usize {
        self.strokes.get(index).map_or(0, |s| s.points.len())
    }

    pub fn layer_point(&self, index: usize, point: usize) -> Option<(f32, f32, f32)> {
        let p = self.strokes.get(index)?.points.get(point)?;
        Some((p.x, p.y, (p.width - 0.15) / 0.85))
    }

    pub fn translate_layer(&mut self, index: usize, dx: f32, dy: f32) -> Result<(), String> {
        let (dx, dy) = (f64::from(dx), f64::from(dy));
        self.transform(index, [1., 0., dx, 0., 1., dy], 1.)
    }

    /// Positive radians turn clockwise on screen because y grows downward.
    pub fn rotate_layer(
        &mut self,
        index: usize,
        radians: f32,
        pivot_x: f32,
        pivot_y: f32,
    ) -> Result<(), String> {
        let (s, c) = f64::from(radians).sin_cos();
        let (px, py) = (f64::from(pivot_x), f64::from(pivot_y));
        self.transform(
            index,
            [c, -s, px - c * px + s * py, s, c, py - s * px - c * py],
            1.,
        )
    }

    /// Vector ink scales its brush diameter too, so it must stay within the brush range.
    pub fn scale_layer(
        &mut self,
        index: usize,
        factor: f32,
        pivot_x: f32,
        pivot_y: f32,
    ) -> Result<(), String> {
        if factor.is_nan() || factor <= 0. {
            return Err("Scale by a positive factor".into());
        }
        let k = f64::from(factor);
        let (px, py) = (f64::from(pivot_x), f64::from(pivot_y));
        self.transform(index, [k, 0., px - k * px, 0., k, py - k * py], k)
    }

    pub fn set_layer_brush(&mut self, index: usize, rgb: u32, diameter: f32) -> Result<(), String> {
        let mut stroke = self.vector(index)?;
        stroke.brush = Brush { rgb, diameter };
        self.commit(index, stroke)
    }

    // Imported width stops can lose a bit when converted to pressure and back.
    pub fn move_point_xy(
        &mut self,
        index: usize,
        point: usize,
        x: f32,
        y: f32,
    ) -> Result<(), String> {
        let mut stroke = self.vector(index)?;
        let sample = stroke
            .points
            .get_mut(point)
            .ok_or("Select an existing ink point")?;
        sample.x = x;
        sample.y = y;
        self.commit(index, stroke)
    }

    pub fn move_point(
        &mut self,
        index: usize,
        point: usize,
        x: f32,
        y: f32,
        pressure: f32,
    ) -> Result<(), String> {
        let mut stroke = self.vector(index)?;
        *stroke
            .points
            .get_mut(point)
            .ok_or("Select an existing ink point")? = sample(x, y, pressure);
        self.commit(index, stroke)
    }

    /// `before == len` appends to the end of the path.
    pub fn insert_point(
        &mut self,
        index: usize,
        before: usize,
        x: f32,
        y: f32,
        pressure: f32,
    ) -> Result<(), String> {
        let mut stroke = self.vector(index)?;
        if before > stroke.points.len() {
            return Err("Insert the point within the ink path".into());
        }
        stroke.points.insert(before, sample(x, y, pressure));
        self.commit(index, stroke)
    }

    pub fn delete_point(&mut self, index: usize, point: usize) -> Result<(), String> {
        let mut stroke = self.vector(index)?;
        if point >= stroke.points.len() {
            return Err("Select an existing ink point".into());
        }
        stroke.points.remove(point);
        self.commit(index, stroke)
    }

    fn vector(&self, index: usize) -> Result<Stroke, String> {
        self.check_layer(index)?;
        if self.strokes[index].raster.is_some() {
            return Err("Select a vector ink layer to edit its path".into());
        }
        Ok(self.strokes[index].clone())
    }

    // Affine `m` maps x' = m0 x + m1 y + m2, y' = m3 x + m4 y + m5 in canvas pixels.
    fn transform(&mut self, index: usize, m: [f64; 6], diameter_scale: f64) -> Result<(), String> {
        self.check_layer(index)?;
        if !m.iter().all(|v| v.is_finite()) {
            return Err("Choose finite transform values".into());
        }
        let mut stroke = self.strokes[index].clone();
        if let Some(raster) = &self.strokes[index].raster {
            stroke.raster = Some(resample(
                raster,
                self.width as usize,
                self.height as usize,
                m,
            ));
        } else {
            for p in &mut stroke.points {
                let (x, y) = (f64::from(p.x), f64::from(p.y));
                p.x = (m[0] * x + m[1] * y + m[2]) as f32;
                p.y = (m[3] * x + m[4] * y + m[5]) as f32;
            }
            stroke.brush.diameter = (f64::from(stroke.brush.diameter) * diameter_scale) as f32;
        }
        self.commit(index, stroke)
    }

    // Enforces what recovery and .crow decoding accept, so an edit can never produce
    // a document that fails to reload.
    fn commit(&mut self, index: usize, mut stroke: Stroke) -> Result<(), String> {
        if stroke.raster.is_none() {
            stroke.brush.validate()?;
            let mut previous = *stroke
                .points
                .first()
                .ok_or("Ink needs at least one point. Delete the layer instead")?;
            let mut length = 0.;
            for (i, &p) in stroke.points.iter().enumerate() {
                if !(0.0..=self.width as f32).contains(&p.x)
                    || !(0.0..=self.height as f32).contains(&p.y)
                {
                    return Err("Keep every ink point on the canvas".into());
                }
                if !(0.15..=1.).contains(&p.width) {
                    return Err("Choose a pressure from 0 to 1".into());
                }
                let step = p.distance(previous);
                if i > 0 && step == 0. {
                    return Err("Neighboring ink points must not coincide".into());
                }
                length += step;
                previous = p;
            }
            stroke.length = length;
            // Sum in layer order so the total matches recovery's check bit for bit.
            let (_, points, travel) = super::timeline::usage(
                self.strokes
                    .iter()
                    .enumerate()
                    .map(|(i, s)| if i == index { &stroke } else { s })
                    .chain(self.cels.values().flatten()),
            );
            if points > MAX_POINTS || travel > MAX_TRAVEL {
                return Err("The drawing has reached its ink limit".into());
            }
        }
        if stroke == self.strokes[index] {
            return Ok(());
        }
        self.replace_layer(index, stroke)
    }
}

// Same pressure curve as live gestures, so edited and drawn points are interchangeable.
fn sample(x: f32, y: f32, pressure: f32) -> Point {
    Point {
        x,
        y,
        width: 0.15 + 0.85 * pressure,
    }
}

// Inverse mapping visits every destination pixel exactly once, leaving no holes.
// Bilinear weights apply to premultiplied color so transparent neighbors do not
// darken antialiased edges.
fn resample(source: &[u8], width: usize, height: usize, m: [f64; 6]) -> Vec<u8> {
    let det = m[0] * m[4] - m[1] * m[3];
    let inv = [
        m[4] / det,
        -m[1] / det,
        (m[1] * m[5] - m[4] * m[2]) / det,
        -m[3] / det,
        m[0] / det,
        (m[3] * m[2] - m[0] * m[5]) / det,
    ];
    let mut out = vec![0; source.len()];
    for row in 0..height {
        for col in 0..width {
            let (x, y) = (col as f64 + 0.5, row as f64 + 0.5);
            // Pixel centers sit at half coordinates.
            let sx = inv[0] * x + inv[1] * y + inv[2] - 0.5;
            let sy = inv[3] * x + inv[4] * y + inv[5] - 0.5;
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let mut acc = [0f64; 4];
            for (cy, wy) in [(y0, 1. - fy), (y0 + 1., fy)] {
                for (cx, wx) in [(x0, 1. - fx), (x0 + 1., fx)] {
                    if cx < 0. || cy < 0. || cx >= width as f64 || cy >= height as f64 {
                        continue;
                    }
                    let i = 4 * (cy as usize * width + cx as usize);
                    let weight = wx * wy * f64::from(source[i + 3]);
                    for (sum, &channel) in acc.iter_mut().zip(&source[i..i + 3]) {
                        *sum += weight * f64::from(channel);
                    }
                    acc[3] += weight;
                }
            }
            let alpha = acc[3].round();
            // Fully transparent output stays all zero, like untouched layer pixels.
            if alpha > 0. {
                let o = 4 * (row * width + col);
                for (channel, sum) in out[o..o + 3].iter_mut().zip(&acc) {
                    *channel = (sum / acc[3]).round() as u8;
                }
                out[o + 3] = alpha as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(d: &mut Drawing, points: &[(f32, f32)]) {
        d.begin(points[0].0, points[0].1, 1.);
        for &(x, y) in &points[1..] {
            d.push(x, y, 1.);
        }
        assert!(d.end());
    }

    // Attaches a canvas-sized raster to a fresh layer; returns its index.
    fn raster(d: &mut Drawing, pixels: &[((usize, usize), [u8; 4])]) -> usize {
        let mut raster = vec![0; d.width as usize * d.height as usize * 4];
        for &((x, y), rgba) in pixels {
            let o = 4 * (y * d.width as usize + x);
            raster[o..o + 4].copy_from_slice(&rgba);
        }
        d.add_raster("Pixels".into(), raster).unwrap()
    }

    fn at(d: &Drawing, index: usize, x: usize, y: usize) -> [u8; 4] {
        let o = 4 * (y * d.width as usize + x);
        d.strokes[index].raster.as_ref().unwrap()[o..o + 4]
            .try_into()
            .unwrap()
    }

    fn xy(d: &Drawing, index: usize) -> Vec<(f32, f32)> {
        d.strokes[index].points.iter().map(|p| (p.x, p.y)).collect()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn moving_a_point_preserves_imported_width_and_history_exactly() {
        let mut source = Drawing::new(64, 64).unwrap();
        ink(&mut source, &[(1., 2.), (15., 7.), (33., 50.)]);
        source.strokes[0].points[1].width = 0.363;
        let mut d = Drawing::decode(&source.encode().unwrap()).unwrap();
        let before = d.strokes[0].clone();
        let pixels = d.pixels().to_vec();
        let revision = d.revision();
        d.move_point_xy(0, 1, 15., 7.).unwrap();
        assert_eq!(d.revision(), revision);
        d.move_point_xy(0, 1, 28.5, 3.).unwrap();
        let mut expected = before.points.clone();
        expected[1].x = 28.5;
        expected[1].y = 3.;
        assert!(d.strokes[0].points == expected);
        assert_ne!(d.pixels(), pixels);
        let copy = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(copy.strokes[0].points == expected);
        assert_eq!(copy.layer_id(0), d.layer_id(0));
        assert_eq!(copy.svg().unwrap(), d.svg().unwrap());
        assert!(d.undo());
        assert!(d.strokes[0] == before);
        assert_eq!(d.pixels(), pixels);
        assert!(d.move_point_xy(0, 1, 1., 2.).is_err());
        assert!(d.move_point_xy(0, 1, -1., 3.).is_err());
        assert!(d.move_point_xy(0, 3, 8., 3.).is_err());
        assert!(d.redo());
        assert!(d.strokes[0].points == expected);
        assert_eq!(d.pixels(), copy.pixels());
    }

    #[test]
    fn translate_moves_points_and_undo_restores() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        let revision = d.revision();
        d.translate_layer(0, 5., 7.).unwrap();
        assert_eq!(xy(&d, 0), vec![(15., 17.), (25., 17.)]);
        assert_eq!(d.strokes[0].length, 10.);
        assert!(d.revision() > revision);
        assert!(d.undo());
        assert_eq!(xy(&d, 0), vec![(10., 10.), (20., 10.)]);
        assert!(d.redo());
        assert_eq!(xy(&d, 0), vec![(15., 17.), (25., 17.)]);
    }

    #[test]
    fn translate_shifts_vector_layer_pixels_exactly() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(20., 20.)]);
        let before = d.layer_pixels(0);
        d.translate_layer(0, 7., -3.).unwrap();
        let after = d.layer_pixels(0);
        let mut expected = vec![0; before.len()];
        for y in 3..64 {
            for x in 0..57 {
                let (s, o) = (4 * (y * 64 + x), 4 * ((y - 3) * 64 + x + 7));
                expected[o..o + 4].copy_from_slice(&before[s..s + 4]);
            }
        }
        assert!(before.iter().any(|&v| v != 0));
        assert_eq!(after, expected);
    }

    #[test]
    fn identity_transform_records_nothing() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        let r = raster(&mut d, &[((3, 3), [1, 2, 3, 4])]);
        let revision = d.revision();
        d.translate_layer(0, 0., 0.).unwrap();
        d.translate_layer(r, 0., 0.).unwrap();
        d.rotate_layer(0, 0., 5., 5.).unwrap();
        d.scale_layer(r, 1., 9., 9.).unwrap();
        assert_eq!(d.revision(), revision);
    }

    #[test]
    fn rotate_turns_points_around_pivot() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        d.rotate_layer(0, std::f32::consts::FRAC_PI_2, 10., 10.)
            .unwrap();
        let points = xy(&d, 0);
        assert!(near(points[0].0, 10.) && near(points[0].1, 10.));
        assert!(near(points[1].0, 10.) && near(points[1].1, 20.));
        assert!((d.strokes[0].length - 10.).abs() < 1e-4);
    }

    #[test]
    fn scale_scales_points_and_diameter() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.set_brush(0x102030, 12.).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        d.scale_layer(0, 2., 10., 10.).unwrap();
        assert_eq!(xy(&d, 0), vec![(10., 10.), (30., 10.)]);
        assert_eq!(d.strokes[0].brush.diameter, 24.);
        assert_eq!(d.strokes[0].length, 20.);
    }

    #[test]
    fn rejected_transforms_leave_layer_untouched() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.set_brush(0x102030, 12.).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        let revision = d.revision();
        assert!(d.translate_layer(0, 50., 0.).is_err());
        assert!(d.translate_layer(0, f32::NAN, 0.).is_err());
        assert!(d.translate_layer(0, f32::INFINITY, 0.).is_err());
        assert!(d.rotate_layer(0, f32::INFINITY, 0., 0.).is_err());
        assert!(d.rotate_layer(0, 1., f32::INFINITY, 0.).is_err());
        assert!(d.scale_layer(0, 0., 10., 10.).is_err());
        assert!(d.scale_layer(0, -1., 10., 10.).is_err());
        assert!(d.scale_layer(0, f32::NAN, 10., 10.).is_err());
        // 12 * 0.05 falls below the 1 pixel brush minimum.
        assert!(d.scale_layer(0, 0.05, 10., 10.).is_err());
        assert!(d.scale_layer(0, 6., 10., 10.).is_err());
        assert!(d.translate_layer(1, 1., 1.).is_err());
        assert_eq!(xy(&d, 0), vec![(10., 10.), (20., 10.)]);
        assert_eq!(d.strokes[0].brush.diameter, 12.);
        assert_eq!(d.revision(), revision);
    }

    #[test]
    fn edits_wait_for_the_active_gesture() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        d.begin(30., 30., 1.);
        assert!(d.translate_layer(0, 1., 1.).is_err());
        assert!(d.set_layer_brush(0, 0xff0000, 4.).is_err());
        assert!(d.move_point(0, 0, 11., 11., 1.).is_err());
        d.cancel();
        d.translate_layer(0, 1., 1.).unwrap();
    }

    #[test]
    fn brush_edit_validates() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.)]);
        d.set_layer_brush(0, 0xff0000, 30.).unwrap();
        assert_eq!(d.layer_rgb(0), Some(0xff0000));
        assert_eq!(d.strokes[0].brush.diameter, 30.);
        assert!(d.set_layer_brush(0, 0x1000000, 30.).is_err());
        assert!(d.set_layer_brush(0, 0, 0.5).is_err());
        assert!(d.set_layer_brush(0, 0, f32::NAN).is_err());
        assert_eq!(d.layer_rgb(0), Some(0xff0000));
    }

    #[test]
    fn point_edits_recompute_length_and_pressure() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.), (30., 10.)]);
        d.move_point(0, 1, 20., 20., 0.).unwrap();
        assert_eq!(d.strokes[0].points[1].width, 0.15);
        let diagonal = 200f64.sqrt();
        assert_eq!(d.strokes[0].length, diagonal + diagonal);

        d.insert_point(0, 3, 40., 10., 1.).unwrap();
        assert_eq!(xy(&d, 0)[3], (40., 10.));
        assert_eq!(d.strokes[0].points[3].width, 1.);
        assert_eq!(d.strokes[0].length, diagonal + diagonal + 10.);

        d.delete_point(0, 1).unwrap();
        assert_eq!(xy(&d, 0), vec![(10., 10.), (30., 10.), (40., 10.)]);
        assert_eq!(d.strokes[0].length, 30.);
        assert!(d.undo());
        assert_eq!(xy(&d, 0).len(), 4);
    }

    #[test]
    fn point_edits_reject_invalid_paths() {
        let mut d = Drawing::new(64, 64).unwrap();
        ink(&mut d, &[(10., 10.), (20., 10.), (10., 10.)]);
        let revision = d.revision();
        // Neighbors would coincide.
        assert!(d.move_point(0, 1, 10., 10., 1.).is_err());
        assert!(d.insert_point(0, 1, 10., 10., 1.).is_err());
        assert!(d.insert_point(0, 3, 10., 10., 1.).is_err());
        assert!(d.delete_point(0, 1).is_err());
        // Out of range indices, canvas, and pressure.
        assert!(d.move_point(0, 3, 5., 5., 1.).is_err());
        assert!(d.insert_point(0, 4, 5., 5., 1.).is_err());
        assert!(d.delete_point(0, 3).is_err());
        assert!(d.move_point(0, 1, -1., 5., 1.).is_err());
        assert!(d.move_point(0, 1, 5., 65., 1.).is_err());
        assert!(d.move_point(0, 1, f32::NAN, 5., 1.).is_err());
        assert!(d.move_point(0, 1, 5., 5., 1.5).is_err());
        assert!(d.move_point(0, 1, 5., 5., -0.1).is_err());
        assert!(d.insert_point(0, 1, 5., 5., f32::NAN).is_err());
        assert_eq!(d.revision(), revision);
        assert_eq!(xy(&d, 0), vec![(10., 10.), (20., 10.), (10., 10.)]);

        ink(&mut d, &[(30., 30.)]);
        assert!(d.delete_point(1, 0).is_err());
        assert_eq!(d.layer_count(), 2);
    }

    #[test]
    fn insert_respects_document_point_limit() {
        let mut d = Drawing::new(256, 256).unwrap();
        d.set_brush(0, 1.).unwrap();
        d.begin(0., 0., 1.);
        for i in 1..MAX_POINTS {
            let (row, col) = (i / 256, i % 256);
            let x = if row % 2 == 0 { col } else { 255 - col };
            d.push(x as f32, row as f32, 1.);
        }
        assert!(d.end());
        assert_eq!(d.strokes[0].points.len(), MAX_POINTS);
        assert!(d.insert_point(0, 1, 0.5, 0.5, 1.).is_err());
        d.delete_point(0, 1).unwrap();
        d.insert_point(0, 1, 1., 0., 1.).unwrap();
    }

    #[test]
    fn raster_layers_reject_path_edits() {
        let mut d = Drawing::new(8, 8).unwrap();
        let r = raster(&mut d, &[((1, 2), [10, 20, 30, 200])]);
        assert!(d.set_layer_brush(r, 0xff0000, 4.).is_err());
        assert!(d.move_point(r, 0, 2., 2., 1.).is_err());
        assert!(d.insert_point(r, 0, 2., 2., 1.).is_err());
        assert!(d.delete_point(r, 0).is_err());
    }

    #[test]
    fn raster_translate_is_exact_and_clips() {
        let mut d = Drawing::new(8, 8).unwrap();
        let r = raster(
            &mut d,
            &[((1, 2), [10, 20, 30, 200]), ((7, 7), [9, 9, 9, 9])],
        );
        let points = xy(&d, r);
        d.translate_layer(r, 3., 1.).unwrap();
        let mut expected = vec![0; 8 * 8 * 4];
        expected[4 * (3 * 8 + 4)..][..4].copy_from_slice(&[10, 20, 30, 200]);
        assert_eq!(d.strokes[r].raster.as_deref(), Some(&expected[..]));
        assert_eq!(xy(&d, r), points);
        assert!(d.undo());
        assert_eq!(at(&d, r, 7, 7), [9, 9, 9, 9]);
    }

    #[test]
    fn raster_rotate_maps_pixels_around_pivot() {
        let mut d = Drawing::new(8, 8).unwrap();
        let r = raster(&mut d, &[((1, 2), [10, 20, 30, 200])]);
        d.rotate_layer(r, std::f32::consts::PI, 4., 4.).unwrap();
        let mut expected = vec![0; 8 * 8 * 4];
        expected[4 * (5 * 8 + 6)..][..4].copy_from_slice(&[10, 20, 30, 200]);
        assert_eq!(d.strokes[r].raster.as_deref(), Some(&expected[..]));
    }

    #[test]
    fn raster_resampling_keeps_straight_color_at_soft_edges() {
        let mut d = Drawing::new(8, 8).unwrap();
        let r = raster(&mut d, &[((1, 1), [10, 20, 30, 255])]);
        d.scale_layer(r, 2., 0., 0.).unwrap();
        assert_eq!(at(&d, r, 2, 2), [10, 20, 30, 143]);
        assert_eq!(at(&d, r, 3, 3), [10, 20, 30, 143]);
        assert_eq!(at(&d, r, 1, 1), [10, 20, 30, 16]);
        assert_eq!(at(&d, r, 0, 0), [0; 4]);
        assert_eq!(at(&d, r, 5, 5), [0; 4]);

        let s = raster(&mut d, &[((1, 1), [10, 20, 30, 200])]);
        d.translate_layer(s, 0.5, 0.).unwrap();
        assert_eq!(at(&d, s, 1, 1), [10, 20, 30, 100]);
        assert_eq!(at(&d, s, 2, 1), [10, 20, 30, 100]);
    }
}
