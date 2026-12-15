//! Multipage vector PDF of static comic artboards from a browser .crow file.
//!
//! Every chosen artboard becomes one page, in the order given. A page's MediaBox is the board's
//! size at proof scale or document resolution, and board coordinates map to the page with y down
//! from its top-left corner. The board's x and y on the infinite canvas are not used.
//!
//! The exporter walks layers like the PNG proof in the parent module, with the same checks and
//! limits, and repeats its compositing model in vector form:
//!
//! - Vector paths stay paths: move, line, cubic and close segments, fills with each path's own
//!   nonzero or even-odd rule as in the editor viewport, and plain centered strokes with their
//!   cap, join and the canvas miter limit of 10.
//! - A group or masked layer becomes an isolated transparency group, drawn once with its opacity
//!   and clipped by the intersection of its vector mask paths, each with its own rule.
//! - Pattern fills are tiling patterns over a lossless image of their raster chunk. Raster layers
//!   are lossless images placed on whole pixels. The source RGBA is preserved unless a raster layer
//!   has color adjustments, in which case RGB follows the same steps as the PNG proof. Alpha
//!   remains a soft mask.
//! - Lettering is shaped once by the proof's own text layout and written as glyph outlines, one
//!   form per distinct glyph in a layer. No font is embedded and no text is selectable.
//! - Clipping runs (`clipToBelow`) are skipped where the proof skips them: with no base below
//!   them in their own list, or above a hidden or fully transparent base. Otherwise the base and
//!   its run form one isolated group in which the run shows only where the base has coverage and
//!   the base keeps its own alpha, the proof's source-atop. The run is a group painted over the
//!   base through a soft mask of the base's alpha. That equals the proof wherever the base is
//!   either opaque or empty. A partly transparent base instead takes the run over an opaque copy
//!   of itself, masked once by its alpha, which needs the copy to have the base's straight colors.
//!   That holds for a single raster, unscaled pattern or text layer, or a vector layer whose fill
//!   and stroke share one color. Other partly transparent bases, such as groups, are refused.
//! - Multiply, screen, darken and lighten use the PDF blend modes of the same name, whose
//!   separable formulas are the proof's. An unclipped vector layer sets the mode on each fill and
//!   stroke, so later paints blend over earlier ones as on the proof's canvas. Groups, masked
//!   layers and clipping bases blend once as their isolated group. The mode is scoped by `q`/`Q`
//!   so it never reaches later paints. A clipped layer cannot blend here, since its run is drawn
//!   over a transparent surface before it meets the base.
//! - Colors are the document's nominal RGB in its sRGB or Display P3 ICC profile.
//!
//! Anything else refuses the whole export before any byte is returned. Pages are never
//! flattened to pixels. The viewer composites and antialiases at its own precision, so partly
//! covered edge pixels and 8-bit rounding can differ slightly from the proof's.
use super::type_draw::{trace_outlines, OutlineSink, PlacedOutlines};
use super::{
    clips, coord, empty, fields, keys, offset, rgb, spend, stroke as stroke_style, unit, Origin,
    COMPLEX, MAX_DEPTH, MAX_LAYERS, MAX_PASSES, MAX_SEGMENTS, MAX_SIDE, TOO_LARGE, UNSUPPORTED,
};
use crate::checked::Chunk;
use crossdraw_color::Profile;
use serde_json::Value;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use tiny_skia::{LineCap, LineJoin, Path, PathBuilder, PathSegment};

const MAX_PAGES: usize = 256;
const MAX_PDF: usize = 512 * 1024 * 1024;
const MAX_FONT: usize = 16 * 1024 * 1024;
const PDF_TOO_LARGE: &str = "The PDF would exceed 512 MiB";
const NO_BOARD: &str = "Choose an existing artboard";
const MIXED_BASE: &str =
    "Clipping onto a partly transparent group or multicolored layer is not supported in PDFs";
const SCALED_BASE: &str =
    "Clipping onto a scaled pattern with transparency is not supported in PDFs";
const BLENDED_RUN: &str = "Blend modes inside clipping runs are not supported in PDFs";

/// A PDF with one page per entry of `boards`, each an index into the document's artboards.
/// `regular` and `bold` are the TrueType or OpenType faces used for sans-serif lettering, as in
/// [`super::render`]; they may be empty when no visible text layer is exported.
pub fn comic_pdf(
    bytes: &[u8],
    boards: &[usize],
    regular: &[u8],
    bold: &[u8],
) -> Result<Vec<u8>, String> {
    export_book(bytes, boards, regular, bold, false)
}

/// Use the web vector export's physical page geometry, including the 96 dpi default.
pub fn print_pdf(
    bytes: &[u8],
    boards: &[usize],
    regular: &[u8],
    bold: &[u8],
) -> Result<Vec<u8>, String> {
    export_book(bytes, boards, regular, bold, true)
}

fn export_book(
    bytes: &[u8],
    boards: &[usize],
    regular: &[u8],
    bold: &[u8],
    print: bool,
) -> Result<Vec<u8>, String> {
    let project = super::ink::project(bytes, boards)?;
    let doc = &project.document;
    if !doc["metadata"]["iccProfile"].is_null() {
        return Err("Embedded working profiles are unsupported in comic PDFs".into());
    }
    if regular.len().max(bold.len()) > MAX_FONT {
        return Err("Use font files up to 16 MiB".into());
    }
    let profile = match doc["metadata"]["colorspace"].as_str() {
        Some("srgb") => Profile::srgb()?,
        Some("p3") => Profile::display_p3()?,
        _ => return Err("Unsupported document color space".into()),
    };
    if boards.is_empty() || boards.len() > MAX_PAGES {
        return Err(format!("Choose 1 to {MAX_PAGES} artboards"));
    }
    let all = doc["artboards"].as_array().ok_or(NO_BOARD)?;
    let chosen = boards
        .iter()
        .map(|&i| all.get(i).ok_or(NO_BOARD))
        .collect::<Result<Vec<_>, _>>()?;
    // Like the proof, any malformed chunk refuses the file, used or not.
    for chunk in project.chunks.values() {
        check_chunk(chunk)?;
    }
    let scale = if print {
        let dpi = match &doc["metadata"]["dpi"] {
            Value::Null => 96.,
            value => value
                .as_f64()
                .filter(|v| v.is_finite() && *v > 0.)
                .ok_or("Invalid PDF resolution")?,
        };
        Some(72. / dpi)
    } else {
        None
    };
    let mut book = Book::new(profile.icc())?;
    let mut pages = Vec::with_capacity(chosen.len());
    for board in chosen {
        pages.push(page(
            &mut book,
            board,
            &project.chunks,
            &doc["symbols"],
            regular,
            bold,
            scale,
        )?);
    }
    book.finish(&pages)
}

