use crate::editor::{Editor, Page, Sample};

#[derive(Clone, Copy)]
pub enum Transform {
    Nudge(i8, i8),
    Rotate(i8),
    Scale(f32),
    ApplyBrush,
    Points,
    Previous,
    Next,
    Insert,
    Remove,
    Pressure(i8),
}

pub(super) struct PointDrag {
    layer: usize,
    pub index: usize,
    pub page: Page,
    anchor: [i32; 2],
    pub position: [f32; 2],
}

impl Editor {
    pub fn project_point(&self, page: &Page, [x, y]: [f32; 2]) -> [i32; 2] {
        [
            page.x + (x * page.width as f32 / self.drawing.width() as f32).round() as i32,
            page.y + (y * page.height as f32 / self.drawing.height() as f32).round() as i32,
        ]
    }

    pub(super) fn pick_point(&self, page: &Page, x: i32, y: i32) -> Option<PointDrag> {
        if !(0..page.client[0]).contains(&x) || !(0..page.client[1]).contains(&y) {
            return None;
        }
        let selected = self.selected_point()?;
        let layer = self.selected_layer()?;
        let mut nearest = None;
        let mut best = (10_i64.pow(2) + 1, false);
        for index in 0..self.drawing.layer_point_count(layer) {
            let (a, b, _) = self.drawing.layer_point(layer, index)?;
            let [sx, sy] = self.project_point(page, [a, b]);
            if !(0..=page.client[0]).contains(&sx) || !(0..=page.client[1]).contains(&sy) {
                continue;
            }
            // A ten-pixel target stays usable at any zoom. Keyboard selection
            // breaks ties when adjacent samples project to the same pixel.
            let distance = (
                i64::from(sx - x).pow(2) + i64::from(sy - y).pow(2),
                index != selected,
            );
            if distance < best {
                best = distance;
                nearest = Some(PointDrag {
                    layer,
                    index,
                    page: *page,
                    anchor: [x, y],
                    position: [a, b],
                });
            }
        }
        nearest
    }

    pub(super) fn drag_point(
        &mut self,
        mut drag: PointDrag,
        page: &Page,
        sample: &Sample,
        up: bool,
    ) -> Result<(), String> {
        let (x, y) = (sample.x, sample.y);
        let d = &mut self.drawing;
        let (a, b, _) = d.layer_point(drag.layer, drag.index).unwrap();
        // A press off-center must not snap a subpixel point to the cursor.
        let dx = (x - drag.anchor[0]) as f32;
        let dy = (y - drag.anchor[1]) as f32;
        // Ignore pen jitter on a tap, without losing one-pixel mouse moves.
        let (w, h) = (d.width() as f32, d.height() as f32);
        drag.position = if sample.pressure.is_some() && dx * dx + dy * dy < 4. {
            [a, b]
        } else {
            [
                (a + dx * w / page.width as f32).clamp(0., w),
                (b + dy * h / page.height as f32).clamp(0., h),
            ]
        };
        if up {
            if !(0..page.client[0]).contains(&x) || !(0..page.client[1]).contains(&y) {
                return Ok(());
            }
            let [x, y] = drag.position;
            if [a, b] != [x, y] {
                d.move_point_xy(drag.layer, drag.index, x, y)?;
                self.dirty = true;
            }
            self.point.as_mut().unwrap().1 = drag.index;
        } else {
            self.point_drag = Some(drag);
        }
        Ok(())
    }

    pub fn selected_point(&self) -> Option<usize> {
        let (id, point) = self.point.as_ref()?;
        let i = self.selected_layer()?;
        if self.drawing.layer_id(i)? != id || self.drawing.layer_visible(i) != Some(true) {
            return None;
        }
        Some((*point).min(self.drawing.layer_point_count(i).checked_sub(1)?))
    }

    pub fn transform_enabled(&self, action: Transform) -> bool {
        use Transform::*;
        let Some(i) = self.selected_layer() else {
            return false;
        };
        if self.in_contact() || self.drawing.layer_visible(i) != Some(true) {
            return false;
        }
        let count = self.drawing.layer_point_count(i);
        let point = self.selected_point();
        match action {
            Nudge(..) => true,
            Rotate(_) | Scale(_) => point.is_none(),
            ApplyBrush | Points => count > 0,
            Previous => point.is_some_and(|p| p > 0),
            Next | Insert => point.is_some_and(|p| p + 1 < count),
            Remove => point.is_some() && count > 1,
            Pressure(_) => point.is_some(),
        }
    }

