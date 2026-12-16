use super::{Blend, Drawing, Edit, Point, Stroke, MAX_POINTS, MAX_STROKES, MAX_TRAVEL};
use std::f64::consts::TAU;
use uuid::Uuid;

// Largest distance in canvas pixels between a stored polyline and its ideal shape.
const TOLERANCE: f64 = 0.25;
// Curves that fit on an 8192 pixel canvas flatten within about ten halvings, so reaching
// this depth means the curve cannot lie on the canvas.
const MAX_DEPTH: u32 = 16;
const OFF_CANVAS: &str = "Keep the whole shape on the canvas";
const INK_LIMIT: &str = "The drawing has reached its ink limit";
const TOO_LARGE: &str = "The curve is too large to flatten on this canvas";

type Xy = [f64; 2];

impl Drawing {
    /// Every shape uses the current brush at full pressure and adds one undoable ink layer.
    pub fn add_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Result<usize, String> {
        self.check_shape(&[x0, y0, x1, y1])?;
        self.add_shape("Line", vec![xy(x0, y0), xy(x1, y1)])
    }

    /// Opposite corners in any order. The outline returns to its top left corner.
    pub fn add_rectangle(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Result<usize, String> {
        self.check_shape(&[x0, y0, x1, y1])?;
        if x0 == x1 || y0 == y1 {
            return Err("A rectangle needs a nonzero width and height".into());
        }
        let (left, right) = (x0.min(x1), x0.max(x1));
        let (top, bottom) = (y0.min(y1), y0.max(y1));
        self.add_shape(
            "Rectangle",
            vec![
                xy(left, top),
                xy(right, top),
                xy(right, bottom),
                xy(left, bottom),
                xy(left, top),
            ],
        )
    }

    /// Axis-aligned, starting and ending at the rightmost point.
    pub fn add_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) -> Result<usize, String> {
        self.check_shape(&[cx, cy, rx, ry])?;
        let (cx, cy, rx, ry) = (f64::from(cx), f64::from(cy), f64::from(rx), f64::from(ry));
        // An ellipse thinner than the flattening tolerance can collapse into a line.
        if rx.min(ry) < TOLERANCE {
            return Err("Choose ellipse radii of at least a quarter pixel".into());
        }
        // Checked before sampling because the sample count grows with the radius.
        if cx - rx < 0.
            || cy - ry < 0.
            || cx + rx > f64::from(self.width)
            || cy + ry > f64::from(self.height)
        {
            return Err(OFF_CANVAS.into());
        }
        // The ellipse is a circle of the larger radius squashed along one axis, which only
        // shrinks chord error. A multiple of four samples all four extremes exactly.
        let step = 2. * (1. - TOLERANCE / rx.max(ry)).max(-1.).acos();
        let n = ((TAU / step).ceil() as usize).div_ceil(4).max(2) * 4;
        let path = (0..=n)
            .map(|i| {
                let (sin, cos) = (TAU * (i % n) as f64 / n as f64).sin_cos();
                [cx + rx * cos, cy + ry * sin]
            })
            .collect();
        self.add_shape("Ellipse", path)
    }

    /// Adaptive de Casteljau subdivision until every piece is within a quarter pixel of
    /// its chord. Control points may leave the canvas if the stored polyline stays inside.
    pub fn add_bezier(
        &mut self,
        start: (f32, f32),
        control1: (f32, f32),
        control2: (f32, f32),
        end: (f32, f32),
    ) -> Result<usize, String> {
        self.check_shape(&[
            start.0, start.1, control1.0, control1.1, control2.0, control2.1, end.0, end.1,
        ])?;
        let remaining = MAX_POINTS
            - self
                .strokes
                .iter()
                .chain(self.cels.values().flatten())
                .map(|s| s.points.len())
                .sum::<usize>();
        let mut path = vec![xy(start.0, start.1)];
        flatten(
            [
                xy(start.0, start.1),
                xy(control1.0, control1.1),
                xy(control2.0, control2.1),
                xy(end.0, end.1),
            ],
            0,
            &mut path,
            remaining,
        )?;
        self.add_shape("Curve", path)
    }

    fn check_shape(&self, values: &[f32]) -> Result<(), String> {
        if self.has_pending() {
            return Err("Finish the current gesture before adding a shape".into());
        }
        if self.strokes.len() + self.cels.values().map(Vec::len).sum::<usize>() >= MAX_STROKES {
            return Err(INK_LIMIT.into());
        }
        if values.iter().all(|v| v.is_finite()) {
            Ok(())
        } else {
            Err("Shape coordinates must be finite".into())
        }
    }