fn check_chunk(chunk: &Chunk) -> Result<(), String> {
    let len = (chunk.width as usize)
        .checked_mul(chunk.height as usize)
        .and_then(|n| n.checked_mul(4));
    if chunk.width == 0 || chunk.height == 0 || len != Some(chunk.data.len()) {
        return Err("Invalid raster chunk".into());
    }
    Ok(())
}

fn page<'a>(
    book: &mut Book,
    board: &Value,
    chunks: &'a BTreeMap<&'a str, Chunk<'a>>,
    symbols: &'a Value,
    regular: &'a [u8],
    bold: &'a [u8],
    scale: Option<f64>,
) -> Result<usize, String> {
    super::artboard_fields(board)?;
    let side = |k: &str| {
        board[k]
            .as_u64()
            .filter(|v| (1..=MAX_SIDE).contains(v))
            .map(|v| v as u32)
            .ok_or(TOO_LARGE)
    };
    let (width, height) = (side("width")?, side("height")?);
    if width as usize * height as usize > crossdraw_color::MAX_PIXELS {
        return Err(TOO_LARGE.into());
    }
    let unit = scale.unwrap_or(1.);
    let w = f64::from(width) * unit;
    let h = f64::from(height) * unit;
    if scale.is_some() && [w, h].into_iter().any(|v| !(3.0..=14_400.).contains(&v)) {
        return Err("Print page must be between 3 and 14400 points on each side".into());
    }
    let mut canvas = Canvas::new(true);
    // Flip once so every later coordinate is a board pixel with y down.
    canvas.raw(&format!("q {unit} 0 0 -{unit} 0 {h} cm\n"));
    canvas.fill_rgb(unit_rgb(rgb(&board["backgroundColor"])?))?;
    canvas.raw(&format!("0 0 {width} {height} re f\n"));
    let mut sheet = Sheet {
        points_per_pixel: unit as f32,
        width,
        height,
        chunks,
        symbols,
        regular,
        bold,
        layers: MAX_LAYERS,
        segments: MAX_SEGMENTS,
        passes: MAX_PASSES,
        text_bytes: 256 * 1024,
        vector_area: 256 * 1024 * 1024,
    };
    let layers = board["layers"].as_array().ok_or(UNSUPPORTED)?;
    sheet.stack(book, &mut canvas, layers, (0., 0.), 0)?;
    canvas.raw("Q\n");
    let contents = book.stream("", &canvas.ops)?;
    let resources = book.resources(&canvas.used);
    let space = book.space;
    book.object(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] \
             /Group << /Type /Group /S /Transparency /CS {space} 0 R >> \
             /Resources {resources} /Contents {contents} 0 R >>"
        )
        .into_bytes(),
    )
}

/// One board's walk. Budgets match the proof's per-board limits.
struct Sheet<'a> {
    points_per_pixel: f32,
    width: u32,
    height: u32,
    chunks: &'a BTreeMap<&'a str, Chunk<'a>>,
    symbols: &'a Value,
    regular: &'a [u8],
    bold: &'a [u8],
    layers: usize,
    segments: usize,
    passes: usize,
    text_bytes: usize,
    vector_area: usize,
}

