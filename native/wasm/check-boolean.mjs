// Checks the VectorBoolean binding on rectangles built as the web rectangle tool builds them and
// written by the browser's own encoder. Every result is compared with what the web boolean op
// computes through Clipper, and every save is read back with the browser reader.
// Usage: bun wasm/check-boolean.mjs [path/to/crossdraw_wasm.js]   (default: wasm/pkg)
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import ClipperLib from 'clipper-lib'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'

const glue = process.argv[2]
  ? resolve(process.argv[2])
  : fileURLToPath(new URL('./pkg/crossdraw_wasm.js', import.meta.url))
const wasm = await import(pathToFileURL(glue).href)
// The web target needs its module bytes; the nodejs target loads itself.
if (typeof wasm.default === 'function') {
  await wasm.default({ module_or_path: readFileSync(glue.replace(/\.js$/, '_bg.wasm')) })
}
const { VectorBoolean } = wasm

// Rust errors arrive as thrown strings, not Error objects.
function fails(run, text, label = text) {
  let error
  try {
    run()
  } catch (e) {
    error = e
  }
  assert.notEqual(error, undefined, `${label}: expected a failure mentioning ${text}`)
  assert.ok(String(error).includes(text), `${label}: ${String(error)} should mention ${text}`)
}

function indexOf(bytes, needle) {
  const hits = [...bytes.keys()].filter((i) => needle.every((b, j) => bytes[i + j] === b))
  assert.equal(hits.length, 1)
  return hits[0]
}

const ascii = (text) => [...new TextEncoder().encode(text)]
const decode = (bytes) => parseDocument(new Uint8Array(bytes).buffer).document
const encode = (doc) => new Uint8Array(encodeDocument(doc))
const layerOf = (doc, id) => doc.artboards[0].layers.find((l) => l.id === id)

// Engine messages.
const NOT_RECT = 'Each path must have alternating horizontal and vertical edges in a closed contour on a 0.001 grid'
const TRANSFORM = 'Rotated, scaled or skewed layers are not supported'
const STYLE = 'Operands must be visible and share one solid fill, stroke, opacity, blend mode and effects'
const LOCKED = 'A chosen layer is locked'
const NOT_VECTOR = 'Boolean operations need vector layers'
const NOT_FOUND = 'No top-level layer with that ID on this board'
const AMBIGUOUS = 'The board or layer ID is missing or not unique in this document'
const OPERANDS = 'Choose two distinct vector layers, or two or more to merge'
const EMPTY = 'The operation leaves no shape'

const identity = () => ({ x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 })

// shapes.ts loads the editor store, so this is its updateShapeDrag layer for a square-cornered
// rectangle dragged from start to end in board coordinates, with generateRectangle(0, 0, w, h, 0).
function rectangle(id, [x, y], [toX, toY], extra = {}) {
  const [w, h] = [toX - x, toY - y]
  return {
    id,
    name: `rectangle ${id}`,
    type: 'vector',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x, y, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    paths: [
      {
        id: `${id}-path`,
        segments: [
          { type: 'move', x: 0, y: 0 },
          { type: 'line', x: 0 + w, y: 0 },
          { type: 'line', x: 0 + w, y: 0 + h },
          { type: 'line', x: 0, y: 0 + h },
          { type: 'close' },
        ],
        closed: true,
      },
    ],
    fill: { type: 'solid', color: '#4a7dff', opacity: 1 },
    stroke: null,
    shapeParams: {
      shapeType: 'rectangle',
      width: w,
      height: h,
      cornerRadius: 0,
      sides: undefined,
      points: undefined,
      innerRatio: undefined,
    },
    ...extra,
  }
}

// generateEllipse from shapes.ts.
function ellipse(cx, cy, rx, ry) {
  const k = 0.5522847498
  const kx = rx * k
  const ky = ry * k
  return [
    { type: 'move', x: cx + rx, y: cy },
    { type: 'cubic', x: cx, y: cy - ry, cp1x: cx + rx, cp1y: cy - ky, cp2x: cx + kx, cp2y: cy - ry },
    { type: 'cubic', x: cx - rx, y: cy, cp1x: cx - kx, cp1y: cy - ry, cp2x: cx - rx, cp2y: cy - ky },
    { type: 'cubic', x: cx, y: cy + ry, cp1x: cx - rx, cp1y: cy + ky, cp2x: cx - kx, cp2y: cy + ry },
    { type: 'cubic', x: cx + rx, y: cy, cp1x: cx + kx, cp1y: cy + ry, cp2x: cx + rx, cp2y: cy + ky },
    { type: 'close' },
  ]
}

