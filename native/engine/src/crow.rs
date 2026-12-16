use super::checked::{self, Chunk, Project};
use super::{
    Brush, Drawing, Edit, Point, Stroke, Timeline, DEFAULT_BRUSH, MAX_POINTS, MAX_RASTER,
    MAX_STROKES, MAX_TRAVEL,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

pub(super) const HEADER: &[u8] = b"DESIGN\x03\0\0\0\0\0";
pub(super) const MAX_BYTES: usize = 16 * 1024 * 1024;
const UNSUPPORTED: &str = "This preview supports ink and full-canvas raster layers only";

pub(super) fn now() -> Result<String, String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| e.to_string())
}

pub(super) fn payload(bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.len() < 16
        || bytes.len() > MAX_BYTES
        || bytes[..12] != HEADER[..]
        || bytes[12..16] != ((bytes.len() - 16) as u32).to_le_bytes()
    {
        return Err("Expected a complete uncompressed .crow v3 file up to 16 MiB".into());
    }
    Ok(&bytes[16..])
}

pub(super) fn write(project: &Project<'_>) -> Result<Vec<u8>, String> {
    let mut bytes = HEADER.to_vec();
    bytes.extend([0; 4]);
    rmp_serde::encode::write_named(&mut bytes, project).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("Project exceeds 16 MiB".into());
    }
    let len = (bytes.len() - 16) as u32;
    bytes[12..16].copy_from_slice(&len.to_le_bytes());
    Ok(bytes)
}

impl Stroke {
    pub(super) fn layer(&self, width: u32, height: u32) -> Value {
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
        if self.single_coverage {
            layer["stroke"]["inkCoverage"] = json!("single");
        }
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

    pub(super) fn document(&self, modified: &str) -> Value {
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
            let mut animation = json!(t);
            if t.cel_id(0).is_some() {
                animation["cels"] = Value::Object(
                    self.cels
                        .iter()
                        .map(|(id, layers)| {
                            let layers = layers.iter().map(|s| s.layer(self.width, self.height));
                            (id.clone(), layers.collect::<Value>())
                        })
                        .collect(),
                );
            }
            doc["artboards"][0]["animation"] = animation;
        }
        doc
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let mut remaining = MAX_RASTER;
        let chunks = self.chunks(&mut remaining)?;
        write(&Project {
            document: self.document(&now()?),
            chunks,
        })
    }