impl Sheet<'_> {
    fn stack(
        &mut self,
        book: &mut Book,
        canvas: &mut Canvas,
        layers: &[Value],
        origin: Origin,
        depth: usize,
    ) -> Result<(), String> {
        // The proof's walk: the clipped layers directly above a base form its run.
        let mut next = 0;
        while next < layers.len() {
            let layer = &layers[next];
            next += 1;
            spend(&mut self.layers, 1)?;
            let orphan = clips(layer)?;
            let start = next;
            while let Some(above) = layers.get(next) {
                if !clips(above)? {
                    break;
                }
                spend(&mut self.layers, 1)?;
                next += 1;
            }
            // A run with no base below it in this list is never drawn.
            if !orphan {
                self.layer(book, canvas, layer, &layers[start..next], origin, depth)?;
            }
        }
        Ok(())
    }

    /// Composites `layer` with the clipping `run` above it, which is empty for unclipped layers.
    fn layer(
        &mut self,
        book: &mut Book,
        canvas: &mut Canvas,
        layer: &Value,
        run: &[Value],
        origin: Origin,
        depth: usize,
    ) -> Result<(), String> {
        let visible = layer["visible"].as_bool().ok_or(UNSUPPORTED)?;
        let opacity = unit(&layer["opacity"])?;
        // A hidden or fully transparent base hides its whole clipping run.
        if !visible || opacity == 0. {
            return Ok(());
        }
        let blend = blend_mode(&layer["blendMode"])?;
        if blend.is_some() && canvas.run {
            return Err(BLENDED_RUN.into());
        }
        if layer["type"] != "raster" && !empty(&layer["effects"]) {
            return Err("Only raster color adjustments are supported as layer effects".into());
        }
        if !layer["maskDefault"].is_null()
            || !(layer["maskType"].is_null() || layer["maskType"] == "vector")
        {
            return Err("Only vector clip masks are supported".into());
        }
        let mask = match &layer["mask"] {
            Value::Null => None,
            m => m["visible"].as_bool().ok_or(UNSUPPORTED)?.then_some(m),
        };
        let instance = layer["type"] == "symbol-instance";
        let group = instance || layer["type"] == "group";
        // Ghostscript can apply a translucent tiling pattern's alpha to both the cell
        // and the fill. Isolating it keeps the cell opaque and applies alpha only once.
        let isolate_tone = layer["type"] == "fill" && (opacity < 1. || blend.is_some());
        let isolated = group || mask.is_some() || !run.is_empty();
        if !isolated && !isolate_tone {
            return self.leaf(book, canvas, layer, origin, opacity, blend);
        }
        // Isolated like the proof's offscreen buffer: children and clipping run composite
        // first, then the result takes the opacity, blend and mask once. A clipping run
        // isolates its base even when every clipped layer is hidden.
        // A PDF-only wrapper around a single pattern consumes no extra proof buffer.
        // The pattern still pays for its own full-board pass.
        if isolated {
            if depth == MAX_DEPTH {
                return Err(COMPLEX.into());
            }
            spend(&mut self.passes, 1)?;
        }
        let mut inner = Canvas::new(false);
        let mut placement = origin;
        if group {
            let (x, y) = offset(layer)?;
            let nested = (origin.0 + x, origin.1 + y);
            let children = if instance {
                super::symbol_layers(self.symbols, layer)?
            } else {
                fields(layer, &["children", "comicFrame"])?;
                layer["children"].as_array().ok_or(UNSUPPORTED)?
            };
            self.stack(book, &mut inner, children, nested, depth + 1)?;
            match layer["comicFrame"] {
                Value::Null => {}
                Value::Object(_) => {
                    keys(&layer["comicFrame"], &["width", "height", "gutter", "kind"])?;
                    placement = nested;
                }
                _ => return Err(UNSUPPORTED.into()),
            }
        } else {
            self.leaf(book, &mut inner, layer, origin, 1., None)?;
        }
        // Clipped layers sit in the base's parent, not inside a group base.
        let clipped = match run {
            [] => None,
            _ => Some(self.clip(book, &inner, layer, run, origin, depth + 1)?),
        };
        // The base's own mask applies after its clipping run, before its opacity.
        let clip = match mask {
            Some(m) => self.mask(m, placement)?,
            None => Some(Vec::new()),
        };
        // A mask with an empty path hides the layer entirely.
        let Some(clip) = clip else {
            return Ok(());
        };
        if let Some((over, matte)) = clipped {
            inner = atop(book, inner, over, matte, self.width, self.height)?;
        }
        let form = book.group(&inner, self.width, self.height)?;
        canvas.raw("q\n");
        canvas.ops.extend_from_slice(&clip);
        canvas.blend(book, opacity, blend)?;
        canvas.xobject(form);
        canvas.translucent |= inner.translucent;
        canvas.raw("Q\n");
        Ok(())
    }

    /// Draws the clipping `run` above `base`, the base `layer` as already drawn, and an opaque
    /// copy of the base when it is partly transparent.
    fn clip(
        &mut self,
        book: &mut Book,
        base: &Canvas,
        layer: &Value,
        run: &[Value],
        origin: Origin,
        depth: usize,
    ) -> Result<(Canvas, Option<Canvas>), String> {
        // The proof's pass for keeping the base's coverage.
        spend(&mut self.passes, 1)?;
        let mut over = Canvas::new(false);
        over.run = true;
        for clipped in run {
            self.layer(book, &mut over, clipped, &[], origin, depth)?;
        }
        if !base.translucent {
            return Ok((over, None));
        }
        // The proof paints the run over the base's straight colors at full alpha. Painting the
        // base again with every alpha at 1 and without image soft masks gives those colors only
        // where a single paint covers each point, or all covering paints share one color.
        let single = match layer["type"].as_str() {
            Some("raster" | "fill" | "text") => true,
            Some("vector") => {
                layer["fill"].is_null()
                    || layer["stroke"].is_null()
                    || rgb(&layer["fill"]["color"]).ok() == rgb(&layer["stroke"]["color"]).ok()
            }
            _ => false,
        };
        if !single {
            return Err(MIXED_BASE.into());
        }
        // The proof draws the base once, so the copy spends nothing.
        let left = (
            self.segments,
            self.passes,
            self.text_bytes,
            self.vector_area,
        );
        let mut matte = Canvas::new(false);
        matte.matte = true;
        let drawn = self.leaf(book, &mut matte, layer, origin, 1., None);
        (
            self.segments,
            self.passes,
            self.text_bytes,
            self.vector_area,
        ) = left;
        drawn?;
        Ok((over, Some(matte)))
    }

    fn leaf(
        &mut self,
        book: &mut Book,
        canvas: &mut Canvas,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend: Option<&'static str>,
    ) -> Result<(), String> {
        match layer["type"].as_str() {
            Some("vector") => self.vector(book, canvas, layer, origin, alpha, blend),
            Some("fill") => self.pattern(book, canvas, layer, origin, alpha),
            Some("raster" | "smart-object") => {
                self.raster(book, canvas, layer, origin, alpha, blend)
            }
            Some("text") => {
                if !layer["pathReference"].is_null() {
                    return Err("Text on a path is not supported".into());
                }
                let (x, y) = offset(layer)?;
                let (x, y) = (origin.0 + x, origin.1 + y);
                spend(&mut self.passes, 1)?;
                spend(
                    &mut self.text_bytes,
                    layer["text"].as_str().ok_or(UNSUPPORTED)?.len(),
                )?;
                let mut letters = Letters { book, canvas };
                trace_outlines(
                    (self.width, self.height),
                    layer,
                    x,
                    y,
                    alpha,
                    self.regular,
                    self.bold,
                    &mut letters,
                )
            }
            _ => Err(UNSUPPORTED.into()),
        }
    }

    fn vector(
        &mut self,
        book: &mut Book,
        canvas: &mut Canvas,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend: Option<&'static str>,
    ) -> Result<(), String> {
        fields(layer, &["paths", "fill", "stroke"])?;
        let (x, y) = offset(layer)?;
        let at = (origin.0 + x, origin.1 + y);
        let fill = match &layer["fill"] {
            Value::Null => None,
            f => {
                keys(f, &["type", "color", "opacity"])?;
                if f["type"] != "solid" {
                    return Err("Only solid vector fills are supported".into());
                }
                Some((rgb(&f["color"])?, alpha * unit(&f["opacity"])?))
            }
        };
        let stroke = match &layer["stroke"] {
            Value::Null => None,
            s => {
                // The proof's own check, so both outputs accept the same strokes.
                let (_, style) = stroke_style(s, alpha)?;
                Some((rgb(&s["color"])?, alpha * unit(&s["opacity"])?, style))
            }
        };
        // Like the proof, each fill and stroke blends with what is already painted, including
        // this layer's earlier paints. The saved state keeps the mode from later layers.
        if blend.is_some() {
            canvas.raw("q\n");
        }
        for path in layer["paths"].as_array().ok_or(UNSUPPORTED)? {
            let Some((path, odd)) = self.outline(path, false)? else {
                continue;
            };
            let pad = 2. + stroke.as_ref().map_or(0., |(_, _, style)| style.width);
            let bounds = path.bounds();
            let w = (bounds.width() + pad).ceil().min(self.width as f32) as usize;
            let h = (bounds.height() + pad).ceil().min(self.height as f32) as usize;
            spend(&mut self.vector_area, w * h)?;
            if let Some((color, a)) = fill {
                canvas.blend(book, a, blend)?;
                canvas.fill_rgb(unit_rgb(color))?;
                canvas.shape(&path, at)?;
                canvas.raw(if odd { "f*\n" } else { "f\n" });
            }
            if let Some((color, a, style)) = &stroke {
                canvas.blend(book, *a, blend)?;
                canvas.stroke_rgb(unit_rgb(*color))?;
                let cap = match style.line_cap {
                    LineCap::Butt => 0,
                    LineCap::Round => 1,
                    LineCap::Square => 2,
                };
                // The proof only builds miter, round and bevel joins.
                let join = if matches!(style.line_join, LineJoin::Round) {
                    1
                } else if matches!(style.line_join, LineJoin::Bevel) {
                    2
                } else {
                    0
                };
                canvas.nums(&[style.width])?;
                canvas.raw(&format!("w {cap} J {join} j "));
                canvas.nums(&[style.miter_limit])?;
                canvas.raw("M\n");
                canvas.shape(&path, at)?;
                canvas.raw("S\n");
            }
        }
        if blend.is_some() {
            canvas.raw("Q\n");
        }
        Ok(())
    }

    fn pattern(
        &mut self,
        book: &mut Book,
        canvas: &mut Canvas,
        layer: &Value,
        origin: Origin,
        alpha: f32,
    ) -> Result<(), String> {
        fields(
            layer,
            &[
                "fillType",
                "patternImageId",
                "patternScale",
                "patternRotation",
            ],
        )?;
        // Validated only: the browser export ignores a fill layer's own transform.
        offset(layer)?;
        let scale = match &layer["patternScale"] {
            Value::Null => 1.,
            s => s
                .as_f64()
                .filter(|s| (0.05..=64.).contains(s))
                .ok_or(UNSUPPORTED)? as f32,
        };
        if !(layer["patternRotation"].is_null() || layer["patternRotation"].as_f64() == Some(0.)) {
            return Err("Rotated patterns are not supported".into());
        }
        spend(&mut self.passes, 1)?;
        let (id, chunk) = match (layer["fillType"].as_str(), layer["patternImageId"].as_str()) {
            (Some("pattern"), Some(id)) => {
                (id, self.chunks.get(id).ok_or("Missing pattern raster")?)
            }
            _ => return Err("Only pattern fill layers are supported".into()),
        };
        // The proof samples scaled tiles bilinearly and unscaled ones on whole pixels.
        let smooth = scale != 1.;
        // Interpolating an opaque copy blends colors the proof weights by alpha.
        if canvas.matte && smooth && partial(chunk, true) {
            return Err(SCALED_BASE.into());
        }
        let image = book.image(Some(id), chunk, smooth, canvas.matte, &[])?;
        if !canvas.matte && partial(chunk, smooth) {
            canvas.translucent = true;
        }
        // A pattern matrix maps to its content stream's default space. On the page that
        // space is y up, so the flip is repeated there. Group forms are drawn under the flip.
        let height = self.height as f32;
        let matrix = if canvas.top {
            [scale, 0., 0., -scale, origin.0, height - origin.1].map(|v| v * self.points_per_pixel)
        } else {
            [scale, 0., 0., scale, origin.0, origin.1]
        };
        let pattern = book.tiling(image, chunk.width, chunk.height, matrix)?;
        // Both the tiling and the board-sized rectangle start at the enclosing group origin.
        canvas.raw("q\n");
        canvas.alpha(book, alpha)?;
        canvas.pattern(pattern);
        canvas.nums(&[origin.0, origin.1, self.width as f32, height])?;
        canvas.raw("re f\nQ\n");
        Ok(())
    }

    fn raster(
        &mut self,
        book: &mut Book,
        canvas: &mut Canvas,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend: Option<&'static str>,
    ) -> Result<(), String> {
        let (x, y) = offset(layer)?;
        let (x, y) = (origin.0 + x, origin.1 + y);
        if x.fract() != 0. || y.fract() != 0. {
            return Err("Raster layers must sit on whole pixels".into());
        }
        let source;
        let embedded;
        let (id, chunk) = if layer["type"] == "smart-object" {
            source = super::embedded(layer, &mut self.vector_area)?;
            embedded = source.chunk();
            (None, &embedded)
        } else {
            fields(layer, &["imageChunkId", "width", "height", "alphaLock"])?;
            if !matches!(layer["alphaLock"], Value::Null | Value::Bool(_)) {
                return Err(UNSUPPORTED.into());
            }
            let id = layer["imageChunkId"].as_str().ok_or(UNSUPPORTED)?;
            let chunk = self.chunks.get(id).ok_or("Missing raster data")?;
            if layer["width"].as_u64() != Some(chunk.width.into())
                || layer["height"].as_u64() != Some(chunk.height.into())
            {
                return Err("Raster chunk dimensions differ from the layer".into());
            }
            (Some(id), chunk)
        };
        let effects = super::adjustments(&layer["effects"])?;
        let (left, top) = (x as i64, y as i64);
        let visible = |at: i64, len: u32, side: u32| {
            (at + i64::from(len)).clamp(0, side.into()) - at.clamp(0, side.into())
        };
        let w = visible(left, chunk.width, self.width);
        let h = visible(top, chunk.height, self.height);
        // Wholly off the board: nothing of it can show, as in the proof.
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        spend(&mut self.vector_area, (w * h) as usize)?;
        spend(&mut self.passes, effects.len())?;
        let area = chunk.width as usize * chunk.height as usize;
        spend(&mut self.vector_area, area * effects.len())?;
        let image = book.image(id, chunk, false, canvas.matte, &effects)?;
        if !canvas.matte && partial(chunk, false) {
            canvas.translucent = true;
        }
        let (tw, th) = (chunk.width as f32, chunk.height as f32);
        canvas.raw("q\n");
        canvas.blend(book, alpha, blend)?;
        // Image space is y up, so row 0 lands on the layer's top edge.
        canvas.nums(&[tw, 0., 0., -th, x, y + th])?;
        canvas.raw("cm\n");
        canvas.xobject(image);
        canvas.raw("Q\n");
        Ok(())
    }

    /// Clip operators for a vector mask, or `None` when an empty path clips everything away.
    fn mask(&mut self, mask: &Value, origin: Origin) -> Result<Option<Vec<u8>>, String> {
        if mask["type"] != "vector" {
            return Err("Only vector clip masks are supported".into());
        }
        fields(mask, &["paths", "fill", "stroke"])?;
        // Only the paths and transform matter, as in the proof.
        let (x, y) = offset(mask)?;
        let at = (origin.0 + x, origin.1 + y);
        let paths = mask["paths"].as_array().ok_or(UNSUPPORTED)?;
        spend(&mut self.passes, paths.len().max(1))?;
        let paths = paths
            .iter()
            .map(|p| self.outline(p, true))
            .collect::<Result<Vec<_>, _>>()?;
        // Each path narrows the clip, with its own nonzero or even-odd rule.
        let mut clip = Vec::new();
        for path in &paths {
            let Some((path, odd)) = path else {
                return Ok(None);
            };
            shape_ops(&mut clip, path, at)?;
            clip.extend_from_slice(if *odd { b"W* n\n" } else { b"W n\n" });
        }
        Ok(Some(clip))
    }

    /// The proof's path reading, kept identical so both outputs trace the same outline.
    fn outline(&mut self, path: &Value, mask: bool) -> Result<Option<(Path, bool)>, String> {
        keys(path, &["id", "segments", "closed", "fillRule"])?;
        let odd = super::even_odd(path)?;
        let segments = path["segments"].as_array().ok_or(UNSUPPORTED)?;
        spend(&mut self.segments, segments.len())?;
        if !segments.first().is_some_and(|s| s["type"] == "move") {
            return Err("Paths must start with a move".into());
        }
        let mut builder = PathBuilder::new();
        for s in segments {
            let at = |x: &str, y: &str| Ok::<_, String>((coord(&s[x])?, coord(&s[y])?));
            match s["type"].as_str() {
                Some("move") => {
                    keys(s, &["type", "x", "y"])?;
                    let (x, y) = at("x", "y")?;
                    builder.move_to(x, y);
                }
                Some("line") => {
                    keys(s, &["type", "x", "y"])?;
                    let (x, y) = at("x", "y")?;
                    builder.line_to(x, y);
                }
                Some("cubic") => {
                    keys(s, &["type", "cp1x", "cp1y", "cp2x", "cp2y", "x", "y"])?;
                    let (x1, y1) = at("cp1x", "cp1y")?;
                    let (x2, y2) = at("cp2x", "cp2y")?;
                    let (x, y) = at("x", "y")?;
                    builder.cubic_to(x1, y1, x2, y2, x, y);
                }
                Some("close") => {
                    keys(s, &["type"])?;
                    builder.close();
                }
                _ => {
                    return Err(
                        "Only move, line, cubic and close path segments are supported".into(),
                    )
                }
            }
        }
        if super::implicit_mask_close(path, segments, mask)? {
            builder.close();
        }
        Ok(builder.finish().map(|p| (p, odd)))
    }
}

