//! Each new pressure stroke adds a layer. Compare runs with the same stroke count.
//! Timing excludes system input, window presentation and the physical display.
use std::{
    f64::consts::{PI, TAU},
    hint::black_box,
    time::{Duration, Instant},
};

use crossdraw_engine::Drawing;
use crossdraw_gpu::{Frame, Renderer, Source};

const SIDE: u32 = 2048;
const SIZES: [f32; 2] = [12., 64.];
const EVENTS: usize = 24;
const DEFAULT_FRAMES: usize = 120;
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;
// Exceeds the farthest a stroke can travel, so no event is clamped onto its predecessor.
const MARGIN: f64 = 192.;

struct Rng(u64);

impl Rng {
    // xorshift64* keeps the strokes identical across runs and machines without a dependency.
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Path {
    rgb: u32,
    events: Vec<(f32, f32, f32)>,
}

fn paths(frames: usize) -> Vec<Path> {
    let mut rng = Rng(SEED);
    let span = f64::from(SIDE) - 2. * MARGIN;
    (0..frames)
        .map(|_| {
            let rgb = (rng.next() >> 40) as u32;
            let mut x = MARGIN + rng.unit() * span;
            let mut y = MARGIN + rng.unit() * span;
            let mut heading = rng.unit() * TAU;
            let events = (0..EVENTS)
                .map(|i| {
                    let pressure = 0.2 + 0.8 * (PI * (i as f64 + 0.5) / EVENTS as f64).sin();
                    let event = (x as f32, y as f32, pressure as f32);
                    heading += (rng.unit() - 0.5) * 0.6;
                    let step = 2. + rng.unit() * 4.;
                    x += heading.cos() * step;
                    y += heading.sin() * step;
                    event
                })
                .collect();
            Path { rgb, events }
        })
        .collect()
}

fn check(frame: &Frame<'_>, d: &Drawing, what: &str) {
    let (rendered, engine) = (frame.rgba.as_ref(), d.pixels());
    assert_eq!(rendered.len(), engine.len(), "{what}: frame size");
    if rendered == engine {
        return;
    }
    let differing = rendered.iter().zip(engine).filter(|(a, b)| a != b).count();
    let first = rendered
        .iter()
        .zip(engine)
        .position(|(a, b)| a != b)
        .unwrap();
    let pixel = first / 4;
    panic!(
        "{what} from {:?}: {differing} bytes differ, first at x {} y {} channel {}: frame {} engine {}",
        frame.source,
        pixel % SIDE as usize,
        pixel / SIDE as usize,
        first % 4,
        rendered[first],
        engine[first],
    );
}

/// Nearest-rank percentiles in microseconds.
fn stats(samples: &mut [Duration]) -> String {
    samples.sort_unstable();
    let at = |q: f64| {
        let rank = (q * samples.len() as f64).ceil() as usize;
        samples[rank.max(1) - 1].as_secs_f64() * 1e6
    };
    format!(
        "{},{:.3},{:.3},{:.3},{:.3}",
        samples.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.)
    )
}

fn main() {
    if cfg!(debug_assertions) {
        panic!("Use --release to profile the optimized renderer");
    }
    let frames: usize = match std::env::args().nth(1) {
        Some(arg) => arg
            .parse()
            .unwrap_or_else(|e| panic!("Frame count {arg:?}: {e}")),
        None => DEFAULT_FRAMES,
    };
    assert!(
        (1..=1024).contains(&frames),
        "Choose 1 to 1024 strokes per brush size"
    );
    let paths = paths(frames);
    let mut renderer = Renderer::new();
    // The first dispatch pays for lazy driver setup, which no later frame repeats.
    let mut warmup = Drawing::new(SIDE, SIDE).unwrap();
    warmup.begin(10., 20., 1.);
    warmup.push(100., 60., 1.);
    assert!(warmup.end());
    let warm = renderer.render(&warmup);
    check(&warm, &warmup, "Warm-up frame");
    eprintln!(
        "{SIDE}x{SIDE}, {frames} strokes of {EVENTS} events per size, seed {SEED:#x}, warm-up {:?}",
        warm.source
    );
    let Source::Wgpu { adapter, software } = &warm.source else {
        panic!("A wgpu adapter is required. Got {:?}", warm.source)
    };
    let device = adapter.replace('"', "\"\"");

    let mut out = String::from(
        "brush_px,metric,source,device,software,strokes,events_sent,points_retained,samples,p50_us,p95_us,p99_us,max_us\n",
    );
    for diameter in SIZES {
        let mut d = Drawing::new(SIDE, SIDE).unwrap();
        let mut input = Vec::with_capacity(frames * EVENTS);
        let mut copy = Vec::with_capacity(frames);
        let mut gpu = Vec::with_capacity(frames);
        let mut begin = Vec::with_capacity(frames);
        let mut retained = 0;
        let mut commit = Vec::with_capacity(frames);
        for (frame, path) in paths.iter().enumerate() {
            d.set_brush(path.rgb, diameter).unwrap();
            let (x, y, pressure) = path.events[0];
            let start = Instant::now();
            d.begin(x, y, pressure);
            begin.push(start.elapsed());
            for &(x, y, pressure) in &path.events[1..] {
                let start = Instant::now();
                d.push(x, y, pressure);
                input.push(start.elapsed());
            }
            let start = Instant::now();
            assert!(d.end(), "Engine rejected stroke {frame} at {diameter} px");
            commit.push(start.elapsed());
            let n = d.layer_point_count(frame);
            assert_eq!(n, EVENTS, "Incorrect point count for stroke {frame}");
            retained += n;

            let start = Instant::now();
            let rgba = black_box(d.pixels().to_vec());
            copy.push(start.elapsed());
            drop(rgba);

            let start = Instant::now();
            let rendered = renderer.render(&d);
            let elapsed = start.elapsed();
            check(&rendered, &d, &format!("Stroke {frame} at {diameter} px"));
            assert_eq!(
                rendered.source, warm.source,
                "Adapter changed at stroke {frame}"
            );
            gpu.push(elapsed);
        }
        let counts = format!("{frames},{},{retained}", input.len() + begin.len());
        for (metric, samples) in [
            ("begin", &mut begin),
            ("push", &mut input),
            ("commit", &mut commit),
            ("cpu_copy", &mut copy),
        ] {
            out.push_str(&format!(
                "{diameter},{metric},cpu,\"\",,{counts},{}\n",
                stats(samples)
            ));
        }
        out.push_str(&format!(
            "{diameter},render_readback,wgpu,\"{device}\",{software},{counts},{}\n",
            stats(&mut gpu)
        ));
    }
    print!("{out}");
}
