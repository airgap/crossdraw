//! Read-only proof of one static comic artboard from a browser .crow file. It follows the
//! browser artboard export for a bounded set of layers. Font metrics and antialiasing can differ.
mod filters;
mod ink;
pub mod pdf;
mod svg;
mod type_draw;

pub use ink::sketch;
pub use svg::export_svg;

use crate::checked::Chunk;
use crate::effects::Effect;
use base64::{engine::general_purpose::STANDARD, Engine};
use crossdraw_color::{Image, Profile};
use serde_json::Value;
use std::collections::BTreeMap;
use tiny_skia::{
    BlendMode, Color, ColorU8, FillRule, FilterQuality, IntSize, LineCap, LineJoin, Mask, MaskType,
    Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, Rect, SpreadMode, Stroke, Transform,
};

const UNSUPPORTED: &str =
    "This proof supports translated vector, group, symbol, raster, embedded image, pattern fill and text layers only";
const COMPLEX: &str = "Artboard exceeds the proof's layer, path or compositing limits";
const TOO_LARGE: &str = "Artboard exceeds the proof's size limit";
const MAX_SIDE: u64 = 8192;
const MAX_LAYERS: usize = 4096;
const MAX_SEGMENTS: usize = 262_144;
// Full-canvas operations: isolated buffers, mask paths and pattern fills.
const MAX_PASSES: usize = 64;
// Each nested isolation keeps another full-size buffer alive.
const MAX_DEPTH: usize = 4;
const MAX_COORD: f64 = 65_536.;
const MAX_STROKE: f64 = 1024.;

const COMMON: &[&str] = &[
    "id",
    "name",
    "visible",
    "locked",
    "opacity",
    "blendMode",
    "transform",
    "type",
    "effects",
    "clipToBelow",
    "comicRole",
    "mask",
    "maskType",
];

type Origin = (f32, f32);

/// Opaque PNG of artboard `index` at its full size, tagged with the document's sRGB or Display
/// P3 profile. Pixel values are the document's nominal RGB, as in the browser export.
pub fn render(bytes: &[u8], index: usize, regular: &[u8], bold: &[u8]) -> Result<Vec<u8>, String> {
    render_page(bytes, index, regular, bold, true)
}

/// Straight-alpha PNG with the artboard paper omitted. Painted background layers remain.
pub fn render_transparent(
    bytes: &[u8],
    index: usize,
    regular: &[u8],
    bold: &[u8],
) -> Result<Vec<u8>, String> {
    render_page(bytes, index, regular, bold, false)
}

fn render_page(
    bytes: &[u8],
    index: usize,
    regular: &[u8],
    bold: &[u8],
    paper: bool,
) -> Result<Vec<u8>, String> {
    let project = ink::project(bytes, &[index])?;
    let doc = &project.document;
    if !doc["metadata"]["iccProfile"].is_null() {
        return Err("Embedded working profiles are unsupported in comic proofs".into());
    }
    if regular.len().max(bold.len()) > 16 * 1024 * 1024 {
        return Err("Use font files up to 16 MiB".into());
    }
    let profile = match doc["metadata"]["colorspace"].as_str() {
        Some("srgb") => Profile::srgb()?,
        Some("p3") => Profile::display_p3()?,
        _ => return Err("Unsupported document color space".into()),
    };
    let board = doc["artboards"]
        .as_array()
        .and_then(|boards| boards.get(index))
        .ok_or("Choose an existing artboard")?;
    artboard_fields(board)?;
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
    let tiles = project
        .chunks
        .iter()
        .map(|(id, chunk)| Ok((*id, tile(chunk)?)))
        .collect::<Result<_, String>>()?;
    let mut canvas = Pixmap::new(width, height).ok_or(TOO_LARGE)?;
    let [r, g, b] = rgb(&board["backgroundColor"])?;
    if paper {
        canvas.fill(Color::from_rgba8(r, g, b, 255));
    }
    let mut proof = Proof {
        width,
        height,
        tiles,
        symbols: &doc["symbols"],
        regular,
        bold,
        layers: MAX_LAYERS,
        segments: MAX_SEGMENTS,
        passes: MAX_PASSES,
        text_bytes: 256 * 1024,
        vector_area: 256 * 1024 * 1024,
    };
    let layers = board["layers"].as_array().ok_or(UNSUPPORTED)?;
    proof.stack(&mut canvas, layers, (0., 0.), 0)?;
    let mut pixels = canvas.take();
    if !paper {
        // PNG stores straight channels. Leave fully transparent pixels canonical black.
        for p in pixels.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
    let dpi = match &doc["metadata"]["dpi"] {
        Value::Null => None,
        value => Some(value.as_f64().ok_or("Invalid document resolution")?),
    };
    Image::new(width, height, pixels, profile)?
        .png_with_dimensions(crate::export::pixel_dimensions(dpi)?)
}

struct Proof<'a> {
    width: u32,
    height: u32,
    tiles: BTreeMap<&'a str, Pixmap>,
    symbols: &'a Value,
    regular: &'a [u8],
    bold: &'a [u8],
    layers: usize,
    segments: usize,
    passes: usize,
    text_bytes: usize,
    vector_area: usize,
}

