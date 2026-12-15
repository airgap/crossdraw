import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { Canvas, ImageData } from '@napi-rs/canvas'
globalThis.ImageData = ImageData
globalThis.OffscreenCanvas = Canvas
const { parseDocument } = await import('../../src/io/file-format.ts')
const { getRasterData, storeRasterData } = await import('../../src/store/raster-data.ts')
const { useEditorStore } = await import('../../src/store/editor.store.ts')
const { beginMixerStroke, endMixerStroke, paintMixerStroke, setMixerBrushSettings } =
  await import('../../src/tools/mixer-brush.ts')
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
const seed = d.layer_pixels(layer)
const { document } = parseDocument(d.save().slice().buffer)
const board = document.artboards[0],
  raster = board.layers[0]
const same = (a, b) => assert.equal(Buffer.compare(a, b), 0)
const defaults = { hardness: 0.5, wet: 50, load: 50, mix: 50, flow: 50, spacing: 0.25 }
const start = (settings, lock = false) => d.begin_mixer(layer, 0, 21, lock, JSON.stringify(settings))
for (const [field, v] of Object.entries({
  hardness: 1.1,
  wet: -1,
  load: 110,
  mix: null,
  flow: 101,
  spacing: 0,
  unknown: 0,
})) {
  assert.throws(() => start({ ...defaults, [field]: v }))
}
assert.throws(() => start(defaults, 1))
assert.throws(() => d.begin_mixer(layer, 0, NaN, false, JSON.stringify(defaults)))
same(d.layer_pixels(layer), seed)
const points = [
  [0, 21],
  [0.125, 21],
  [0.375, 21],
  [0.625, 21],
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
  for (const [size, overrides] of [
    [30, {}],
    [9, { wet: 100, hardness: 1, load: 0, mix: 5, flow: 50 }],
    [1, { wet: 0, hardness: 0, flow: 100 }],
    [22.5, { wet: 67, mix: 11, hardness: 0.28, spacing: 0.2 }],
    [64, { load: 100, flow: 35, spacing: 0.7 }],
    [7, { flow: 0 }],
  ]) {
    const settings = { ...defaults, ...overrides }
    storeRasterData(raster.imageChunkId, new ImageData(new Uint8ClampedArray(seed), d.width, d.height))
    setMixerBrushSettings({ ...settings, color: '#104fbb', size })
    assert.equal(beginMixerStroke(), raster.imageChunkId)
    d.set_brush(0x104fbb, size)
    start(settings, lock)
    d.push(30, 55, 1)
    d.cancel()
    same(d.layer_pixels(layer), seed)
    start(settings, lock)
    for (const [i, p] of points.entries()) {
      paintMixerStroke([p])
      if (i) d.push(p.x, p.y, i / points.length)
      same(d.layer_pixels(layer), Uint8Array.from(getRasterData(raster.imageChunkId).data))
    }
    const expected = Uint8Array.from(getRasterData(raster.imageChunkId).data)
    const beforeIndex = useEditorStore.getState().historyIndex
    endMixerStroke()
    same(Uint8Array.from(getRasterData(raster.imageChunkId).data), expected)
    const changed = Buffer.compare(expected, seed) !== 0
    assert.equal(changed, settings.flow > 0)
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
console.log(
  'Mixer brush matched browser RGBA after every sample with pickup, depletion, variable spacing, alpha lock, cancellation, undo, redo and cold reopen',
)
