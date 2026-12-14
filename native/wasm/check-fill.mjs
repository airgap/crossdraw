import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/pressure.crow', import.meta.url))
const fresh = () => {
  const ink = new Ink(fixture)
  while (ink.layer_count()) ink.delete_layer(0)
  return ink
}
const solid = [false, 0, 1, false]
const red = [208, 32, 32, 255]
const blue = [32, 32, 208, 255]
const invalid = [undefined, null, false, '0', NaN, Infinity, -1, 0.5, 2 ** 32]
const same = (a, b) => Buffer.compare(a, b) === 0

const paper = fresh()
const W = paper.width
const H = paper.height
// Every barrier here fades monotonically away from a solid core, so a fill seeded on its
// left covers exactly the pixels left of the core whose reference alpha is within tolerance.
const region = (ref, t, limit) => (i) => i % W < limit && ref[4 * i + 3] <= t
const recolor = (base, inside, ink) => {
  const out = base.slice()
  for (let i = 0; i < W * H; i++) if (inside(i)) out.set(ink(base.subarray(4 * i, 4 * i + 4)), 4 * i)
  return out
}
// Returns whether the fill recorded a step, since a no-op fill records none.
const step = (ink, index, fill, expected) => {
  const before = ink.layer_pixels(index)
  fill()
  assert.deepEqual(ink.layer_pixels(index), expected)
  if (same(before, expected)) return false
  assert.ok(ink.undo())
  assert.deepEqual(ink.layer_pixels(index), before)
  assert.ok(ink.redo())
  assert.deepEqual(ink.layer_pixels(index), expected)
  return true
}

const layer = paper.new_raster()
paper.set_brush(0x000000, 24)
paper.begin_raster(layer, 512, 0, 1, false, 1, 1, false)
paper.push(512, H, 1)
assert.ok(paper.end())
const wall = paper.layer_pixels(layer)
const left = (k) => (k >> 2) % W < 512 && k % 4 === 3
assert.ok(wall.some((a, k) => left(k) && a > 0 && a <= 128))
assert.ok(wall.some((a, k) => left(k) && a > 128 && a < 255))
paper.set_brush(0xd02020, 10)
for (const [options, ink] of [
  [solid, () => red],
  [[false, 0, 1, true], (p) => (p[3] ? [...red.slice(0, 3), p[3]] : p)],
  [[true, 0, 1, false], () => [0, 0, 0, 0]],
]) {
  const exact = recolor(wall, region(wall, 0, 512), ink)
  if (step(paper, layer, () => paper.fill_raster(layer, 10, 10, ...options), exact)) assert.ok(paper.undo())
  for (const t of [0, 128]) {
    const expected = recolor(wall, region(wall, t, 512), ink)
    if (step(paper, layer, () => paper.fill_raster_within(layer, 10, 10, t, ...options), expected)) {
      assert.ok(paper.undo())
    }
  }
}
const loose = recolor(wall, region(wall, 128, 512), () => red)
paper.fill_raster_within(layer, 10, 10, 128, ...solid)
assert.deepEqual(paper.layer_pixels(layer), loose)
assert.ok(paper.undo())

for (const name of ['fill_raster_within', 'fill_visible_within']) {
  const fill = (...args) => paper[name](...args)
  for (const v of invalid) {
    assert.throws(() => fill(v, 10, 10, 0, ...solid))
    assert.throws(() => fill(layer, v, 10, 0, ...solid))
    assert.throws(() => fill(layer, 10, v, 0, ...solid))
  }
  for (const t of [...invalid, true, '128', 128.5, 256]) {
    assert.throws(() => fill(layer, 10, 10, t, ...solid), /tolerance/)
  }
  for (const [slot, values] of [
    [0, [undefined, null, 0, 'false']],
    [1, [undefined, null, '0', NaN, -0.1, 1.1]],
    [2, [undefined, null, '1', NaN, -0.1, 1.1]],
    [3, [undefined, null, 1, 'true']],
  ]) {
    for (const v of values) assert.throws(() => fill(layer, 10, 10, 0, ...solid.with(slot, v)))
  }
  assert.throws(() => fill(layer, W, 10, 0, ...solid))
  assert.throws(() => fill(layer, 10, H, 0, ...solid))
  assert.throws(() => fill(layer + 1, 10, 10, 0, ...solid))
  paper.begin_raster(layer, 10, 10, 1, ...solid)
  assert.throws(() => fill(layer, 600, 10, 0, ...solid))
  paper.cancel()
}
assert.deepEqual(paper.layer_pixels(layer), wall)
// A rejected call that touched history would have cleared the redo stack.
assert.ok(paper.redo())
assert.deepEqual(paper.layer_pixels(layer), loose)

