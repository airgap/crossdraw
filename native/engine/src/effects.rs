//! Per-pixel color adjustments stored as web `Effect` objects in a layer's `effects`.
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{self, SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Serializes as the web `params` object of a `color-adjust` or `brightness-contrast` effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adjustment {
    Invert,
    Desaturate,
    Posterize { levels: u16 },
    Threshold { value: f64 },
    BrightnessContrast { brightness: f64, contrast: f64 },
}

const KINDS: &[&str] = &["color-adjust", "brightness-contrast"];
const ADJUST_TYPES: &[&str] = &["invert", "desaturate", "posterize", "threshold"];
const FIELDS: &[&str] = &[
    "kind",
    "adjustType",
    "levels",
    "thresholdValue",
    "brightness",
    "contrast",
];

impl Adjustment {
    fn kind(self) -> &'static str {
        match self {
            Self::BrightnessContrast { .. } => "brightness-contrast",
            _ => "color-adjust",
        }
    }

    // Documented web slider ranges. The web silently rounds and clamps posterize levels,
    // so a stored value must already be the one that renders.
    fn validate(self) -> Result<(), String> {
        let valid = match self {
            Self::Invert | Self::Desaturate => true,
            Self::Posterize { levels } => (2..=256).contains(&levels),
            Self::Threshold { value } => (0.0..=255.).contains(&value),
            Self::BrightnessContrast {
                brightness,
                contrast,
            } => (-100.0..=100.).contains(&brightness) && (-100.0..=100.).contains(&contrast),
        };
        if !valid {
            return Err(
                "Choose posterize levels from 2 to 256, a threshold from 0 to 255, \
                 or brightness and contrast from -100 to 100"
                    .into(),
            );
        }
        Ok(())
    }

    // Operation order follows color-adjust.ts so every f64 rounding step matches.
    fn apply(self, rgb: [u8; 3]) -> [u8; 3] {
        let [r, g, b] = rgb.map(f64::from);
        let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        match self {
            Self::Invert => rgb.map(|c| 255 - c),
            Self::Desaturate => [luminance.round() as u8; 3],
            Self::Threshold { value } => [if luminance >= value { 255 } else { 0 }; 3],
            Self::Posterize { levels } => {
                let steps = f64::from(levels - 1);
                let factor = 255. / steps;
                rgb.map(|c| ((f64::from(c) / 255. * steps).round() * factor).round() as u8)
            }
            Self::BrightnessContrast {
                brightness,
                contrast,
            } => {
                let offset = brightness / 100. * 255.;
                let factor = if contrast >= 0. {
                    1. + contrast / 100. * 2.
                } else {
                    1. + contrast / 100.
                };
                rgb.map(|c| {
                    ((f64::from(c) + offset - 128.) * factor + 128.)
                        .clamp(0., 255.)
                        .round() as u8
                })
            }
        }
    }
}

impl Serialize for Adjustment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.validate().map_err(<S::Error as ser::Error>::custom)?;
        let len = if matches!(self, Self::Invert | Self::Desaturate) {
            2
        } else {
            3
        };
        let mut params = serializer.serialize_struct("Params", len)?;
        params.serialize_field("kind", self.kind())?;
        match *self {
            Self::Invert => params.serialize_field("adjustType", "invert")?,
            Self::Desaturate => params.serialize_field("adjustType", "desaturate")?,
            Self::Posterize { levels } => {
                params.serialize_field("adjustType", "posterize")?;
                params.serialize_field("levels", &levels)?;
            }
            Self::Threshold { value } => {
                params.serialize_field("adjustType", "threshold")?;
                params.serialize_field("thresholdValue", &value)?;
            }
            Self::BrightnessContrast {
                brightness,
                contrast,
            } => {
                params.serialize_field("brightness", &brightness)?;
                params.serialize_field("contrast", &contrast)?;
            }
        }
        params.end()
    }
}

impl<'de> Deserialize<'de> for Adjustment {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("Params", FIELDS, ParamsVisitor)
    }
}

