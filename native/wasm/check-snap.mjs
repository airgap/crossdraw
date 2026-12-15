import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

import { useEditorStore } from '../../src/store/editor.store.ts'
import { snapPoint } from '../../src/tools/snap.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, CubicHandles } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = readFileSync(new URL('../fixtures/shapes.crow', import.meta.url))
const { document, chunks } = parseDocument(Uint8Array.from(fixture).buffer)
const encode = (doc) => new Uint8Array(encodeDocument(doc, (id) => chunks[id]))
const parse = (bytes) => parseDocument(bytes.slice().buffer)
// Errors cross the Wasm boundary as plain strings, not Error objects.
const refuses = (f, message) => assert.throws(f, (e) => String(e).includes(message))
const handles = ['control1', 'control2', 'anchor']
const points = (editor) => handles.map((h) => Array.from(editor.point(h)))

// The artboard sits at (100, 50), 200 by 100, and the layer is translated by (10, 20), so
// layer (0, 0) is document (110, 70). Guides are artboard-relative: vertical at document
// x 140.5 and 195, horizontal at document y 80.
const board = document.artboards[0]
Object.assign(board, { name: 'Cover', x: 100, y: 50, width: 200, height: 100 })
board.guides = { horizontal: [30], vertical: [40.5, 95] }
const common = { locked: false, visible: true, opacity: 1, blendMode: 'normal' }
const transform = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
const segments = [
  { type: 'move', x: 4, y: 40 },
  { type: 'cubic', cp1x: 2, cp1y: 2, cp2x: 3, cp2y: 4, x: 10, y: 12 },
]
board.layers.push({
  ...common,
  type: 'group',
  id: 'panel',
  name: 'Panel',
  transform,
  children: [
    {
      ...common,
      type: 'vector',
      id: 'ink',
      name: 'Ink',
      transform: { ...transform, x: 10, y: 20 },
      fill: { type: 'solid', color: '#44bbff', opacity: 1 },
      paths: [{ id: 'arc', closed: false, segments }],
    },
  ],
})
const at = board.layers.length - 1
const group = (doc) => doc.artboards[0].layers[at]
const ink = (doc) => group(doc).children[0]
const source = encode(document)
const pristine = source.slice()
const original = [[2, 2], [3, 4], [10, 12]]
assert.deepEqual(CubicHandles.layers(source), ['Ink · Cover · arc segment 1'])

// The web editor store's defaults, except snapToLayers: the engine cannot match layer
// edges. The grid is a target only while it is also shown.
const store = {
  snapEnabled: true,
  snapToGuides: true,
  snapToGrid: true,
  showGrid: false,
  snapToArtboard: true,
  snapToPixel: false,
  snapToLayers: false,
  gridSize: 8,
  snapThreshold: 5,
  viewport: { zoom: 1, panX: 0, panY: 0 },
}
const storeCopy = structuredClone(store)
const zoomed = (zoom) => ({ ...store, viewport: { ...store.viewport, zoom } })
const grid = { ...store, snapToGuides: false, snapToArtboard: false, showGrid: true }
const pixel = { ...store, snapToGuides: false, snapToArtboard: false, snapToPixel: true }
const result = (point, snapLinesV = [], snapLinesH = []) => ({ point, snapLinesH, snapLinesV })
const preview = (editor, which, x, y, options) => {
  const r = editor.snap_preview(which, x, y, options)
  assert.ok(r.point instanceof Float64Array)
  assert.deepEqual(Object.keys(r).sort(), ['point', 'snapLinesH', 'snapLinesV'])
  return { ...r, point: Array.from(r.point) }
}
const unchanged = (editor, bytes = source) => {
  assert.deepEqual(points(editor), original)
  assert.equal(editor.modified, false)
  assert.deepEqual(editor.save(), bytes)
}
const OPTIONS = 'Snapping needs a positive finite zoom and threshold, and a grid size of at least 1'

