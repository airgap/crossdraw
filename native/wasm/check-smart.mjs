// Checks the SmartPngCopy binding against a document written by the browser's own encoder.
// Sources are written and read with the web's own base64 helpers from smart-object.ts, so no
// Canvas or ImageData is needed, and every save is read back with the browser reader.
// Usage: bun wasm/check-smart.mjs [path/to/crossdraw_wasm.js]   (default: wasm/pkg)
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { deflateSync } from 'node:zlib'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'

assert.ok(globalThis.Bun, 'Run this check with bun')
const glue = process.argv[2]
  ? resolve(process.argv[2])
  : fileURLToPath(new URL('./pkg/crossdraw_wasm.js', import.meta.url))
const wasm = await import(pathToFileURL(glue).href)
// The web target needs its module bytes; the nodejs target loads itself.
if (typeof wasm.default === 'function') {
  await wasm.default({ module_or_path: readFileSync(glue.replace(/\.js$/, '_bg.wasm')) })
}
const { SmartPngCopy } = wasm

// From here on nothing may reach the network.
const reached = []
for (const name of ['fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource']) {
  globalThis[name] = function () {
    reached.push(name)
    throw new Error(`${name} is not allowed in this check`)
  }
}

// Only the source helpers are taken: the module's other imports need the app's store and Canvas.
const web = readFileSync(new URL('../../src/layers/smart-object.ts', import.meta.url), 'utf8')
const start = web.indexOf('const maxEncodedSource')
const end = web.indexOf('\n/**', start)
assert.ok(start >= 0 && end > start, 'the source helpers are missing from smart-object.ts')
const js = new Bun.Transpiler({ loader: 'ts' }).transformSync(web.slice(start, end))
const { decodeSource, encodeSource } = new Function(
  `${js.replace(/\bexport\s+(?=function\b)/g, '')}\nreturn { decodeSource, encodeSource }`,
)()

// Rust errors arrive as thrown strings, not Error objects.
function fails(run, text) {
  let error
  try {
    run()
  } catch (e) {
    error = e
  }
  assert.notEqual(error, undefined, `expected a failure mentioning ${text}`)
  assert.ok(String(error).includes(text), `${String(error)} should mention ${text}`)
}

function changed(a, b) {
  assert.equal(a.length, b.length)
  return [...a.keys()].filter((i) => a[i] !== b[i])
}

const parse = (bytes) => parseDocument(new Uint8Array(bytes).buffer)
const encode = (doc, chunks) => new Uint8Array(encodeDocument(doc, (id) => chunks[id]))

// base64ToImageData's checks, without the ImageData it wraps the bytes in.
function webPixels(layer) {
  assert.equal(layer.sourceType, 'embedded')
  const bytes = decodeSource(layer.embeddedData.data)
  assert.equal(bytes.length, layer.cachedWidth * layer.cachedHeight * 4)
  return bytes
}

const crcTable = Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
  return n >>> 0
})
const crc32 = (bytes) => {
  let c = ~0
  for (const b of bytes) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8)
  return ~c >>> 0
}
const chunk = (type, data) => {
  const out = Buffer.alloc(12 + data.length)
  out.writeUInt32BE(data.length, 0)
  out.write(type, 4, 'latin1')
  out.set(data, 8)
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length)
  return out
}
const samples = { 0: 1, 2: 3, 4: 2, 6: 4 }
// Extra chunks go between IHDR and IDAT.
function encodePng(width, height, data, { color = 6, depth = 8, extra = [] } = {}) {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([depth, color, 0, 0, 0], 8)
  const stride = (width * samples[color] * depth) / 8
  assert.equal(data.length, stride * height)
  const rows = Buffer.alloc((stride + 1) * height)
  for (let y = 0; y < height; y++) rows.set(data.subarray(y * stride, (y + 1) * stride), y * (stride + 1) + 1)
  return new Uint8Array(
    Buffer.concat([
      Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
      chunk('IHDR', header),
      ...extra,
      chunk('IDAT', deflateSync(rows)),
      chunk('IEND', Buffer.alloc(0)),
    ]),
  )
}

