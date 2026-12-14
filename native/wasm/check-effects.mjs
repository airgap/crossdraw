import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { applyExposure, applyVibrance } from '../../src/filters/color-adjust.ts'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'
const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const source = readFileSync(new URL('../fixtures/shapes.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(source).buffer)
const id = document.artboards[0].layers[0].imageChunkId,
  c = chunks[id]
const data = Uint8ClampedArray.from(c.data)
// Zero-alpha pixels retain their hidden RGB in the native editor. Compare visible pixels only.
let state = 517
for (let i = 0; i < data.length; i++) {
  state = (Math.imul(state, 1664525) + 1013904223) >>> 0
  data[i] = i % 4 === 3 ? 1 + (state % 255) : state >>> 24
}
const pixels = { width: c.width, height: c.height, data }
const input = encodeDocument(document, (k) => (k === id ? pixels : undefined))
const d = new Ink(new Uint8Array(input))
assert.deepEqual(d.layer_pixels(0), new Uint8Array(data.buffer))
for (const [kind, ...args] of [
  ['vibrance', 50, 0],
  ['vibrance', -36, 6],
  ['exposure', 1, 0, 1],
  ['exposure', -1, 0, 1],
  ['exposure', 0.35, -0.13, 1.2],
]) {
  const expected =
    kind === 'exposure'
      ? applyExposure(pixels, { exposure: args[0], offset: args[1], gamma: args[2] })
      : applyVibrance(pixels, { amount: args[0] / 100, saturation: args[1] / 100 })
  d.add_adjustment(0, kind, ...args)
  const actual = d.layer_pixels(0)
  let mismatches = 0
  for (let i = 0; i < actual.length; i++) if (expected.data[i] !== actual[i]) mismatches++
  console.log(kind, args, data.length / 4, 'pixels', mismatches, 'differing channel values')
  assert.equal(mismatches, 0)
  const back = parseDocument(d.save().buffer)
  assert.deepEqual(new Uint8ClampedArray(back.chunks[id].data), data)
  const saved = encodeDocument(back.document, (k) => (k === id ? pixels : undefined))
  const reopened = new Ink(new Uint8Array(saved))
  assert.deepEqual(reopened.layer_pixels(0), actual)
  reopened.clear_adjustments(0)
  assert.deepEqual(reopened.layer_pixels(0), new Uint8Array(data.buffer))
  reopened.free()
  assert(d.undo())
  assert.deepEqual(d.layer_pixels(0), new Uint8Array(data.buffer))
  assert(d.redo())
  assert.deepEqual(d.layer_pixels(0), actual)
  assert(d.undo())
}
d.free()
