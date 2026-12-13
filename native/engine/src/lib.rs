//! The same document, input and preview pixels back each native host.
mod checked;
mod crow;

use std::collections::VecDeque;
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

struct Stroke {
    id: String,
    path_id: String,
    name: String,
    points: Vec<Point>,
    length: f64,
}

// Each stack holds the inverse operation. Only one copy of a path is ever owned.
enum Edit {
    Remove(Vec<usize>),
    Restore(Vec<(usize, Stroke)>),
}

impl Edit {
    fn apply(self, strokes: &mut Vec<Stroke>) -> Self {
        match self {
            Self::Remove(indices) => Self::Restore(
                indices
                    .into_iter()
                    .rev()
                    .map(|i| (i, strokes.remove(i)))
                    .collect(),
            ),
            Self::Restore(paths) => Self::Remove(
                paths
                    .into_iter()
                    .rev()
                    .map(|(i, stroke)| {
                        strokes.insert(i, stroke);
                        i
                    })
                    .collect(),
            ),
        }
    }

    fn points(&self) -> usize {
        match self {
            Self::Remove(_) => 0,
            Self::Restore(paths) => paths.iter().map(|(_, s)| s.points.len()).sum(),
        }
    }
}

enum Gesture {
    Ink {
        stroke: Stroke,
        remaining: usize,
        travel: f64,
    },
    Erase {
        last: Point,
        hits: Vec<bool>,
    },
    Rejected,
}

const MAX_POINTS: usize = 32768;
const MAX_STROKES: usize = 1024;
const MAX_TRAVEL: f64 = 500_000.;

pub struct Drawing {
    id: String,
    board: String,
    created: String,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    strokes: Vec<Stroke>,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    revision: u64,
    pending: Option<Gesture>,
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
            undo: VecDeque::new(),
            redo: Vec::new(),
            revision: 0,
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
        let remaining = MAX_POINTS - self.strokes.iter().map(|s| s.points.len()).sum::<usize>();
        let travel = self.strokes.iter().map(|s| s.length).sum();
        let mut ordinal = self.strokes.len() + 1;
        let mut name = format!("Ink {ordinal}");
        while self.strokes.iter().any(|s| s.name == name) {
            ordinal += 1;
            name = format!("Ink {ordinal}");
        }
        let stroke = Stroke {
            id: Uuid::new_v4().to_string(),
            path_id: Uuid::new_v4().to_string(),
            name,
            points: Vec::new(),
            length: 0.,
        };
        self.pending = Some(Gesture::Ink {
            stroke,
            remaining,
            travel,
        });
        self.push(x, y, pressure);
    }

    pub fn begin_erase(&mut self, x: f32, y: f32) {
        self.cancel();
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.pending = Some(Gesture::Erase {
            last: Point {
                x: x.clamp(0., self.width as f32),
                y: y.clamp(0., self.height as f32),
                width: 1.,
            },
            hits: vec![false; self.strokes.len()],
        });
        self.push(x, y, 1.);
    }

    pub fn push(&mut self, x: f32, y: f32, pressure: f32) {
        if !x.is_finite() || !y.is_finite() || !pressure.is_finite() {
            return;
        }
        let point = Point {
            x: x.clamp(0., self.width as f32),
            y: y.clamp(0., self.height as f32),
            width: 0.15 + 0.85 * pressure.clamp(0., 1.),
        };
        match self.pending.as_mut() {
            Some(Gesture::Ink {
                stroke,
                remaining,
                travel,
            }) => {
                let last = stroke.points.last().copied().unwrap_or(point);
                if !stroke.points.is_empty() && last.x == point.x && last.y == point.y {
                    return;
                }
                stroke.length += point.distance(last);
                if self.strokes.len() >= MAX_STROKES
                    || stroke.points.len() >= *remaining
                    || *travel + stroke.length > MAX_TRAVEL
                {
                    self.pending = Some(Gesture::Rejected);
                    self.replay();
                    return;
                }
                paint(&mut self.pixels, self.width, last, point);
                stroke.points.push(point);
            }
            Some(Gesture::Erase { last, hits }) => {
                let mut left = self.width as usize;
                let mut top = self.height as usize;
                let mut right = 0;
                let mut bottom = 0;
                for (hit, stroke) in hits.iter_mut().zip(&self.strokes) {
                    if !*hit && stroke.intersects(*last, point) {
                        *hit = true;
                        for p in &stroke.points {
                            left = left.min((p.x - PADDING) as usize);
                            top = top.min((p.y - PADDING) as usize);
                            right = right.max((p.x + PADDING) as usize);
                            bottom = bottom.max((p.y + PADDING) as usize);
                        }
                    }
                }
                *last = point;
                if right > 0 {
                    self.repaint(
                        left,
                        top,
                        right.min(self.width as usize),
                        bottom.min(self.height as usize),
                    )
                }
            }
            _ => {}
        }
    }

    /// A miss succeeds without creating history or clearing the redo branch.
    pub fn end(&mut self) -> bool {
        let edit = match self.pending.take() {
            Some(Gesture::Ink { stroke, .. }) => {
                let i = self.strokes.len();
                self.strokes.push(stroke);
                Edit::Remove(vec![i])
            }
            Some(Gesture::Erase { hits, .. }) => {
                let indices: Vec<_> = hits
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &hit)| hit.then_some(i))
                    .collect();
                if indices.is_empty() {
                    return true;
                }
                Edit::Remove(indices).apply(&mut self.strokes)
            }
            _ => return false,
        };
        self.redo.clear();
        self.undo.push_back(edit);
        let mut retained: usize = self.undo.iter().map(Edit::points).sum();
        while self.undo.len() > MAX_STROKES || retained > MAX_POINTS * 2 {
            retained -= self.undo.pop_front().expect("over budget history").points();
        }
        self.revision += 1;
        true
    }

    pub fn cancel(&mut self) {
        if self.pending.take().is_some() {
            self.replay()
        }
    }

    /// Local change counter, valid only for the lifetime of this drawing.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        self.pending.is_none() && !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        self.pending.is_none() && !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(edit) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(edit.apply(&mut self.strokes));
        self.revision += 1;
        self.replay();
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        self.undo.push_back(edit.apply(&mut self.strokes));
        self.revision += 1;
        self.replay();
        true
    }

    fn replay(&mut self) {
        self.repaint(0, 0, self.width as usize, self.height as usize);
    }

    fn repaint(&mut self, left: usize, top: usize, right: usize, bottom: usize) {
        let stride = self.width as usize * 4;
        for row in self.pixels[top * stride..bottom * stride].chunks_exact_mut(stride) {
            row[left * 4..right * 4].fill(255);
        }
        for (index, stroke) in self.strokes.iter().enumerate() {
            if matches!(&self.pending,Some(Gesture::Erase{hits,..}) if hits[index]) {
                continue;
            }
            let mut previous = stroke.points[0];
            for &point in &stroke.points {
                // The opaque ink uses channel minima, so repainting an overlapping
                // segment beyond the cleared area cannot darken the existing pixels.
                if previous.x.max(point.x) + PADDING >= left as f32
                    && previous.x.min(point.x) - PADDING <= right as f32
                    && previous.y.max(point.y) + PADDING >= top as f32
                    && previous.y.min(point.y) - PADDING <= bottom as f32
                {
                    paint(&mut self.pixels, self.width, previous, point);
                }
                previous = point;
            }
        }
    }
}

