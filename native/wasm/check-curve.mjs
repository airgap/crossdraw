import { useEditorStore } from '../../src/store/editor.store.ts'
import { subdivideSegment } from '../../src/tools/path-ops.ts'
import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, CubicHandles } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = (name) =>
  parseDocument(Uint8Array.from(readFileSync(new URL('../fixtures/' + name + '.crow', import.meta.url))).buffer)
const { document, chunks } = fixture('shapes')
const encode = (doc) => new Uint8Array(encodeDocument(doc, (id) => chunks[id]))
const parse = (bytes) => parseDocument(bytes.slice().buffer)
// Errors cross the Wasm boundary as plain strings, not Error objects.
const refuses = (f, message) => assert.throws(f, (e) => String(e).includes(message))
const points = (editor) => ['control1', 'control2', 'anchor'].map((h) => Array.from(editor.point(h)))
// Payload range [start, stop) of `source` that `out` rewrote; the header must match. The
// start scan is bounded, and a save that changed nothing fails instead of reading as a tiny diff.
const changed = (out, source) => {
  assert.deepEqual(out.subarray(0, 12), source.subarray(0, 12))
  let start = 16
  while (start < source.length && out[start] === source[start]) start++
  assert.ok(start < source.length, 'save changed no payload bytes')
  let end = 0
  while (end < source.length - start && out.at(-1 - end) === source.at(-1 - end)) end++
  return [start, source.length - end]
}

const board = document.artboards[0]
board.name = 'Cover'
const transform = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
const common = { type: 'vector', locked: false, visible: true, opacity: 1, blendMode: 'normal', transform }
const path = (id, ...segments) => ({ id, closed: false, segments: [{ type: 'move', x: 4, y: 40 }, ...segments] })
const cubic = (cp1x, cp1y, cp2x, cp2y, x, y) => ({ type: 'cubic', cp1x, cp1y, cp2x, cp2y, x, y })
// Integer source points, so restoring a point must reproduce the browser's exact bytes.
board.layers.push({
  ...common,
  type: 'group',
  id: 'panel',
  name: 'Panel',
  children: [
    {
      ...common,
      id: 'ink',
      name: 'Ink',
      fill: { type: 'solid', color: '#44bbff', opacity: 1 },
      paths: [path('arc', cubic(10, 2, 30, -2, 44, 40), { type: 'line', x: 60, y: 40 }), path('wave', cubic(50, 60, 70, 60, 80, 40))],
      // Mask curves belong to the mask, so listing them would edit the wrong art.
      mask: { ...common, id: 'clip', name: 'Mask', paths: [path('window', cubic(1, 1, 2, 2, 3, 3))] },
    },
  ],
})
const at = board.layers.length - 1
const segment = (doc, p) => doc.artboards[0].layers[at].children[0].paths[p].segments[1]
const source = encode(document)

assert.deepEqual(CubicHandles.layers(source), ['Ink · Cover · arc segment 1', 'Ink · Cover · wave segment 1'])
refuses(() => new CubicHandles(source, 2), 'Choose an editable cubic segment')
for (const index of [-1, 0.5, 2 ** 32, '0', null, undefined, true, NaN])
  refuses(() => new CubicHandles(source, index), 'non-negative integer layer index')
const truncated = source.subarray(0, source.length - 1)
assert.throws(() => CubicHandles.layers(truncated))
assert.throws(() => new CubicHandles(truncated, 0))

const editor = new CubicHandles(source, 0)
assert.deepEqual(points(editor), [[10, 2], [30, -2], [44, 40]])
assert.equal(editor.modified, false)
assert.deepEqual(editor.save(), source)
for (const which of ['Control1', 'cp1', '', 0, null, undefined, true]) {
  refuses(() => editor.point(which), 'Expected handle')
  refuses(() => editor.set(which, 1, 1), 'Expected handle')
}
for (const bad of ['1', null, undefined, true, 1n, [1]]) {
  refuses(() => editor.set('anchor', bad, 1), 'Expected x')
  refuses(() => editor.set('anchor', 1, bad), 'Expected y')
}
for (const [x, y] of [[NaN, 0], [0, Infinity], [-Infinity, 0], [65536.5, 0], [0, -1e9]])
  refuses(() => editor.set('control2', x, y), 'within ±65536')
