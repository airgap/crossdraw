//! Brush dabs and flood fills on one layer's straight-alpha RGBA raster.
use super::{dabs, Brush, Point};

#[derive(Clone, Copy)]
pub struct PaintOptions {
    pub erase: bool,
    pub softness: f32,
    pub opacity: f32,
    pub alpha_lock: bool,
}

// A derived Default would make every unconfigured brush invisible.
impl Default for PaintOptions {
    fn default() -> Self {
        Self {
            erase: false,
            softness: 0.,
            opacity: 1.,
            alpha_lock: false,
        }
    }
}

pub(super) fn dab(
    pixels: &mut [u8],
    width: u32,
    a: Point,
    b: Point,
    brush: Brush,
    options: PaintOptions,
    (original, mask): (&[u8], &mut [u8]),
) {
    for center in dabs(a, b, brush.diameter) {
        stamp(
            pixels,
            width,
            center,
            brush.rgb,
            options,
            (original, mask),
            &[],
        );
    }
}

pub(super) fn stamp(
    pixels: &mut [u8],
    width: u32,
    (x, y, radius): (f32, f32, f32),
    rgb: u32,
    options: PaintOptions,
    (original, mask): (&[u8], &mut [u8]),
    texture: &[f64],
) {
    let width = width as usize;
    let height = pixels.len() / 4 / width;
    let [_, red, green, blue] = rgb.to_be_bytes();
    if !texture.is_empty() {
        textured(
            pixels,
            width,
            [x, y, radius * 2.],
            [red, green, blue],
            options,
            texture,
        );
        return;
    }
    let feather = radius * options.softness;
    for row in (y - radius - 0.5).max(0.) as usize..((y + radius + 1.5) as usize).min(height) {
        for col in (x - radius - 0.5).max(0.) as usize..((x + radius + 1.5) as usize).min(width) {
            let d = (col as f32 + 0.5 - x).hypot(row as f32 + 0.5 - y);
            let edge = (radius + 0.5 - d).clamp(0., 1.);
            // Smoothstep has zero slope at both ends, so soft dabs show no rim or core.
            let fade = if feather > 0. {
                ((d - radius + feather) / feather).clamp(0., 1.)
            } else {
                0.
            };
            let coverage = edge * (1. - fade * fade * (3. - 2. * fade));
            // Opacity limits the whole gesture even when samples overlap.
            let index = row * width + col;
            let level = (coverage * 255.).round() as u8;
            if level <= mask[index] {
                continue;
            }
            mask[index] = level;
            let offset = 4 * index;
            pixels[offset..offset + 4].copy_from_slice(&original[offset..offset + 4]);
            deposit(
                &mut pixels[offset..offset + 4],
                [red, green, blue],
                coverage * options.opacity,
                options,
            );
        }
    }
}