impl Proof<'_> {
    fn stack(
        &mut self,
        target: &mut Pixmap,
        layers: &[Value],
        origin: Origin,
        depth: usize,
    ) -> Result<(), String> {
        let mut next = 0;
        while next < layers.len() {
            let layer = &layers[next];
            next += 1;
            spend(&mut self.layers, 1)?;
            let orphan = clips(layer)?;
            // Like the browser, the clipped layers directly above a base form its run.
            let start = next;
            while let Some(above) = layers.get(next) {
                if !clips(above)? {
                    break;
                }
                spend(&mut self.layers, 1)?;
                next += 1;
            }
            // A run with no base below it in this list is never drawn, as in the browser.
            if !orphan {
                self.layer(target, layer, &layers[start..next], origin, depth)?;
            }
        }
        Ok(())
    }

    // Composites `layer` with the clipping `run` above it, which is empty for unclipped layers.
    fn layer(
        &mut self,
        target: &mut Pixmap,
        layer: &Value,
        run: &[Value],
        origin: Origin,
        depth: usize,
    ) -> Result<(), String> {
        let visible = layer["visible"].as_bool().ok_or(UNSUPPORTED)?;
        let opacity = unit(&layer["opacity"])?;
        // A hidden or fully transparent base hides its whole clipping run, as in the browser.
        if !visible || opacity == 0. {
            return Ok(());
        }
        let blend_mode = match layer["blendMode"].as_str() {
            Some("normal") => BlendMode::SourceOver,
            Some("multiply") => BlendMode::Multiply,
            Some("screen") => BlendMode::Screen,
            Some("darken") => BlendMode::Darken,
            Some("lighten") => BlendMode::Lighten,
            _ => return Err("Unsupported blend mode".into()),
        };
        let normal = blend_mode == BlendMode::SourceOver;
        // Only raster layers take effects here, and `raster` accepts only color adjustments.
        if !empty(&layer["effects"]) && layer["type"] != "raster" {
            return Err("Unsupported layer effects".into());
        }
        // maskDefault grays the uncovered area; alpha masks composite the mask as a layer.
        if !layer["maskDefault"].is_null()
            || !(layer["maskType"].is_null() || layer["maskType"] == "vector")
        {
            return Err("Only vector clip masks are supported".into());
        }
        let mask = match &layer["mask"] {
            Value::Null => None,
            m => m["visible"].as_bool().ok_or(UNSUPPORTED)?.then_some(m),
        };
        if layer["type"] == "filter" {
            if !normal || depth != 0 || !layer["mask"].is_null() || !run.is_empty() || clips(layer)?
            {
                return Err("Only standalone artboard filters are supported".into());
            }
            spend(&mut self.passes, 1)?;
            return filters::apply(target, layer);
        }
        let instance = layer["type"] == "symbol-instance";
        let group = instance || layer["type"] == "group";
        if !group && mask.is_none() && run.is_empty() {
            return self.leaf(target, layer, origin, opacity, blend_mode);
        }
        // Like the browser, groups, masked layers and clipping bases render alone, then
        // composite once with their opacity and mask. Painting children straight onto the target
        // would differ where they overlap under partial opacity or anti-aliased mask edges.
        // A clipping run isolates its base even when every clipped layer is hidden.
        if depth == MAX_DEPTH {
            return Err(COMPLEX.into());
        }
        spend(&mut self.passes, 1)?;
        let children = if instance {
            Some(symbol_layers(self.symbols, layer)?)
        } else if group {
            fields(layer, &["children", "comicFrame"])?;
            Some(layer["children"].as_array().ok_or(UNSUPPORTED)?.as_slice())
        } else {
            None
        };
        // A single unmodified child needs no intermediate surface. Quantizing
        // its edge coverage twice can change RGB by one on a solid background.
        if let Some([child]) = children {
            // A blending child must see the group's transparent backdrop.
            if normal
                && child["blendMode"] == "normal"
                && opacity == 1.
                && mask.is_none()
                && run.is_empty()
                && layer["comicFrame"].is_null()
                && !clips(child)?
            {
                let (x, y) = offset(layer)?;
                return self.stack(
                    target,
                    std::slice::from_ref(child),
                    (origin.0 + x, origin.1 + y),
                    depth + 1,
                );
            }
        }
        let mut buffer = Pixmap::new(self.width, self.height).ok_or(TOO_LARGE)?;
        let mut placement = origin;
        if let Some(children) = children {
            let (x, y) = offset(layer)?;
            let inner = (origin.0 + x, origin.1 + y);
            self.stack(&mut buffer, children, inner, depth + 1)?;
            // The browser places a comic frame's mask inside the frame's own transform.
            match layer["comicFrame"] {
                Value::Null => {}
                Value::Object(_) => {
                    keys(&layer["comicFrame"], &["width", "height", "gutter", "kind"])?;
                    placement = inner;
                }
                _ => return Err(UNSUPPORTED.into()),
            }
        } else {
            self.leaf(&mut buffer, layer, origin, 1., BlendMode::SourceOver)?;
        }
        if !run.is_empty() {
            // Clipped layers sit in the base's parent, not inside a group base.
            self.clip(&mut buffer, run, origin, depth + 1)?;
        }
        // The base's own mask applies after its clipping run, before its opacity.
        let clip = mask.map(|m| self.mask(m, placement)).transpose()?;
        let paint = PixmapPaint {
            opacity,
            blend_mode,
            ..PixmapPaint::default()
        };
        target.draw_pixmap(
            0,
            0,
            buffer.as_ref(),
            &paint,
            Transform::identity(),
            clip.as_ref(),
        );
        Ok(())
    }

    // The browser makes the isolated base opaque in its straight colors, composites each clipped
    // layer onto it as an unclipped layer of its own, then restores the base's alpha. Clipped
    // layers thus blend with the base's colors, and only the base's coverage shows.
    fn clip(
        &mut self,
        buffer: &mut Pixmap,
        run: &[Value],
        origin: Origin,
        depth: usize,
    ) -> Result<(), String> {
        // Keeping the base's coverage and rewriting every pixel is another full-canvas pass.
        spend(&mut self.passes, 1)?;
        let coverage = Mask::from_pixmap(buffer.as_ref(), MaskType::Alpha);
        for pixel in buffer.pixels_mut() {
            // getImageData reports uncovered pixels as transparent black.
            let c = match pixel.alpha() {
                0 => ColorU8::from_rgba(0, 0, 0, 0),
                _ => pixel.demultiply(),
            };
            *pixel = ColorU8::from_rgba(c.red(), c.green(), c.blue(), 255).premultiply();
        }
        for layer in run {
            self.layer(buffer, layer, &[], origin, depth)?;
        }
        // Every pixel is still opaque, so this sets each alpha to the base's.
        buffer.apply_mask(&coverage);
        Ok(())
    }

    fn leaf(
        &mut self,
        target: &mut Pixmap,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend_mode: BlendMode,
    ) -> Result<(), String> {
        match layer["type"].as_str() {
            Some("vector") => self.vector(target, layer, origin, alpha, blend_mode),
            Some("fill") => self.pattern(target, layer, origin, alpha, blend_mode),
            Some("raster" | "smart-object") => {
                self.raster(target, layer, origin, alpha, blend_mode)
            }
            Some("text") => {
                // Text on a path takes its placement from the guide layer instead.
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
                type_draw::paint(
                    target,
                    layer,
                    (x, y),
                    alpha,
                    blend_mode,
                    self.regular,
                    self.bold,
                )?;
                Ok(())
            }
            _ => Err(UNSUPPORTED.into()),
        }
    }

    fn vector(
        &mut self,
        target: &mut Pixmap,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend_mode: BlendMode,
    ) -> Result<(), String> {
        fields(layer, &["paths", "fill", "stroke"])?;
        let (x, y) = offset(layer)?;
        let at = Transform::from_translate(origin.0 + x, origin.1 + y);
        let mut fill = match &layer["fill"] {
            Value::Null => None,
            f => {
                keys(f, &["type", "color", "opacity"])?;
                if f["type"] != "solid" {
                    return Err("Only solid vector fills are supported".into());
                }
                Some(solid(rgb(&f["color"])?, alpha * unit(&f["opacity"])?))
            }
        };
        let mut stroke = match &layer["stroke"] {
            Value::Null => None,
            s => Some(stroke(s, alpha)?),
        };
        // Browser canvas blends each fill and stroke against the pixels already on the page.
        if let Some(paint) = &mut fill {
            paint.blend_mode = blend_mode;
        }
        if let Some((paint, _)) = &mut stroke {
            paint.blend_mode = blend_mode;
        }
        for path in layer["paths"].as_array().ok_or(UNSUPPORTED)? {
            let Some((path, rule)) = self.path(path, false)? else {
                continue;
            };
            // Repeated full-page fills can exhaust the renderer with very few segments.
            let pad = 2. + stroke.as_ref().map_or(0., |(_, style)| style.width);
            let bounds = path.bounds();
            let w = (bounds.width() + pad).ceil().min(self.width as f32) as usize;
            let h = (bounds.height() + pad).ceil().min(self.height as f32) as usize;
            spend(&mut self.vector_area, w * h)?;
            if let Some(paint) = &fill {
                target.fill_path(&path, paint, rule, at, None);
            }
            if let Some((paint, style)) = &stroke {
                target.stroke_path(&path, paint, style, at, None);
            }
        }
        Ok(())
    }

    fn pattern(
        &mut self,
        target: &mut Pixmap,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend_mode: BlendMode,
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
        let tile = match (layer["fillType"].as_str(), layer["patternImageId"].as_str()) {
            (Some("pattern"), Some(id)) => self.tiles.get(id).ok_or("Missing pattern raster")?,
            _ => return Err("Only pattern fill layers are supported".into()),
        };
        let paint = Paint {
            blend_mode,
            shader: Pattern::new(
                tile.as_ref(),
                SpreadMode::Repeat,
                FilterQuality::Bilinear,
                alpha,
                Transform::from_scale(scale, scale),
            ),
            ..Paint::default()
        };
        // Both the tiling and the canvas-sized rectangle start at the enclosing group origin.
        let rect =
            Rect::from_xywh(0., 0., self.width as f32, self.height as f32).ok_or(TOO_LARGE)?;
        target.fill_rect(
            rect,
            &paint,
            Transform::from_translate(origin.0, origin.1),
            None,
        );
        Ok(())
    }

    fn raster(
        &mut self,
        target: &mut Pixmap,
        layer: &Value,
        origin: Origin,
        alpha: f32,
        blend_mode: BlendMode,
    ) -> Result<(), String> {
        let (x, y) = offset(layer)?;
        let (x, y) = (origin.0 + x, origin.1 + y);
        // The browser resamples at fractional offsets, so nominal colors would not survive.
        if x.fract() != 0. || y.fract() != 0. {
            return Err("Raster layers must sit on whole pixels".into());
        }
        let image;
        let tile = if layer["type"] == "smart-object" {
            image = tile(&embedded(layer, &mut self.vector_area)?.chunk())?;
            &image
        } else {
            // Crops and mesh warps change which pixels show. Alpha lock only affects painting.
            fields(layer, &["imageChunkId", "width", "height", "alphaLock"])?;
            if !matches!(layer["alphaLock"], Value::Null | Value::Bool(_)) {
                return Err(UNSUPPORTED.into());
            }
            let id = layer["imageChunkId"].as_str().ok_or(UNSUPPORTED)?;
            let tile = self.tiles.get(id).ok_or("Missing raster data")?;
            if layer["width"].as_u64() != Some(tile.width().into())
                || layer["height"].as_u64() != Some(tile.height().into())
            {
                return Err("Raster chunk dimensions differ from the layer".into());
            }
            tile
        };
        let effects = adjustments(&layer["effects"])?;
        let (x, y) = (x as i64, y as i64);
        let visible = |at: i64, len: u32, side: u32| {
            (at + i64::from(len)).clamp(0, side.into()) - at.clamp(0, side.into())
        };
        let w = visible(x, tile.width(), self.width);
        let h = visible(y, tile.height(), self.height);
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        // Shares the painted-area budget: one chunk may back many full-board layers.
        spend(&mut self.vector_area, (w * h) as usize)?;
        // Per-pixel effects precede the mask, opacity and blend. Several layers can
        // reuse a chunk, so count every enabled pass even for a partially visible tile.
        let adjusted;
        let tile = if effects.is_empty() {
            tile
        } else {
            spend(&mut self.passes, effects.len())?;
            let area = tile.width() as usize * tile.height() as usize;
            spend(&mut self.vector_area, area * effects.len())?;
            adjusted = adjust(tile, &effects);
            &adjusted
        };
        let paint = PixmapPaint {
            blend_mode,
            opacity: alpha,
            ..PixmapPaint::default()
        };
        // Nearest sampling at whole-pixel offsets copies chunk pixels unchanged.
        target.draw_pixmap(
            x as i32,
            y as i32,
            tile.as_ref(),
            &paint,
            Transform::identity(),
            None,
        );
        Ok(())
    }

    fn mask(&mut self, mask: &Value, origin: Origin) -> Result<Mask, String> {
        if mask["type"] != "vector" {
            return Err("Only vector clip masks are supported".into());
        }
        fields(mask, &["paths", "fill", "stroke"])?;
        // Only the mask's paths and transform matter: the browser clips to them and fills white.
        let (x, y) = offset(mask)?;
        let at = Transform::from_translate(origin.0 + x, origin.1 + y);
        let paths = mask["paths"].as_array().ok_or(UNSUPPORTED)?;
        spend(&mut self.passes, paths.len().max(1))?;
        let paths = paths
            .iter()
            .map(|p| self.path(p, true))
            .collect::<Result<Vec<_>, _>>()?;
        let mut clip = Mask::new(self.width, self.height).ok_or(TOO_LARGE)?;
        // Each path narrows the clip. An empty path clips everything away.
        if paths.iter().all(Option::is_some) {
            clip.data_mut().fill(255);
            for (path, rule) in paths.iter().flatten() {
                clip.intersect_path(path, *rule, true, at);
            }
        }
        Ok(clip)
    }

    fn path(&mut self, path: &Value, mask: bool) -> Result<Option<(Path, FillRule)>, String> {
        keys(path, &["id", "segments", "closed", "fillRule"])?;
        let rule = if even_odd(path)? {
            FillRule::EvenOdd
        } else {
            FillRule::Winding
        };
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
        if implicit_mask_close(path, segments, mask)? {
            builder.close();
        }
        Ok(builder.finish().map(|path| (path, rule)))
    }
}

