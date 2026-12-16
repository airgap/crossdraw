//! Per-pixel color adjustments stored as web `Effect` objects in a layer's `effects`.
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{self, SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Serializes as the web `params` object of a `color-adjust`, `brightness-contrast`,
/// `exposure`, `shadow-highlight`, `photo-filter` or `black-white` effect. Values use the
/// web document's units, so vibrance is in percent.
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
    /// `shadows` and `highlights`, each -100 to 100.
    ShadowHighlight {
        shadows: f64,
        highlights: f64,
    },
    /// `color` is 0xRRGGBB, written as lowercase `#rrggbb`. Density 0 to 100.
    PhotoFilter {
        color: u32,
        density: f64,
        preserve_luminosity: bool,
    },
    /// `channel-mixer` written as `channelMatrix`. Rows are output red, green and blue and
    /// columns weigh input red, green and blue, so the first row is `rr, rg, rb`. Weights
    /// are any finite number, as the web neither clamps nor bounds them.
    ChannelMatrix {
        rows: [[f64; 3]; 3],
    },
    /// `channel-mixer` written as `channelGray`: every output channel is the same weighted
    /// sum of input red, green and blue.
    ChannelGray {
        weights: [f64; 3],
    },
    /// `black-white`: BT.709 grey where each hue slider, -200 to 300, brightens or darkens
    /// its hue. The optional web `tintColor` is not modeled, so tinted mixers are refused.
    BlackWhite {
        reds: f64,
        yellows: f64,
        greens: f64,
        cyans: f64,
        blues: f64,
        magentas: f64,
    },
}

const KINDS: &[&str] = &[
    "color-adjust",
    "brightness-contrast",
    "exposure",
    "shadow-highlight",
    "photo-filter",
    "black-white",
];
const ADJUST_TYPES: &[&str] = &[
    "invert",
    "desaturate",
    "posterize",
    "threshold",
    "vibrance",
    "channel-mixer",
];
const MATRIX_FIELDS: &[&str] = &["rr", "rg", "rb", "gr", "gg", "gb", "br", "bg", "bb"];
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
    "shadows",
    "highlights",
    "color",
    "density",
    "preserveLuminosity",
    "channelMatrix",
    "channelGray",
    "reds",
    "yellows",
    "greens",
    "cyans",
    "blues",
    "magentas",
];
const UNSUPPORTED: &str = "Unsupported color adjustment params";
const COLOR: &str = "Photo filter colors must be lowercase #rrggbb";
const CURVES: &str = "Channel mixer inputCurves and outputCurves are not supported";
const MIXER_SOURCE: &str = "Channel mixers need exactly one of channelMatrix or channelGray";
const MIXER_FIELDS: &str = "channelMatrix and channelGray belong only to channel-mixer adjustments";
const WEIGHTS: &str = "Channel mixer weights must be finite numbers";
const NOT_MIXER: &str = "Only channel mixer adjustments can be edited as a channel mixer";
const BLACK_WHITE: &str = "Choose black and white hue values from -200 to 300";
const TINT: &str = "Black and white tintColor is not supported";

// The web parses with parseInt, which also takes uppercase or partly invalid digits, but
// only lowercase #rrggbb is written back unchanged by serialization.
fn hex_color(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6
        || !digits
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// The web `clamp255`: `Math.round` after clamping, which matches `f64::round` for v >= 0.
fn clamp255(v: f64) -> u8 {
    v.clamp(0., 255.).round() as u8
}

impl Adjustment {
    fn kind(self) -> &'static str {
        match self {
            Self::BrightnessContrast { .. } => "brightness-contrast",
            Self::Exposure { .. } => "exposure",
            Self::ShadowHighlight { .. } => "shadow-highlight",
            Self::PhotoFilter { .. } => "photo-filter",
            Self::BlackWhite { .. } => "black-white",
            _ => "color-adjust",
        }
    }

    fn is_channel_mixer(self) -> bool {
        matches!(self, Self::ChannelMatrix { .. } | Self::ChannelGray { .. })
    }

    // Documented web ranges from color-adjust.ts. The web silently rounds and clamps
    // posterize levels and clamps gamma up to 0.01 and photo filter density into 0 to 100,
    // so a stored value must already be the one that renders.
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
            Self::ShadowHighlight {
                shadows,
                highlights,
            } => (
                percent(shadows) && percent(highlights),
                "Choose shadows and highlights from -100 to 100",
            ),
            Self::PhotoFilter { color, density, .. } => (
                color <= 0xff_ffff && (0.0..=100.).contains(&density),
                "Choose a photo filter color from #000000 to #ffffff and density from 0 to 100",
            ),
            Self::ChannelMatrix { rows } => (rows.iter().flatten().all(|w| w.is_finite()), WEIGHTS),
            Self::ChannelGray { weights } => (weights.iter().all(|w| w.is_finite()), WEIGHTS),
            Self::BlackWhite {
                reds,
                yellows,
                greens,
                cyans,
                blues,
                magentas,
            } => (
                [reds, yellows, greens, cyans, blues, magentas]
                    .iter()
                    .all(|v| (-200.0..=300.).contains(v)),
                BLACK_WHITE,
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
            Self::ShadowHighlight {
                shadows,
                highlights,
            } => {
                let (shadows, highlights) = (shadows / 100., highlights / 100.);
                let lum = luminance / 255.;
                let shadow_w = (1. - lum * 2.5).max(0.);
                let highlight_w = (lum * 2.5 - 1.5).max(0.);
                let lift = shadows * shadow_w * 80. - highlights * highlight_w * 80.;
                rgb.map(|c| clamp255(f64::from(c) + lift))
            }
            Self::PhotoFilter {
                color,
                density,
                preserve_luminosity,
            } => {
                let [_, fr, fg, fb] = color.to_be_bytes();
                let t = (density / 100.).clamp(0., 1.);
                let mut mixed =
                    [(r, fr), (g, fg), (b, fb)].map(|(c, f)| c * (1. - t) + f64::from(f) * t);
                if preserve_luminosity {
                    let [r, g, b] = mixed;
                    let mixed_luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    // A black mix cannot be rescaled, so the web leaves it black.
                    if mixed_luminance > 0. {
                        let scale = luminance / mixed_luminance;
                        mixed = mixed.map(|c| c * scale);
                    }
                }
                mixed.map(clamp255)
            }
            // applyChannelMixer sums left to right. An overflowing inf - inf sum is NaN,
            // which both clamp255 here and the web's Uint8ClampedArray store as 0.
            Self::ChannelMatrix { rows } => {
                rows.map(|[wr, wg, wb]| clamp255(wr * r + wg * g + wb * b))
            }
            Self::ChannelGray {
                weights: [wr, wg, wb],
            } => [clamp255(wr * r + wg * g + wb * b); 3],
            // applyBlackWhiteMixer without a tint. Luminance is taken from the 0-1 channels
            // rather than divided afterwards, so every f64 rounding step matches.
            Self::BlackWhite {
                reds,
                yellows,
                greens,
                cyans,
                blues,
                magentas,
            } => {
                let sliders = [reds, yellows, greens, cyans, blues, magentas];
                let [r, g, b] = [r / 255., g / 255., b / 255.];
                let mut lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let max = r.max(g).max(b);
                let chroma = max - r.min(g).min(b);
                if chroma > 0.001 {
                    let hue = if max == r {
                        ((g - b) / chroma + 6.) % 6.
                    } else if max == g {
                        (b - r) / chroma + 2.
                    } else {
                        (r - g) / chroma + 4.
                    };
                    // Each sector lerps toward the next slider, with magentas wrapping to reds.
                    let sector = hue.floor().min(5.);
                    let from = sector as usize;
                    let (start, end) = (sliders[from], sliders[(from + 1) % 6]);
                    let adj = start + (end - start) * (hue - sector);
                    lum += adj / 100. * chroma * 0.5;
                }
                [clamp255(lum * 255.); 3]
            }
        }
    }
}

impl Serialize for Adjustment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.validate().map_err(<S::Error as ser::Error>::custom)?;
        let len = match self {
            Self::Invert | Self::Desaturate => 2,
            Self::Posterize { .. }
            | Self::Threshold { .. }
            | Self::BrightnessContrast { .. }
            | Self::ShadowHighlight { .. }
            | Self::ChannelMatrix { .. }
            | Self::ChannelGray { .. } => 3,
            Self::Vibrance { .. } | Self::Exposure { .. } | Self::PhotoFilter { .. } => 4,
            Self::BlackWhite { .. } => 7,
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
            Self::ShadowHighlight {
                shadows,
                highlights,
            } => {
                params.serialize_field("shadows", &shadows)?;
                params.serialize_field("highlights", &highlights)?;
            }
            Self::PhotoFilter {
                color,
                density,
                preserve_luminosity,
            } => {
                params.serialize_field("color", &format!("#{color:06x}"))?;
                params.serialize_field("density", &density)?;
                params.serialize_field("preserveLuminosity", &preserve_luminosity)?;
            }
            // Each form is written back as it was read, so web documents keep their shape.
            Self::ChannelMatrix { rows } => {
                params.serialize_field("adjustType", "channel-mixer")?;
                params.serialize_field("channelMatrix", &Matrix(rows))?;
            }
            Self::ChannelGray { weights } => {
                params.serialize_field("adjustType", "channel-mixer")?;
                params.serialize_field("channelGray", &weights)?;
            }
            Self::BlackWhite {
                reds,
                yellows,
                greens,
                cyans,
                blues,
                magentas,
            } => {
                params.serialize_field("reds", &reds)?;
                params.serialize_field("yellows", &yellows)?;
                params.serialize_field("greens", &greens)?;
                params.serialize_field("cyans", &cyans)?;
                params.serialize_field("blues", &blues)?;
                params.serialize_field("magentas", &magentas)?;
            }
        }
        params.end()
    }
}

