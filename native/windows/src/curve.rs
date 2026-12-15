use crossdraw_engine::{CubicHandles, Handle, SnapOptions};

#[derive(Clone, Copy)]
pub struct View {
    offset: [f64; 2],
    size: [i32; 2],
    pub zoom: f64,
    pub radius: i32,
}

impl View {
    pub fn fit(size: [i32; 2], dpi: u32, points: [[f64; 2]; 4]) -> Self {
        let radius = (f64::from(dpi) / 8.).round() as i32;
        let mut min = points[0];
        let mut max = points[0];
        let mut zoom = f64::INFINITY;
        for axis in 0..2 {
            for p in points {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
            let usable = f64::from((size[axis] - 6 * radius).max(1));
            // Leave room to pull apart coincident controls and nearly flat curves.
            zoom = zoom.min(usable / (max[axis] - min[axis]).max(32.));
        }
        let offset = std::array::from_fn(|i| (f64::from(size[i]) - (max[i] + min[i]) * zoom) / 2.);
        Self {
            offset,
            size,
            zoom,
            radius,
        }
    }

    pub fn screen(self, [x, y]: [f64; 2]) -> [i32; 2] {
        [
            (x * self.zoom + self.offset[0]).round() as i32,
            (y * self.zoom + self.offset[1]).round() as i32,
        ]
    }

    pub fn hit(self, points: [[f64; 2]; 3], selected: usize, at: [i32; 2]) -> Option<usize> {
        let distance = |i: usize| {
            let [x, y] = self.screen(points[i]);
            i64::from(x - at[0]).pow(2) + i64::from(y - at[1]).pow(2)
        };
        (0..3)
            .filter(|&i| distance(i) <= i64::from(self.radius + 3).pow(2))
            .min_by_key(|&i| (distance(i), i != selected))
    }
}

#[derive(Clone, Copy)]
pub struct Drag {
    pub handle: Handle,
    pub down: [i32; 2],
    pub view: View,
    pub options: SnapOptions,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preview {
    pub point: [f64; 2],
    pub lines: [Option<f64>; 2],
}

impl Drag {
    pub fn preview(self, copy: &CubicHandles, at: [i32; 2]) -> Result<Option<Preview>, String> {
        if (0..2).any(|axis| !(0..self.view.size[axis]).contains(&at[axis])) {
            return Ok(None);
        }
        let dx = f64::from(at[0] - self.down[0]);
        let dy = f64::from(at[1] - self.down[1]);
        // Neither a tap near a guide nor a slightly off-centre grab should move the node.
        if dx * dx + dy * dy < 4. {
            return Ok(None);
        }
        let [x, y] = copy.point(self.handle);
        let (point, lines) = copy.preview_snap(
            x + dx / self.view.zoom,
            y + dy / self.view.zoom,
            &self.options,
        )?;
        Ok(Some(Preview { point, lines }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossdraw_engine::list_cubic_segments;

    #[test]
    fn drag_preview_keeps_fractional_grab_and_cannot_destroy_history() -> Result<(), String> {
        let bytes = include_bytes!("../../fixtures/curves.crow");
        let s = &list_cubic_segments(bytes)?[0];
        let mut h = CubicHandles::open(bytes, &s.board_id, &s.layer_id, &s.path_id, s.segment)?;
        let [first, second, end] = s.points;
        let view = View::fit([760, 420], 96, [h.start()?, first, second, end]);
        let [x, y] = view.screen(first);
        let down = [x + 4, y - 3];
        assert_eq!(view.hit(s.points, 2, down), Some(0));
        assert_eq!(view.hit([first; 3], 2, down), Some(2));
        assert_eq!(view.hit(s.points, 1, [0, 0]), None);
        let mut drag = Drag {
            view,
            down,
            handle: Handle::Control1,
            options: SnapOptions {
                enabled: true,
                guides: true,
                artboard: false,
                grid: false,
                show_grid: false,
                pixel: false,
                grid_size: 8.,
                threshold: 6.,
                zoom: view.zoom,
            },
        };
        assert!(h.set(Handle::Anchor, 14., 17.)?);
        assert!(h.undo());
        let at = |dx: f64, dy: f64| {
            [
                down[0] + (dx * view.zoom).round() as i32,
                down[1] + (dy * view.zoom).round() as i32,
            ]
        };
        for p in [down, [down[0] + 1, down[1]], [-1, 0], [760, 0], [90, 420]] {
            assert_eq!(drag.preview(&h, p)?, None);
        }
        let pos = at(41., 59.);
        let snapped = drag.preview(&h, pos)?.unwrap();
        assert_eq!(snapped.point, [240., 160.]);
        assert_eq!(snapped.lines, [Some(360.), Some(230.)]);
        drag.options.enabled = false;
        for x in 2..28 {
            let p = drag.preview(&h, [down[0] + x, down[1]])?.unwrap();
            assert_eq!(p.point, [first[0] + f64::from(x) / view.zoom, first[1]]);
        }
        assert!(h.can_redo() && !h.can_undo());
        assert_eq!(h.save()?, bytes);
        assert!(h.set(Handle::Control1, snapped.point[0], snapped.point[1])?);
        assert!(!h.can_redo());
        let saved = h.save()?;
        assert!(h.undo() && !h.can_undo());
        assert_eq!(h.save()?, bytes);
        assert!(h.redo() && !h.can_redo());
        assert_eq!(h.save()?, saved);
        let mut expected = list_cubic_segments(bytes)?;
        expected[0].points[0] = snapped.point;
        assert_eq!(list_cubic_segments(&saved)?, expected);
        Ok(())
    }
}
