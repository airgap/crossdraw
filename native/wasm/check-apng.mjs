import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { inflateSync } from 'node:zlib'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const open = (name) => new Ink(readFileSync(new URL(`../fixtures/${name}.crow`, import.meta.url)))

// Computed here so a CRC bug in the encoder cannot also hide in the check.
const table = Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
  return n >>> 0
})
const crc32 = (bytes) => ~bytes.reduce((c, b) => table[(c ^ b) & 255] ^ (c >>> 8), ~0) >>> 0
assert.equal(crc32(Buffer.from('IEND')), 0xae426082)

// Decoding by hand checks the bytes themselves, not what a lenient decoder accepts.
function unfilter(raw, width, height) {
  const stride = width * 4
  const out = new Uint8Array(stride * height)
  for (let y = 0, i = 0; y < height; y++) {
    const type = raw[i++]
    assert.ok(type <= 4)
    for (let x = 0, at = y * stride; x < stride; x++, at++, i++) {
      const a = x >= 4 ? out[at - 4] : 0
      const b = y ? out[at - stride] : 0
      const c = x >= 4 && y ? out[at - stride - 4] : 0
      const p = a + b - c
      const [pa, pb, pc] = [a, b, c].map((v) => Math.abs(p - v))
      out[at] = raw[i] + [0, a, b, (a + b) >> 1, pa <= pb && pa <= pc ? a : pb <= pc ? b : c][type]
    }
  }
  return out
}

