//! Upgrades legacy .crow projects as the web editor's v1 → v2 → v3 migrations do,
//! keeping every field and raster chunk those migrations do not rewrite.
use super::checked::{self, Chunk, Project};
use super::crow::{self, HEADER, MAX_BYTES};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const DOCUMENT: &str = "Invalid legacy .crow document";
const UNVISITED: &str = "Legacy effects outside artboard layer stacks would change meaning in v3";
const ADJUSTMENT: &str =
    "This adjustment layer cannot become a filter layer without losing settings";
const EFFECT: &str = "This legacy effect cannot become a filter layer without losing settings";

// src/io/migrations.ts effectTypeName. Other types keep their own name.
const NAMES: [(&str, &str); 18] = [
    ("blur", "Blur"),
    ("shadow", "Shadow"),
    ("drop-shadow", "Drop Shadow"),
    ("distort", "Distort"),
    ("glow", "Glow"),
    ("outer-glow", "Outer Glow"),
    ("inner-shadow", "Inner Shadow"),
    ("background-blur", "Background Blur"),
    ("progressive-blur", "Progressive Blur"),
    ("noise", "Noise"),
    ("sharpen", "Sharpen"),
    ("motion-blur", "Motion Blur"),
    ("radial-blur", "Radial Blur"),
    ("color-adjust", "Color Adjust"),
    ("wave", "Wave"),
    ("twirl", "Twirl"),
    ("pinch", "Pinch"),
    ("spherize", "Spherize"),
];

// The web name table is a plain object, so these types resolve to Object.prototype members.
const INHERITED: [&str; 12] = [
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

/// Returns a v3 .crow file. v3 input is returned byte for byte. v1 and v2 input has
/// adjustment layers and per-layer effects converted into filter layers as the web
/// editor does; a conversion that would drop, reinterpret or duplicate data is refused.
pub fn upgrade_project(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 16
        || bytes.len() > MAX_BYTES
        || bytes[..6] != HEADER[..6]
        || bytes[10] != 0
        || bytes[11] != 0
        || bytes[12..16] != ((bytes.len() - 16) as u32).to_le_bytes()
    {
        return Err("Expected a complete uncompressed .crow file up to 16 MiB".into());
    }
    let version = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
    if !(1..=3).contains(&version) {
        return Err(format!("Cannot upgrade .crow format version {version}"));
    }
    let Project {
        mut document,
        chunks,
    } = checked::read(&bytes[16..])?;
    check_chunks(&chunks)?;
    if version == 3 {
        return Ok(bytes.to_vec());
    }
    upgrade(&mut document)?;
    let upgraded = crow::write(&Project { document, chunks })?;
    // Inserted filter layers must stay within the limits every native reader applies.
    checked::read(&upgraded[16..])
        .map_err(|e| format!("Upgraded project exceeds native limits: {e}"))?;
    Ok(upgraded)
}

// The web editor requires width × height RGBA bytes for each chunk it loads.
fn check_chunks(chunks: &BTreeMap<&str, Chunk<'_>>) -> Result<(), String> {
    for (id, chunk) in chunks {
        let len = (chunk.width as usize)
            .checked_mul(chunk.height as usize)
            .and_then(|n| n.checked_mul(4));
        if chunk.data.is_empty() || len != Some(chunk.data.len()) {
            return Err(format!("Invalid raster data for \"{id}\""));
        }
    }
    Ok(())
}

fn upgrade(doc: &mut Value) -> Result<(), String> {
    // The web editor checks these before migrating.
    if !doc.get("id").is_some_and(Value::is_string)
        || !doc.get("metadata").is_some_and(Value::is_object)
    {
        return Err(DOCUMENT.into());
    }
    let mut migration = Migration {
        taken: HashSet::new(),
        layers: HashSet::new(),
    };
    strings(doc, &mut migration.taken);
    // Symbol layers are not migrated by the web editor, whatever shape they have.
    if doc.get("symbols").is_some_and(stale) {
        return Err(UNVISITED.into());
    }
    let boards = doc
        .get_mut("artboards")
        .and_then(Value::as_array_mut)
        .ok_or(DOCUMENT)?;
    for board in boards {
        check_board(board)?;
        let Some(Value::Array(layers)) = board.get_mut("layers") else {
            return Err("Invalid artboard layer list".into());
        };
        *layers = migration.layers(std::mem::take(layers))?;
    }
    Ok(())
}

fn check_board(board: &Value) -> Result<(), String> {
    let Value::Object(fields) = board else {
        return Err(DOCUMENT.into());
    };
    let infinite = board.get("isInfinite") == Some(&Value::Bool(true));
    for key in ["width", "height"] {
        if let Some(size) = board.get(key) {
            let size = size.as_f64().ok_or("Invalid artboard dimensions")?;
            if size < 0. || (size == 0. && !infinite) {
                return Err("Invalid artboard dimensions".into());
            }
        }
    }
    // Only the layer stack is migrated by the web editor; cel copies and anything else
    // on the artboard keep legacy layers as they are, whatever shape they have.
    if fields
        .iter()
        .any(|(key, field)| key != "layers" && stale(field))
    {
        return Err(UNVISITED.into());
    }
    Ok(())
}

// Every string and key in the source, so a new ID cannot match an existing ID or reference.
fn strings(value: &Value, out: &mut HashSet<String>) {
    match value {
        Value::String(s) => {
            out.insert(s.clone());
        }
        Value::Array(values) => values.iter().for_each(|v| strings(v, out)),
        Value::Object(map) => {
            for (key, v) in map {
                out.insert(key.clone());
                strings(v, out);
            }
        }
        _ => {}
    }
}

// Whether a value the web migration does not visit holds a legacy layer anywhere
// inside it: an adjustment layer, or effects whose scope differs in v3. The whole
// tree is searched, so legacy layers under unexpected keys or containers count too.
fn stale(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(stale),
        Value::Object(map) => {
            map.get("type").is_some_and(|t| t == "adjustment")
                || map.get("effects").is_some_and(|e| !no_effects(e))
                || map.values().any(stale)
        }
        _ => false,
    }
}

