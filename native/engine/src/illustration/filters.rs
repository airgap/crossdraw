//! Adjustment layers operate on the accumulated artboard, including its
//! background. The browser CPU implementation quantizes the mask separately.
use super::{fields, keys, offset, UNSUPPORTED};
use serde_json::Value;
use tiny_skia::{ColorU8, Pixmap};

fn number(v: &Value, lo: f64, hi: f64) -> Result<f64, String> {
    v.as_f64()
        .filter(|n| (lo..=hi).contains(n))
        .ok_or_else(|| "Invalid adjustment value".into())
}

fn rounded(v: f64) -> u8 {
    v.round() as u8
}

enum Filter {
    Table([u8; 256]),
    Hue {
        hue: f64,
        saturation: f64,
        lightness: f64,
    },
    Balance {
        tones: [[f64; 3]; 3],
        preserve: bool,
    },
}

impl Filter {
    fn parse(p: &Value) -> Result<Self, String> {
        match p["kind"].as_str() {
            Some("levels") => {
                keys(p, &["kind", "blackPoint", "whitePoint", "gamma"])?;
                let black = number(&p["blackPoint"], 0., 255.)?;
                let white = number(&p["whitePoint"], 0., 255.)?;
                if white <= black {
                    return Err("White point must exceed black point".into());
                }
                let inv = 1. / number(&p["gamma"], 0.01, 10.)?;
                Ok(Self::Table(std::array::from_fn(|i| {
                    rounded(
                        ((i as f64 - black) / (white - black))
                            .clamp(0., 1.)
                            .powf(inv)
                            * 255.,
                    )
                })))
            }
            Some("curves") => {
                keys(p, &["kind", "points"])?;
                let points = p["points"]
                    .as_array()
                    .filter(|v| !v.is_empty() && v.len() <= 256)
                    .ok_or("Use 1 to 256 curve points")?;
                let mut sorted = Vec::with_capacity(points.len() + 2);
                for pair in points {
                    if pair.as_array().map(Vec::len) != Some(2) {
                        return Err("Expected curve coordinate pairs".into());
                    }
                    sorted.push((number(&pair[0], 0., 255.)?, number(&pair[1], 0., 255.)?));
                }
                sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
                if sorted.windows(2).any(|w| w[0].0 == w[1].0) {
                    return Err("Curve inputs must be distinct".into());
                }
                if sorted[0].0 > 0. {
                    sorted.insert(0, (0., 0.));
                }
                if sorted[sorted.len() - 1].0 < 255. {
                    sorted.push((255., 255.));
                }
                let mut i = 0;
                Ok(Self::Table(std::array::from_fn(|x| {
                    let x = x as f64;
                    while sorted[i + 1].0 < x {
                        i += 1;
                    }
                    let (a, b) = sorted[i];
                    let (c, d) = sorted[i + 1];
                    rounded(b + (x - a) / (c - a) * (d - b))
                })))
            }
            Some("hue-sat") => {
                keys(p, &["kind", "hue", "saturation", "lightness"])?;
                Ok(Self::Hue {
                    hue: number(&p["hue"], -360., 360.)? / 360.,
                    saturation: number(&p["saturation"], -100., 100.)? / 100.,
                    lightness: number(&p["lightness"], -100., 100.)? / 100.,
                })
            }
            Some("color-balance") => {
                keys(
                    p,
                    &[
                        "kind",
                        "shadows",
                        "midtones",
                        "highlights",
                        "preserveLuminosity",
                    ],
                )?;
                let tone = |v: &Value| -> Result<[f64; 3], String> {
                    let shift = |x: &Value| number(x, -255., 255.);
                    if v.is_number() {
                        let x = shift(v)?;
                        return Ok([x, -x * 0.5, -x * 0.5]);
                    }
                    if v.as_array().map(Vec::len) != Some(3) {
                        return Err("Expected RGB balance shifts".into());
                    }
                    Ok([shift(&v[0])?, shift(&v[1])?, shift(&v[2])?])
                };
                let preserve = match p.get("preserveLuminosity") {
                    None => false,
                    Some(Value::Bool(v)) => *v,
                    _ => return Err(UNSUPPORTED.into()),
                };
                Ok(Self::Balance {
                    tones: [
                        tone(&p["shadows"])?,
                        tone(&p["midtones"])?,
                        tone(&p["highlights"])?,
                    ],
                    preserve,
                })
            }
            _ => Err("This adjustment is unsupported".into()),
        }
    }