// A clip path always encloses its final contour. For visible strokes an extra
// closing edge would change the artwork, so the flag and segments must agree.
fn implicit_mask_close(path: &Value, segments: &[Value], mask: bool) -> Result<bool, String> {
    let closed = segments.last().is_some_and(|s| s["type"] == "close");
    match path["closed"].as_bool() {
        Some(flag) if flag == closed => Ok(false),
        Some(true) if mask => Ok(true),
        _ => Err("A path's closed flag must match its last segment".into()),
    }
}

fn even_odd(path: &Value) -> Result<bool, String> {
    match (&path["fillRule"], path["fillRule"].as_str()) {
        (Value::Null, _) | (_, Some("nonzero")) => Ok(false),
        (_, Some("evenodd")) => Ok(true),
        _ => Err("Invalid path fill rule".into()),
    }
}

fn stroke(s: &Value, alpha: f32) -> Result<(Paint<'static>, Stroke), String> {
    keys(
        s,
        &[
            "color",
            "opacity",
            "width",
            "position",
            "linecap",
            "linejoin",
            "miterLimit",
            "dasharray",
            "widthProfile",
        ],
    )?;
    // Export strokes every position centered, so only centered strokes keep their look.
    if !(s["position"].is_null() || s["position"] == "center")
        || !empty(&s["dasharray"])
        || !empty(&s["widthProfile"])
        || !(s["miterLimit"].is_null() || s["miterLimit"].is_number())
    {
        return Err("Only plain centered strokes are supported".into());
    }
    let width = s["width"]
        .as_f64()
        .filter(|w| *w > 0. && *w <= MAX_STROKE)
        .ok_or(UNSUPPORTED)? as f32;
    let line_cap = match s["linecap"].as_str() {
        Some("butt") => LineCap::Butt,
        Some("round") => LineCap::Round,
        Some("square") => LineCap::Square,
        _ => return Err(UNSUPPORTED.into()),
    };
    let line_join = match s["linejoin"].as_str() {
        Some("miter") => LineJoin::Miter,
        Some("round") => LineJoin::Round,
        Some("bevel") => LineJoin::Bevel,
        _ => return Err(UNSUPPORTED.into()),
    };
    let style = Stroke {
        width,
        // Export never sets the canvas miterLimit, so its default applies.
        miter_limit: 10.,
        line_cap,
        line_join,
        dash: None,
    };
    Ok((
        solid(rgb(&s["color"])?, alpha * unit(&s["opacity"])?),
        style,
    ))
}

