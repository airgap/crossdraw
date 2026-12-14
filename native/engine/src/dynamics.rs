use super::Point;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Texture {
    Noise,
    Canvas,
    Burlap,
    Brick,
    Crosshatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Calibration {
    Light,
    Linear,
    Heavy,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Dynamics {
    pub spacing: f32,
    pub smoothing: f32,
    pub calibration: Calibration,
    pub tilt_boost: f32,
    pub texture: Option<Texture>,
    pub texture_scale: f32,
    pub texture_depth: f32,
}

impl Dynamics {
    pub fn parse(json: &str) -> Result<Self, String> {
        if json.len() > 1024 {
            return Err("Brush dynamics exceed 1024 bytes".into());
        }
        let settings: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(self) -> Result<(), String> {
        if !(0. < self.spacing
            && self.spacing <= 2.
            && (0.0..=90.).contains(&self.smoothing)
            && (10.0..=1000.).contains(&self.texture_scale))
            || [self.tilt_boost, self.texture_depth]
                .into_iter()
                .any(|v| !(0.0..=100.).contains(&v))
        {
            return Err("Brush spacing, smoothing, tilt or texture out of range".into());
        }
        Ok(())
    }

    fn size(self, pressure: f32, tilt: [f32; 2], diameter: f32) -> f32 {
        let exponent = match self.calibration {
            Calibration::Light => 0.6,
            Calibration::Linear => 1.,
            Calibration::Heavy => 1.7,
        };
        let angle = (tilt[0].hypot(tilt[1]) / 90.).min(1.);
        let p =
            (pressure.clamp(0., 1.).powf(exponent) * (1. + angle * self.tilt_boost / 100.)).min(1.);
        (diameter * (0.3 + 0.7 * p)).max(1.)
    }
}

pub(super) struct Stamps {
    dynamics: Dynamics,
    filtered: Option<Point>,
    pub(super) tip: Option<Point>,
    remainder: f64,
    seed: i32,
    grain: Vec<f32>,
}

impl Stamps {
    pub(super) fn new(dynamics: Dynamics) -> Self {
        Self {
            dynamics,
            filtered: None,
            tip: None,
            remainder: 0.,
            seed: 42,
            grain: Vec::new(),
        }
    }

    pub(super) fn sample(
        &mut self,
        mut p: Point,
        pressure: f32,
        tilt: [f32; 2],
        diameter: f32,
    ) -> Point {
        p.width = self.dynamics.size(pressure, tilt, diameter);
        if self.dynamics.smoothing > 0. {
            self.tip = Some(p);
            if let Some(previous) = self.filtered {
                let k = self.dynamics.smoothing / 100.;
                p.x += (previous.x - p.x) * k;
                p.y += (previous.y - p.y) * k;
            }
            self.filtered = Some(p);
        }
        p
    }

    fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        f64::from((self.seed as u32) % 10000) / 10000.
    }

    fn pattern(&mut self, size: f32) -> &[f32] {
        if self.dynamics.texture_depth == 0. {
            return &[];
        }
        let Some(kind) = self.dynamics.texture else {
            return &[];
        };
        let n = size.ceil() as usize;
        let scale = f64::from(self.dynamics.texture_scale) / 100.;
        let depth = f64::from(self.dynamics.texture_depth) / 100.;
        let grid = |units: f64, min: usize| ((units * scale).round() as usize).max(min);
        // The web scatter pass consumes count, X, Y, size, angle and roundness draws even with zero jitter.
        for _ in 0..6 {
            self.random();
        }
        self.grain.clear();
        for y in 0..n {
            for x in 0..n {
                let noise = self.random();
                let shade = match kind {
                    Texture::Noise => noise,
                    Texture::Canvas => {
                        let g = grid(4., 1);
                        if (x / g) % 2 == (y / g) % 2 {
                            0.8 + noise * 0.2
                        } else {
                            0.3 + noise * 0.2
                        }
                    }
                    Texture::Burlap => {
                        let g = grid(6., 1);
                        let thread = |a: usize| {
                            ((a % g) as f64 / g as f64 * std::f64::consts::PI)
                                .sin()
                                .abs()
                        };
                        thread(x) * thread(y) * 0.7 + noise * 0.3
                    }
                    Texture::Brick => {
                        let (w, h, m) = (grid(12., 2), grid(6., 2), grid(1., 1));
                        if y % h < m || (x + (y / h % 2) * (w / 2)) % w < m {
                            0.2 + noise * 0.1
                        } else {
                            0.7 + noise * 0.3
                        }
                    }
                    Texture::Crosshatch => {
                        let g = grid(8., 2);
                        if (x + y).is_multiple_of(g) || x % g == y % g {
                            0.15 + noise * 0.1
                        } else {
                            0.85 + noise * 0.15
                        }
                    }
                };
                self.grain
                    .push((1. - depth + depth * f64::from(shade as f32)) as f32);
            }
        }
        &self.grain
    }

    pub(super) fn walk(
        &mut self,
        last: Option<Point>,
        p: Point,
        mut stamp: impl FnMut(f32, f32, f32, &[f32]),
    ) -> bool {
        let Some(a) = last else {
            stamp(p.x, p.y, p.width, self.pattern(p.width));
            return true;
        };
        let length = p.distance(a);
        if length < 0.5 {
            return false;
        }
        // Widen after the product so a decimal step like 20 × 0.2 lands at 4.
        let spacing = f64::from(p.width * self.dynamics.spacing).max(1.);
        let mut distance = (spacing - self.remainder).max(0.);
        while distance <= length {
            let t = (distance / length) as f32;
            stamp(
                a.x + (p.x - a.x) * t,
                a.y + (p.y - a.y) * t,
                p.width,
                self.pattern(p.width),
            );
            distance += spacing;
        }
        self.remainder = length - (distance - spacing);
        true
    }
}