    pub fn transform(&mut self, action: Transform) -> Result<(), String> {
        use Transform::*;
        if !self.transform_enabled(action) {
            return Ok(());
        }
        let i = self.selected_layer().unwrap();
        let point = self.selected_point();
        let d = &mut self.drawing;
        let before = d.revision();
        let (cx, cy) = (d.width() as f32 / 2., d.height() as f32 / 2.);
        match action {
            Nudge(dx, dy) if point.is_none() => d.translate_layer(i, dx.into(), dy.into())?,
            Rotate(degrees) => d.rotate_layer(i, f32::from(degrees).to_radians(), cx, cy)?,
            Scale(factor) => d.scale_layer(i, factor, cx, cy)?,
            ApplyBrush => {
                let (rgb, diameter) = d.brush();
                d.set_layer_brush(i, rgb, diameter)?;
            }
            Points => {
                self.lasso = None;
                self.point = point
                    .is_none()
                    .then(|| (d.layer_id(i).unwrap().to_owned(), 0))
            }
            _ => {
                let p = point.unwrap();
                let (x, y, pressure) = d.layer_point(i, p).unwrap();
                let next = match action {
                    Previous => p - 1,
                    Next => p + 1,
                    Insert => {
                        let (nx, ny, np) = d.layer_point(i, p + 1).unwrap();
                        d.insert_point(
                            i,
                            p + 1,
                            (x + nx) / 2.,
                            (y + ny) / 2.,
                            (pressure + np) / 2.,
                        )?;
                        p + 1
                    }
                    Remove => {
                        d.delete_point(i, p)?;
                        p.saturating_sub(1)
                    }
                    Nudge(dx, dy) => {
                        d.move_point_xy(i, p, x + f32::from(dx), y + f32::from(dy))?;
                        p
                    }
                    Pressure(amount) => {
                        d.move_point(
                            i,
                            p,
                            x,
                            y,
                            (pressure + f32::from(amount) / 100.).clamp(0., 1.),
                        )?;
                        p
                    }
                    _ => unreachable!(),
                };
                self.point = Some((d.layer_id(i).unwrap().to_owned(), next));
            }
        }
        self.dirty |= before != d.revision();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Transform::*;
    use crate::editor::Editor;
    use crossdraw_engine::Drawing;

    #[test]
    fn point_selection_pressure_insert_delete_and_undo_survive_reopen() {
        let mut d = Drawing::new(64, 64).unwrap();
        d.begin(12., 20., 0.5);
        d.push(32., 40., 1.);
        assert!(d.end());
        let mut e = Editor::new(d);
        e.transform(Points).unwrap();
        assert_eq!(e.selected_point(), Some(0));
        assert!(!e.transform_enabled(Previous));
        assert!(!e.transform_enabled(Rotate(15)));
        e.transform(Next).unwrap();
        assert!(!e.transform_enabled(Next));
        e.transform(Previous).unwrap();
        assert!(!e.dirty);
        e.transform(Insert).unwrap();
        assert_eq!(e.drawing.layer_point_count(0), 3);
        assert_eq!(e.selected_point(), Some(1));
        let (x, y, p) = e.drawing.layer_point(0, 1).unwrap();
        assert_eq!((x, y), (22., 30.));
        assert!((p - 0.75).abs() < 1e-5);
        e.transform(Nudge(1, 0)).unwrap();
        e.transform(Pressure(-5)).unwrap();
        let edited = e.drawing.layer_point(0, 1).unwrap();
        assert_eq!(edited.0, 23.);
        assert!((edited.2 - 0.7).abs() < 1e-5);
        e.transform(Remove).unwrap();
        assert_eq!(e.drawing.layer_point_count(0), 2);
        e.history(false);
        assert_eq!(e.drawing.layer_point(0, 1), Some(edited));
        let cold = Drawing::decode(&e.drawing.encode().unwrap()).unwrap();
        assert!(e.drawing.matches_project(&cold));
        e.history(true);
        assert_eq!(e.drawing.layer_point_count(0), 2);
        e.transform(Points).unwrap();
        assert_eq!(e.selected_point(), None);
        e.transform(Nudge(0, 1)).unwrap();
        assert_eq!(e.drawing.layer_point(0, 0).unwrap().1, 21.);
        assert_eq!(e.drawing.layer_point(0, 1).unwrap().1, 41.);
    }

    #[test]
    fn layer_transform_and_brush_edits_are_reversible() {
        let mut d = Drawing::new(32, 32).unwrap();
        d.begin(12., 12., 1.);
        assert!(d.end());
        let mut e = Editor::new(d);
        e.brush(0xFF0000, 6.).unwrap();
        for action in [
            ApplyBrush,
            Rotate(15),
            Scale(1.1),
            Scale(0.9),
            Nudge(1, 0),
            Nudge(-1, 0),
            Nudge(0, 1),
            Nudge(0, -1),
        ] {
            let before = e.drawing.pixels().to_vec();
            e.transform(action).unwrap();
            let after = e.drawing.pixels().to_vec();
            assert_ne!(before, after);
            e.history(false);
            assert_eq!(e.drawing.pixels(), before);
            e.history(true);
            assert_eq!(e.drawing.pixels(), after);
        }
        let mut raster = Drawing::new(8, 8).unwrap();
        raster.new_raster().unwrap();
        let mut e = Editor::new(raster);
        assert!(!e.transform_enabled(Points));
        assert!(!e.transform_enabled(ApplyBrush));
        assert!(e.transform_enabled(Rotate(-15)));
        e.transform(Points).unwrap();
        assert_eq!(e.selected_point(), None);
    }
}