    /// `remaining` is shared by every board written to one file.
    pub(super) fn chunks(
        &self,
        remaining: &mut usize,
    ) -> Result<BTreeMap<&str, Chunk<'_>>, String> {
        if self.pending.is_some() {
            return Err("Finish the current stroke before saving".into());
        }
        // Layers added outside the timeline API may break cel limits. Never write
        // a file that decode would refuse.
        self.check_cels()?;
        let mut chunks = BTreeMap::new();
        for layer in self.strokes.iter().chain(self.cels.values().flatten()) {
            if let Some(data) = &layer.raster {
                *remaining = remaining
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
        Ok(chunks)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 16
            || bytes[..6] != HEADER[..6]
            || !matches!(bytes[6], 1..=3)
            || bytes[7..12] != HEADER[7..12]
            || bytes.len() > MAX_BYTES
            || bytes[12..16] != ((bytes.len() - 16) as u32).to_le_bytes()
        {
            return Err("Expected a complete uncompressed .crow v1–3 file up to 16 MiB".into());
        }
        Self::from_project(checked::read(&bytes[16..])?, bytes[6])
    }

    /// A single-board document; `version` is the file header's format version.
    pub(super) fn from_project(project: Project<'_>, version: u8) -> Result<Self, String> {
        let Project {
            document: doc,
            mut chunks,
        } = project;
        let board = &doc["artboards"][0];
        let dimension = |k: &str| {
            board[k]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .ok_or(UNSUPPORTED)
        };
        let mut drawing = Self::new(dimension("width")?, dimension("height")?)?;
        let mut ids = HashSet::new();
        drawing.id = unique(&mut ids, &doc["id"])?;
        drawing.board = unique(&mut ids, &board["id"])?;
        // Cel copies repeat the board's layer and path IDs, so each cel is checked alone.
        let reserved = ids.clone();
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
        let mut cels = None;
        if let Some(t) = board.get("animation") {
            let mut t = t.clone();
            cels = t.as_object_mut().ok_or(UNSUPPORTED)?.remove("cels");
            let timeline: Timeline = serde_json::from_value(t).map_err(|_| UNSUPPORTED)?;
            timeline.validate()?;
            if cels.is_some() != timeline.cel_id(0).is_some() {
                return Err(UNSUPPORTED.into());
            }
            drawing.animation = Some(Box::new(timeline));
        }
        let mut totals = Totals::default();
        for layer in board["layers"].as_array().ok_or(UNSUPPORTED)? {
            let stroke = drawing.read_layer(layer, &mut ids, &mut chunks, &mut totals)?;
            drawing
                .undo
                .push_back(Edit::Remove(vec![drawing.strokes.len()]));
            drawing.strokes.push(stroke);
        }
        if let Some(cels) = cels {
            let Value::Object(cels) = cels else {
                return Err(UNSUPPORTED.into());
            };
            for (cel, layers) in cels {
                let mut ids = reserved.clone();
                let layers = layers
                    .as_array()
                    .ok_or(UNSUPPORTED)?
                    .iter()
                    .map(|layer| drawing.read_layer(layer, &mut ids, &mut chunks, &mut totals))
                    .collect::<Result<Vec<_>, _>>()?;
                drawing.cels.insert(cel, layers);
            }
        }
        // The browser migrates legacy effects into separate filter layers with a different scope.
        if version < 3
            && drawing
                .strokes
                .iter()
                .chain(drawing.cels.values().flatten())
                .any(|s| !s.effects.is_empty())
        {
            return Err("Open this legacy filter stack in the web editor".into());
        }
        drawing.check_cels()?;
        // Extra references, styles or transforms must not disappear during a save.
        if !chunks.is_empty() || !checked::equivalent(&drawing.document(modified), &doc) {
            return Err(UNSUPPORTED.into());
        }
        drawing.replay();
        Ok(drawing)
    }

    fn read_layer(
        &self,
        layer: &Value,
        ids: &mut HashSet<String>,
        chunks: &mut BTreeMap<&str, Chunk<'_>>,
        totals: &mut Totals,
    ) -> Result<Stroke, String> {
        totals.layers += 1;
        if totals.layers > MAX_STROKES {
            return Err(UNSUPPORTED.into());
        }
        let path = &layer["paths"][0];
        let raster = layer["type"] == "raster";
        let mut stroke = Stroke {
            single_coverage: match layer["stroke"].get("inkCoverage") {
                None => false,
                Some(value) if !raster && value == "single" => true,
                _ => return Err(UNSUPPORTED.into()),
            },
            brush: DEFAULT_BRUSH,
            length: 0.,
            hidden: !layer["visible"].as_bool().ok_or(UNSUPPORTED)?,
            name: layer["name"].as_str().ok_or(UNSUPPORTED)?.to_owned(),
            id: unique(ids, &layer["id"])?,
            path_id: unique(
                ids,
                if raster {
                    &layer["imageChunkId"]
                } else {
                    &path["id"]
                },
            )?,
            points: Vec::new(),
            raster: None,
            effects: serde_json::from_value(layer["effects"].clone()).map_err(|_| UNSUPPORTED)?,
            opacity: layer["opacity"].as_f64().ok_or(UNSUPPORTED)? as f32,
            blend: serde_json::from_value(layer["blendMode"].clone()).map_err(|_| UNSUPPORTED)?,
        };
        super::effects::validate(&stroke.effects)?;
        if !(0.0..=1.0).contains(&stroke.opacity) {
            return Err(UNSUPPORTED.into());
        }
        if raster {
            let chunk = chunks
                .remove(stroke.path_id.as_str())
                .ok_or("Missing raster data")?;
            if chunk.width != self.width
                || chunk.height != self.height
                || chunk.data.len() != self.pixels.len()
            {
                return Err("Raster chunk dimensions or byte count differ from the canvas".into());
            }
            stroke.raster = Some(chunk.data.to_vec());
            return Ok(stroke);
        }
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
            if !(0.0..=self.width as f32).contains(&point.x)
                || !(0.0..=self.height as f32).contains(&point.y)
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
            totals.points += 1;
            if totals.points > MAX_POINTS || totals.travel + length > MAX_TRAVEL {
                return Err(UNSUPPORTED.into());
            }
            points.push(point);
        }
        totals.travel += length;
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
        Ok(stroke)
    }
}

// Board and cel layers share the document's layer, point and travel limits.
#[derive(Default)]
struct Totals {
    layers: usize,
    points: usize,
    travel: f64,
}

