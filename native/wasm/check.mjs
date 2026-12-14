import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'
import { deflateSync } from 'node:zlib'
import { unpack } from 'msgpackr'

const url = pathToFileURL(process.argv[2])
const { default: init, Ink } = await import(url)
await init({ module_or_path: await readFile(new URL('crossdraw_wasm_bg.wasm', url)) })
const original = await readFile(new URL('../fixtures/pressure.crow', import.meta.url))
assert.throws(() => new Ink(original.subarray(0, -1)))
const ink = new Ink(original)
assert.equal(ink.width, 1024)
assert.equal(ink.height, 768)
const pixels = ink.pixels()
assert.throws(() => ink.import_profiled(ink.png()), /color metadata/)
assert.throws(() => ink.export_profiled(new Uint8Array(), 'jpeg'), /png or tiff/)
assert.throws(() => ink.soft_proof(new Uint8Array()))
for (const x of [-1, 2 ** 32, 0.5, undefined, null, '0']) {
  assert.throws(() => ink.proof_sample(new Uint8Array(), x, 0), /pixel coordinate/)
}
assert.deepEqual(ink.pixels(), pixels)
assert.equal(pixels.length, 1024 * 768 * 4)
assert.ok(ink.undo())
assert.notDeepEqual(ink.pixels(), pixels)
assert.ok(ink.redo())
assert.deepEqual(ink.pixels(), pixels)
const saved = ink.save()
ink.free()
const boards = (file) => unpack(file.subarray(16)).artboards
assert.deepEqual(boards(saved), boards(original))
const reopened = new Ink(saved)
assert.deepEqual(reopened.pixels(), pixels)
reopened.set_brush(0x4b218c, 32)
reopened.begin(24, 44, 0.1)
reopened.push(700, 44, 1)
assert.throws(() => reopened.save())
reopened.cancel()
assert.deepEqual(reopened.pixels(), pixels)
reopened.begin(24, 44, 0.1)
reopened.push(700, 44, 1)
assert.ok(reopened.end())
const added = reopened.pixels()
const index = 4 * (44 * reopened.width + 300)
assert.deepEqual([...added.slice(index, index + 4)], [75, 33, 140, 255])
const edited = reopened.save()
reopened.free()
const copy = new Ink(edited)
assert.deepEqual(copy.pixels(), added)
copy.begin_erase(300, 44)
assert.ok(copy.end())
assert.deepEqual(copy.pixels(), pixels)
assert.ok(copy.undo())
assert.deepEqual(copy.pixels(), added)
assert.ok(copy.redo())
assert.deepEqual(copy.pixels(), pixels)
copy.free()

const ids = (ink) => Array.from({ length: ink.layer_count() }, (_, i) => ink.layer_id(i))
const at = (image, offset = index) => [...image.slice(offset, offset + 4)]
const far = 4 * (44 * 1024 + 600)
const exported = (file) => boards(file)[0].layers.map((layer) => layer.id)
const layered = new Ink(edited)
const below = layered.layer_count()
const purple = below - 1
const top = below
const count = below + 1
layered.set_brush(0x1f8a4c, 16)
layered.begin(300, 10, 1)
layered.push(300, 80, 1)
assert.ok(layered.end())
assert.equal(layered.layer_count(), count)
const crossed = layered.pixels()
assert.deepEqual(at(crossed), [31, 138, 76, 255])
assert.deepEqual(at(crossed, far), [75, 33, 140, 255])
const order = ids(layered)
const names = order.map((_, i) => layered.layer_name(i))
assert.equal(new Set(order).size, count)
for (let i = 0; i < count; i++) {
  assert.equal(typeof order[i], 'string')
  assert.equal(typeof names[i], 'string')
  assert.equal(layered.layer_visible(i), true)
}
assert.equal(layered.layer_id(count), undefined)
assert.equal(layered.layer_name(count), undefined)
assert.equal(layered.layer_visible(count), undefined)
assert.equal(layered.layer_rgb(count), undefined)
assert.equal(layered.layer_rgb(top), 0x1f8a4c)
assert.deepEqual(exported(layered.save()), order)

assert.ok(layered.undo())
assert.deepEqual(layered.pixels(), added)
for (const target of [undefined, null, false, '0', NaN, Infinity, -1, 0.5, 2 ** 32]) {
  assert.equal(layered.layer_id(target), undefined)
  assert.throws(() => layered.toggle_layer(target))
  assert.throws(() => layered.move_layer(target, 1))
  assert.throws(() => layered.move_layer(1, target))
  assert.throws(() => layered.delete_layer(target))
}
assert.throws(() => layered.toggle_layer(below))
assert.throws(() => layered.move_layer(below, 0))
assert.throws(() => layered.move_layer(0, below))
assert.throws(() => layered.delete_layer(below))
layered.begin(24, 100, 1)
layered.push(500, 100, 1)
const drawing = layered.pixels()
assert.throws(() => layered.toggle_layer(0))
assert.throws(() => layered.delete_layer(0))
assert.deepEqual(layered.pixels(), drawing)
layered.cancel()
assert.deepEqual(layered.pixels(), added)
layered.move_layer(0, 0)
assert.deepEqual(ids(layered), order.slice(0, below))
assert.ok(layered.redo())
assert.deepEqual(layered.pixels(), crossed)
assert.deepEqual(ids(layered), order)
layered.begin(24, 100, 1)
assert.throws(() => layered.move_layer(top, 0))
layered.cancel()
assert.deepEqual(ids(layered), order)
assert.deepEqual(layered.pixels(), crossed)

layered.toggle_layer(top)
assert.equal(layered.layer_visible(top), false)
assert.deepEqual(layered.pixels(), added)
layered.toggle_layer(purple)
assert.equal(layered.layer_visible(purple), false)
assert.deepEqual(layered.pixels(), pixels)
layered.begin_erase(300, 44)
assert.ok(layered.end())
assert.deepEqual(ids(layered), order)
assert.ok(layered.undo())
assert.equal(layered.layer_visible(purple), true)
assert.equal(layered.layer_visible(top), false)
assert.deepEqual(layered.pixels(), added)