const pattern = (length, f) => Uint8Array.from({ length }, (_, i) => f(i) & 255)
const W = 40
const H = 30
// Varied alpha, including color under zero alpha, which premultiplying would lose.
const photoPixels = pattern(W * H * 4, (i) => i * 7 + 3)
const freshPixels = pattern(W * H * 4, (i) => (i % 4 === 3 ? (i >> 2) % 256 : i * 13 + 1))
const logoPixels = Uint8Array.from([255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 9, 9, 9, 255])
const paint = { width: 2, height: 1, data: Uint8Array.from([1, 2, 3, 4, 5, 6, 7, 8]) }

const transform = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
const base = (id, name, type, extra) => ({
  id,
  name,
  type,
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal',
  transform,
  effects: [],
  ...extra,
})
// The shape createSmartObject writes: base64 of raw RGBA under format 'png'.
const smart = (id, name, width, height, data, extra = {}) =>
  base(id, name, 'smart-object', {
    sourceType: 'embedded',
    embeddedData: { format: 'png', data, originalWidth: width, originalHeight: height },
    cachedWidth: width,
    cachedHeight: height,
    smartFilters: [],
    ...extra,
  })
const stamp = '2026-12-14T00:00:00.000Z'

// A warped, filtered photo inside a group beside a locked raster, a linked logo, and a
// placeholder createSmartObject leaves empty when it cannot rasterise a vector; a second
// board holds a small logo.
function design() {
  return {
    id: 'smart-doc',
    metadata: { title: 'Smart', author: 'Ada', created: stamp, modified: stamp, colorspace: 'srgb', width: 64, height: 64 },
    artboards: [
      {
        id: 'front',
        name: 'Front',
        x: 0,
        y: 0,
        width: 64,
        height: 64,
        backgroundColor: '#ffffff',
        layers: [
          base('paint', 'Paint', 'raster', { locked: true, imageChunkId: 'paint-chunk', width: 2, height: 1 }),
          base('panel', 'Panel', 'group', {
            children: [
              smart('photo', 'Photo', W, H, encodeSource(photoPixels), {
                opacity: 0.5,
                transform: { x: 4.5, y: 2, scaleX: 1, scaleY: 1, rotation: 0 },
                sourceWarp: {
                  grid: [
                    [{ x: 0, y: 0 }, { x: W, y: 0 }],
                    [{ x: 0, y: H }, { x: W + 2.5, y: H }],
                  ],
                },
                smartFilters: [
                  { id: 'soften', type: 'blur', enabled: true, opacity: 1, params: { kind: 'blur', radius: 2, quality: 'medium' } },
                ],
              }),
            ],
          }),
          base('linked', 'Linked', 'smart-object', {
            sourceType: 'linked',
            linkedPath: 'logo.png',
            linkedHash: 'abc123',
            cachedWidth: 2,
            cachedHeight: 2,
          }),
          smart('placeholder', 'Smart Object (Shape)', 100, 100, ''),
        ],
      },
      {
        id: 'back',
        name: 'Back',
        x: 80,
        y: 0,
        width: 16,
        height: 16,
        backgroundColor: '#ffffff',
        layers: [smart('logo', 'Logo', 2, 2, encodeSource(logoPixels))],
      },
    ],
    assets: { colors: [], gradients: [], patterns: [] },
  }
}

const photo = (doc) => doc.artboards[0].layers[1].children[0]
const logo = (doc) => doc.artboards[1].layers[0]
const source = encode(design(), { 'paint-chunk': paint })
const pristine = source.slice()
const before = parse(source)
assert.deepEqual(webPixels(photo(before.document)), photoPixels)
assert.deepEqual(webPixels(logo(before.document)), logoPixels)

// The linked logo and the empty placeholder are not listed.
assert.deepEqual(SmartPngCopy.layers(source), ['Photo · Front', 'Logo · Back'])