/// The web `channelMatrix` object. Compact drafts store it as nine numbers in row order.
struct Matrix([[f64; 3]; 3]);

impl Serialize for Matrix {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut matrix = serializer.serialize_struct("ChannelMatrix", MATRIX_FIELDS.len())?;
        for (&field, weight) in MATRIX_FIELDS.iter().zip(self.0.iter().flatten()) {
            matrix.serialize_field(field, weight)?;
        }
        matrix.end()
    }
}

impl<'de> Deserialize<'de> for Matrix {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("ChannelMatrix", MATRIX_FIELDS, MatrixVisitor)
    }
}

struct MatrixVisitor;

impl<'de> Visitor<'de> for MatrixVisitor {
    type Value = Matrix;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a channelMatrix object with rr, rg, rb, gr, gg, gb, br, bg and bb")
    }

    // Only the object form is accepted under the channelMatrix key, as the web reads
    // m.rr and friends. A missing weight would render as NaN, so all nine are required.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Matrix, A::Error> {
        let mut weights = [None::<f64>; 9];
        while let Some(key) = map.next_key::<String>()? {
            let i = MATRIX_FIELDS
                .iter()
                .position(|f| *f == key)
                .ok_or_else(|| de::Error::unknown_field(&key, MATRIX_FIELDS))?;
            if weights[i].is_some() {
                return Err(de::Error::duplicate_field(MATRIX_FIELDS[i]));
            }
            weights[i] = Some(map.next_value()?);
        }
        let mut rows = [[0.; 3]; 3];
        for (i, weight) in weights.into_iter().enumerate() {
            rows[i / 3][i % 3] =
                weight.ok_or_else(|| de::Error::missing_field(MATRIX_FIELDS[i]))?;
        }
        Ok(Matrix(rows))
    }
}

/// Reads up to `N` numbers and fails on any more, returning how many were present.
fn weights<'de, A: SeqAccess<'de>, const N: usize>(
    seq: &mut A,
    expected: &dyn de::Expected,
) -> Result<([f64; N], usize), A::Error> {
    let mut out = [0.; N];
    let mut len = 0;
    while let Some(weight) = seq.next_element::<f64>()? {
        if len == N {
            return Err(de::Error::invalid_length(N + 1, expected));
        }
        out[len] = weight;
        len += 1;
    }
    Ok((out, len))
}

/// The web `channelGray` tuple of exactly three weights.
struct Gray([f64; 3]);

impl<'de> Deserialize<'de> for Gray {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(GrayVisitor)
    }
}

struct GrayVisitor;

impl<'de> Visitor<'de> for GrayVisitor {
    type Value = Gray;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a channelGray array of three numbers")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Gray, A::Error> {
        match weights::<A, 3>(&mut seq, &self)? {
            (gray, 3) => Ok(Gray(gray)),
            (_, len) => Err(de::Error::invalid_length(len, &self)),
        }
    }
}

/// The third compact draft element of a channel mixer: three numbers for `channelGray`
/// or nine, in row order, for `channelMatrix`.
struct CompactMixer(Adjustment);

impl<'de> Deserialize<'de> for CompactMixer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(CompactMixerVisitor)
    }
}

struct CompactMixerVisitor;

impl<'de> Visitor<'de> for CompactMixerVisitor {
    type Value = CompactMixer;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("three channelGray or nine channelMatrix weights")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<CompactMixer, A::Error> {
        let adjustment = match weights::<A, 9>(&mut seq, &self)? {
            ([r, g, b, ..], 3) => Adjustment::ChannelGray { weights: [r, g, b] },
            ([rr, rg, rb, gr, gg, gb, br, bg, bb], 9) => Adjustment::ChannelMatrix {
                rows: [[rr, rg, rb], [gr, gg, gb], [br, bg, bb]],
            },
            (_, len) => return Err(de::Error::invalid_length(len, &self)),
        };
        Ok(CompactMixer(adjustment))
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
    shadows: Option<f64>,
    highlights: Option<f64>,
    color: Option<String>,
    density: Option<f64>,
    preserve_luminosity: Option<bool>,
    channel_matrix: Option<Matrix>,
    channel_gray: Option<Gray>,
    reds: Option<f64>,
    yellows: Option<f64>,
    greens: Option<f64>,
    cyans: Option<f64>,
    blues: Option<f64>,
    magentas: Option<f64>,
}

impl Slots {
    // The web lets channelGray silently override channelMatrix and falls back to the
    // identity without either, so only one stored form reproduces itself unchanged.
    fn mixer_error(&self) -> Option<&'static str> {
        let mixer = self.kind.as_deref() == Some("color-adjust")
            && self.adjust_type.as_deref() == Some("channel-mixer");
        let forms =
            usize::from(self.channel_matrix.is_some()) + usize::from(self.channel_gray.is_some());
        match (mixer, forms) {
            (true, 1) | (false, 0) => None,
            (true, _) => Some(MIXER_SOURCE),
            (false, _) => Some(MIXER_FIELDS),
        }
    }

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
            ("color-adjust", Some("channel-mixer")) => {
                match (self.channel_matrix.take(), self.channel_gray.take()) {
                    (Some(Matrix(rows)), None) => Adjustment::ChannelMatrix { rows },
                    (None, Some(Gray(weights))) => Adjustment::ChannelGray { weights },
                    _ => return None,
                }
            }
            ("brightness-contrast", None) => Adjustment::BrightnessContrast {
                brightness: self.brightness.take()?,
                contrast: self.contrast.take()?,
            },
            ("exposure", None) => Adjustment::Exposure {
                exposure: self.exposure.take()?,
                offset: self.offset.take()?,
                gamma: self.gamma.take()?,
            },
            ("shadow-highlight", None) => Adjustment::ShadowHighlight {
                shadows: self.shadows.take()?,
                highlights: self.highlights.take()?,
            },
            ("photo-filter", None) => Adjustment::PhotoFilter {
                color: hex_color(&self.color.take()?)?,
                density: self.density.take()?,
                preserve_luminosity: self.preserve_luminosity.take()?,
            },
            ("black-white", None) => Adjustment::BlackWhite {
                reds: self.reds.take()?,
                yellows: self.yellows.take()?,
                greens: self.greens.take()?,
                cyans: self.cyans.take()?,
                blues: self.blues.take()?,
                magentas: self.magentas.take()?,
            },
            _ => return None,
        };
        let leftover = self.levels.is_some()
            || self.color.is_some()
            || self.preserve_luminosity.is_some()
            || self.channel_matrix.is_some()
            || self.channel_gray.is_some()
            || [
                self.threshold_value,
                self.vibrance_amount,
                self.vibrance_saturation,
                self.brightness,
                self.contrast,
                self.exposure,
                self.offset,
                self.gamma,
                self.shadows,
                self.highlights,
                self.density,
                self.reds,
                self.yellows,
                self.greens,
                self.cyans,
                self.blues,
                self.magentas,
            ]
            .iter()
            .any(Option::is_some);
        (!leftover).then_some(adjustment)
    }
}