    fn add_shape(&mut self, prefix: &str, path: Vec<Xy>) -> Result<usize, String> {
        let mut points: Vec<Point> = Vec::with_capacity(path.len());
        for [x, y] in path {
            let point = Point {
                x: x as f32,
                y: y as f32,
                width: 1.,
            };
            if !(0.0..=self.width as f32).contains(&point.x)
                || !(0.0..=self.height as f32).contains(&point.y)
            {
                return Err(OFF_CANVAS.into());
            }
            // Rounding to f32 can merge samples, and .crow decoding rejects coincident neighbors.
            if points
                .last()
                .is_none_or(|last| last.x != point.x || last.y != point.y)
            {
                points.push(point);
            }
        }
        if points.len() < 2 {
            return Err("The shape collapses to a single point".into());
        }
        // Same summation order as .crow decoding so reopened lengths compare equal.
        let length = points
            .windows(2)
            .fold(0., |sum, w| sum + w[1].distance(w[0]));
        let (_, count, travel) = super::timeline::usage(self.strokes.iter());
        let (other, total) = self
            .cels
            .values()
            .flatten()
            .fold((0, travel + length), |(p, t), s| {
                (p + s.points.len(), t + s.length)
            });
        if count + points.len() + other > MAX_POINTS || total > MAX_TRAVEL {
            return Err(INK_LIMIT.into());
        }
        let index = self.strokes.len();
        let name = self.next_name(prefix);
        self.strokes.push(Stroke {
            single_coverage: true,
            brush: self.brush,
            id: Uuid::new_v4().to_string(),
            path_id: Uuid::new_v4().to_string(),
            name,
            points,
            length,
            hidden: false,
            raster: None,
            opacity: 1.,
            blend: Blend::Normal,
            effects: Vec::new(),
        });
        self.record(Edit::Remove(vec![index]));
        self.replay();
        Ok(index)
    }
}

fn xy(x: f32, y: f32) -> Xy {
    [f64::from(x), f64::from(y)]
}

fn flatten(c: [Xy; 4], depth: u32, out: &mut Vec<Xy>, limit: usize) -> Result<(), String> {
    if out.len() > limit {
        return Err(INK_LIMIT.into());
    }
    // The curve stays inside its control hull, so control points near the chord bound its
    // error. Distance to the finite chord catches collinear overshoot.
    let error = chord_distance2(c[1], c[0], c[3]).max(chord_distance2(c[2], c[0], c[3]));
    if error <= TOLERANCE * TOLERANCE {
        out.push(c[3]);
        return Ok(());
    }
    if depth == MAX_DEPTH {
        return Err(TOO_LARGE.into());
    }
    let mid = |a: Xy, b: Xy| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let (ab, bc, cd) = (mid(c[0], c[1]), mid(c[1], c[2]), mid(c[2], c[3]));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let split = mid(abc, bcd);
    flatten([c[0], ab, abc, split], depth + 1, out, limit)?;
    flatten([split, bcd, cd, c[3]], depth + 1, out, limit)
}