assert.equal(editor.set('control1', 10, 2), false)
assert.equal(editor.modified, false)
assert.equal(editor.undo(), false)
assert.deepEqual(editor.save(), source)

assert.equal(editor.set('control1', 12, -3.5), true)
assert.equal(editor.set('anchor', 46.75, 41), true)
assert.deepEqual(points(editor), [[12, -3.5], [30, -2], [46.75, 41]])
const moved = editor.save()
const expected = parse(source).document
Object.assign(segment(expected, 0), { cp1x: 12, cp1y: -3.5, x: 46.75, y: 41 })
const saved = parse(moved)
assert.deepEqual(saved.document, expected)
assert.deepEqual(saved.chunks, parse(source).chunks)
// A re-encode could pass the tree comparison while rewriting other bytes, so the
// differing bytes must fit inside the one segment.
const [start, stop] = changed(moved, source)
assert.ok(stop - start < 64)

assert.equal(editor.undo(), true)
assert.deepEqual(points(editor), [[12, -3.5], [30, -2], [44, 40]])
const first = editor.save()
Object.assign(segment(expected, 0), { x: 44, y: 40 })
assert.deepEqual(parse(first).document, expected)
assert.equal(editor.undo(), true)
assert.equal(editor.modified, false)
assert.deepEqual(editor.save(), source)
assert.equal(editor.undo(), false)
assert.equal(editor.redo(), true)
assert.deepEqual(editor.save(), first)
assert.equal(editor.redo(), true)
assert.deepEqual(editor.save(), moved)
assert.equal(editor.redo(), false)
assert.equal(editor.undo(), true)
assert.equal(editor.set('control2', 0, 0), true)
assert.equal(editor.redo(), false)
assert.equal(editor.undo(), true)
refuses(() => editor.set('anchor', 70000, 0), 'within ±65536')
assert.deepEqual(editor.save(), first)
editor.free()

const reopened = new CubicHandles(moved, 0)
assert.deepEqual(points(reopened), [[12, -3.5], [30, -2], [46.75, 41]])
assert.deepEqual(reopened.save(), moved)
assert.equal(reopened.set('control1', 10, 2), true)
assert.equal(reopened.set('anchor', 44, 40), true)
assert.deepEqual(reopened.save(), source)
reopened.free()
const browser = new CubicHandles(new Uint8Array(encodeDocument(saved.document, (id) => saved.chunks[id])), 0)
assert.deepEqual(points(browser), [[12, -3.5], [30, -2], [46.75, 41]])
browser.free()

const wave = new CubicHandles(moved, 1)
assert.deepEqual(points(wave), [[50, 60], [70, 60], [80, 40]])
assert.equal(wave.set('control2', -65536, 65536), true)
Object.assign(segment(expected, 0), { x: 46.75, y: 41 })
Object.assign(segment(expected, 1), { cp2x: -65536, cp2y: 65536 })
assert.deepEqual(parse(wave.save()).document, expected)
wave.free()

