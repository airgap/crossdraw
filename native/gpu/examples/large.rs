//! Large-document replay and memory probe. Each engine-supported canvas with a side of
//! 4096 px or more gets sparse pressure ink whose strokes cross GPU tile edges. The probe
//! times input, GPU render plus readback, `.crow` encode and the full CPU replay that
//! `Drawing::decode` performs. The GPU frame and the replay must both equal the engine's
//! incremental pixels byte for byte. A row is `Hardware` only if a non-software adapter
//! returned its own pixels. Software adapters and CPU fallbacks are labelled as such, and
//! fallback frames, which borrow the engine buffer, are never compared. Set
//! CROSSDRAW_REQUIRE_HARDWARE to fail without hardware. On Linux, peak RSS (VmHWM) is
//! checked after every phase against a 1.5 GiB budget.
//! Run: `cargo run --release --manifest-path native/gpu/Cargo.toml --example large`
use std::{
    borrow::Cow,
    f32::consts::{PI, TAU},
    time::Instant,
};

use crossdraw_engine::Drawing;
use crossdraw_gpu::{Frame, Renderer, Source};

// The engine accepts at most 8192 px per side and 16 Mi pixels. Larger entries are
// reported as unsupported, not skipped silently.
const SIZES: [(u32, u32); 5] = [
    (4096, 4096),
    (8192, 2048),
    (2048, 8192),
    (8192, 4096),
    (8192, 8192),
];
// crossdraw-gpu composites 256 px tiles and dispatches only tiles hit by layer bounds.
const TILE: u32 = 256;
// Every fourth interior tile corner gets a stroke, which keeps most tiles blank.
const STRIDE: u32 = 4;
const REACH: f32 = 40.;
const EVENTS: usize = 24;
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;
const BUDGET_KIB: u64 = 1536 * 1024;
const HEADER: &str = "width,height,status,class,source,strokes,cross_tile,events,points,\
inked_tiles,tiles,alloc_ms,ink_ms,render_first_ms,render_unchanged_ms,render_hide_ms,render_undo_ms,gpu_match,encode_ms,\
crow_bytes,cpu_replay_ms,replay_match,peak_rss_mib";

struct Rng(u64);

impl Rng {
    // xorshift64*, as in the latency example, keeps strokes identical across machines.
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn unit(&mut self) -> f32 {
        ((self.next() >> 11) as f64 / (1u64 << 53) as f64) as f32
    }
}

struct Path {
    rgb: u32,
    diameter: f32,
    events: Vec<(f32, f32, f32)>,
}

/// A wavy pressure stroke. Steps exceed 4 px, so the engine drops no repeated point.
fn curve(rng: &mut Rng, from: (f32, f32), to: (f32, f32)) -> Path {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let (nx, ny) = (-dy / dx.hypot(dy), dx / dx.hypot(dy));
    let phase = rng.unit() * TAU;
    let events = (0..EVENTS)
        .map(|i| {
            let t = i as f32 / (EVENTS - 1) as f32;
            let wobble = 12. * (phase + t * TAU).sin();
            let pressure = 0.2 + 0.8 * (PI * (i as f32 + 0.5) / EVENTS as f32).sin();
            (
                from.0 + t * dx + nx * wobble,
                from.1 + t * dy + ny * wobble,
                pressure,
            )
        })
        .collect();
    let diameter = if rng.next() & 1 == 0 { 12. } else { 48. };
    let rgb = (rng.next() >> 40) as u32;
    Path {
        rgb,
        diameter,
        events,
    }
}

fn plan(width: u32, height: u32) -> Vec<Path> {
    let mut rng = Rng(SEED ^ (u64::from(width) << 32 | u64::from(height)));
    let (w, h) = (width as f32, height as f32);
    let mut paths = Vec::new();
    for ty in (STRIDE..height.div_ceil(TILE)).step_by(STRIDE as usize) {
        for tx in (STRIDE..width.div_ceil(TILE)).step_by(STRIDE as usize) {
            let (x, y) = ((tx * TILE) as f32, (ty * TILE) as f32);
            paths.push(curve(
                &mut rng,
                (x - REACH, y - REACH),
                (x + REACH, y + REACH),
            ));
        }
    }
    // Canvas corners and the right edge, where the engine clamps events onto the border.
    for (from, to) in [
        ((-10., 10.), (300., 40.)),
        ((w + 10., h + 10.), (w - 300., h - 40.)),
        ((w - 300., h / 2. - 20.), (w + 50., h / 2. + 40.)),
    ] {
        paths.push(curve(&mut rng, from, to));
    }
    paths
}

