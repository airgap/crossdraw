use super::checked::{self, Chunk, Project};
use super::{
    Brush, Drawing, Edit, Point, Stroke, DEFAULT_BRUSH, MAX_POINTS, MAX_RASTER, MAX_STROKES,
    MAX_TRAVEL,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const HEADER: &[u8] = b"DESIGN\x03\0\0\0\0\0";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const UNSUPPORTED: &str = "This preview supports ink and full-canvas raster layers only";

pub(super) fn now() -> Result<String, String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| e.to_string())
}

impl Stroke {
    fn layer(&self, width: u32, height: u32) -> Value {
        // Keep decimal web slider values such as 0.3 stable across an f32 round trip.
        let opacity: Value =
            serde_json::from_str(&self.opacity.to_string()).expect("valid layer opacity");
        let mut layer = json!({
            "id":self.id,"name":self.name,
            "visible":!self.hidden,"locked":false,"opacity":opacity,"blendMode":self.blend,
            "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"effects":self.effects
        });
        if self.raster.is_some() {
            layer["type"] = json!("raster");
            layer["imageChunkId"] = json!(self.path_id);
            layer["width"] = json!(width);
            layer["height"] = json!(height);
            return layer;
        }

        let mut segments = Vec::new();
        let mut stops = Vec::new();
        let mut length = 0.0_f64;
        let mut last = self.points[0];
        for (i, p) in self.points.iter().enumerate() {
            length += p.distance(last);
            segments.push(json!({"type":if i==0 {"move"} else {"line"}, "x":p.x,"y":p.y}));
            stops.push([length, f64::from(p.width)]);
            last = *p;
        }
        if self.points.len() == 1 {
            // The web renderer needs a round-capped zero-length line for a tap.
            segments.push(json!({"type":"line","x":last.x,"y":last.y}));
            stops.push([1., f64::from(last.width)]);
        } else {
            for stop in &mut stops {
                stop[0] /= length;
            }
        }
        layer["type"] = json!("vector");
        layer["paths"] = json!([{"id":self.path_id,"segments":segments,"closed":false}]);
        layer["fill"] = Value::Null;
        layer["stroke"] = json!({"width":self.brush.diameter,"color":format!("#{:06x}",self.brush.rgb),
            "opacity":1,"position":"center","linecap":"round","linejoin":"round","miterLimit":10,"widthProfile":stops});
        layer
    }
}

impl Drawing {
    pub(super) fn valid_metadata(&self) -> bool {
        self.title.len() <= 128
            && matches!(
                self.unit.as_deref(),
                None | Some("px" | "in" | "cm" | "mm" | "pt")
            )
            && self.dpi.is_none_or(|dpi| dpi.is_finite() && dpi > 0.)
    }

