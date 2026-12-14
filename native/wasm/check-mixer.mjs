import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { applyBlackWhiteMixer, applyChannelMixer } from '../../src/filters/color-adjust.ts'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/shapes.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(fixture).buffer)
const id = document.artboards[0].layers[0].imageChunkId
const { width, height } = chunks[id]

function canvas() {
  const rgba = new Uint8ClampedArray(width * height * 4)
  let seed = 0x2f6e2b1
  const next = () => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) >>> 24
  for (let i = 0; i < rgba.length; i += 4) rgba.set([next(), next(), next(), 1 + (next() % 255)], i)
  // Channel extremes and the colors the engine tests pin.
  rgba.set([0, 0, 0, 255, 255, 255, 255, 255, 100, 200, 50, 255, 18, 52, 86, 200, 255, 0, 255, 1])
  const ink = new Ink(
    new Uint8Array(encodeDocument(document, (k) => (k === id ? { width, height, data: rgba } : undefined))),
  )
  const layer = 0
  return { ink, layer, base: ink.layer_pixels(layer) }
}

// ── Web reference ─────────────────────────────────────────────

const gray = ([r, g, b]) => [r, g, b, r, g, b, r, g, b]
function webMix(ink, pixels, [rr, rg, rb, gr, gg, gb, br, bg, bb]) {
  const image = { data: new Uint8ClampedArray(pixels), width: ink.width, height: ink.height }
  const { data } = applyChannelMixer(image, { rr, rg, rb, gr, gg, gb, br, bg, bb })
  return new Uint8Array(data.buffer, data.byteOffset, data.length)
}

/** '' when equal, otherwise the first differing pixel. */
function mismatch(actual, expected) {
  if (actual.length !== expected.length) return `length ${actual.length} vs ${expected.length}`
  for (let i = 0; i < actual.length; i++) {
    if (actual[i] !== expected[i]) {
      const p = i - (i % 4)
      return `pixel ${p / 4}: got ${[...actual.subarray(p, p + 4)]} want ${[...expected.subarray(p, p + 4)]}`
    }
  }
  return ''
}

const MAX = Number.MAX_VALUE
const MIX = [0.5, 0.5, 0, -1, 2, 0, 0.25, 0.25, 0.5]
const GREY = [0.5, 0.25, -0.25]
const matrices = [
  [1, 0, 0, 0, 1, 0, 0, 0, 1],
  [0, 0, 1, 0, 1, 0, 1, 0, 0],
  MIX,
  [0.3, -0.7, 1.9, 1 / 3, 1 / 3, 1 / 3, -0.125, 1.0000001, 0.62],
  [-0, 0, 1, -0, 1, -0, 1, 0, -0],
  // inf - inf is NaN, which both sides store as 0.
  [MAX, -MAX, 0, MAX, 0, 0, -MAX, 0, 0],
]
const grays = [[0.2126, 0.7152, 0.0722], GREY, [-1, 0, 0], [0.3, -0.7, 1.9], [1e9, -1e9, 0.5]]
const forms = {
  array: (w) => [...w],
  Float64Array: (w) => new Float64Array(w),
  'offset Float64Array': (w) => new Float64Array([9, ...w, 9]).subarray(1, w.length + 1),
}

// ── Byte agreement ────────────────────────────────────────────

for (const [form, wrap] of Object.entries(forms)) {
  {
    for (const m of matrices) {
      const { ink, layer, base } = canvas()
      ink.add_channel_matrix(layer, wrap(m))
      assert.equal(ink.adjustment_count(layer), 1)
      assert.equal(mismatch(ink.layer_pixels(layer), webMix(ink, base, m)), '')
    }
  }

  {
    for (const g of grays) {
      const { ink, layer, base } = canvas()
      ink.add_channel_gray(layer, wrap(g))
      assert.equal(mismatch(ink.layer_pixels(layer), webMix(ink, base, gray(g))), '')
    }
  }
}

