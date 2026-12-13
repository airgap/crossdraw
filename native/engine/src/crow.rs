use super::checked;
use super::{Brush, Drawing, Edit, Point, Stroke, MAX_POINTS, MAX_STROKES, MAX_TRAVEL};
use serde_json::{json, Value};
use std::collections::HashSet;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const HEADER: &[u8] = b"DESIGN\x03\0\0\0\0\0";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const UNSUPPORTED: &str = "This preview can only edit native ink projects";

pub(super) fn now() -> Result<String, String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| e.to_string())
}

impl Stroke {
    fn layer(&self) -> Value {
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
        json!({
            "type":"vector","id":self.id,"name":self.name,
            "visible":!self.hidden,"locked":false,"opacity":1,"blendMode":"normal",
            "transform":{"x":0,"y":0,"scaleX":1,"scaleY":1,"rotation":0},"effects":[],
            "paths":[{"id":self.path_id,"segments":segments,"closed":false}],
            "fill":null,
            "stroke":{"width":self.brush.diameter,"color":format!("#{:06x}",self.brush.rgb),
                "opacity":1,"position":"center","linecap":"round","linejoin":"round","miterLimit":10,"widthProfile":stops}
        })
    }
}

impl Drawing {
    fn document(&self, modified: &str) -> Value {
        let layers: Vec<_> = self.strokes.iter().map(Stroke::layer).collect();
        json!({
            "id":self.id,"metadata":{"title":"Native ink","author":"","created":self.created,"modified":modified,
            "colorspace":"srgb","width":self.width,"height":self.height},
            "artboards":[{"id":self.board,"name":"Artboard 1","x":0,"y":0,"width":self.width,"height":self.height,
                "backgroundColor":"#ffffff","layers":layers}],
            "assets":{"gradients":[],"patterns":[],"colors":[]}
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if self.pending.is_some() {
            return Err("Finish the current stroke before saving".into());
        }
        let mut bytes = HEADER.to_vec();
        bytes.extend([0; 4]);
        rmp_serde::encode::write_named(&mut bytes, &self.document(&now()?))
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("Native ink preview file exceeds 16 MiB".into());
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
        let doc = checked::read(&bytes[16..])?;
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
            let text = v["id"].as_str().ok_or(UNSUPPORTED)?;
            if text.is_empty() || !ids.insert(text.to_owned()) {
                return Err("Invalid or repeated project ID");
            }
            Ok(text.to_owned())
        };
        drawing.id = id(&doc)?;
        drawing.board = id(board)?;
        drawing.created = doc["metadata"]["created"]
            .as_str()
            .ok_or(UNSUPPORTED)?
            .to_owned();
        let modified = doc["metadata"]["modified"].as_str().ok_or(UNSUPPORTED)?;
        let mut count = 0;
        let mut travel = 0.;
        for layer in board["layers"].as_array().ok_or(UNSUPPORTED)? {
            let path = &layer["paths"][0];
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
                if count > MAX_POINTS
                    || travel + length > MAX_TRAVEL
                    || drawing.strokes.len() >= MAX_STROKES
                {
                    return Err(UNSUPPORTED.into());
                }
                points.push(point);
            }
            travel += length;
            drawing
                .undo
                .push_back(Edit::Remove(vec![drawing.strokes.len()]));
            let rgb = layer["stroke"]["color"]
                .as_str()
                .and_then(|s| s.strip_prefix('#'))
                .ok_or(UNSUPPORTED)?;
            let brush = Brush {
                rgb: u32::from_str_radix(rgb, 16).map_err(|_| UNSUPPORTED)?,
                diameter: layer["stroke"]["width"].as_f64().ok_or(UNSUPPORTED)? as f32,
            };
            brush.validate()?;
            drawing.strokes.push(Stroke {
                brush,
                length,
                hidden: !layer["visible"].as_bool().ok_or(UNSUPPORTED)?,
                name: layer["name"].as_str().ok_or(UNSUPPORTED)?.to_owned(),
                id: id(layer)?,
                path_id: id(path)?,
                points,
            });
        }
        // Reject silent losses (extra boards, styles, transforms, chunks, etc.) before rendering.
        if !checked::equivalent(&drawing.document(modified), &doc) {
            return Err(UNSUPPORTED.into());
        }
        drawing.replay();
        Ok(drawing)
    }
}