struct ParamsVisitor;

fn element<'de, T: Deserialize<'de>, A: SeqAccess<'de>>(
    seq: &mut A,
    index: usize,
) -> Result<T, A::Error> {
    seq.next_element()?
        .ok_or_else(|| de::Error::invalid_length(index, &"complete color adjustment params"))
}

fn once<'de, T: Deserialize<'de>, A: MapAccess<'de>>(
    slot: &mut Option<T>,
    map: &mut A,
    field: &'static str,
) -> Result<(), A::Error> {
    if slot.is_some() {
        return Err(de::Error::duplicate_field(field));
    }
    *slot = Some(map.next_value()?);
    Ok(())
}

fn checked<E: de::Error>(adjustment: Adjustment) -> Result<Adjustment, E> {
    adjustment.validate().map_err(E::custom)?;
    Ok(adjustment)
}

impl<'de> Visitor<'de> for ParamsVisitor {
    type Value = Adjustment;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("color-adjust or brightness-contrast effect params")
    }

    // Compact recovery drafts store params positionally, so the tags decide the arity.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Adjustment, A::Error> {
        let kind: String = element(&mut seq, 0)?;
        let adjustment = match kind.as_str() {
            "brightness-contrast" => Adjustment::BrightnessContrast {
                brightness: element(&mut seq, 1)?,
                contrast: element(&mut seq, 2)?,
            },
            "color-adjust" => {
                let adjust_type: String = element(&mut seq, 1)?;
                match adjust_type.as_str() {
                    "invert" => Adjustment::Invert,
                    "desaturate" => Adjustment::Desaturate,
                    "posterize" => Adjustment::Posterize {
                        levels: element(&mut seq, 2)?,
                    },
                    "threshold" => Adjustment::Threshold {
                        value: element(&mut seq, 2)?,
                    },
                    other => return Err(de::Error::unknown_variant(other, ADJUST_TYPES)),
                }
            }
            other => return Err(de::Error::unknown_variant(other, KINDS)),
        };
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(de::Error::custom("Unexpected color adjustment field"));
        }
        checked(adjustment)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Adjustment, A::Error> {
        let mut kind: Option<String> = None;
        let mut adjust_type: Option<String> = None;
        let mut levels: Option<u16> = None;
        let mut threshold: Option<f64> = None;
        let mut brightness: Option<f64> = None;
        let mut contrast: Option<f64> = None;
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "kind" => once(&mut kind, &mut map, "kind")?,
                "adjustType" => once(&mut adjust_type, &mut map, "adjustType")?,
                "levels" => once(&mut levels, &mut map, "levels")?,
                "thresholdValue" => once(&mut threshold, &mut map, "thresholdValue")?,
                "brightness" => once(&mut brightness, &mut map, "brightness")?,
                "contrast" => once(&mut contrast, &mut map, "contrast")?,
                other => return Err(de::Error::unknown_field(other, FIELDS)),
            }
        }
        // Optional web fields that render through a default (levels ?? 4) are required
        // here, because writing the default back would change the document.
        let adjustment = match (
            kind.as_deref(),
            adjust_type.as_deref(),
            levels,
            threshold,
            brightness,
            contrast,
        ) {
            (Some("color-adjust"), Some("invert"), None, None, None, None) => Adjustment::Invert,
            (Some("color-adjust"), Some("desaturate"), None, None, None, None) => {
                Adjustment::Desaturate
            }
            (Some("color-adjust"), Some("posterize"), Some(levels), None, None, None) => {
                Adjustment::Posterize { levels }
            }
            (Some("color-adjust"), Some("threshold"), None, Some(value), None, None) => {
                Adjustment::Threshold { value }
            }
            (Some("brightness-contrast"), None, None, None, Some(brightness), Some(contrast)) => {
                Adjustment::BrightnessContrast {
                    brightness,
                    contrast,
                }
            }
            _ => return Err(de::Error::custom("Unsupported color adjustment params")),
        };
        checked(adjustment)
    }
}