/// Writes the shared text layout as glyph outline forms.
struct Letters<'b> {
    book: &'b mut Book,
    canvas: &'b mut Canvas,
}

impl OutlineSink for Letters<'_> {
    fn outlines(&mut self, run: PlacedOutlines<'_>) -> Result<(), String> {
        let mut forms = BTreeMap::new();
        for &(index, _, _) in run.placed {
            if let Entry::Vacant(slot) = forms.entry(index) {
                let path = run.paths.get(index).ok_or("Glyph outline out of range")?;
                slot.insert(self.book.glyph(path)?);
            }
        }
        let canvas = &mut *self.canvas;
        canvas.raw("q\n");
        if let Some(rect) = run.clip {
            canvas.nums(&[rect.left(), rect.top(), rect.width(), rect.height()])?;
            canvas.raw("re W n\n");
        }
        // Glyph forms are not groups, so each glyph fills with this alpha on its own, like
        // the proof's separate glyph fills.
        canvas.alpha(&mut *self.book, run.alpha)?;
        canvas.fill_rgb(run.color)?;
        for &(index, dx, dy) in run.placed {
            canvas.raw("q ");
            canvas.nums(&[run.scale, 0., 0., -run.scale, dx, dy])?;
            canvas.raw("cm ");
            canvas.xobject(forms[&index]);
            canvas.raw("Q\n");
        }
        canvas.raw("Q\n");
        Ok(())
    }
}

