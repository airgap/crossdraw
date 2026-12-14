import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { applyPhotoFilter, applyShadowHighlight } from '../../src/filters/color-adjust.ts'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const source = readFileSync(new URL('../fixtures/shapes.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(source).buffer)
const id = document.artboards[0].layers[0].imageChunkId
const { width, height } = chunks[id]
// The fixture's own pixels may cover few colors, so a second copy holds every channel value.
// Alpha stays nonzero for the same reason as in check-effects.mjs.
const spread = new Uint8ClampedArray(width * height * 4)
let state = 517
for (let i = 0; i < spread.length; i++) {
  state = (Math.imul(state, 1664525) + 1013904223) >>> 0
  spread[i] = i % 4 === 3 ? 1 + (state % 255) : state >>> 24
}
const inputs = [
  Uint8Array.from(source),
  new Uint8Array(encodeDocument(document, (k) => (k === id ? { width, height, data: spread } : undefined))),
]
const open = (bytes) => parseDocument(bytes.slice().buffer)
// Every save stamps a new modified time.
const timeless = ({ document, chunks }) => ({
  document: { ...document, metadata: { ...document.metadata, modified: undefined } },
  chunks,
})
const shadow = (shadows, highlights) => ({
  add: (d) => d.add_shadow_highlight(0, shadows, highlights),
  web: applyShadowHighlight,
  params: { kind: 'shadow-highlight', shadows, highlights },
})
const filter = (color, density, preserveLuminosity) => ({
  add: (d) => d.add_photo_filter(0, color, density, preserveLuminosity),
  web: applyPhotoFilter,
  params: { kind: 'photo-filter', color, density, preserveLuminosity },
})
const cases = [
  shadow(35, -12.5),
  shadow(-100, 100),
  shadow(100, -100),
  filter('#ec8a00', 25, true),
  filter('#00a5f0', 62.5, false),
  filter('#000000', 100, true),
  filter('#ffffff', 100, false),
]

for (const input of inputs) {
  const d = new Ink(input)
  assert.equal(d.adjustment_count(0), 0)
  const base = d.layer_pixels(0)
  const image = { width, height, data: Uint8ClampedArray.from(base) }
  const before = open(d.save())
  for (const { add, web, params } of cases) {
    add(d)
    const actual = d.layer_pixels(0)
    const expected = web(image, params).data
    // Fully transparent pixels keep their hidden RGB for later edits.
    for (let i = 0; i < base.length; i += 4) {
      if (base[i + 3] === 0) expected.set(base.subarray(i, i + 4), i)
    }
    let mismatches = 0
    for (let i = 0; i < actual.length; i++) if (expected[i] !== actual[i]) mismatches++
    console.log(params, width * height, 'pixels', mismatches, 'differing channel values')
    assert.equal(mismatches, 0)
    assert.equal(d.adjustment_count(0), 1)

    const saved = d.save()
    const after = open(saved)
    const effects = after.document.artboards[0].layers[0].effects
    assert.equal(effects.length, 1)
    const { id: effectId, ...effect } = effects[0]
    assert.match(effectId, /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/)
    assert.deepEqual(effect, { type: params.kind, enabled: true, opacity: 1, params })
    assert.deepEqual(after.chunks, before.chunks)
    const webSaved = new Uint8Array(encodeDocument(after.document, (k) => (k === id ? image : undefined)))
    for (const file of [saved, webSaved]) {
      const reopened = new Ink(file)
      assert.equal(reopened.adjustment_count(0), 1)
      assert.deepEqual(reopened.layer_pixels(0), actual)
      reopened.clear_adjustments(0)
      assert.deepEqual(reopened.layer_pixels(0), base)
      assert(reopened.undo())
      assert.deepEqual(reopened.layer_pixels(0), actual)
      reopened.free()
    }

    assert(d.undo())
    assert.equal(d.adjustment_count(0), 0)
    assert.deepEqual(d.layer_pixels(0), base)
    assert.deepEqual(timeless(open(d.save())), timeless(before))
    assert(d.redo())
    assert.deepEqual(d.layer_pixels(0), actual)
    assert.deepEqual(timeless(open(d.save())), timeless(after))
    assert(d.undo())
  }
  d.free()
}
console.log('Shadow/highlight and photo filter match color-adjust.ts, save, reopen, undo and redo passed')

const d = new Ink(inputs[0])
d.add_photo_filter(0, '#ec8a00', 25, true)
assert(d.undo())
const targets = [undefined, null, false, '0', NaN, Infinity, -1, 0.5, 2 ** 32, d.layer_count()]
const numbers = [undefined, null, '0', true, 0n, [0], new Number(0), NaN, Infinity, -Infinity]
const colors = [undefined, null, 0xec8a00, new String('#ec8a00'), '', '#EC8A00', 'ec8a00', '#ec8a0']
colors.push('#ec8a000', '#ec8a00ff', '#fff', '#ec8g00', '#+c8a00', ' #ec8a00', '#ec8a00 ')
const rejected = [
  ...targets.flatMap((t) => [
    ['add_shadow_highlight', t, 0, 0],
    ['add_photo_filter', t, '#ec8a00', 25, true],
  ]),
  ...[...numbers, -100.01, 100.5].flatMap((v) => [
    ['add_shadow_highlight', 0, v, 0],
    ['add_shadow_highlight', 0, 0, v],
  ]),
  ...colors.map((c) => ['add_photo_filter', 0, c, 25, true]),
  ...[...numbers, -0.01, 100.5].map((v) => ['add_photo_filter', 0, '#ec8a00', v, true]),
  ...[undefined, null, 0, 1, 'true', 'false', new Boolean(true)].map((v) => ['add_photo_filter', 0, '#ec8a00', 25, v]),
  // The existing generic wrapper keeps its kinds, so its JS contract is unchanged.
  ['add_adjustment', 0, 'shadow-highlight', 0, 0],
  ['add_adjustment', 0, 'photo-filter', 25],
]
for (const [name, ...args] of rejected) assert.throws(() => d[name](...args), `${name} ${args}`)
d.begin(24, 44, 1)
assert.throws(() => d.add_shadow_highlight(0, 10, 0))
assert.throws(() => d.add_photo_filter(0, '#ec8a00', 25, true))
d.cancel()
assert.equal(d.adjustment_count(0), 0)
// A failed edit that touched history would have cleared the redo stack.
assert(d.redo())
assert.equal(d.adjustment_count(0), 1)
d.free()
console.log('Refused layer indexes, numbers, colors, booleans and gestures left history intact')
