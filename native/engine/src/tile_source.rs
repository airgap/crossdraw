use super::*;

impl Drawing {
    /// Bit patterns of everything [`Drawing::append_layer_tile`] and
    /// [`Drawing::layer_bounds`] read from a vector ink layer, so equal words
    /// append equal bytes for any tile of an equally sized drawing. Raster layers
    /// and layers with effects have no snapshot and must count as changed.
    pub fn ink_tile_source(&self, index: usize) -> Option<Vec<u32>> {
        let s = self.strokes.get(index)?;
        if s.raster.is_some() || !s.effects.is_empty() {
            return None;
        }
        let mut words = Vec::with_capacity(3 + 3 * s.points.len());
        words.extend([
            s.brush.rgb,
            s.brush.diameter.to_bits(),
            u32::from(s.single_coverage),
        ]);
        for p in &s.points {
            words.extend([p.x.to_bits(), p.y.to_bits(), p.width.to_bits()]);
        }
        Some(words)
    }
}