const group = (id, children) => ({
  id,
  name: id,
  type: 'group',
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal',
  transform: identity(),
  effects: [],
  children,
})
// `layers` comes last, so the next board's bytes follow the layer array directly.
const board = (id, name, layers) => ({
  id,
  name,
  x: 0,
  y: 0,
  width: 96,
  height: 64,
  backgroundColor: '#ffffff',
  layers,
})
const stamp = '2026-12-14T00:00:00.000Z'

// In board space: frame [10, 50] × [10, 40] holds cutout [18.5, 26.5] × [16, 24]; bar
// [30, 60] × [20, 35] crosses frame's right edge but not cutout; far [70, 80.25] × [5, 15]
// touches nothing. bar and far were dragged backwards, so their outlines wind the other way.
function design() {
  return {
    id: 'boolean-doc',
    metadata: { title: 'Boolean', author: '', created: stamp, modified: stamp, colorspace: 'srgb', width: 96, height: 64 },
    artboards: [
      board('front', 'Front', [
        rectangle('frame', [10, 10], [50, 40]),
        rectangle('cutout', [18.5, 16], [26.5, 24]),
        rectangle('bar', [30, 35], [60, 20]),
        rectangle('far', [80.25, 5], [70, 15]),
        group('panel', [rectangle('nested', [0, 50], [8, 58])]),
        rectangle('pinned', [0, 0], [5, 5], { locked: true }),
      ]),
      board('back', 'Back', [rectangle('solo', [10, 10], [50, 40])]),
    ],
    assets: { colors: [], gradients: [], patterns: [] },
  }
}
const FRONT = ['frame', 'cutout', 'bar', 'far', 'panel', 'pinned']

// boolean-ops.ts loads the editor store too, so these are its layerToClipperPaths for move and
// line segments, its clipperExecute, and performBooleanOp's choice of Clipper operations.
const SCALE = 1000
function clipperPaths(layer) {
  const t = layer.transform
  return layer.paths
    .map((path) =>
      path.segments
        .filter((s) => 'x' in s)
        .map((s) => ({
          X: Math.round((s.x * t.scaleX + t.x) * SCALE),
          Y: Math.round((s.y * t.scaleY + t.y) * SCALE),
        })),
    )
    .filter((cp) => cp.length >= 3)
}
function clipperExecute(subject, clip, clipType) {
  const clipper = new ClipperLib.Clipper()
  clipper.AddPaths(subject, ClipperLib.PolyType.ptSubject, true)
  clipper.AddPaths(clip, ClipperLib.PolyType.ptClip, true)
  const solution = []
  clipper.Execute(clipType, solution, ClipperLib.PolyFillType.pftNonZero, ClipperLib.PolyFillType.pftNonZero)
  return solution
}
const { ctUnion, ctDifference, ctIntersection, ctXor } = ClipperLib.ClipType
function web(op, layers) {
  const [subject, clip] = layers.map(clipperPaths)
  if (op === 'divide') {
    return [...clipperExecute(subject, clip, ctIntersection), ...clipperExecute(subject, clip, ctDifference)]
  }
  if (op === 'merge') {
    return layers.slice(1).reduce((acc, layer) => clipperExecute(acc, clipperPaths(layer), ctUnion), subject)
  }
  const type = { union: ctUnion, subtract: ctDifference, intersect: ctIntersection, xor: ctXor, trim: ctXor }[op]
  return clipperExecute(subject, clip, type)
}

// Nonzero winding around a point that lies on no edge.
function filled(contours, x, y) {
  let winding = 0
  for (const c of contours) {
    c.forEach((p, i) => {
      const q = c[(i + 1) % c.length]
      const side = (q.X - p.X) * (y - p.Y) - (x - p.X) * (q.Y - p.Y)
      if (p.Y <= y && q.Y > y && side > 0) winding++
      else if (q.Y <= y && p.Y > y && side < 0) winding--
    })
  }
  return winding !== 0
}

