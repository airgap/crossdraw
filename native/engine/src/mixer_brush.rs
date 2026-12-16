use super::{Brush, Point};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixerBrush {
    pub wet: f64,
    pub load: f64,
    pub mix: f64,
    pub flow: f64,
    pub hardness: f64,
    pub spacing: f64,
}

impl Default for MixerBrush {
    fn default() -> Self {
        Self {
            wet: 50.,
            load: 50.,
            mix: 50.,
            flow: 50.,
            hardness: 0.5,
            spacing: 0.25,
        }
    }
}

impl MixerBrush {
    pub fn parse(json: &str) -> Result<Self, String> {
        if json.len() > 1024 {
            return Err("Mixer brush settings exceed 1024 bytes".into());
        }
        let settings: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(self) -> Result<(), String> {
        if !((0.0..=1.).contains(&self.hardness) && 0. < self.spacing && self.spacing <= 2.)
            || [self.wet, self.load, self.mix, self.flow]
                .into_iter()
                .any(|p| !(0.0..=100.).contains(&p))
        {
            return Err("Invalid mixer brush percentage, hardness or spacing".into());
        }
        Ok(())
    }
}

struct Bristle {
    x: i32,
    y: i32,
    falloff: f64,
    // Match the web mixer, which stores carried pigment in a Float32Array
    // between dabs but mixes and rounds each output channel at full precision.
    rgba: [f32; 4],
}

#[derive(Clone, Copy)]
pub(super) enum Pigment {
    Mixer(MixerBrush),
    Smudge {
        hardness: f64,
        strength: f64,
        spacing: f64,
    },
}

pub(super) struct Reservoir {
    tip: Vec<Bristle>,
    half: f64,
    color: [u8; 3],
    pigment: Pigment,
    step: f64,
    remainder: f64,
}

impl Reservoir {
    pub(super) fn new(brush: Brush, pigment: Pigment) -> Self {
        let (hardness, spacing, load) = match pigment {
            Pigment::Mixer(s) => (s.hardness, s.spacing, s.load),
            Pigment::Smudge {
                hardness, spacing, ..
            } => (hardness, spacing, 0.),
        };
        let size = f64::from(brush.diameter);
        let dim = size.ceil() as i32;
        let half = f64::from(dim) / 2.;
        let [_, r, g, b] = brush.rgb.to_be_bytes();
        let mut tip = Vec::with_capacity((dim * dim) as usize);
        for y in 0..dim {
            for x in 0..dim {
                let dx = f64::from(x) + 0.5 - half;
                let dy = f64::from(y) + 0.5 - half;
                let distance = (dx * dx + dy * dy).sqrt() / (size / 2.);
                if distance > 1. {
                    continue;
                }
                let falloff = if distance <= hardness {
                    1.
                } else {
                    let fade = 1. - (distance - hardness) / (1. - hardness);
                    fade * fade * fade
                };
                tip.push(Bristle {
                    x,
                    y,
                    falloff,
                    rgba: match pigment {
                        Pigment::Smudge { .. } => [0.; 4],
                        Pigment::Mixer(_) => [
                            r as f32,
                            g as f32,
                            b as f32,
                            (255. * (load / 100.) * falloff) as f32,
                        ],
                    },
                });
            }
        }
        Self {
            tip,
            half,
            color: [r, g, b],
            pigment,
            step: (size * spacing).max(1.),
            remainder: 0.,
        }
    }

    fn dab(
        &mut self,
        pixels: &mut [u8],
        width: u32,
        x: f64,
        y: f64,
        alpha_lock: bool,
        first: bool,
    ) {
        let left = (x - self.half + 0.5).floor() as i32;
        let top = (y - self.half + 0.5).floor() as i32;
        let height = pixels.len() / (4 * width as usize);
        for p in &mut self.tip {
            let col = (left + p.x) as usize;
            let row = (top + p.y) as usize;
            if col >= width as usize || row >= height {
                continue;
            }
            let offset = (row * width as usize + col) * 4;
            let pixel = &mut pixels[offset..offset + 4];
            if alpha_lock && pixel[3] == 0 {
                continue;
            }
            let s = match self.pigment {
                Pigment::Mixer(s) => s,
                Pigment::Smudge { strength, .. } => {
                    // Web smudge loads the first mark without painting it. Locked
                    // alpha still contributes to the moving pickup buffer.
                    for (c, channel) in pixel.iter_mut().enumerate() {
                        let canvas = f64::from(*channel);
                        if first {
                            p.rgba[c] = (canvas * p.falloff) as f32;
                        } else {
                            let carried = f64::from(p.rgba[c]);
                            if c < 3 || !alpha_lock {
                                *channel = (canvas + (carried - canvas) * (strength * p.falloff))
                                    .round() as u8;
                            }
                            p.rgba[c] = (carried + (canvas - carried) * 0.5) as f32;
                        }
                    }
                    continue;
                }
            };
            let strength = (s.flow / 100.) * p.falloff;
            for (c, channel) in pixel.iter_mut().enumerate() {
                let canvas = f64::from(*channel);
                let carried = f64::from(p.rgba[c]);
                let mut mixed = carried + (canvas - carried) * (s.wet / 100.);
                if c < 3 {
                    mixed += (f64::from(self.color[c]) - mixed) * (s.mix / 100.);
                    p.rgba[c] = mixed as f32;
                } else {
                    p.rgba[3] = (mixed * (1. - (1. - s.load / 100.) * p.falloff)) as f32;
                    if alpha_lock {
                        continue;
                    }
                }
                *channel = (canvas + (mixed - canvas) * strength).round() as u8;
            }
        }
    }

    pub(super) fn drag(
        &mut self,
        pixels: &mut [u8],
        width: u32,
        last: Option<Point>,
        point: Point,
        alpha_lock: bool,
    ) -> bool {
        let Some(prev) = last else {
            self.dab(
                pixels,
                width,
                point.x.into(),
                point.y.into(),
                alpha_lock,
                true,
            );
            return true;
        };
        let (x, y) = (f64::from(prev.x), f64::from(prev.y));
        let (dx, dy) = (f64::from(point.x) - x, f64::from(point.y) - y);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.5 {
            return false;
        }
        let mut d = self.step - self.remainder;
        while d <= len {
            self.dab(
                pixels,
                width,
                x + dx / len * d,
                y + dy / len * d,
                alpha_lock,
                false,
            );
            d += self.step;
        }
        self.remainder = len - (d - self.step);
        true
    }
}