// Chunks hold straight RGBA, as the browser's ImageData.
// Resolve definitions by reference. Each occurrence still consumes the same
// compositing, depth and layer budgets as a group, including recursive links.
fn symbol_layers<'a>(symbols: &'a Value, layer: &Value) -> Result<&'a [Value], String> {
    fields(
        layer,
        &["symbolId", "overrides", "slotContent", "propertyValues"],
    )?;
    for k in ["overrides", "slotContent", "propertyValues"] {
        if !layer[k].is_null() && !layer[k].as_object().is_some_and(serde_json::Map::is_empty) {
            return Err("Custom symbol instances are unsupported".into());
        }
    }
    let id = layer["symbolId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(UNSUPPORTED)?;
    let mut matches = symbols
        .as_array()
        .ok_or("Missing symbol library")?
        .iter()
        .filter(|d| d["id"] == id);
    let definition = matches.next().ok_or("Missing symbol definition")?;
    if matches.next().is_some() {
        return Err("Ambiguous symbol definition".into());
    }
    if !empty(&definition["componentProperties"]) {
        return Err("Dynamic symbol properties are unsupported".into());
    }
    Ok(definition["layers"].as_array().ok_or(UNSUPPORTED)?)
}

struct Embedded {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

impl Embedded {
    fn chunk(&self) -> Chunk<'_> {
        Chunk {
            width: self.width,
            height: self.height,
            data: &self.bytes,
        }
    }
}