// The browser's textured tip composites each stamp from a discrete ImageData
// buffer. Overlaps pick up the last deposition, unlike the solid native brush.
fn textured(
    pixels: &mut [u8],
    width: usize,
    [x, y, size]: [f32; 3],
    color: [u8; 3],
    options: PaintOptions,
    texture: &[f64],
) {
    let n = size.ceil() as usize;
    let center = n as f64 / 2.;
    let left = (f64::from(x) - center + 0.5).floor() as isize;
    let top = (f64::from(y) - center + 0.5).floor() as isize;
    let height = pixels.len() / 4 / width;
    let coverage = |u: f64, v: f64| {
        let dist = ((u - center).powi(2) + (v - center).powi(2)).sqrt() / (f64::from(size) * 0.5);
        let softness = f64::from(options.softness);
        if dist > 1. {
            0.
        } else if dist <= 1. - softness {
            1.
        } else {
            let fade = 1. - (dist - (1. - softness)) / softness;
            fade * fade * fade
        }
    };
    for (i, &grain) in texture.iter().enumerate() {
        let (u, v) = (i % n, i / n);
        let (col, row) = ((left + u as isize) as usize, (top + v as isize) as usize);
        if col >= width || row >= height {
            continue;
        }
        let opacity = if n == 2 {
            // Subpixel integration keeps the thinnest taper from disappearing.
            let mut sum = 0.;
            for sy in 0..8 {
                for sx in 0..8 {
                    sum += coverage(
                        u as f64 + (f64::from(sx) + 0.5) / 8.,
                        v as f64 + (f64::from(sy) + 0.5) / 8.,
                    ) / 64.;
                }
            }
            sum
        } else {
            coverage(u as f64 + 0.5, v as f64 + 0.5)
        };
        let alpha = (opacity * f64::from(options.opacity) * 255.).round();
        let strength = (alpha * grain).round_ties_even() / 255.;
        if strength == 0. {
            continue;
        }
        let offset = (row * width + col) * 4;
        let pixel = &mut pixels[offset..offset + 4];
        if options.erase {
            deposit(pixel, color, strength as f32, options);
        } else if options.alpha_lock {
            if pixel[3] != 0 {
                for (dst, ink) in pixel[..3].iter_mut().zip(color) {
                    *dst = (f64::from(ink) * strength + f64::from(*dst) * (1. - strength))
                        .round_ties_even() as u8;
                }
            }
        } else {
            let previous = f64::from(pixel[3]) / 255.;
            let out = strength + previous * (1. - strength);
            for (dst, ink) in pixel[..3].iter_mut().zip(color) {
                *dst = ((f64::from(ink) * strength + f64::from(*dst) * previous * (1. - strength))
                    / out)
                    .round() as u8;
            }
            pixel[3] = (out * 255.).round() as u8;
        }
    }
}

/// Bucket settings of the web fill tool, whose defaults are 24, 1 and 1. `Default`
/// is the exact fill: only identical pixels, with every transparent pixel alike.
/// Gap and expand are bytes, and cost one pass over the canvas whatever their value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FloodOptions {
    /// Largest difference from the seed in alpha, and in alpha-weighted color / 255.
    pub tolerance: u8,
    /// Runs of at most this many pixels between two boundary pixels in one row or
    /// column are closed, so a fill does not leak through small breaks in line art.
    pub gap: u8,
    /// Rings of boundary pixels added around the region, never crossing into
    /// matching pixels the fill did not reach.
    pub expand: u8,
}

// The source stays fixed even when the edited layer is visible in the reference.
pub(super) fn fill(
    pixels: &mut [u8],
    width: u32,
    x: u32,
    y: u32,
    rgb: u32,
    options: PaintOptions,
    reference: Option<&[u8]>,
) {
    fill_within(
        pixels,
        width,
        x,
        y,
        rgb,
        options,
        (reference, FloodOptions::default()),
    )
}

// The region is chosen from the unpainted source before any pixel changes, so a
// refill with the same color terminates and painted pixels never extend it.
pub(super) fn fill_within(
    pixels: &mut [u8],
    width: u32,
    x: u32,
    y: u32,
    rgb: u32,
    options: PaintOptions,
    (reference, flood): (Option<&[u8]>, FloodOptions),
) {
    let width = width as usize;
    let [_, red, green, blue] = rgb.to_be_bytes();
    let seed = y as usize * width + x as usize;
    let region = flood_region(reference.unwrap_or(pixels), width, seed, flood);
    for (pixel, mark) in pixels.chunks_exact_mut(4).zip(region) {
        if mark == REGION {
            deposit(pixel, [red, green, blue], options.opacity, options);
        }
    }
}

const BOUNDARY: u8 = 0;
const OPEN: u8 = 1;
const BRIDGE: u8 = 2;
const REGION: u8 = 255;