const areas = (paths) => paths.map((p) => ClipperLib.Clipper.Area(p)).sort((a, b) => a - b)
const total = (paths) => areas(paths).reduce((a, b) => a + b, 0)

// Both fill the same cells between every edge either has, and their contours have the same
// signed areas, so holes run the same way round. Clipper may keep regions that touch at a
// corner in one contour, where the engine splits them, so those compare only the total.
function sameShape(actual, expected, { contours = true } = {}) {
  const axis = (k) => {
    const v = [...new Set([...actual, ...expected].flat().map((p) => p[k]))].sort((a, b) => a - b)
    return [v[0] - 1, ...v.slice(1).map((x, i) => (v[i] + x) / 2), v.at(-1) + 1]
  }
  const [xs, ys] = [axis('X'), axis('Y')]
  const cells = (paths) => ys.map((y) => xs.map((x) => filled(paths, x, y)))
  assert.deepEqual(cells(actual), cells(expected))
  assert.ok(cells(expected).flat().some(Boolean))
  if (contours) assert.deepEqual(areas(actual), areas(expected))
  else assert.equal(total(actual), total(expected))
}

// A web boolean path: an ID, closed, then a move, lines and a close. Returns its corners.
function corners(path) {
  assert.deepEqual(Object.keys(path).sort(), ['closed', 'id', 'segments'])
  assert.equal(path.closed, true)
  assert.deepEqual(path.segments.at(-1), { type: 'close' })
  return path.segments.slice(0, -1).map((s, i) => {
    assert.deepEqual(Object.keys(s).sort(), ['type', 'x', 'y'])
    assert.equal(s.type, i ? 'line' : 'move')
    return [s.x, s.y]
  })
}

// performBooleanOp's result layer for these operands, paths aside.
function expectResult(layer, op, first) {
  const { paths, ...rest } = layer
  assert.equal(typeof rest.id, 'string')
  assert.deepEqual(rest, {
    id: rest.id,
    name: `${op} result`,
    type: 'vector',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { ...first.transform },
    effects: [],
    fill: { ...first.fill },
    stroke: first.stroke ? { ...first.stroke } : null,
  })
  paths.forEach(corners)
  return paths
}

function unique(doc) {
  const ids = []
  const walk = (value) => {
    if (Array.isArray(value)) value.forEach(walk)
    else if (value && typeof value === 'object') {
      if (typeof value.id === 'string') ids.push(value.id)
      Object.values(value).forEach(walk)
    }
  }
  walk(doc)
  assert.equal(new Set(ids).size, ids.length)
}

const source = encode(design())
const pristine = source.slice()
const before = decode(source)
const [frame, cutout, bar, far] = ['frame', 'cutout', 'bar', 'far'].map((id) => layerOf(before, id))

{
  // Opening changes nothing; the other board lists only its own layers.
  const copy = new VectorBoolean(source, 'front')
  assert.deepEqual(copy.layer_ids, FRONT)
  assert.equal(copy.modified, false)
  assert.equal(copy.undo(), false)
  assert.equal(copy.redo(), false)
  assert.deepEqual(copy.save(), source)
  assert.deepEqual(new VectorBoolean(source, 'back').layer_ids, ['solo'])
}

