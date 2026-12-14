import assert from 'node:assert/strict'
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