fn no_effects(effects: &Value) -> bool {
    match effects {
        Value::Null => true,
        Value::Array(effects) => effects.is_empty(),
        _ => false,
    }
}

struct Migration {
    taken: HashSet<String>,
    layers: HashSet<String>,
}

impl Migration {
    fn layers(&mut self, list: Vec<Value>) -> Result<Vec<Value>, String> {
        let mut out = Vec::with_capacity(list.len());
        for layer in list {
            self.layer(layer, &mut out)?;
        }
        Ok(out)
    }

    // Pushes the filter layers made from the layer's effects, then the layer itself.
    fn layer(&mut self, mut value: Value, out: &mut Vec<Value>) -> Result<(), String> {
        let Value::Object(layer) = &mut value else {
            return Err("Invalid legacy layer".into());
        };
        let id = layer.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() || !self.layers.insert(id.to_owned()) {
            return Err("Invalid or repeated legacy layer ID".into());
        }
        let group = layer.get("type").is_some_and(|t| t == "group");
        // The web editor skips effects that are not an array and keeps them as they are.
        if !layer
            .get("effects")
            .is_none_or(|e| e.is_null() || e.is_array())
        {
            return Err(EFFECT.into());
        }
        // Group children (as an array), the mask and the effects are migrated below.
        // Every other field, such as slot content, non-group children or children
        // that are not an array, is left as it is by the web editor.
        for (key, field) in layer.iter() {
            let migrated = match key.as_str() {
                "children" => group && field.is_array(),
                "mask" => field.is_object(),
                "effects" => true,
                _ => false,
            };
            if !migrated && stale(field) {
                return Err(UNVISITED.into());
            }
        }
        if group {
            if let Some(Value::Array(children)) = layer.get_mut("children") {
                *children = self.layers(std::mem::take(children))?;
            }
        }
        match layer.get_mut("mask") {
            None | Some(Value::Null) => {}
            Some(mask) if mask.is_object() => {
                let mut migrated = Vec::new();
                self.layer(mask.take(), &mut migrated)?;
                // The web editor keeps the mask and discards filter layers made from its effects.
                let [migrated] = <[Value; 1]>::try_from(migrated)
                    .map_err(|_| "Effects on a layer mask would be discarded")?;
                *mask = migrated;
            }
            Some(_) => return Err("Unsupported legacy layer mask".into()),
        }
        if layer.get("type").is_some_and(|t| t == "adjustment") {
            let kind = layer.remove("adjustmentType");
            let params = layer.remove("params");
            match (kind, params) {
                (None, None) => {}
                // Spreading params over { kind } lets a params.kind replace the adjustment type.
                (Some(Value::String(kind)), Some(Value::Object(mut params)))
                    if !kind.is_empty()
                        && !layer.contains_key("filterParams")
                        && params.get("kind").is_none_or(|k| *k == kind) =>
                {
                    params.insert("kind".into(), Value::String(kind));
                    layer.insert("filterParams".into(), Value::Object(params));
                }
                _ => return Err(ADJUSTMENT.into()),
            }
            layer.insert("type".into(), json!("filter"));
        }
        if let Some(Value::Array(effects)) = layer.get_mut("effects") {
            if !effects.is_empty() {
                for effect in std::mem::take(effects) {
                    out.push(self.filter(effect)?);
                }
                layer.remove("effects");
            }
        }
        out.push(value);
        Ok(())
    }