{
  // Subtracting cutout leaves a hole that runs against its outline, in frame's space.
  const copy = new VectorBoolean(source, 'front')
  const cut = copy.apply('subtract', ['frame', 'cutout'], true)
  assert.deepEqual(copy.layer_ids, ['bar', 'far', 'panel', 'pinned', cut])
  assert.equal(copy.modified, true)
  const holed = copy.save()
  const after = decode(holed)
  const result = layerOf(after, cut)
  const paths = expectResult(result, 'subtract', frame)
  assert.deepEqual(paths.map(corners), [
    [
      [0, 0],
      [40, 0],
      [40, 30],
      [0, 30],
    ],
    [
      [8.5, 6],
      [8.5, 14],
      [16.5, 14],
      [16.5, 6],
    ],
  ])
  sameShape(clipperPaths(result), web('subtract', [frame, cutout]))
  // Everything else reads back as the source stored it.
  const expected = decode(source)
  const front = expected.artboards[0]
  front.layers = [...front.layers.filter((l) => l.id !== 'frame' && l.id !== 'cutout'), result]
  assert.deepEqual(after, expected)
  unique(after)

  // Reopened, the result is an ordinary rectangle layer and the file saves unchanged.
  const reopened = new VectorBoolean(holed, 'front')
  assert.deepEqual(reopened.layer_ids, copy.layer_ids)
  assert.equal(reopened.modified, false)
  assert.deepEqual(reopened.save(), holed)

  // Unioned with bar, which crosses the outline but not the hole, the hole stays empty.
  const centre = [22_500, 20_000]
  const joined = reopened.apply('union', [cut, 'bar'], true)
  const union = layerOf(decode(reopened.save()), joined)
  expectResult(union, 'union', result)
  assert.equal(union.paths.length, 2)
  sameShape(clipperPaths(union), web('union', [result, bar]))
  assert.equal(filled(clipperPaths(union), ...centre), false)

  // With bar first, the same shape is stored in bar's space.
  const swapped = new VectorBoolean(holed, 'front')
  const id = swapped.apply('union', ['bar', cut], true)
  const moved = layerOf(decode(swapped.save()), id)
  expectResult(moved, 'union', bar)
  sameShape(clipperPaths(moved), clipperPaths(union))
  assert.notDeepEqual(moved.paths.map(corners), union.paths.map(corners))

  // Turned to run with its outline, the same hole contour winds twice under nonzero, so the
  // web fills it, and so does the engine.
  const doc = decode(holed)
  const turned = layerOf(doc, cut)
  const [move, a, b, c, close] = turned.paths[1].segments
  turned.paths[1].segments = [move, c, b, a, close]
  const solid = new VectorBoolean(encode(doc), 'front')
  const merged = solid.apply('union', [cut, 'bar'], true)
  const whole = layerOf(decode(solid.save()), merged)
  expectResult(whole, 'union', turned)
  assert.equal(whole.paths.length, 1)
  sameShape(clipperPaths(whole), web('union', [turned, bar]))
  assert.equal(filled(clipperPaths(whole), ...centre), true)
}

{
  // Each two-operand op matches Clipper; the first ID is the subject and lends its transform.
  for (const [op, ids, contours] of [
    ['union', ['frame', 'bar'], true],
    ['intersect', ['bar', 'frame'], true],
    ['subtract', ['bar', 'frame'], true],
    ['xor', ['frame', 'bar'], false],
    ['trim', ['frame', 'bar'], false],
  ]) {
    const copy = new VectorBoolean(source, 'front')
    const id = copy.apply(op, ids, true)
    assert.deepEqual(copy.layer_ids, [...FRONT.filter((l) => !ids.includes(l)), id], op)
    const result = layerOf(decode(copy.save()), id)
    expectResult(result, op, layerOf(before, ids[0]))
    sameShape(clipperPaths(result), web(op, ids.map((i) => layerOf(before, i))), { contours })
  }
}

{
  // Divide lists the intersection's contours first, then the difference's, as the web does.
  const copy = new VectorBoolean(source, 'front')
  const id = copy.apply('divide', ['frame', 'bar'], true)
  const result = layerOf(decode(copy.save()), id)
  expectResult(result, 'divide', frame)
  const [subject, clip] = [frame, bar].map(clipperPaths)
  const overlap = clipperExecute(subject, clip, ctIntersection)
  const rest = clipperExecute(subject, clip, ctDifference)
  const got = clipperPaths(result)
  assert.equal(got.length, overlap.length + rest.length)
  sameShape(got.slice(0, overlap.length), overlap)
  sameShape(got.slice(overlap.length), rest)
  assert.deepEqual(corners(result.paths[0]), [
    [20, 10],
    [40, 10],
    [40, 25],
    [20, 25],
  ])
}

