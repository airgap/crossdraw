//! Per-pixel color adjustments stored as web `Effect` objects in a layer's `effects`.
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{self, SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Serializes as the web `params` object of a `color-adjust`, `brightness-contrast` or
/// `exposure` effect. Values use the web document's units, so vibrance is in percent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Adjustment {
    Invert,
    Desaturate,
    Posterize {
        levels: u16,
    },
    Threshold {
        value: f64,
    },
    BrightnessContrast {
        brightness: f64,
        contrast: f64,
    },
    /// `vibranceAmount` and `vibranceSaturation`, each -100 to 100.
    Vibrance {
        amount: f64,
        saturation: f64,
    },
    /// EV stops -5 to 5, offset -0.5 to 0.5, gamma 0.01 to 10.
    Exposure {
        exposure: f64,
        offset: f64,
        gamma: f64,
    },
}

const KINDS: &[&str] = &["color-adjust", "brightness-contrast", "exposure"];
const ADJUST_TYPES: &[&str] = &["invert", "desaturate", "posterize", "threshold", "vibrance"];
const FIELDS: &[&str] = &[
    "kind",
    "adjustType",
    "levels",
    "thresholdValue",
    "vibranceAmount",
    "vibranceSaturation",
    "brightness",
    "contrast",
    "exposure",
    "offset",
    "gamma",
];
const UNSUPPORTED: &str = "Unsupported color adjustment params";

/// The web `clamp255`: `Math.round` after clamping, which matches `f64::round` for v >= 0.
fn clamp255(v: f64) -> u8 {
    v.clamp(0., 255.).round() as u8
}

impl Adjustment {
    fn kind(self) -> &'static str {
        match self {
            Self::BrightnessContrast { .. } => "brightness-contrast",
            Self::Exposure { .. } => "exposure",
            _ => "color-adjust",
        }
    }

    // Documented web ranges from color-adjust.ts. The web silently rounds and clamps
    // posterize levels and clamps gamma up to 0.01, so a stored value must already be the
    // one that renders.
    fn validate(self) -> Result<(), String> {
        let percent = |v: f64| (-100.0..=100.).contains(&v);
        let (valid, message) = match self {
            Self::Invert | Self::Desaturate => (true, ""),
            Self::Posterize { levels } => (
                (2..=256).contains(&levels),
                "Choose posterize levels from 2 to 256",
            ),
            Self::Threshold { value } => (
                (0.0..=255.).contains(&value),
                "Choose a threshold from 0 to 255",
            ),
            Self::BrightnessContrast {
                brightness,
                contrast,
            } => (
                percent(brightness) && percent(contrast),
                "Choose brightness and contrast from -100 to 100",
            ),
            Self::Vibrance { amount, saturation } => (
                percent(amount) && percent(saturation),
                "Choose vibrance and saturation from -100 to 100",
            ),
            Self::Exposure {
                exposure,
                offset,
                gamma,
            } => (
                (-5.0..=5.).contains(&exposure)
                    && (-0.5..=0.5).contains(&offset)
                    && (0.01..=10.).contains(&gamma),
                "Choose exposure from -5 to 5, offset from -0.5 to 0.5 and gamma from 0.01 to 10",
            ),
        };
        if !valid {
            return Err(message.into());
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
            // applyColorAdjustEffect divides both percentages by 100 before applyVibrance.
            Self::Vibrance { amount, saturation } => {
                let (amount, saturation) = (amount / 100., saturation / 100.);
                let [r, g, b] = [r / 255., g / 255., b / 255.];
                let max = r.max(g).max(b);
                let min = r.min(g).min(b);
                let sat = if max == 0. { 0. } else { (max - min) / max };
                let boost = (1. + amount * (1. - sat)) * (1. + saturation) - 1.;
                let avg = (r + g + b) / 3.;
                [r, g, b].map(|c| clamp255((c + (c - avg) * boost) * 255.))
            }
            Self::Exposure {
                exposure,
                offset,
                gamma,
            } => {
                let mult = 2f64.powf(exposure);
                let inv_gamma = 1. / gamma.max(0.01);
                rgb.map(|c| {
                    let v = (f64::from(c) / 255. * mult + offset).clamp(0., 1.);
                    clamp255(v.powf(inv_gamma) * 255.)
                })
            }
        }
    }
}