function frames(file, ink, delays = []) {
  const png = Buffer.from(file)
  assert.deepEqual([...png.subarray(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10])
  const chunks = []
  for (let at = 8; at < png.length; ) {
    const end = at + 8 + png.readUInt32BE(at)
    assert.equal(png.readUInt32BE(end), crc32(png.subarray(at + 4, end)))
    chunks.push({ type: png.toString('latin1', at + 4, at + 8), data: png.subarray(at + 8, end) })
    at = end + 4
  }
  const { width, height } = ink
  const count = ink.frame_count()
  const pairs = Array(count - 1).fill(['fcTL', 'fdAT']).flat()
  assert.deepEqual(
    chunks.map((c) => c.type),
    ['IHDR', 'acTL', 'fcTL', 'IDAT', ...pairs, 'IEND'],
  )
  const [ihdr, actl] = chunks
  assert.deepEqual([ihdr.data.readUInt32BE(0), ihdr.data.readUInt32BE(4), ...ihdr.data.subarray(8)], [width, height, 8, 6, 0, 0, 0])
  // Zero plays means forever, and both fixtures loop.
  assert.deepEqual([actl.data.readUInt32BE(0), actl.data.readUInt32BE(4), actl.data.length], [count, 0, 8])
  assert.equal(chunks.at(-1).data.length, 0)
  return Array.from({ length: count }, (_, k) => {
    const control = chunks[2 + 2 * k].data
    let data = chunks[3 + 2 * k].data
    if (k) {
      assert.equal(data.readUInt32BE(0), 2 * k)
      data = data.subarray(4)
    }
    const fields = [0, 4, 8, 12, 16].map((o) => control.readUInt32BE(o))
    fields.push(control.readUInt16BE(20), control.readUInt16BE(22), control[24], control[25], control.length)
    // Full-canvas frames with dispose none and blend source, as the web's animatedPng writes.
    const delay = delays[k] ?? [ink.frame_duration(k), 1000]
    assert.deepEqual(fields, [Math.max(0, 2 * k - 1), width, height, 0, 0, ...delay, 0, 0, 26])
    const rgba = unfilter(inflateSync(data), width, height)
    assert.deepEqual(rgba, ink.frame_pixels(k))
    return rgba
  })
}

const state = (ink) => [
  ink.current_frame(),
  ink.pixels(),
  ...Array.from({ length: ink.frame_count() }, (_, i) => [ink.frame_duration(i), ink.frame_pixels(i)]),
]

// Exact bytes after every step show export itself never enters history.
function replay(ink, history) {
  for (let i = history.length - 2; i >= 0; i--) {
    assert.ok(ink.undo())
    assert.deepEqual(ink.animated_png(), history[i])
  }
  for (const file of history.slice(1)) {
    assert.ok(ink.redo())
    if (file) assert.deepEqual(ink.animated_png(), file)
    else assert.throws(() => ink.animated_png(), /APNG timing/)
  }
  assert.equal(ink.redo(), false)
}

const still = open('pressure')
assert.equal(still.frame_count(), 0)
assert.throws(() => still.animated_png(), /Select an existing frame/)
still.free()

const shared = open('animation')
assert.equal(shared.has_cels(), false)
assert.equal(shared.frame_count(), 2)
const before = state(shared)
const original = shared.animated_png()
const plain = frames(original, shared)
assert.deepEqual(state(shared), before)
assert.deepEqual(shared.animated_png(), original)
const history = [original]
shared.set_brush(0x000000, 3)
shared.add_shape('line', Float32Array.of(1, 1, shared.width - 2, shared.height - 2))
history.push(shared.animated_png())
// A layer without frame overrides is shared, so the line reaches every frame.
frames(history.at(-1), shared).forEach((rgba, k) => assert.notDeepEqual(rgba, plain[k]))
assert.equal(shared.current_frame(), 1)
shared.select_frame(0)
assert.equal(shared.current_frame(), 0)
assert.deepEqual(shared.animated_png(), history.at(-1))
history.push(history.at(-1))
shared.select_frame(1)
assert.deepEqual(shared.animated_png(), history.at(-1))
history.push(history.at(-1))
for (const [ms, delay] of [
  [0, [1, 12]],
  [20, [20, 1000]],
  [65535, [65535, 1000]],
  [65536, [8192, 125]],
  [600000, [600, 1]],
]) {
  shared.set_frame_duration(ms)
  history.push(shared.animated_png())
  frames(history.at(-1), shared, [undefined, delay])
}
shared.set_frame_duration(65537)
assert.throws(() => shared.animated_png(), /APNG timing/)
history.push(null)
replay(shared, history)
assert.ok(shared.undo())
shared.begin(1, 1, 1)
assert.throws(() => shared.animated_png(), /Finish painting/)
shared.cancel()
const sharedCopy = new Ink(shared.save())
assert.deepEqual(sharedCopy.animated_png(), history.at(-2))
sharedCopy.free()
shared.free()
console.log('Shared APNG chunks, CRC32, exact delays, pixels, refusals, history and reopen passed')

const cels = open('independent')
assert.equal(cels.has_cels(), true)
assert.equal(cels.current_frame(), 1)
const celFile = cels.animated_png()
const [first, second] = frames(celFile, cels)
assert.notDeepEqual(first, second)
const celHistory = [celFile]
// Which cel is on the board must not change the file.
cels.select_frame(0)
assert.deepEqual(cels.animated_png(), celFile)
celHistory.push(celFile)
cels.set_brush(0x000000, 3)
cels.add_shape('line', Float32Array.of(1, 1, cels.width - 2, cels.height - 2))
celHistory.push(cels.animated_png())
const drawn = frames(celHistory.at(-1), cels)
assert.notDeepEqual(drawn[0], first)
assert.deepEqual(drawn[1], second)
// With cels a captured frame is another exposure of the board's drawing.
assert.equal(cels.capture_frame(250), 2)
celHistory.push(cels.animated_png())
const exposed = frames(celHistory.at(-1), cels)
assert.deepEqual(exposed[2], exposed[0])
cels.add_shape('line', Float32Array.of(1, cels.height - 2, cels.width - 2, 1))
celHistory.push(cels.animated_png())
const edited = frames(celHistory.at(-1), cels)
assert.notDeepEqual(edited[0], drawn[0])
assert.deepEqual(edited[2], edited[0])
assert.deepEqual(edited[1], second)
replay(cels, celHistory)
cels.clear_frames()
assert.throws(() => cels.animated_png(), /Select an existing frame/)
assert.ok(cels.undo())
assert.deepEqual(cels.animated_png(), celHistory.at(-1))
const celsCopy = new Ink(cels.save())
assert.equal(celsCopy.has_cels(), true)
assert.deepEqual(celsCopy.animated_png(), celHistory.at(-1))
celsCopy.free()
cels.free()
console.log('Independent and exposed cel APNG frames, history, clear and reopen passed')

const paint = open('raster-cels')
const paintHistory = [paint.animated_png()]
const originals = frames(paintHistory[0], paint)
assert.equal(paint.copy_frame(1), 2)
paintHistory.push(paint.animated_png())
assert.deepEqual(frames(paintHistory.at(-1), paint), [...originals, originals[1]])
paint.set_brush(0x2948b9, 2)
paint.fill_raster(0, 0, 0, false, 0, 1, false)
paintHistory.push(paint.animated_png())
const painted = frames(paintHistory.at(-1), paint)
assert.deepEqual(painted.slice(0, 2), originals)
assert.notDeepEqual(painted[2], originals[1])
assert.deepEqual([...painted[2].slice(0, 4)], [41, 72, 185, 255])
replay(paint, paintHistory)
const reopenedPaint = new Ink(paint.save())
assert.deepEqual(state(reopenedPaint), state(paint))
assert.deepEqual(reopenedPaint.animated_png(), paintHistory.at(-1))
reopenedPaint.free()
paint.free()
console.log('Independent raster cels, APNG pixels, history, and saved copy passed')