    fn document(&self, modified: &str) -> Value {
        let layers: Vec<_> = self
            .strokes
            .iter()
            .map(|s| s.layer(self.width, self.height))
            .collect();
        let mut metadata = json!({"title":self.title,"author":"","created":self.created,"modified":modified,
            "colorspace":"srgb","width":self.width,"height":self.height});
        if let Some(unit) = &self.unit {
            metadata["unit"] = json!(unit);
        }
        if let Some(dpi) = self.dpi {
            metadata["dpi"] = json!(dpi);
        }
        let mut doc = json!({
            "id":self.id,"metadata":metadata,
            "artboards":[{"id":self.board,"name":"Artboard 1","x":0,"y":0,"width":self.width,"height":self.height,
                "backgroundColor":"#ffffff","layers":layers}],
            "assets":{"gradients":[],"patterns":[],"colors":[]}
        });
        if let Some(t) = self.animation() {
            doc["artboards"][0]["animation"] = json!(t);
        }
        doc
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the current stroke before saving".into());
        }
        let mut chunks = BTreeMap::new();
        let mut remaining = MAX_RASTER;
        for layer in &self.strokes {
            if let Some(data) = &layer.raster {
                remaining = remaining
                    .checked_sub(data.len())
                    .ok_or("Raster data exceeds 8 MiB")?;
                let chunk = Chunk {
                    width: self.width,
                    height: self.height,
                    data,
                };
                if data.len() != self.pixels.len()
                    || chunks.insert(layer.path_id.as_str(), chunk).is_some()
                {
                    return Err("Invalid or duplicate raster data".into());
                }
            }
        }
        let project = Project {
            document: self.document(&now()?),
            chunks,
        };
        let mut bytes = HEADER.to_vec();
        bytes.extend([0; 4]);
        rmp_serde::encode::write_named(&mut bytes, &project).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("Project exceeds 16 MiB".into());
        }
        let len = (bytes.len() - 16) as u32;
        bytes[12..16].copy_from_slice(&len.to_le_bytes());
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 16
            || !bytes.starts_with(HEADER)
            || bytes.len() > MAX_BYTES
            || bytes[12..16] != ((bytes.len() - 16) as u32).to_le_bytes()
        {
            return Err("Expected a complete uncompressed .crow v3 file up to 16 MiB".into());
        }
        let Project {
            document: doc,
            mut chunks,
        } = checked::read(&bytes[16..])?;
        let board = &doc["artboards"][0];
        let dimension = |k: &str| {
            board[k]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or(UNSUPPORTED)
        };
        let mut drawing = Self::new(dimension("width")?, dimension("height")?)?;
        let mut ids = HashSet::new();
        let mut id = |v: &Value| {
            let text = v.as_str().ok_or(UNSUPPORTED)?;
            if text.is_empty() || text == "__proto__" || !ids.insert(text.to_owned()) {
                return Err("Invalid or repeated project ID");
            }
            Ok(text.to_owned())
        };
        drawing.id = id(&doc["id"])?;
        drawing.board = id(&board["id"])?;
        drawing.created = doc["metadata"]["created"]
            .as_str()
            .ok_or(UNSUPPORTED)?
            .to_owned();
        let modified = doc["metadata"]["modified"].as_str().ok_or(UNSUPPORTED)?;
        drawing.title = doc["metadata"]["title"]
            .as_str()
            .ok_or(UNSUPPORTED)?
            .to_owned();
        drawing.unit = doc["metadata"]["unit"].as_str().map(str::to_owned);
        drawing.dpi = doc["metadata"]["dpi"].as_f64();
        if !drawing.valid_metadata() {
            return Err(UNSUPPORTED.into());
        }
        if let Some(t) = board.get("animation") {
            let timeline: super::Timeline =
                serde_json::from_value(t.clone()).map_err(|_| UNSUPPORTED)?;
            timeline.validate()?;
            drawing.animation = Some(Box::new(timeline));
        }
        let mut count = 0;
        let mut travel = 0.;
        for layer in board["layers"].as_array().ok_or(UNSUPPORTED)? {
            if drawing.strokes.len() >= MAX_STROKES {
                return Err(UNSUPPORTED.into());
            }
            let path = &layer["paths"][0];
            let raster = layer["type"] == "raster";
            let mut stroke = Stroke {
                brush: DEFAULT_BRUSH,
                length: 0.,
                hidden: !layer["visible"].as_bool().ok_or(UNSUPPORTED)?,
                name: layer["name"].as_str().ok_or(UNSUPPORTED)?.to_owned(),
                id: id(&layer["id"])?,
                path_id: id(if raster {
                    &layer["imageChunkId"]
                } else {
                    &path["id"]
                })?,
                points: Vec::new(),
                raster: None,
                effects: serde_json::from_value(layer["effects"].clone())
                    .map_err(|_| UNSUPPORTED)?,
                opacity: layer["opacity"].as_f64().ok_or(UNSUPPORTED)? as f32,
                blend: serde_json::from_value(layer["blendMode"].clone())
                    .map_err(|_| UNSUPPORTED)?,
            };
            super::effects::validate(&stroke.effects)?;
            if !(0.0..=1.0).contains(&stroke.opacity) {
                return Err(UNSUPPORTED.into());
            }
            if raster {
                let chunk = chunks
                    .remove(stroke.path_id.as_str())
                    .ok_or("Missing raster data")?;
                if chunk.width != drawing.width
                    || chunk.height != drawing.height
                    || chunk.data.len() != drawing.pixels.len()
                {
                    return Err(
                        "Raster chunk dimensions or byte count differ from the canvas".into(),
                    );
                }
                stroke.raster = Some(chunk.data.to_vec());
            } else {
                let segments = path["segments"].as_array().ok_or(UNSUPPORTED)?;
                let profile = layer["stroke"]["widthProfile"]
                    .as_array()
                    .ok_or(UNSUPPORTED)?;
                if segments.len() < 2 || segments.len() != profile.len() {
                    return Err(UNSUPPORTED.into());
                }
                let mut length = 0.;
                let mut points: Vec<Point> = Vec::new();
                for (s, p) in segments.iter().zip(profile) {
                    let point = Point {
                        x: s["x"].as_f64().ok_or(UNSUPPORTED)? as f32,
                        y: s["y"].as_f64().ok_or(UNSUPPORTED)? as f32,
                        width: p[1].as_f64().ok_or(UNSUPPORTED)? as f32,
                    };
                    if !(0.0..=drawing.width as f32).contains(&point.x)
                        || !(0.0..=drawing.height as f32).contains(&point.y)
                        || !(0.15..=1.).contains(&point.width)
                    {
                        return Err(UNSUPPORTED.into());
                    }
                    if let Some(last) = points.last() {
                        let step = point.distance(*last);
                        if step == 0. {
                            if segments.len() == 2 {
                                break;
                            }
                            return Err(UNSUPPORTED.into());
                        }
                        length += step;
                    }
                    count += 1;
                    if count > MAX_POINTS || travel + length > MAX_TRAVEL {
                        return Err(UNSUPPORTED.into());
                    }
                    points.push(point);
                }
                travel += length;
                let rgb = layer["stroke"]["color"]
                    .as_str()
                    .and_then(|s| s.strip_prefix('#'))
                    .ok_or(UNSUPPORTED)?;
                let brush = Brush {
                    rgb: u32::from_str_radix(rgb, 16).map_err(|_| UNSUPPORTED)?,
                    diameter: layer["stroke"]["width"].as_f64().ok_or(UNSUPPORTED)? as f32,
                };
                brush.validate()?;
                stroke.brush = brush;
                stroke.points = points;
                stroke.length = length;
            }
            drawing
                .undo
                .push_back(Edit::Remove(vec![drawing.strokes.len()]));
            drawing.strokes.push(stroke);
        }
        // Extra references, styles or transforms must not disappear during a save.
        if !chunks.is_empty() || !checked::equivalent(&drawing.document(modified), &doc) {
            return Err(UNSUPPORTED.into());
        }
        drawing.replay();
        Ok(drawing)
    }
}
