use super::*;

pub(super) const INTERRUPTED: u32 = POINTER_FLAG_CANCELED | POINTER_FLAG_CAPTURECHANGED;

pub(super) fn erasing(pen: &POINTER_PEN_INFO) -> bool {
    pen.penFlags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED | PEN_FLAG_BARREL) != 0
}

fn tilt(pen: &POINTER_PEN_INFO) -> [i32; 2] {
    // A missing tilt axis carries no usable direction.
    let axes = PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
    if pen.penMask & axes == axes {
        [pen.tiltX, pen.tiltY]
    } else {
        [0, 0]
    }
}

pub(super) fn sample(pos: POINT, flags: u32, pen: Option<&POINTER_PEN_INFO>) -> Sample {
    Sample {
        x: pos.x,
        y: pos.y,
        pressure: pen
            .filter(|p| p.penMask & PEN_MASK_PRESSURE != 0)
            .map(|p| p.pressure),
        tilt: pen.map_or([0, 0], tilt),
        pen_eraser: pen.is_some_and(erasing),
        canceled: flags & INTERRUPTED != 0,
        contact: flags & POINTER_FLAG_INCONTACT != 0,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Hover {
    x: i32,
    y: i32,
    eraser: bool,
    tilt: [i32; 2],
}

impl Hover {
    pub(super) fn mouse(x: i32, y: i32) -> Self {
        Self {
            x,
            y,
            eraser: false,
            tilt: [0, 0],
        }
    }

    pub(super) fn stylus(pos: POINT, pen: &POINTER_PEN_INFO) -> Self {
        Self {
            x: pos.x,
            y: pos.y,
            eraser: erasing(pen),
            tilt: tilt(pen),
        }
    }

    pub(super) fn bounds(self, radius: i32) -> RECT {
        // The tilt tick extends up to 15 pixels beyond the brush outline.
        let padding = radius + 18;
        RECT {
            left: self.x - padding,
            top: self.y - padding,
            right: self.x + padding + 1,
            bottom: self.y + padding + 1,
        }
    }

    pub(super) unsafe fn draw(self, dc: HDC, e: &Editor, bounds: RECT) {
        let Self { x, y, eraser, tilt } = self;
        if x < bounds.left
            || x >= bounds.right
            || y < bounds.top
            || y >= bounds.bottom
            || e.lasso.is_some()
        {
            return;
        }
        let vector = matches!(e.tool, Tool::Brush | Tool::StrokeEraser);
        let erase = eraser || matches!(e.tool, Tool::StrokeEraser | Tool::PixelEraser);
        if !vector && e.paint_target().is_none()
            || !erase && matches!(e.tool, Tool::Fill | Tool::FillVisible)
        {
            return;
        }
        // Whole-stroke erasure uses a six-pixel search radius regardless of brush size.
        let diameter = if vector && erase {
            12.
        } else {
            e.drawing.brush().1
        };
        let scale = (bounds.right - bounds.left) as f32 / e.drawing.width() as f32;
        let radius = (diameter * scale * 0.5).round().max(2.) as i32;
        let brush = SelectObject(dc, GetStockObject(HOLLOW_BRUSH));
        let old = SelectObject(dc, GetStockObject(BLACK_PEN));
        // Paired outlines retain contrast over both dark ink and white paper.
        for (offset, stock) in [(1, BLACK_PEN), (0, WHITE_PEN)] {
            SelectObject(dc, GetStockObject(stock));
            let r = radius + offset;
            Ellipse(dc, x - r, y - r, x + r + 1, y + r + 1);
            if erase {
                let d = (radius * 7 / 10).max(1);
                let slash = [
                    POINT {
                        x: x - d,
                        y: y + d + offset,
                    },
                    POINT {
                        x: x + d + 1,
                        y: y - d - 1 + offset,
                    },
                ];
                Polyline(dc, slash.as_ptr(), 2);
            }
            if tilt != [0, 0] {
                let [tx, ty] = tilt;
                let len = (tx as f32).hypot(ty as f32);
                let (dx, dy) = if tx.unsigned_abs() >= ty.unsigned_abs() {
                    (0, offset)
                } else {
                    (offset, 0)
                };
                let point = |distance: f32| POINT {
                    x: x + dx + (distance * tx as f32 / len).round() as i32,
                    y: y + dy + (distance * ty as f32 / len).round() as i32,
                };
                let tick = [point(r as f32), point(r as f32 + len.min(90.) / 6.)];
                Polyline(dc, tick.as_ptr(), 2);
            }
        }
        SelectObject(dc, old);
        SelectObject(dc, brush);
    }
}

pub(super) unsafe fn outline(dc: HDC, points: &mut [POINT]) {
    // Dark and light passes keep the outline visible over any artwork.
    let pen = SelectObject(dc, GetStockObject(BLACK_PEN));
    Polyline(dc, points.as_ptr(), points.len() as i32);
    for p in points.iter_mut() {
        p.x += 1;
        p.y += 1;
    }
    SelectObject(dc, GetStockObject(WHITE_PEN));
    Polyline(dc, points.as_ptr(), points.len() as i32);
    SelectObject(dc, pen);
}

pub(super) unsafe fn marker(dc: HDC, POINT { x, y }: POINT, radius: i32) {
    for (size, brush) in [(radius, BLACK_BRUSH), (radius - 1, WHITE_BRUSH)] {
        let marker = RECT {
            left: x - size,
            top: y - size,
            right: x + size + 1,
            bottom: y + size + 1,
        };
        FrameRect(dc, &marker, GetStockObject(brush));
    }
}

pub(super) unsafe fn point_overlay(
    dc: HDC,
    e: &Editor,
    page: &Page,
    selected: usize,
    hover: Option<Hover>,
) {
    let layer = e.selected_layer().unwrap();
    let project = |position| {
        let [x, y] = e.project_point(page, position);
        POINT { x, y }
    };
    let point = |index| {
        let (x, y, _) = e.drawing.layer_point(layer, index).unwrap();
        project([x, y])
    };
    let count = e.drawing.layer_point_count(layer);
    // A dense, freehand path can have a sample per pixel. Do not cover the line
    // with boxes. All samples stay selectable regardless of marker spacing.
    let mut last = None;
    for index in 0..count {
        let p = point(index);
        if last.is_some_and(|q: POINT| (q.x - p.x).abs() < 15 && (q.y - p.y).abs() < 15) {
            continue;
        }
        marker(dc, p, 2);
        last = Some(p);
    }
    if let Some(drag) = &e.point_drag {
        // The original path remains visible until release. A temporary open
        // outline shows the only two segments affected by this edit.
        let mut links = Vec::with_capacity(3);
        if drag.index > 0 {
            links.push(point(drag.index - 1));
        }
        let center = project(drag.position);
        links.push(center);
        if drag.index + 1 < count {
            links.push(point(drag.index + 1));
        }
        if links.len() > 1 {
            outline(dc, &mut links);
        }
        marker(dc, center, 6);
    } else {
        marker(dc, point(selected), 5);
        if let Some(hit) = hover
            .filter(|h| !h.eraser)
            .and_then(|h| e.pick_point(page, h.x, h.y))
        {
            marker(dc, point(hit.index), 9);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pen_masks_and_capture_loss_are_applied_before_commit() -> Result<(), String> {
        let mut e = Editor::new(Drawing::new(128, 64)?);
        let page = e.page(128, 64);
        let pos = POINT { x: 32, y: 32 };
        let pen = POINTER_PEN_INFO {
            pressure: 600,
            ..Default::default()
        };
        let down = sample(pos, POINTER_FLAG_INCONTACT, Some(&pen));
        assert_eq!(down.pressure, None);
        e.pointer(3, true, false, &page, &[down])?;
        assert!(e.drawing.pixels().contains(&27));
        e.pointer(
            3,
            false,
            true,
            &page,
            &[sample(pos, POINTER_FLAG_CAPTURECHANGED, Some(&pen))],
        )?;
        assert!(!e.in_contact() && !e.dirty && !e.drawing.can_undo());
        assert!(e.drawing.pixels().iter().all(|v| *v == 255));
        for flags in [PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PEN_FLAG_BARREL] {
            let end = POINTER_PEN_INFO {
                penFlags: flags,
                ..pen
            };
            assert!(sample(pos, POINTER_FLAG_INCONTACT, Some(&end)).pen_eraser);
        }
        Ok(())
    }

    #[test]
    fn pressure_history_survives_copy_undo_and_redo() -> Result<(), String> {
        let mut e = Editor::new(Drawing::new(256, 128)?);
        let page = e.page(256, 128);
        let mut expected = Drawing::new(256, 128)?;
        let mut points = Vec::new();
        for i in 0..96 {
            let pos = POINT {
                x: 20 + 2 * i,
                y: 48 + 3 * (i % 5),
            };
            let pressure = 128 * (1 + i % 8) as u32;
            let pen = POINTER_PEN_INFO {
                penMask: PEN_MASK_PRESSURE,
                pressure,
                ..Default::default()
            };
            points.push(sample(pos, POINTER_FLAG_INCONTACT, Some(&pen)));
            let (x, y, p) = (pos.x as f32, pos.y as f32, pressure as f32 / 1024.);
            if i == 0 {
                expected.begin(x, y, p);
            } else {
                expected.push(x, y, p);
            }
        }
        assert!(expected.end());
        e.pointer(4, true, false, &page, &points[..1])?;
        points[1..].reverse();
        e.pointer(4, false, false, &page, &points[1..])?;
        e.pointer(
            4,
            false,
            true,
            &page,
            &[sample(POINT::default(), POINTER_FLAG_UP, None)],
        )?;
        let mut copy = Drawing::decode(&e.drawing.encode()?)?;
        assert_eq!(copy.svg()?, expected.svg()?);
        assert_eq!(copy.png()?, expected.png()?);
        assert!(copy.undo());
        assert_eq!(copy.layer_count(), 0);
        assert!(copy.redo());
        assert_eq!(copy.svg()?, expected.svg()?);
        assert_eq!(copy.png()?, expected.png()?);
        Ok(())
    }
    #[test]
    fn tilt_and_eraser_use_a_temporary_high_contrast_cursor() -> Result<(), String> {
        let e = Editor::new(Drawing::new(64, 64)?);
        let original = Drawing::decode(&e.drawing.encode()?)?;
        let center = POINT { x: 32, y: 32 };
        let mut pen = POINTER_PEN_INFO {
            tiltX: 60,
            tiltY: 0,
            ..Default::default()
        };
        let bounds = RECT {
            left: 0,
            top: 0,
            right: 64,
            bottom: 64,
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let bitmap = CreateBitmap(64, 64, 1, 1, null());
            assert!(!bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            assert!(!old.is_null());
            let pixels = |cursor: Hover, dark| {
                assert_ne!(
                    PatBlt(dc, 0, 0, 64, 64, if dark { BLACKNESS } else { WHITENESS }),
                    0
                );
                cursor.draw(dc, &e, bounds);
                let mut marks = Vec::new();
                for y in 0..64 {
                    for x in 0..64 {
                        let color = GetPixel(dc, x, y);
                        assert_ne!(color, u32::MAX);
                        if color != if dark { 0 } else { 0xffffff } {
                            marks.push((x, y));
                        }
                    }
                }
                marks
            };
            for dark in [false, true] {
                pen.penMask = PEN_MASK_TILT_X;
                pen.penFlags = PEN_FLAG_NONE;
                pen.tiltX = 60;
                pen.tiltY = 0;
                assert_eq!(
                    sample(center, POINTER_FLAG_INCONTACT, Some(&pen)).tilt,
                    [0, 0]
                );
                let upright = pixels(Hover::stylus(center, &pen), dark);
                assert!(!upright.is_empty());
                assert_eq!(pixels(Hover::mouse(32, 32), dark), upright);
                assert!(upright
                    .iter()
                    .all(|&(x, y)| (24..=40).contains(&x) && (24..=40).contains(&y)));
                pen.penMask |= PEN_MASK_TILT_Y;
                assert_eq!(
                    sample(center, POINTER_FLAG_INCONTACT, Some(&pen)).tilt,
                    [60, 0]
                );
                assert!(pixels(Hover::stylus(center, &pen), dark)
                    .iter()
                    .any(|&(x, _)| x > 44));
                pen.tiltX = -60;
                assert!(pixels(Hover::stylus(center, &pen), dark)
                    .iter()
                    .any(|&(x, _)| x < 20));
                pen.tiltX = 0;
                pen.tiltY = 60;
                assert!(pixels(Hover::stylus(center, &pen), dark)
                    .iter()
                    .any(|&(_, y)| y > 44));
                pen.tiltY = -60;
                assert!(pixels(Hover::stylus(center, &pen), dark)
                    .iter()
                    .any(|&(_, y)| y < 20));
                for flags in [PEN_FLAG_BARREL, PEN_FLAG_INVERTED, PEN_FLAG_ERASER] {
                    pen.penFlags = flags;
                    assert!(pixels(Hover::stylus(center, &pen), dark)
                        .iter()
                        .any(|&(x, y)| (31..=33).contains(&x) && (31..=33).contains(&y)));
                }
            }
            SelectObject(dc, old);
            assert_ne!(DeleteObject(bitmap), 0);
            assert_ne!(DeleteDC(dc), 0);
        }
        assert!(!e.dirty && !e.in_contact() && !e.drawing.can_undo());
        assert!(original.matches_project(&Drawing::decode(&e.drawing.encode()?)?));
        assert_eq!(e.drawing.pixels(), original.pixels());
        Ok(())
    }
}