    fn apply(&self, rgb: [u8; 3]) -> [u8; 3] {
        match self {
            Self::Table(table) => rgb.map(|c| table[c as usize]),
            Self::Hue {
                hue,
                saturation,
                lightness,
            } => {
                let [r, g, b] = rgb.map(|c| f64::from(c) / 255.);
                let max = r.max(g).max(b);
                let min = r.min(g).min(b);
                let d = max - min;
                let l = (max + min) / 2.;
                let s = if d == 0. {
                    0.
                } else if l > 0.5 {
                    d / (2. - max - min)
                } else {
                    d / (max + min)
                };
                let h = if d == 0. {
                    0.
                } else if r == max {
                    ((g - b) / d + if g < b { 6. } else { 0. }) / 6.
                } else if g == max {
                    ((b - r) / d + 2.) / 6.
                } else {
                    ((r - g) / d + 4.) / 6.
                };
                let h = (h + hue + 1.) % 1.;
                let s = (s + saturation).clamp(0., 1.);
                let l = (l + lightness).clamp(0., 1.);
                if s == 0. {
                    return [rounded(l * 255.); 3];
                }
                let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
                let p = 2. * l - q;
                [h + 1. / 3., h, h - 1. / 3.].map(|mut t| {
                    if t < 0. {
                        t += 1.;
                    }
                    if t > 1. {
                        t -= 1.;
                    }
                    let v = if t < 1. / 6. {
                        p + (q - p) * 6. * t
                    } else if t < 0.5 {
                        q
                    } else if t < 2. / 3. {
                        p + (q - p) * (2. / 3. - t) * 6.
                    } else {
                        p
                    };
                    rounded(v * 255.)
                })
            }
            Self::Balance {
                tones: [dark, mid, light],
                preserve,
            } => {
                let lum = |[r, g, b]: [f64; 3]| r * 0.299 + g * 0.587 + b * 0.114;
                let rgb = rgb.map(f64::from);
                let l = lum(rgb) / 255.;
                let a = (1. - l * 3.).max(0.);
                let c = (l * 3. - 2.).max(0.);
                let b = 1. - a - c;
                let mut result =
                    std::array::from_fn(|i| rgb[i] + (dark[i] * a + mid[i] * b + light[i] * c));
                if *preserve {
                    let gray = l * 255.;
                    let mean = lum(result);
                    let low = mean - result[0].min(result[1]).min(result[2]);
                    let high = result[0].max(result[1]).max(result[2]) - mean;
                    let shrink =
                        |span: f64, limit: f64| if span > limit { limit / span } else { 1. };
                    let scale = shrink(low, gray).min(shrink(high, 255. - gray));
                    result = result.map(|v| gray + (v - mean) * scale);
                }
                // Color balance assigns straight to Uint8ClampedArray, unlike the rounded HSL path.
                result.map(|v| v.round_ties_even() as u8)
            }
        }
    }
}

enum Range {
    All,
    Luminance(f64, f64, f64),
    Hue(f64, f64, f64),
}
impl Range {
    fn parse(v: &Value) -> Result<Self, String> {
        if v.is_null() {
            return Ok(Self::All);
        }
        match v["type"].as_str() {
            Some("luminosity-range") => {
                keys(v, &["type", "min", "max", "feather"])?;
                let lo = number(&v["min"], 0., 255.)?;
                let hi = number(&v["max"], lo, 255.)?;
                Ok(Self::Luminance(lo, hi, number(&v["feather"], 0., 100.)?))
            }
            Some("hue-range") => {
                keys(v, &["type", "centerHue", "range", "feather"])?;
                Ok(Self::Hue(
                    number(&v["centerHue"], 0., 360.)? % 360.,
                    number(&v["range"], 0., 180.)?,
                    number(&v["feather"], 0., 60.)?,
                ))
            }
            _ => Err("Unsupported adjustment range".into()),
        }
    }

    fn weight(&self, rgb: [u8; 3]) -> u8 {
        let [r, g, b] = rgb.map(f64::from);
        let (distance, feather) = match *self {
            Self::All => return 255,
            Self::Luminance(lo, hi, f) => {
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                ((lo - lum).max(lum - hi), f)
            }
            Self::Hue(center, range, f) => {
                let [r, g, b] = [r, g, b].map(|v| v / 255.);
                let max = r.max(g).max(b);
                let d = max - r.min(g).min(b);
                if d < 0.01 {
                    return 0;
                }
                let mut h = if max == r {
                    (g - b) / d
                } else if max == g {
                    (b - r) / d + 2.
                } else {
                    (r - g) / d + 4.
                } * 60.;
                if h < 0. {
                    h += 360.;
                }
                let dist = (h - center).abs();
                (dist.min(360. - dist) - range, f)
            }
        };
        if distance <= 0. {
            255
        } else if distance >= feather {
            0
        } else {
            rounded(255. * (1. - distance / feather))
        }
    }
}

pub(super) fn apply(target: &mut Pixmap, layer: &Value) -> Result<(), String> {
    fields(layer, &["filterParams", "rangeMask"])?;
    if offset(layer)? != (0., 0.) || layer["opacity"].as_f64() != Some(1.) {
        return Err("Use a full-strength adjustment at the artboard origin".into());
    }
    let filter = Filter::parse(&layer["filterParams"])?;
    let range = Range::parse(&layer["rangeMask"])?;
    // Canvas ImageData applies adjustments in straight RGB and leaves alpha unchanged.
    for p in target.pixels_mut() {
        if p.alpha() == 0 {
            continue;
        }
        let src = p.demultiply();
        let old = [src.red(), src.green(), src.blue()];
        let t = f64::from(range.weight(old)) / 255.;
        if t > 0. {
            let new = filter.apply(old);
            let channel = |i: usize| rounded(f64::from(old[i]) * (1. - t) + f64::from(new[i]) * t);
            *p = ColorU8::from_rgba(channel(0), channel(1), channel(2), src.alpha()).premultiply();
        }
    }
    Ok(())
}