fn unique(ids: &mut HashSet<String>, v: &Value) -> Result<String, String> {
    let text = v.as_str().ok_or(UNSUPPORTED)?;
    if text.is_empty() || text == "__proto__" || !ids.insert(text.to_owned()) {
        return Err("Invalid or repeated project ID".into());
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::fixtures::{animated, line, select};

    const MODIFIED: &str = "2026-12-13T00:00:00Z";

    fn file(document: Value, chunks: BTreeMap<&str, Chunk>) -> Vec<u8> {
        let mut bytes = HEADER.to_vec();
        bytes.extend([0; 4]);
        rmp_serde::encode::write_named(&mut bytes, &Project { document, chunks }).unwrap();
        let len = (bytes.len() - 16) as u32;
        bytes[12..16].copy_from_slice(&len.to_le_bytes());
        bytes
    }

    #[test]
    fn cels_save_and_reopen_in_the_web_layout() {
        let mut d = animated();
        // More cels than an ordinary project object may have keys.
        for _ in 0..40 {
            d.duplicate_cel(1).unwrap();
        }
        select(&mut d, 0);
        let doc = d.document(MODIFIED);
        let board = &doc["artboards"][0];
        let t = d.animation().unwrap();
        assert_eq!(board["animation"]["frames"][1]["celId"], json!(t.cel_id(1)));
        let cels = board["animation"]["cels"].as_object().unwrap();
        assert_eq!(cels.len(), 41);
        assert!(!cels.contains_key(t.cel_id(0).unwrap()));
        assert_eq!(
            cels[t.cel_id(1).unwrap()][0]["id"],
            board["layers"][0]["id"]
        );

        let reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&d));
        assert_eq!(
            reopened.frame_pixels(1).unwrap(),
            d.frame_pixels(1).unwrap()
        );
    }

    #[test]
    fn visibility_timelines_keep_their_web_shape() {
        let mut d = Drawing::new(16, 16).unwrap();
        line(&mut d, 2.);
        d.capture_frame(100).unwrap();
        // Replay so the comparison covers composited pixels rather than live ink.
        assert!(d.undo() && d.redo());
        let doc = d.document(MODIFIED);
        let animation = &doc["artboards"][0]["animation"];
        assert!(animation.get("cels").is_none());
        assert!(animation["frames"][0].get("celId").is_none());
        let reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&d));
    }

    #[test]
    fn inconsistent_cel_tables_are_rejected() {
        let d = animated();
        let doc = d.document(MODIFIED);
        let t = d.animation().unwrap();
        let (active, other) = (t.cel_id(0).unwrap(), t.cel_id(1).unwrap());
        let cases: &[fn(&mut Value, &str, &str)] = &[
            |a, _, _| a["cels"]["orphan"] = json!([]),
            |a, _, other| {
                a["cels"].as_object_mut().unwrap().remove(other);
            },
            |a, active, _| a["cels"][active] = json!([]),
            |a, _, _| {
                a.as_object_mut().unwrap().remove("cels");
            },
            |a, _, _| {
                for f in a["frames"].as_array_mut().unwrap() {
                    f.as_object_mut().unwrap().remove("celId");
                }
            },
            |a, _, other| {
                let layer = a["cels"][other][0].clone();
                a["cels"][other].as_array_mut().unwrap().push(layer);
            },
        ];
        for case in cases {
            let mut doc = doc.clone();
            case(&mut doc["artboards"][0]["animation"], active, other);
            assert!(Drawing::decode(&file(doc, BTreeMap::new())).is_err());
        }
        let reopened = Drawing::decode(&file(doc, BTreeMap::new())).unwrap();
        assert!(reopened.matches_project(&d));
    }

    #[test]
    fn raster_chunks_follow_their_cel_and_cannot_alias() {
        let rgba = [0, 0, 0, 255].repeat(256);
        let mut paint = Drawing::new(16, 16).unwrap();
        let index = paint.add_raster("Paint".into(), rgba.clone()).unwrap();
        let layer = paint.strokes[index].layer(16, 16);
        let chunk = paint.strokes[index].path_id.as_str();

        let d = animated();
        let other = d.animation().unwrap().cel_id(1).unwrap();
        for on_board in [true, false] {
            let mut doc = d.document(MODIFIED);
            let board = &mut doc["artboards"][0];
            let list = if on_board {
                &mut board["layers"]
            } else {
                &mut board["animation"]["cels"][other]
            };
            list.as_array_mut().unwrap().push(layer.clone());
            let data = Chunk {
                width: 16,
                height: 16,
                data: &rgba,
            };
            let bytes = file(doc, BTreeMap::from([(chunk, data)]));
            let decoded = Drawing::decode(&bytes).unwrap();
            let mut reopened = Drawing::decode(&decoded.encode().unwrap()).unwrap();
            assert!(decoded.matches_project(&reopened));
            for frame in 0..2 {
                reopened.select_frame(frame).unwrap();
                let pixels = reopened.strokes.iter().find_map(|s| s.raster.as_ref());
                assert_eq!(pixels, ((frame == 0) == on_board).then_some(&rgba));
            }
        }

        let mut d = animated();
        d.add_raster("Paint".into(), rgba.clone()).unwrap();
        let mut t = d.animation().unwrap().clone();
        t.set_current(1).unwrap();
        d.set_animation(Some(t)).unwrap();
        assert!(d.strokes.iter().all(|s| s.raster.is_none()));
        let repeated = d.cels.values().next().unwrap().last().unwrap().clone();
        let shared = repeated.path_id.clone();
        d.strokes.push(repeated);
        assert_eq!(d.encode().unwrap_err(), "Repeated raster chunk ID");
        let data = Chunk {
            width: 16,
            height: 16,
            data: &rgba,
        };
        let invalid = file(
            d.document(MODIFIED),
            BTreeMap::from([(shared.as_str(), data)]),
        );
        assert_eq!(
            Drawing::decode(&invalid).err().as_deref(),
            Some("Missing raster data")
        );
    }
}