{
  const copy = new SmartPngCopy(source, 0)
  const logoReplacement = pattern(16, (i) => 15 - i)
  assert.ok(copy.replace_png(encodePng(W, H, freshPixels)))
  assert.equal(copy.undo_count, 1)
  copy.select(1)
  assert.equal(copy.undo_count, 0)
  assert.equal(copy.modified, true)
  assert.deepEqual(copy.rgba(), logoPixels)
  assert.ok(copy.replace_png(encodePng(2, 2, logoReplacement)))
  const both = copy.save()
  const expected = parse(source)
  photo(expected.document).embeddedData.data = encodeSource(freshPixels)
  logo(expected.document).embeddedData.data = encodeSource(logoReplacement)
  assert.deepEqual(parse(both), expected)
  copy.select(0)
  assert.ok(copy.undo())
  assert.equal(copy.redo_count, 1)
  assert.deepEqual(webPixels(logo(parse(copy.save()).document)), logoReplacement)
  copy.select(1)
  assert.ok(copy.undo())
  assert.deepEqual(copy.save(), source)
  assert.equal(copy.modified, false)
  for (const index of [null, -1, 0.5, '0', 2, 2 ** 32]) {
    assert.throws(() => copy.select(index))
    assert.deepEqual(copy.rgba(), logoPixels)
  }
  assert.equal(copy.redo_count, 1)
  copy.select(0)
  assert.ok(copy.redo())
  copy.select(1)
  assert.ok(copy.redo())
  assert.deepEqual(copy.save(), both)
  assert.ok(copy.undo())
  assert.ok(
    copy.replace_png(
      encodePng(
        2,
        2,
        pattern(16, () => 22),
      ),
    ),
  )
  assert.equal(copy.redo_count, 0)
  copy.select(0)
  assert.ok(copy.undo())
  assert.deepEqual(
    webPixels(logo(parse(copy.save()).document)),
    pattern(16, () => 22),
  )
  const saved = new SmartPngCopy(both, 1)
  assert.equal(saved.undo_count, 0)
  assert.deepEqual(saved.rgba(), logoReplacement)
  saved.select(0)
  assert.deepEqual(saved.rgba(), freshPixels)
  saved.free()
  copy.free()
}

let out
{
  const copy = new SmartPngCopy(source, 0)
  assert.equal(copy.width, W)
  assert.equal(copy.height, H)
  assert.deepEqual(copy.rgba(), photoPixels)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), source)

  // The same pixels are no change, and leave history empty.
  assert.equal(copy.replace_png(encodePng(W, H, photoPixels)), false)
  assert.equal(copy.undo(), false)
  assert.equal(copy.replace_png(encodePng(W, H, freshPixels)), true)
  assert.equal(copy.replace_png(encodePng(W, H, freshPixels)), false)
  assert.deepEqual(copy.rgba(), freshPixels)
  assert.equal(copy.modified, true)

  // Only the photo's base64 characters change, in place.
  out = copy.save()
  const data = photo(before.document).embeddedData.data
  const at = Buffer.from(source).indexOf(Buffer.from(data, 'latin1'))
  assert.ok(at > 16 && at === Buffer.from(source).lastIndexOf(Buffer.from(data, 'latin1')))
  const diff = changed(source, out)
  assert.ok(diff.length > 0 && diff.every((i) => i >= at && i < at + data.length))

  // The browser reader sees the new pixels and an otherwise identical document: metadata,
  // the warp, smart filters, the locked raster's chunk, the linked logo and the other board.
  const after = parse(out)
  const expected = parse(source).document
  photo(expected).embeddedData.data = encodeSource(freshPixels)
  assert.deepEqual(after.document, expected)
  assert.deepEqual(after.document.metadata, before.document.metadata)
  assert.deepEqual(after.chunks, before.chunks)
  assert.deepEqual(webPixels(photo(after.document)), freshPixels)
  assert.deepEqual(webPixels(logo(after.document)), logoPixels)

  // A browser save of what it read is the same file, and reopening returns it unchanged.
  assert.deepEqual(encode(after.document, after.chunks), out)
  assert.deepEqual(SmartPngCopy.layers(out), SmartPngCopy.layers(source))
  const reopened = new SmartPngCopy(out, 0)
  assert.deepEqual(reopened.rgba(), freshPixels)
  assert.equal(reopened.modified, false)
  assert.deepEqual(reopened.save(), out)

  assert.equal(copy.undo(), true)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.rgba(), photoPixels)
  assert.deepEqual(copy.save(), source)
  assert.equal(copy.undo(), false)
  assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), out)
  assert.equal(copy.redo(), false)

  // A new replacement after an undo drops the redo branch.
  assert.equal(copy.undo(), true)
  assert.equal(copy.replace_png(encodePng(W, H, pattern(W * H * 4, () => 77))), true)
  assert.equal(copy.redo(), false)

  // Choosing the source pixels again restores the source bytes.
  assert.equal(copy.replace_png(encodePng(W, H, photoPixels)), true)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), source)
}

