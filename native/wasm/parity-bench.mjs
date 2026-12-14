// Both runtimes receive identical coordinates and pressure values from the native report.
const STAGES = ['input', 'commit', 'rgba', 'undo', 'redo', 'save', 'reopen']
async function sha(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
  return Array.from(digest, (b) => b.toString(16).padStart(2, '0')).join('')
}

const toBase64 = (bytes) => {
  let s = ''
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(s)
}
const fromBase64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0))

// One timed pass from the seed. Hashing happens outside the timed calls.
async function run(Ink, seed, list, undos, times) {
  const ink = new Ink(seed)
  const hashes = {}
  try {
    for (let i = 0; i < list.length; i++) {
      const { rgb, diameter, points: f } = list[i]
      const last = i === list.length - 1
      ink.set_brush(rgb, diameter)
      let t = performance.now()
      ink.begin(f[0], f[1], f[2])
      for (let k = 3; k < f.length; k += 3) ink.push(f[k], f[k + 1], f[k + 2])
      times.input.push(performance.now() - t)
      if (last) hashes.input = await sha(ink.pixels())
      t = performance.now()
      const committed = ink.end()
      times.commit.push(performance.now() - t)
      if (!committed) throw new Error(`Stroke ${i} was rejected`)
      t = performance.now()
      const rgba = ink.pixels()
      times.rgba.push(performance.now() - t)
      if (last) hashes.commit = await sha(rgba)
    }
    for (const stage of ['undo', 'redo']) {
      for (let k = 0; k < undos; k++) {
        const t = performance.now()
        const done = ink[stage]()
        times[stage].push(performance.now() - t)
        if (!done) throw new Error(`${stage} had nothing to apply`)
      }
      hashes[stage] = await sha(ink.pixels())
    }
    let t = performance.now()
    const crow = ink.save()
    times.save.push(performance.now() - t)
    t = performance.now()
    const back = new Ink(crow)
    times.reopen.push(performance.now() - t)
    try {
      hashes.reopen = await sha(back.pixels())
      return { hashes, crow, layers: back.layer_count() }
    } finally {
      back.free()
    }
  } finally {
    ink.free()
  }
}

// Nearest-rank percentiles. With few samples p99 is the maximum.
function summary(values) {
  const v = Float64Array.from(values).sort()
  const at = (q) => v[Math.max(1, Math.ceil(q * v.length)) - 1]
  return { n: v.length, p50: at(0.5), p95: at(0.95), p99: at(0.99), max: v[v.length - 1] }
}

function clockResolutionMs() {
  let smallest = Infinity
  for (let i = 0; i < 1000; i++) {
    const a = performance.now()
    let b
    while ((b = performance.now()) === a);
    smallest = Math.min(smallest, b - a)
  }
  return smallest
}

export async function runParityBench(Ink, peer) {
  if (!peer.ok || peer.runtime !== 'native') throw new Error('Expected a passing native report')
  const { strokes, undos, warmup, runs } = peer.workload
  const seed = fromBase64(peer.input.seed)
  const list = peer.input.paths.map(({ rgb, diameter, points }) => ({
    rgb,
    diameter,
    points: Float32Array.from(points.flat()),
  }))
  const fresh = () => Object.fromEntries(STAGES.map((s) => [s, []]))
  const times = fresh()
  let first
  let last
  let deterministic = true
  for (let i = 0; i < warmup + runs; i++) {
    last = await run(Ink, seed, list, undos, i < warmup ? fresh() : times)
    first ??= last.hashes
    deterministic &&= Object.keys(first).every((k) => first[k] === last.hashes[k])
  }
  const hashes = last.hashes
  const checks = {
    deterministic,
    previewMatchesCommit: hashes.input === hashes.commit,
    undoChangedPixels: hashes.undo !== hashes.commit,
    redoRestoresCommit: hashes.redo === hashes.commit,
    reopenMatchesCommit: hashes.reopen === hashes.commit,
    reopenKeepsLayers: last.layers === strokes,
  }
  checks.peerHashesMatch = Object.keys(hashes).every((k) => peer.hashes[k] === hashes[k])
  const other = new Ink(fromBase64(peer.crow))
  try {
    checks.peerCrowReopens = other.layer_count() === strokes && (await sha(other.pixels())) === hashes.commit
  } finally {
    other.free()
  }
  return {
    runtime: 'wasm',
    environment: globalThis.navigator?.userAgent ?? 'unknown',
    scope: peer.scope,
    workload: peer.workload,
    clockResolutionMs: clockResolutionMs(),
    timingsMs: Object.fromEntries(STAGES.map((s) => [s, summary(times[s])])),
    hashes,
    checks,
    ok: Object.values(checks).every(Boolean),
    crow: toBase64(last.crow),
  }
}