/// A content stream being written, with the resources it names.
struct Canvas {
    ops: Vec<u8>,
    used: BTreeSet<(u8, usize)>,
    /// The page's own stream, whose default space is y up.
    top: bool,
    /// An opaque copy of a clipping base: every alpha is 1 and images drop their soft masks.
    matte: bool,
    /// A clipping run. The proof paints it over its base, but here it starts empty.
    run: bool,
    /// Whether anything may be partly transparent where it is painted, rather than leaving
    /// each point either opaque or untouched, ignoring antialiased edges.
    translucent: bool,
}

impl Canvas {
    fn new(top: bool) -> Self {
        Self {
            ops: Vec::new(),
            used: BTreeSet::new(),
            top,
            matte: false,
            run: false,
            translucent: false,
        }
    }

    fn raw(&mut self, text: &str) {
        self.ops.extend_from_slice(text.as_bytes());
    }

    fn nums(&mut self, values: &[f32]) -> Result<(), String> {
        for &value in values {
            real(&mut self.ops, value)?;
        }
        Ok(())
    }

    fn shape(&mut self, path: &Path, at: Origin) -> Result<(), String> {
        shape_ops(&mut self.ops, path, at)
    }

    /// Sets both alpha constants. Every painting operator is preceded by one.
    fn alpha(&mut self, book: &mut Book, alpha: f32) -> Result<(), String> {
        self.blend(book, alpha, None)
    }

