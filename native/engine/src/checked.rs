// A small MessagePack payload can describe millions of values. Bound the tree
// before allocating it, and reject duplicate keys before they hide other data.
use super::{MAX_RASTER, MAX_STROKES};
use rmp::decode::{read_bin_len, read_int, read_map_len, read_str_from_slice};
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde::Serialize;
use serde_json::{Map, Value};
use std::{collections::BTreeMap, fmt};

#[derive(Serialize)]
pub(super) struct Project<'a> {
    #[serde(flatten)]
    pub document: Value,
    #[serde(rename = "rasterChunks", skip_serializing_if = "BTreeMap::is_empty")]
    pub chunks: BTreeMap<&'a str, Chunk<'a>>,
}

#[derive(Serialize)]
pub(super) struct Chunk<'a> {
    pub width: u32,
    pub height: u32,
    #[serde(with = "serde_bytes")]
    pub data: &'a [u8],
}

const INVALID: &str = "Invalid raster chunk";

fn key<'a>(input: &mut &'a [u8]) -> Result<&'a str, String> {
    let (name, rest) = read_str_from_slice(*input).map_err(|_| "Invalid project key")?;
    *input = rest;
    Ok(name)
}

// Read binary directly: rmp-serde also offers malformed UTF-8 strings to a
// bytes visitor, while the web editor requires a MessagePack bin marker.
fn chunk<'a>(input: &mut &'a [u8], remaining: &mut usize) -> Result<Chunk<'a>, String> {
    if read_map_len(input).map_err(|_| INVALID)? != 3 {
        return Err(INVALID.into());
    }
    let (mut width, mut height, mut data) = (None, None, None);
    for _ in 0..3 {
        match key(input)? {
            "width" if width.is_none() => width = Some(read_int(input).map_err(|_| INVALID)?),
            "height" if height.is_none() => height = Some(read_int(input).map_err(|_| INVALID)?),
            "data" if data.is_none() => {
                let len = read_bin_len(input).map_err(|_| INVALID)? as usize;
                *remaining = remaining
                    .checked_sub(len)
                    .ok_or("Raster data exceeds 8 MiB")?;
                let (pixels, rest) = input.split_at_checked(len).ok_or(INVALID)?;
                data = Some(pixels);
                *input = rest;
            }
            _ => return Err(INVALID.into()),
        }
    }
    Ok(Chunk {
        width: width.ok_or(INVALID)?,
        height: height.ok_or(INVALID)?,
        data: data.ok_or(INVALID)?,
    })
}

pub(super) fn read(mut payload: &[u8]) -> Result<Project<'_>, String> {
    let fields = read_map_len(&mut payload).map_err(|e| e.to_string())?;
    if fields > 32 {
        return Err("Unsupported project fields".into());
    }
    let mut document = Map::new();
    let mut chunks = BTreeMap::new();
    let mut budget = Budget {
        nodes: 320_000,
        overrides: super::timeline::MAX_ENTRIES,
        frame_map: false,
    };
    for _ in 0..fields {
        let name = key(&mut payload)?;
        if name == "rasterChunks" {
            let count = read_map_len(&mut payload).map_err(|_| INVALID)? as usize;
            if !chunks.is_empty() || !(1..=MAX_STROKES).contains(&count) {
                return Err("Invalid or duplicate raster chunk table".into());
            }
            let mut remaining = MAX_RASTER;
            for _ in 0..count {
                let id = key(&mut payload)?;
                if id.is_empty() || id.len() > 128 || id == "__proto__" || chunks.contains_key(id) {
                    return Err("Invalid or duplicate raster chunk ID".into());
                }
                chunks.insert(id, chunk(&mut payload, &mut remaining)?);
            }
        } else {
            if name.len() > 64 || document.contains_key(name) {
                return Err("Unsupported or duplicate project field".into());
            }
            let mut reader = rmp_serde::Deserializer::new(&mut payload);
            reader.set_max_depth(16);
            let value = budget.deserialize(&mut reader).map_err(|e| e.to_string())?;
            document.insert(name.to_owned(), value);
        }
    }
    if !payload.is_empty() {
        return Err("Extra data after project".into());
    }
    Ok(Project {
        document: Value::Object(document),
        chunks,
    })
}

struct Budget {
    nodes: usize,
    overrides: usize,
    frame_map: bool,
}

impl<'de> DeserializeSeed<'de> for &mut Budget {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Value, D::Error> {
        self.nodes = self
            .nodes
            .checked_sub(1)
            .ok_or_else(|| Error::custom("Project too complex"))?;
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for &mut Budget {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a native ink project value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Value, E> {
        if !value.is_finite() {
            return Err(Error::custom("Non-finite project number"));
        }
        Ok(value.into())
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Value, E> {
        if value.len() > 128 {
            return Err(Error::custom("Unsupported project string"));
        }
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        self.frame_map = false;
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(&mut *self)? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let frame_map = std::mem::take(&mut self.frame_map);
        let mut values = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if frame_map {
                self.overrides = self
                    .overrides
                    .checked_sub(1)
                    .ok_or_else(|| Error::custom("Timeline override limit exceeded"))?;
                if key.len() > 128 || key == "__proto__" {
                    return Err(Error::custom("Invalid frame layer ID"));
                }
            } else if key.len() > 64 || values.len() >= 32 {
                return Err(Error::custom("Unsupported project field"));
            }
            if values.contains_key(&key) {
                return Err(Error::custom("Unsupported or duplicate project field"));
            }
            self.frame_map = matches!(key.as_str(), "layerVisibility" | "layerOpacity");
            let value = map.next_value_seed(&mut *self)?;
            self.frame_map = false;
            values.insert(key, value);
        }
        Ok(Value::Object(values))
    }
}

// msgpackr uses integer markers for integral JS numbers, including coordinates.
pub(super) fn equivalent(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| equivalent(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, p)| y.get(k).is_some_and(|q| equivalent(p, q)))
        }
        _ => a == b,
    }
}
