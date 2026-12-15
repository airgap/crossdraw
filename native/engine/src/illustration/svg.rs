//! Editable SVG of one static artboard from a browser .crow file. Only content that plain SVG
//! keeps as vectors with the browser's look is written. Anything else refuses the export.
use super::{
    coord, empty, fields, keys, offset, rgb, spend, unit, MAX_LAYERS, MAX_PASSES, MAX_SEGMENTS,
    MAX_SIDE, TOO_LARGE, UNSUPPORTED,
};
use crate::checked::Chunk;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::collections::BTreeMap;

// Each visible tile pixel run becomes one rectangle.
const MAX_TILE: u32 = 256;
const MAX_RUNS: usize = 65_536;

type Origin = (f64, f64);

/// SVG text for artboard `index`. Layers keep their stacking, groups, translations, path
/// segments and solid styles; opacity and masks composite as in the browser's export.
pub fn export_svg(bytes: &[u8], index: usize) -> Result<String, String> {
    let project = super::ink::project(bytes, &[index])?;
    let doc = &project.document;
    if !doc["metadata"]["iccProfile"].is_null() {
        return Err("Embedded working profiles are unsupported in SVG export".into());
    }
    // Hex colors in SVG are sRGB, so other working spaces would change every color.
    if doc["metadata"]["colorspace"] != "srgb" {
        return Err("SVG export supports sRGB documents only".into());
    }
    let board = doc["artboards"]
        .as_array()
        .and_then(|boards| boards.get(index))
        .ok_or("Choose an existing artboard")?;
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
        ],
    )?;
    let side = |k: &str| {
        board[k]
            .as_u64()
            .filter(|v| (1..=MAX_SIDE).contains(v))
            .ok_or(TOO_LARGE)
    };
    let (width, height) = (side("width")?, side("height")?);
    let background = hex(rgb(&board["backgroundColor"])?);
    let mut svg = Svg {
        out: String::new(),
        chunks: &project.chunks,
        symbols: &doc["symbols"],
        symbol_depth: 0,
        embedded_pixels: crate::crow::MAX_BYTES / 4,
        width,
        height,
        layers: MAX_LAYERS,
        segments: MAX_SEGMENTS,
        passes: MAX_PASSES,
        runs: MAX_RUNS,
        ids: 0,
    };
    svg.line(
        0,
        &format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
        ),
    );
    svg.line(
        1,
        &format!("<rect width=\"{width}\" height=\"{height}\" fill=\"{background}\"/>"),
    );
    let layers = board["layers"].as_array().ok_or(UNSUPPORTED)?;
    svg.stack(layers, (0., 0.), 1)?;
    svg.line(0, "</svg>");
    Ok(svg.out)
}

struct Svg<'a> {
    out: String,
    symbols: &'a Value,
    symbol_depth: usize,
    embedded_pixels: usize,
    chunks: &'a BTreeMap<&'a str, Chunk<'a>>,
    width: u64,
    height: u64,
    layers: usize,
    segments: usize,
    // Mask paths, as in the proof. Each one nests another group around the layer.
    passes: usize,
    runs: usize,
    ids: usize,
}