    /// Sets both alpha constants and, unless `None`, a blend mode that the caller must scope
    /// with `q`/`Q`. Separable modes keep alpha a union, so coverage is unchanged.
    fn blend(
        &mut self,
        book: &mut Book,
        alpha: f32,
        mode: Option<&'static str>,
    ) -> Result<(), String> {
        let alpha = if self.matte { 1. } else { alpha };
        self.translucent |= alpha < 1.;
        let id = book.state(alpha, mode)?;
        self.state(id);
        Ok(())
    }

    fn state(&mut self, id: usize) {
        self.used.insert((b'G', id));
        self.raw(&format!("/G{id} gs\n"));
    }

    fn xobject(&mut self, id: usize) {
        self.used.insert((b'X', id));
        self.raw(&format!("/X{id} Do\n"));
    }

    fn pattern(&mut self, id: usize) {
        self.used.insert((b'P', id));
        self.raw(&format!("/Pattern cs /P{id} scn\n"));
    }

    fn fill_rgb(&mut self, color: [f32; 3]) -> Result<(), String> {
        self.raw("/CS0 cs ");
        self.nums(&color)?;
        self.raw("sc\n");
        Ok(())
    }

    fn stroke_rgb(&mut self, color: [f32; 3]) -> Result<(), String> {
        self.raw("/CS0 CS ");
        self.nums(&color)?;
        self.raw("SC\n");
        Ok(())
    }
}

/// The proof's clipping result, `over` source-atop `base`: the run's color where the base has
/// coverage, over the base's own color, with the base's alpha everywhere. Both canvases are in
/// board space, and `matte` is the base's opaque copy when the base is partly transparent.
fn atop(
    book: &mut Book,
    base: Canvas,
    over: Canvas,
    matte: Option<Canvas>,
    width: u32,
    height: u32,
) -> Result<Canvas, String> {
    let shape = book.group(&base, width, height)?;
    // Set in a board-space stream, so the mask group lines up with the base it was drawn as.
    let mask = book.soft_mask(shape)?;
    let run = book.group(&over, width, height)?;
    let mut out = Canvas::new(false);
    match matte {
        // Where the base is opaque, the masked run over it is the run over the base; where it
        // is empty, nothing shows. The base keeps its alpha either way.
        None => {
            out.alpha(book, 1.)?;
            out.xobject(shape);
            out.raw("q\n");
            out.state(mask);
            out.xobject(run);
            out.raw("Q\n");
        }
        // The run over the opaque copy, masked once as a group by the base's alpha, is the
        // proof's opaque base under the run with the base's alpha restored.
        Some(mut lit) => {
            lit.alpha(book, 1.)?;
            lit.xobject(run);
            let lit = book.group(&lit, width, height)?;
            out.raw("q\n");
            out.state(mask);
            out.xobject(lit);
            out.raw("Q\n");
            out.translucent = true;
        }
    }
    Ok(out)
}

/// The proof's blend modes as PDF names, with `None` for normal. Like the proof, anything else
/// is refused.
fn blend_mode(mode: &Value) -> Result<Option<&'static str>, String> {
    match mode.as_str() {
        Some("normal") => Ok(None),
        Some("multiply") => Ok(Some("Multiply")),
        Some("screen") => Ok(Some("Screen")),
        Some("darken") => Ok(Some("Darken")),
        Some("lighten") => Ok(Some("Lighten")),
        _ => Err("Unsupported blend mode".into()),
    }
}

/// Whether a chunk drawn with or without smoothing leaves partial alpha, beyond edges.
fn partial(chunk: &Chunk, smooth: bool) -> bool {
    chunk
        .data
        .chunks_exact(4)
        .any(|p| p[3] != 255 && (smooth || p[3] != 0))
}

