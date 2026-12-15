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

    fn size(self, pressure: f32, tilt: [f32; 2], diameter: f32) -> f64 {
        let exponent = match self.calibration {
            Calibration::Light => 0.6,
            Calibration::Linear => 1.,
            Calibration::Heavy => 1.7,
        };
        let angle = (f64::from(tilt[0]).hypot(f64::from(tilt[1])) / 90.).min(1.);
        let p = (f64::from(pressure.clamp(0., 1.)).powf(exponent)
            * (1. + angle * f64::from(self.tilt_boost) / 100.))
            .min(1.);
        (f64::from(diameter) * ((30. + 70. * p) / 100.)).max(1.)
    }
}

pub(super) struct Stamps {
    dynamics: Dynamics,
    // A position either side of a half-pixel moves the entire textured dab.
    // Keep the browser's precision through smoothing and spacing until placement.
    filtered: Option<[f64; 2]>,
    previous: Option<[f64; 2]>,
    diameter: f64,
    spacing: f64,
    tip: Option<Point>,
    remainder: f64,
    seed: i32,
    grain: Vec<f64>,
}

impl Stamps {
    pub(super) fn new(dynamics: Dynamics) -> Self {
        Self {
            dynamics,
            filtered: None,
            previous: None,
            diameter: 0.,
            spacing: dynamics
                .spacing
                .to_string()
                .parse()
                .expect("validated decimal spacing"),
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
        self.diameter = self.dynamics.size(pressure, tilt, diameter);
        p.width = self.diameter as f32;
        let (mut x, mut y) = (f64::from(p.x), f64::from(p.y));
        if self.dynamics.smoothing > 0. {
            self.tip = Some(p);
            if let Some([px, py]) = self.filtered {
                let k = f64::from(self.dynamics.smoothing) / 100.;
                x += (px - x) * k;
                y += (py - y) * k;
            }
            p.x = x as f32;
            p.y = y as f32;
        }
        self.filtered = Some([x, y]);
        p
    }

    fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        f64::from((self.seed as u32) % 10000) / 10000.
    }

    fn pattern(&mut self, size: f32) -> &[f64] {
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
                    .push(1. - depth + depth * f64::from(shade as f32));
            }
        }
        &self.grain
    }

    pub(super) fn finish(&mut self) -> Option<Point> {
        if let Some(p) = self.tip {
            self.filtered = Some([f64::from(p.x), f64::from(p.y)]);
        }
        self.tip.take()
    }

    pub(super) fn walk(&mut self, mut stamp: impl FnMut(f32, f32, f32, &[f64])) -> bool {
        let [x, y] = self.filtered.expect("a stamp follows a pen sample");
        let size = self.diameter as f32;
        let half = f64::from(size.ceil()) / 2.;
        let textured = self.dynamics.texture.is_some() && self.dynamics.texture_depth > 0.;
        let place = |v: f64| {
            if textured {
                ((v - half + 0.5).floor() + half) as f32
            } else {
                v as f32
            }
        };
        let Some([a, b]) = self.previous else {
            self.previous = Some([x, y]);
            stamp(place(x), place(y), size, self.pattern(size));
            return true;
        };
        let (dx, dy) = (x - a, y - b);
        let length = (dx * dx + dy * dy).sqrt();
        if length < 0.5 {
            return false;
        }
        let spacing = (self.diameter * self.spacing).max(1.);
        let mut distance = (spacing - self.remainder).max(0.);
        while distance <= length {
            stamp(
                place(a + dx / length * distance),
                place(b + dy / length * distance),
                size,
                self.pattern(size),
            );
            distance += spacing;
        }
        self.previous = Some([x, y]);
        self.remainder = length - (distance - spacing);
        true
    }
}