{
  // Merge unions every listed layer in far's space. Kept originals keep their bytes: only the
  // layer count changes and the result follows the six source layers.
  const copy = new VectorBoolean(source, 'front')
  const id = copy.apply('merge', ['far', 'frame', 'bar'], false)
  assert.deepEqual(copy.layer_ids, [...FRONT, id])
  const out = copy.save()
  const after = decode(out)
  const result = layerOf(after, id)
  expectResult(result, 'merge', far)
  assert.equal(result.paths.length, 2)
  sameShape(clipperPaths(result), web('merge', [far, frame, bar]))
  const expected = decode(source)
  expected.artboards[0].layers.push(result)
  assert.deepEqual(after, expected)
  unique(after)

  const next = indexOf(source, [0xde, 0, 8, 0xa2, ...ascii('id'), 0xa4, ...ascii('back')])
  const at = [...source.keys()].find((i) => i >= 16 && source[i] !== out[i])
  assert.deepEqual(out.subarray(0, 12), source.subarray(0, 12))
  assert.equal(new DataView(out.buffer, out.byteOffset).getUint32(12, true), out.length - 16)
  assert.deepEqual([source[at], out[at]], [0x96, 0x97])
  assert.deepEqual(out.subarray(at + 1, next), source.subarray(at + 1, next))
  assert.ok(out.length > source.length)
  assert.deepEqual(out.subarray(out.length - (source.length - next)), source.subarray(next))

  const reopened = new VectorBoolean(out, 'front')
  assert.equal(reopened.modified, false)
  assert.deepEqual(reopened.save(), out)
}

{
  // This union crosses the right edge. Keep its steps intact across a second operation.
  const crossing = new VectorBoolean(source, 'front')
  const outline = crossing.apply('union', ['frame','bar'], true)
  const before = crossing.save()
  const stepped = layerOf(decode(before), outline)
  sameShape(clipperPaths(stepped), web('union', [frame, bar]))
  const inner = crossing.apply('intersect', [outline, 'cutout'], true)
  const after = crossing.save()
  sameShape(clipperPaths(layerOf(decode(after), inner)), web('intersect', [stepped, cutout]))
  assert.deepEqual(new VectorBoolean(after, 'front').save(), after)
  assert.equal(crossing.undo(), true)
  assert.deepEqual(crossing.save(),before)
  assert.equal(crossing.undo(),true)
  assert.deepEqual(crossing.save(),source)
}

{
  // Undo and redo return exactly the bytes each state saved; the source when nothing remains.
  const copy = new VectorBoolean(source, 'front')
  const joined = copy.apply('union', ['frame', 'far'], true)
  const one = copy.save()
  assert.deepEqual(copy.layer_ids, ['cutout', 'bar', 'panel', 'pinned', joined])
  // The union covers cutout, so their intersection is cutout itself, in frame's space.
  const inner = copy.apply('intersect', [joined, 'cutout'], true)
  const two = copy.save()
  assert.deepEqual(copy.layer_ids, ['bar', 'panel', 'pinned', inner])
  assert.deepEqual(layerOf(decode(two), inner).paths.map(corners), [
    [
      [8.5, 6],
      [16.5, 6],
      [16.5, 14],
      [8.5, 14],
    ],
  ])

  assert.equal(copy.undo(), true)
  assert.deepEqual(copy.layer_ids, ['cutout', 'bar', 'panel', 'pinned', joined])
  assert.deepEqual(copy.save(), one)
  assert.equal(copy.undo(), true)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.layer_ids, FRONT)
  assert.deepEqual(copy.save(), source)
  assert.equal(copy.undo(), false)
  assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), one)
  assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), two)
  assert.equal(copy.redo(), false)

  // A new edit after undo drops the redo branch.
  assert.equal(copy.undo(), true)
  copy.apply('xor', [joined, 'bar'], false)
  assert.equal(copy.redo(), false)
  assert.equal(copy.undo(), true)
  assert.deepEqual(copy.save(), one)
  assert.equal(copy.undo(), true)
  assert.deepEqual(copy.save(), source)

  // A saved result reopens unchanged and can be combined again.
  const reopened = new VectorBoolean(two, 'front')
  assert.deepEqual(reopened.save(), two)
  const again = reopened.apply('union', [inner, 'bar'], true)
  const both = layerOf(decode(reopened.save()), again)
  sameShape(clipperPaths(both), web('union', [layerOf(decode(two), inner), bar]))
}