/// Path construction operators for `path` moved by `at`. Quadratic segments, which only glyph
/// outlines contain, become the equivalent cubics.
fn shape_ops(out: &mut Vec<u8>, path: &Path, (dx, dy): Origin) -> Result<(), String> {
    let (mut start, mut last) = ((0f32, 0f32), (0f32, 0f32));
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                reals(out, &[p.x + dx, p.y + dy])?;
                out.extend_from_slice(b"m\n");
                start = (p.x, p.y);
                last = start;
            }
            PathSegment::LineTo(p) => {
                reals(out, &[p.x + dx, p.y + dy])?;
                out.extend_from_slice(b"l\n");
                last = (p.x, p.y);
            }
            PathSegment::QuadTo(c, p) => {
                let toward = |from: f32, control: f32| from + (control - from) * (2. / 3.);
                reals(
                    out,
                    &[
                        toward(last.0, c.x) + dx,
                        toward(last.1, c.y) + dy,
                        toward(p.x, c.x) + dx,
                        toward(p.y, c.y) + dy,
                        p.x + dx,
                        p.y + dy,
                    ],
                )?;
                out.extend_from_slice(b"c\n");
                last = (p.x, p.y);
            }
            PathSegment::CubicTo(a, b, p) => {
                reals(
                    out,
                    &[a.x + dx, a.y + dy, b.x + dx, b.y + dy, p.x + dx, p.y + dy],
                )?;
                out.extend_from_slice(b"c\n");
                last = (p.x, p.y);
            }
            PathSegment::Close => {
                out.extend_from_slice(b"h\n");
                last = start;
            }
        }
    }
    Ok(())
}

fn unit_rgb(color: [u8; 3]) -> [f32; 3] {
    color.map(|c| f32::from(c) / 255.)
}

/// A PDF real: fixed point with up to six decimals, never an exponent.
fn real_text(value: f32) -> Result<String, String> {
    let value = f64::from(value);
    if !value.is_finite() || value.abs() > 1.0e9 {
        return Err("A coordinate is outside the PDF number range".into());
    }
    let mut text = format!("{value:.6}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".into();
    }
    Ok(text)
}

fn real(out: &mut Vec<u8>, value: f32) -> Result<(), String> {
    out.extend_from_slice(real_text(value)?.as_bytes());
    out.push(b' ');
    Ok(())
}

fn reals(out: &mut Vec<u8>, values: &[f32]) -> Result<(), String> {
    for &value in values {
        real(out, value)?;
    }
    Ok(())
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).map_err(|e| e.to_string())?;
    encoder.finish().map_err(|e| e.to_string())
}

/// The document's objects. Object 1 is the catalog, 2 the page tree, and resource names carry
/// their object number, as /G for graphics states, /X for XObjects and /P for patterns.
struct Book {
    objects: Vec<Vec<u8>>,
    /// Keyed by chunk id, smoothing and opaque copy.
    images: BTreeMap<(String, bool, bool), usize>,
    /// Keyed by alpha bits and blend mode.
    states: BTreeMap<(u32, Option<&'static str>), usize>,
    /// The ICC-based RGB color space every color and image uses.
    space: usize,
    size: usize,
}

impl Book {
    fn new(icc: &[u8]) -> Result<Self, String> {
        let mut book = Book {
            objects: vec![Vec::new(), Vec::new()],
            images: BTreeMap::new(),
            states: BTreeMap::new(),
            space: 0,
            size: 0,
        };
        let profile = book.stream(" /N 3 /Alternate /DeviceRGB", icc)?;
        book.space = book.object(format!("[/ICCBased {profile} 0 R]").into_bytes())?;
        Ok(book)
    }

    fn object(&mut self, body: Vec<u8>) -> Result<usize, String> {
        self.size = self
            .size
            .checked_add(body.len() + 64)
            .filter(|&size| size <= MAX_PDF)
            .ok_or(PDF_TOO_LARGE)?;
        self.objects.push(body);
        Ok(self.objects.len())
    }

    /// A Flate stream; `dict` holds the entries besides its filter and length.
    fn stream(&mut self, dict: &str, data: &[u8]) -> Result<usize, String> {
        let packed = deflate(data)?;
        let mut body = format!(
            "<<{dict} /Filter /FlateDecode /Length {} >>\nstream\n",
            packed.len()
        )
        .into_bytes();
        body.extend_from_slice(&packed);
        body.extend_from_slice(b"\nendstream");
        self.object(body)
    }

    fn resources(&self, used: &BTreeSet<(u8, usize)>) -> String {
        let mut dict = format!("<< /ColorSpace << /CS0 {} 0 R >>", self.space);
        for (kind, label) in [(b'G', "ExtGState"), (b'X', "XObject"), (b'P', "Pattern")] {
            let mut ids = used.iter().filter(|(k, _)| *k == kind).peekable();
            if ids.peek().is_none() {
                continue;
            }
            dict += &format!(" /{label} <<");
            for (_, id) in ids {
                dict += &format!(" /{}{id} {id} 0 R", kind as char);
            }
            dict += " >>";
        }
        dict + " >>"
    }

    fn state(&mut self, alpha: f32, mode: Option<&'static str>) -> Result<usize, String> {
        let key = (alpha.to_bits(), mode);
        if let Some(&id) = self.states.get(&key) {
            return Ok(id);
        }
        let a = real_text(alpha)?;
        let bm = mode.map_or(String::new(), |m| format!(" /BM /{m}"));
        let id = self.object(format!("<< /Type /ExtGState /CA {a} /ca {a}{bm} >>").into_bytes())?;
        self.states.insert(key, id);
        Ok(id)
    }

