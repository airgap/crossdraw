//! The same document, input and preview pixels back each native host.
mod checked;
mod crow;

use uuid::Uuid;

#[derive(Clone, Copy)]
struct Point {
    x: f32,
    y: f32,
    width: f32,
}

impl Point {
    fn distance(self, other: Self) -> f64 {
        let dx = f64::from(self.x) - f64::from(other.x);
        let dy = f64::from(self.y) - f64::from(other.y);
        (dx * dx + dy * dy).sqrt()
    }
}

// Cumulative limits travel with the history cursor so undo immediately frees capacity.
#[derive(Clone, Copy, Default)]
struct Usage {
    points: usize,
    distance: f64,
}

impl Usage {
    fn allows(self, strokes: usize) -> bool {
        strokes <= 1024 && self.points <= 32768 && self.distance <= 500_000.
    }
}

struct Stroke {
    usage: Usage,
    id: String,
    path_id: String,
    points: Vec<Point>,
}

pub struct Drawing {
    id: String,
    board: String,
    created: String,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    strokes: Vec<Stroke>,
    cursor: usize,
    pending: Option<Stroke>,
}

impl Drawing {
    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        let count = u64::from(width) * u64::from(height);
        if count == 0 || count > 4096 * 4096 || width > 8192 || height > 8192 {
            return Err("Preview requires 1–8192 pixels per side and at most 16 Mi pixels".into());
        }
        Ok(Self {
            id: Uuid::new_v4().to_string(),
            board: Uuid::new_v4().to_string(),
            created: crow::now()?,
            width,
            height,
            pixels: vec![255; count as usize * 4],
            strokes: Vec::new(),
            cursor: 0,
            pending: None,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Opaque RGBA, top left origin, no row padding. Includes the active stroke.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn begin(&mut self, x: f32, y: f32, pressure: f32) {
        self.cancel();
        if !x.is_finite() || !y.is_finite() || !pressure.is_finite() {
            return;
        }
        self.pending = Some(Stroke {
            usage: self.strokes[..self.cursor]
                .last()
                .map_or(Usage::default(), |s| s.usage),
            id: Uuid::new_v4().to_string(),
            path_id: Uuid::new_v4().to_string(),
            points: Vec::new(),
        });
        self.push(x, y, pressure);
    }

    pub fn push(&mut self, x: f32, y: f32, pressure: f32) {
        let Some(stroke) = &mut self.pending else {
            return;
        };
        if !x.is_finite()
            || !y.is_finite()
            || !pressure.is_finite()
            || !stroke.usage.allows(self.cursor + 1)
        {
            return;
        }
        let point = Point {
            x: x.clamp(0., self.width as f32),
            y: y.clamp(0., self.height as f32),
            width: 0.15 + 0.85 * pressure.clamp(0., 1.),
        };
        let last = stroke.points.last().copied().unwrap_or(point);
        if !stroke.points.is_empty() && last.x == point.x && last.y == point.y {
            return;
        }
        stroke.usage.distance += point.distance(last);
        stroke.usage.points += 1;
        if stroke.usage.allows(self.cursor + 1) {
            paint(&mut self.pixels, self.width, last, point);
            stroke.points.push(point);
        }
    }

    /// Commit a whole gesture or reject it without discarding the redo branch.
    pub fn end(&mut self) -> bool {
        let Some(stroke) = self.pending.take() else {
            return false;
        };
        if !stroke.usage.allows(self.cursor + 1) {
            if !stroke.points.is_empty() {
                self.replay()
            }
            return false;
        }
        self.strokes.truncate(self.cursor);
        self.strokes.push(stroke);
        self.cursor += 1;
        true
    }

    pub fn cancel(&mut self) {
        if self.pending.take().is_some() {
            self.replay()
        }
    }

    pub fn can_undo(&self) -> bool {
        self.pending.is_none() && self.cursor > 0
    }
    pub fn can_redo(&self) -> bool {
        self.pending.is_none() && self.cursor < self.strokes.len()
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        self.cursor -= 1;
        self.replay();
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        self.cursor += 1;
        self.replay();
        true
    }

    fn replay(&mut self) {
        self.pixels.fill(255);
        for stroke in &self.strokes[..self.cursor] {
            let mut previous = stroke.points[0];
            for &point in &stroke.points {
                paint(&mut self.pixels, self.width, previous, point);
                previous = point;
            }
        }
    }
}

const DIAMETER: f32 = 12.;
const INK: [u8; 3] = [27, 39, 61];

// Bound work to the stroke even for a diagonal across the whole page.
fn paint(pixels: &mut [u8], width: u32, a: Point, b: Point) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let steps = a.distance(b).ceil() as usize;
    let height = pixels.len() / (width as usize * 4);
    for i in 1..=steps.max(1) {
        let t = i as f32 / steps.max(1) as f32;
        let x = a.x + dx * t;
        let y = a.y + dy * t;
        let radius = (a.width + (b.width - a.width) * t) * DIAMETER / 2.;
        for row in (y - radius - 0.5) as usize..height.min((y + radius + 1.5) as usize) {
            for col in
                (x - radius - 0.5) as usize..(width as usize).min((x + radius + 1.5) as usize)
            {
                let d = ((row as f32 + 0.5 - y).powi(2) + (col as f32 + 0.5 - x).powi(2)).sqrt();
                let coverage = (radius + 0.5 - d).clamp(0., 1.);
                let offset = 4 * (row * width as usize + col);
                for (channel, ink) in pixels[offset..offset + 3].iter_mut().zip(INK) {
                    *channel = (*channel).min(255 - ((255 - ink) as f32 * coverage).round() as u8);
                }
            }
        }
    }
}