    fn filter(&mut self, effect: Value) -> Result<Value, String> {
        let Value::Object(mut effect) = effect else {
            return Err(EFFECT.into());
        };
        let id = match effect.remove("id") {
            Some(Value::String(id)) if !id.is_empty() => id + "-filter",
            _ => return Err(EFFECT.into()),
        };
        let name = match effect.remove("type") {
            Some(Value::String(kind)) if !INHERITED.contains(&kind.as_str()) => NAMES
                .iter()
                .find(|(k, _)| *k == kind)
                .map_or(kind, |(_, name)| name.to_string()),
            _ => return Err(EFFECT.into()),
        };
        let visible = match effect.remove("enabled") {
            None | Some(Value::Null) => Value::Bool(true),
            Some(enabled @ Value::Bool(_)) => enabled,
            _ => return Err(EFFECT.into()),
        };
        let opacity = match effect.remove("opacity") {
            None | Some(Value::Null) => json!(1),
            Some(o) if o.as_f64().is_some_and(|o| (0.0..=1.).contains(&o)) => o,
            _ => return Err(EFFECT.into()),
        };
        let params = effect.remove("params");
        if !effect.is_empty() {
            return Err(EFFECT.into());
        }
        if id.len() > 128 || !self.taken.insert(id.clone()) {
            return Err(format!(
                "Converted filter layer ID \"{id}\" is already in use"
            ));
        }
        let mut layer = json!({
            "type": "filter", "id": id, "name": name, "visible": visible, "opacity": opacity,
            "locked": false, "blendMode": "normal",
            "transform": {"x": 0, "y": 0, "scaleX": 1, "scaleY": 1, "rotation": 0},
            "effects": [],
        });
        // The web editor's undefined filterParams is dropped when it saves.
        if let Some(params) = params {
            layer["filterParams"] = params;
        }
        Ok(layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Drawing;

    fn file(version: u8, document: Value, chunks: BTreeMap<&str, Chunk>) -> Vec<u8> {
        let mut bytes = b"DESIGN".to_vec();
        bytes.extend([version, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        rmp_serde::encode::write_named(&mut bytes, &Project { document, chunks }).unwrap();
        let len = (bytes.len() - 16) as u32;
        bytes[12..16].copy_from_slice(&len.to_le_bytes());
        bytes
    }

    fn pixels(data: &[u8]) -> BTreeMap<&str, Chunk<'_>> {
        BTreeMap::from([(
            "pixels",
            Chunk {
                width: 4,
                height: 4,
                data,
            },
        )])
    }

    fn legacy_doc() -> Value {
        json!({
            "id": "doc",
            "metadata": {"title": "Legacy", "created": "2020-01-01T00:00:00Z",
                "custom": {"deep": [1, 2.5, "x"]}},
            "artboards": [{
                "id": "board", "width": 4, "height": 4,
                "guides": {"horizontal": [1.5], "vertical": []},
                "layers": [{
                    "id": "group", "type": "group", "name": "Group",
                    "transform": {"x": 5, "y": 6, "scaleX": 2, "scaleY": 2, "rotation": 30},
                    "children": [
                        {"id": "levels", "type": "adjustment", "name": "Levels",
                            "adjustmentType": "levels", "params": {"black": 10, "white": 240},
                            "transform": {"x": 1, "y": 2, "scaleX": 1, "scaleY": 1, "rotation": 0},
                            "effects": []},
                        {"id": "paint", "type": "raster", "name": "Paint", "imageChunkId": "pixels",
                            "mask": {"id": "mask", "type": "adjustment", "name": "Mask"},
                            "effects": [
                                {"id": "shadow", "type": "drop-shadow", "enabled": false,
                                    "opacity": 0.5, "params": {"blur": 3}},
                                {"id": "soft", "type": "gaussian-blur", "params": {"radius": 2}},
                            ]},
                    ],
                }],
            }],
            "assets": {"gradients": [], "patterns": [], "colors": []},
            "comments": [{"id": "note", "text": "keep"}],
        })
    }

    fn filter_layer(id: &str, name: &str, visible: bool, opacity: Value, params: Value) -> Value {
        json!({
            "type": "filter", "id": id, "name": name, "visible": visible, "opacity": opacity,
            "locked": false, "blendMode": "normal",
            "transform": {"x": 0, "y": 0, "scaleX": 1, "scaleY": 1, "rotation": 0},
            "effects": [], "filterParams": params,
        })
    }

    fn child(doc: &mut Value, index: usize) -> &mut Value {
        &mut doc["artboards"][0]["layers"][0]["children"][index]
    }

    #[test]
    fn legacy_effects_and_adjustments_become_filter_layers() {
        let data: Vec<u8> = (0..64).collect();
        let out = upgrade_project(&file(2, legacy_doc(), pixels(&data))).unwrap();
        assert_eq!(&out[..12], HEADER);

        let mut expected = legacy_doc();
        expected["artboards"][0]["layers"][0]["children"] = json!([
            {"id": "levels", "type": "filter", "name": "Levels",
                "filterParams": {"kind": "levels", "black": 10, "white": 240},
                "transform": {"x": 1, "y": 2, "scaleX": 1, "scaleY": 1, "rotation": 0},
                "effects": []},
            filter_layer("shadow-filter", "Drop Shadow", false, json!(0.5), json!({"blur": 3})),
            filter_layer("soft-filter", "gaussian-blur", true, json!(1), json!({"radius": 2})),
            {"id": "paint", "type": "raster", "name": "Paint", "imageChunkId": "pixels",
                "mask": {"id": "mask", "type": "filter", "name": "Mask"}},
        ]);
        let project = checked::read(&out[16..]).unwrap();
        assert!(checked::equivalent(&project.document, &expected));
        assert_eq!(project.chunks.len(), 1);
        assert_eq!(project.chunks["pixels"].data, &data[..]);

        // v1 → v2 changes nothing, and the result is already current.
        assert_eq!(
            upgrade_project(&file(1, legacy_doc(), pixels(&data))).unwrap(),
            out
        );
        assert_eq!(upgrade_project(&out).unwrap(), out);
    }

    #[test]
    fn documents_without_legacy_layers_only_change_version() {
        let mut doc = legacy_doc();
        doc["artboards"][0]["layers"][0]["children"] = json!([{"id": "paint", "type": "raster",
            "name": "Paint", "imageChunkId": "pixels", "effects": []}]);
        let data: Vec<u8> = (0..64).rev().collect();
        let out = upgrade_project(&file(1, doc.clone(), pixels(&data))).unwrap();
        assert_eq!(&out[..12], HEADER);
        let project = checked::read(&out[16..]).unwrap();
        assert!(checked::equivalent(&project.document, &doc));
        assert_eq!(project.chunks["pixels"].data, &data[..]);
    }

    #[test]
    fn unvisited_layers_without_legacy_data_are_kept() {
        let clean = json!([{"id": "u1", "type": "raster", "effects": []},
            {"id": "u2", "type": "group", "effects": null, "children": [{"id": "u3", "type": "filter"}]}]);
        let mut doc = legacy_doc();
        doc["artboards"][0]["layers"][0]["children"] = json!([{"id": "paint", "type": "raster",
            "name": "Paint", "imageChunkId": "pixels", "effects": [],
            "slotContent": {"slot": clean.clone(), "other": {"a": clean[0].clone()}}}]);
        doc["artboards"][0]["layers"][0]["slotDefaultContent"] = clean.clone();
        doc["artboards"][0]["animation"] =
            json!({"cels": {"c": clean.clone(), "d": {"x": clean[0].clone()}}, "frames": []});
        doc["symbols"] = json!({"s": {"id": "s", "layers": clean.clone()}});
        // Deprecated effect styles are not layers and keep their effects.
        doc["styles"] = json!({"textStyles": [], "colorStyles": [],
            "effectStyles": [{"id": "es", "name": "Glow", "effects": [{"id": "g", "type": "glow"}]}]});
        let data = [9; 64];
        let out = upgrade_project(&file(2, doc.clone(), pixels(&data))).unwrap();
        let project = checked::read(&out[16..]).unwrap();
        assert!(checked::equivalent(&project.document, &doc));

        doc["symbols"] = json!([{"id": "s", "layers": clean}]);
        let out = upgrade_project(&file(1, doc.clone(), pixels(&data))).unwrap();
        let project = checked::read(&out[16..]).unwrap();
        assert!(checked::equivalent(&project.document, &doc));
    }

    #[test]
    fn current_files_are_returned_unchanged() {
        let native = Drawing::new(8, 8).unwrap().encode().unwrap();
        assert_eq!(upgrade_project(&native).unwrap(), native);
        // v3 layer effects have v3 meaning and are not migrated.
        let data = [7; 64];
        let current = file(3, legacy_doc(), pixels(&data));
        assert_eq!(upgrade_project(&current).unwrap(), current);
    }

    #[test]
    fn lossy_or_ambiguous_conversions_are_refused() {
        let data = [0; 64];
        assert!(upgrade_project(&file(2, legacy_doc(), pixels(&data))).is_ok());
        let cases: &[fn(&mut Value)] = &[
            // The web editor would drop filter layers made from mask effects.
            |d| child(d, 1)["mask"]["effects"] = json!([{"id": "m", "type": "blur"}]),
            // Generated IDs must not match a layer, a reference or another generated ID.
            |d| {
                let layers = d["artboards"][0]["layers"].as_array_mut().unwrap();
                layers.push(json!({"id": "shadow-filter", "type": "raster"}));
            },
            |d| d["comments"][0]["layerId"] = json!("soft-filter"),
            |d| child(d, 1)["effects"][1]["id"] = json!("shadow"),
            |d| child(d, 1)["mask"]["id"] = json!("levels"),
            |d| {
                child(d, 1).as_object_mut().unwrap().remove("id");
            },
            // Fields the filter layer has no place for.
            |d| child(d, 1)["effects"][0]["blendMode"] = json!("multiply"),
            |d| child(d, 1)["effects"][0]["enabled"] = json!(1),
            |d| child(d, 1)["effects"][0]["opacity"] = json!(2),
            |d| child(d, 1)["effects"][0]["type"] = json!("constructor"),
            |d| {
                child(d, 0).as_object_mut().unwrap().remove("params");
            },
            |d| child(d, 0)["params"]["kind"] = json!("curves"),
            |d| child(d, 0)["filterParams"] = json!({}),
            // Layers the web migration never visits.
            |d| d["symbols"] = json!([{"id": "s", "layers": [{"id": "s1", "type": "adjustment"}]}]),
            |d| {
                d["artboards"][0]["animation"] =
                    json!({"cels": {"c": [{"id": "c1", "effects": [{"id": "z", "type": "blur"}]}]}})
            },
            |d| {
                child(d, 1)["children"] =
                    json!([{"id": "inner", "effects": [{"id": "q", "type": "blur"}]}])
            },
            |d| d["artboards"][0]["width"] = json!(-1),
            // Unvisited legacy layers in shapes other than the documented ones.
            |d| d["symbols"] = json!({"s": {"layers": [{"id": "s1", "type": "adjustment"}]}}),
            |d| {
                d["symbols"] =
                    json!([{"id": "s", "layers": {"a": {"id": "s1", "type": "adjustment"}}}])
            },
            |d| {
                d["symbols"] = json!([{"id": "s", "layers": [{"id": "g", "type": "group",
                    "slotDefaultContent": [{"id": "s1", "effects": [{"id": "z", "type": "blur"}]}]}]}])
            },
            |d| d["symbols"] = json!([{"id": "s", "layers": [{"id": "s1", "effects": {"0": {}}}]}]),
            |d| {
                d["artboards"][0]["animation"] =
                    json!({"cels": [[{"id": "c1", "type": "adjustment"}]]})
            },
            |d| {
                d["artboards"][0]["animation"] =
                    json!({"cels": {"c": {"0": {"id": "c1", "type": "adjustment"}}}})
            },
            |d| {
                d["artboards"][0]["animation"] = json!({"cels": {"c": [{"id": "c1", "type": "group",
                    "children": [{"id": "c2", "effects": [{"id": "z", "type": "blur"}]}]}]}})
            },
            |d| d["artboards"][0]["cels"] = json!({"c": [{"id": "c1", "type": "adjustment"}]}),
            // Unvisited fields of layers in the artboard stack.
            |d| {
                d["artboards"][0]["layers"][0]["slotDefaultContent"] =
                    json!([{"id": "d1", "type": "adjustment"}])
            },
            |d| {
                child(d, 1)["slotContent"] =
                    json!({"slot": {"a": {"id": "x", "type": "adjustment"}}})
            },
            |d| child(d, 1)["children"] = json!({"a": {"id": "inner", "type": "adjustment"}}),
            |d| {
                let layers = d["artboards"][0]["layers"].as_array_mut().unwrap();
                layers.push(json!({"id": "g2", "type": "group",
                    "children": {"a": {"id": "inner", "type": "adjustment"}}}));
            },
            |d| {
                child(d, 1)["mask"]["slotContent"] =
                    json!({"slot": [{"id": "x", "type": "adjustment"}]})
            },
            // Effects the web editor would keep unconverted.
            |d| child(d, 1)["effects"] = json!({"0": {"id": "shadow", "type": "drop-shadow"}}),
            |d| child(d, 1)["effects"] = json!({}),
        ];
        for (i, case) in cases.iter().enumerate() {
            let mut doc = legacy_doc();
            case(&mut doc);
            let result = upgrade_project(&file(2, doc, pixels(&data)));
            assert!(result.is_err(), "case {i} was accepted");
        }
    }

    #[test]
    fn unsupported_headers_and_chunks_are_refused() {
        let data = [0; 64];
        for version in [0, 4] {
            let err = upgrade_project(&file(version, legacy_doc(), pixels(&data))).unwrap_err();
            assert!(err.contains("version"), "{err}");
        }
        let bytes = file(2, legacy_doc(), pixels(&data));
        assert!(upgrade_project(&bytes[..bytes.len() - 1]).is_err());
        let mut flagged = bytes.clone();
        flagged[10] = 1;
        assert!(upgrade_project(&flagged).is_err());
        let short = BTreeMap::from([(
            "pixels",
            Chunk {
                width: 4,
                height: 4,
                data: &data[..60],
            },
        )]);
        assert!(upgrade_project(&file(2, legacy_doc(), short)).is_err());
    }
}