fn embedded(layer: &Value, budget: &mut usize) -> Result<Embedded, String> {
    fields(
        layer,
        &[
            "sourceType",
            "linkedPath",
            "linkedHash",
            "embeddedData",
            "cachedWidth",
            "cachedHeight",
            "smartFilters",
        ],
    )?;
    let source = &layer["embeddedData"];
    if layer["sourceType"] == "linked" {
        crate::smart::check_link(
            layer["linkedPath"].as_str().ok_or(UNSUPPORTED)?,
            layer["linkedHash"].as_str().ok_or(UNSUPPORTED)?,
        )?;
    } else if layer["sourceType"] != "embedded"
        || !layer["linkedPath"].is_null()
        || !layer["linkedHash"].is_null()
    {
        return Err(UNSUPPORTED.into());
    }
    if source["format"] != "png" || !empty(&layer["smartFilters"]) {
        return Err("Only unfiltered PNG caches can be proofed".into());
    }
    keys(
        source,
        &["format", "originalWidth", "originalHeight", "data"],
    )?;
    let dimension = |cached: &str, original: &str| {
        layer[cached]
            .as_u64()
            .filter(|n| (1..=MAX_SIDE).contains(n) && Some(*n) == source[original].as_u64())
            .map(|v| v as u32)
            .ok_or("Invalid embedded image dimensions")
    };
    let width = dimension("cachedWidth", "originalWidth")?;
    let height = dimension("cachedHeight", "originalHeight")?;
    let pixels = width as usize * height as usize;
    // A symbol can reference the same off-page source many times.
    spend(budget, pixels)?;
    let data = source["data"]
        .as_str()
        .filter(|s| s.len() == (pixels * 4).div_ceil(3) * 4)
        .ok_or("Incorrect embedded data length")?;
    let bytes = STANDARD.decode(data).map_err(|e| e.to_string())?;
    // Different byte lengths can have the same padded base64 length.
    if bytes.len() != pixels * 4 {
        return Err("Incorrect embedded RGBA length".into());
    }
    Ok(Embedded {
        width,
        height,
        bytes,
    })
}

