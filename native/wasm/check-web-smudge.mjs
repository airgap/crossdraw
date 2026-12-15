import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { Canvas, ImageData } from '@napi-rs/canvas'
import { parseDocument } from '../../src/io/file-format.ts'
import { getRasterData, storeRasterData } from '../../src/store/raster-data.ts'
import { useEditorStore } from '../../src/store/editor.store.ts'
import { beginSmudgeStroke, endSmudgeStroke, paintSmudge, setSmudgeSettings } from '../../src/tools/smudge.ts'

globalThis.ImageData = ImageData
globalThis.OffscreenCanvas = Canvas
const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const d = new Ink(readFileSync(new URL('../fixtures/pressure.crow', import.meta.url)))
while (d.layer_count()) d.delete_layer(0)
const layer = d.new_raster()
d.set_brush(0xd16634, 48)
d.begin_raster(layer, 32, 0, 1, false, 0.35, 0.86, false)
d.push(42, 86, 1)
assert(d.end())
d.set_brush(0x1569ae, 12)
d.begin_raster(layer, 20, 0, 1, false, 0, 1, false)
d.push(20, 86, 1)
assert(d.end())
const seed = d.layer_pixels(layer)
const { document } = parseDocument(d.save().slice().buffer)
const board = document.artboards[0],
  raster = board.layers[0]
const same = (a, b) => assert.equal(Buffer.compare(a, b), 0)
const start = (softness, strength, lock, spacing) =>
  d.begin_web_smudge(layer, 32, 21, softness, strength, lock, spacing)
for (const bad of [NaN, -1, 2.5, null, '0.25', true]) {
  assert.throws(() => start(bad, 1, false, 0.25))
  assert.throws(() => start(0, bad, false, 0.25))
  assert.throws(() => start(0, 1, false, bad))
}
assert.throws(() => start(0, 1, false, 0))
assert.throws(() => start(0, 1, 0, 0.25))
assert.throws(() => d.begin_web_smudge(layer, NaN, 21, 0, 1, false, 0.25))
same(d.layer_pixels(layer), seed)
const points = [
  [32, 21],
  [32.125, 21],
  [32.375, 21],
  [32.625, 21],
  [3, 24],
  [3, 24],
  [37.25, 28],
  [86, 40],
  [94, 9],
  [7.25, 0],
].map(([x, y]) => ({ x, y }))
for (const lock of [false, true]) {
  useEditorStore.setState({
    document: { ...document, artboards: [{ ...board, layers: [{ ...raster, alphaLock: lock }] }] },
    activeTabId: board.id,
    selection: { layerIds: [raster.id] },
  })
  for (const [size, softness, strength, spacing] of [
    [30, 0.5, 0.75, 0.25],
    [9, 0, 1, 0.25],
    [1, 1, 1, 0.25],
    [22.5, 0.25, 0.5, 0.2],
    [64, 0.75, 0.125, 0.7],
    [7, 0, 0, 0.25],
    [20, 0.5, 0.6, 0.25],
    [14, 0.1, 0.9, 0.25],
  ]) {
    storeRasterData(raster.imageChunkId, new ImageData(new Uint8ClampedArray(seed), d.width, d.height))
    setSmudgeSettings({ hardness: 1 - softness, strength, size, spacing })
    assert.equal(beginSmudgeStroke(), raster.imageChunkId)
    d.set_brush(0x104fbb, size)
    start(softness, strength, lock, spacing)
    d.push(30, 55, 1)
    d.cancel()
    same(d.layer_pixels(layer), seed)
    start(softness, strength, lock, spacing)
    for (const [i, p] of points.entries()) {
      paintSmudge([p])
      if (i) d.push(p.x, p.y, i / points.length)
      same(d.layer_pixels(layer), Uint8Array.from(getRasterData(raster.imageChunkId).data))
    }
    const expected = Uint8Array.from(getRasterData(raster.imageChunkId).data)
    const beforeIndex = useEditorStore.getState().historyIndex
    endSmudgeStroke()
    same(Uint8Array.from(getRasterData(raster.imageChunkId).data), expected)
    const changed = Buffer.compare(expected, seed) !== 0
    assert.equal(changed, strength > 0, JSON.stringify({ size, softness, strength, spacing, lock }))
    assert.equal(useEditorStore.getState().historyIndex, beforeIndex + Number(changed))
    if (changed) {
      useEditorStore.getState().undo()
      same(Uint8Array.from(getRasterData(raster.imageChunkId).data), seed)
      useEditorStore.getState().redo()
      same(Uint8Array.from(getRasterData(raster.imageChunkId).data), expected)
    }
    const live = d.pixels()
    const revision = d.revision()
    assert(d.end())
    assert.equal(d.revision(), revision + BigInt(changed))
    if (!changed) {
      assert(d.redo())
      assert.notEqual(Buffer.compare(d.layer_pixels(layer), seed), 0)
      assert(d.undo())
    }
    same(d.pixels(), live)
    same(d.layer_pixels(layer), expected)
    const copy = new Ink(d.save())
    same(copy.layer_pixels(layer), expected)
    same(copy.pixels(), live)
    copy.free()
    if (changed) {
      assert(d.undo())
      same(d.layer_pixels(layer), seed)
      assert(d.redo())
      same(d.layer_pixels(layer), expected)
      assert(d.undo())
    }
  }
}
d.free()
console.log('Web smudge matched all browser RGBA samples, cancellation, alpha lock, undo, redo and cold reopen')