const hidden = layered.save()
assert.deepEqual(exported(hidden), order)
const restored = new Ink(hidden)
assert.deepEqual(ids(restored), order)
assert.deepEqual(
  order.map((_, i) => restored.layer_name(i)),
  names,
)
assert.equal(restored.layer_visible(top), false)
assert.equal(restored.layer_visible(purple), true)
assert.deepEqual(restored.pixels(), added)
restored.delete_layer(top)
assert.deepEqual(ids(restored), order.slice(0, top))
assert.deepEqual(restored.pixels(), added)
assert.ok(restored.undo())
assert.deepEqual(ids(restored), order)
assert.equal(restored.layer_visible(top), false)
// Project files store the hidden stroke. Only private drafts include the edit stack.
restored.toggle_layer(top)
assert.ok(restored.undo())
assert.equal(restored.layer_visible(top), false)
assert.ok(restored.redo())
assert.equal(restored.layer_visible(top), true)
assert.deepEqual(restored.pixels(), crossed)
restored.free()

layered.toggle_layer(top)
assert.deepEqual(layered.pixels(), crossed)
layered.move_layer(top, 0)
const sunk = [order[top], ...order.slice(0, top)]
assert.deepEqual(ids(layered), sunk)
const underneath = layered.pixels()
assert.deepEqual(at(underneath), [75, 33, 140, 255])
const moved = layered.save()
assert.deepEqual(exported(moved), sunk)
const reordered = new Ink(moved)
assert.deepEqual(ids(reordered), sunk)
assert.deepEqual(reordered.pixels(), underneath)
reordered.free()
layered.move_layer(0, top)
assert.deepEqual(ids(layered), order)
assert.deepEqual(layered.pixels(), crossed)
assert.ok(layered.undo())
assert.deepEqual(ids(layered), sunk)
assert.deepEqual(layered.pixels(), underneath)
assert.ok(layered.undo())
assert.deepEqual(ids(layered), order)
assert.deepEqual(layered.pixels(), crossed)

layered.delete_layer(purple)
const kept = order.filter((id) => id !== order[purple])
assert.deepEqual(ids(layered), kept)
assert.deepEqual(at(layered.pixels(), far), at(pixels, far))
assert.deepEqual(exported(layered.save()), kept)
assert.ok(layered.undo())
assert.deepEqual(ids(layered), order)
assert.deepEqual(layered.pixels(), crossed)
assert.ok(layered.redo())
assert.deepEqual(ids(layered), kept)
layered.free()

const spot = (x, y) => 4 * (y * 1024 + x)
const ascii = (bytes, from, to) => String.fromCharCode(...bytes.subarray(from, to))
const close = (actual, expected) => {
  assert.equal(actual.length, expected.length)
  actual.forEach((value, i) => assert.ok(Math.abs(value - expected[i]) <= 1, `${actual} vs ${expected}`))
}
const partial = (image) => {
  let n = 0
  for (let i = 3; i < image.length; i += 4) if (image[i] > 0 && image[i] < 255) n++
  return n
}
const invalid = [undefined, null, false, '0', NaN, Infinity, -1, 0.5, 2 ** 32]
const solid = [false, 0, 1, false]
const blank = new Uint8Array(pixels.length)
const red = [208, 32, 32, 255]
const line = spot(250, 200)

const painter = new Ink(edited)
for (let i = 0; i < top; i++) {
  assert.equal(painter.is_raster(i), false)
  assert.equal(painter.layer_opacity(i), 1)
  assert.equal(painter.layer_blend(i), 'normal')
}
const purpleLayer = painter.layer_pixels(purple)
assert.equal(purpleLayer.length, pixels.length)
assert.deepEqual(at(purpleLayer, far), [75, 33, 140, 255])
for (const target of [...invalid, top]) {
  assert.equal(painter.is_raster(target), undefined)
  assert.equal(painter.layer_opacity(target), undefined)
  assert.equal(painter.layer_blend(target), undefined)
  assert.equal(painter.layer_pixels(target), undefined)
  assert.throws(() => painter.set_layer_style(target, 1, 'normal'))
  assert.throws(() => painter.begin_raster(target, 10, 10, 1, ...solid))
  assert.throws(() => painter.fill_raster(target, 10, 10, ...solid))
}
assert.throws(() => painter.begin_raster(purple, 300, 44, 1, ...solid))
assert.throws(() => painter.fill_raster(purple, 300, 44, ...solid))
// save rejects an active stroke, so passing proves no failed call left one open.
painter.save()
assert.deepEqual(painter.pixels(), added)

// Opacity and blend change the composite but never a layer's own pixels.
painter.set_layer_style(purple, 0.6, 'screen')
assert.equal(painter.layer_opacity(purple), Math.fround(0.6))
assert.equal(painter.layer_blend(purple), 'screen')
assert.deepEqual(painter.layer_pixels(purple), purpleLayer)
assert.notDeepEqual(painter.pixels(), added)
assert.ok(painter.undo())
assert.equal(painter.layer_opacity(purple), 1)
assert.equal(painter.layer_blend(purple), 'normal')
assert.deepEqual(painter.pixels(), added)
for (const value of [undefined, null, '0.5', NaN, Infinity, -0.1, 1.1]) {
  assert.throws(() => painter.set_layer_style(purple, value, 'normal'))
}
for (const value of [undefined, null, 0, '', 'Normal', 'overlay']) {
  assert.throws(() => painter.set_layer_style(purple, 1, value))
}
// A failed edit that touched history would have cleared the redo stack.
assert.ok(painter.redo())
assert.equal(painter.layer_blend(purple), 'screen')
assert.ok(painter.undo())
assert.deepEqual(painter.pixels(), added)

assert.equal(painter.new_raster(), top)
assert.equal(painter.layer_count(), top + 1)
assert.equal(painter.is_raster(top), true)
assert.equal(painter.layer_opacity(top), 1)
assert.equal(painter.layer_blend(top), 'normal')
assert.equal(painter.layer_visible(top), true)
assert.deepEqual(painter.layer_pixels(top), blank)
assert.deepEqual(painter.pixels(), added)
assert.ok(painter.undo())
assert.equal(painter.layer_count(), top)
assert.ok(painter.redo())
assert.equal(painter.layer_count(), top + 1)
assert.equal(painter.is_raster(top), true)

