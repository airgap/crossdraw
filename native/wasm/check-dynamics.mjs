import { ImageData } from '@napi-rs/canvas'
import { beginStroke, paintStroke, endStroke, cancelBrushStroke, createBrushDab } from '../../src/tools/brush.ts'
import { setScatterSettings } from '../../src/tools/scatter-brush.ts'
import { useEditorStore } from '../../src/store/editor.store.ts'
import { storeRasterData, getRasterData } from '../../src/store/raster-data.ts'
import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import {
  computeScatterDabs,
  defaultScatterSettings,
  generateTexturePattern,
  setSeed,
} from '../../src/tools/scatter-brush.ts'
import { applyPressure, penPressure, setPressureMapping } from '../../src/tools/pressure.ts'
import { parseDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const d = new Ink(readFileSync(new URL('../fixtures/pressure.crow', import.meta.url)))
while (d.layer_count()) d.delete_layer(0)
const layer = d.new_raster()
globalThis.ImageData = ImageData
const { document: source } = parseDocument(d.save().slice().buffer)
const board = source.artboards[0],
  raster = board.layers[0]
useEditorStore.setState({
  document: source,
  activeTabId: board.id,
  selection: { layerIds: [raster.id] },
  penStabilization: 0,
})
function reference(texture, scale, size, spacing, softness, opacity, depth, xs) {
  storeRasterData(raster.imageChunkId, new ImageData(d.width, d.height))
  setScatterSettings({
    ...defaultScatterSettings,
    textureEnabled: true,
    texturePattern: texture,
    textureScale: scale,
    textureDepth: depth,
  })
  assert.equal(beginStroke(), raster.imageChunkId)
  for (const x of xs)
    paintStroke([{ x, y: 24 }], { size, spacing, hardness: 1 - softness, opacity, flow: 1, color: '#4a244d' }, 1)
  const result = Uint8Array.from(getRasterData(raster.imageChunkId).data)
  cancelBrushStroke()
  return result
}
const blank = d.layer_pixels(layer)
const preset = {
  spacing: 1.5,
  smoothing: 0,
  calibration: 'linear',
  tiltBoost: 50,
  texture: null,
  textureScale: 100,
  textureDepth: 100,
}
const start = (settings, pressure = 1, tx = 0, ty = 0) =>
  d.begin_preset(layer, 24, 24, pressure, tx, ty, false, 0, 1, false, JSON.stringify(settings))
const at = (pixels, x, y) => pixels[(y * d.width + x) * 4 + 3]
const same = (a, b) => assert.equal(Buffer.compare(a, b), 0)
for (const [field, value] of Object.entries({
  spacing: 0,
  smoothing: 91,
  tiltBoost: 101,
  texture: 'unavailable',
  textureScale: 9,
  textureDepth: -1,
  calibration: 'invalid',
  extra: true,
})) {
  assert.throws(() => start({ ...preset, [field]: value }))
}
assert.throws(() => start(preset, 1, NaN))
same(d.layer_pixels(layer), blank)
d.set_brush(0x4a244d, 16)
for (const texture of ['canvas', 'burlap', 'noise', 'brick', 'crosshatch']) {
  for (const scale of [50, 100, 175]) {
    setSeed(42)
    const marks = Array.from({ length: 3 }, () => {
      computeScatterDabs(0, 0, defaultScatterSettings, 16)
      return generateTexturePattern(texture, 16, 16, scale)
    })
    start({ ...preset, texture, textureScale: scale })
    d.push(31, 24, 1)
    d.push(45, 24, 1)
    d.push(72, 24, 1)
    assert(d.end())
    const pixels = d.layer_pixels(layer)
    same(pixels, reference(texture, scale, 16, preset.spacing, 0, 1, 100, [24, 31, 45, 72]))
    const dab = createBrushDab(16, 1, '#4a244d', 1)
    for (let y = 0; y < d.height; y++)
      for (let x = 0; x < d.width; x++) {
        const i = Math.round((x - 24) / 24)
        const u = x - (16 + i * 24),
          v = y - 16
        const edge = u >= 0 && v >= 0 && u < 16 && v < 16 ? dab.data[4 * (v * 16 + u) + 3] : 0
        const grain = marks[i]?.[v * 16 + u]
        const expected = edge > 0 && i >= 0 && i < 3 ? new Uint8ClampedArray([grain * edge])[0] : 0
        assert.equal(at(pixels, x, y), expected)
      }
    const saved = d.save()
    const { document, chunks } = parseDocument(saved.slice().buffer)
    same(new Uint8Array(chunks[document.artboards[0].layers[0].imageChunkId].data), pixels)
    const copy = new Ink(saved)
    same(copy.layer_pixels(layer), pixels)
    assert(d.undo())
    same(d.layer_pixels(layer), blank)
    assert(d.redo())
    same(d.layer_pixels(layer), pixels)
    assert(d.undo())
    copy.free()
  }
}
for (const size of [1, 2, 9, 16, 23, 48]) {
  d.set_brush(0x4a244d, size)
  const settings = { ...preset, texture: 'canvas', textureDepth: 75, spacing: 0.25 }
  const xs = [24, 29, 36, 37, 39, 41, 47, 52]
  d.begin_preset(layer, 24, 24, 1, 0, 0, false, 0.5, 0.75, false, JSON.stringify(settings))
  for (const x of xs.slice(1)) d.push(x, 24, 1)
  assert(d.end())
  same(d.layer_pixels(layer), reference('canvas', 100, size, 0.25, 0.5, 0.75, 75, xs))
  assert(d.undo())
}
d.set_brush(0x4a244d, 16)
for (const calibration of ['light', 'linear', 'heavy']) {
  setPressureMapping({ calibration, tiltBoost: preset.tiltBoost })
  for (const tilt of [
    [0, 0],
    [30, -40],
    [90, 0],
  ]) {
    const { size } = applyPressure({ size: 16, opacity: 1, flow: 1, hardness: 1 }, penPressure('pen', 0.35, ...tilt))
    start({ ...preset, calibration }, 0.35, ...tilt)
    assert(d.end())
    const pixels = d.layer_pixels(layer)
    for (let x = 14; x <= 34; x++) {
      const expected = Math.round(Math.min(1, Math.max(0, size / 2 + 0.5 - Math.hypot(x - 23.5, 0.5))) * 255)
      assert.equal(at(pixels, x, 24), expected)
    }
    assert(d.undo())
  }
}
for (const cancel of [true, false]) {
  start({ ...preset, smoothing: 75 })
  d.push_pen(72, 24, 1, 0, 0)
  assert.equal(at(d.layer_pixels(layer), 72, 24), 0)
  if (cancel) {
    d.cancel()
    same(d.layer_pixels(layer), blank)
  } else {
    assert(d.end())
    const pixels = d.layer_pixels(layer)
    assert.equal(at(pixels, 72, 24), 255)
    assert.equal(at(pixels, 48, 24), 255)
    assert.equal(at(pixels, 36, 24), 0)
    assert(d.undo())
  }
}
// A smoothed mountain ridge places a dab just below a half-pixel boundary.
const ridge = [
  [551, 307],
  [607, 229],
  [645, 276],
  [635, 323],
  [601, 297],
  [587, 328],
  [566, 317],
  [534, 343],
]
useEditorStore.setState({ penStabilization: 20 })
storeRasterData(raster.imageChunkId, new ImageData(d.width, d.height))
setPressureMapping({ calibration: 'heavy', tiltBoost: 50 })
setScatterSettings({
  ...defaultScatterSettings,
  textureEnabled: true,
  texturePattern: 'burlap',
  textureScale: 100,
  textureDepth: 80,
})
setSeed(42)
d.set_brush(0x2c3a4d, 11)
const brush = { ...preset, texture: 'burlap', calibration: 'heavy', textureDepth: 80, spacing: 0.2, smoothing: 20 }
assert.equal(beginStroke(), raster.imageChunkId)
for (const [i, [sx, sy]] of [...ridge, ridge.at(-1)].entries()) {
  const x = Math.fround(((sx - 18) * 1024) / 1063)
  const y = Math.fround(((sy - 49) * 768) / 797)
  paintStroke(
    [{ x, y }],
    { color: '#2c3a4d', size: 11, hardness: 0.95, spacing: 0.2, opacity: 0.95, flow: 1 },
    penPressure('pen', 0.5, 0, 0),
  )
  if (i === 0) d.begin_preset(layer, x, y, 0.5, 0, 0, false, 0.05, 0.95, false, JSON.stringify(brush))
  else d.push(x, y, 0.5)
}
endStroke()
assert(d.end())
same(d.layer_pixels(layer), Uint8Array.from(getRasterData(raster.imageChunkId).data))
d.free()
console.log(
  'Five web textures, three scales, pressure and tilt calibration, spacing, tip flush, cancellation, history and browser readback passed',
)
