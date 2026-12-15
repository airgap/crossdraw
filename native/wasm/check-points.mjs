import assert from 'node:assert/strict'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/pressure.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(fixture).buffer)
const importedWidth = Math.fround(0.363)
const path = document.artboards[0].layers[0]
path.stroke.widthProfile[1][1] = importedWidth
const dragged = new Ink(new Uint8Array(encodeDocument(document, (id) => chunks[id])))
const start = dragged.revision()
const firstPixels = dragged.pixels()
const [x, y] = dragged.layer_point(0, 1)
dragged.move_point_xy(0, 1, x, y)
assert.equal(dragged.revision(), start)
dragged.move_point_xy(0, 1, x, 300.75)
const edited = parseDocument(dragged.save().buffer).document.artboards[0].layers[0]
assert.equal(edited.stroke.widthProfile[1][1], importedWidth)
assert.deepEqual(edited.paths[0].segments[1], { type: 'line', x, y: 300.75 })
const afterMove = dragged.revision()
assert.ok(afterMove > start)
assert.ok(dragged.undo())
const afterUndo = dragged.revision()
assert.ok(afterUndo > afterMove)
assert.deepEqual(dragged.pixels(), firstPixels)
assert.deepEqual(parseDocument(dragged.save().buffer).document.artboards[0].layers[0], path)
for (const bad of [undefined, null, '0', NaN, Infinity, -1, 2 ** 32]) {
  assert.throws(() => dragged.move_point_xy(0, 1, bad, 0))
  assert.throws(() => dragged.move_point_xy(0, bad, 0, 0))
}
assert.equal(dragged.revision(), afterUndo)
assert.ok(dragged.redo())
assert.deepEqual(parseDocument(dragged.save().buffer).document.artboards[0].layers[0], edited)
dragged.free()
const ink = new Ink(fixture)
const layer = ink.layer_count()
ink.begin(2, 4, 0.2)
ink.push(9, 11, 0.75)
ink.push(18, 5, 1)
assert.ok(ink.end())
const read = (d) => Array.from({ length: d.layer_point_count(layer) }, (_, i) => Array.from(d.layer_point(layer, i)))
function verify(expected) {
  const edited = ink.save()
  const copy = new Ink(edited)
  try {
    assert.deepEqual(read(copy), read(ink))
    assert.equal(copy.layer_id(layer), ink.layer_id(layer))
    assert.deepEqual(copy.png(), ink.png())
    assert.deepEqual(copy.svg(), ink.svg())
    const actual = read(copy)
    assert.equal(actual.length, expected.length)
    for (const [i, point] of expected.entries()) {
      assert.equal(actual[i].length, 3)
      for (let j = 0; j < 3; ++j) assert.ok(Math.abs(actual[i][j] - point[j]) < 1e-6)
    }
  } finally {
    copy.free()
  }
  return { points: read(ink), pixels: ink.pixels(), svg: ink.svg() }
}
const first = [
  [2, 4, 0.2],
  [9, 11, 0.75],
  [18, 5, 1],
]
const moved = [
  [2, 4, 0.2],
  [11, 15, 0],
  [18, 5, 1],
]
const added = [moved[0], [5, 7.25, 0.45], ...moved.slice(1)]
const final = [added[0], added[1], added[3]]
const states = [verify(first)]
ink.move_point(layer, 1, ...moved[1])
states.push(verify(moved))
ink.insert_point(layer, 1, ...added[1])
states.push(verify(added))
ink.delete_point(layer, 2)
states.push(verify(final))
for (let i = 2; i >= 0; i--) {
  assert.notDeepEqual(states[i].pixels, states[i + 1].pixels)
  assert.ok(ink.undo())
  assert.deepEqual(verify(states[i].points), states[i])
}
for (const bad of [undefined, null, true, '0', NaN, Infinity, -1, 0.1, 2 ** 32]) {
  assert.equal(ink.layer_point_count(bad), undefined)
  assert.equal(ink.layer_point(layer, bad), undefined)
  assert.throws(() => ink.delete_point(layer, bad))
  assert.throws(() => ink.insert_point(bad, 0, 4, 4, 1))
  assert.throws(() => ink.move_point(layer, bad, 4, 4, 1))
}
for (const bad of [undefined, null, true, '0', NaN, Infinity, -Number.MIN_VALUE, 1 + Number.EPSILON]) {
  assert.throws(() => ink.move_point(layer, 0, 4, 4, bad))
}
for (const bad of [undefined, null, true, '0', NaN, Infinity, -Number.MIN_VALUE, ink.width + 1e-9]) {
  assert.throws(() => ink.insert_point(layer, 0, bad, 4, 1))
}
assert.throws(() => ink.move_point(layer, 0, 4, ink.height + 1e-9, 1))
assert.throws(() => ink.insert_point(layer, 1, 2, 4, 1))
assert.equal(ink.layer_point_count(ink.layer_count()), undefined)
assert.equal(ink.layer_point(layer, first.length), undefined)
assert.deepEqual(verify(first), states[0])
for (const state of states.slice(1)) {
  assert.ok(ink.redo())
  assert.deepEqual(verify(state.points), state)
}
const raster = ink.new_raster()
assert.equal(ink.layer_point_count(raster), 0)
assert.equal(ink.layer_point(raster, 0), undefined)
assert.throws(() => ink.insert_point(raster, 0, 0, 0, 1))
ink.begin(5, 9, 1)
assert.ok(ink.end())
assert.throws(() => ink.delete_point(ink.layer_count() - 1, 0))
ink.free()
console.log('Pressure point edits, history after rejected changes, saved geometry, pixels and SVG passed')
