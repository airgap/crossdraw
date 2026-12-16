use super::*;

impl Drawing {
    /// Bit patterns of everything [`Drawing::append_layer_tile`] and
    /// [`Drawing::layer_bounds`] read from a vector ink layer, so equal words
    /// append equal bytes for any tile of an equally sized drawing. Raster layers
    /// and layers with effects have no snapshot and must count as changed.
    pub fn ink_tile_source(&self, index: usize) -> Option<Vec<u32>> {
        // Keep this match exhaustive so new brush or stroke fields require a cache decision.
        // The compositor tracks visibility, opacity, blend and layer ID independently.
        let Stroke {
            brush: Brush { rgb, diameter },
            points,
            single_coverage,
            raster,
            effects,
            id: _,
            path_id: _,
            name: _,
            length: _,
            hidden: _,
            opacity: _,
            blend: _,
        } = self.strokes.get(index)?;
        if raster.is_some() || !effects.is_empty() {
            return None;
        }
        let mut words = Vec::with_capacity(3 + 3 * points.len());
        words.extend([*rgb, diameter.to_bits(), u32::from(*single_coverage)]);
        for Point { x, y, width } in points {
            words.extend([x.to_bits(), y.to_bits(), width.to_bits()]);
        }
        Some(words)
    }
}

#[test]
fn same_layer_id_with_different_coverage_must_invalidate() {
    let mut d = Drawing::new(64, 64).unwrap();
    d.set_brush(0x527abe, 13.).unwrap();
    d.begin(4.5, 8.25, 0.46);
    d.push(53.125, 51., 0.88);
    assert!(d.end());
    let pixels = d.layer_pixels(0);
    let key = d.ink_tile_source(0).unwrap();
    d.strokes[0].single_coverage = !d.strokes[0].single_coverage;
    assert_ne!(d.layer_pixels(0), pixels);
    assert_ne!(d.ink_tile_source(0).unwrap(), key);
    d.strokes[0].single_coverage = !d.strokes[0].single_coverage;
    d.rename_layer(0, "Renamed".into()).unwrap();
    assert_eq!(d.ink_tile_source(0).unwrap(), key);
    assert_eq!(d.layer_pixels(0), pixels);
}
