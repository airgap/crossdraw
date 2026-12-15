import assert from 'node:assert/strict'
import { applyEffects } from '../../src/effects/render-effects.ts'
import { Canvas, createCanvas, loadImage, ImageData } from '@napi-rs/canvas'
import { applyFilterLayerToCanvas } from '../../src/effects/filter-layer.ts'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, proof_artboard } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/lettering.crow', import.meta.url))
const { document } = parseDocument(Uint8Array.from(fixture).buffer)
const blank = new Uint8Array()
const render = (bytes, index) => proof_artboard(bytes, index, blank, blank)
const encode = () => new Uint8Array(encodeDocument(document, () => assert.fail('Unexpected image')))
const board = document.artboards[0]
const caption = board.layers.find((l) => l.type === 'text')
document.metadata.colorspace = 'srgb'
board.layers = [caption]
assert.throws(() => render(encode(), 0))
board.layers = []
board.width = 95
board.height = 54
board.backgroundColor = '#203825'
const bytes = encode()
const png = render(bytes, 0)
assert.equal(Buffer.from(png.subarray(1, 4)).toString(), 'PNG')
const view = new DataView(png.buffer, png.byteOffset)
assert.equal(view.getUint32(16), board.width)
assert.equal(view.getUint32(20), board.height)
assert.equal(Buffer.from(png).includes('iCCP'), true)
for (const index of [1, -1, 0.5, 2 ** 32, '0', null, undefined]) assert.throws(() => render(bytes, index))
assert.throws(() => render(bytes.subarray(0, bytes.length - 1), 0))
document.metadata.iccProfile = { name: 'unavailable' }
assert.throws(() => render(encode(), 0))
console.log('Static artboard proof, dimensions, ICC, page bounds and refused inputs passed')

const transform = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
const common = { type: 'vector', locked: false, visible: true, transform, blendMode: 'normal', opacity: 1 }
function rect(id, w) {
  return {
    id,
    closed: true,
    segments: [
      { type: 'move', x: 0, y: 0 },
      { type: 'line', x: w, y: 0 },
      { type: 'line', x: w, y: 42 },
      { type: 'line', x: 0, y: 42 },
      { type: 'close' },
    ],
  }
}
delete document.metadata.iccProfile
board.layers = [
  {
    ...common,
    id: 'frame',
    name: 'Panel',
    paths: [rect('box', 70)],
    fill: { type: 'solid', color: '#44bbff', opacity: 1 },
    mask: { ...common, id: 'clip', name: 'Mask', paths: [rect('window', 24)] },
  },
]
const source = encode()
const { MaskCopy } = await import(url)
assert.deepEqual(MaskCopy.layers(source), ['Panel · ' + board.name])
for (const index of [1, -1, 0.5, 2 ** 32, '0', null, undefined]) assert.throws(() => new MaskCopy(source, index))
const editor = new MaskCopy(source, 0)
assert.equal(editor.enabled, true)
for (const value of [1, 'true', null, undefined]) assert.throws(() => editor.set_enabled(value))
assert.equal(editor.set_enabled(false), true)
assert.equal(editor.set_enabled(false), false)
const unmasked = editor.save()
assert.equal(unmasked.length, source.length)
assert.equal(source.filter((b, i) => b !== unmasked[i]).length, 1)
const original = parseDocument(source.slice().buffer).document
original.artboards[0].layers[0].mask.visible = false
assert.deepEqual(parseDocument(unmasked.slice().buffer).document, original)
const reopened = new MaskCopy(unmasked, 0)
assert.equal(reopened.enabled, false)
assert.equal(reopened.set_enabled(true), true)
assert.deepEqual(reopened.save(), source)
assert.equal(editor.undo(), true)
assert.deepEqual(editor.save(), source)
assert.equal(editor.undo(), false)
assert.equal(editor.redo(), true)
assert.deepEqual(editor.save(), unmasked)
const imageData = (file) => {
  const image = Buffer.from(render(file, 0))
  const parts = []
  for (let i = 8; i < image.length; ) {
    const length = image.readUInt32BE(i)
    if (image.toString('ascii', i + 4, i + 8) === 'IDAT') parts.push(image.subarray(i + 8, i + 8 + length))
    i += length + 12
  }
  assert.ok(parts.length > 0)
  return Buffer.concat(parts)
}
assert.notDeepEqual(imageData(source), imageData(unmasked))
assert.deepEqual(imageData(editor.save()), imageData(unmasked))
editor.free()
reopened.free()
console.log('Vector mask changes one byte, reopens in browser format and restores the rendered crop')