{
  // An RGB PNG on the other board gains opaque alpha and leaves the photo alone.
  const copy = new SmartPngCopy(source, 1)
  assert.deepEqual([copy.width, copy.height], [2, 2])
  const rgb = Uint8Array.from([10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120])
  assert.equal(copy.replace_png(encodePng(2, 2, rgb, { color: 2 })), true)
  const opaque = Uint8Array.from([10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255])
  assert.deepEqual(copy.rgba(), opaque)
  const after = parse(copy.save())
  const expected = parse(source).document
  logo(expected).embeddedData.data = encodeSource(opaque)
  assert.deepEqual(after.document, expected)
  assert.deepEqual(webPixels(photo(after.document)), photoPixels)
}

{
  // A view into a larger buffer reads only its own bytes and writes none.
  const padded = new Uint8Array(source.length + 8).fill(0xee)
  padded.set(source, 4)
  const view = padded.subarray(4, 4 + source.length)
  assert.deepEqual(SmartPngCopy.layers(view), SmartPngCopy.layers(source))
  const copy = new SmartPngCopy(view, 0)
  assert.equal(copy.replace_png(encodePng(W, H, freshPixels)), true)
  assert.deepEqual(copy.save(), out)
  assert.deepEqual([...padded.subarray(0, 4), ...padded.subarray(-4)], new Array(8).fill(0xee))
  assert.deepEqual(view, source)
}

{
  // Refused PNGs leave the pixels, the saved bytes and both history stacks as they were.
  const copy = new SmartPngCopy(source, 0)
  assert.equal(copy.replace_png(encodePng(W, H, freshPixels)), true)
  assert.equal(copy.undo(), true)
  const good = encodePng(W, H, freshPixels)
  const corrupt = good.slice()
  corrupt[corrupt.length - 20] ^= 0xff
  const actl = Buffer.alloc(8)
  actl.writeUInt32BE(1, 0)
  const fctl = Buffer.alloc(26)
  fctl.writeUInt32BE(W, 4)
  fctl.writeUInt32BE(H, 8)
  fctl.writeUInt16BE(1, 20)
  fctl.writeUInt16BE(10, 22)
  const detached = good.slice()
  structuredClone(detached.buffer, { transfer: [detached.buffer] })
  const color = 'Use a static, 8-bit sRGB PNG'
  const cases = [
    ['empty', new Uint8Array(0), 'Not a PNG file'],
    ['detached', detached, 'Not a PNG file'],
    ['JPEG', Uint8Array.from([0xff, 0xd8, 0xff, 0xe0, 0, 16, 74, 70, 73, 70]), 'Not a PNG file'],
    ['short', encodePng(W, H - 1, freshPixels.subarray(0, W * (H - 1) * 4)), `The PNG must be ${W}×${H} pixels`],
    ['narrow', encodePng(H, W, freshPixels), `The PNG must be ${W}×${H} pixels`],
    ['16-bit', encodePng(W, H, new Uint8Array(W * H * 8), { depth: 16 }), color],
    ['iCCP', encodePng(W, H, freshPixels, { extra: [chunk('iCCP', Buffer.from('broken'))] }), color],
    ['gAMA', encodePng(W, H, freshPixels, { extra: [chunk('gAMA', Buffer.from([0, 0, 0xb1, 0x8f]))] }), color],
    ['eXIf', encodePng(W, H, freshPixels, { extra: [chunk('eXIf', Buffer.from('II*\0'))] }), color],
    ['APNG', encodePng(W, H, freshPixels, { extra: [chunk('acTL', actl), chunk('fcTL', fctl)] }), color],
    ['truncated', good.subarray(0, -20), 'Truncated PNG chunk'],
    ['corrupt', corrupt, 'Invalid PNG'],
    ['oversized', new Uint8Array(16 * 1024 * 1024 + 1), 'Expected png to be a Uint8Array of at most 16 MiB'],
  ]
  for (const input of ['PNG', [...good], good.buffer, new DataView(good.buffer), new Uint8ClampedArray(good), null, undefined, {}]) {
    cases.push([String(input), input, 'Expected png to be a Uint8Array'])
  }
  for (const [label, png, text] of cases) {
    fails(() => copy.replace_png(png), text)
    assert.equal(copy.modified, false, label)
    assert.equal(copy.undo(), false, label)
    assert.deepEqual(copy.rgba(), photoPixels, label)
    assert.deepEqual(copy.save(), source, label)
  }
  fails(() => copy.replace_png(), 'Expected png to be a Uint8Array')
  assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), out)
}