{
  const file = new Uint8Array(readFileSync(new URL('../fixtures/curves.crow', import.meta.url)))
  const draft = new CubicHandles(file, 0)
  const { document } = parse(file)
  const [ox, oy] = draft.origin()
  for (const prefs of [store, grid, pixel, zoomed(2), { ...store, showGrid: true, snapToPixel: true }]) {
    useEditorStore.setState({ ...prefs, document, activeTabId: document.artboards[0].id })
    for (const [x, y] of [[242, 157], [241.5, 157.5], [-17, -21], [493, 362], [1010, 745], [485, 375]]) {
      const { x: sx, y: sy, snapLinesH, snapLinesV } = snapPoint(ox + x, oy + y)
      assert.deepEqual(preview(draft, 'control1', x, y, prefs), {
        point: [sx === null ? x : sx - ox, sy === null ? y : sy - oy],
        snapLinesH, snapLinesV,
      })
    }
  }
  assert.deepEqual(draft.save(), file)
  draft.free()
}

const editor = new CubicHandles(source, 0)
assert.deepEqual([...editor.start()], [4, 40])
assert.deepEqual([...editor.origin()], [110, 70])
assert.deepEqual([...editor.grid_origin()], [-10, -20])
for (const [which, x, y, options, expected] of [
  // Document (143, 83) is 2.5 and 3 from the guides.
  ['control1', 33, 13, store, result([30.5, 10], [140.5], [80])],
  // At 400% the same 5 screen pixels are 1.25 units, out of reach.
  ['control1', 33, 13, zoomed(4), result([33, 13])],
  // Exactly the tolerance away does not snap.
  ['control1', 35.5, 15, store, result([35.5, 15])],
  // At 50% the reach is 10 units: document (148, 72) is 7.5 and 8 away.
  ['control1', 38, 2, zoomed(0.5), result([30.5, 10], [140.5], [80])],
  // Document x 197.5 ties guide 195 and the centre 200; guides come first.
  ['control2', 87.5, 0, store, result([85, 0], [195])],
  // Document x 198: the centre is nearer.
  ['control2', 88, 0, store, result([90, 0], [200])],
  // Artboard edges, both corners.
  ['anchor', -12, 78, store, result([-10, 80], [100], [150])],
  ['anchor', 188, -24, store, result([190, -20], [300], [50])],
  // Grid from the artboard origin: document (113, 72) rounds to (116, 74).
  ['anchor', 3, 2, grid, result([6, 4], [116], [74])],
  // Math.round(-0.5) is 0, so document x 96 snaps to 100, not 92.
  ['anchor', -14, 0, grid, result([-10, 4], [100], [74])],
  ['anchor', 3, 2, { ...grid, showGrid: false }, result([3, 2])],
  // Pixel rounding sends halves toward positive infinity, and follows a guide snap.
  ['control1', 3.4, 2.5, pixel, result([3, 3], [113], [73])],
  ['control1', -112.5, -72.5, pixel, result([-112, -72], [-2], [-2])],
  ['control1', 33, 13, { ...store, snapToPixel: true }, result([31, 10], [141], [80])],
  // Disabled: the point as given, and values only snapping reads go unchecked.
  [
    'control1',
    33.25,
    13.5,
    { ...store, snapEnabled: false, snapToLayers: true, gridSize: 0, snapThreshold: NaN, viewport: { zoom: 0 } },
    result([33.25, 13.5]),
  ],
  // Enabled with every target off.
  ['anchor', 40, 41, { ...store, snapToGuides: false, snapToGrid: false, snapToArtboard: false }, result([40, 41])],
  // A grid size only matters while the grid is used; a missing snapToLayers reads as off.
  ['control1', 33, 13, { ...store, gridSize: 0, snapToLayers: undefined }, result([30.5, 10], [140.5], [80])],
]) {
  assert.deepEqual(preview(editor, which, x, y, options), expected, `${which} ${x} ${y}`)
}
// None of those previews moved a point or recorded history.
unchanged(editor)
assert.equal(editor.undo(), false)
assert.equal(editor.redo(), false)

