use crate::editor::{Editor, Page};

// The engine refuses longer polygons, so picking stops before every edit would fail.
const MAX_POINTS: usize = 2048;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Lasso {
    layer: String,
    revision: u64,
    points: Vec<[f32; 2]>,
}

impl Editor {
    /// `None` outside lasso mode. Empty once history, another edit or a layer change has
    /// made the picked outline stale.
    pub fn lasso_outline(&self) -> Option<&[[f32; 2]]> {
        let lasso = self.lasso.as_ref()?;
        let layer = self.paint_target().and_then(|i| self.drawing.layer_id(i));
        let current =
            lasso.revision == self.drawing.revision() && layer == Some(lasso.layer.as_str());
        Some(if current { &lasso.points } else { &[] })
    }

    pub fn toggle_lasso(&mut self) -> Result<(), String> {
        if self.in_contact() {
            return Ok(());
        }
        if self.lasso.take().is_none() {
            self.paint_target()
                .ok_or("Select a visible raster layer or add one with Ctrl+N.")?;
            self.lasso = Some(Lasso::default());
        }
        Ok(())
    }

    pub fn lasso_click(&mut self, page: &Page, x: i32, y: i32) -> Result<(), String> {
        if self.lasso.is_none() || self.in_contact() {
            return Ok(());
        }
        let i = self
            .paint_target()
            .ok_or("Select a visible raster layer or add one with Ctrl+N.")?;
        if !(0..page.client[0]).contains(&x) || !(0..page.client[1]).contains(&y) {
            return Ok(());
        }
        let (x, y) = (x - page.x, y - page.y);
        if !(0..page.width).contains(&x) || !(0..page.height).contains(&y) {
            return Ok(());
        }
        // The last on-page coordinate must reach the outer edge. Otherwise
        // the last row and column of pixel centers are unreachable at 1:1 or below.
        let canvas = |position, extent, pixels| {
            if position == extent - 1 {
                pixels as f32
            } else {
                position as f32 * pixels as f32 / extent as f32
            }
        };
        let point = [
            canvas(x, page.width, self.drawing.width()),
            canvas(y, page.height, self.drawing.height()),
        ];
        let stale = self.lasso_outline().is_some_and(<[_]>::is_empty);
        let lasso = self.lasso.as_mut().unwrap();
        if stale {
            *lasso = Lasso {
                layer: self.drawing.layer_id(i).unwrap().to_owned(),
                revision: self.drawing.revision(),
                points: Vec::new(),
            };
        }
        // A repeated press at one spot would add a zero-length edge.
        if lasso.points.last() == Some(&point) {
            return Ok(());
        }
        if lasso.points.len() >= MAX_POINTS {
            return Err(format!("A lasso can have at most {MAX_POINTS} points."));
        }
        lasso.points.push(point);
        Ok(())
    }

    pub fn remove_lasso_point(&mut self) {
        if self.lasso_outline().is_some_and(|p| !p.is_empty()) {
            self.lasso.as_mut().unwrap().points.pop();
        }
    }

    pub fn lasso_target(&self) -> Result<(usize, Vec<[f32; 2]>), String> {
        if self.in_contact() {
            return Err("Finish the current stroke first.".into());
        }
        let i = self.paint_target().ok_or("Select a visible paint layer.")?;
        match self.lasso_outline() {
            Some(points) if points.len() >= 3 => Ok((i, points.to_vec())),
            _ => Err("Click at least three lasso points on the visible paint layer.".into()),
        }
    }

    pub fn lasso_clip(&self, cut: bool) -> Result<(Vec<u8>, Lasso), String> {
        // Cutting clears coverage. Refusing here keeps the clipboard untouched by a cut
        // that the lock would reject afterwards.
        if cut && self.options.alpha_lock {
            return Err(
                "Alpha lock keeps the layer's transparency. Unlock alpha (A) to cut.".into(),
            );
        }
        let (i, points) = self.lasso_target()?;
        let png = self.drawing.copy_lasso_png(i, &points)?;
        Ok((png, self.lasso.clone().unwrap()))
    }

    pub fn cut_lasso(&mut self, copied: &Lasso) -> Result<(), String> {
        // The stored revision, layer and outline identify the pixels on the clipboard.
        if self.lasso.as_ref() != Some(copied) || self.drawing.revision() != copied.revision {
            return Err("The drawing or lasso changed while copying. Nothing was cut.".into());
        }
        let (i, points) = self.lasso_target()?;
        let before = self.drawing.revision();
        self.drawing
            .cut_lasso(i, &points, self.options.alpha_lock)?;
        self.lasso_edited(before);
        Ok(())
    }

    pub fn move_lasso(&mut self, input: &str) -> Result<(), String> {
        let offset = input
            .split(',')
            .map(|v| v.trim().parse::<i32>())
            .collect::<Result<Vec<_>, _>>();
        let Ok(&[dx, dy]) = offset.as_deref() else {
            return Err(
                "Enter horizontal and vertical offsets as signed integers, such as 10, -5.".into(),
            );
        };
        let (i, points) = self.lasso_target()?;
        let before = self.drawing.revision();
        self.drawing
            .move_lasso(i, &points, dx, dy, self.options.alpha_lock)?;
        // The engine bounds pixel centers. Clipping vertices at an edge can
        // change which pixels the outline would select on the next command.
        let (width, height) = (self.drawing.width() as f32, self.drawing.height() as f32);
        let lasso = self.lasso.as_mut().unwrap();
        for [x, y] in &mut lasso.points {
            *x += dx as f32;
            *y += dy as f32;
        }
        if lasso
            .points
            .iter()
            .any(|&[x, y]| !(0.0..=width).contains(&x) || !(0.0..=height).contains(&y))
        {
            lasso.points.clear();
        }
        self.lasso_edited(before);
        Ok(())
    }

    // Only the lasso's own edits keep its outline current.
    fn lasso_edited(&mut self, before: u64) {
        let revision = self.drawing.revision();
        if revision != before {
            self.dirty = true;
            self.lasso.as_mut().unwrap().revision = revision;
        }
    }
}