fn chord_distance2(p: Xy, a: Xy, b: Xy) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0. {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0., 1.)
    } else {
        0.
    };
    (p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coords(d: &Drawing, index: usize) -> Vec<(f32, f32)> {
        d.strokes[index].points.iter().map(|p| (p.x, p.y)).collect()
    }

    fn to_xy(p: &Point) -> Xy {
        [f64::from(p.x), f64::from(p.y)]
    }

    #[test]
    fn line_uses_current_brush_at_full_pressure() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.set_brush(0x336699, 5.).unwrap();
        assert_eq!(d.add_line(10., 20., 40., 60.), Ok(0));
        assert_eq!(coords(&d, 0), vec![(10., 20.), (40., 60.)]);
        assert!(d.strokes[0].points.iter().all(|p| p.width == 1.));
        assert_eq!(d.strokes[0].length, 50.);
        assert_eq!(d.layer_rgb(0), Some(0x336699));
        assert_eq!(d.strokes[0].brush.diameter, 5.);
        assert_eq!(d.layer_name(0), Some("Line 1"));
        assert!(d.layer_pixels(0).chunks_exact(4).any(|p| p[3] != 0));
        assert!(d.pixels().chunks_exact(4).any(|p| p[..3] != [255; 3]));
    }

    #[test]
    fn rectangle_is_closed_and_corner_order_independent() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.add_rectangle(40., 30., 10., 5.).unwrap();
        d.add_rectangle(10., 5., 40., 30.).unwrap();
        let expected = vec![(10., 5.), (40., 5.), (40., 30.), (10., 30.), (10., 5.)];
        assert_eq!(coords(&d, 0), expected);
        assert_eq!(coords(&d, 1), expected);
        assert_eq!(d.strokes[0].length, 110.);
    }

    #[test]
    fn ellipse_samples_extremes_and_stays_within_tolerance() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.add_ellipse(32., 32., 20., 10.).unwrap();
        let points = coords(&d, 0);
        assert_eq!((points.len() - 1) % 4, 0);
        assert_eq!(points[0], (52., 32.));
        assert_eq!(points.last(), Some(&(52., 32.)));
        for extreme in [(32., 42.), (12., 32.), (32., 22.)] {
            assert!(points.contains(&extreme));
        }
        for &(x, y) in &points {
            let on = ((x - 32.) / 20.).powi(2) + ((y - 32.) / 10.).powi(2);
            assert!((on - 1.).abs() < 1e-5);
        }

        d.add_ellipse(32., 32., 20., 20.).unwrap();
        let circle = &d.strokes[1].points;
        for w in circle.windows(2) {
            let (a, b) = (to_xy(&w[0]), to_xy(&w[1]));
            let mid = [(a[0] + b[0]) * 0.5 - 32., (a[1] + b[1]) * 0.5 - 32.];
            assert!(20. - mid[0].hypot(mid[1]) <= TOLERANCE + 1e-4);
        }
    }

    #[test]
    fn bezier_polyline_tracks_the_curve() {
        let mut d = Drawing::new(64, 64).unwrap();
        let c = [[4., 60.], [4., 4.], [60., 4.], [60., 60.]];
        d.add_bezier((4., 60.), (4., 4.), (60., 4.), (60., 60.))
            .unwrap();
        let points = &d.strokes[0].points;
        assert!(points.len() > 4);
        assert_eq!((points[0].x, points[0].y), (4., 60.));
        assert_eq!(coords(&d, 0).last(), Some(&(60., 60.)));
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.;
            let u = 1. - t;
            let weights = [u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t];
            let curve = [0, 1].map(|k| (0..4).map(|j| weights[j] * c[j][k]).sum::<f64>());
            let nearest = points
                .windows(2)
                .map(|w| chord_distance2(curve, to_xy(&w[0]), to_xy(&w[1])))
                .fold(f64::INFINITY, f64::min);
            assert!(nearest.sqrt() <= TOLERANCE + 1e-4);
        }
    }

    #[test]
    fn straight_bezier_needs_two_points_but_overshoot_is_kept() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.add_bezier((0., 0.), (10., 10.), (20., 20.), (30., 30.))
            .unwrap();
        assert_eq!(coords(&d, 0), vec![(0., 0.), (30., 30.)]);
        // Collinear control points past the end point make the curve double back.
        d.add_bezier((10., 10.), (50., 10.), (50., 10.), (20., 10.))
            .unwrap();
        assert!(d.strokes[1].points.iter().any(|p| p.x > 40.));
    }

    #[test]
    fn invalid_shapes_are_rejected_without_touching_history() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.add_line(1., 1., 2., 2.).unwrap();
        assert!(d.undo());
        let revision = d.revision();
        let off = Err(OFF_CANVAS.to_string());
        assert_eq!(d.add_line(-1., 0., 5., 5.), off);
        assert_eq!(d.add_line(0., 0., 64.5, 5.), off);
        assert_eq!(d.add_rectangle(5., 5., 70., 20.), off);
        assert_eq!(d.add_ellipse(10., 32., 11., 5.), off);
        // The end points are on the canvas but the curve bulges past the bottom edge.
        assert_eq!(
            d.add_bezier((5., 5.), (5., 100.), (20., 100.), (20., 5.)),
            off
        );
        assert_eq!(
            d.add_bezier((0., 0.), (1e30, 0.), (-1e30, 10.), (10., 10.)),
            Err(TOO_LARGE.to_string())
        );
        assert!(d.add_line(f32::NAN, 0., 5., 5.).is_err());
        assert!(d.add_rectangle(f32::INFINITY, 0., 5., 5.).is_err());
        assert!(d.add_ellipse(32., 32., f32::NAN, 5.).is_err());
        assert!(d
            .add_bezier((5., 5.), (5., 5.), (f32::NAN, 5.), (9., 9.))
            .is_err());
        assert!(d.add_line(10., 10., 10., 10.).is_err());
        assert!(d.add_rectangle(5., 5., 5., 20.).is_err());
        assert!(d.add_rectangle(5., 5., 20., 5.).is_err());
        assert!(d.add_ellipse(32., 32., 0., 5.).is_err());
        assert!(d.add_ellipse(32., 32., -3., 5.).is_err());
        assert!(d.add_ellipse(32., 32., 1e-6, 5.).is_err());
        assert!(d
            .add_bezier((5., 5.), (5., 5.), (5., 5.), (5., 5.))
            .is_err());

        assert!(d.add_ellipse(32., 32., 20., 2e-6).is_err());
        d.begin(30., 30., 1.);
        assert_eq!(d.add_ellipse(0., 0., 20., 5.), d.add_line(1., 1., 9., 9.));
        assert!(d.add_line(1., 1., 9., 9.).is_err());
        d.cancel();

        assert_eq!(d.revision(), revision);
        assert_eq!(d.layer_count(), 0);
        assert!(d.can_redo());
    }

    #[test]
    fn shapes_leave_existing_layers_untouched() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.begin(5., 5., 0.4);
        d.push(30., 9., 0.7);
        assert!(d.end());
        let mut rgba = vec![0; 64 * 64 * 4];
        rgba[4 * (20 * 64 + 20)..][..4].copy_from_slice(&[10, 20, 30, 200]);
        let r = d.add_raster("Pixels".into(), rgba).unwrap();
        d.set_layer_style(r, 0.5, Blend::Multiply).unwrap();
        let layers = d.strokes.clone();
        let pixels: Vec<_> = (0..2).map(|i| d.layer_pixels(i)).collect();

        assert_eq!(d.add_ellipse(32., 32., 20., 10.), Ok(2));
        assert!(d.strokes[..2] == layers[..]);
        assert_eq!(
            (0..2).map(|i| d.layer_pixels(i)).collect::<Vec<_>>(),
            pixels
        );
        assert!(d.undo());
        assert!(d.strokes == layers);
    }

    #[test]
    fn shapes_undo_and_redo_as_single_layers() {
        let mut d = Drawing::new(64, 64).unwrap();
        let blank = d.pixels().to_vec();
        d.add_line(5., 5., 50., 40.).unwrap();
        d.add_bezier((4., 60.), (4., 4.), (60., 4.), (60., 60.))
            .unwrap();
        let layers = d.strokes.clone();
        let pixels = d.pixels().to_vec();

        assert!(d.undo());
        assert_eq!(d.layer_count(), 1);
        assert!(d.undo());
        assert_eq!(d.pixels(), &blank[..]);
        assert!(!d.undo());
        assert!(d.redo());
        assert!(d.redo());
        assert!(d.strokes == layers);
        assert_eq!(d.pixels(), &pixels[..]);

        assert!(d.undo());
        d.add_rectangle(1., 1., 9., 9.).unwrap();
        assert!(!d.can_redo());
        assert_eq!(d.layer_name(1), Some("Rectangle 2"));
    }

    #[test]
    fn shapes_survive_save_and_reopen() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.set_brush(0x804020, 3.).unwrap();
        d.add_line(5., 5., 50., 40.).unwrap();
        d.add_rectangle(3.5, 7.25, 60., 33.).unwrap();
        d.add_ellipse(32., 32., 20.5, 9.75).unwrap();
        d.add_bezier((4., 60.), (4., 4.), (60., 4.), (60., 60.))
            .unwrap();
        let mut reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&d));

        assert!(reopened.undo());
        assert!(d.undo());
        assert!(reopened.matches_project(&d));
        assert!(reopened.redo());
        assert!(d.redo());
        assert!(reopened.matches_project(&d));

        assert!(d.undo());
        let shorter = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(shorter.matches_project(&d));
        assert_eq!(shorter.layer_count(), 3);
    }

    #[test]
    fn shapes_respect_the_point_budget() {
        let mut d = Drawing::new(256, 256).unwrap();
        d.set_brush(0, 1.).unwrap();
        d.begin(0., 0., 1.);
        for i in 1..MAX_POINTS - 1 {
            let (row, col) = (i / 256, i % 256);
            let x = if row % 2 == 0 { col } else { 255 - col };
            d.push(x as f32, row as f32, 1.);
        }
        assert!(d.end());
        assert_eq!(d.strokes[0].points.len(), MAX_POINTS - 1);
        let revision = d.revision();
        assert_eq!(d.add_line(10., 200., 20., 200.), Err(INK_LIMIT.into()));
        assert_eq!(
            d.add_bezier((10., 200.), (10., 250.), (90., 250.), (90., 200.)),
            Err(INK_LIMIT.into())
        );
        assert_eq!(d.revision(), revision);
        d.delete_point(0, 1).unwrap();
        d.add_line(10., 200., 20., 200.).unwrap();
    }

    #[test]
    fn shapes_respect_the_travel_budget() {
        let mut d = Drawing::new(8192, 1).unwrap();
        d.set_brush(0, 1.).unwrap();
        let mut added = 0;
        let error = loop {
            match d.add_rectangle(0., 0., 8192., 1.) {
                Ok(_) => added += 1,
                Err(e) => break e,
            }
        };
        assert_eq!(error, INK_LIMIT);
        assert_eq!(added, (MAX_TRAVEL / 16386.) as usize);
    }
}