painter.set_brush(0xd02020, 20)
painter.begin_raster(top, 100, 200, 1, ...solid)
painter.push(400, 200, 1)
assert.throws(() => painter.save())
painter.cancel()
assert.deepEqual(painter.layer_pixels(top), blank)
painter.begin_raster(top, 100, 200, 1, ...solid)
painter.push(400, 200, 1)
assert.ok(painter.end())
assert.equal(painter.layer_count(), top + 1)
const stroked = painter.layer_pixels(top)
assert.deepEqual(at(stroked, line), red)
assert.deepEqual(at(stroked, spot(250, 260)), [0, 0, 0, 0])
const smear = new Ink(painter.save())
for (const bad of [-1, 2.4, NaN, '0.5', null]) {
  assert.throws(() => smear.begin_smudge(top, 250, 200, 1, bad, 1, false))
  assert.throws(() => smear.begin_smudge(top, 250, 200, 1, 0.3, bad, false))
}
assert.throws(() => smear.begin_smudge(top, 250, 200, 1, 0.3, 1, 0))
const loadedPaint = smear.layer_pixels(top)
smear.set_brush(0x22bb99, 16)
for (const commit of [false, true]) {
  smear.begin_smudge(top, 250, 200, 1, 0.3, 0.8, false)
  assert.deepEqual(smear.layer_pixels(top), loadedPaint)
  smear.push(250, 214, 1)
  assert.throws(() => smear.save())
  if (commit) assert.ok(smear.end())
  else {
    smear.cancel()
    assert.deepEqual(smear.layer_pixels(top), loadedPaint)
  }
}
const smearPixels = smear.layer_pixels(top)
assert.notDeepEqual(smearPixels, loadedPaint)
const carried = at(smearPixels, spot(250, 213))
assert.ok(carried[3] > 0)
assert.deepEqual(carried.slice(0, 3), red.slice(0, 3))
const paintedAgain = new Ink(smear.save())
assert.deepEqual(paintedAgain.layer_pixels(top), smearPixels)
assert.ok(smear.undo())
assert.deepEqual(smear.layer_pixels(top), loadedPaint)
assert.ok(smear.redo())
assert.deepEqual(smear.layer_pixels(top), smearPixels)
paintedAgain.free()
smear.free()
assert.deepEqual(at(painter.pixels(), line), red)
assert.deepEqual(at(painter.pixels(), far), at(added, far))

for (const [slot, values] of [
  [0, [undefined, null, 0, 'false']],
  [1, [undefined, null, '0', NaN, Infinity, -0.1, 1.1]],
  [2, [undefined, null, '1', NaN, Infinity, -0.1, 1.1]],
  [3, [undefined, null, 1, 'true']],
]) {
  for (const value of values) {
    const options = solid.with(slot, value)
    assert.throws(() => painter.begin_raster(top, 250, 300, 1, ...options))
    assert.throws(() => painter.fill_raster(top, 250, 300, ...options))
  }
}
for (const value of invalid) {
  assert.throws(() => painter.fill_raster(top, value, 300, ...solid))
  assert.throws(() => painter.fill_raster(top, 250, value, ...solid))
}
assert.throws(() => painter.fill_raster(top, 1024, 300, ...solid))
assert.throws(() => painter.fill_raster(top, 250, 768, ...solid))
painter.save()
assert.deepEqual(painter.layer_pixels(top), stroked)

painter.set_brush(0x2020d0, 20)
painter.begin_raster(top, 300, 150, 1, false, 0, 1, true)
painter.push(300, 260, 1)
assert.ok(painter.end())
const locked = painter.layer_pixels(top)
assert.deepEqual(at(locked, spot(300, 200)), [32, 32, 208, 255])
assert.equal(locked[spot(300, 250) + 3], 0)
assert.deepEqual(at(locked, spot(200, 200)), red)
painter.begin_raster(top, 200, 200, 1, true, 0, 1, false)
assert.ok(painter.end())
const erased = painter.layer_pixels(top)
assert.equal(erased[spot(200, 200) + 3], 0)
assert.deepEqual(at(painter.pixels(), spot(200, 200)), at(added, spot(200, 200)))
assert.ok(painter.undo())
assert.deepEqual(painter.layer_pixels(top), locked)
assert.ok(painter.undo())
assert.deepEqual(painter.layer_pixels(top), stroked)
assert.ok(painter.redo())
assert.ok(painter.redo())
assert.deepEqual(painter.layer_pixels(top), erased)

const edges = partial(erased)
painter.begin_raster(top, 100, 400, 1, ...solid)
painter.push(400, 400, 1)
assert.ok(painter.end())
const hardEdges = partial(painter.layer_pixels(top)) - edges
assert.ok(painter.undo())
painter.begin_raster(top, 100, 400, 1, false, 1, 1, false)
painter.push(400, 400, 1)
assert.ok(painter.end())
assert.ok(partial(painter.layer_pixels(top)) - edges > hardEdges)
assert.ok(painter.undo())
painter.begin_raster(top, 600, 400, 1, false, 0, 0.5, false)
assert.ok(painter.end())
close(at(painter.layer_pixels(top), spot(600, 400)), [32, 32, 208, 128])
assert.ok(painter.undo())
assert.deepEqual(painter.layer_pixels(top), erased)

painter.set_brush(0xd02020, 20)
painter.begin_raster(top, 600, 44, 1, ...solid)
assert.ok(painter.end())
const dabbed = painter.layer_pixels(top)
assert.deepEqual(at(dabbed, far), red)
const under = at(added, far)
for (const [mode, mix] of [
  ['multiply', (a, b) => (a * b) / 255],
  ['screen', (a, b) => a + b - (a * b) / 255],
  ['darken', Math.min],
  ['lighten', Math.max],
  ['normal', (a, b) => b],
]) {
  painter.set_layer_style(top, 1, mode)
  assert.equal(painter.layer_blend(top), mode)
  close(at(painter.pixels(), far), [...under.slice(0, 3).map((a, i) => mix(a, red[i])), 255])
  assert.deepEqual(painter.layer_pixels(top), dabbed)
}
painter.set_layer_style(top, 0.6, 'normal')
close(at(painter.pixels(), far), [...under.slice(0, 3).map((a, i) => a * 0.4 + red[i] * 0.6), 255])
const faded = painter.pixels()
assert.ok(painter.undo())
assert.equal(painter.layer_opacity(top), 1)
assert.ok(painter.undo())
assert.equal(painter.layer_blend(top), 'lighten')
assert.ok(painter.redo())
assert.ok(painter.redo())
assert.equal(painter.layer_opacity(top), Math.fround(0.6))
assert.deepEqual(painter.pixels(), faded)
painter.toggle_layer(top)
assert.deepEqual(painter.pixels(), added)
painter.toggle_layer(top)
assert.deepEqual(painter.pixels(), faded)

