import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
const { memory } = await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/shapes.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(fixture).buffer)
const id = document.artboards[0].layers[0].imageChunkId
const { width, height } = chunks[id]
assert.ok(width >= 64 && height >= 64)
// Opaque position-coded pixels expose any misplaced, blended or missed pixel, and make
// source-over equal to replacement so expected moves need no blending.
const data = new Uint8ClampedArray(width * height * 4)
for (let i = 0; i < data.length; i += 4) {
  const x = (i / 4) % width
  const y = Math.floor(i / 4 / width)
  data.set([x & 255, y & 255, (x * 7 + y * 13) & 255, 255], i)
}
const base = new Uint8Array(data.buffer)
const encode = (doc, planes) => new Uint8Array(encodeDocument(doc, (k) => planes[k]))
const ink = new Ink(encode(document, { ...chunks, [id]: { width, height, data } }))
assert.deepEqual(ink.layer_pixels(0), base)

const spot = (x, y) => 4 * (y * width + x)
const px = (image, x, y) => image.subarray(spot(x, y), spot(x, y) + 4)
// Pixel centers the triangle encloses by the half-open rule, bounded by [8, 8, 31, 31].
const triangle = [8, 8, 40, 8, 8, 40]
const each = (f) => {
  for (let y = 8; y < 39; y++) for (let x = 8; x + y <= 46; x++) f(x, y)
}
const clipOf = (image) => {
  const clip = new Uint8Array(31 * 31 * 4)
  each((x, y) => clip.set(px(image, x, y), 4 * ((y - 8) * 31 + x - 8)))
  return clip
}
const clip = clipOf(base)
const lifted = base.slice()
each((x, y) => lifted.fill(0, spot(x, y), spot(x, y) + 4))
const moved = (dx, dy) => {
  const out = lifted.slice()
  each((x, y) => out.set(px(base, x, y), spot(x + dx, y + dy)))
  return out
}
const take = (result) => {
  const out = { rect: [...result.rect], rgba: result.rgba }
  result.free()
  return out
}
const reopen = (source) => {
  const back = parseDocument(source.save().buffer)
  assert.deepEqual(new Uint8Array(back.chunks[id].data), source.layer_pixels(0))
  const copy = new Ink(encode(back.document, back.chunks))
  assert.deepEqual(copy.layer_pixels(0), source.layer_pixels(0))
  assert.deepEqual(copy.pixels(), source.pixels())
  return copy
}
// Repeated vertices add zero-length edges, so they change the count but not the region.
const padded = (n) => [...triangle, ...Array.from({ length: n - 3 }, () => [8, 40]).flat()]

const screen = ink.pixels()
assert.deepEqual(take(ink.copy_lasso(0, triangle)), { rect: [8, 8, 31, 31], rgba: clip })
assert.deepEqual(take(ink.copy_lasso(0, Float64Array.from(padded(2048)))).rgba, clip)
assert.deepEqual(take(ink.copy_lasso(0, Float32Array.from(triangle))), { rect: [8, 8, 31, 31], rgba: clip })
const corners = [0, 0, width, 0, width, height, 0, height]
assert.deepEqual(take(ink.copy_lasso(0, corners)), { rect: [0, 0, width, height], rgba: base })

assert.deepEqual(take(ink.cut_lasso(0, triangle, false)), { rect: [8, 8, 31, 31], rgba: clip })
assert.deepEqual(ink.layer_pixels(0), lifted)
const cutScreen = ink.pixels()
assert.notDeepEqual(cutScreen, screen)
const afterCut = reopen(ink)
assert.deepEqual(take(afterCut.copy_lasso(0, triangle)).rgba, new Uint8Array(clip.length))
afterCut.free()
assert.ok(ink.undo())
assert.deepEqual(ink.layer_pixels(0), base)
assert.deepEqual(ink.pixels(), screen)
assert.ok(ink.redo())
assert.deepEqual(ink.layer_pixels(0), lifted)
assert.deepEqual(ink.pixels(), cutScreen)
assert.ok(ink.undo())
console.log('Lasso copy, cut, exact Undo/Redo and browser reopen passed')

