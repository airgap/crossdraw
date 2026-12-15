import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { ImageData } from '@napi-rs/canvas'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'
import { getRasterData } from '../../src/store/raster-data.ts'
import { createComicFrame } from '../../src/tools/comic-frame.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, comic_panel } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
globalThis.ImageData = ImageData
const src = new Uint8Array(readFileSync(new URL('../fixtures/masks.crow', import.meta.url)))
const { document, chunks } = parseDocument(src.buffer)
const board = document.artboards[0]
const decode = (bytes) => parseDocument(bytes.slice().buffer)
function canonical(panel) {
  const ids = new Map()
  return JSON.parse(JSON.stringify(panel, (key, value) => {
    if (value && typeof value === 'object' && !Array.isArray(value)) return Object.fromEntries(Object.entries(value).sort(([a], [b]) => a.localeCompare(b)))
    if (key !== 'id' && key !== 'patternImageId') return value
    if (!ids.has(value)) ids.set(value, ids.size)
    return ids.get(value)
  }))
}
for (const [width, height, dpi] of [[1025, 769, 96], [33, 51, 300], [900, 801, 144]]) {
  Object.assign(board, {width, height})
  document.metadata.dpi = dpi
  let bytes = new Uint8Array(encodeDocument(document, id => chunks[id]))
  let tile
  for (let i = 0; i < 5; i++) {
    const {document: previous, chunks: before} = decode(bytes)
    const ref = createComicFrame(previous.artboards[0], 'panel', dpi)
    const lettering = i !== 2
    if (!lettering) ref.children.pop()
    bytes = comic_panel(bytes, 0, lettering)
    const after = decode(bytes)
    const panel = after.document.artboards[0].layers.pop()
    assert.deepEqual(canonical(panel), canonical(ref))
    assert.deepEqual(after.document, previous)
    const id = panel.children[0].patternImageId
    if (!i) {
      tile = id
      const expected = getRasterData(ref.children[0].patternImageId)
      assert.equal(after.chunks[id].width, expected.width)
      assert.equal(after.chunks[id].height, expected.height)
      assert.deepEqual([...after.chunks[id].data], [...expected.data])
      delete after.chunks[id]
    }
    assert.equal(id, tile)
    assert.deepEqual(after.chunks, before)
  }
}
assert.throws(() => comic_panel(src, 0, 'false'))
assert.throws(() => comic_panel(src, -1, true))
console.log('Native panel geometry, lettering, mask, shared tone pixels and placement matched createComicFrame')