impl Stroke {
    fn intersects(&self, from: Point, to: Point) -> bool {
        let dx = to.x - from.x;
        let dy = to.y - from.y;
        let len2 = dx * dx + dy * dy;
        let mut previous = self.points[0];
        for &point in &self.points {
            let start = previous;
            previous = point;
            if start.x.min(point.x) > from.x.max(to.x) + DIAMETER
                || start.x.max(point.x) < from.x.min(to.x) - DIAMETER
                || start.y.min(point.y) > from.y.max(to.y) + DIAMETER
                || start.y.max(point.y) < from.y.min(to.y) - DIAMETER
            {
                continue;
            }
            if dabs(start, point).any(|(x, y, radius)| {
                let t = if len2 > 0. {
                    (((x - from.x) * dx + (y - from.y) * dy) / len2).clamp(0., 1.)
                } else {
                    0.
                };
                (x - from.x - t * dx).powi(2) + (y - from.y - t * dy).powi(2)
                    <= (radius + DIAMETER * 0.5).powi(2)
            }) {
                return true;
            }
        }
        false
    }
}

const DIAMETER: f32 = 12.;
// Include the antialias fringe and outward rounding at fractional coordinates.
const PADDING: f32 = DIAMETER / 2. + 2.;
const INK: [u8; 3] = [27, 39, 61];

// Hit testing and painting share the same pressure-dependent footprint.
fn dabs(a: Point, b: Point) -> impl Iterator<Item = (f32, f32, f32)> {
    let steps = (a.distance(b).ceil() as usize).max(1);
    (1..=steps).map(move |i| {
        let t = i as f32 / steps as f32;
        (
            a.x + (b.x - a.x) * t,
            a.y + (b.y - a.y) * t,
            (a.width + (b.width - a.width) * t) * DIAMETER * 0.5,
        )
    })
}

fn paint(pixels: &mut [u8], width: u32, a: Point, b: Point) {
    let height = pixels.len() / (width as usize * 4);
    for (x, y, radius) in dabs(a, b) {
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