const reopened = new Ink(paper.save())
paper.free()
assert.deepEqual(reopened.layer_pixels(layer), loose)
reopened.set_brush(0x2020d0, 10)
// The opaque red seed differs from black by more than the threshold.
const refill = (x, t) => () => reopened.fill_raster_within(layer, x, 10, t, ...solid)
step(reopened, layer, refill(10, 128), recolor(loose, region(wall, 128, 512), () => blue))
step(reopened, layer, refill(1000, 255), recolor(loose, () => true, () => blue))
assert.ok(reopened.undo())
assert.ok(reopened.undo())
assert.deepEqual(reopened.layer_pixels(layer), loose)
reopened.free()
console.log('Tolerant raster fill matches exact fill at zero, absorbs antialiased alpha, keeps color edges and history')

const board = fresh()
const color = board.new_raster()
const empty = board.layer_pixels(color)
board.set_brush(0x000000, 6)
// The fractional x leaves a faint left fringe and a solid core on every row.
const black = board.add_shape('line', Float32Array.of(512.9, 0, 512.9, H))
const blackInk = board.layer_pixels(black)
board.set_brush(0xd02020, 10)
const bucket = (t) => recolor(empty, region(blackInk, t, 512), () => red)
assert.notDeepEqual(bucket(128), bucket(0))
assert.ok(step(board, color, () => board.fill_visible(color, 80, 80, ...solid), bucket(0)))
assert.ok(board.undo())
for (const t of [0, 128]) {
  assert.ok(step(board, color, () => board.fill_visible_within(color, 80, 80, t, ...solid), bucket(t)))
  assert.ok(board.undo())
}
board.fill_visible_within(color, 80, 80, 128, ...solid)
const shown = board.pixels()
const copy = new Ink(board.save())
assert.deepEqual(copy.layer_pixels(color), bucket(128))
assert.deepEqual(copy.pixels(), shown)
copy.free()
assert.ok(board.undo())
assert.deepEqual(board.layer_pixels(color), empty)
assert.throws(() => board.fill_visible_within(black, 80, 80, 0, ...solid))
board.begin(24, 100, 1)
assert.throws(() => board.fill_visible_within(color, 80, 80, 0, ...solid))
board.cancel()

board.set_brush(0xffffff, 6)
const white = board.add_shape('line', Float32Array.of(256.9, 0, 256.9, H))
const whiteInk = board.layer_pixels(white)
board.set_brush(0xd02020, 10)
// The exact fill samples over the white board, where white ink is invisible.
assert.ok(step(board, color, () => board.fill_visible(color, 80, 80, ...solid), bucket(0)))
assert.ok(board.undo())
// The alpha-weighted distance from transparency equals the white fringe alpha.
const fenced = recolor(empty, region(whiteInk, 128, 256), () => red)
assert.notDeepEqual(fenced, recolor(empty, region(whiteInk, 0, 256), () => red))
assert.ok(step(board, color, () => board.fill_visible_within(color, 80, 80, 128, ...solid), fenced))
assert.ok(board.undo())
board.toggle_layer(white)
assert.ok(step(board, color, () => board.fill_visible_within(color, 80, 80, 128, ...solid), bucket(128)))
board.free()
console.log('Composite tolerant fill skips hidden layers, separates white ink from the board, and reopens exactly')
