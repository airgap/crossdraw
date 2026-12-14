// bun wasm/check-region.mjs <pkg>/crossdraw_wasm.js [path/to/paint-region.ts]
import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { deflateSync, inflateSync } from 'node:zlib'

assert.ok(globalThis.Bun, 'Run this check with bun')
const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })

// The web source is transpiled as it stands, so a change to the bucket shows up here.
// Only floodRegion is taken: the module's other imports need the app's aliases.
const webPath = process.argv[3] ?? new URL('../../src/tools/paint-region.ts', import.meta.url)
const web = readFileSync(webPath, 'utf8')
const start = web.indexOf('export function floodRegion(')
assert.ok(start >= 0, 'floodRegion is missing from paint-region.ts')
const end = web.indexOf('\nexport ', start + 1)
const js = new Bun.Transpiler({ loader: 'ts' }).transformSync(web.slice(start, end < 0 ? undefined : end))
const floodRegion = new Function(`${js.replace(/\bexport\s+(?=function\b)/, '')}\nreturn floodRegion`)()

const fixture = readFileSync(new URL('../fixtures/pressure.crow', import.meta.url))
const ink = new Ink(fixture)
while (ink.layer_count()) ink.delete_layer(0)
const W = ink.width
const H = ink.height

const crcTable = Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
  return n >>> 0
})
const crc32 = (bytes) => {
  let c = ~0
  for (const b of bytes) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8)
  return ~c >>> 0
}
const chunk = (type, data) => {
  const out = Buffer.alloc(12 + data.length)
  out.writeUInt32BE(data.length, 0)
  out.write(type, 4, 'latin1')
  out.set(data, 8)
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length)
  return out
}
// paste_png keeps every RGBA byte, so the fixture can hold color under zero alpha,
// which no brush can leave behind.
const encodePng = (width, height, rgba) => {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, 6, 0, 0, 0], 8)
  const stride = width * 4
  const rows = Buffer.alloc((stride + 1) * height)
  for (let y = 0; y < height; y++) rows.set(rgba.subarray(y * stride, (y + 1) * stride), y * (stride + 1) + 1)
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(rows)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}
// transparent_png encodes the composite the visible fill samples, so decoding it gives
// the web function the same input without restating the engine's blending.
const decodePng = (bytes) => {
  const png = Buffer.from(bytes)
  let at = 8
  let header
  const data = []
  while (at < png.length) {
    const size = png.readUInt32BE(at)
    const type = png.toString('latin1', at + 4, at + 8)
    if (type === 'IHDR') header = png.subarray(at + 8, at + 8 + size)
    if (type === 'IDAT') data.push(png.subarray(at + 8, at + 8 + size))
    at += 12 + size
  }
  const width = header.readUInt32BE(0)
  const height = header.readUInt32BE(4)
  assert.deepEqual([...header.subarray(8, 13)], [8, 6, 0, 0, 0], 'composite PNG is 8-bit RGBA')
  const raw = inflateSync(Buffer.concat(data))
  const stride = width * 4
  const out = new Uint8Array(stride * height)
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)]
    assert.ok(filter <= 4, `PNG filter ${filter}`)
    const line = raw.subarray(y * (stride + 1) + 1, (y + 1) * (stride + 1))
    for (let i = 0; i < stride; i++) {
      const left = i >= 4 ? out[y * stride + i - 4] : 0
      const up = y ? out[(y - 1) * stride + i] : 0
      const corner = i >= 4 && y ? out[(y - 1) * stride + i - 4] : 0
      const p = left + up - corner
      const [pa, pb, pc] = [Math.abs(p - left), Math.abs(p - up), Math.abs(p - corner)]
      const paeth = pa <= pb && pa <= pc ? left : pb <= pc ? up : corner
      out[y * stride + i] = line[i] + [0, left, up, (left + up) >> 1, paeth][filter]
    }
  }
  return { width, height, out }
}
const composite = () => {
  const { width, height, out } = decodePng(ink.transparent_png())
  assert.deepEqual([width, height], [W, H])
  return out
}

// Pixels are checked whole, but a failure names the first difference instead of 4 MB.
const sameBytes = (actual, expected, label) => {
  assert.equal(actual.length, expected.length, label)
  if (Buffer.compare(actual, expected) === 0) return
  let first = -1
  let count = 0
  for (let i = 0; i < expected.length; i += 4) {
    if ([0, 1, 2, 3].some((c) => actual[i + c] !== expected[i + c])) {
      count++
      if (first < 0) first = i
    }
  }
  const px = (a) => [...a.subarray(first, first + 4)].join(',')
  const p = first / 4
  assert.fail(`${label}: ${count} pixels differ, first (${p % W}, ${Math.floor(p / W)}) got ${px(actual)} expected ${px(expected)}`)
}