const invalid = [undefined, null, false, '0', NaN, Infinity, -1, 0.5, 2 ** 32]
for (const index of invalid) {
  assert.throws(() => ink.copy_lasso(index, triangle), /layer index/)
  assert.throws(() => ink.cut_lasso(index, triangle, false), /layer index/)
  assert.throws(() => ink.move_lasso(index, triangle, 1, 0, false), /layer index/)
}
const missing = ink.layer_count()
assert.throws(() => ink.copy_lasso(missing, triangle), /existing ink layer/)
assert.throws(() => ink.cut_lasso(missing, triangle, false), /existing ink layer/)
assert.throws(() => ink.move_lasso(missing, triangle, 1, 0, false), /existing ink layer/)
const coordinates = [
  triangle.slice(0, 5),
  '8,8,40,8,8,40',
  [[8, 8], [40, 8], [8, 40]],
  ...['8', null, undefined, true, 8n, NaN, Infinity, -1, -1e-9].map((v) => triangle.with(0, v)),
  triangle.with(2, width + 1e-9),
  triangle.with(5, height + 0.5),
  // Only real arrays and float typed arrays are read, never array-likes or integer views.
  { ...triangle, length: 6 },
  Int32Array.from(triangle),
  Uint8Array.from(triangle),
  Float64Array.from(triangle).buffer,
  new DataView(Float64Array.from(triangle).buffer),
  new Array(2 ** 32 - 1),
  // A throwing trap or getter must become the refusal, not escape and leave the Ink borrowed.
  new Proxy(triangle, { get: () => assert.fail('trap') }),
  Object.defineProperty([...triangle], 0, { get: () => assert.fail('getter') }),
]
const shapes = [[], triangle.slice(0, 4), [8, 8, 20, 8, 40, 8], padded(2049), null, undefined, {}]
for (const [lists, reason] of [[coordinates, /lasso coordinate/], [shapes, /./]]) {
  for (const points of lists) {
    assert.throws(() => ink.copy_lasso(0, points), reason)
    assert.throws(() => ink.cut_lasso(0, points, false), reason)
    assert.throws(() => ink.move_lasso(0, points, 1, 0, false), reason)
  }
}
// Oversized lists are refused by length alone, before any element is copied into Wasm.
const reserved = memory.buffer.byteLength
for (const points of [padded(2049), new Array(2 ** 32 - 2), new Float32Array(2 ** 20), new Float64Array(4098)]) {
  assert.throws(() => ink.copy_lasso(0, points), /3 to 2048 points/)
  assert.throws(() => ink.cut_lasso(0, points, false), /3 to 2048 points/)
  assert.throws(() => ink.move_lasso(0, points, 1, 0, false), /3 to 2048 points/)
}
assert.equal(memory.buffer.byteLength, reserved)
assert.deepEqual(take(ink.copy_lasso(0, triangle)), { rect: [8, 8, 31, 31], rgba: clip })
for (const lock of [undefined, null, 0, 1, 'false', 'true']) {
  assert.throws(() => ink.cut_lasso(0, triangle, lock), /alpha_lock/)
  assert.throws(() => ink.move_lasso(0, triangle, 1, 0, lock), /alpha_lock/)
}
for (const offset of [undefined, null, false, '1', NaN, Infinity, 0.5, 2 ** 31, -(2 ** 31) - 1]) {
  assert.throws(() => ink.move_lasso(0, triangle, offset, 0, false), /pixel offset/)
  assert.throws(() => ink.move_lasso(0, triangle, 0, offset, false), /pixel offset/)
}
for (const [dx, dy] of [[width - 38, 0], [-9, 0], [0, height - 38], [0, -9], [-(2 ** 31), 0]]) {
  assert.throws(() => ink.move_lasso(0, triangle, dx, dy, false), /inside the canvas/)
}
assert.throws(() => ink.cut_lasso(0, triangle, true), /Alpha lock/)
assert.throws(() => ink.move_lasso(0, triangle, 1, 0, true), /Alpha lock/)
ink.move_lasso(0, triangle, 0, 0, true)
ink.begin(20, 20, 1)
assert.throws(() => ink.copy_lasso(0, triangle))
assert.throws(() => ink.cut_lasso(0, triangle, false))
assert.throws(() => ink.move_lasso(0, triangle, 1, 0, false))
ink.cancel()
assert.deepEqual(ink.layer_pixels(0), base)
// A refused or no-op edit that touched history would have cleared the redo stack.
assert.ok(ink.redo())
assert.deepEqual(ink.layer_pixels(0), lifted)
assert.ok(ink.undo())
console.log('Lasso index, coordinate, count, offset, alpha lock, edge and gesture refusals passed')

for (const [dx, dy] of [[5, 2], [-3, 4], [-8, -8], [width - 39, height - 39]]) {
  ink.move_lasso(0, triangle, dx, dy, false)
  const after = ink.layer_pixels(0)
  assert.deepEqual(after, moved(dx, dy), `${dx}, ${dy}`)
  const afterScreen = ink.pixels()
  reopen(ink).free()
  assert.ok(ink.undo())
  assert.deepEqual(ink.layer_pixels(0), base)
  assert.deepEqual(ink.pixels(), screen)
  assert.ok(ink.redo())
  assert.deepEqual(ink.layer_pixels(0), after)
  assert.deepEqual(ink.pixels(), afterScreen)
  assert.ok(ink.undo())
}
// The browser copy carries pixels but no history, so its own edit must undo to the reopened state.
ink.move_lasso(0, triangle, 5, 2, false)
const disk = reopen(ink)
disk.move_lasso(0, triangle.map((v, i) => v + (i % 2 ? 2 : 5)), -5, -2, false)
const returned = base.slice()
each((x, y) => returned.fill(0, spot(x + 5, y + 2), spot(x + 5, y + 2) + 4))
each((x, y) => returned.set(px(base, x, y), spot(x, y)))
assert.deepEqual(disk.layer_pixels(0), returned)
assert.ok(disk.undo())
assert.deepEqual(disk.layer_pixels(0), moved(5, 2))
assert.ok(disk.redo())
assert.deepEqual(disk.layer_pixels(0), returned)
reopen(disk).free()
disk.free()
assert.ok(ink.undo())
console.log('Overlapping and edge-touching lasso moves, Undo/Redo and reopened edits passed')

const vector = ink.add_shape('line', Float32Array.of(10, 10, 50, 50))
assert.equal(ink.is_raster(vector), false)
assert.deepEqual(take(ink.copy_lasso(vector, triangle)).rgba, clipOf(ink.layer_pixels(vector)))
assert.throws(() => ink.cut_lasso(vector, triangle, false), /visible paint layer/)
assert.throws(() => ink.move_lasso(vector, triangle, 1, 0, false), /visible paint layer/)
assert.ok(ink.undo())
ink.toggle_layer(0)
assert.deepEqual(take(ink.copy_lasso(0, triangle)).rgba, clip)
assert.throws(() => ink.cut_lasso(0, triangle, false), /visible paint layer/)
assert.throws(() => ink.move_lasso(0, triangle, 1, 0, false), /visible paint layer/)
assert.ok(ink.undo())
assert.equal(ink.layer_visible(0), true)
assert.deepEqual(ink.layer_pixels(0), base)
assert.deepEqual(ink.pixels(), screen)
ink.free()
console.log('Lasso copy reads vector and hidden layers while cut and move refuse them')
