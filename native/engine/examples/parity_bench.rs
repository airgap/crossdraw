//! Input measures a full stroke's samples. Display and system event delivery are excluded.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use crossdraw_engine::Drawing;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

// Keep in step with parity-bench.mjs.
const SIDE: u32 = 2048;
const STROKES: usize = 32;
const SAMPLES: usize = 96;
const UNDOS: usize = 8;
const WARMUP: usize = 3;
const RUNS: usize = 30;

type Times = BTreeMap<&'static str, Vec<f64>>;
type Hashes = BTreeMap<&'static str, String>;

#[derive(serde::Serialize)]
struct Stroke {
    rgb: u32,
    diameter: f32,
    points: Vec<[f32; 3]>,
}

struct Run {
    hashes: Hashes,
    crow: Vec<u8>,
    layers: usize,
}

fn main() -> Result<ExitCode, String> {
    let mut args = std::env::args_os().skip(1);
    let peer = args.next();
    if args.next().is_some() {
        return Err("Usage: parity_bench [WASM_REPORT.json]".into());
    }
    let report = bench(peer.as_deref().map(Path::new))?;
    println!("{report}");
    Ok(if report["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

struct Rng(u32);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x % n
    }
}

/// Wandering strokes with varying speed and pressure. Positions are in 1/16 px and
/// pressure in 1/1024, so every sample is exact in f32 on both runtimes.
fn strokes() -> Vec<Stroke> {
    let mut r = Rng(0x02f6_e2b1);
    let max = SIDE as i32 * 16;
    let mut list = Vec::new();
    for _ in 0..STROKES {
        let rgb = r.below(1 << 24);
        let diameter = 4 + r.below(45);
        let mut x = 2048 + r.below(max as u32 - 4096) as i32;
        let mut y = 2048 + r.below(max as u32 - 4096) as i32;
        let mut vx = r.below(129) as i32 - 64;
        let mut vy = r.below(129) as i32 - 64;
        let mut p = r.below(1025) as i32;
        let mut points = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            vx = (vx + r.below(33) as i32 - 16).clamp(-96, 96);
            vy = (vy + r.below(33) as i32 - 16).clamp(-96, 96);
            x += vx;
            if !(0..=max).contains(&x) {
                vx = -vx;
                x = x.clamp(0, max);
            }
            y += vy;
            if !(0..=max).contains(&y) {
                vy = -vy;
                y = y.clamp(0, max);
            }
            p = (p + r.below(129) as i32 - 64).clamp(0, 1024);
            points.push([x as f32 / 16., y as f32 / 16., p as f32 / 1024.]);
        }
        list.push(Stroke {
            rgb,
            diameter: diameter as f32,
            points,
        });
    }
    list
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn lap(times: &mut Times, stage: &'static str, start: Instant) {
    let ms = start.elapsed().as_secs_f64() * 1e3;
    times.entry(stage).or_default().push(ms);
}

/// One timed pass from the seed. Hashing happens outside the timed calls.
fn run(seed: &[u8], strokes: &[Stroke], times: &mut Times) -> Result<Run, String> {
    let mut d = Drawing::decode(seed)?;
    let mut hashes = Hashes::new();
    for (i, s) in strokes.iter().enumerate() {
        let last = i + 1 == strokes.len();
        d.set_brush(s.rgb, s.diameter)?;
        let [x, y, p] = s.points[0];
        let t = Instant::now();
        d.begin(x, y, p);
        for &[x, y, p] in &s.points[1..] {
            d.push(x, y, p);
        }
        lap(times, "input", t);
        if last {
            hashes.insert("input", sha(d.pixels()));
        }
        let t = Instant::now();
        let committed = d.end();
        lap(times, "commit", t);
        if !committed {
            return Err(format!("Stroke {i} was rejected"));
        }
        let t = Instant::now();
        let rgba = black_box(d.pixels().to_vec());
        lap(times, "rgba", t);
        if last {
            hashes.insert("commit", sha(&rgba));
        }
    }
    for (stage, undo) in [("undo", true), ("redo", false)] {
        for _ in 0..UNDOS {
            let t = Instant::now();
            let done = if undo { d.undo() } else { d.redo() };
            lap(times, stage, t);
            if !done {
                return Err(format!("{stage} had nothing to apply"));
            }
        }
        hashes.insert(stage, sha(d.pixels()));
    }
    let t = Instant::now();
    let crow = d.encode()?;
    lap(times, "save", t);
    let t = Instant::now();
    let back = Drawing::decode(&crow)?;
    lap(times, "reopen", t);
    hashes.insert("reopen", sha(back.pixels()));
    Ok(Run {
        hashes,
        crow,
        layers: back.layer_count(),
    })
}

/// Nearest-rank percentiles. With few samples p99 is the maximum.
fn summary(mut v: Vec<f64>) -> Value {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((q * v.len() as f64).ceil() as usize).max(1) - 1];
    json!({"n": v.len(), "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "max": v[v.len() - 1]})
}

fn clock_resolution_ms() -> f64 {
    let smallest = (0..1000)
        .map(|_| {
            let a = Instant::now();
            loop {
                let d = a.elapsed();
                if d > Duration::ZERO {
                    break d;
                }
            }
        })
        .min()
        .unwrap();
    smallest.as_secs_f64() * 1e3
}

fn bench(peer: Option<&Path>) -> Result<Value, String> {
    let seed = Drawing::new(SIDE, SIDE)?.encode()?;
    let strokes = strokes();
    let mut times = Times::new();
    let mut first: Option<Hashes> = None;
    let mut deterministic = true;
    let mut last = None;
    for i in 0..WARMUP + RUNS {
        let mut discard = Times::new();
        let sink = if i < WARMUP { &mut discard } else { &mut times };
        let r = run(&seed, &strokes, sink)?;
        deterministic &= first.get_or_insert_with(|| r.hashes.clone()) == &r.hashes;
        last = Some(r);
    }
    let last = last.unwrap();
    let hashes = last.hashes;
    let mut checks = BTreeMap::from([
        ("deterministic", deterministic),
        ("previewMatchesCommit", hashes["input"] == hashes["commit"]),
        ("undoChangedPixels", hashes["undo"] != hashes["commit"]),
        ("redoRestoresCommit", hashes["redo"] == hashes["commit"]),
        ("reopenMatchesCommit", hashes["reopen"] == hashes["commit"]),
        ("reopenKeepsLayers", last.layers == STROKES),
    ]);
    if let Some(path) = peer {
        if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > 1024 * 1024 {
            return Err("WASM report exceeds 1 MiB".into());
        }
        let text = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let peer: Value =
            serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let matches = hashes
            .iter()
            .all(|(k, v)| peer["hashes"][*k].as_str() == Some(v.as_str()));
        checks.insert("peerHashesMatch", matches);
        let reopened = peer["crow"]
            .as_str()
            .and_then(|s| STANDARD.decode(s).ok())
            .and_then(|bytes| Drawing::decode(&bytes).ok());
        checks.insert(
            "peerCrowReopens",
            reopened
                .is_some_and(|d| d.layer_count() == STROKES && sha(d.pixels()) == hashes["commit"]),
        );
    }
    let ok = checks.values().all(|&c| c);
    let timings: BTreeMap<_, _> = times.into_iter().map(|(k, v)| (k, summary(v))).collect();
    Ok(json!({
        "runtime": "native",
        "environment": format!("{}-{} {}", std::env::consts::ARCH, std::env::consts::OS,
            if cfg!(debug_assertions) { "debug" } else { "release" }),
        "scope": "Wall time for engine calls, excluding display and event delivery",
        "input": {"seed":STANDARD.encode(seed), "paths":strokes},
        "workload": {"canvas": SIDE, "strokes": STROKES, "samplesPerStroke": SAMPLES,
            "undos": UNDOS, "warmup": WARMUP, "runs": RUNS},
        "clockResolutionMs": clock_resolution_ms(),
        "timingsMs": timings,
        "hashes": hashes,
        "checks": checks,
        "ok": ok,
        "crow": STANDARD.encode(&last.crow),
    }))
}