fn tile(chunk: &Chunk) -> Result<Pixmap, String> {
    const INVALID: &str = "Invalid raster chunk";
    let size = IntSize::from_wh(chunk.width, chunk.height).ok_or(INVALID)?;
    let len = (chunk.width as usize)
        .checked_mul(chunk.height as usize)
        .and_then(|n| n.checked_mul(4));
    if len != Some(chunk.data.len()) {
        return Err(INVALID.into());
    }
    let data = chunk
        .data
        .chunks_exact(4)
        .flat_map(|p| {
            let c = ColorU8::from_rgba(p[0], p[1], p[2], p[3]).premultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Pixmap::from_vec(data, size).ok_or_else(|| INVALID.into())
}

// A layer's web `effects`, refused unless every entry is a color adjustment that
// effects::Effect reproduces exactly. Blurs, shadows and other effects fail to parse.
fn adjustments(value: &Value) -> Result<Vec<Effect>, String> {
    if empty(value) {
        return Ok(Vec::new());
    }
    let mut stack = Vec::new();
    for entry in value.as_array().ok_or("Unsupported layer effects")? {
        if entry["enabled"] == false {
            continue;
        }
        stack.push(
            serde_json::from_value(entry.clone())
                .map_err(|e| format!("Unsupported layer effects: {e}"))?,
        );
    }
    crate::effects::validate(&stack)?;
    Ok(stack)
}

// Like applyEffects, each enabled adjustment reads straight RGBA like getImageData, changes
// only RGB and writes back premultiplied like putImageData. Disabled ones are skipped.
// Transparent pixels stay transparent black, as putImageData stores them.
fn adjust(tile: &Pixmap, effects: &[Effect]) -> Pixmap {
    let mut out = tile.clone();
    for pixel in out.pixels_mut() {
        adjust_pixel(pixel, effects);
    }
    out
}

fn adjust_pixel(pixel: &mut tiny_skia::PremultipliedColorU8, effects: &[Effect]) {
    if pixel.alpha() == 0 {
        return;
    }
    for effect in effects {
        let c = pixel.demultiply();
        let [_, r, g, b] = effect
            .apply(u32::from_be_bytes([0, c.red(), c.green(), c.blue()]))
            .to_be_bytes();
        *pixel = ColorU8::from_rgba(r, g, b, c.alpha()).premultiply();
    }
}

fn solid([r, g, b]: [u8; 3], alpha: f32) -> Paint<'static> {
    let mut color = Color::from_rgba8(r, g, b, 255);
    color.apply_opacity(alpha);
    let mut paint = Paint::default();
    paint.set_color(color);
    paint
}

// Translation only: scaled and rotated layers pivot around bounds the browser computes.
fn offset(layer: &Value) -> Result<Origin, String> {
    let t = &layer["transform"];
    keys(
        t,
        &["x", "y", "scaleX", "scaleY", "rotation", "skewX", "skewY"],
    )?;
    let fixed = |k: &str, v: f64| t[k].as_f64() == Some(v);
    let unset = |k: &str| t[k].is_null() || fixed(k, 0.);
    if !(fixed("scaleX", 1.)
        && fixed("scaleY", 1.)
        && fixed("rotation", 0.)
        && unset("skewX")
        && unset("skewY"))
    {
        return Err("Scaled, rotated or skewed layers are not supported".into());
    }
    Ok((coord(&t["x"])?, coord(&t["y"])?))
}

// Whether a layer clips to the layer below it.
fn clips(layer: &Value) -> Result<bool, String> {
    layer.as_object().ok_or(UNSUPPORTED)?;
    match layer["clipToBelow"] {
        Value::Null | Value::Bool(false) => Ok(false),
        Value::Bool(true) => Ok(true),
        _ => Err(UNSUPPORTED.into()),
    }
}

fn fields(layer: &Value, extra: &[&str]) -> Result<(), String> {
    let map = layer.as_object().ok_or(UNSUPPORTED)?;
    match map
        .keys()
        .find(|k| !COMMON.contains(&k.as_str()) && !extra.contains(&k.as_str()))
    {
        Some(k) => Err(format!("Unsupported layer field \"{k}\"")),
        None => Ok(()),
    }
}

fn artboard_fields(board: &Value) -> Result<(), String> {
    keys(
        board,
        &[
            "id",
            "name",
            "x",
            "y",
            "width",
            "height",
            "backgroundColor",
            "layers",
            "guides",
        ],
    )?;
    // Guide positions affect snapping but never paint into a full-artboard export.
    let guides = &board["guides"];
    if !guides.is_null() {
        keys(guides, &["vertical", "horizontal"])?;
        for axis in ["vertical", "horizontal"] {
            if !guides[axis]
                .as_array()
                .is_some_and(|v| v.iter().all(Value::is_number))
            {
                return Err("Invalid artboard guides".into());
            }
        }
    }
    Ok(())
}

fn keys(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let map = value.as_object().ok_or(UNSUPPORTED)?;
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!("Unsupported field \"{k}\"")),
        None => Ok(()),
    }
}

fn empty(value: &Value) -> bool {
    value.is_null() || value.as_array().is_some_and(Vec::is_empty)
}

fn rgb(value: &Value) -> Result<[u8; 3], String> {
    let hex = value
        .as_str()
        .and_then(|s| s.strip_prefix('#'))
        .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Colors must be #rrggbb")?;
    let [_, r, g, b] = u32::from_str_radix(hex, 16)
        .map_err(|e| e.to_string())?
        .to_be_bytes();
    Ok([r, g, b])
}

fn coord(value: &Value) -> Result<f32, String> {
    value
        .as_f64()
        .filter(|v| v.abs() <= MAX_COORD)
        .map(|v| v as f32)
        .ok_or_else(|| "Coordinates must be numbers within 65536".into())
}

fn unit(value: &Value) -> Result<f32, String> {
    value
        .as_f64()
        .filter(|v| (0.0..=1.).contains(v))
        .map(|v| v as f32)
        .ok_or_else(|| "Opacity must be from 0 to 1".into())
}

fn spend(left: &mut usize, n: usize) -> Result<(), String> {
    *left = left.checked_sub(n).ok_or(COMPLEX)?;
    Ok(())
}