{
  const a = canvas()
  a.ink.add_channel_matrix(a.layer, MIX)
  a.ink.add_channel_gray(a.layer, GREY)
  const b = canvas()
  b.ink.add_channel_gray(b.layer, GREY)
  b.ink.add_channel_matrix(b.layer, MIX)
  const matrixFirst = webMix(a.ink, webMix(a.ink, a.base, MIX), gray(GREY))
  const grayFirst = webMix(b.ink, webMix(b.ink, b.base, gray(GREY)), MIX)
  assert.notEqual(mismatch(matrixFirst, grayFirst), '')
  assert.equal(mismatch(a.ink.layer_pixels(a.layer), matrixFirst), '')
  assert.equal(mismatch(b.ink.layer_pixels(b.layer), grayFirst), '')
}

// ── History and reopen ────────────────────────────────────────

{
  const { ink, layer, base } = canvas()
  ink.add_channel_matrix(layer, MIX)
  const one = ink.layer_pixels(layer)
  ink.add_channel_gray(layer, new Float64Array(GREY))
  const two = ink.layer_pixels(layer)
  assert.equal(mismatch(two, webMix(ink, webMix(ink, base, MIX), gray(GREY))), '')

  assert.equal(ink.undo(), true)
  assert.equal(ink.adjustment_count(layer), 1)
  assert.equal(mismatch(ink.layer_pixels(layer), one), '')
  assert.equal(ink.undo(), true)
  assert.equal(ink.adjustment_count(layer), 0)
  assert.equal(mismatch(ink.layer_pixels(layer), base), '')
  assert.equal(ink.redo(), true)
  assert.equal(mismatch(ink.layer_pixels(layer), one), '')
  assert.equal(ink.redo(), true)
  assert.equal(mismatch(ink.layer_pixels(layer), two), '')
  assert.equal(ink.redo(), false)

  const reopened = new Ink(ink.save())
  assert.equal(reopened.layer_count(), ink.layer_count())
  assert.equal(reopened.adjustment_count(layer), 2)
  assert.equal(mismatch(reopened.layer_pixels(layer), two), '')
  // Order survives too: a third mixer stacks after the reopened two.
  reopened.add_channel_matrix(layer, matrices[1])
  assert.equal(mismatch(reopened.layer_pixels(layer), webMix(ink, two, matrices[1])), '')

  assert.equal(ink.undo(), true)
  const single = new Ink(ink.save())
  assert.equal(single.adjustment_count(layer), 1)
  assert.equal(mismatch(single.layer_pixels(layer), one), '')
}

// ── Rejections ────────────────────────────────────────────────

{
  const { ink, layer, base } = canvas()
  ink.add_channel_gray(layer, GREY)
  const kept = ink.layer_pixels(layer)

  const shape = (n) =>
    `Expected channel ${n === 3 ? 'gray' : 'matrix'} weights to be an array or Float64Array of ${n} numbers`
  const FINITE = 'Channel mixer weights must be finite numbers'
  const revoked = Proxy.revocable([1, 0, 0], {})
  revoked.revoke()
  const getter = [1, 0, 0]
  Object.defineProperty(getter, 1, {
    get: () => {
      throw new Error('getter ran')
    },
  })
  const lengthTrap = new Proxy([1, 0, 0], {
    get: (t, k, r) => {
      if (k === 'length') throw new Error('trap ran')
      return Reflect.get(t, k, r)
    },
  })
  const huge = []
  huge.length = 2 ** 32 - 1
  const detached = new Float64Array(3)
  structuredClone(detached.buffer, { transfer: [detached.buffer] })

  const malformed = (n) => [
    [],
    new Array(n - 1).fill(0),
    new Array(n + 1).fill(0),
    new Array(n === 3 ? 9 : 3).fill(0),
    ['1', ...new Array(n - 1).fill(0)],
    [null, ...new Array(n - 1).fill(0)],
    [undefined, ...new Array(n - 1).fill(0)],
    [true, ...new Array(n - 1).fill(0)],
    [1n, ...new Array(n - 1).fill(0)],
    [{ valueOf: () => 1 }, ...new Array(n - 1).fill(0)],
    new Array(n),
    new Float32Array(n),
    new Int32Array(n),
    new Uint8Array(n),
    new BigInt64Array(n),
    new DataView(new ArrayBuffer(n * 8)),
    { length: n, ...new Array(n).fill(0) },
    '1'.repeat(n),
    n,
    null,
    undefined,
    revoked.proxy,
    lengthTrap,
    huge,
    detached,
    ...(n === 3 ? [getter] : []),
  ]
  const nonFinite = (n) =>
    [NaN, Infinity, -Infinity].flatMap((bad) => [
      Object.assign(new Array(n).fill(0), { [n - 1]: bad }),
      Object.assign(new Float64Array(n), { 0: bad }),
    ])
  const add = { 3: (i, w) => ink.add_channel_gray(i, w), 9: (i, w) => ink.add_channel_matrix(i, w) }
  const cases = [3, 9].flatMap((n) => [
    ...malformed(n).map((w) => [n, layer, w, shape(n)]),
    ...nonFinite(n).map((w) => [n, layer, w, FINITE]),
    ...[-1, 0.5, '0', null, undefined, 2 ** 53].map((i) => [
      n,
      i,
      new Array(n).fill(0),
      'non-negative integer layer index',
    ]),
    [n, ink.layer_count(), new Array(n).fill(0), 'Select an existing ink layer'],
  ])

  for (const [n, index, weights, message] of cases) {
    let error
    try {
      add[n](index, weights)
    } catch (e) {
      error = String(e)
    }
    const label = `${n} weights ${typeof weights} at ${String(index)}`
    assert.ok(error?.includes(message), label + ' expected ' + message + ' got ' + error)
    // A throw that unwound past the borrow would make every later call fail.
    assert.equal(ink.adjustment_count(layer), 1)
    assert.equal(mismatch(ink.layer_pixels(layer), kept), '')
  }

  // Only the accepted mixer is on the history stack.
  assert.equal(ink.undo(), true)
  assert.equal(mismatch(ink.layer_pixels(layer), base), '')
  assert.equal(ink.redo(), true)
  assert.equal(ink.redo(), false)
  assert.equal(mismatch(ink.layer_pixels(layer), kept), '')
  assert.equal(new Ink(ink.save()).adjustment_count(layer), 1)
}