/// Tiles hit by `[left, top, right, bottom]` boxes, selected the way crossdraw-gpu does,
/// and the number of boxes that span more than one tile.
fn coverage(width: u32, height: u32, boxes: impl Iterator<Item = [u32; 4]>) -> (usize, usize) {
    let (cols, rows) = (width.div_ceil(TILE), height.div_ceil(TILE));
    let mut inked = vec![false; (cols * rows) as usize];
    let mut crossing = 0;
    for [l, t, r, b] in boxes {
        let (x0, y0) = ((l / TILE).min(cols - 1), (t / TILE).min(rows - 1));
        let x1 = ((r.max(l + 1) - 1) / TILE).min(cols - 1);
        let y1 = ((b.max(t + 1) - 1) / TILE).min(rows - 1);
        crossing += usize::from(x0 != x1 || y0 != y1);
        for ty in y0..=y1 {
            inked[(ty * cols + x0) as usize..=(ty * cols + x1) as usize].fill(true);
        }
    }
    (inked.iter().filter(|&&t| t).count(), crossing)
}

/// Ordered worst first, so the minimum over a run's frames is its honest label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    CpuFallback,
    Software,
    Hardware,
}

fn classify(frame: &Frame<'_>) -> Class {
    match (&frame.source, &frame.rgba) {
        // A borrowed frame is the engine's own buffer, whatever the source claims.
        (_, Cow::Borrowed(_)) => Class::CpuFallback,
        (
            Source::Wgpu {
                software: false, ..
            },
            _,
        ) => Class::Hardware,
        (Source::Wgpu { .. }, _) => Class::Software,
        _ => Class::CpuFallback,
    }
}

fn diff(a: &[u8], b: &[u8], width: u32) -> Option<String> {
    if a == b {
        return None;
    }
    if a.len() != b.len() {
        return Some(format!("length {} vs {}", a.len(), b.len()));
    }
    let count = a.iter().zip(b).filter(|(x, y)| x != y).count();
    let first = a.iter().zip(b).position(|(x, y)| x != y)?;
    let (px, w) = (first / 4, width as usize);
    Some(format!(
        "{count} bytes differ, first at x {} y {} channel {}: {} vs engine {}",
        px % w,
        px / w,
        first % 4,
        a[first],
        b[first]
    ))
}

fn hwm(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    line.trim().strip_suffix("kB")?.trim_end().parse().ok()
}

fn peak_kib() -> Option<u64> {
    hwm(&std::fs::read_to_string("/proc/self/status").ok()?)
}