// Two full 1024x768 rasters fit under MAX_RASTER and a third does not.
assert.equal(painter.new_raster(), top + 1)
assert.throws(() => painter.new_raster())
assert.equal(painter.layer_count(), top + 2)
assert.deepEqual(painter.layer_pixels(top + 1), blank)
painter.set_layer_style(purple, 0.6, 'darken')
const styled = painter.pixels()
const layout = ids(painter)
assert.equal(new Set(layout).size, top + 2)
const project = painter.save()
assert.deepEqual(exported(project), layout)

const reloaded = new Ink(project)
assert.deepEqual(ids(reloaded), layout)
for (let i = 0; i < top + 2; i++) {
  assert.equal(reloaded.is_raster(i), painter.is_raster(i))
  assert.equal(reloaded.layer_opacity(i), painter.layer_opacity(i))
  assert.equal(reloaded.layer_blend(i), painter.layer_blend(i))
  assert.equal(reloaded.layer_visible(i), painter.layer_visible(i))
  assert.deepEqual(reloaded.layer_pixels(i), painter.layer_pixels(i))
}
assert.deepEqual(reloaded.pixels(), styled)
assert.throws(() => reloaded.new_raster())
reloaded.set_brush(0x20d020, 12)
reloaded.begin_raster(top + 1, 600, 44, 1, ...solid)
assert.ok(reloaded.end())
assert.deepEqual(at(reloaded.layer_pixels(top + 1), far), [32, 208, 32, 255])
const greened = reloaded.pixels()
assert.notDeepEqual(greened, styled)
assert.ok(reloaded.undo())
assert.deepEqual(reloaded.pixels(), styled)
assert.ok(reloaded.redo())
assert.deepEqual(reloaded.pixels(), greened)
reloaded.fill_raster(top + 1, 10, 700, ...solid)
const filled = reloaded.layer_pixels(top + 1)
assert.deepEqual(at(filled, spot(10, 700)), [32, 208, 32, 255])
assert.deepEqual(reloaded.layer_pixels(top), painter.layer_pixels(top))
assert.ok(reloaded.undo())
assert.deepEqual(reloaded.pixels(), greened)
assert.ok(reloaded.redo())
assert.deepEqual(reloaded.layer_pixels(top + 1), filled)
reloaded.begin(24, 300, 1)
reloaded.push(500, 300, 1)
assert.ok(reloaded.end())
assert.equal(reloaded.layer_count(), top + 3)
assert.equal(reloaded.is_raster(top + 2), false)
assert.ok(reloaded.undo())
assert.equal(reloaded.layer_count(), top + 2)
assert.deepEqual(reloaded.layer_pixels(top + 1), filled)
reloaded.free()

const pdf = painter.pdf()
assert.equal(ascii(pdf, 0, 5), '%PDF-')
assert.ok(ascii(pdf, pdf.length - 32, pdf.length).includes('%%EOF'))
const png = painter.transparent_png()
assert.deepEqual([...png.subarray(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10])
assert.equal(ascii(png, 12, 16), 'IHDR')
const header = new DataView(png.buffer, png.byteOffset)
assert.equal(header.getUint32(16), 1024)
assert.equal(header.getUint32(20), 768)
assert.deepEqual([png[24], png[25]], [8, 6])
// Reject an oversized layered PSD before writing a copy that cannot reopen.
assert.throws(() => painter.encode_psd(), /decoded layer budget/)
assert.deepEqual(painter.pixels(), styled)
assert.ok(painter.undo())
assert.equal(painter.layer_blend(purple), 'normal')
painter.free()

const flat = new Ink(project)
for (let i = 0; i < purple; i++) flat.delete_layer(0)
flat.delete_layer(2)
assert.deepEqual(ids(flat), [layout[purple], layout[top]])
const psd = flat.encode_psd()
assert.equal(ascii(psd, 0, 4), '8BPS')
for (const broken of [psd.subarray(0, psd.length >> 1), new Uint8Array(), original]) {
  assert.throws(() => Ink.open_psd(broken))
}
assert.throws(() => new Ink(psd))
const opened = Ink.open_psd(psd)
assert.equal(opened.width, 1024)
assert.equal(opened.height, 768)
assert.equal(opened.layer_count(), 2)
for (let i = 0; i < 2; i++) {
  assert.equal(opened.is_raster(i), true)
  assert.equal(opened.layer_name(i), flat.layer_name(i))
  assert.equal(opened.layer_visible(i), flat.layer_visible(i))
  assert.equal(opened.layer_opacity(i), flat.layer_opacity(i))
  assert.equal(opened.layer_blend(i), flat.layer_blend(i))
  assert.deepEqual(opened.layer_pixels(i), flat.layer_pixels(i))
}
const flattened = flat.pixels()
assert.deepEqual(opened.pixels(), flattened)
assert.throws(() => Ink.psd_layers(psd), /normal blending/)
for (let i = 0; i < 2; i++) flat.set_layer_style(i, 1, 'normal')
const layeredSource = flat.encode_psd()
assert.deepEqual(Ink.psd_layers(layeredSource), [flat.layer_name(0), flat.layer_name(1)])
const extracted = Ink.open_psd_layer(layeredSource, 1)
assert.deepEqual(extracted.layer_pixels(0), flat.layer_pixels(1))
for (const index of [undefined, null, false, -1, 0.5, 2, '1', 2 ** 32, NaN, Infinity]) {
  assert.throws(() => Ink.open_psd_layer(layeredSource, index))
  assert.throws(() => extracted.save_psd_layer(layeredSource, index))
}
assert.throws(() => extracted.save_psd_layer(layeredSource, 0))
assert.deepEqual(extracted.save_psd_layer(layeredSource, 1), layeredSource)
extracted.transform_selection(0, 0, 0, flat.width, flat.height, 'flip-horizontal')
const editedCopy = extracted.save_psd_layer(layeredSource, 1)
assert.notDeepEqual(editedCopy, layeredSource)
const resultLayer = Ink.open_psd(editedCopy)
assert.deepEqual(resultLayer.layer_pixels(0), flat.layer_pixels(0))
assert.deepEqual(resultLayer.layer_pixels(1), extracted.layer_pixels(0))
assert.throws(() => extracted.save_psd_layer(editedCopy, 1), /original PSD/)
assert.ok(extracted.undo())
assert.deepEqual(extracted.save_psd_layer(layeredSource, 1), layeredSource)
resultLayer.free()
extracted.free()
flat.free()
opened.set_brush(0x4b218c, 24)
opened.begin_raster(1, 500, 600, 1, ...solid)
opened.push(900, 600, 1)
assert.ok(opened.end())
const repainted = opened.pixels()
assert.deepEqual(at(opened.layer_pixels(1), spot(700, 600)), [75, 33, 140, 255])
assert.ok(opened.undo())
assert.deepEqual(opened.pixels(), flattened)
assert.ok(opened.redo())
assert.deepEqual(opened.pixels(), repainted)
const native = new Ink(opened.save())
assert.equal(native.layer_count(), 2)
for (let i = 0; i < 2; i++) {
  assert.equal(native.is_raster(i), true)
  assert.deepEqual(native.layer_pixels(i), opened.layer_pixels(i))
}
assert.deepEqual(native.pixels(), repainted)
native.free()
const again = Ink.open_psd(opened.encode_psd())
assert.deepEqual(again.pixels(), repainted)
again.free()
opened.begin(24, 300, 1)
opened.push(500, 300, 1)
assert.ok(opened.end())
assert.equal(opened.layer_count(), 3)
assert.equal(opened.is_raster(2), false)
assert.ok(opened.undo())
assert.deepEqual(opened.pixels(), repainted)
opened.free()

const transforms = new Ink(project)
for (const change of [
  () => transforms.translate_layer(top, 3, 7),
  () => transforms.rotate_layer(top, Math.PI / 12, 512, 384),
  () => transforms.scale_layer(top, 0.75, 512, 384),
  () => transforms.translate_layer(purple, 0, 8),
]) {
  const before = transforms.layer_pixels(top)
  const screen = transforms.pixels()
  change()
  const after = transforms.pixels()
  assert.notDeepEqual(after, screen)
  const disk = new Ink(transforms.save())
  assert.deepEqual(disk.pixels(), after)
  disk.free()
  assert.ok(transforms.undo())
  assert.deepEqual(transforms.layer_pixels(top), before)
  assert.deepEqual(transforms.pixels(), screen)
  assert.ok(transforms.redo())
  assert.deepEqual(transforms.pixels(), after)
}
assert.throws(() => transforms.translate_layer(0.5, 2, 3))
assert.throws(() => transforms.scale_layer(top, 0, 0, 0))
assert.equal(ascii(transforms.gif(), 0, 3), 'GIF')
assert.equal(ascii(transforms.webp(), 8, 12), 'WEBP')
assert.equal(ascii(transforms.svg(), 0, 4), '<svg')
assert.equal(ascii(transforms.png(), 12, 16), 'IHDR')
assert.deepEqual([...transforms.jpeg().slice(0, 2)], [255, 216])
assert.ok(['II', 'MM'].includes(ascii(transforms.tiff(), 0, 2)))
transforms.free()

// Hand-built PNGs give exact source pixels without an encoder dependency.
const crcTable = Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
  return n >>> 0
})
const crc32 = (bytes) => {
  let c = 0xffffffff
  for (const b of bytes) c = crcTable[(c ^ b) & 255] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}