{
  globalThis.ImageData = ImageData
  const width = 64
  const height = 32
  const ctx = createCanvas(width, height).getContext('2d')
  const rgba = ctx.createImageData(width, height)
  for (let i = 0; i < width * height; i++) {
    const c = i & 255
    const rgb = i < 256 ? [c, c, c] : [c, (i * 71 + (i >> 3)) & 255, (i * 47 + (i >> 6)) & 255]
    rgba.data.set([...rgb, 255], 4 * i)
  }
  const common = {
    locked: false, visible: true, opacity: 1, blendMode: 'normal', effects: [],
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
  }
  const base = { ...common, type: 'raster', id: 'base', name: 'Swatches', width, height, imageChunkId: 'rgb' }
  const filters = [
    { kind: 'levels', blackPoint: 17, whitePoint: 235, gamma: 1.45 },
    { kind: 'curves', points: [[192, 218], [48, 32], [118, 148]] },
    { kind: 'hue-sat', hue: -85, saturation: 27, lightness: -15 },
    { kind: 'hue-sat', hue: 360, saturation: -100, lightness: 15 },
    { kind: 'color-balance', shadows: -45, midtones: 12, highlights: 23 },
    { kind: 'color-balance', shadows: [-44, 34, 7], midtones: [2, 19, -61], highlights: [0, 2, 83], preserveLuminosity: true },
  ]
  const masks = [
    undefined,
    { type: 'luminosity-range', min: 65, max: 188, feather: 37 },
    { type: 'hue-range', centerHue: 353, range: 72, feather: 22 },
  ]
  const image = { ...board, width, height, layers: [] }
  const copy = (list) => {
    image.layers = [base, ...list]
    return new Uint8Array(encodeDocument({ ...document, artboards: [image] }, () => rgba))
  }
  const pixels = async (file) => {
    const bitmap = await loadImage(Buffer.from(render(file, 0)))
    const out = createCanvas(width, height).getContext('2d')
    out.drawImage(bitmap, 0, 0)
    return out.getImageData(0, 0, width, height).data
  }
  globalThis.OffscreenCanvas = Canvas
  const effects = [
    { kind: 'color-adjust', adjustType: 'invert' },
    { kind: 'color-adjust', adjustType: 'desaturate' },
    { kind: 'color-adjust', adjustType: 'threshold', thresholdValue: 105 },
    { kind: 'color-adjust', adjustType: 'posterize', levels: 5 },
    { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: 0, vibranceSaturation: 43 },
    { kind: 'color-adjust', adjustType: 'channel-mixer', channelGray: [0.5, 0.25, 0.1] },
    { kind: 'brightness-contrast', brightness: 12, contrast: -5 },
    { kind: 'exposure', exposure: 0.35, offset: -0.13, gamma: 1.2 },
    { kind: 'shadow-highlight', shadows: 47, highlights: -34 },
    { kind: 'photo-filter', color: '#ff0000', density: 50, preserveLuminosity: false },
    { kind: 'black-white', reds: 0, yellows: 0, greens: 0, cyans: 0, blues: 100, magentas: 0 },
  ].map((params, i) => ({
    id: 'd6b585a1-71b6-4827-bf13-' + String(i).padStart(12, '0'),
    type: params.kind, params, enabled: true, opacity: 1,
  }))
  const stacks = effects.map((item) => [item])
  stacks.push([effects[0], { ...effects[1], enabled: false }, effects[7], effects[3]])
  for (const stack of stacks) {
    ctx.putImageData(rgba, 0, 0)
    const web = applyEffects(ctx.canvas, stack)
    const expected = web.getContext('2d').getImageData(0, 0, width, height).data
    base.effects = stack
    const actual = await pixels(copy([]))
    const mismatch = actual.findIndex((v, i) => v !== expected[i])
    assert.equal(mismatch, -1, JSON.stringify([stack, mismatch, actual[mismatch], expected[mismatch]]))
  }
  base.effects = []
  console.log('Raster effect stacks match the browser on 2048 opaque swatches each')
  const checkFilters = async (stack) => {
    const file = copy(stack)
    ctx.putImageData(rgba, 0, 0)
    for (const layer of stack) applyFilterLayerToCanvas(ctx, layer, width, height)
    const expected = ctx.getImageData(0, 0, width, height).data
    const actual = await pixels(file)
    const mismatch = actual.findIndex((v, i) => v !== expected[i])
    assert.equal(mismatch, -1, JSON.stringify([stack, mismatch, actual[mismatch], expected[mismatch]]))
  }
  const layer = (filterParams, i) => ({ ...common, type: 'filter', id: 'adj-' + i, name: filterParams.kind, filterParams })
  await checkFilters([])
  await checkFilters(filters.map(layer))
  for (const params of filters) {
    for (const rangeMask of masks) await checkFilters([{ ...layer(params, 0), rangeMask }])
  }
  for (const bad of [
    { kind: 'levels', blackPoint: 250, whitePoint: 100, gamma: 1 },
    { kind: 'curves', points: [[100, 10], [100, 30]] },
    { kind: 'hue-sat', hue: 10, saturation: -40 },
    { kind: 'color-balance', shadows: [3, 5], midtones: 0, highlights: 0 },
  ]) assert.throws(() => render(copy([layer(bad, 0)]), 0))
  console.log('Levels, curves, HSL, color balance and feathered hue and luminance masks match the web CPU path')
}