fn budget(name: &str, phase: &str) -> Result<(), String> {
    match peak_kib() {
        Some(kib) if kib > BUDGET_KIB => Err(format!(
            "{name}: peak RSS {} MiB exceeds the {} MiB budget after {phase}",
            kib / 1024,
            BUDGET_KIB / 1024
        )),
        _ => Ok(()),
    }
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

/// `Err` aborts the run. Mismatches are recorded in `fail` and the row is still printed.
fn probe(
    r: &mut Renderer,
    (width, height): (u32, u32),
    require: bool,
    fail: &mut Vec<String>,
) -> Result<String, String> {
    let name = format!("{width}x{height}");
    let start = Instant::now();
    let mut d = match Drawing::new(width, height) {
        Ok(d) => d,
        Err(e) if u64::from(width) * u64::from(height) <= 1 << 24 => {
            return Err(format!("{name}: cannot allocate a supported canvas: {e}"));
        }
        Err(e) => {
            let blanks = ",".repeat(HEADER.matches(',').count() - 4);
            return Ok(format!("{width},{height},unsupported,,\"{e}\"{blanks}"));
        }
    };
    let alloc_ms = ms(start);
    budget(&name, "allocation")?;
    let paths = plan(width, height);
    let start = Instant::now();
    for (i, p) in paths.iter().enumerate() {
        d.set_brush(p.rgb, p.diameter)?;
        let (x, y, pressure) = p.events[0];
        d.begin(x, y, pressure);
        for &(x, y, pressure) in &p.events[1..] {
            d.push(x, y, pressure);
        }
        if !d.end() {
            return Err(format!("{name}: engine rejected stroke {i}"));
        }
    }
    let ink_ms = ms(start);
    budget(&name, "ink")?;
    let failed = fail.len();
    let events: usize = paths.iter().map(|p| p.events.len()).sum();
    let points: usize = (0..d.layer_count()).map(|i| d.layer_point_count(i)).sum();
    let bounds = (0..d.layer_count()).filter_map(|i| d.layer_bounds(i));
    let (inked, crossing) = coverage(width, height, bounds);
    let tiles = (width.div_ceil(TILE) * height.div_ceil(TILE)) as usize;
    if points != events || crossing != paths.len() || d.layer_count() != paths.len() {
        fail.push(format!(
            "{name}: retained {points}/{events} events and {crossing}/{} cross-tile strokes",
            paths.len()
        ));
    }
    if inked * 2 >= tiles {
        fail.push(format!(
            "{name}: {inked} of {tiles} tiles inked, not sparse"
        ));
    }

    let (mut class, mut source, mut gpu_match) = (Class::Hardware, String::new(), "exact");
    let mut render_ms = [0.; 4];
    for (pass, time) in render_ms.iter_mut().enumerate() {
        // Separate a cold composition, a cache hit, an invalidation and its inverse.
        if pass == 2 {
            d.toggle_layer(0)?;
        }
        if pass == 3 && !d.undo() {
            return Err(format!("{name}: failed to undo layer visibility"));
        }
        let start = Instant::now();
        let frame = r.render(&d);
        *time = ms(start);
        let this = classify(&frame);
        class = class.min(this);
        source = format!("{:?}", frame.source);
        if this == Class::CpuFallback {
            if gpu_match == "exact" {
                gpu_match = "n/a";
            }
        } else if let Some(e) = diff(&frame.rgba, d.pixels(), width) {
            gpu_match = "mismatch";
            fail.push(format!("{name} render {pass} from {source}: {e}"));
        }
        drop(frame);
        budget(&name, "render")?;
    }
    if require && class != Class::Hardware {
        fail.push(format!(
            "{name}: hardware required, frames were {class:?} from {source}"
        ));
    }

    let start = Instant::now();
    let bytes = d.encode().map_err(|e| format!("{name} encode: {e}"))?;
    let encode_ms = ms(start);
    let start = Instant::now();
    let replayed = Drawing::decode(&bytes).map_err(|e| format!("{name} decode: {e}"))?;
    let replay_ms = ms(start);
    let replay_match = match diff(replayed.pixels(), d.pixels(), width) {
        None => "exact",
        Some(e) => {
            fail.push(format!("{name} CPU replay: {e}"));
            "mismatch"
        }
    };
    let crow_bytes = bytes.len();
    drop((replayed, bytes));
    budget(&name, "replay")?;

    let [cold, warm, hide, undo] = render_ms;
    let peak = peak_kib().map_or("n/a".into(), |k| format!("{:.1}", k as f64 / 1024.));
    let status = if fail.len() == failed { "ok" } else { "fail" };
    Ok(format!(
        "{width},{height},{status},{class:?},\"{}\",{},{crossing},{events},{points},{inked},{tiles},\
         {alloc_ms:.2},{ink_ms:.2},{cold:.2},{warm:.2},{hide:.2},{undo:.2},{gpu_match},{encode_ms:.2},{crow_bytes},\
         {replay_ms:.2},{replay_match},{peak}",
        source.replace('"', "\"\""),
        paths.len(),
    ))
}

fn main() {
    if cfg!(debug_assertions) {
        panic!("Use --release to profile the optimized renderer");
    }
    let require = std::env::var_os("CROSSDRAW_REQUIRE_HARDWARE").is_some();
    let mut renderer = Renderer::new();
    // The first dispatch pays for lazy driver setup, which no later frame repeats.
    let mut warmup = Drawing::new(TILE, TILE).unwrap();
    warmup.begin(10., 20., 1.);
    warmup.push(200., 60., 1.);
    assert!(warmup.end());
    let frame = renderer.render(&warmup);
    eprintln!(
        "Warm-up {:?} from {:?}, seed {SEED:#x}, RSS budget {} MiB",
        classify(&frame),
        frame.source,
        BUDGET_KIB / 1024
    );
    drop(frame);
    println!("{HEADER}");
    let mut failures = Vec::new();
    for size in SIZES {
        match probe(&mut renderer, size, require, &mut failures) {
            Ok(row) => println!("{row}"),
            Err(e) => {
                failures.push(e);
                break;
            }
        }
    }
    if peak_kib().is_none() {
        eprintln!("Peak RSS unavailable: no VmHWM in /proc/self/status");
    }
    for f in &failures {
        eprintln!("FAIL {f}");
    }
    if !failures.is_empty() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_non_software_adapter_with_its_own_pixels_is_hardware() {
        let pixels: &[u8] = &[255; 4];
        let frame = |source, owned: bool| Frame {
            rgba: if owned {
                Cow::Owned(pixels.to_vec())
            } else {
                Cow::Borrowed(pixels)
            },
            source,
        };
        let gpu = |software| Source::Wgpu {
            adapter: "Adapter".into(),
            software,
        };
        assert_eq!(classify(&frame(gpu(false), true)), Class::Hardware);
        assert_eq!(classify(&frame(gpu(false), false)), Class::CpuFallback);
        assert_eq!(classify(&frame(gpu(true), true)), Class::Software);
        for source in [
            Source::CpuPreview,
            Source::CpuFallback("lost".into()),
            Source::Suspended,
        ] {
            assert_eq!(classify(&frame(source, true)), Class::CpuFallback);
        }
        assert!(Class::CpuFallback < Class::Software && Class::Software < Class::Hardware);
    }

    #[test]
    fn plans_are_deterministic_sparse_and_every_stroke_crosses_tiles() {
        for (w, h) in SIZES.into_iter().filter(|&(w, h)| w * h <= 1 << 24) {
            let (a, b) = (plan(w, h), plan(w, h));
            assert!((8..=64).contains(&a.len()), "{w}x{h}: {} strokes", a.len());
            for (p, q) in a.iter().zip(&b) {
                assert!(p.events == q.events && p.rgb == q.rgb && p.diameter == q.diameter);
                assert!(p.rgb <= 0xff_ffff && p.events.len() == EVENTS);
            }
            // Engine layer bounds pad clamped points by half the diameter plus 2 px.
            let boxes = a.iter().map(|p| {
                let pad = p.diameter / 2. + 2.;
                let (xs, ys): (Vec<f32>, Vec<f32>) = (p.events.iter())
                    .map(|&(x, y, _)| (x.clamp(0., w as f32), y.clamp(0., h as f32)))
                    .unzip();
                let lo = |v: &[f32]| (v.iter().fold(f32::MAX, |m, &x| m.min(x)) - pad).max(0.);
                let hi = |v: &[f32], max| {
                    ((v.iter().fold(0f32, |m, &x| m.max(x)) + pad) as u32).min(max)
                };
                [
                    lo(&xs[..]) as u32,
                    lo(&ys[..]) as u32,
                    hi(&xs[..], w),
                    hi(&ys[..], h),
                ]
            });
            let (inked, crossing) = coverage(w, h, boxes);
            assert_eq!(crossing, a.len(), "{w}x{h}");
            assert!(
                inked * 4 < (w / TILE * (h / TILE)) as usize,
                "{w}x{h}: {inked} tiles"
            );
        }
    }

    #[test]
    fn sizes_reach_4096_and_oversized_entries_hit_engine_limits() {
        assert!(SIZES.iter().all(|&(w, h)| w.max(h) >= 4096));
        // Drawing::new rejects these before allocating any pixels.
        let over: Vec<_> = SIZES
            .into_iter()
            .filter(|&(w, h)| w * h > 1 << 24)
            .collect();
        assert!(!over.is_empty());
        for (w, h) in over {
            assert!(Drawing::new(w, h).is_err(), "{w}x{h}");
        }
    }

    #[test]
    fn peak_rss_parses_kib_and_rejects_malformed_lines() {
        assert_eq!(
            hwm("Name:\tlarge\nVmHWM:\t  123456 kB\nVmRSS:\t 1 kB\n"),
            Some(123456)
        );
        assert_eq!(hwm("VmRSS:\t 1 kB\n"), None);
        assert_eq!(hwm("VmHWM:\t 12 MB\n"), None);
    }
}