    /// A lossless image of a chunk's straight RGBA: Flate RGB plus a Flate alpha soft mask
    /// unless every pixel is opaque. An opaque copy (`matte`) keeps the RGB alone.
    fn image(
        &mut self,
        id: Option<&str>,
        chunk: &Chunk,
        smooth: bool,
        matte: bool,
        effects: &[super::Effect],
    ) -> Result<usize, String> {
        // A shared chunk can be adjusted differently in each layer.
        let key = id
            .filter(|_| effects.is_empty())
            .map(|s| (s.to_owned(), smooth, matte));
        if let Some(&object) = key.as_ref().and_then(|k| self.images.get(k)) {
            return Ok(object);
        }
        let pixels = chunk.width as usize * chunk.height as usize;
        let mut color = Vec::with_capacity(pixels * 3);
        let mut alpha = Vec::with_capacity(pixels);
        for p in chunk.data.chunks_exact(4) {
            if effects.is_empty() {
                color.extend_from_slice(&p[..3]);
            } else if p[3] == 0 {
                color.extend_from_slice(&[0; 3]);
            } else {
                let mut pixel = tiny_skia::ColorU8::from_rgba(p[0], p[1], p[2], p[3]).premultiply();
                super::adjust_pixel(&mut pixel, effects);
                let rgb = pixel.demultiply();
                color.extend_from_slice(&[rgb.red(), rgb.green(), rgb.blue()]);
            }
            alpha.push(p[3]);
        }
        let (w, h) = (chunk.width, chunk.height);
        let head = format!(" /Type /XObject /Subtype /Image /Width {w} /Height {h}");
        let mut dict = format!(
            "{head} /ColorSpace {} 0 R /BitsPerComponent 8 /Interpolate {smooth}",
            self.space
        );
        if !matte && alpha.iter().any(|&a| a != 255) {
            let soft = self.stream(
                &format!(
                    "{head} /ColorSpace /DeviceGray /BitsPerComponent 8 /Interpolate {smooth}"
                ),
                &alpha,
            )?;
            dict += &format!(" /SMask {soft} 0 R");
        }
        let object = self.stream(&dict, &color)?;
        if let Some(key) = key {
            self.images.insert(key, object);
        }
        Ok(object)
    }

    /// A graphics state with both alpha constants at 1 that masks painting by the alpha of
    /// `group`, a transparency group form read in the space where the state is set.
    fn soft_mask(&mut self, group: usize) -> Result<usize, String> {
        self.object(
            format!(
                "<< /Type /ExtGState /CA 1 /ca 1 \
                 /SMask << /Type /Mask /S /Alpha /G {group} 0 R >> >>"
            )
            .into_bytes(),
        )
    }

    /// A colored tiling pattern repeating `image` every `width` by `height` pattern units.
    fn tiling(
        &mut self,
        image: usize,
        width: u32,
        height: u32,
        matrix: [f32; 6],
    ) -> Result<usize, String> {
        let matrix = matrix
            .iter()
            .map(|&v| real_text(v))
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        let cell = format!("q {width} 0 0 -{height} 0 {height} cm /X{image} Do Q\n");
        self.stream(
            &format!(
                " /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 \
                 /BBox [0 0 {width} {height}] /XStep {width} /YStep {height} /Matrix [{matrix}] \
                 /Resources << /XObject << /X{image} {image} 0 R >> >>"
            ),
            cell.as_bytes(),
        )
    }

    /// An isolated, non-knockout transparency group the size of the board.
    fn group(&mut self, canvas: &Canvas, width: u32, height: u32) -> Result<usize, String> {
        let resources = self.resources(&canvas.used);
        let space = self.space;
        self.stream(
            &format!(
                " /Type /XObject /Subtype /Form /BBox [0 0 {width} {height}] \
                 /Group << /Type /Group /S /Transparency /I true /K false /CS {space} 0 R >> \
                 /Resources {resources}"
            ),
            &canvas.ops,
        )
    }

    /// A glyph outline in font units, filled nonzero with the caller's color and alpha.
    fn glyph(&mut self, path: &Path) -> Result<usize, String> {
        let mut ops = Vec::new();
        shape_ops(&mut ops, path, (0., 0.))?;
        ops.extend_from_slice(b"f\n");
        let b = path.bounds();
        let bbox = [b.left() - 1., b.top() - 1., b.right() + 1., b.bottom() + 1.]
            .iter()
            .map(|&v| real_text(v))
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        self.stream(
            &format!(" /Type /XObject /Subtype /Form /BBox [{bbox}] /Resources << >>"),
            &ops,
        )
    }

    fn finish(mut self, pages: &[usize]) -> Result<Vec<u8>, String> {
        self.objects[0] = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
        let kids = pages
            .iter()
            .map(|p| format!("{p} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");
        self.objects[1] =
            format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes();
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (i, body) in self.objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        let count = self.objects.len() + 1;
        out.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n")
                .as_bytes(),
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reals_are_short_fixed_point_numbers() {
        for (value, text) in [
            (0., "0"),
            (-0., "0"),
            (10., "10"),
            (-2.5, "-2.5"),
            (0.01, "0.01"),
            (1. / 3., "0.333333"),
            (-0.000_000_1, "0"),
            (65_536.25, "65536.25"),
        ] {
            assert_eq!(real_text(value).unwrap(), text, "{value}");
        }
        assert!(real_text(f32::NAN).is_err());
        assert!(real_text(f32::INFINITY).is_err());
        assert!(real_text(2.0e9).is_err());
    }

    #[test]
    fn quadratic_glyph_segments_become_equal_cubics() {
        let mut b = PathBuilder::new();
        b.move_to(0., 0.);
        b.quad_to(30., 60., 60., 0.);
        b.close();
        let path = b.finish().unwrap();
        let mut out = Vec::new();
        shape_ops(&mut out, &path, (1., 2.)).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "1 2 m\n21 42 41 42 61 2 c\nh\n"
        );
    }
}