// 40 x 24 line art in the top-left corner: a two-pixel box whose walls break for 1, 2, 3
// and 4 pixels, an antialiased fringe, faint red beside faint blue, an opaque island,
// and a different stored color under every transparent pixel.
const AW = 40
const AH = 24
const hidden = (x, y) => [(x * 37 + y * 11 + 5) & 255, (x * 91 + y * 7 + 9) & 255, (x * 53 + y * 29 + 3) & 255, 0]
const art = new Uint8Array(AW * AH * 4)
const put = (x, y, rgba) => art.set(rgba, 4 * (y * AW + x))
for (let y = 0; y < AH; y++) for (let x = 0; x < AW; x++) put(x, y, hidden(x, y))
const black = [0, 0, 0, 255]
for (let x = 4; x <= 35; x++) for (const y of [3, 4, 19, 20]) put(x, y, black)
for (let y = 3; y <= 20; y++) for (const x of [4, 5, 34, 35]) put(x, y, black)
for (const y of [3, 4]) put(10, y, hidden(10, y))
for (const y of [19, 20]) for (const x of [20, 21]) put(x, y, hidden(x, y))
for (let y = 8; y <= 10; y++) for (const x of [4, 5]) put(x, y, hidden(x, y))
for (let y = 12; y <= 15; y++) for (const x of [34, 35]) put(x, y, hidden(x, y))
for (let x = 12; x <= 30; x++) {
  put(x, 5, [40, 40, 40, 100])
  put(x, 6, [40, 40, 40, 30])
}
put(24, 9, [255, 0, 0, 12])
put(24, 10, [255, 0, 0, 12])
put(25, 9, [0, 0, 255, 12])
for (const [x, y] of [[28, 14], [29, 14], [28, 15], [29, 15]]) put(x, y, [32, 32, 208, 255])

const layer = ink.paste_png(encodePng(AW, AH, art))
const base = ink.layer_pixels(layer)
const pasted = new Uint8Array(W * H * 4)
for (let y = 0; y < AH; y++) pasted.set(art.subarray(y * AW * 4, (y + 1) * AW * 4), y * W * 4)
sameBytes(base, pasted, 'pasted line art')
ink.set_brush(0x000000, 3)
// A wall only the visible fill sees, which also makes the composite differ from the layer.
const line = ink.add_shape('line', Float32Array.of(20.5, 0, 20.5, 30))
ink.set_brush(0xd02020, 10)

const at = ([x, y]) => y * W + x
const inside = [15, 12]
const faint = [24, 9]
const seeds = [
  ['inside', inside],
  ['outside', [W - 1, H - 1]],
  ['wall', [4, 5]],
  ['faint', faint],
]
const region = (image, [x, y], t, gap, expand) => floodRegion({ data: image, width: W, height: H }, x, y, t, gap, expand)
const count = (mask) => mask.reduce((n, v) => n + (v ? 1 : 0), 0)

// The fixture must exercise each rule, or parity below could pass on a trivial region.
for (const gap of [0, 1, 2, 3, 4, 5]) {
  const leak = region(base, inside, 0, gap, 0)[at([W - 1, H - 1])] === 255
  assert.equal(leak, gap < 4, `gap ${gap} closes the four-pixel break`)
}
const tight = region(base, inside, 0, 4, 0)
const grown = region(base, inside, 0, 4, 2)
assert.ok(count(grown) > count(tight) && tight.every((v, i) => !v || grown[i]), 'expand grows the region')
assert.equal(grown[at([W - 1, H - 1])], 0, 'expand never crosses into the unreached outside')
assert.notDeepEqual(hidden(15, 12).slice(0, 3), hidden(16, 12).slice(0, 3))
assert.ok(tight[at([15, 12])] && tight[at([16, 12])], 'transparent pixels match whatever RGB they store')
assert.equal(count(region(base, faint, 11, 0, 0)), 2, 'faint blue is 12 * 255 from faint red')
assert.equal(region(base, faint, 12, 0, 0)[at([25, 9])], 255, 'tolerance bound is inclusive')

const red = [0xd0, 0x20, 0x20]
const solid = [false, 0, 1, false]
// At full opacity every mode writes exact bytes, so no float rounding is restated here.
const styles = [
  ['solid', solid, () => [...red, 255]],
  ['alpha lock', [false, 0, 1, true], (p) => (p[3] ? [...red, p[3]] : p)],
  ['erase', [true, 0, 1, false], () => [0, 0, 0, 0]],
]
const painted = (before, mask, paint) => {
  const out = before.slice()
  for (let i = 0; i < mask.length; i++) if (mask[i]) out.set(paint(before.subarray(4 * i, 4 * i + 4)), 4 * i)
  return out
}
const settings = [...[0, 2, 4].flatMap((gap) => [0, 2].map((expand) => [gap, expand])), [255, 255]]