{
  const { ink, layer, base } = canvas()
  ink.add_channel_gray(layer, GREY)
  assert.deepEqual([...ink.channel_matrix(layer, 0)], gray(GREY))
  assert.equal(ink.channel_matrix(layer, 1), undefined)
  const mono = ink.layer_pixels(layer)
  ink.set_channel_matrix(layer, 0, MIX)
  const mixed = webMix(ink, base, MIX)
  assert.equal(mismatch(ink.layer_pixels(layer), mixed), '')
  assert.equal(ink.adjustment_count(layer), 1)
  assert.equal(ink.undo(), true)
  assert.equal(mismatch(ink.layer_pixels(layer), mono), '')
  assert.equal(ink.redo(), true)
  assert.equal(mismatch(ink.layer_pixels(layer), mixed), '')
  const reopened = new Ink(ink.save())
  assert.deepEqual([...reopened.channel_matrix(layer, 0)], MIX)
  for (const slot of [1, -1, 0.5, null, '0']) assert.throws(() => reopened.set_channel_matrix(layer, slot, MIX))
  assert.equal(mismatch(reopened.layer_pixels(layer), mixed), '')
}

for (const values of [[-200, 300, 100, 0, -5, 25], [1.5, -2.25, 35, 76.25, -112, 40], [0, 0, 0, 0, 0, 0]]) {
  const { ink, layer, base } = canvas()
  const [reds, yellows, greens, cyans, blues, magentas] = values
  const image = { data: new Uint8ClampedArray(base), width, height }
  const expected = applyBlackWhiteMixer(image, {reds, yellows, greens, cyans, blues, magentas}).data
  ink.add_black_white(layer, values)
  assert.equal(mismatch(ink.layer_pixels(layer), expected), '')
  assert.throws(() => ink.set_channel_matrix(layer, 0, MIX))
  assert.equal(ink.channel_matrix(layer, 0), undefined)
  assert.equal(ink.undo(), true)
  assert.equal(mismatch(ink.layer_pixels(layer), base), '')
  assert.equal(ink.redo(), true)
  assert.equal(mismatch(new Ink(ink.save()).layer_pixels(layer), expected), '')
  for (const bad of [[], [301, 0, 0, 0, 0, 0], [0, 0, 0, NaN, 0, 0]]) assert.throws(() => ink.add_black_white(layer, bad))
}
console.log('Edited mixer and six-channel black and white matched web pixels, history and reopen')