/// Pixels are compared with the seed after weighting color by alpha, so the RGB of
/// transparent or faint pixels, which the screen does not show, never forms a wall.
/// Comparing against the seed keeps the fill from leaking across a gradient.
/// At zero tolerance this is exact equality, with all transparent pixels equal.
fn flood_region(image: &[u8], width: usize, seed: usize, flood: FloodOptions) -> Vec<u8> {
    let n = image.len() / 4;
    let height = n / width;
    let tolerance = u32::from(flood.tolerance);
    let weighted = |i: usize| {
        let a = u32::from(image[4 * i + 3]);
        [0, 1, 2].map(|c| u32::from(image[4 * i + c]) * a)
    };
    let (a, key) = (image[4 * seed + 3], weighted(seed));
    let mut pixels: Vec<u8> = (0..n)
        .map(|i| {
            let close = image[4 * i + 3].abs_diff(a) <= flood.tolerance
                && weighted(i)
                    .into_iter()
                    .zip(key)
                    .all(|(v, k)| v.abs_diff(k) <= tolerance * 255);
            if close {
                OPEN
            } else {
                BOUNDARY
            }
        })
        .collect();
    let gap = usize::from(flood.gap);
    if gap > 0 {
        // Only original boundary pixels end a run, so a bridge never grows another bridge.
        for (stride, span, lines) in [(1, width, height), (width, height, width)] {
            for line in 0..lines {
                let start = if stride == 1 { line * width } else { line };
                let mut previous = None;
                for j in 0..span {
                    let i = start + j * stride;
                    if pixels[i] != BOUNDARY {
                        continue;
                    }
                    if let Some(p) = previous.filter(|&p| j - p - 1 <= gap) {
                        for k in 1..j - p {
                            pixels[i - k * stride] = BRIDGE;
                        }
                    }
                    previous = Some(j);
                }
            }
        }
    }
    // Canvases hold at most 16 Mi pixels, so indices fit in u32.
    let mut queue: Vec<u32> = Vec::new();
    let add = |pixels: &mut [u8], queue: &mut Vec<u32>, i: usize, edge: bool| {
        let skip = if edge {
            pixels[i] == REGION || pixels[i] == OPEN
        } else {
            pixels[i] != OPEN
        };
        if !skip {
            pixels[i] = REGION;
            queue.push(i as u32);
        }
    };
    // Four-connected: up, down, left, right, as on the web.
    let adjacent = |i: usize| {
        [
            (i >= width).then(|| i - width),
            (i + width < n).then(|| i + width),
            (!i.is_multiple_of(width)).then(|| i - 1),
            (i % width < width - 1).then(|| i + 1),
        ]
        .into_iter()
        .flatten()
    };
    add(&mut pixels, &mut queue, seed, false);
    let mut next = 0;
    while next < queue.len() {
        for j in adjacent(queue[next] as usize) {
            add(&mut pixels, &mut queue, j, false);
        }
        next += 1;
    }
    // Grow into the boundary only, never into an unvisited region on its far side.
    // A round that adds nothing ends growth, so expand costs at most one canvas pass.
    let mut start = 0;
    for _ in 0..flood.expand {
        let limit = queue.len();
        if start == limit {
            break;
        }
        while start < limit {
            for j in adjacent(queue[start] as usize) {
                add(&mut pixels, &mut queue, j, true);
            }
            start += 1;
        }
    }
    for p in &mut pixels {
        if *p != REGION {
            *p = 0;
        }
    }
    pixels
}

fn deposit(pixel: &mut [u8], ink: [u8; 3], strength: f32, options: PaintOptions) {
    if strength <= 0. || (options.alpha_lock && pixel[3] == 0) {
        return;
    }
    match (options.erase, options.alpha_lock) {
        // Erasing changes only alpha, which the lock forbids.
        (true, true) => return,
        (true, false) => pixel[3] = (f32::from(pixel[3]) * (1. - strength)).round() as u8,
        // Source-atop: color changes where coverage already exists, coverage never does.
        (false, true) => {
            for (channel, ink) in pixel[..3].iter_mut().zip(ink) {
                let base = f32::from(*channel);
                *channel = (base + strength * (f32::from(ink) - base)).round() as u8;
            }
        }
        (false, false) => {
            let alpha = f32::from(pixel[3]) / 255.;
            let out = strength + alpha * (1. - strength);
            for (channel, ink) in pixel[..3].iter_mut().zip(ink) {
                let kept = f32::from(*channel) * alpha * (1. - strength);
                *channel = ((f32::from(ink) * strength + kept) / out).round() as u8;
            }
            pixel[3] = (out * 255.).round() as u8;
        }
    }
    // One canonical transparent value keeps fills contiguous and stored rasters compressible.
    if pixel[3] == 0 {
        pixel[..3].fill(0);
    }
}