impl Svg<'_> {
    fn line(&mut self, depth: usize, text: &str) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn id(&mut self, kind: &str) -> String {
        self.ids += 1;
        format!("{kind}-{}", self.ids)
    }

    fn stack(&mut self, layers: &[Value], origin: Origin, depth: usize) -> Result<(), String> {
        for layer in layers {
            self.layer(layer, origin, depth)?;
        }
        Ok(())
    }

    fn layer(&mut self, layer: &Value, origin: Origin, depth: usize) -> Result<(), String> {
        spend(&mut self.layers, 1)?;
        layer.as_object().ok_or(UNSUPPORTED)?;
        let kind = match layer["type"].as_str() {
            Some(kind @ ("group" | "symbol-instance" | "smart-object" | "vector" | "fill")) => kind,
            Some("raster") => return Err("Raster layers cannot be exported as vectors".into()),
            Some("text") => {
                return Err("Text layers are not supported: SVG text lays out differently".into())
            }
            _ => return Err("SVG export supports group, vector and fill layers only".into()),
        };
        // Hidden layers stay in the file, so they must be as exportable as visible ones.
        if !matches!(layer["clipToBelow"], Value::Null | Value::Bool(false)) {
            return Err("Clipping groups are not supported".into());
        }
        let visible = layer["visible"].as_bool().ok_or(UNSUPPORTED)?;
        let opacity = fraction(&layer["opacity"])?;
        if layer["blendMode"] != "normal" || !empty(&layer["effects"]) {
            return Err("Blend modes and layer effects are not supported".into());
        }
        if !layer["maskDefault"].is_null()
            || !(layer["maskType"].is_null() || layer["maskType"] == "vector")
        {
            return Err("Only vector clip masks are supported".into());
        }
        let (x, y) = translation(layer)?;
        // The browser places a comic frame's mask inside the frame's own transform.
        let frame = match (kind, &layer["comicFrame"]) {
            (_, Value::Null) => None,
            ("group", Value::Object(_)) => {
                keys(&layer["comicFrame"], &["width", "height", "gutter", "kind"])?;
                Some((x, y))
            }
            _ => return Err(UNSUPPORTED.into()),
        };
        let clips = match &layer["mask"] {
            Value::Null => Vec::new(),
            mask => {
                if !mask["visible"].as_bool().ok_or(UNSUPPORTED)? {
                    return Err("Hidden masks are not supported: SVG cannot keep them".into());
                }
                self.clips(mask, frame, depth)?
            }
        };
        let hidden = if visible { "" } else { " display=\"none\"" };
        // Clips apply in the parent's coordinates, outside the layer's own transform.
        for (i, id) in clips.iter().enumerate() {
            let lead = if i == 0 { hidden } else { "" };
            self.line(depth + i, &format!("<g{lead} clip-path=\"url(#{id})\">"));
        }
        let inner = depth + clips.len();
        let display = if clips.is_empty() { hidden } else { "" };
        // Like the browser, groups and masked layers composite once with their opacity.
        // Other layers multiply it into each fill and stroke, which overlap unisolated.
        let isolated =
            matches!(kind, "group" | "symbol-instance" | "smart-object") || !clips.is_empty();
        let mut attrs = display.to_owned();
        if kind != "fill" {
            if let Some(t) = translate(x, y) {
                attrs.push_str(&format!(" transform=\"{t}\""));
            }
            if isolated {
                attrs.push_str(&attribute("opacity", opacity));
            }
        }
        match kind {
            "symbol-instance" => {
                if self.symbol_depth >= super::MAX_DEPTH {
                    return Err(super::COMPLEX.into());
                }
                let children = super::symbol_layers(self.symbols, layer)?;
                self.line(inner, &format!("<g{attrs}>"));
                self.symbol_depth += 1;
                self.stack(children, (origin.0 + x, origin.1 + y), inner + 1)?;
                self.symbol_depth -= 1;
                self.line(inner, "</g>");
            }
            "smart-object" => {
                let image = super::embedded(layer, &mut self.embedded_pixels)?;
                let png = crate::export::encode_png(
                    image.width,
                    image.height,
                    png::ColorType::Rgba,
                    &image.bytes,
                    None,
                )?;
                self.line(
                    inner,
                    &format!(
                        r#"<image{attrs} width="{}" height="{}" href="data:image/png;base64,{}"/>"#,
                        image.width,
                        image.height,
                        STANDARD.encode(png)
                    ),
                );
            }
            "group" => {
                fields(layer, &["children", "comicFrame"])?;
                let children = layer["children"].as_array().ok_or(UNSUPPORTED)?;
                self.line(inner, &format!("<g{attrs}>"));
                self.stack(children, (origin.0 + x, origin.1 + y), inner + 1)?;
                self.line(inner, "</g>");
            }
            "vector" => {
                self.line(inner, &format!("<g{attrs}>"));
                self.vector(layer, if isolated { 1. } else { opacity }, inner + 1)?;
                self.line(inner, "</g>");
            }
            // A single rectangle never overlaps itself, so isolation does not matter.
            _ => self.fill(layer, origin, opacity, &attrs, inner)?,
        }
        for i in (0..clips.len()).rev() {
            self.line(depth + i, "</g>");
        }
        Ok(())
    }

    // One clip per path: nested clips intersect, as each browser clip narrows the last.
    fn clips(
        &mut self,
        mask: &Value,
        frame: Option<Origin>,
        depth: usize,
    ) -> Result<Vec<String>, String> {
        if mask["type"] != "vector" {
            return Err("Only vector clip masks are supported".into());
        }
        // Only the mask's paths and transform matter: the browser clips to them and fills white.
        fields(mask, &["paths", "fill", "stroke"])?;
        let parts = frame
            .into_iter()
            .chain(Some(translation(mask)?))
            .filter_map(|(x, y)| translate(x, y))
            .collect::<Vec<_>>();
        let transform = if parts.is_empty() {
            String::new()
        } else {
            format!(" transform=\"{}\"", parts.join(" "))
        };
        let paths = mask["paths"].as_array().ok_or(UNSUPPORTED)?;
        // An empty mask leaves the layer whole but isolated, which plain SVG cannot record.
        if paths.is_empty() {
            return Err("Masks without paths are not supported".into());
        }
        // Unbounded nesting would indent every inner line once more per path, so the output
        // would grow with the square of the path count and pass XML parsers' depth limits.
        spend(&mut self.passes, paths.len())?;
        let mut ids = Vec::new();
        for path in paths {
            let (d, evenodd) = self.path(path)?;
            let id = self.id("clip");
            let rule = if evenodd {
                " clip-rule=\"evenodd\""
            } else {
                ""
            };
            self.line(
                depth,
                &format!(
                    "<defs><clipPath id=\"{id}\"><path d=\"{d}\"{transform}{rule}/></clipPath></defs>"
                ),
            );
            ids.push(id);
        }
        Ok(ids)
    }

    fn vector(&mut self, layer: &Value, alpha: f64, depth: usize) -> Result<(), String> {
        fields(layer, &["paths", "fill", "stroke"])?;
        let fill = match &layer["fill"] {
            Value::Null => "fill=\"none\"".to_owned(),
            f => {
                keys(f, &["type", "color", "opacity"])?;
                if f["type"] != "solid" {
                    return Err("Only solid vector fills are supported".into());
                }
                format!(
                    "fill=\"{}\"{}",
                    hex(rgb(&f["color"])?),
                    attribute("fill-opacity", alpha * fraction(&f["opacity"])?)
                )
            }
        };
        let stroke = match &layer["stroke"] {
            Value::Null => String::new(),
            s => {
                // Shares the proof's checks: plain centered strokes with known caps and joins.
                super::stroke(s, 1.)?;
                let width = s["width"].as_f64().ok_or(UNSUPPORTED)?;
                let cap = s["linecap"].as_str().ok_or(UNSUPPORTED)?;
                let join = s["linejoin"].as_str().ok_or(UNSUPPORTED)?;
                // The browser never sets the canvas miter limit, so its default of 10 applies.
                let miter = if join == "miter" {
                    " stroke-miterlimit=\"10\""
                } else {
                    ""
                };
                format!(
                    " stroke=\"{}\" stroke-width=\"{}\"{} stroke-linecap=\"{cap}\" stroke-linejoin=\"{join}\"{miter}",
                    hex(rgb(&s["color"])?),
                    number(width),
                    attribute("stroke-opacity", alpha * fraction(&s["opacity"])?)
                )
            }
        };
        for path in layer["paths"].as_array().ok_or(UNSUPPORTED)? {
            let (d, evenodd) = self.path(path)?;
            let rule = if evenodd {
                " fill-rule=\"evenodd\""
            } else {
                ""
            };
            self.line(depth, &format!("<path d=\"{d}\" {fill}{rule}{stroke}/>"));
        }
        Ok(())
    }

    fn fill(
        &mut self,
        layer: &Value,
        origin: Origin,
        opacity: f64,
        attrs: &str,
        depth: usize,
    ) -> Result<(), String> {
        let (width, height) = (self.width, self.height);
        // Both start at the enclosing group origin; the browser ignores the layer's own transform.
        let paint = match layer["fillType"].as_str() {
            Some("solid") => {
                fields(layer, &["fillType", "color"])?;
                hex(rgb(&layer["color"])?)
            }
            Some("pattern") => {
                fields(
                    layer,
                    &[
                        "fillType",
                        "patternImageId",
                        "patternScale",
                        "patternRotation",
                    ],
                )?;
                // Scaled tiles are resampled by the browser; pixel rectangles stay sharp.
                if !(layer["patternScale"].is_null() || layer["patternScale"].as_f64() == Some(1.))
                {
                    return Err("Only unscaled patterns are supported".into());
                }
                if !(layer["patternRotation"].is_null()
                    || layer["patternRotation"].as_f64() == Some(0.))
                {
                    return Err("Rotated patterns are not supported".into());
                }
                if origin.0.fract() != 0. || origin.1.fract() != 0. {
                    return Err("Patterns must start on whole pixels".into());
                }
                let id = layer["patternImageId"].as_str().ok_or(UNSUPPORTED)?;
                let chunks = self.chunks;
                let tile = chunks.get(id).ok_or("Missing pattern raster")?;
                let id = self.id("pattern");
                self.tile(tile, &id, depth)?;
                format!("url(#{id})")
            }
            _ => return Err("Only solid and pattern fill layers are supported".into()),
        };
        self.line(
            depth,
            &format!(
                "<rect width=\"{width}\" height=\"{height}\" fill=\"{paint}\"{}{attrs}/>",
                attribute("fill-opacity", opacity)
            ),
        );
        Ok(())
    }

    // Chunks hold straight RGBA, so each run keeps its color and alpha exactly at 1×.
    fn tile(&mut self, tile: &Chunk, id: &str, depth: usize) -> Result<(), String> {
        const INVALID: &str = "Invalid raster chunk";
        let (w, h) = (tile.width, tile.height);
        if !(1..=MAX_TILE).contains(&w) || !(1..=MAX_TILE).contains(&h) {
            return Err("Pattern tiles must be 1 to 256 pixels per side".into());
        }
        let stride = w as usize * 4;
        if tile.data.len() != stride * h as usize {
            return Err(INVALID.into());
        }
        self.line(
            depth,
            &format!(
                "<defs><pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" width=\"{w}\" height=\"{h}\">"
            ),
        );
        for (y, row) in tile.data.chunks_exact(stride).enumerate() {
            let pixels = row.chunks_exact(4).collect::<Vec<_>>();
            let mut x = 0;
            while x < pixels.len() {
                let pixel = pixels[x];
                let end = pixels[x..]
                    .iter()
                    .position(|p| *p != pixel)
                    .map_or(pixels.len(), |n| x + n);
                if pixel[3] > 0 {
                    spend(&mut self.runs, 1)?;
                    self.line(
                        depth + 1,
                        &format!(
                            "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"1\" fill=\"{}\"{}/>",
                            end - x,
                            hex([pixel[0], pixel[1], pixel[2]]),
                            attribute("fill-opacity", f64::from(pixel[3]) / 255.)
                        ),
                    );
                }
                x = end;
            }
        }
        self.line(depth, "</pattern></defs>");
        Ok(())
    }

    // Path data keeps every coordinate and handle exactly as saved.
    fn path(&mut self, path: &Value) -> Result<(String, bool), String> {
        keys(path, &["id", "segments", "closed", "fillRule"])?;
        let evenodd = super::even_odd(path)?;
        let segments = path["segments"].as_array().ok_or(UNSUPPORTED)?;
        spend(&mut self.segments, segments.len())?;
        if !segments.first().is_some_and(|s| s["type"] == "move") {
            return Err("Paths must start with a move".into());
        }
        let mut d = Vec::with_capacity(segments.len());
        for s in segments {
            let at = |x: &str, y: &str| {
                Ok::<_, String>(format!(
                    "{} {}",
                    number(exact(&s[x])?),
                    number(exact(&s[y])?)
                ))
            };
            d.push(match s["type"].as_str() {
                Some("move") => {
                    keys(s, &["type", "x", "y"])?;
                    format!("M{}", at("x", "y")?)
                }
                Some("line") => {
                    keys(s, &["type", "x", "y"])?;
                    format!("L{}", at("x", "y")?)
                }
                Some("cubic") => {
                    keys(s, &["type", "cp1x", "cp1y", "cp2x", "cp2y", "x", "y"])?;
                    format!(
                        "C{} {} {}",
                        at("cp1x", "cp1y")?,
                        at("cp2x", "cp2y")?,
                        at("x", "y")?
                    )
                }
                Some("close") => {
                    keys(s, &["type"])?;
                    "Z".to_owned()
                }
                _ => {
                    return Err(
                        "Only move, line, cubic and close path segments are supported".into(),
                    )
                }
            });
        }
        // Either reading of `closed` gives the same outline only when it agrees with the segments.
        let closed = segments.last().is_some_and(|s| s["type"] == "close");
        if path["closed"].as_bool() != Some(closed) {
            return Err("A path's closed flag must match its last segment".into());
        }
        Ok((d.join(" "), evenodd))
    }
}

