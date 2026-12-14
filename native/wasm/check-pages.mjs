import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/shapes.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(fixture).buffer)
const first = document.artboards[0]
const image = first.layers[0]
const second = {
  ...first,
  id: 'other-board',
  name: '第二頁',
  x: first.width + 12.5,
  y: -48,
  layers: [{ ...image, id: 'new-layer', imageChunkId: 'other-pixels' }],
}
document.artboards.push(second)
const original = chunks[image.imageChunkId]
const rgba = new Uint8ClampedArray(original.data)
for (let i = 0; i < rgba.length; i += 4) rgba.set([8, 98, 125, 255], i)
chunks['other-pixels'] = { width: first.width, height: first.height, data: rgba }
const encode = (doc, planes) => new Uint8Array(encodeDocument(doc, (id) => planes[id]))
const input = encode(document, chunks)
assert.throws(() => new Ink(input))
const sheet = Ink.open_pages(input)
assert.deepEqual(sheet.page_names(), [first.name, second.name])
const before = sheet.pixels()
assert.throws(() => sheet.capture_frame(250))
for (const index of [2, -1, 0.5, 2 ** 32, '1', null, undefined]) assert.throws(() => sheet.select_page(index))
assert.deepEqual(sheet.pixels(), before)
sheet.select_page(1)
assert.deepEqual(sheet.pixels(), new Uint8Array(rgba))
sheet.set_brush(0xffac30, 22)
sheet.begin(30, 60, 1)
assert.throws(() => sheet.select_page(0))
assert.throws(() => sheet.save())
sheet.push(108, 142, 0.45)
assert(sheet.end())
const after = sheet.pixels()
assert.notDeepEqual(after, new Uint8Array(rgba))
sheet.select_page(0)
assert.deepEqual(sheet.pixels(), before)
sheet.select_page(1)
assert(sheet.undo())
assert.deepEqual(sheet.pixels(), new Uint8Array(rgba))
assert(sheet.redo())
assert.deepEqual(sheet.pixels(), after)
const saved = parseDocument(sheet.save().buffer)
assert.deepEqual(saved.document.artboards[0], first)
assert.deepEqual(saved.document.artboards[1].layers[0], second.layers[0])
assert.equal(saved.document.artboards[1].layers.length, 2)
assert.equal(saved.document.artboards[1].x, second.x)
assert.equal(saved.document.artboards[1].y, second.y)
assert.deepEqual(new Uint8Array(saved.chunks['other-pixels'].data), new Uint8Array(rgba))
const reopened = Ink.open_pages(encode(saved.document, saved.chunks))
assert.deepEqual(reopened.pixels(), before)
reopened.select_page(1)
assert.deepEqual(reopened.pixels(), after)
assert.match(Buffer.from(reopened.pdf()).toString('latin1'), /\/Type \/Pages[^>]*\/Count 2/)
sheet.free()
reopened.free()
console.log('Browser page order, offsets, image chunks, edit isolation, Undo/Redo, save, reopen and PDF passed')