impl Serialize for Adjustment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.validate().map_err(<S::Error as ser::Error>::custom)?;
        let len = match self {
            Self::Invert | Self::Desaturate => 2,
            Self::Posterize { .. } | Self::Threshold { .. } | Self::BrightnessContrast { .. } => 3,
            Self::Vibrance { .. } | Self::Exposure { .. } => 4,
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
            Self::Vibrance { amount, saturation } => {
                params.serialize_field("adjustType", "vibrance")?;
                params.serialize_field("vibranceAmount", &amount)?;
                params.serialize_field("vibranceSaturation", &saturation)?;
            }
            Self::Exposure {
                exposure,
                offset,
                gamma,
            } => {
                params.serialize_field("exposure", &exposure)?;
                params.serialize_field("offset", &offset)?;
                params.serialize_field("gamma", &gamma)?;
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

/// Named params as read, before the tags pick which of them belong together.
#[derive(Default)]
struct Slots {
    kind: Option<String>,
    adjust_type: Option<String>,
    levels: Option<u16>,
    threshold_value: Option<f64>,
    vibrance_amount: Option<f64>,
    vibrance_saturation: Option<f64>,
    brightness: Option<f64>,
    contrast: Option<f64>,
    exposure: Option<f64>,
    offset: Option<f64>,
    gamma: Option<f64>,
}

impl Slots {
    // Optional web fields that render through a default (levels ?? 4, vibranceAmount ?? 50,
    // vibranceSaturation ?? 0) are required here, because writing the default back would
    // change the document. Fields belonging to another adjustment are rejected.
    fn adjustment(mut self) -> Option<Adjustment> {
        let adjustment = match (self.kind.as_deref()?, self.adjust_type.as_deref()) {
            ("color-adjust", Some("invert")) => Adjustment::Invert,
            ("color-adjust", Some("desaturate")) => Adjustment::Desaturate,
            ("color-adjust", Some("posterize")) => Adjustment::Posterize {
                levels: self.levels.take()?,
            },
            ("color-adjust", Some("threshold")) => Adjustment::Threshold {
                value: self.threshold_value.take()?,
            },
            ("color-adjust", Some("vibrance")) => Adjustment::Vibrance {
                amount: self.vibrance_amount.take()?,
                saturation: self.vibrance_saturation.take()?,
            },
            ("brightness-contrast", None) => Adjustment::BrightnessContrast {
                brightness: self.brightness.take()?,
                contrast: self.contrast.take()?,
            },
            ("exposure", None) => Adjustment::Exposure {
                exposure: self.exposure.take()?,
                offset: self.offset.take()?,
                gamma: self.gamma.take()?,
            },
            _ => return None,
        };
        let leftover = self.levels.is_some()
            || [
                self.threshold_value,
                self.vibrance_amount,
                self.vibrance_saturation,
                self.brightness,
                self.contrast,
                self.exposure,
                self.offset,
                self.gamma,
            ]
            .iter()
            .any(Option::is_some);
        (!leftover).then_some(adjustment)
    }
}

impl<'de> Visitor<'de> for ParamsVisitor {
    type Value = Adjustment;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("color-adjust, brightness-contrast or exposure effect params")
    }

    // Compact recovery drafts store params positionally, so the tags decide the arity.
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Adjustment, A::Error> {
        let kind: String = element(&mut seq, 0)?;
        let adjustment = match kind.as_str() {
            "brightness-contrast" => Adjustment::BrightnessContrast {
                brightness: element(&mut seq, 1)?,
                contrast: element(&mut seq, 2)?,
            },
            "exposure" => Adjustment::Exposure {
                exposure: element(&mut seq, 1)?,
                offset: element(&mut seq, 2)?,
                gamma: element(&mut seq, 3)?,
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
                    "vibrance" => Adjustment::Vibrance {
                        amount: element(&mut seq, 2)?,
                        saturation: element(&mut seq, 3)?,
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
        let mut s = Slots::default();
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "kind" => once(&mut s.kind, &mut map, "kind")?,
                "adjustType" => once(&mut s.adjust_type, &mut map, "adjustType")?,
                "levels" => once(&mut s.levels, &mut map, "levels")?,
                "thresholdValue" => once(&mut s.threshold_value, &mut map, "thresholdValue")?,
                "vibranceAmount" => once(&mut s.vibrance_amount, &mut map, "vibranceAmount")?,
                "vibranceSaturation" => {
                    once(&mut s.vibrance_saturation, &mut map, "vibranceSaturation")?
                }
                "brightness" => once(&mut s.brightness, &mut map, "brightness")?,
                "contrast" => once(&mut s.contrast, &mut map, "contrast")?,
                "exposure" => once(&mut s.exposure, &mut map, "exposure")?,
                "offset" => once(&mut s.offset, &mut map, "offset")?,
                "gamma" => once(&mut s.gamma, &mut map, "gamma")?,
                other => return Err(de::Error::unknown_field(other, FIELDS)),
            }
        }
        match s.adjustment() {
            Some(adjustment) => checked(adjustment),
            None => Err(de::Error::custom(UNSUPPORTED)),
        }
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

    fn vibrance(amount: f64, saturation: f64) -> Adjustment {
        Adjustment::Vibrance { amount, saturation }
    }

    fn exposure(exposure: f64, offset: f64, gamma: f64) -> Adjustment {
        Adjustment::Exposure {
            exposure,
            offset,
            gamma,
        }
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

        let effect = Effect::new(vibrance(50., -25.)).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "color-adjust", "enabled": true, "opacity": 1,
                "params": {"kind": "color-adjust", "adjustType": "vibrance",
                    "vibranceAmount": 50.0, "vibranceSaturation": -25.0}})
        );
        assert!(serde_json::from_value::<Effect>(value).unwrap() == effect);

        let effect = Effect::new(exposure(1.5, -0.25, 2.2)).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "exposure", "enabled": true, "opacity": 1,
                "params": {"kind": "exposure", "exposure": 1.5, "offset": -0.25, "gamma": 2.2}})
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
            json!({"kind": "color-adjust", "adjustType": "vibrance",
                "vibranceAmount": 50, "vibranceSaturation": 0}),
            json!({"kind": "color-adjust", "adjustType": "vibrance",
                "vibranceAmount": -100, "vibranceSaturation": 100}),
            json!({"vibranceSaturation": -12.5, "vibranceAmount": 33.3,
                "adjustType": "vibrance", "kind": "color-adjust"}),
            json!({"kind": "exposure", "exposure": 0, "offset": 0, "gamma": 1}),
            json!({"kind": "exposure", "exposure": -5, "offset": 0.5, "gamma": 0.01}),
            json!({"gamma": 10, "offset": -0.5, "exposure": 5, "kind": "exposure"}),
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
    fn json_rejects_vibrance_it_cannot_reproduce() {
        let valid = json!({"id": ID, "type": "color-adjust", "enabled": true, "opacity": 1,
            "params": {"kind": "color-adjust", "adjustType": "vibrance",
                "vibranceAmount": 50, "vibranceSaturation": 0}});
        assert!(serde_json::from_value::<Effect>(valid.clone()).is_ok());
        let edits: &[fn(&mut Value)] = &[
            |v| {
                v["params"]
                    .as_object_mut()
                    .unwrap()
                    .remove("vibranceSaturation");
            },
            |v| {
                v["params"]
                    .as_object_mut()
                    .unwrap()
                    .remove("vibranceAmount");
            },
            |v| v["params"]["vibranceAmount"] = json!(100.5),
            |v| v["params"]["vibranceAmount"] = json!(-101),
            |v| v["params"]["vibranceSaturation"] = json!(100.01),
            |v| v["params"]["vibranceSaturation"] = json!(-150),
            |v| v["params"]["vibranceAmount"] = Value::Null,
            |v| v["params"]["vibranceAmount"] = json!("50"),
            |v| v["params"]["levels"] = json!(4),
            |v| v["params"]["exposure"] = json!(0),
            |v| v["params"]["channelGray"] = json!([1, 0, 0]),
            |v| v["params"]["adjustType"] = json!("channel-mixer"),
            |v| v["params"]["adjustType"] = json!("Vibrance"),
            |v| v["type"] = json!("exposure"),
            |v| v["opacity"] = json!(0.5),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut value = valid.clone();
            edit(&mut value);
            assert!(serde_json::from_value::<Effect>(value).is_err(), "edit {i}");
        }
        let duplicate = format!(
            r#"{{"id":"{}","type":"color-adjust","enabled":true,"opacity":1,"params":{{"kind":"color-adjust","adjustType":"vibrance","vibranceAmount":50,"vibranceAmount":50,"vibranceSaturation":0}}}}"#,
            ID
        );
        assert!(serde_json::from_str::<Effect>(&duplicate).is_err());
    }

    #[test]
    fn json_rejects_exposure_it_cannot_reproduce() {
        let valid = json!({"id": ID, "type": "exposure", "enabled": true, "opacity": 1,
            "params": {"kind": "exposure", "exposure": 1, "offset": 0, "gamma": 1}});
        assert!(serde_json::from_value::<Effect>(valid.clone()).is_ok());
        let edits: &[fn(&mut Value)] = &[
            // The web clamps gamma up to 0.01, so smaller values would not survive editing.
            |v| v["params"]["gamma"] = json!(0),
            |v| v["params"]["gamma"] = json!(0.009),
            |v| v["params"]["gamma"] = json!(-1),
            |v| v["params"]["gamma"] = json!(10.5),
            |v| v["params"]["exposure"] = json!(5.5),
            |v| v["params"]["exposure"] = json!(-5.01),
            |v| v["params"]["offset"] = json!(0.6),
            |v| v["params"]["offset"] = json!(-0.75),
            |v| v["params"]["offset"] = Value::Null,
            |v| {
                v["params"].as_object_mut().unwrap().remove("gamma");
            },
            |v| {
                v["params"].as_object_mut().unwrap().remove("offset");
            },
            |v| {
                v["params"].as_object_mut().unwrap().remove("exposure");
            },
            |v| v["params"]["adjustType"] = json!("exposure"),
            |v| v["params"]["contrast"] = json!(0),
            |v| v["params"]["vibranceAmount"] = json!(50),
            |v| v["params"]["kind"] = json!("brightness-contrast"),
            |v| v["params"]["kind"] = json!("color-adjust"),
            |v| v["type"] = json!("color-adjust"),
            |v| v["opacity"] = json!(0),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut value = valid.clone();
            edit(&mut value);
            assert!(serde_json::from_value::<Effect>(value).is_err(), "edit {i}");
        }
        let duplicate = format!(
            r#"{{"id":"{}","type":"exposure","enabled":true,"opacity":1,"params":{{"kind":"exposure","exposure":1,"offset":0,"gamma":1,"gamma":1}}}}"#,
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
            vibrance(f64::NAN, 0.),
            vibrance(0., f64::NEG_INFINITY),
            vibrance(100.5, 0.),
            vibrance(0., -100.5),
            exposure(f64::NAN, 0., 1.),
            exposure(0., f64::NAN, 1.),
            exposure(0., 0., f64::NAN),
            exposure(0., 0., f64::INFINITY),
            exposure(0., 0., 0.),
            exposure(0., 0., 0.0099),
            exposure(0., 0., 10.001),
            exposure(5.001, 0., 1.),
            exposure(0., -0.501, 1.),
        ] {
            assert!(Effect::new(adjustment).is_err(), "{adjustment:?}");
        }
        for adjustment in [
            vibrance(-100., -100.),
            vibrance(100., 100.),
            exposure(-5., -0.5, 0.01),
            exposure(5., 0.5, 10.),
        ] {
            assert!(Effect::new(adjustment).is_ok(), "{adjustment:?}");
        }
        let mut effect = Effect::new(Adjustment::Invert).unwrap();
        effect.adjustment = Adjustment::Posterize { levels: 1 };
        assert!(serde_json::to_value(&effect).is_err());
        assert!(rmp_serde::to_vec(&effect).is_err());
        for bad in [vibrance(0., 200.), exposure(0., 0., 0.)] {
            effect.adjustment = bad;
            assert!(serde_json::to_value(&effect).is_err());
            assert!(rmp_serde::to_vec(&effect).is_err());
        }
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
            vibrance(-37.5, 12.25),
            exposure(-2.5, 0.125, 0.45),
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
        let vibrant = rmp_serde::to_vec(&effects[5]).unwrap();
        assert!(vibrant
            .ends_with(&rmp_serde::to_vec(&("color-adjust", "vibrance", -37.5, 12.25)).unwrap()));
        let exposed = rmp_serde::to_vec(&effects[6]).unwrap();
        assert!(exposed.ends_with(&rmp_serde::to_vec(&("exposure", -2.5, 0.125, 0.45)).unwrap()));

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
        let integral = (
            id,
            "color-adjust",
            true,
            1,
            ("color-adjust", "vibrance", 50, -25),
        );
        let effect = decode(rmp_serde::to_vec(&integral).unwrap()).unwrap();
        assert!(effect.adjustment == vibrance(50., -25.));
        let integral = (id, "exposure", true, 1, ("exposure", 1, 0, 2));
        let effect = decode(rmp_serde::to_vec(&integral).unwrap()).unwrap();
        assert!(effect.adjustment == exposure(1., 0., 2.));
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
            rmp_serde::to_vec(&(
                id,
                "color-adjust",
                true,
                1,
                ("color-adjust", "vibrance", 50),
            )),
            rmp_serde::to_vec(&(
                id,
                "color-adjust",
                true,
                1,
                ("color-adjust", "vibrance", 50, 0, 1),
            )),
            rmp_serde::to_vec(&(
                id,
                "color-adjust",
                true,
                1,
                ("color-adjust", "vibrance", 101, 0),
            )),
            rmp_serde::to_vec(&(id, "exposure", true, 1, ("exposure", 1, 0))),
            rmp_serde::to_vec(&(id, "exposure", true, 1, ("exposure", 1, 0, 1, 0))),
            rmp_serde::to_vec(&(id, "exposure", true, 1, ("exposure", 1, 0, 0))),
            rmp_serde::to_vec(&(id, "color-adjust", true, 1, ("exposure", 1, 0, 1))),
            rmp_serde::to_vec(&(
                id,
                "exposure",
                true,
                1,
                ("color-adjust", "exposure", 1, 0, 1),
            )),
            rmp_serde::to_vec(&(id, "exposure", true, 0.5, ("exposure", 1, 0, 1))),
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

    #[test]
    fn vibrance_math_matches_color_adjust_ts() {
        // 0xc86464 has HSV saturation 0.5 and channel mean 133.33.
        assert_eq!(apply(vibrance(100., 0.), 0xc86464), 0xe95353);
        assert_eq!(apply(vibrance(-100., 0.), 0xc86464), 0xa77575);
        assert_eq!(apply(vibrance(0., 100.), 0xc86464), 0xff4343);
        // Saturation -100 makes boost -1, collapsing every channel onto the mean.
        assert_eq!(apply(vibrance(50., -100.), 0xc86464), 0x858585);
        // Fully saturated colors get no vibrance boost.
        assert_eq!(apply(vibrance(100., 0.), 0xff0000), 0xff0000);
        assert_eq!(apply(vibrance(-100., 0.), 0x00ff00), 0x00ff00);
        // max == 0 takes the zero-saturation branch instead of dividing by zero.
        assert_eq!(apply(vibrance(100., 100.), 0x000000), 0x000000);
        assert_eq!(apply(vibrance(100., 100.), 0xffffff), 0xffffff);
        for r in (0..=255u32).step_by(15) {
            for g in (0..=255u32).step_by(15) {
                for b in (0..=255u32).step_by(15) {
                    let rgb = r << 16 | g << 8 | b;
                    assert_eq!(apply(vibrance(0., 0.), rgb), rgb);
                    let [_, r2, g2, b2] = apply(vibrance(50., -100.), rgb).to_be_bytes();
                    assert!(r2 == g2 && g2 == b2, "{rgb:06x}");
                }
            }
        }
        for c in 0..=255u32 {
            let grey = c * 0x010101;
            assert_eq!(apply(vibrance(100., 100.), grey), grey);
        }
    }

    #[test]
    fn exposure_math_matches_color_adjust_ts() {
        assert_eq!(apply(exposure(1., 0., 1.), 0x406080), 0x80c0ff);
        assert_eq!(apply(exposure(-1., 0., 1.), 0x406080), 0x203040);
        assert_eq!(apply(exposure(5., 0., 1.), 0x080000), 0xff0000);
        assert_eq!(apply(exposure(-5., 0., 1.), 0xff0f00), 0x080000);
        // 127.5 rounds up, as Math.round does.
        assert_eq!(apply(exposure(0., 0.5, 1.), 0x000000), 0x808080);
        assert_eq!(apply(exposure(0., -0.5, 1.), 0xffffff), 0x808080);
        assert_eq!(apply(exposure(0., -0.5, 1.), 0x7f0000), 0x000000);
        assert_eq!(apply(exposure(0., 0., 2.), 0x1040ff), 0x4080ff);
        assert_eq!(apply(exposure(0., 0., 0.5), 0x8040ff), 0x4010ff);
        assert_eq!(apply(exposure(0., 0., 0.01), 0xfe80ff), 0xac00ff);
        assert_eq!(apply(exposure(0., 0., 10.), 0x00ff00), 0x00ff00);
        for c in 0..=255u32 {
            let grey = c * 0x010101;
            assert_eq!(apply(exposure(0., 0., 1.), grey), grey);
        }
    }

    #[test]
    fn layers_keep_alpha_and_round_trip_through_crow() {
        let mut d = crate::Drawing::new(3, 1).unwrap();
        let raster = vec![200, 100, 100, 180, 200, 100, 100, 255, 12, 34, 56, 0];
        let i = d.add_raster("Photo".into(), raster).unwrap();
        let before = d.layer_pixels(i);
        d.add_adjustment(i, vibrance(100., 0.)).unwrap();
        let vibrant = d.layer_pixels(i);
        assert_eq!(&vibrant[..8], &[233, 83, 83, 180, 233, 83, 83, 255]);
        d.add_adjustment(i, exposure(1., 0., 1.)).unwrap();
        let exposed = d.layer_pixels(i);
        assert_eq!(&exposed[..8], &[255, 166, 166, 180, 255, 166, 166, 255]);
        for pixels in [&vibrant, &exposed] {
            let alpha: Vec<u8> = pixels.chunks_exact(4).map(|p| p[3]).collect();
            assert_eq!(alpha, [180, 255, 0]);
        }
        assert_eq!(d.adjustment_count(i), 2);

        let saved = crate::Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(saved.matches_project(&d));
        assert_eq!(saved.layer_pixels(i), exposed);

        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), vibrant);
        d.clear_adjustments(i).unwrap();
        assert_eq!(d.layer_pixels(i), before);
    }
}