impl<'de> Visitor<'de> for ParamsVisitor {
    type Value = Adjustment;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("color adjustment effect params")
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
            "shadow-highlight" => Adjustment::ShadowHighlight {
                shadows: element(&mut seq, 1)?,
                highlights: element(&mut seq, 2)?,
            },
            "photo-filter" => {
                let color: String = element(&mut seq, 1)?;
                Adjustment::PhotoFilter {
                    color: hex_color(&color)
                        .ok_or_else(|| <A::Error as de::Error>::custom(COLOR))?,
                    density: element(&mut seq, 2)?,
                    preserve_luminosity: element(&mut seq, 3)?,
                }
            }
            "black-white" => Adjustment::BlackWhite {
                reds: element(&mut seq, 1)?,
                yellows: element(&mut seq, 2)?,
                greens: element(&mut seq, 3)?,
                cyans: element(&mut seq, 4)?,
                blues: element(&mut seq, 5)?,
                magentas: element(&mut seq, 6)?,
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
                    "channel-mixer" => element::<CompactMixer, A>(&mut seq, 2)?.0,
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
                "shadows" => once(&mut s.shadows, &mut map, "shadows")?,
                "highlights" => once(&mut s.highlights, &mut map, "highlights")?,
                "color" => once(&mut s.color, &mut map, "color")?,
                "density" => once(&mut s.density, &mut map, "density")?,
                "preserveLuminosity" => {
                    once(&mut s.preserve_luminosity, &mut map, "preserveLuminosity")?
                }
                "channelMatrix" => once(&mut s.channel_matrix, &mut map, "channelMatrix")?,
                "channelGray" => once(&mut s.channel_gray, &mut map, "channelGray")?,
                "reds" => once(&mut s.reds, &mut map, "reds")?,
                "yellows" => once(&mut s.yellows, &mut map, "yellows")?,
                "greens" => once(&mut s.greens, &mut map, "greens")?,
                "cyans" => once(&mut s.cyans, &mut map, "cyans")?,
                "blues" => once(&mut s.blues, &mut map, "blues")?,
                "magentas" => once(&mut s.magentas, &mut map, "magentas")?,
                // Curves change the render and are not modeled, so even empty ones are refused
                // rather than dropped on save.
                "inputCurves" | "outputCurves" => return Err(de::Error::custom(CURVES)),
                // Any tintColor, even null or empty, would be dropped or misrendered on save.
                "tintColor" => return Err(de::Error::custom(TINT)),
                other => return Err(de::Error::unknown_field(other, FIELDS)),
            }
        }
        if let Some(message) = s.mixer_error() {
            return Err(de::Error::custom(message));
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

    /// The adjustment at `slot` in a layer's stack, first applied first, for editing.
    pub fn adjustment(&self, index: usize, slot: usize) -> Option<Adjustment> {
        Some(self.strokes.get(index)?.effects.get(slot)?.adjustment)
    }

    /// Replaces the weights of an existing channel mixer as one undo step. The effect keeps
    /// its ID and enabled state and may switch between matrix and gray form. Rejected or
    /// unchanged weights leave the document and history untouched.
    pub fn set_channel_mixer(
        &mut self,
        index: usize,
        slot: usize,
        mixer: Adjustment,
    ) -> Result<(), String> {
        self.check_layer(index)?;
        let current = self.strokes[index]
            .effects
            .get(slot)
            .ok_or("Select an existing adjustment")?
            .adjustment;
        if !current.is_channel_mixer() || !mixer.is_channel_mixer() {
            return Err(NOT_MIXER.into());
        }
        mixer.validate()?;
        // Numeric equality merges positive and negative zero, but both signs survive the file format.
        let same = match (current, mixer) {
            (Adjustment::ChannelMatrix { rows: a }, Adjustment::ChannelMatrix { rows: b }) => {
                a.map(|row| row.map(f64::to_bits)) == b.map(|row| row.map(f64::to_bits))
            }
            (Adjustment::ChannelGray { weights: a }, Adjustment::ChannelGray { weights: b }) => {
                a.map(f64::to_bits) == b.map(f64::to_bits)
            }
            _ => false,
        };
        if same {
            return Ok(());
        }
        let mut stack = self.strokes[index].effects.clone();
        stack[slot].adjustment = mixer;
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

    fn shadow_highlight(shadows: f64, highlights: f64) -> Adjustment {
        Adjustment::ShadowHighlight {
            shadows,
            highlights,
        }
    }

    fn photo_filter(color: u32, density: f64, preserve_luminosity: bool) -> Adjustment {
        Adjustment::PhotoFilter {
            color,
            density,
            preserve_luminosity,
        }
    }

    fn matrix(rows: [[f64; 3]; 3]) -> Adjustment {
        Adjustment::ChannelMatrix { rows }
    }

    fn gray(weights: [f64; 3]) -> Adjustment {
        Adjustment::ChannelGray { weights }
    }

    fn black_white([reds, yellows, greens, cyans, blues, magentas]: [f64; 6]) -> Adjustment {
        Adjustment::BlackWhite {
            reds,
            yellows,
            greens,
            cyans,
            blues,
            magentas,
        }
    }

    /// A black and white mixer with only slider `i` (reds first) moved to `value`.
    fn black_white_only(i: usize, value: f64) -> Adjustment {
        let mut sliders = [0.; 6];
        sliders[i] = value;
        black_white(sliders)
    }

    /// Applies `edit` to a copy of `base` and checks the effect is refused with `expected`.
    fn rejects(base: &Value, edit: impl FnOnce(&mut Value), expected: &str) {
        let mut value = base.clone();
        edit(&mut value);
        match serde_json::from_value::<Effect>(value.clone()) {
            Ok(_) => panic!("accepted {value}"),
            Err(e) => assert!(e.to_string().contains(expected), "{value}: {e}"),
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

        let effect = Effect::new(shadow_highlight(35., -12.5)).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "shadow-highlight", "enabled": true, "opacity": 1,
                "params": {"kind": "shadow-highlight", "shadows": 35.0, "highlights": -12.5}})
        );
        assert!(serde_json::from_value::<Effect>(value).unwrap() == effect);

        // Leading zeros stay, so the web parses the same three channels back.
        let effect = Effect::new(photo_filter(0x00a5f0, 25., true)).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "photo-filter", "enabled": true, "opacity": 1,
                "params": {"kind": "photo-filter", "color": "#00a5f0", "density": 25.0,
                    "preserveLuminosity": true}})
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
            json!({"kind": "shadow-highlight", "shadows": 0, "highlights": 0}),
            json!({"kind": "shadow-highlight", "shadows": -100, "highlights": 100}),
            json!({"highlights": -100, "shadows": 100, "kind": "shadow-highlight"}),
            json!({"kind": "photo-filter", "color": "#000000", "density": 0,
                "preserveLuminosity": false}),
            json!({"kind": "photo-filter", "color": "#ffffff", "density": 100,
                "preserveLuminosity": true}),
            json!({"preserveLuminosity": true, "density": 33.3, "color": "#ec8a00",
                "kind": "photo-filter"}),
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
    fn json_rejects_shadow_highlight_it_cannot_reproduce() {
        let valid = json!({"id": ID, "type": "shadow-highlight", "enabled": true, "opacity": 1,
            "params": {"kind": "shadow-highlight", "shadows": 25, "highlights": -25}});
        assert!(serde_json::from_value::<Effect>(valid.clone()).is_ok());
        let edits: &[fn(&mut Value)] = &[
            |v| v["params"]["shadows"] = json!(100.01),
            |v| v["params"]["shadows"] = json!(-101),
            |v| v["params"]["highlights"] = json!(150),
            |v| v["params"]["highlights"] = json!(-100.5),
            |v| v["params"]["shadows"] = Value::Null,
            |v| v["params"]["highlights"] = json!("0"),
            |v| v["params"]["shadows"] = json!(true),
            |v| {
                v["params"].as_object_mut().unwrap().remove("shadows");
            },
            |v| {
                v["params"].as_object_mut().unwrap().remove("highlights");
            },
            |v| v["params"]["adjustType"] = json!("shadow-highlight"),
            |v| v["params"]["exposure"] = json!(0),
            |v| v["params"]["density"] = json!(0),
            |v| v["params"]["color"] = json!("#000000"),
            |v| v["params"]["preserveLuminosity"] = json!(false),
            |v| v["params"]["midtones"] = json!(0),
            |v| v["params"]["kind"] = json!("photo-filter"),
            |v| v["params"]["kind"] = json!("shadowHighlight"),
            |v| v["type"] = json!("exposure"),
            |v| v["opacity"] = json!(0.5),
            |v| v["id"] = json!("shadow-highlight-1"),
            |v| v["name"] = json!("Shadow/Highlight"),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut value = valid.clone();
            edit(&mut value);
            assert!(serde_json::from_value::<Effect>(value).is_err(), "edit {i}");
        }
        let duplicate = format!(
            r#"{{"id":"{}","type":"shadow-highlight","enabled":true,"opacity":1,"params":{{"kind":"shadow-highlight","shadows":1,"highlights":0,"shadows":1}}}}"#,
            ID
        );
        assert!(serde_json::from_str::<Effect>(&duplicate).is_err());
    }

    #[test]
    fn json_rejects_photo_filter_it_cannot_reproduce() {
        let valid = json!({"id": ID, "type": "photo-filter", "enabled": true, "opacity": 1,
            "params": {"kind": "photo-filter", "color": "#ec8a00", "density": 25,
                "preserveLuminosity": true}});
        assert!(serde_json::from_value::<Effect>(valid.clone()).is_ok());
        let edits: &[fn(&mut Value)] = &[
            // Each of these colors is read by parseInt but would be rewritten on save.
            |v| v["params"]["color"] = json!("#EC8A00"),
            |v| v["params"]["color"] = json!("ec8a00"),
            |v| v["params"]["color"] = json!("#ec8a0"),
            |v| v["params"]["color"] = json!("#ec8a000"),
            |v| v["params"]["color"] = json!("#ec8a00ff"),
            |v| v["params"]["color"] = json!("#fff"),
            |v| v["params"]["color"] = json!("#ec8g00"),
            |v| v["params"]["color"] = json!("#+c8a00"),
            |v| v["params"]["color"] = json!(" #ec8a00"),
            |v| v["params"]["color"] = json!("##ec8a0"),
            |v| v["params"]["color"] = json!(""),
            |v| v["params"]["color"] = json!(0xec8a00),
            |v| v["params"]["color"] = Value::Null,
            |v| v["params"]["density"] = json!(100.5),
            |v| v["params"]["density"] = json!(-0.01),
            |v| v["params"]["density"] = json!("25"),
            |v| v["params"]["density"] = Value::Null,
            |v| v["params"]["preserveLuminosity"] = json!(1),
            |v| v["params"]["preserveLuminosity"] = json!("true"),
            |v| v["params"]["preserveLuminosity"] = Value::Null,
            |v| {
                v["params"].as_object_mut().unwrap().remove("color");
            },
            |v| {
                v["params"].as_object_mut().unwrap().remove("density");
            },
            |v| {
                v["params"]
                    .as_object_mut()
                    .unwrap()
                    .remove("preserveLuminosity");
            },
            |v| v["params"]["adjustType"] = json!("photo-filter"),
            |v| v["params"]["shadows"] = json!(0),
            |v| v["params"]["gamma"] = json!(1),
            |v| v["params"]["levels"] = json!(4),
            |v| v["params"]["opacity"] = json!(1),
            |v| v["params"]["kind"] = json!("shadow-highlight"),
            |v| v["params"]["kind"] = json!("color-adjust"),
            |v| v["type"] = json!("color-overlay"),
            |v| v["opacity"] = json!(0.25),
            |v| v["enabled"] = json!(1),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut value = valid.clone();
            edit(&mut value);
            assert!(serde_json::from_value::<Effect>(value).is_err(), "edit {i}");
        }
        let duplicate = format!(
            r##"{{"id":"{}","type":"photo-filter","enabled":true,"opacity":1,"params":{{"kind":"photo-filter","color":"#ec8a00","color":"#ec8a00","density":25,"preserveLuminosity":true}}}}"##,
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
            shadow_highlight(f64::NAN, 0.),
            shadow_highlight(0., f64::NAN),
            shadow_highlight(f64::INFINITY, 0.),
            shadow_highlight(0., f64::NEG_INFINITY),
            shadow_highlight(100.001, 0.),
            shadow_highlight(0., -100.001),
            photo_filter(0x100_0000, 50., false),
            photo_filter(u32::MAX, 50., true),
            photo_filter(0xffffff, f64::NAN, false),
            photo_filter(0xffffff, f64::INFINITY, false),
            photo_filter(0xffffff, -f64::MIN_POSITIVE, false),
            photo_filter(0xffffff, 100.001, true),
        ] {
            assert!(Effect::new(adjustment).is_err(), "{adjustment:?}");
        }
        for adjustment in [
            vibrance(-100., -100.),
            vibrance(100., 100.),
            exposure(-5., -0.5, 0.01),
            exposure(5., 0.5, 10.),
            shadow_highlight(-100., -100.),
            shadow_highlight(100., 100.),
            photo_filter(0, 0., false),
            photo_filter(0xffffff, 100., true),
            photo_filter(0x123456, -0., false),
        ] {
            assert!(Effect::new(adjustment).is_ok(), "{adjustment:?}");
        }
        let mut effect = Effect::new(Adjustment::Invert).unwrap();
        effect.adjustment = Adjustment::Posterize { levels: 1 };
        assert!(serde_json::to_value(&effect).is_err());
        assert!(rmp_serde::to_vec(&effect).is_err());
        for bad in [
            vibrance(0., 200.),
            exposure(0., 0., 0.),
            shadow_highlight(0., f64::NAN),
            photo_filter(0x100_0000, 50., false),
            photo_filter(0, 101., false),
        ] {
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
            shadow_highlight(-12.5, 87.5),
            photo_filter(0x0a0b0c, 62.5, true),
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
        let lifted = rmp_serde::to_vec(&effects[7]).unwrap();
        assert!(lifted.ends_with(&rmp_serde::to_vec(&("shadow-highlight", -12.5, 87.5)).unwrap()));
        let filtered = rmp_serde::to_vec(&effects[8]).unwrap();
        assert!(filtered
            .ends_with(&rmp_serde::to_vec(&("photo-filter", "#0a0b0c", 62.5, true)).unwrap()));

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
        let integral = (
            id,
            "shadow-highlight",
            true,
            1,
            ("shadow-highlight", -10, 20),
        );
        let effect = decode(rmp_serde::to_vec(&integral).unwrap()).unwrap();
        assert!(effect.adjustment == shadow_highlight(-10., 20.));
        let integral = (
            id,
            "photo-filter",
            false,
            1,
            ("photo-filter", "#ff8000", 50, false),
        );
        let effect = decode(rmp_serde::to_vec(&integral).unwrap()).unwrap();
        assert!(!effect.enabled && effect.adjustment == photo_filter(0xff8000, 50., false));
        fn wrap<P: serde::Serialize>(id: &str, kind: &str, params: P) -> Vec<u8> {
            rmp_serde::to_vec(&(id, kind, true, 1, params)).unwrap()
        }
        let (sh, pf) = ("shadow-highlight", "photo-filter");
        for bad in [
            wrap(id, sh, (sh, 1)),
            wrap(id, sh, (sh, 1, 0, 0)),
            wrap(id, sh, (sh, 101, 0)),
            wrap(id, sh, (sh, 0, -100.5)),
            wrap(id, sh, (sh, "0", 0)),
            wrap(id, sh, (pf, "#ff8000", 50, true)),
            wrap(id, pf, (pf, "#ff8000", 50)),
            wrap(id, pf, (pf, "#ff8000", 50, true, 1)),
            wrap(id, pf, (pf, "#FF8000", 50, true)),
            wrap(id, pf, (pf, "#ff800", 50, true)),
            wrap(id, pf, (pf, 0xff8000, 50, true)),
            wrap(id, pf, (pf, "#ff8000", 50, 1)),
            wrap(id, pf, (pf, "#ff8000", 150, true)),
            wrap(id, pf, (pf, "#ff8000", -1, true)),
            wrap(id, pf, (sh, 0, 0)),
        ] {
            assert!(decode(bad.clone()).is_err(), "{bad:02x?}");
        }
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
    fn shadow_highlight_math_matches_color_adjust_ts() {
        // Black has full shadow weight, so the lift is the whole 80.
        assert_eq!(apply(shadow_highlight(100., 0.), 0x000000), 0x505050);
        assert_eq!(apply(shadow_highlight(-100., 0.), 0x000000), 0x000000);
        assert_eq!(apply(shadow_highlight(50., 50.), 0x000000), 0x282828);
        // White has full highlight weight and no shadow weight.
        assert_eq!(apply(shadow_highlight(0., 100.), 0xffffff), 0xafafaf);
        assert_eq!(apply(shadow_highlight(0., -100.), 0xffffff), 0xffffff);
        assert_eq!(apply(shadow_highlight(50., 50.), 0xffffff), 0xd7d7d7);
        assert_eq!(apply(shadow_highlight(100., 100.), 0x404040), 0x5e5e5e);
        assert_eq!(apply(shadow_highlight(-100., -100.), 0x404040), 0x222222);
        assert_eq!(apply(shadow_highlight(100., 100.), 0xc0c0c0), 0xa1a1a1);
        assert_eq!(apply(shadow_highlight(-100., -100.), 0xc0c0c0), 0xdfdfdf);
        // One lift from BT.709 luminance moves every channel, clamping red at 255.
        assert_eq!(apply(shadow_highlight(100., 0.), 0xff0000), 0xff2525);
        for r in (0..=255u32).step_by(15) {
            for g in (0..=255u32).step_by(15) {
                for b in (0..=255u32).step_by(15) {
                    let rgb = r << 16 | g << 8 | b;
                    assert_eq!(apply(shadow_highlight(0., 0.), rgb), rgb);
                }
            }
        }
        // Luminance 0.4 to 0.6 is midtone, where neither weight applies.
        for c in 102..=153u32 {
            let grey = c * 0x010101;
            assert_eq!(apply(shadow_highlight(100., -100.), grey), grey);
            assert_eq!(apply(shadow_highlight(-100., 100.), grey), grey);
        }
    }

    #[test]
    fn photo_filter_math_matches_color_adjust_ts() {
        let orange = 0xff8800;
        assert_eq!(apply(photo_filter(orange, 50., false), 0x000000), 0x804400);
        assert_eq!(apply(photo_filter(orange, 100., false), 0x123456), orange);
        assert_eq!(
            apply(photo_filter(0x3366cc, 25., false), 0xffffff),
            0xccd9f2
        );
        // 127.5 rounds up, as Math.round does.
        assert_eq!(
            apply(photo_filter(0xff0000, 50., false), 0x000000),
            0x800000
        );
        assert_eq!(apply(photo_filter(orange, 50., true), 0x808080), 0xaf793b);
        assert_eq!(
            apply(photo_filter(0x0000ff, 100., true), 0x101010),
            0x0000de
        );
        assert_eq!(
            apply(photo_filter(0xff0000, 100., true), 0x808080),
            0xff0000
        );
        // Preserving the luminosity of black scales every mix to black.
        assert_eq!(apply(photo_filter(orange, 50., true), 0x000000), 0x000000);
        // A black mix has zero luminance and is left unscaled.
        assert_eq!(
            apply(photo_filter(0x000000, 100., true), 0xffffff),
            0x000000
        );
        for r in (0..=255u32).step_by(15) {
            for g in (0..=255u32).step_by(15) {
                for b in (0..=255u32).step_by(15) {
                    let rgb = r << 16 | g << 8 | b;
                    for preserve in [false, true] {
                        assert_eq!(apply(photo_filter(orange, 0., preserve), rgb), rgb);
                        assert_eq!(apply(photo_filter(rgb, 50., preserve), rgb), rgb);
                    }
                    assert_eq!(apply(photo_filter(rgb, 100., false), 0x7f7f7f), rgb);
                }
            }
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

    #[test]
    fn shadow_highlight_and_photo_filter_undo_redo_and_reopen_independently() {
        let mut d = crate::Drawing::new(2, 1).unwrap();
        let i = d
            .add_raster("Photo".into(), vec![0x40, 0x40, 0x40, 200, 0xff, 0, 0, 255])
            .unwrap();
        let other = d
            .add_raster("Other".into(), vec![1, 2, 3, 255, 4, 5, 6, 128])
            .unwrap();
        let before = d.layer_pixels(i);
        let untouched = d.layer_pixels(other);

        d.add_adjustment(i, shadow_highlight(100., 0.)).unwrap();
        let lifted = d.layer_pixels(i);
        assert_eq!(lifted, [94, 94, 94, 200, 255, 37, 37, 255]);
        d.add_adjustment(i, photo_filter(0xff8800, 50., false))
            .unwrap();
        let filtered = d.layer_pixels(i);
        // 174.5, 86.5 and 18.5 round up, as Math.round does.
        assert_eq!(filtered, [175, 115, 47, 200, 255, 87, 19, 255]);
        let stack = d.strokes[i].effects.clone();
        assert!(stack[0].adjustment == shadow_highlight(100., 0.));
        assert!(stack[1].adjustment == photo_filter(0xff8800, 50., false));
        assert_eq!(d.adjustment_count(other), 0);
        assert_eq!(d.layer_pixels(other), untouched);

        let saved = crate::Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(saved.matches_project(&d));
        assert!(saved.strokes[i].effects == stack);
        assert_eq!(saved.layer_pixels(i), filtered);
        assert_eq!(saved.layer_pixels(other), untouched);

        // Each adjustment is its own history step, and redo restores the same effect IDs.
        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), lifted);
        assert!(d.strokes[i].effects[..] == stack[..1]);
        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), before);
        assert!(d.strokes[i].effects.is_empty());
        assert!(d.redo());
        assert_eq!(d.layer_pixels(i), lifted);
        assert!(d.redo());
        assert_eq!(d.layer_pixels(i), filtered);
        assert!(d.strokes[i].effects == stack);
        assert!(d.matches_project(&saved));

        // A new edit after undo replaces the photo filter and drops its redo.
        assert!(d.undo());
        d.add_adjustment(i, photo_filter(0x0000ff, 50., true))
            .unwrap();
        assert!(!d.redo());
        assert_eq!(d.layer_pixels(i), [79, 79, 255, 200, 209, 30, 239, 255]);
        assert!(d.strokes[i].effects[..1] == stack[..1]);
        assert!(d.strokes[i].effects[1].id != stack[1].id);
        assert_eq!(d.layer_pixels(other), untouched);
        let reopened = crate::Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(reopened.matches_project(&d));
        assert!(!reopened.matches_project(&saved));
        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), lifted);
    }

    #[test]
    fn channel_mixer_json_keeps_its_web_form() {
        let rows = [[0.5, -0.25, 0.75], [-1.5, 2., 0.], [0.125, -0., 1.]];
        let effect = Effect::new(matrix(rows)).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "color-adjust", "enabled": true, "opacity": 1,
                "params": {"kind": "color-adjust", "adjustType": "channel-mixer",
                    "channelMatrix": {"rr": 0.5, "rg": -0.25, "rb": 0.75, "gr": -1.5,
                        "gg": 2.0, "gb": 0.0, "br": 0.125, "bg": -0.0, "bb": 1.0}}})
        );
        let back: Effect = serde_json::from_value(value).unwrap();
        assert!(back == effect);
        // Even the sign of a zero weight survives.
        let Adjustment::ChannelMatrix { rows: read } = back.adjustment else {
            panic!("matrix read back as {:?}", back.adjustment);
        };
        assert!(read[2][1].is_sign_negative() && read[1][2].is_sign_positive());

        let effect = Effect::new(gray([0.299, 0.587, -0.114])).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "color-adjust", "enabled": true, "opacity": 1,
                "params": {"kind": "color-adjust", "adjustType": "channel-mixer",
                    "channelGray": [0.299, 0.587, -0.114]}})
        );
        assert!(serde_json::from_value::<Effect>(value).unwrap() == effect);

        let identity = json!({"rr": 1, "rg": 0, "rb": 0, "gr": 0, "gg": 1, "gb": 0,
            "br": 0, "bg": 0, "bb": 1});
        for (params, form) in [
            (
                json!({"kind": "color-adjust", "adjustType": "channel-mixer",
                    "channelMatrix": identity}),
                "channelMatrix",
            ),
            (
                json!({"channelMatrix": {"bb": -2.5, "bg": 0.001, "br": 3,
                    "gb": -0.333, "gg": 0, "gr": 1e-9, "rb": 100, "rg": -100, "rr": 0.5},
                    "adjustType": "channel-mixer", "kind": "color-adjust"}),
                "channelMatrix",
            ),
            (
                json!({"kind": "color-adjust", "adjustType": "channel-mixer",
                    "channelGray": [1, 0, 0]}),
                "channelGray",
            ),
            (
                json!({"channelGray": [-0.5, 1.25, 0.25], "adjustType": "channel-mixer",
                    "kind": "color-adjust"}),
                "channelGray",
            ),
        ] {
            let web = json!({"id": ID, "type": "color-adjust", "enabled": false, "opacity": 1,
                "params": params});
            let effect: Effect = serde_json::from_value(web.clone()).unwrap();
            assert!(!effect.enabled && effect.id == ID);
            let saved = serde_json::to_value(&effect).unwrap();
            assert!(crate::checked::equivalent(&saved, &web), "{saved}");
            assert_eq!(saved["params"].as_object().unwrap().len(), 3);
            assert!(saved["params"].get(form).is_some(), "{saved}");
        }
    }

    #[test]
    fn channel_mixer_json_rejects_what_it_cannot_reproduce() {
        let by_matrix = json!({"id": ID, "type": "color-adjust", "enabled": true, "opacity": 1,
            "params": {"kind": "color-adjust", "adjustType": "channel-mixer",
                "channelMatrix": {"rr": 1, "rg": 0, "rb": 0, "gr": 0, "gg": 1, "gb": 0,
                    "br": 0, "bg": 0, "bb": 1}}});
        let by_gray = json!({"id": ID, "type": "color-adjust", "enabled": true, "opacity": 1,
            "params": {"kind": "color-adjust", "adjustType": "channel-mixer",
                "channelGray": [0.3, 0.59, 0.11]}});
        assert!(serde_json::from_value::<Effect>(by_matrix.clone()).is_ok());
        assert!(serde_json::from_value::<Effect>(by_gray.clone()).is_ok());

        for base in [&by_matrix, &by_gray] {
            for (field, value, expected) in [
                // Curves change the render, so even empty or null ones are refused.
                ("inputCurves", json!({}), CURVES),
                ("inputCurves", Value::Null, CURVES),
                ("outputCurves", json!({"red": [[0, 0], [255, 255]]}), CURVES),
                ("levels", json!(4), UNSUPPORTED),
                ("vibranceAmount", json!(0), UNSUPPORTED),
                ("adjustType", json!("vibrance"), MIXER_FIELDS),
                ("adjustType", json!("channelMixer"), MIXER_FIELDS),
                ("adjustType", Value::Null, "invalid type: null"),
                ("kind", json!("exposure"), MIXER_FIELDS),
                ("channelMixer", json!({}), "unknown field `channelMixer`"),
            ] {
                rejects(base, |v| v["params"][field] = value, expected);
            }
            let remove_type = |v: &mut Value| {
                v["params"].as_object_mut().unwrap().remove("adjustType");
            };
            rejects(base, remove_type, MIXER_FIELDS);
            rejects(
                base,
                |v| v["type"] = json!("exposure"),
                "type matching params.kind",
            );
            rejects(base, |v| v["opacity"] = json!(0.5), "opacity 1");
        }

        // channelGray silently wins over channelMatrix on the web, so both are refused.
        let gray_too = |v: &mut Value| v["params"]["channelGray"] = json!([1, 0, 0]);
        rejects(&by_matrix, gray_too, MIXER_SOURCE);
        let matrix_too = |v: &mut Value| {
            v["params"]["channelMatrix"] = by_matrix["params"]["channelMatrix"].clone()
        };
        rejects(&by_gray, matrix_too, MIXER_SOURCE);
        for form in ["channelMatrix", "channelGray"] {
            let base = if form == "channelGray" {
                &by_gray
            } else {
                &by_matrix
            };
            let remove = |v: &mut Value| {
                v["params"].as_object_mut().unwrap().remove(form);
            };
            rejects(base, remove, MIXER_SOURCE);
        }

        for (field, weight, expected) in [
            ("rr", Value::Null, "invalid type: null"),
            ("gb", json!("0"), "invalid type: string"),
            ("bg", json!(true), "invalid type: boolean"),
            ("ba", json!(0), "unknown field `ba`"),
            ("RR", json!(1), "unknown field `RR`"),
        ] {
            rejects(
                &by_matrix,
                |v| v["params"]["channelMatrix"][field] = weight,
                expected,
            );
        }
        let remove_bb = |v: &mut Value| {
            v["params"]["channelMatrix"]
                .as_object_mut()
                .unwrap()
                .remove("bb");
        };
        rejects(&by_matrix, remove_bb, "missing field `bb`");
        for (value, expected) in [
            (json!([1, 0, 0, 0, 1, 0, 0, 0, 1]), "invalid type: sequence"),
            (json!({}), "missing field `rr`"),
            (Value::Null, "invalid type: null"),
        ] {
            rejects(
                &by_matrix,
                |v| v["params"]["channelMatrix"] = value,
                expected,
            );
        }

        for (value, expected) in [
            (json!([1, 0]), "invalid length 2"),
            (json!([1, 0, 0, 0]), "invalid length 4"),
            (json!([]), "invalid length 0"),
            (json!([null, 0, 0]), "invalid type: null"),
            (json!(["1", 0, 0]), "invalid type: string"),
            (json!({"r": 1, "g": 0, "b": 0}), "invalid type: map"),
            (json!("1,0,0"), "invalid type: string"),
            (Value::Null, "invalid type: null"),
        ] {
            rejects(&by_gray, |v| v["params"]["channelGray"] = value, expected);
        }

        for (raw, field) in [
            (
                r#""channelMatrix":{"rr":1,"rg":0,"rb":0,"gr":0,"gg":1,"gb":0,"br":0,"bg":0,"bb":1,"rr":1}"#,
                "duplicate field `rr`",
            ),
            (
                r#""channelGray":[1,0,0],"channelGray":[1,0,0]"#,
                "duplicate field `channelGray`",
            ),
        ] {
            let text = format!(
                r#"{{"id":"{ID}","type":"color-adjust","enabled":true,"opacity":1,"params":{{"kind":"color-adjust","adjustType":"channel-mixer",{raw}}}}}"#
            );
            let error = serde_json::from_str::<Effect>(&text)
                .err()
                .expect("duplicate accepted");
            assert!(error.to_string().contains(field), "{error}");
        }
    }

    #[test]
    fn channel_mixer_weights_must_be_finite() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for i in 0..9 {
                let mut rows = [[0.; 3]; 3];
                rows[i / 3][i % 3] = bad;
                assert_eq!(Effect::new(matrix(rows)).err().as_deref(), Some(WEIGHTS));
            }
            for i in 0..3 {
                let mut weights = [0.; 3];
                weights[i] = bad;
                assert_eq!(Effect::new(gray(weights)).err().as_deref(), Some(WEIGHTS));
            }
        }
        // The web does not bound weights, so every finite value is kept as is.
        assert!(Effect::new(gray([f64::MAX, -f64::MAX, f64::MIN_POSITIVE])).is_ok());
        assert!(Effect::new(matrix([[-1e9, 0., 1e9]; 3])).is_ok());

        let mut effect = Effect::new(gray([1., 0., 0.])).unwrap();
        for bad in [
            gray([0., f64::NAN, 0.]),
            matrix([[1., 0., 0.], [0., 1., 0.], [0., 0., f64::INFINITY]]),
        ] {
            effect.adjustment = bad;
            assert!(serde_json::to_value(&effect).is_err());
            assert!(rmp_serde::to_vec(&effect).is_err());
            assert!(rmp_serde::to_vec_named(&effect).is_err());
        }
    }

    #[test]
    fn channel_mixer_compact_drafts_round_trip_positionally() {
        let effects: Vec<Effect> = [
            matrix([[0.5, -0.25, 0.75], [-1.5, 2., 0.], [0.125, -0., 1.]]),
            gray([-0.5, 1.25, 0.25]),
        ]
        .into_iter()
        .map(|a| Effect::new(a).unwrap())
        .collect();
        let compact = rmp_serde::to_vec(&effects).unwrap();
        assert!(rmp_serde::from_slice::<Vec<Effect>>(&compact).unwrap() == effects);
        let named = rmp_serde::to_vec_named(&effects).unwrap();
        assert!(rmp_serde::from_slice::<Vec<Effect>>(&named).unwrap() == effects);

        let mixed = rmp_serde::to_vec(&effects[0]).unwrap();
        let positional = (
            "color-adjust",
            "channel-mixer",
            [0.5, -0.25, 0.75, -1.5, 2., 0., 0.125, -0., 1.],
        );
        assert!(mixed.ends_with(&rmp_serde::to_vec(&positional).unwrap()));
        let grayed = rmp_serde::to_vec(&effects[1]).unwrap();
        let positional = ("color-adjust", "channel-mixer", [-0.5, 1.25, 0.25]);
        assert!(grayed.ends_with(&rmp_serde::to_vec(&positional).unwrap()));

        let id = effects[0].id.as_str();
        fn wrap<P: serde::Serialize>(id: &str, kind: &str, params: P) -> Vec<u8> {
            rmp_serde::to_vec(&(id, kind, true, 1, params)).unwrap()
        }
        let decode = |bytes: Vec<u8>| rmp_serde::from_slice::<Effect>(&bytes);
        let (ca, cm) = ("color-adjust", "channel-mixer");
        let effect = decode(wrap(id, ca, (ca, cm, [1, 0, 0]))).unwrap();
        assert!(effect.adjustment == gray([1., 0., 0.]));
        let effect = decode(wrap(id, ca, (ca, cm, [0, 0, 1, 0, 1, 0, 1, 0, 0]))).unwrap();
        assert!(effect.adjustment == matrix([[0., 0., 1.], [0., 1., 0.], [1., 0., 0.]]));

        let named_matrix: std::collections::BTreeMap<&str, f64> =
            MATRIX_FIELDS.iter().map(|&f| (f, 0.)).collect();
        for bad in [
            wrap(id, ca, (ca, cm)),
            wrap(id, ca, (ca, cm, [1., 0.])),
            wrap(id, ca, (ca, cm, [1., 0., 0., 0.])),
            wrap(id, ca, (ca, cm, [0.; 8])),
            wrap(id, ca, (ca, cm, [0.; 10])),
            wrap(id, ca, (ca, cm, [0.; 0])),
            wrap(id, ca, (ca, cm, [f64::NAN, 0., 0.])),
            wrap(id, ca, (ca, cm, [0., 0., f64::NEG_INFINITY])),
            wrap(
                id,
                ca,
                (ca, cm, [1., 0., 0., 0., 1., 0., 0., 0., f64::INFINITY]),
            ),
            wrap(id, ca, (ca, cm, ["1", "0", "0"])),
            wrap(id, ca, (ca, cm, 1.)),
            wrap(id, ca, (ca, cm, &named_matrix)),
            wrap(id, ca, (ca, cm, [1., 0., 0.], 4)),
            wrap(id, ca, (ca, cm, [1., 0., 0.], [1., 0., 0.])),
            wrap(id, ca, (ca, "channelMixer", [1., 0., 0.])),
            wrap(id, "exposure", (ca, cm, [1., 0., 0.])),
            rmp_serde::to_vec(&(id, ca, true, 0.5, (ca, cm, [1., 0., 0.]))).unwrap(),
        ] {
            assert!(decode(bad.clone()).is_err(), "{bad:02x?}");
        }
    }

    #[test]
    fn channel_mixer_math_matches_color_adjust_ts() {
        let swap = matrix([[0., 0., 1.], [0., 1., 0.], [1., 0., 0.]]);
        assert_eq!(apply(swap, 0x123456), 0x563412);
        // 100, 200, 50 mixes to 150, 300 clamped to 255, and 25 + 50 + 25.
        let mix = matrix([[0.5, 0.5, 0.], [-1., 2., 0.], [0.25, 0.25, 0.5]]);
        assert_eq!(apply(mix, 0x64c832), 0x96ff64);
        // 18, 52, 86 mixes to 35, 86 and 60.5, which rounds up as Math.round does.
        assert_eq!(apply(mix, 0x123456), 0x23563d);
        assert_eq!(apply(gray([0.5, 0., 0.]), 0x010000), 0x010101);
        assert_eq!(apply(gray([0.5, 0., 0.]), 0x030000), 0x020202);
        assert_eq!(apply(gray([0.5, 0.25, -0.25]), 0x64c832), 0x585858);
        // Negative sums clamp to black.
        assert_eq!(apply(gray([-1., 0., 0.]), 0xff00ff), 0x000000);
        assert_eq!(apply(gray([0., 0., -0.5]), 0x80ff40), 0);
        // Overflowing weights give inf - inf = NaN, which the web stores as 0.
        let huge = matrix([
            [f64::MAX, -f64::MAX, 0.],
            [f64::MAX, 0., 0.],
            [-f64::MAX, 0., 0.],
        ]);
        assert_eq!(apply(huge, 0xffffff), 0x00ff00);
        assert_eq!(apply(huge, 0x000000), 0x000000);

        let identity = matrix([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
        let luma = [0.2126, 0.7152, 0.0722];
        for r in (0..=255u32).step_by(15) {
            for g in (0..=255u32).step_by(15) {
                for b in (0..=255u32).step_by(15) {
                    let rgb = r << 16 | g << 8 | b;
                    assert_eq!(apply(identity, rgb), rgb);
                    assert_eq!(apply(swap, rgb), b << 16 | g << 8 | r);
                    // channelGray is the matrix with every row set to the same weights.
                    assert_eq!(apply(gray(luma), rgb), apply(matrix([luma; 3]), rgb));
                    assert_eq!(apply(gray(luma), rgb), apply(Adjustment::Desaturate, rgb));
                    let mixed = apply(gray([0.3, -0.7, 1.9]), rgb).to_be_bytes();
                    assert!(mixed[1] == mixed[2] && mixed[2] == mixed[3], "{rgb:06x}");
                }
            }
        }
        let mut effect = Effect::new(swap).unwrap();
        effect.enabled = false;
        assert_eq!(effect.apply(0x123456), 0x123456);
    }

    #[test]
    fn a_weight_sign_edit_survives_save_and_undo() {
        let mut d = crate::Drawing::new(1, 1).unwrap();
        let i = d
            .add_raster("Photo".into(), vec![100, 200, 50, 255])
            .unwrap();
        d.add_adjustment(i, gray([1., 0., 0.])).unwrap();
        d.set_channel_mixer(i, 0, gray([1., -0., 0.])).unwrap();
        let negative = |drawing: &crate::Drawing| {
            let Some(Adjustment::ChannelGray { weights }) = drawing.adjustment(i, 0) else {
                panic!("expected gray mixer")
            };
            weights[1].is_sign_negative()
        };
        assert!(negative(
            &crate::Drawing::decode(&d.encode().unwrap()).unwrap()
        ));
        assert!(d.undo());
        assert!(!negative(&d));
        assert!(d.redo());
        assert!(negative(&d));
    }

    #[test]
    fn channel_mixer_edits_undo_redo_reopen_and_survive_rejections() {
        let mut d = crate::Drawing::new(2, 1).unwrap();
        let i = d
            .add_raster("Photo".into(), vec![100, 200, 50, 255, 18, 52, 86, 200])
            .unwrap();
        let other = d
            .add_raster("Other".into(), vec![1, 2, 3, 255, 4, 5, 6, 128])
            .unwrap();
        let before = d.layer_pixels(i);
        let untouched = d.layer_pixels(other);

        let swap = matrix([[0., 0., 1.], [0., 1., 0.], [1., 0., 0.]]);
        let mix = matrix([[0.5, 0.5, 0.], [-1., 2., 0.], [0.25, 0.25, 0.5]]);
        let grey = gray([0.5, 0.25, -0.25]);
        d.add_adjustment(i, swap).unwrap();
        let swapped = d.layer_pixels(i);
        assert_eq!(swapped, [50, 200, 100, 255, 86, 52, 18, 200]);
        let id = d.strokes[i].effects[0].id.clone();

        d.set_channel_mixer(i, 0, mix).unwrap();
        let mixed = d.layer_pixels(i);
        assert_eq!(mixed, [150, 255, 100, 255, 35, 86, 61, 200]);
        assert_eq!(d.adjustment(i, 0), Some(mix));
        // Switching to gray form edits the same effect rather than stacking another.
        d.set_channel_mixer(i, 0, grey).unwrap();
        let greyed = d.layer_pixels(i);
        // 87.5 and 0.5 round up, as Math.round does.
        assert_eq!(greyed, [88, 88, 88, 255, 1, 1, 1, 200]);
        assert_eq!(d.adjustment_count(i), 1);
        assert_eq!(d.strokes[i].effects[0].id, id);
        assert!(d.strokes[i].effects[0].enabled);
        let stack = d.strokes[i].effects.clone();

        // Rejected edits change neither the layer nor history; an unchanged edit is a no-op.
        let rejections = [
            (i, 0, gray([f64::NAN, 0., 0.]), WEIGHTS),
            (
                i,
                0,
                matrix([[1., 0., f64::INFINITY], [0.; 3], [0.; 3]]),
                WEIGHTS,
            ),
            (i, 0, Adjustment::Invert, NOT_MIXER),
            (i, 0, exposure(1., 0., 1.), NOT_MIXER),
            (i, 1, grey, "Select an existing adjustment"),
            (other, 0, grey, "Select an existing adjustment"),
            (7, 0, grey, "Select an existing ink layer"),
        ];
        for (layer, slot, adjustment, message) in rejections {
            assert_eq!(
                d.set_channel_mixer(layer, slot, adjustment),
                Err(message.to_string()),
                "{adjustment:?}"
            );
            assert!(d.strokes[i].effects == stack);
            assert_eq!(d.layer_pixels(i), greyed);
            assert_eq!(d.adjustment_count(other), 0);
        }
        assert_eq!(
            d.add_adjustment(i, gray([0., f64::NEG_INFINITY, 0.])),
            Err(WEIGHTS.to_string())
        );
        d.set_channel_mixer(i, 0, grey).unwrap();
        assert!(d.strokes[i].effects == stack);
        assert_eq!(d.adjustment(i, 1), None);
        assert_eq!(d.adjustment(7, 0), None);

        let saved = crate::Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(saved.matches_project(&d));
        assert!(saved.strokes[i].effects == stack);
        assert_eq!(saved.layer_pixels(i), greyed);
        assert_eq!(saved.layer_pixels(other), untouched);

        // Each accepted edit is one history step, and redo restores the same effect.
        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), mixed);
        assert_eq!(d.adjustment(i, 0), Some(mix));
        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), swapped);
        assert_eq!(d.adjustment(i, 0), Some(swap));
        assert_eq!(d.strokes[i].effects[0].id, id);
        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), before);
        assert_eq!(d.adjustment_count(i), 0);
        for expected in [&swapped, &mixed, &greyed] {
            assert!(d.redo());
            assert_eq!(&d.layer_pixels(i), expected);
        }
        assert!(!d.redo());
        assert!(d.strokes[i].effects == stack);
        assert!(d.matches_project(&saved));
        assert_eq!(d.layer_pixels(other), untouched);

        // Other adjustments cannot be rewritten through the channel mixer edit.
        d.add_adjustment(other, Adjustment::Invert).unwrap();
        let inverted = d.layer_pixels(other);
        assert_eq!(
            d.set_channel_mixer(other, 0, grey),
            Err(NOT_MIXER.to_string())
        );
        assert_eq!(d.adjustment(other, 0), Some(Adjustment::Invert));
        assert_eq!(d.layer_pixels(other), inverted);
        assert!(d.undo());
        assert_eq!(d.layer_pixels(other), untouched);
        assert!(d.strokes[i].effects == stack);

        // Crash recovery replays the mixer history through compact drafts.
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        crate::Recovery::open(&dir).unwrap().checkpoint(&d).unwrap();
        let mut recovered = crate::Recovery::open(&dir)
            .unwrap()
            .restore()
            .unwrap()
            .unwrap();
        assert!(recovered.matches_project(&d));
        assert!(recovered.strokes[i].effects == stack);
        assert!(recovered.undo());
        assert_eq!(recovered.layer_pixels(i), mixed);
        assert!(recovered.undo());
        assert_eq!(recovered.layer_pixels(i), swapped);
        assert_eq!(recovered.strokes[i].effects[0].id, id);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn black_white_json_keeps_its_web_form() {
        let effect = Effect::new(black_white([40., 60., 40., 60., 20., 80.])).unwrap();
        let value = serde_json::to_value(&effect).unwrap();
        assert_eq!(
            value,
            json!({"id": effect.id, "type": "black-white", "enabled": true, "opacity": 1,
                "params": {"kind": "black-white", "reds": 40.0, "yellows": 60.0,
                    "greens": 40.0, "cyans": 60.0, "blues": 20.0, "magentas": 80.0}})
        );
        assert!(serde_json::from_value::<Effect>(value).unwrap() == effect);

        for params in [
            json!({"kind": "black-white", "reds": 0, "yellows": 0, "greens": 0, "cyans": 0,
                "blues": 0, "magentas": 0}),
            json!({"kind": "black-white", "reds": -200, "yellows": 300, "greens": -200,
                "cyans": 300, "blues": -200, "magentas": 300}),
            json!({"magentas": 12.5, "blues": -0.25, "cyans": 33.3, "greens": -7,
                "yellows": 250, "reds": -150, "kind": "black-white"}),
        ] {
            let web = json!({"id": ID, "type": "black-white", "enabled": false, "opacity": 1,
                "params": params});
            let effect: Effect = serde_json::from_value(web.clone()).unwrap();
            assert!(!effect.enabled && effect.id == ID);
            let saved = serde_json::to_value(&effect).unwrap();
            assert!(crate::checked::equivalent(&saved, &web), "{saved}");
            assert_eq!(saved["params"].as_object().unwrap().len(), 7);
        }
    }

    #[test]
    fn black_white_json_rejects_what_it_cannot_reproduce() {
        let valid = json!({"id": ID, "type": "black-white", "enabled": true, "opacity": 1,
            "params": {"kind": "black-white", "reds": 40, "yellows": 60, "greens": 40,
                "cyans": 60, "blues": 20, "magentas": 80}});
        assert!(serde_json::from_value::<Effect>(valid.clone()).is_ok());
        for (field, value, expected) in [
            // Tinting goes through HSL helpers this engine does not reproduce.
            ("tintColor", json!("#e0c090"), TINT),
            ("tintColor", json!(""), TINT),
            ("tintColor", Value::Null, TINT),
            ("reds", json!(300.5), BLACK_WHITE),
            ("yellows", json!(-200.01), BLACK_WHITE),
            ("magentas", json!(1000), BLACK_WHITE),
            ("greens", Value::Null, "invalid type: null"),
            ("cyans", json!("0"), "invalid type: string"),
            ("blues", json!(true), "invalid type: boolean"),
            ("adjustType", json!("black-white"), UNSUPPORTED),
            ("levels", json!(4), UNSUPPORTED),
            ("shadows", json!(0), UNSUPPORTED),
            ("density", json!(0), UNSUPPORTED),
            ("channelGray", json!([1, 0, 0]), MIXER_FIELDS),
            ("kind", json!("color-adjust"), UNSUPPORTED),
            ("kind", json!("blackWhite"), UNSUPPORTED),
            ("whites", json!(0), "unknown field `whites`"),
        ] {
            rejects(&valid, |v| v["params"][field] = value, expected);
        }
        for field in [
            "kind", "reds", "yellows", "greens", "cyans", "blues", "magentas",
        ] {
            let remove = |v: &mut Value| {
                v["params"].as_object_mut().unwrap().remove(field);
            };
            rejects(&valid, remove, UNSUPPORTED);
        }
        rejects(
            &valid,
            |v| v["type"] = json!("color-adjust"),
            "type matching params.kind",
        );
        rejects(&valid, |v| v["opacity"] = json!(0.5), "opacity 1");
        rejects(&valid, |v| v["id"] = json!("black-white-1"), "UUIDs");

        let duplicate = format!(
            r#"{{"id":"{ID}","type":"black-white","enabled":true,"opacity":1,"params":{{"kind":"black-white","reds":0,"yellows":0,"greens":0,"cyans":0,"blues":0,"magentas":0,"reds":0}}}}"#
        );
        let error = serde_json::from_str::<Effect>(&duplicate)
            .err()
            .expect("duplicate accepted");
        assert!(
            error.to_string().contains("duplicate field `reds`"),
            "{error}"
        );
    }

    #[test]
    fn black_white_sliders_must_be_in_the_web_range() {
        for i in 0..6 {
            for bad in [
                f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
                300.001,
                -200.001,
            ] {
                let adjustment = black_white_only(i, bad);
                assert_eq!(
                    Effect::new(adjustment).err().as_deref(),
                    Some(BLACK_WHITE),
                    "{adjustment:?}"
                );
            }
            for good in [-200., 300., -0., 12.5] {
                assert!(Effect::new(black_white_only(i, good)).is_ok());
            }
        }
        let mut effect = Effect::new(black_white([0.; 6])).unwrap();
        effect.adjustment = black_white_only(2, f64::NAN);
        assert!(serde_json::to_value(&effect).is_err());
        assert!(rmp_serde::to_vec(&effect).is_err());
        assert!(rmp_serde::to_vec_named(&effect).is_err());
    }

    #[test]
    fn black_white_compact_drafts_round_trip_positionally() {
        let effects: Vec<Effect> = [
            black_white([100., -100., 0., 12.5, -0.5, 300.]),
            black_white([-200.; 6]),
        ]
        .into_iter()
        .map(|a| Effect::new(a).unwrap())
        .collect();
        let compact = rmp_serde::to_vec(&effects).unwrap();
        assert!(rmp_serde::from_slice::<Vec<Effect>>(&compact).unwrap() == effects);
        let named = rmp_serde::to_vec_named(&effects).unwrap();
        assert!(rmp_serde::from_slice::<Vec<Effect>>(&named).unwrap() == effects);
        let bytes = rmp_serde::to_vec(&effects[0]).unwrap();
        let positional = ("black-white", 100., -100., 0., 12.5, -0.5, 300.);
        assert!(bytes.ends_with(&rmp_serde::to_vec(&positional).unwrap()));

        let id = effects[0].id.as_str();
        fn wrap<P: serde::Serialize>(id: &str, kind: &str, params: P) -> Vec<u8> {
            rmp_serde::to_vec(&(id, kind, true, 1, params)).unwrap()
        }
        let decode = |bytes: Vec<u8>| rmp_serde::from_slice::<Effect>(&bytes);
        let bw = "black-white";
        let effect = decode(wrap(id, bw, (bw, 10, -20, 0, 0, 0, 300))).unwrap();
        assert!(effect.adjustment == black_white([10., -20., 0., 0., 0., 300.]));
        for bad in [
            wrap(id, bw, (bw,)),
            wrap(id, bw, (bw, 0, 0, 0, 0, 0)),
            wrap(id, bw, (bw, 0, 0, 0, 0, 0, 0, 0)),
            wrap(id, bw, (bw, 0, 0, 0, 0, 0, 0, "#ff0000")),
            wrap(id, bw, (bw, 301, 0, 0, 0, 0, 0)),
            wrap(id, bw, (bw, 0, 0, 0, 0, 0, -201)),
            wrap(id, bw, (bw, 0, 0, "0", 0, 0, 0)),
            wrap(id, bw, (bw, 0., 0., 0., 0., 0., f64::NAN)),
            wrap(id, bw, ("color-adjust", bw, 0, 0, 0, 0, 0, 0)),
            wrap(id, "color-adjust", (bw, 0, 0, 0, 0, 0, 0)),
            rmp_serde::to_vec(&(id, bw, true, 0.5, (bw, 0, 0, 0, 0, 0, 0))).unwrap(),
        ] {
            assert!(decode(bad.clone()).is_err(), "{bad:02x?}");
        }
    }

    #[test]
    fn black_white_math_matches_color_adjust_ts() {
        let flat = black_white([0.; 6]);
        // Neutral sliders give BT.709 grey of the 0-1 channels.
        assert_eq!(apply(flat, 0xff0000), 0x363636);
        assert_eq!(apply(flat, 0xffff00), 0xededed);
        assert_eq!(apply(flat, 0x00ff00), 0xb6b6b6);
        assert_eq!(apply(flat, 0xff8000), 0x929292);
        assert_eq!(apply(flat, 0xff0080), 0x3f3f3f);
        // Red has chroma 1, so reds 100 adds half of full scale and the ends clamp.
        assert_eq!(apply(black_white_only(0, 100.), 0xff0000), 0xb6b6b6);
        assert_eq!(apply(black_white_only(0, -200.), 0xff0000), 0x000000);
        assert_eq!(apply(black_white_only(0, 300.), 0xff0000), 0xffffff);
        // Yellow's hue is exactly 1, which the web reads from the yellows slider alone.
        assert_eq!(apply(black_white_only(1, -100.), 0xffff00), 0x6d6d6d);
        assert_eq!(apply(black_white_only(0, -100.), 0xffff00), 0xededed);
        assert_eq!(apply(black_white_only(2, 50.), 0x00ff00), 0xf6f6f6);
        // Orange (hue 0.502) lerps about half way from reds to yellows.
        assert_eq!(apply(black_white_only(1, 100.), 0xff8000), 0xd2d2d2);
        // Max in blue: hue 3.498 lerps from cyans toward blues.
        assert_eq!(apply(black_white_only(4, -100.), 0x0080ff), 0x2e2e2e);
        // Hue 5.498 lerps from magentas back toward reds.
        assert_eq!(apply(black_white_only(5, 100.), 0xff0080), 0x7f7f7f);
        // A chroma of 1/255 is already above the web's 0.001 cutoff.
        assert_eq!(apply(black_white_only(0, 300.), 0x010000), 0x020202);
        assert_eq!(apply(flat, 0x010000), 0x000000);

        // At the six pure hues only the matching slider changes the result.
        let pure = [0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff];
        for (i, &rgb) in pure.iter().enumerate() {
            for j in 0..6 {
                let moved = apply(black_white_only(j, 100.), rgb);
                assert_eq!(moved == apply(flat, rgb), i != j, "{rgb:06x} slider {j}");
            }
        }
        // Greys have no chroma, so no slider setting changes them.
        let loud = black_white([300., -200., 300., -200., 300., -200.]);
        for c in 0..=255u32 {
            let grey = c * 0x010101;
            assert_eq!(apply(flat, grey), grey);
            assert_eq!(apply(loud, grey), grey);
        }
        let mut effect = Effect::new(loud).unwrap();
        effect.enabled = false;
        assert_eq!(effect.apply(0x123456), 0x123456);
    }

    #[test]
    fn black_white_edits_undo_redo_reopen_and_survive_rejections() {
        let mut d = crate::Drawing::new(2, 1).unwrap();
        let i = d
            .add_raster("Photo".into(), vec![255, 0, 0, 180, 255, 255, 0, 255])
            .unwrap();
        let other = d
            .add_raster("Other".into(), vec![1, 2, 3, 255, 4, 5, 6, 128])
            .unwrap();
        let before = d.layer_pixels(i);
        let untouched = d.layer_pixels(other);

        let mixer = black_white([100., -100., 0., 0., 0., 0.]);
        d.add_adjustment(i, mixer).unwrap();
        let mixed = d.layer_pixels(i);
        assert_eq!(mixed, [182, 182, 182, 180, 109, 109, 109, 255]);
        assert_eq!(d.adjustment(i, 0), Some(mixer));
        let stack = d.strokes[i].effects.clone();

        // Rejected edits leave both layers, the stack and history as they were.
        assert_eq!(
            d.add_adjustment(i, black_white_only(5, 300.5)),
            Err(BLACK_WHITE.to_string())
        );
        assert_eq!(
            d.set_channel_mixer(i, 0, gray([1., 0., 0.])),
            Err(NOT_MIXER.to_string())
        );
        assert!(d.strokes[i].effects == stack);
        assert_eq!(d.layer_pixels(i), mixed);
        assert_eq!(d.adjustment_count(other), 0);
        assert_eq!(d.layer_pixels(other), untouched);

        let saved = crate::Drawing::decode(&d.encode().unwrap()).unwrap();
        assert!(saved.matches_project(&d));
        assert!(saved.strokes[i].effects == stack);
        assert_eq!(saved.layer_pixels(i), mixed);
        assert_eq!(saved.layer_pixels(other), untouched);

        assert!(d.undo());
        assert_eq!(d.layer_pixels(i), before);
        assert_eq!(d.adjustment_count(i), 0);
        assert!(d.redo());
        assert!(!d.redo());
        assert_eq!(d.layer_pixels(i), mixed);
        assert!(d.strokes[i].effects == stack);
        assert!(d.matches_project(&saved));
    }
}