{
  // Unsupported operands are refused, leaving the copy, its history and its bytes alone.
  const at = (d, id) => layerOf(d, id)
  const gradient = (id) => ({
    type: 'gradient',
    opacity: 1,
    gradient: {
      id,
      name: id,
      type: 'linear',
      angle: 0,
      x: 0,
      y: 0,
      stops: [
        { offset: 0, color: '#000000', opacity: 1 },
        { offset: 1, color: '#ffffff', opacity: 1 },
      ],
      dithering: { enabled: false, algorithm: 'none', strength: 0, seed: 0 },
    },
  })
  const union = ['frame', 'bar']
  const cases = [
    [
      'web ellipse',
      (d) => {
        at(d, 'bar').paths[0].segments = ellipse(15, -7.5, 15, 7.5)
        at(d, 'bar').shapeParams.shapeType = 'ellipse'
      },
      'union',
      union,
      NOT_RECT,
    ],
    [
      'pen triangle',
      (d) =>
        (at(d, 'bar').paths[0].segments = [
          { type: 'move', x: 0, y: 0 },
          { type: 'line', x: 30, y: 0 },
          { type: 'line', x: 0, y: -15 },
          { type: 'close' },
        ]),
      'union',
      union,
      NOT_RECT,
    ],
    ['open path', (d) => (at(d, 'bar').paths[0].closed = false), 'union', union, NOT_RECT],
    ['evenodd', (d) => (at(d, 'bar').paths[0].fillRule = 'evenodd'), 'union', union, NOT_RECT],
    [
      'zero-height drag',
      (d) => (d.artboards[0].layers[2] = rectangle('bar', [30, 20], [60, 20])),
      'union',
      union,
      NOT_RECT,
    ],
    [
      'off the 0.001 grid',
      (d) => {
        for (const k of [1, 2]) at(d, 'frame').paths[0].segments[k].x = 40.0005
      },
      'union',
      union,
      NOT_RECT,
    ],
    ['rotated', (d) => (at(d, 'frame').transform.rotation = 15), 'union', union, TRANSFORM],
    ['scaled', (d) => (at(d, 'bar').transform.scaleX = 2), 'union', union, TRANSFORM],
    ['skewed', (d) => (at(d, 'frame').transform.skewX = 0.5), 'union', union, TRANSFORM],
    ['other color', (d) => (at(d, 'bar').fill.color = '#ff0000'), 'union', union, STYLE],
    [
      'gradients',
      (d) => {
        at(d, 'frame').fill = gradient('frame-gradient')
        at(d, 'bar').fill = gradient('bar-gradient')
      },
      'union',
      union,
      STYLE,
    ],
    [
      'stroked',
      (d) =>
        (at(d, 'bar').stroke = {
          width: 2,
          color: '#000000',
          opacity: 1,
          position: 'center',
          linecap: 'butt',
          linejoin: 'miter',
          miterLimit: 4,
        }),
      'union',
      union,
      STYLE,
    ],
    ['translucent', (d) => (at(d, 'bar').opacity = 0.5), 'union', union, STYLE],
    ['hidden', (d) => (at(d, 'frame').visible = false), 'union', union, STYLE],
    ['locked', () => {}, 'union', ['frame', 'pinned'], LOCKED],
    ['group', () => {}, 'union', ['frame', 'panel'], NOT_VECTOR],
    ['nested', () => {}, 'union', ['frame', 'nested'], NOT_FOUND],
    ['other board', () => {}, 'union', ['frame', 'solo'], NOT_FOUND],
    ['missing', () => {}, 'union', ['frame', 'gone'], NOT_FOUND],
    ['repeated ID', (d) => (at(d, 'panel').children[0].id = 'bar'), 'union', union, AMBIGUOUS],
    ['three for union', () => {}, 'union', ['frame', 'bar', 'far'], OPERANDS],
    ['same layer twice', () => {}, 'subtract', ['frame', 'frame'], OPERANDS],
    ['merge of one', () => {}, 'merge', ['frame'], OPERANDS],
    ['none', () => {}, 'union', [], OPERANDS],
    ['disjoint intersect', () => {}, 'intersect', ['frame', 'far'], EMPTY],
    ['cutout minus frame', () => {}, 'subtract', ['cutout', 'frame'], EMPTY],
  ]
  for (const [label, mutate, op, ids, reason] of cases) {
    const doc = design()
    mutate(doc)
    const file = encode(doc)
    const copy = new VectorBoolean(file, 'front')
    const listed = copy.layer_ids
    fails(() => copy.apply(op, ids, true), reason, label)
    assert.equal(copy.modified, false, label)
    assert.equal(copy.undo(), false, label)
    assert.equal(copy.redo(), false, label)
    assert.deepEqual(copy.layer_ids, listed, label)
    assert.deepEqual(copy.save(), file, label)
  }
}