// The widest brush is 64 px. The extra cell on each edge holds partially
// covered samples when the centre falls between pixel centres.
const SIDE: usize = 67;
pub(super) struct Smudge {
    pigment: Vec<Option<[f32; 4]>>,
    centre: Option<(i32, i32)>,
}

impl Smudge {
    pub(super) fn new() -> Self {
        Self {
            pigment: vec![None; SIDE * SIDE],
            centre: None,
        }
    }

    pub(super) fn drag(
        &mut self,
        pixels: &mut [u8],
        width: u32,
        a: Point,
        b: Point,
        brush: Brush,
        options: PaintOptions,
    ) {
        let w = width as i32;
        let h = (pixels.len() / 4) as i32 / w;
        for (x, y, r) in dabs(a, b, brush.diameter) {
            let centre = (x.floor() as i32, y.floor() as i32);
            let step = match self.centre.replace(centre) {
                Some(previous) if previous == centre => continue,
                Some(previous) => {
                    ((centre.0 - previous.0) as f32).hypot((centre.1 - previous.1) as f32)
                }
                None => 0.,
            };
            let pickup = 1. - (-step / (0.75 * r).max(1.)).exp();
            let span = (r + 0.5).ceil() as i32;
            for row in (centre.1 - span).max(0)..=(centre.1 + span).min(h - 1) {
                for col in (centre.0 - span).max(0)..=(centre.0 + span).min(w - 1) {
                    let distance = (col as f32 + 0.5 - x).hypot(row as f32 + 0.5 - y);
                    let coverage =
                        ((r + 0.5 - distance) / (r * options.softness).max(1.)).clamp(0., 1.);
                    if coverage == 0. {
                        continue;
                    }
                    let bristle =
                        (row - centre.1 + 33) as usize * SIDE + (col - centre.0 + 33) as usize;
                    let at = ((row * w + col) * 4) as usize;
                    let alpha = pixels[at + 3] as f32 / 255.;
                    // New contact from increased pressure or crossing the page edge
                    // picks up its first sample here. Untouched bristles carry no paint.
                    let Some(carry) = self.pigment[bristle].as_mut() else {
                        self.pigment[bristle] = Some([
                            pixels[at] as f32 * alpha,
                            pixels[at + 1] as f32 * alpha,
                            pixels[at + 2] as f32 * alpha,
                            alpha,
                        ]);
                        continue;
                    };
                    let amount = options.opacity * coverage;
                    let out = alpha + (carry[3] - alpha) * amount;
                    for j in 0..3 {
                        let old = pixels[at + j] as f32;
                        let wet = old * alpha;
                        if options.alpha_lock {
                            if alpha > 0. {
                                pixels[at + j] =
                                    (old + amount * (carry[j] - old * carry[3])).round() as u8;
                            }
                        } else if out > 0. {
                            pixels[at + j] =
                                ((wet + amount * (carry[j] - wet)) / out).round() as u8;
                        }
                        carry[j] += pickup * (wet - carry[j]);
                    }
                    carry[3] += pickup * (alpha - carry[3]);
                    if !options.alpha_lock && (alpha > 0. || out > 0.) {
                        pixels[at + 3] = (out * 255.).round() as u8;
                        if pixels[at + 3] == 0 {
                            pixels[at..at + 3].fill(0);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 24;

    fn blank() -> Vec<u8> {
        vec![0; (W * W * 4) as usize]
    }

    fn at(pixels: &[u8], width: u32, x: usize, y: usize) -> [u8; 4] {
        let i = 4 * (y * width as usize + x);
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    fn point(x: f32, y: f32, width: f32) -> Point {
        Point { x, y, width }
    }

    fn tap(pixels: &mut [u8], pressure: f32, rgb: u32, options: PaintOptions) {
        let p = point(10.5, 10.5, pressure);
        let original = pixels.to_vec();
        dab(
            pixels,
            W,
            p,
            p,
            Brush { rgb, diameter: 9. },
            options,
            (&original, &mut vec![0; original.len() / 4]),
        );
    }

    fn grid(rows: &[&str]) -> (Vec<u8>, u32) {
        let pixels = rows
            .iter()
            .flat_map(|r| r.bytes())
            .flat_map(|c| if c == b'#' { [0, 0, 0, 255] } else { [0; 4] })
            .collect();
        (pixels, rows[0].len() as u32)
    }

    fn opacity(opacity: f32) -> PaintOptions {
        PaintOptions {
            opacity,
            ..PaintOptions::default()
        }
    }

    #[test]
    fn default_paints_fully_opaque_hard_ink() {
        let options = PaintOptions::default();
        assert_eq!(options.opacity, 1.);
        assert_eq!(options.softness, 0.);
        assert!(!options.erase && !options.alpha_lock);
    }

    #[test]
    fn hard_dab_is_solid_with_antialiased_rim() {
        let mut px = blank();
        tap(&mut px, 1., 0xff0000, PaintOptions::default());
        assert_eq!(at(&px, W, 10, 10), [255, 0, 0, 255]);
        assert_eq!(at(&px, W, 10, 14), [255, 0, 0, 255]);
        assert_eq!(at(&px, W, 10, 15), [0; 4]);
        let rim = at(&px, W, 13, 13);
        assert_eq!(rim[..3], [255, 0, 0]);
        assert!(rim[3] > 0 && rim[3] < 255, "{rim:?}");
    }

    #[test]
    fn pressure_shrinks_the_footprint() {
        let mut px = blank();
        tap(&mut px, 0.5, 0xff0000, PaintOptions::default());
        assert_eq!(at(&px, W, 10, 10), [255, 0, 0, 255]);
        assert_eq!(at(&px, W, 10, 14), [0; 4]);
    }

    #[test]
    fn soft_dab_falls_off_from_an_opaque_center() {
        let soft = PaintOptions {
            softness: 1.,
            ..PaintOptions::default()
        };
        let mut px = blank();
        tap(&mut px, 1., 0xff0000, soft);
        let center = at(&px, W, 10, 10)[3];
        let middle = at(&px, W, 10, 12)[3];
        let outer = at(&px, W, 10, 14)[3];
        assert_eq!(center, 255);
        assert!(middle > outer && middle < 255, "{middle} {outer}");
        assert!(outer > 0, "{outer}");
        assert_eq!(at(&px, W, 10, 15), [0; 4]);
    }

    #[test]
    fn semi_transparent_ink_composites_source_over_in_straight_alpha() {
        let mut px = blank();
        tap(&mut px, 1., 0xff0000, opacity(0.6));
        assert_eq!(at(&px, W, 10, 10), [255, 0, 0, 153]);
        tap(&mut px, 1., 0x0000ff, opacity(0.5));
        // alpha 0.5 + 0.6 * 0.5 = 0.8; red 255 * 0.3 / 0.8; blue 255 * 0.5 / 0.8.
        assert_eq!(at(&px, W, 10, 10), [96, 0, 159, 204]);
    }

    #[test]
    fn segment_covers_the_path_between_points() {
        let mut px = blank();
        let brush = Brush {
            rgb: 0x00ff00,
            diameter: 4.,
        };
        let options = PaintOptions::default();
        dab(
            &mut px,
            W,
            point(2.5, 10.5, 1.),
            point(20.5, 10.5, 1.),
            brush,
            options,
            (&blank(), &mut vec![0; (W * W) as usize]),
        );
        for x in 3..=20 {
            assert_eq!(at(&px, W, x, 10), [0, 255, 0, 255], "x {x}");
        }
        assert_eq!(at(&px, W, 10, 15), [0; 4]);
    }

    #[test]
    fn dabs_past_the_canvas_edge_are_clipped() {
        let mut px = vec![0; 8 * 8 * 4];
        let brush = Brush {
            rgb: 0x123456,
            diameter: 64.,
        };
        for p in [point(0., 0., 1.), point(8., 8., 1.)] {
            let original = px.clone();
            dab(
                &mut px,
                8,
                p,
                p,
                brush,
                PaintOptions::default(),
                (&original, &mut vec![0; original.len() / 4]),
            );
        }
        assert!(px.chunks_exact(4).all(|p| p == [0x12, 0x34, 0x56, 255]));
    }

    #[test]
    fn eraser_reduces_alpha_and_clears_to_canonical_transparent() {
        let mut px = blank();
        tap(&mut px, 1., 0xff0000, PaintOptions::default());
        let erase = PaintOptions {
            erase: true,
            opacity: 0.4,
            ..PaintOptions::default()
        };
        tap(&mut px, 1., 0x00ff00, erase);
        assert_eq!(at(&px, W, 10, 10), [255, 0, 0, 153]);
        tap(
            &mut px,
            1.,
            0x00ff00,
            PaintOptions {
                opacity: 1.,
                ..erase
            },
        );
        assert_eq!(at(&px, W, 10, 10), [0; 4]);
    }

    #[test]
    fn alpha_lock_recolors_without_changing_coverage() {
        let mut px = blank();
        tap(&mut px, 0.5, 0xff0000, opacity(0.6));
        let locked = PaintOptions {
            alpha_lock: true,
            ..PaintOptions::default()
        };
        tap(&mut px, 1., 0x0000ff, locked);
        assert_eq!(at(&px, W, 10, 10), [0, 0, 255, 153]);
        assert_eq!(at(&px, W, 10, 14), [0; 4]);
        tap(
            &mut px,
            1.,
            0,
            PaintOptions {
                erase: true,
                ..locked
            },
        );
        assert_eq!(at(&px, W, 10, 10), [0, 0, 255, 153]);
    }

    #[test]
    fn fill_follows_concave_regions_and_stops_at_boundaries() {
        let rows = [".#.#.", ".#.#.", ".....", "#####", "....."];
        let (mut px, width) = grid(&rows);
        let red = PaintOptions::default();
        fill(&mut px, width, 0, 0, 0xff0000, red, None);
        // Refilling a region with its own color must terminate.
        fill(&mut px, width, 0, 0, 0xff0000, red, None);
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.bytes().enumerate() {
                let expected = match (c, y) {
                    (b'#', _) => [0, 0, 0, 255],
                    (_, 4) => [0; 4],
                    _ => [255, 0, 0, 255],
                };
                assert_eq!(at(&px, width, x, y), expected, "({x}, {y})");
            }
        }
    }

    #[test]
    fn fill_treats_all_transparent_pixels_as_one_color() {
        let mut px = vec![9, 9, 9, 0, 0, 0, 0, 0, 0, 0, 0, 255];
        fill(&mut px, 3, 1, 0, 0xff0000, opacity(0.6), None);
        assert_eq!(px, [255, 0, 0, 153, 255, 0, 0, 153, 0, 0, 0, 255]);
    }

    #[test]
    fn fill_composites_over_semi_transparent_regions() {
        let mut px = vec![255, 0, 0, 153, 255, 0, 0, 153, 0, 0, 0, 0];
        fill(&mut px, 3, 0, 0, 0x0000ff, opacity(0.5), None);
        assert_eq!(px, [96, 0, 159, 204, 96, 0, 159, 204, 0, 0, 0, 0]);
    }

    #[test]
    fn fill_erases_and_respects_alpha_lock() {
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let mut px = [red, red, blue, red].concat();
        let erase = PaintOptions {
            erase: true,
            ..PaintOptions::default()
        };
        fill(&mut px, 4, 1, 0, 0, erase, None);
        assert_eq!(px, [[0; 4], [0; 4], blue, red].concat());

        let mut px = vec![255, 0, 0, 128, 255, 0, 0, 128, 0, 0, 0, 0];
        let locked = PaintOptions {
            alpha_lock: true,
            ..PaintOptions::default()
        };
        fill(&mut px, 3, 0, 0, 0x0000ff, locked, None);
        assert_eq!(px, [0, 0, 255, 128, 0, 0, 255, 128, 0, 0, 0, 0]);
        fill(&mut px, 3, 2, 0, 0x0000ff, locked, None);
        assert_eq!(px[8..], [0; 4]);
    }

    fn within(tolerance: u8) -> FloodOptions {
        FloodOptions {
            tolerance,
            ..FloodOptions::default()
        }
    }

    // Expected masks are fixed, not produced by another call of the same code.
    // tests/flood_oracle.mjs runs the web `floodRegion` on the same grids.
    #[test]
    fn zero_tolerance_region_is_exact_and_four_connected() {
        let p = [10, 20, 30, 128];
        // One unit away in blue, then in alpha: distinct at zero tolerance.
        let (blue, alpha) = ([10, 20, 31, 128], [10, 20, 30, 129]);
        let junk = [9, 9, 9, 0];
        let source = [
            [p, p, blue, junk],
            [alpha, p, [0; 4], junk],
            [p, alpha, junk, p],
        ]
        .concat()
        .concat();
        for ((x, y), expected) in [
            ((0, 0), ["xx..", ".x..", "...."]),
            ((3, 0), ["...x", "..xx", "..x."]),
            ((3, 2), ["....", "....", "...x"]),
        ] {
            let region = flood_region(&source, 4, y * 4 + x, FloodOptions::default());
            let mask: Vec<u8> = expected
                .concat()
                .bytes()
                .map(|c| if c == b'x' { REGION } else { 0 })
                .collect();
            assert_eq!(region, mask, "seed ({x}, {y})");
        }
    }

    #[test]
    fn tolerance_is_measured_per_channel_from_the_seed() {
        let gray = |v: u8| [v, v, v, 255];
        let mut px = [gray(100), gray(108), gray(116), gray(108), [9, 9, 9, 0]].concat();
        fill_within(&mut px, 5, 0, 0, 0xff0000, opacity(1.), (None, within(8)));
        // The third pixel is within 8 of its neighbour but 16 from the seed.
        let red = [255, 0, 0, 255];
        assert_eq!(px, [red, red, gray(116), gray(108), [9, 9, 9, 0]].concat());

        let mut px = [[1, 2, 3, 0], [0, 0, 0, 4], [0, 0, 0, 5]].concat();
        fill_within(&mut px, 3, 0, 0, 0xff0000, opacity(1.), (None, within(4)));
        assert_eq!(px, [red, red, [0, 0, 0, 5]].concat());
    }

    #[test]
    fn tolerance_samples_the_fixed_reference() {
        let reference = [[0; 4], [0, 0, 0, 20], [0, 0, 0, 255], [0; 4]].concat();
        let mut px = vec![0; 16];
        fill_within(
            &mut px,
            4,
            0,
            0,
            0x0000ff,
            opacity(1.),
            (Some(&reference), within(20)),
        );
        let blue = [0, 0, 255, 255];
        assert_eq!(px, [blue, blue, [0; 4], [0; 4]].concat());
    }

    #[test]
    fn tolerance_weights_color_by_alpha_like_the_web() {
        let region = |pixels: &[[u8; 4]], tolerance| {
            flood_region(&pixels.concat(), pixels.len(), 0, within(tolerance))
        };
        let x = REGION;
        // Review case: a faint edge is crossed whatever its stored color.
        for edge in [[0, 0, 0, 12], [255, 0, 0, 12], [255, 255, 255, 12]] {
            assert_eq!(region(&[[0; 4], edge, [0; 4]], 24), [x, x, x], "{edge:?}");
        }
        // 255 * 12 is exactly 12 * 255, and the bound is inclusive.
        let (red, blue) = ([255, 0, 0, 12], [0, 0, 255, 12]);
        assert_eq!(region(&[red, blue], 11), [x, 0]);
        assert_eq!(region(&[red, blue], 12), [x, x]);
        // Straight channels differ by 24, but weighted red differs by 255² - 231².
        let (dim, full) = ([231, 0, 0, 231], [255, 0, 0, 255]);
        assert_eq!(region(&[dim, full], 45), [x, 0]);
        assert_eq!(region(&[dim, full], 46), [x, x]);
    }
}
