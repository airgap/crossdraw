import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
const { memory } = await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = (name) => readFileSync(new URL(`../fixtures/${name}.crow`, import.meta.url))
const saveOf = (bytes, edit = () => {}) => {
  const ink = new Ink(bytes)
  edit(ink)
  const out = ink.save()
  ink.free()
  return out
}
const base = saveOf(fixture('pressure'))
const kept = base.slice()
const resaved = saveOf(base)
const renamed = saveOf(base, (r) => r.rename_layer(0, 'Remote sky'))
const local = new Ink(base)
const pixels = local.pixels()
const name = local.layer_name(0)
assert.equal(local.reconcile(base, resaved), 'same')
assert.equal(local.reconcile(base, renamed), 'take-remote')
assert.equal(local.layer_name(0), name)

local.set_brush(0x2a7f62, 18)
local.begin(40, 40, 1)
local.push(400, 300, 0.6)
assert.ok(local.end())
const drawn = local.pixels()
const layers = local.layer_count()
assert.notDeepEqual(drawn, pixels)
assert.equal(local.reconcile(base, resaved), 'keep-local')
assert.equal(local.reconcile(base, renamed), 'conflict')
assert.ok(local.undo())
assert.deepEqual(local.pixels(), pixels)
assert.equal(local.reconcile(base, resaved), 'same')
assert.equal(local.reconcile(base, renamed), 'take-remote')
assert.ok(local.redo())
assert.deepEqual(local.pixels(), drawn)
assert.equal(local.layer_count(), layers)
assert.equal(local.reconcile(base, renamed), 'conflict')
const localSave = local.save()
assert.equal(local.reconcile(base, localSave), 'same')
const reopened = new Ink(localSave)
assert.deepEqual(reopened.pixels(), drawn)
assert.equal(reopened.reconcile(base, base), 'keep-local')
assert.equal(reopened.reconcile(base, renamed), 'conflict')
assert.equal(reopened.reconcile(localSave, base), 'take-remote')
reopened.free()
console.log('Save time alone, local, remote and diverged edits, Undo/Redo and reopen passed')

const peer = new Ink(base)
peer.rename_layer(0, 'Remote sky')
assert.equal(peer.reconcile(base, renamed), 'same')
peer.rename_layer(0, 'Local sky')
assert.equal(peer.reconcile(base, renamed), 'conflict')
assert.ok(peer.undo())
assert.equal(peer.reconcile(base, renamed), 'same')
assert.ok(peer.undo())
assert.equal(peer.layer_name(0), name)
assert.equal(peer.reconcile(base, renamed), 'take-remote')
assert.ok(peer.redo())
assert.ok(peer.redo())
assert.equal(peer.layer_name(0), 'Local sky')
assert.equal(peer.reconcile(base, base), 'keep-local')
peer.free()
console.log('Agreeing renames match and differing renames conflict through Undo/Redo')

local.begin(60, 60, 1)
local.push(90, 90, 1)
assert.throws(() => local.reconcile(base, base))
local.cancel()
assert.deepEqual(local.pixels(), drawn)
const other = fixture('shapes')
assert.throws(() => local.reconcile(other, base), /not a copy/)
assert.throws(() => local.reconcile(base, other), /different drawing/)
const limit = 16 * 2 ** 20
const refused = [
  'base',
  null,
  undefined,
  0,
  true,
  [...base],
  { length: base.length },
  base.buffer,
  new DataView(base.buffer),
  Uint8ClampedArray.from(base),
  Int8Array.from(base),
  new Proxy(base, {}),
  Object.create(Uint8Array.prototype),
  new Uint8Array(limit + 1),
]
// A refusal must come before either file is copied into Wasm memory: a 1 MiB base
// leaked on every call would grow it by 32 MiB here.
const probe = new Uint8Array(2 ** 20)
assert.throws(() => local.reconcile(probe, undefined), /remote to be a Uint8Array of at most 16 MiB/)
const reserved = memory.buffer.byteLength
for (const bad of refused) {
  assert.throws(() => local.reconcile(bad, base), /base to be a Uint8Array of at most 16 MiB/)
  assert.throws(() => local.reconcile(base, bad), /remote to be a Uint8Array of at most 16 MiB/)
}
for (let i = 0; i < 32; i++) {
  assert.throws(() => local.reconcile(probe, undefined), /remote to be a Uint8Array/)
}
assert.equal(memory.buffer.byteLength, reserved)
// Bytes that pass the guard reach the decoder, which refuses them with its own error.
const gone = base.slice()
structuredClone(gone.buffer, { transfer: [gone.buffer] })
for (const bad of [base.subarray(0, -1), new Uint8Array(), gone, new Uint8Array(limit)]) {
  const decoded = (e) => typeof e === 'string' && !/at most 16 MiB/.test(e)
  assert.throws(() => local.reconcile(bad, base), decoded)
  assert.throws(() => local.reconcile(base, bad), decoded)
}
const shifted = new Uint8Array(base.length + 3)
shifted.set(base, 3)
assert.equal(local.reconcile(shifted.subarray(3), shifted.subarray(3)), 'keep-local')
assert.deepEqual(base, kept)
assert.deepEqual(local.pixels(), drawn)
assert.equal(local.reconcile(base, renamed), 'conflict')
assert.ok(local.undo())
assert.deepEqual(local.pixels(), pixels)
local.free()

const { document, chunks } = parseDocument(Uint8Array.from(other).buffer)
const first = document.artboards[0]
const image = first.layers[0]
document.artboards.push({
  ...first,
  id: 'page-2',
  name: 'Page 2',
  x: first.width + 12,
  layers: [{ ...image, id: 'page-2-image', imageChunkId: 'page-2-pixels' }],
})
const plane = chunks[image.imageChunkId]
chunks['page-2-pixels'] = { ...plane, data: new Uint8ClampedArray(plane.data) }
const book = Ink.open_pages(new Uint8Array(encodeDocument(document, (id) => chunks[id])))
const bookFile = book.save()
assert.throws(() => book.reconcile(bookFile, bookFile), /page set/)
book.free()
console.log('Pending strokes, other documents, page sets and malformed inputs were refused unchanged')