// The browser encoder keeps object key order, so a segment built anchor first stores x and
// y before the control points. Splices must go in file order and keep every other byte.
const anchorFirst = structuredClone(document)
anchorFirst.artboards[0].layers[at].children[0].paths[0].segments[1] = { type: 'cubic', x: 44, y: 40, cp1x: 10, cp1y: 2, cp2x: 30, cp2y: -2 }
const ordered = encode(anchorFirst)
assert.deepEqual(parse(ordered).document, parse(source).document)
const flipped = new CubicHandles(ordered, 0)
assert.deepEqual(points(flipped), [[10, 2], [30, -2], [44, 40]])
assert.equal(flipped.set('anchor', 46.75, 41), true)
const [anchorAt] = changed(flipped.save(), ordered)
assert.equal(flipped.undo(), true)
assert.equal(flipped.set('control1', 12, -3.5), true)
const [controlAt] = changed(flipped.save(), ordered)
assert.ok(anchorAt < controlAt, 'the export stores the anchor before control 1')
assert.equal(flipped.set('anchor', 46.75, 41), true)
const both = flipped.save()
assert.deepEqual(parse(both).document, saved.document)
assert.deepEqual(parse(both).chunks, saved.chunks)
const [from, to] = changed(both, ordered)
assert.ok(to - from < 64)
const reordered = new CubicHandles(both, 0)
assert.deepEqual(points(reordered), [[12, -3.5], [30, -2], [46.75, 41]])
assert.deepEqual(reordered.save(), both)
reordered.free()
assert.equal(flipped.set('control1', 10, 2), true)
assert.equal(flipped.set('anchor', 44, 40), true)
assert.deepEqual(flipped.save(), ordered)
flipped.free()

const animation = fixture('web-cels').document.artboards[0].animation
for (const [change, remaining] of [
  [(b, g) => (g.locked = true), []],
  [(b, g) => (g.children[0].locked = true), []],
  [(b, g) => delete g.children[0].locked, []],
  [(b, g) => (g.children[0].shapeParams = { shapeType: 'ellipse', width: 4, height: 4 }), []],
  [(b, g) => (g.children[0].paths[1].id = 'arc'), []],
  // A line break in a path ID would make one label read as two entries.
  [(b, g) => (g.children[0].paths[0].id = 'arc\nInk · Cover · wave segment 1'), ['Ink · Cover · wave segment 1']],
  [(b) => (b.animation = animation), []],
  [(b, g) => (g.children[0].paths[0].segments[1].cp2x = 70000), ['Ink · Cover · wave segment 1']],
]) {
  const doc = structuredClone(document)
  change(doc.artboards[0], doc.artboards[0].layers[at])
  const bytes = encode(doc)
  assert.deepEqual(CubicHandles.layers(bytes), remaining)
  if (!remaining.length) refuses(() => new CubicHandles(bytes, 0), 'Choose an editable cubic segment')
}
console.log(
  'Cubic handle splices kept other bytes, chunks and paths, followed anchor-first key order, reopened in browser format, restored exact bytes on undo and refused invalid, locked or unsafe targets',
)

// The web path command addresses top-level layers. Retain the rest of the fixture,
// including its mask and binary chunks, and compare the whole edited project.
for (const count of [3, 15, 16, 23]) {
  const doc = structuredClone(document)
  const page = doc.artboards[0]
  const ink = page.layers[at].children[0]
  page.layers[at] = ink
  const segments = ink.paths[0].segments
  segments[1].cp1x = -9.45
  while (segments.length < count) segments.push({ type: 'line', x: segments.length, y: 20 })
  const input = encode(doc)
  const handles = new CubicHandles(input, 0)
  const split = handles.subdivide()
  assert.deepEqual(handles.save(), input)
  assert.equal(CubicHandles.layers(split).length, 3)
  const read = parse(split)
  assert.deepEqual(read.chunks, chunks)
  useEditorStore.setState({ document: doc, activeTabId: page.id })
  subdivideSegment(page.id, ink.id, ink.paths[0].id, 1)
  const expected = useEditorStore.getState().document
  assert.deepEqual(read.document.artboards[0].layers[at].paths, expected.artboards[0].layers[at].paths)
  const original = parse(input).document
  original.artboards[0].layers[at].paths = expected.artboards[0].layers[at].paths
  assert.deepEqual(read.document, original)
  const right = new CubicHandles(encode(read.document), 1)
  assert(right.set('control2', 3.5, 4.25))
  assert(right.undo())
  assert.deepEqual(right.save(), encode(read.document))
  handles.free()
  right.free()
}
console.log('Cubic subdivision matches the web path command across MessagePack array sizes')