let cases = 0
const parity = (label, visible, tolerances) => {
  const before = ink.layer_pixels(layer)
  const reference = visible ? composite() : before
  if (visible) assert.notEqual(Buffer.compare(reference, before), 0, `${label} composite differs from the layer`)
  for (const [name, seed] of seeds) {
    for (const t of tolerances) {
      for (const [gap, expand] of settings) {
        const mask = region(reference, seed, t, gap, expand)
        // Solid paint shows every region pixel; the other mode rotates through the cases.
        for (const [mode, options, paint] of [styles[0], styles[1 + (cases % 2)]]) {
          const tag = `${label}: ${name} seed, tolerance ${t}, gap ${gap}, expand ${expand}, ${mode}`
          const expected = painted(before, mask, paint)
          ink.fill_region(layer, seed[0], seed[1], visible, t, gap, expand, ...options)
          sameBytes(ink.layer_pixels(layer), expected, tag)
          if (Buffer.compare(expected, before) !== 0) {
            assert.ok(ink.undo(), tag)
            sameBytes(ink.layer_pixels(layer), before, `${tag}, undone`)
          }
        }
        cases++
      }
    }
  }
  if (visible) sameBytes(composite(), reference, `${label}, composite restored`)
}
parity('layer', false, [0, 11, 12, 128])
parity('visible', true, [0, 12, 128])
ink.set_layer_style(layer, 0.6, 'normal')
parity('visible at 60% layer opacity', true, [0, 12, 128])
ink.set_layer_style(layer, 1, 'normal')
console.log(`fill_region matches the web floodRegion in ${cases} gap, expand and tolerance cases`)

// With no gap or expand the bridge is the older tolerant fills.
const sameAs = (fill, visible, t) => {
  fill()
  const old = ink.layer_pixels(layer)
  assert.ok(ink.undo())
  ink.fill_region(layer, ...inside, visible, t, 0, 0, ...solid)
  sameBytes(ink.layer_pixels(layer), old, `visible ${visible}, tolerance ${t}`)
  assert.ok(ink.undo())
}
sameAs(() => ink.fill_raster(layer, ...inside, ...solid), false, 0)
for (const t of [0, 24]) {
  sameAs(() => ink.fill_raster_within(layer, ...inside, t, ...solid), false, t)
  sameAs(() => ink.fill_visible_within(layer, ...inside, t, ...solid), true, t)
}

const good = [layer, ...inside, false, 24, 2, 1, ...solid]
const fill = (...args) => ink.fill_region(...args)
// Toggling may record history, so it runs before the redo check below.
ink.toggle_layer(layer)
assert.throws(() => fill(...good))
ink.toggle_layer(layer)
fill(...good)
const filled = ink.layer_pixels(layer)
assert.ok(ink.undo())
for (const v of [undefined, null, false, '0', NaN, Infinity, -1, 0.5, 2 ** 32]) {
  for (const slot of [0, 1, 2]) assert.throws(() => fill(...good.with(slot, v)))
}
for (const v of [undefined, null, 0, 1, 'true', 'false']) {
  assert.throws(() => fill(...good.with(3, v)), /visible/)
}
for (const [slot, name] of [[4, 'tolerance'], [5, 'gap'], [6, 'expand']]) {
  for (const v of [undefined, null, false, true, '1', '0', NaN, Infinity, -1, -0.5, 0.5, 254.5, 256, 2 ** 32]) {
    assert.throws(() => fill(...good.with(slot, v)), new RegExp(name), `${name} ${String(v)}`)
  }
}
for (const [slot, values] of [
  [7, [undefined, null, 0, 'false']],
  [8, [undefined, null, '0', NaN, -0.1, 1.1]],
  [9, [undefined, null, '1', NaN, -0.1, 1.1]],
  [10, [undefined, null, 1, 'true']],
]) {
  for (const v of values) assert.throws(() => fill(...good.with(slot, v)))
}
assert.throws(() => fill(...good.with(1, W)))
assert.throws(() => fill(...good.with(2, H)))
assert.throws(() => fill(...good.with(0, line)))
assert.throws(() => fill(...good.with(0, ink.layer_count())))
ink.begin_raster(layer, 10, 10, 1, ...solid)
assert.throws(() => fill(...good))
ink.cancel()
sameBytes(ink.layer_pixels(layer), base, 'rejected calls')
// A rejected call that touched history would have cleared the redo stack.
assert.ok(ink.redo())
sameBytes(ink.layer_pixels(layer), filled, 'redo after rejected calls')
ink.free()
console.log('fill_region refuses coerced flags and bytes, and leaves pixels and redo intact')