// The proof's checks, keeping the saved f64 instead of its f32 rendering value.
fn translation(layer: &Value) -> Result<Origin, String> {
    offset(layer)?;
    let t = &layer["transform"];
    Ok((exact(&t["x"])?, exact(&t["y"])?))
}

fn exact(value: &Value) -> Result<f64, String> {
    coord(value)?;
    value.as_f64().ok_or_else(|| UNSUPPORTED.into())
}

fn fraction(value: &Value) -> Result<f64, String> {
    unit(value)?;
    value.as_f64().ok_or_else(|| UNSUPPORTED.into())
}

fn translate(x: f64, y: f64) -> Option<String> {
    (x != 0. || y != 0.).then(|| format!("translate({} {})", number(x), number(y)))
}

fn attribute(name: &str, value: f64) -> String {
    if value < 1. {
        format!(" {name}=\"{}\"", number(value))
    } else {
        String::new()
    }
}

// Both forms print the shortest digits that read back as the same f64. Plain `{}` never uses
// an exponent, so a tiny value such as 5e-324 would take over 300 bytes; the shorter form keeps
// every value exact in at most about 24 bytes. SVG numbers accept either form.
fn number(value: f64) -> String {
    let plain = value.to_string();
    let exponent = format!("{value:e}");
    if exponent.len() < plain.len() {
        exponent
    } else {
        plain
    }
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}