// A preview keeps the redo branch, and committing its point with set lands where the
// snap put it.
assert.equal(editor.set('anchor', 50, 50), true)
assert.equal(editor.undo(), true)
const { point } = preview(editor, 'control1', 33, 13, store)
assert.equal(editor.redo(), true)
assert.deepEqual(points(editor), [[2, 2], [3, 4], [50, 50]])
assert.equal(editor.undo(), true)
unchanged(editor)
assert.equal(editor.set('control1', ...point), true)
// Previewing onto the spot the point already holds reports it again; set records nothing.
assert.deepEqual(preview(editor, 'control1', 32, 12, store), result([30.5, 10], [140.5], [80]))
assert.equal(editor.set('control1', 30.5, 10), false)
assert.equal(editor.redo(), false)
const snapped = editor.save()
const expected = parse(source).document
Object.assign(ink(expected).paths[0].segments[1], { cp1x: 30.5, cp1y: 10 })
assert.deepEqual(parse(snapped).document, expected)
assert.deepEqual(parse(snapped).chunks, parse(source).chunks)
// A reopened file previews against the same placement.
const reopened = new CubicHandles(snapped, 0)
assert.deepEqual(points(reopened), [[30.5, 10], [3, 4], [10, 12]])
assert.deepEqual(preview(reopened, 'anchor', 92, 33, store), result([90, 30], [200], [100]))
assert.equal(reopened.modified, false)
assert.deepEqual(reopened.save(), snapped)
reopened.free()
assert.equal(editor.undo(), true)
assert.equal(editor.undo(), false)
unchanged(editor)

// Refusals change nothing, including a redo branch made before them.
assert.equal(editor.set('control2', -7, 9), true)
assert.equal(editor.undo(), true)
for (const which of ['Control1', 'cp1', '', 0, null, undefined, true])
  refuses(() => editor.snap_preview(which, 1, 1, store), 'Expected handle')
for (const bad of ['1', null, undefined, true, 1n, [1]]) {
  refuses(() => editor.snap_preview('anchor', bad, 1, store), 'Expected x')
  refuses(() => editor.snap_preview('anchor', 1, bad, store), 'Expected y')
}
for (const bad of [null, undefined, 1, 'store', true])
  refuses(() => editor.snap_preview('anchor', 1, 1, bad), 'Expected snap options to be an object')
for (const key of ['snapEnabled', 'snapToGuides', 'snapToGrid', 'showGrid', 'snapToArtboard', 'snapToPixel'])
  for (const bad of ['true', 1, null, undefined])
    refuses(() => editor.snap_preview('anchor', 1, 1, { ...store, [key]: bad }), `Expected ${key} to be a boolean`)
for (const bad of ['yes', 1, null])
  refuses(() => editor.snap_preview('anchor', 1, 1, { ...store, snapToLayers: bad }), 'Expected snapToLayers to be a boolean')
refuses(() => editor.snap_preview('anchor', 1, 1, { ...store, snapToLayers: true }), 'Layer-edge snapping (snapToLayers) is not supported')
for (const key of ['gridSize', 'snapThreshold'])
  for (const bad of ['8', null, undefined, true, 8n])
    refuses(() => editor.snap_preview('anchor', 1, 1, { ...store, [key]: bad }), `Expected ${key} to be a number`)
for (const bad of [null, undefined, 1, 'viewport'])
  refuses(() => editor.snap_preview('anchor', 1, 1, { ...store, viewport: bad }), 'Expected viewport to be an object')
for (const bad of [{}, { zoom: '1' }, { zoom: null }])
  refuses(() => editor.snap_preview('anchor', 1, 1, { ...store, viewport: bad }), 'Expected viewport.zoom to be a number')
// Throwing getters and revoked proxies are reported, not left to unwind past the editor.
const { proxy, revoke } = Proxy.revocable({}, {})
revoke()
refuses(() => editor.snap_preview('anchor', 1, 1, proxy), 'Expected snapEnabled to be readable')
const throwing = {
  ...store,
  get snapThreshold() {
    throw new Error('getter')
  },
}
refuses(() => editor.snap_preview('anchor', 1, 1, throwing), 'Expected snapThreshold to be readable')
const throwingZoom = {
  ...store,
  viewport: {
    get zoom() {
      throw new Error('getter')
    },
  },
}
refuses(() => editor.snap_preview('anchor', 1, 1, throwingZoom), 'Expected viewport.zoom to be readable')
// The engine's own option and range checks.
for (const bad of [
  zoomed(0),
  zoomed(-1),
  zoomed(NaN),
  zoomed(Infinity),
  { ...store, snapThreshold: 0 },
  { ...store, snapThreshold: -5 },
  { ...store, snapThreshold: NaN },
  { ...grid, gridSize: 0.5 },
  { ...grid, gridSize: NaN },
  { ...grid, gridSize: Infinity },
  { ...pixel, viewport: { zoom: 0 } },
])
  refuses(() => editor.snap_preview('control1', 33, 13, bad), OPTIONS)