{
  // Bad arguments are refused before the engine runs, leaving the copy alone.
  const copy = new VectorBoolean(source, 'front')
  const pair = ['frame', 'bar']
  const OP = 'Expected op to be union, subtract, intersect, xor, divide, trim or merge'
  for (const op of ['Union', 'unite', 'difference', '', null, undefined, 0, new String('union'), ['union']]) {
    fails(() => copy.apply(op, pair, true), OP)
  }
  const IDS = 'Expected layer_ids to be an array of layer IDs'
  const revocable = Proxy.revocable([...pair], {})
  revocable.revoke()
  const trapped = new Proxy([...pair], {
    get() {
      throw new Error('trap')
    },
  })
  for (const ids of [
    'frame',
    null,
    undefined,
    { 0: 'frame', 1: 'bar', length: 2 },
    new Set(pair),
    ['frame', 7],
    ['frame', null],
    // A hole reads as undefined.
    new Array(2).fill('frame', 0, 1),
    ['frame', new String('bar')],
    ['frame', '\ud800'],
    revocable.proxy,
    trapped,
  ]) {
    fails(() => copy.apply('union', ids, true), IDS)
  }
  // Longer lists are refused with the engine's message before any ID is read.
  const unread = new Proxy(Array(129).fill('frame'), {
    get(target, key) {
      if (key !== 'length') throw new Error('read')
      return target[key]
    },
  })
  fails(() => copy.apply('merge', unread, true), OPERANDS)
  const FLAG = 'Expected delete_originals to be a boolean'
  for (const flag of ['true', 1, 0, null, undefined, new Boolean(true), []]) {
    fails(() => copy.apply('union', pair, flag), FLAG)
  }
  fails(() => copy.apply('union', pair), FLAG)
  assert.equal(copy.modified, false)
  assert.equal(copy.undo(), false)
  assert.deepEqual(copy.layer_ids, FRONT)
  assert.deepEqual(copy.save(), source)

  const FILE = 'Expected file to be a Uint8Array'
  for (const file of [
    'DESIGN',
    [...source],
    source.buffer,
    new DataView(source.buffer),
    null,
    undefined,
    new Uint8Array(16 * 2 ** 20 + 1),
  ]) {
    fails(() => new VectorBoolean(file, 'front'), FILE)
  }
  for (const file of [source.subarray(0, -1), new Uint8Array(0)]) {
    fails(() => new VectorBoolean(file, 'front'), 'Expected a complete uncompressed .crow v3 file')
  }
  const BOARD = 'Expected board_id to be a string'
  for (const id of [0, null, undefined, new String('front'), ['front'], '\udc00front']) {
    fails(() => new VectorBoolean(source, id), BOARD)
  }
  fails(() => new VectorBoolean(source), BOARD)
  fails(() => new VectorBoolean(source, 'Front'), 'No board with that ID')
  const animated = design()
  animated.artboards[0].animation = { frames: [] }
  fails(() => new VectorBoolean(encode(animated), 'front'), 'Boolean operations support static boards only')
  const clash = design()
  clash.id = 'front'
  fails(() => new VectorBoolean(encode(clash), 'front'), AMBIGUOUS)
}

// No call wrote into the caller's bytes.
assert.deepEqual(source, pristine)

console.log('VectorBoolean checks passed')