{
  // Sources the engine cannot replace without desyncing the web are not listed.
  const unsupported = [
    ['linked', (d) => Object.assign(photo(d), { sourceType: 'linked', linkedPath: 'photo.png' })],
    ['jpg', (d) => (photo(d).embeddedData.format = 'jpg')],
    ['psd', (d) => (photo(d).embeddedData.format = 'psd')],
    ['design', (d) => (photo(d).embeddedData.format = 'design')],
    ['nested project', (d) => (photo(d).embeddedData.project = encodeSource(Uint8Array.from([1, 2, 3])))],
    ['empty data', (d) => (photo(d).embeddedData.data = '')],
    ['short data', (d) => (photo(d).embeddedData.data = encodeSource(photoPixels.subarray(4)))],
    ['no embedded data', (d) => delete photo(d).embeddedData],
    ['cached size', (d) => (photo(d).cachedWidth = W + 1)],
    ['original size', (d) => (photo(d).embeddedData.originalHeight = H - 1)],
    ['locked', (d) => (photo(d).locked = true)],
    ['locked group', (d) => (d.artboards[0].layers[1].locked = true)],
  ]
  for (const [label, mutate] of unsupported) {
    const doc = design()
    mutate(doc)
    const file = encode(doc, { 'paint-chunk': paint })
    assert.deepEqual(SmartPngCopy.layers(file), ['Logo · Back'], label)
    assert.deepEqual(new SmartPngCopy(file, 0).rgba(), logoPixels, label)
    fails(() => new SmartPngCopy(file, 1), 'Choose a listed smart object')
  }

  // Web placement converts sources into the working profile, which native cannot.
  for (const colorspace of ['p3', 'adobe-rgb']) {
    const doc = design()
    doc.metadata.colorspace = colorspace
    const file = encode(doc, { 'paint-chunk': paint })
    assert.deepEqual(SmartPngCopy.layers(file), [], colorspace)
    fails(() => new SmartPngCopy(file, 0), 'Choose a listed smart object')
  }

  // A document without smart objects lists nothing.
  const plain = design()
  plain.artboards[1].layers = []
  plain.artboards[0].layers = plain.artboards[0].layers.slice(0, 1)
  const file = encode(plain, { 'paint-chunk': paint })
  assert.deepEqual(SmartPngCopy.layers(file), [])
  fails(() => new SmartPngCopy(file, 0), 'Choose a listed smart object')
}

{
  // Bad indices and files are refused before anything is copied or opened.
  for (const index of [2, 1000]) fails(() => new SmartPngCopy(source, index), 'Choose a listed smart object')
  for (const index of [-1, 0.5, NaN, Infinity, '0', null, undefined, {}, [0], 0n, true]) {
    fails(() => new SmartPngCopy(source, index), 'Expected a non-negative integer layer index')
  }
  for (const file of ['DESIGN', [...source], source.buffer, new DataView(source.buffer), null, undefined]) {
    fails(() => new SmartPngCopy(file, 0), 'Expected file to be a Uint8Array')
    fails(() => SmartPngCopy.layers(file), 'Expected file to be a Uint8Array')
  }
  const huge = new Uint8Array(16 * 1024 * 1024 + 1)
  fails(() => new SmartPngCopy(huge, 0), 'Expected file to be a Uint8Array of at most 16 MiB')
  fails(() => SmartPngCopy.layers(huge), 'Expected file to be a Uint8Array of at most 16 MiB')
  for (const file of [source.subarray(0, -1), new Uint8Array(0)]) {
    fails(() => new SmartPngCopy(file, 0), 'Expected a complete uncompressed .crow v3 file')
    fails(() => SmartPngCopy.layers(file), 'Expected a complete uncompressed .crow v3 file')
  }
}

// The caller's bytes were never written, and nothing reached the network.
assert.deepEqual(source, pristine)
assert.deepEqual(reached, [])

console.log('SmartPngCopy checks passed')