for (const [x, y] of [[NaN, 0], [0, Infinity], [-Infinity, 0], [65536.5, 0], [0, -1e9]])
  for (const options of [store, { ...store, snapEnabled: false }])
    refuses(() => editor.snap_preview('anchor', x, y, options), 'within ±65536')
// The editor was not left borrowed, and the redo branch is still there.
unchanged(editor)
assert.equal(editor.redo(), true)
assert.deepEqual(points(editor), [[2, 2], [-7, 9], [10, 12]])
assert.equal(editor.undo(), true)
unchanged(editor)
editor.free()

// A snap past the coordinate range is refused: layer x 65536 is document -4 here, 4 from
// the artboard's left edge at 0, which would need layer x 65540. At 200% it is out of reach.
const far = structuredClone(document)
far.artboards[0].x = 0
ink(far).transform.x = -65540
const farBytes = encode(far)
const edge = new CubicHandles(farBytes, 0)
refuses(() => edge.snap_preview('anchor', 65536, 0, store), 'within ±65536')
assert.deepEqual(preview(edge, 'anchor', 65536, 0, zoomed(2)), result([65536, 0]))
unchanged(edge, farBytes)
edge.free()

// Without guides, guide snapping is still accepted and the artboard still snaps.
const bare = structuredClone(document)
delete bare.artboards[0].guides
const bareBytes = encode(bare)
const unguided = new CubicHandles(bareBytes, 0)
assert.deepEqual(preview(unguided, 'control1', 33, 13, store), result([33, 13]))
assert.deepEqual(preview(unguided, 'anchor', 92, 33, store), result([90, 30], [200], [100]))
unchanged(unguided, bareBytes)
unguided.free()

// Placement the engine cannot map to the document refuses snapping, but a disabled preview
// and plain edits still work. Malformed guides refuse only while guides are a target.
const TRANSFORMED = 'Snapping supports translated layers in untransformed groups only'
for (const [change, message, withoutGuides] of [
  [(doc) => (ink(doc).transform.rotation = 30), TRANSFORMED],
  [(doc) => (ink(doc).transform.scaleX = 2), TRANSFORMED],
  [(doc) => (ink(doc).transform.skewY = 0.25), TRANSFORMED],
  [(doc) => (group(doc).transform.x = 5), TRANSFORMED],
  [(doc) => delete doc.artboards[0].x, 'Snapping needs the artboard'],
  [
    (doc) => (doc.artboards[0].guides = { horizontal: [30] }),
    'Artboard guides must hold horizontal and vertical lists of numbers',
    result([90, 30], [200], [100]),
  ],
]) {
  const doc = structuredClone(document)
  change(doc)
  const bytes = encode(doc)
  const h = new CubicHandles(bytes, 0)
  for (const which of handles) refuses(() => h.snap_preview(which, 92, 33, store), message)
  if (withoutGuides) assert.deepEqual(preview(h, 'anchor', 92, 33, { ...store, snapToGuides: false }), withoutGuides)
  else refuses(() => h.snap_preview('anchor', 92, 33, { ...store, snapToGuides: false }), message)
  assert.deepEqual(preview(h, 'anchor', 92, 33, { ...store, snapEnabled: false }), result([92, 33]))
  unchanged(h, bytes)
  assert.equal(h.undo(), false)
  assert.equal(h.set('anchor', 92, 33), true)
  h.free()
}

// The inputs themselves are never written to.
assert.deepEqual(source, pristine)
assert.deepEqual(store, storeCopy)
console.log(
  'Snap previews matched web snapPoint points and lines for guides, grid, artboard, pixel, zoom and ties, left points, history and saves unchanged, and refused invalid options, coordinates and placement',
)
