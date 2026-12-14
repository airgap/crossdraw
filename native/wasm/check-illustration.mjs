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