/// Web shape: `{id, type, enabled, opacity: 1, params}` with `type == params.kind`.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(try_from = "Web")]
pub(super) struct Effect {
    pub(super) id: String,
    pub(super) enabled: bool,
    pub(super) adjustment: Adjustment,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Web {
    id: String,
    #[serde(rename = "type")]
    effect_type: String,
    enabled: bool,
    opacity: f64,
    params: Adjustment,
}

impl TryFrom<Web> for Effect {
    type Error = String;

    // applyEffects ignores opacity for these kinds, so only the default reproduces the web render.
    fn try_from(web: Web) -> Result<Self, String> {
        if web.effect_type != web.params.kind() || web.opacity != 1. {
            return Err("Color adjustments need a type matching params.kind and opacity 1".into());
        }
        let effect = Self {
            id: web.id,
            enabled: web.enabled,
            adjustment: web.params,
        };
        effect.validate()?;
        Ok(effect)
    }
}

impl Serialize for Effect {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.validate().map_err(<S::Error as ser::Error>::custom)?;
        let mut effect = serializer.serialize_struct("Effect", 5)?;
        effect.serialize_field("id", &self.id)?;
        effect.serialize_field("type", self.adjustment.kind())?;
        effect.serialize_field("enabled", &self.enabled)?;
        effect.serialize_field("opacity", &1u8)?;
        effect.serialize_field("params", &self.adjustment)?;
        effect.end()
    }
}

impl Effect {
    pub(super) fn new(adjustment: Adjustment) -> Result<Self, String> {
        adjustment.validate()?;
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            enabled: true,
            adjustment,
        })
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if self.id.len() != 36 || Uuid::parse_str(&self.id).is_err() {
            return Err("Effect IDs must be hyphenated UUIDs".into());
        }
        self.adjustment.validate()
    }

    /// Straight 0xRRGGBB in and out. Alpha is never changed by these adjustments.
    pub(super) fn apply(&self, rgb: u32) -> u32 {
        assert!(rgb <= 0xff_ffff, "Effects take 24-bit RGB");
        // Disabled effects stay in the document but do not render, as in applyEffects.
        if !self.enabled {
            return rgb;
        }
        let [_, r, g, b] = rgb.to_be_bytes();
        let [r, g, b] = self.adjustment.apply([r, g, b]);
        u32::from_be_bytes([0, r, g, b])
    }
}

pub(super) fn validate(stack: &[Effect]) -> Result<(), String> {
    if stack.len() > 4 {
        return Err("This preview supports four adjustments per layer".into());
    }
    for (i, e) in stack.iter().enumerate() {
        e.validate()?;
        if stack[..i].iter().any(|p| p.id == e.id) {
            return Err("Duplicate adjustment ID".into());
        }
    }
    Ok(())
}

impl super::Drawing {
    pub fn adjustment_count(&self, index: usize) -> usize {
        self.strokes.get(index).map_or(0, |s| s.effects.len())
    }

    pub fn add_adjustment(&mut self, index: usize, adjustment: Adjustment) -> Result<(), String> {
        self.check_layer(index)?;
        let mut stack = self.strokes[index].effects.clone();
        stack.push(Effect::new(adjustment)?);
        validate(&stack)?;
        self.apply_layer_edit(super::Edit::Effects(index, stack));
        Ok(())
    }