const chunk = (type, data) => {
  const out = Buffer.alloc(12 + data.length)
  out.writeUInt32BE(data.length, 0)
  out.write(type, 4, 'latin1')
  out.set(data, 8)
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length)
  return out
}
const encodePng = (width, rows, depth = 8) => {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(rows.length, 4)
  header.set([depth, 6], 8)
  const raw = Buffer.concat(rows.map((row) => Buffer.from([0, ...row])))
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(raw)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

const swatch = [10, 20, 30, 128, 200, 100, 50, 255]
const pasted = encodePng(2, [swatch])
const swatchLayer = blank.slice()
swatchLayer.set(swatch, 0)
const tint = spot(1, 0)
const paster = new Ink(edited)
for (const broken of [
  pasted.subarray(0, -8),
  encodePng(1025, [new Array(1025 * 4).fill(0)]),
  encodePng(1, new Array(769).fill([0, 0, 0, 0])),
  encodePng(1, [new Array(8).fill(255)], 16),
  original,
]) {
  assert.throws(() => paster.paste_png(broken))
}
paster.begin(24, 100, 1)
assert.throws(() => paster.paste_png(pasted))
paster.cancel()
assert.equal(paster.layer_count(), top)
assert.deepEqual(paster.pixels(), added)
assert.equal(paster.paste_png(pasted), top)
assert.equal(paster.is_raster(top), true)
assert.deepEqual(paster.layer_pixels(top), swatchLayer)
assert.deepEqual(at(paster.pixels(), tint), swatch.slice(4))
const pastedScreen = paster.pixels()
assert.ok(paster.undo())
assert.equal(paster.layer_count(), top)
assert.deepEqual(paster.pixels(), added)
assert.ok(paster.redo())
assert.deepEqual(paster.layer_pixels(top), swatchLayer)
assert.deepEqual(paster.pixels(), pastedScreen)
const pastedProject = paster.save()
const repasted = new Ink(pastedProject)
assert.equal(repasted.is_raster(top), true)
assert.deepEqual(repasted.layer_pixels(top), swatchLayer)
assert.deepEqual(repasted.pixels(), pastedScreen)
repasted.free()
// Each paste stores a full-canvas raster, so a third exceeds MAX_RASTER.
assert.equal(paster.paste_png(pasted), top + 1)
assert.throws(() => paster.paste_png(pasted))
assert.equal(paster.layer_count(), top + 2)
paster.free()

const adjusted = new Ink(pastedProject)
const plain = adjusted.pixels()
for (let i = 0; i <= top; i++) assert.equal(adjusted.adjustment_count(i), 0)
for (const target of [...invalid, top + 1]) {
  assert.equal(adjusted.adjustment_count(target), undefined)
  assert.throws(() => adjusted.add_adjustment(target, 'invert'))
  assert.throws(() => adjusted.clear_adjustments(target))
}
for (const [kind, value, contrast, expected] of [
  ['invert', undefined, undefined, [55, 155, 205]],
  ['desaturate', undefined, undefined, [118, 118, 118]],
  ['posterize', 4, undefined, [170, 85, 85]],
  ['threshold', 128, undefined, [0, 0, 0]],
  ['brightness-contrast', 10, 0, [226, 126, 76]],
]) {
  adjusted.add_adjustment(top, kind, value, contrast)
  assert.equal(adjusted.adjustment_count(top), 1)
  close(at(adjusted.pixels(), tint), [...expected, 255])
  assert.ok(adjusted.undo())
  assert.equal(adjusted.adjustment_count(top), 0)
  assert.deepEqual(adjusted.pixels(), plain)
}
for (const [args, rgb] of [
  [['vibrance', 50, 0], [210, 98, 42]],
  [['exposure', 1, 0, 1], [255, 200, 100]],
  [['exposure', -1, 0, 1], [100, 50, 25]],
]) {
  adjusted.add_adjustment(top, ...args)
  const changed = adjusted.layer_pixels(top)
  assert.deepEqual(at(changed, tint), [...rgb, 255])
  assert.equal(changed[3], 128)
  assert.ok(adjusted.undo())
  assert.deepEqual(adjusted.layer_pixels(top), swatchLayer)
  assert.ok(adjusted.redo())
  const reopenedAdjustment = new Ink(adjusted.save())
  assert.equal(reopenedAdjustment.adjustment_count(top), 1)
  assert.deepEqual(reopenedAdjustment.layer_pixels(top), changed)
  reopenedAdjustment.clear_adjustments(top)
  assert.deepEqual(reopenedAdjustment.layer_pixels(top), swatchLayer)
  reopenedAdjustment.free()
  assert.ok(adjusted.undo())
}
const rejected = [
  ['vibrance', 10],
  ['vibrance', 50, 0, 0],
  ['exposure', 1, 0],
  ['exposure', 1, 0.6, 1],
  ['exposure', 1, 0, NaN],
  ['exposure', '1', 0, 1],
  ['exposure', 5.01, 0, 1],
  ['exposure', 0, 0, 0],
  ...[undefined, null, 0, '', 'Invert', 'color-adjust', 'brightness_contrast'].map((kind) => [kind]),
  ['invert', 0],
  ['invert', undefined, 0],
  ['desaturate', null],
  ...[undefined, null, '4', NaN, Infinity, -4, 1, 4.5, 257, 2 ** 16].map((v) => ['posterize', v]),
  ['posterize', 4, 0],
  ...[undefined, null, '128', NaN, Infinity, -1, 255.5].map((v) => ['threshold', v]),
  ['threshold', 128, 0],
  ...[undefined, null, '0', NaN, Infinity, -100.5, 100.5].flatMap((v) => [
    ['vibrance', v, 0],
    ['vibrance', 0, v],
    ['brightness-contrast', v, 0],
    ['brightness-contrast', 0, v],
  ]),
]
adjusted.add_adjustment(top, 'invert')
assert.ok(adjusted.undo())
for (const args of rejected) assert.throws(() => adjusted.add_adjustment(top, ...args), `${args}`)
assert.equal(adjusted.adjustment_count(top), 0)
// A failed edit that touched history would have cleared the redo stack.
assert.ok(adjusted.redo())
assert.equal(adjusted.adjustment_count(top), 1)
adjusted.add_adjustment(top, 'posterize', 2)
adjusted.add_adjustment(top, 'threshold', 0)
adjusted.add_adjustment(top, 'brightness-contrast', -100, 100)
assert.equal(adjusted.adjustment_count(top), 4)
assert.throws(() => adjusted.add_adjustment(top, 'desaturate'))
assert.equal(adjusted.adjustment_count(top), 4)
const stacked = adjusted.pixels()
assert.notDeepEqual(stacked, plain)
adjusted.begin(24, 300, 1)
assert.throws(() => adjusted.add_adjustment(purple, 'invert'))
assert.throws(() => adjusted.clear_adjustments(top))
adjusted.cancel()
assert.equal(adjusted.adjustment_count(purple), 0)
assert.equal(adjusted.adjustment_count(top), 4)

const effected = new Ink(adjusted.save())
adjusted.free()
assert.equal(effected.adjustment_count(top), 4)
assert.deepEqual(effected.pixels(), stacked)
effected.clear_adjustments(top)
assert.equal(effected.adjustment_count(top), 0)
assert.deepEqual(effected.pixels(), plain)
assert.ok(effected.undo())
assert.equal(effected.adjustment_count(top), 4)
assert.deepEqual(effected.pixels(), stacked)
// Clearing an empty stack records nothing, so the redo branch survives.
effected.clear_adjustments(purple)
assert.ok(effected.redo())
assert.equal(effected.adjustment_count(top), 0)
effected.free()

const film = new Ink(pastedProject)
assert.equal(film.frame_count(), 0)
assert.equal(film.frame_duration(0), undefined)
assert.throws(() => film.frame_pixels(0))
assert.throws(() => film.animated_gif())
film.clear_frames()
assert.ok(film.undo())
assert.equal(film.layer_count(), top)
assert.ok(film.redo())
assert.deepEqual(film.pixels(), pastedScreen)
for (const value of [...invalid, 0, 19, 600001]) assert.throws(() => film.capture_frame(value))
assert.equal(film.frame_count(), 0)
assert.equal(film.capture_frame(100), 0)
assert.equal(film.frame_count(), 1)
assert.equal(film.frame_duration(0), 100)
assert.deepEqual(film.frame_pixels(0), pastedScreen)
film.toggle_layer(top)
const hiddenPaste = film.pixels()
assert.notDeepEqual(hiddenPaste, pastedScreen)
assert.equal(film.capture_frame(250), 1)
assert.equal(film.frame_count(), 2)
assert.equal(film.frame_duration(1), 250)
assert.deepEqual(film.frame_pixels(1), hiddenPaste)
film.toggle_layer(top)
// Frames keep their captured overrides after the live layer changes.
assert.deepEqual(film.pixels(), pastedScreen)
assert.deepEqual(film.frame_pixels(0), pastedScreen)
assert.deepEqual(film.frame_pixels(1), hiddenPaste)
for (const target of [...invalid, 2]) {
  assert.equal(film.frame_duration(target), undefined)
  assert.throws(() => film.frame_pixels(target))
}
const animation = film.animated_gif()
assert.equal(ascii(animation, 0, 3), 'GIF')
assert.ok(Buffer.from(animation).includes('NETSCAPE2.0'))
film.begin(24, 300, 1)
for (const call of [
  () => film.capture_frame(100),
  () => film.frame_pixels(0),
  () => film.animated_gif(),
  () => film.clear_frames(),
]) {
  assert.throws(call)
}
film.cancel()
assert.equal(film.frame_count(), 2)
assert.ok(film.undo())
assert.ok(film.undo())
assert.equal(film.frame_count(), 1)
assert.equal(film.frame_duration(1), undefined)
assert.ok(film.redo())
assert.equal(film.frame_count(), 2)
assert.deepEqual(film.frame_pixels(1), hiddenPaste)
assert.ok(film.redo())
assert.deepEqual(film.pixels(), pastedScreen)

const reel = new Ink(film.save())
assert.equal(reel.frame_count(), 2)
for (let i = 0; i < 2; i++) {
  assert.equal(reel.frame_duration(i), film.frame_duration(i))
  assert.deepEqual(reel.frame_pixels(i), film.frame_pixels(i))
}
film.free()
reel.clear_frames()
assert.equal(reel.frame_count(), 0)
assert.throws(() => reel.animated_gif())
assert.ok(reel.undo())
assert.equal(reel.frame_count(), 2)
assert.ok(reel.redo())
assert.equal(reel.frame_count(), 0)
reel.free()

const parts = new Ink(pastedProject)
for (const value of invalid) {
  assert.throws(() => parts.duplicate_selection(value, 0, 0, 1, 1))
  assert.throws(() => parts.transform_selection(top, 0, value, 1, 1, 'clockwise'))
}
assert.throws(() => parts.transform_selection(top, 0, 0, 2, 1, 'unknown'))
assert.throws(() => parts.transform_selection(top, 0, parts.height - 1, 2, 1, 'clockwise'))
assert.deepEqual(parts.layer_pixels(top), swatchLayer)
const part = parts.duplicate_selection(top, 0, 0, 1, 1)
const isolated = blank.slice()
isolated.set(swatch.slice(0, 4))
assert.equal(part, top + 1)
assert.deepEqual(parts.layer_pixels(part), isolated)
assert.ok(parts.undo())
assert.equal(parts.layer_count(), part)
assert.ok(parts.redo())
assert.deepEqual(parts.layer_pixels(part), isolated)
for (const [op, first, second, w, h] of [
  ['flip-horizontal', 4, 0, 2, 1],
  ['flip-vertical', 4 * parts.width, 4 * parts.width + 4, 2, 2],
  ['clockwise', 0, 4 * parts.width, 1, 2],
  ['counterclockwise', 4 * parts.width, 0, 1, 2],
]) {
  const before = parts.layer_pixels(top)
  const expected = blank.slice()
  expected.set(swatch.slice(0, 4), first)
  expected.set(swatch.slice(4), second)
  assert.deepEqual([...parts.transform_selection(top, 0, 0, 2, op === 'flip-vertical' ? 2 : 1, op)], [0, 0, w, h])
  assert.deepEqual(parts.layer_pixels(top), expected)
  assert.ok(parts.undo())
  assert.deepEqual(parts.layer_pixels(top), before)
  assert.ok(parts.redo())
  const reopened = new Ink(parts.save())
  assert.deepEqual(reopened.layer_pixels(top), expected)
  assert.deepEqual(reopened.layer_pixels(part), isolated)
  reopened.free()
  assert.ok(parts.undo())
}
parts.free()
console.log('Selection transforms, isolated copy, exact RGBA, history and reopen passed')

const shapes = new Ink(pastedProject)
for (const [kind, points] of [
  ['line', [10, 10, 34, 45]],
  ['ellipse', [130, 100, 60, 30]],
  ['rectangle', [50, 70, 100, 105]],
  ['bezier', [200, 200, 250, 160, 320, 250, 400, 220]],
]) {
  const before = shapes.pixels()
  const added = shapes.add_shape(kind, Float32Array.from(points))
  assert.equal(shapes.is_raster(added), false)
  assert.equal(shapes.layer_count(), added + 1)
  const after = shapes.pixels()
  assert.notDeepEqual(after, before)
  assert.ok(shapes.undo())
  assert.deepEqual(shapes.pixels(), before)
  assert.ok(shapes.redo())
  assert.deepEqual(shapes.pixels(), after)
}
assert.throws(() => shapes.add_shape('bezier', new Float32Array(7)))
assert.throws(() => shapes.add_shape('line', Float32Array.of(0, 0, 20, NaN)))
const duplicate = shapes.duplicate_layer(top)
assert.equal(duplicate, top + 1)
assert.notEqual(shapes.layer_id(duplicate), shapes.layer_id(top))
shapes.rename_layer(duplicate, '色 • copy')
assert.equal(shapes.layer_name(duplicate), '色 • copy')
for (const v of invalid) {
  assert.throws(() => shapes.duplicate_layer(v))
  assert.throws(() => shapes.rename_layer(v, 'No'))
  assert.throws(() => shapes.cut_selection(duplicate, v, 0, 2, 1))
}
assert.deepEqual(shapes.layer_pixels(duplicate), swatchLayer)
assert.throws(() => shapes.move_selection(duplicate, 0, 0, 2, 1, Float64Array.of(1.5, 0)))
shapes.move_selection(duplicate, 0, 0, 2, 1, Float64Array.of(1, 0))
assert.deepEqual(shapes.layer_pixels(duplicate).slice(4, 12), swatchLayer.slice(0, 8))
assert.deepEqual(shapes.layer_pixels(top), swatchLayer)
const region = shapes.copy_selection_png(duplicate, 1, 0, 2, 1)
assert.deepEqual(shapes.cut_selection(duplicate, 1, 0, 2, 1), swatchLayer.slice(0, 8))
assert.deepEqual(shapes.layer_pixels(duplicate), blank)
assert.ok(shapes.undo())
assert.ok(shapes.undo())
assert.deepEqual(shapes.layer_pixels(duplicate), swatchLayer)
assert.ok(shapes.redo())
assert.ok(shapes.redo())
const savedShapes = new Ink(shapes.save())
assert.equal(savedShapes.layer_name(duplicate), '色 • copy')
assert.deepEqual(savedShapes.pixels(), shapes.pixels())
const pastedRegion = new Ink(original)
assert.deepEqual(pastedRegion.layer_pixels(pastedRegion.paste_png(region)), swatchLayer)
pastedRegion.free()
savedShapes.free()
shapes.free()

const cels = new Ink(await readFile(new URL('../fixtures/independent.crow', import.meta.url)))
assert.equal(cels.has_cels(), true)
assert.equal(cels.current_frame(), 1)
const pages = Buffer.from(cels.animation_pdf()).toString('latin1')
assert.equal(pages.match(/\/Type \/Page /g).length, 2)
assert.equal(pages.includes('/Subtype /Image'), false)
assert.ok(pages.includes('/Count 2'))
const views = [cels.frame_pixels(0), cels.frame_pixels(1)]
assert.notDeepEqual(views[0], views[1])
assert.deepEqual(cels.pixels(), views[1])
for (const index of [-1, 1.25, '1', null, NaN, 2, 4294967296]) {
  assert.throws(() => cels.select_frame(index))
  assert.throws(() => cels.copy_frame(index))
}
assert.equal(cels.frame_count(), 2)
assert.equal(cels.current_frame(), 1)
cels.select_frame(0)
assert.deepEqual(cels.pixels(), views[0])
assert.equal(cels.copy_frame(0), 1)
assert.equal(cels.current_frame(), 1)
cels.add_shape('line', new Float32Array([50, 60, 100, 200]))
const changed = cels.pixels()
assert.notDeepEqual(changed, views[0])
assert.deepEqual(cels.frame_pixels(0), views[0])
assert.deepEqual(cels.frame_pixels(2), views[1])
const celsCopy = new Ink(cels.save())
assert.deepEqual(celsCopy.frame_pixels(1), changed)
assert.deepEqual(celsCopy.frame_pixels(0), views[0])
assert.deepEqual(celsCopy.frame_pixels(2), views[1])
assert.ok(cels.undo() && cels.undo() && cels.undo())
assert.equal(cels.current_frame(), 1)
assert.equal(cels.frame_count(), 2)
assert.deepEqual(cels.pixels(), views[1])
assert.ok(cels.redo() && cels.redo() && cels.redo())
assert.deepEqual(cels.pixels(), changed)
for (const invalid of [-1, NaN, null, '250', 40.5, 600001]) {
  assert.throws(() => cels.set_frame_duration(invalid))
}
cels.set_frame_duration(240)
cels.move_frame(0)
assert.equal(cels.current_frame(), 0)
assert.equal(cels.frame_duration(0), 240)
assert.deepEqual(cels.frame_pixels(0), changed)
cels.toggle_layer(0)
const hiddenCel = cels.pixels()
assert.notDeepEqual(hiddenCel, changed)
assert.deepEqual(cels.frame_pixels(0), changed)
cels.recapture_frame()
assert.deepEqual(cels.frame_pixels(0), hiddenCel)
cels.delete_frame()
assert.deepEqual(cels.frame_pixels(0), views[0])
assert.ok(cels.undo())
assert.deepEqual(cels.frame_pixels(0), hiddenCel)
assert.ok(cels.undo())
assert.deepEqual(cels.frame_pixels(0), changed)
assert.deepEqual(cels.pixels(), hiddenCel)
assert.ok(cels.redo())
assert.deepEqual(cels.frame_pixels(0), hiddenCel)
assert.ok(Buffer.from(cels.animation_pdf()).includes('/Count 3'))
cels.clear_frames()
assert.throws(() => cels.animation_pdf())
assert.ok(cels.undo())
assert.ok(Buffer.from(cels.animation_pdf()).includes('/Count 3'))
cels.free()
celsCopy.free()
console.log('Independent cel switch, edit, save, undo and redo passed')

const flatColors = new Ink(original)
while (flatColors.layer_count()) flatColors.delete_layer(0)
const colorLayer = flatColors.new_raster()
flatColors.set_brush(0x000000, 6)
const barrier = flatColors.add_shape('line', Float32Array.of(512, 0, 512, 768))
const beforeFill = flatColors.pixels()
flatColors.set_brush(0xd02020, 10)
flatColors.fill_visible(colorLayer, 80, 80, ...solid)
const flats = flatColors.layer_pixels(colorLayer)
assert.deepEqual(at(flats, spot(200, 100)), red)
assert.deepEqual(at(flats, spot(800, 100)), [0, 0, 0, 0])
const colored = new Ink(flatColors.save())
assert.deepEqual(colored.layer_pixels(colorLayer), flats)
assert.deepEqual(colored.layer_pixels(barrier), flatColors.layer_pixels(barrier))
assert.ok(flatColors.undo())
assert.deepEqual(flatColors.pixels(), beforeFill)
assert.ok(flatColors.redo())
assert.deepEqual(flatColors.layer_pixels(colorLayer), flats)
assert.ok(flatColors.undo())
flatColors.toggle_layer(barrier)
flatColors.fill_visible(colorLayer, 80, 80, ...solid)
assert.deepEqual(at(flatColors.layer_pixels(colorLayer), spot(800, 100)), red)
flatColors.free()
colored.free()
console.log('Smudge, color boundaries, hidden ink, Undo, Redo and saved pixels passed')

const { LetteringCopy } = await import(url)
const lettering = new Uint8Array(await readFile(new URL('../fixtures/lettering.crow', import.meta.url)))
const labels = LetteringCopy.layers(lettering)
assert.equal(labels.length, 1)
assert.match(labels[0], /^Lettering · /)
for (const i of [null, '0', -1, Infinity, 0.5, 1, 2 ** 32]) assert.throws(() => new LetteringCopy(lettering, i))
const dialogText = new LetteringCopy(lettering, 0)
assert.equal(dialogText.text, 'Hello!')
assert.deepEqual(dialogText.save(), lettering)
const caption = '夕陽\nرسم 👩‍🎨 · היי'
assert.ok(dialogText.replace(caption))
assert.equal(dialogText.text, caption)
const translated = dialogText.save()
assert.ok(dialogText.undo())
assert.equal(dialogText.text, 'Hello!')
assert.deepEqual(dialogText.save(), lettering)
for (const bad of [null, 7, 'A\0B', 'a'.repeat(65537)]) assert.throws(() => dialogText.replace(bad))
assert.ok(dialogText.redo())
assert.deepEqual(dialogText.save(), translated)
const secondCopy = new LetteringCopy(translated, 0)
assert.equal(secondCopy.text, caption)
const beforeCaption = unpack(lettering.subarray(16))
beforeCaption.artboards[0].layers[4].text = caption
assert.deepEqual(unpack(translated.subarray(16)), beforeCaption)
secondCopy.free()
dialogText.free()
console.log('Unicode lettering, rejection, exact Undo, Redo and all other fields passed')