    pub fn clear_adjustments(&mut self, index: usize) -> Result<(), String> {
        self.check_layer(index)?;
        if !self.strokes[index].effects.is_empty() {
            self.apply_layer_edit(super::Edit::Effects(index, vec![]));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const ID: &str = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";

    fn apply(adjustment: Adjustment, rgb: u32) -> u32 {
        Effect::new(adjustment).unwrap().apply(rgb)
    }

    #[test]
    fn json_uses_the_web_effect_shape() {
        let effect = Effect::new(Adjustment::Posterize { levels: 4 }).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "color-adjust", "enabled": true, "opacity": 1,
                "params": {"kind": "color-adjust", "adjustType": "posterize", "levels": 4}})
        );
        assert!(serde_json::from_value::<Effect>(value).unwrap() == effect);
    }

    #[test]
    fn web_effects_round_trip_to_equivalent_json() {
        for params in [
            json!({"kind": "color-adjust", "adjustType": "invert"}),
            json!({"kind": "color-adjust", "adjustType": "desaturate"}),
            json!({"kind": "color-adjust", "adjustType": "threshold", "thresholdValue": 128}),
            json!({"kind": "brightness-contrast", "brightness": -20, "contrast": 35.5}),
        ] {
            let web = json!({"id": ID, "type": params["kind"], "enabled": false, "opacity": 1,
                "params": params});
            let effect: Effect = serde_json::from_value(web.clone()).unwrap();
            assert!(!effect.enabled);
            assert!(crate::checked::equivalent(
                &serde_json::to_value(&effect).unwrap(),
                &web
            ));
        }
    }

    #[test]
    fn json_rejects_effects_it_cannot_reproduce() {
        let valid = json!({"id": ID, "type": "color-adjust", "enabled": true, "opacity": 1,
            "params": {"kind": "color-adjust", "adjustType": "posterize", "levels": 4}});
        assert!(serde_json::from_value::<Effect>(valid.clone()).is_ok());
        let edits: [fn(&mut Value); 12] = [
            |v| v["type"] = json!("brightness-contrast"),
            |v| v["opacity"] = json!(0.5),
            |v| v["id"] = json!("effect-1"),
            |v| v["name"] = json!("Posterize"),
            |v| v["params"]["levels"] = json!(1),
            |v| v["params"]["levels"] = json!(257),
            |v| v["params"]["levels"] = json!(4.5),
            |v| v["params"]["levels"] = Value::Null,
            |v| v["params"]["thresholdValue"] = json!(128),
            |v| v["params"]["adjustType"] = json!("vibrance"),
            |v| v["params"]["kind"] = json!("exposure"),
            |v| {
                v["params"].as_object_mut().unwrap().remove("levels");
            },
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut value = valid.clone();
            edit(&mut value);
            assert!(serde_json::from_value::<Effect>(value).is_err(), "edit {i}");
        }
        let duplicate = format!(
            r#"{{"id":"{}","type":"color-adjust","enabled":true,"opacity":1,"params":{{"kind":"color-adjust","adjustType":"invert","adjustType":"invert"}}}}"#,
            ID
        );
        assert!(serde_json::from_str::<Effect>(&duplicate).is_err());
    }

    #[test]
    fn invalid_adjustments_fail_loudly() {
        for adjustment in [
            Adjustment::Posterize { levels: 1 },
            Adjustment::Posterize { levels: 257 },
            Adjustment::Threshold { value: f64::NAN },
            Adjustment::Threshold { value: 255.5 },
            Adjustment::BrightnessContrast {
                brightness: 100.5,
                contrast: 0.,
            },
            Adjustment::BrightnessContrast {
                brightness: 0.,
                contrast: f64::INFINITY,
            },
        ] {
            assert!(Effect::new(adjustment).is_err());
        }
        let mut effect = Effect::new(Adjustment::Invert).unwrap();
        effect.adjustment = Adjustment::Posterize { levels: 1 };
        assert!(serde_json::to_value(&effect).is_err());
        assert!(rmp_serde::to_vec(&effect).is_err());
    }

    #[test]
    fn compact_msgpack_round_trips_positionally() {
        let effects: Vec<Effect> = [
            Adjustment::Invert,
            Adjustment::Desaturate,
            Adjustment::Posterize { levels: 256 },
            Adjustment::Threshold { value: 0.5 },
            Adjustment::BrightnessContrast {
                brightness: -100.,
                contrast: 0.3,
            },
        ]
        .into_iter()
        .map(|a| Effect::new(a).unwrap())
        .collect();
        let compact = rmp_serde::to_vec(&effects).unwrap();
        assert!(rmp_serde::from_slice::<Vec<Effect>>(&compact).unwrap() == effects);
        let named = rmp_serde::to_vec_named(&effects).unwrap();
        assert!(rmp_serde::from_slice::<Vec<Effect>>(&named).unwrap() == effects);

        let invert = rmp_serde::to_vec(&effects[0]).unwrap();
        assert_eq!(invert[0], 0x95);
        assert!(invert.ends_with(&rmp_serde::to_vec(&("color-adjust", "invert")).unwrap()));

        let id = effects[0].id.as_str();
        let decode = |bytes: Vec<u8>| rmp_serde::from_slice::<Effect>(&bytes);
        let plain = (id, "color-adjust", true, 1, ("color-adjust", "invert"));
        assert!(decode(rmp_serde::to_vec(&plain).unwrap()).unwrap() == effects[0]);
        let integral = (
            id,
            "brightness-contrast",
            false,
            1,
            ("brightness-contrast", 10, -5),
        );
        let effect = decode(rmp_serde::to_vec(&integral).unwrap()).unwrap();
        assert!(
            !effect.enabled
                && effect.adjustment
                    == Adjustment::BrightnessContrast {
                        brightness: 10.,
                        contrast: -5.,
                    }
        );
        for bad in [
            rmp_serde::to_vec(&(id, "color-adjust", true, 1, ("color-adjust", "invert", 4))),
            rmp_serde::to_vec(&(id, "color-adjust", true, 1, ("color-adjust", "posterize"))),
            rmp_serde::to_vec(&(
                id,
                "brightness-contrast",
                true,
                1,
                ("color-adjust", "invert"),
            )),
            rmp_serde::to_vec(&(id, "color-adjust", true, 0.5, ("color-adjust", "invert"))),
        ] {
            assert!(decode(bad.unwrap()).is_err());
        }
    }

    #[test]
    fn color_math_matches_color_adjust_ts() {
        assert_eq!(apply(Adjustment::Invert, 0x123456), 0xedcba9);
        assert_eq!(apply(Adjustment::Desaturate, 0xff0000), 0x363636);
        assert_eq!(apply(Adjustment::Desaturate, 0x00ff00), 0xb6b6b6);
        assert_eq!(apply(Adjustment::Desaturate, 0x0000ff), 0x121212);
        assert_eq!(apply(Adjustment::Desaturate, 0xffffff), 0xffffff);
        assert_eq!(
            apply(Adjustment::Threshold { value: 128. }, 0x00ff00),
            0xffffff
        );
        assert_eq!(
            apply(Adjustment::Threshold { value: 128. }, 0xff00ff),
            0x000000
        );
        assert_eq!(
            apply(Adjustment::Threshold { value: 0. }, 0x000000),
            0xffffff
        );
        assert_eq!(
            apply(Adjustment::Posterize { levels: 4 }, 0x64c8ff),
            0x55aaff
        );
        assert_eq!(
            apply(Adjustment::Posterize { levels: 2 }, 0x7f8000),
            0x00ff00
        );
        let bc = |brightness, contrast| Adjustment::BrightnessContrast {
            brightness,
            contrast,
        };
        assert_eq!(apply(bc(10., 0.), 0x64f000), 0x7eff1a);
        assert_eq!(apply(bc(0., 50.), 0x64c880), 0x48ff80);
        assert_eq!(apply(bc(0., -50.), 0x6400ff), 0x7240c0);
        assert_eq!(apply(bc(0., -100.), 0x00ff7f), 0x808080);
        assert_eq!(apply(bc(-100., 0.), 0xffffff), 0x000000);
        for c in 0..=255u32 {
            let grey = c * 0x010101;
            assert_eq!(apply(Adjustment::Posterize { levels: 256 }, grey), grey);
            assert_eq!(apply(bc(0., 0.), grey), grey);
        }
        let mut effect = Effect::new(Adjustment::Invert).unwrap();
        effect.enabled = false;
        assert_eq!(effect.apply(0x123456), 0x123456);
    }
}
