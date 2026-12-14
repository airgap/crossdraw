// Checks the SymbolFillCopy binding against a document written by the browser's own encoder,
// reads every save back with the browser reader and resolves each instance with the editor's
// own symbol resolver, so a shared fill is judged by what the editor would draw.
// Usage: bun wasm/check-symbol.mjs [path/to/crossdraw_wasm.js]   (default: wasm/pkg)
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'
import { resolveInstance } from '../../src/tools/symbols.ts'

const glue = process.argv[2]
  ? resolve(process.argv[2])
  : fileURLToPath(new URL('./pkg/crossdraw_wasm.js', import.meta.url))
const wasm = await import(pathToFileURL(glue).href)
// The web target needs its module bytes; the nodejs target loads itself.
if (typeof wasm.default === 'function') {
  await wasm.default({ module_or_path: readFileSync(glue.replace(/\.js$/, '_bg.wasm')) })
}
const { SymbolFillCopy } = wasm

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

function indexOf(bytes, needle) {
  const hits = [...bytes.keys()].filter((i) => needle.every((b, j) => bytes[i + j] === b))
  assert.equal(hits.length, 1)
  return hits[0]
}

const decode = (bytes) => parseDocument(new Uint8Array(bytes).buffer).document
const encode = (doc) => new Uint8Array(encodeDocument(doc))

function find(layers, id) {
  for (const layer of layers) {
    if (layer.id === id) return layer
    const hit = layer.type === 'group' ? find(layer.children, id) : undefined
    if (hit) return hit
  }
}

function instancesOf(layers) {
  return layers.flatMap((l) =>
    l.type === 'symbol-instance' ? [l] : l.type === 'group' ? instancesOf(l.children) : [],
  )
}

// What the editor draws for a layer ID under every board instance, nested ones included.
function drawn(doc, id) {
  const defs = doc.symbols
  return Object.fromEntries(
    doc.artboards
      .flatMap((b) => instancesOf(b.layers))
      .map((i) => [i.id, find(resolveInstance(i, defs.find((s) => s.id === i.symbolId), defs).children, id)]),
  )
}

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
const vector = (id, name, fill, extra = {}) => base(id, name, 'vector', { paths: [], fill, stroke: null, ...extra })
const group = (id, name, children, extra = {}) => base(id, name, 'group', { children, ...extra })
const instance = (id, name, symbolId, extra = {}) => base(id, name, 'symbol-instance', { symbolId, ...extra })
const solid = (color, opacity = 1) => ({ type: 'solid', color, opacity })
const stamp = '2026-12-14T00:00:00.000Z'

// A button whose face is stored in uppercase inside a group, beside a gradient edge and an
// unfilled shine, with an opacity-only Hover variant; a badge holding a dot and a nested
// button. The board links the button three times, once with an opacity override and the
// variant, once inside a locked group, and the badge once.
function design() {
  const face = vector('face', 'Face', solid('#FF8800', 0.5), {
    paths: [
      {
        id: 'face-path',
        closed: true,
        segments: [
          { type: 'move', x: 0, y: 0 },
          { type: 'line', x: 8, y: 0 },
          { type: 'line', x: 8, y: 8 },
        ],
      },
    ],
  })
  const edge = vector('edge', 'Edge', {
    type: 'gradient',
    opacity: 1,
    gradient: {
      id: 'edge-gradient',
      name: 'Edge',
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
  return {
    id: 'symbol-doc',
    metadata: { title: 'Symbols', author: '', created: stamp, modified: stamp, colorspace: 'srgb', width: 32, height: 32 },
    artboards: [
      {
        id: 'front',
        name: 'Front',
        x: 0,
        y: 0,
        width: 32,
        height: 32,
        backgroundColor: '#ffffff',
        layers: [
          instance('plain', 'Plain', 'button'),
          instance('faded', 'Faded', 'button', { activeVariant: 'Hover', overrides: { face: { opacity: 0.25 } } }),
          group('panel', 'Panel', [instance('kept', 'Kept', 'button', { locked: true })], { locked: true }),
          instance('badge-1', 'Badge 1', 'badge'),
        ],
      },
    ],
    symbols: [
      {
        id: 'button',
        name: 'Button',
        width: 8,
        height: 8,
        layers: [group('frame', 'Frame', [face, edge]), vector('shine', 'Shine', null)],
        variants: [{ id: 'hover', name: 'Hover', propertyValues: {}, layerOverrides: { face: { opacity: 0.8 } } }],
      },
      {
        id: 'badge',
        name: 'Badge',
        width: 4,
        height: 4,
        layers: [vector('dot', 'Dot', solid('#00ff00')), instance('nested', 'Nested', 'button')],
      },
    ],
    assets: { colors: [], gradients: [], patterns: [] },
  }
}

const symbolFace = (doc) => doc.symbols[0].layers[0].children[0]
const source = encode(design())
const before = decode(source)

{
  // Every instance, including the overridden, locked and nested ones, draws the definition's fill.
  const faces = drawn(before, 'face')
  assert.deepEqual(Object.keys(faces), ['plain', 'faded', 'kept', 'badge-1'])
  for (const face of Object.values(faces)) assert.deepEqual(face.fill, solid('#FF8800', 0.5))
  assert.deepEqual(
    Object.values(faces).map((f) => f.opacity),
    [1, 0.25, 1, 1],
  )
}

// The gradient edge and the unfilled shine are not listed.
assert.deepEqual(SymbolFillCopy.layers(source), ['Face · Button', 'Dot · Badge'])

{
  const copy = new SymbolFillCopy(source, 0)
  assert.equal(copy.color, '#ff8800')
  // plain, faded, kept and the badge's nested button.
  assert.equal(copy.instances, 4)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), source)

  // The same color in another case is no change.
  assert.equal(copy.set_color('#ff8800'), false)
  assert.equal(copy.undo(), false)
  assert.equal(copy.set_color('#123abc'), true)
  assert.equal(copy.color, '#123abc')
  assert.equal(copy.modified, true)

  // One 7-byte fixstr changes in place, and it is the face's own `fill.color`.
  const out = copy.save()
  const at = indexOf(source, [0xa7, ...new TextEncoder().encode('#FF8800')])
  assert.ok(changed(source, out).every((i) => i > at && i < at + 8))
  assert.deepEqual([...out.subarray(at, at + 8)], [0xa7, ...new TextEncoder().encode('#123abc')])
  const expected = decode(source)
  symbolFace(expected).fill.color = '#123abc'
  assert.deepEqual(decode(out), expected)

  // Every instance now draws the new color, with its own opacity untouched.
  const after = decode(out)
  const faces = drawn(after, 'face')
  assert.equal(Object.keys(faces).length, 4)
  for (const face of Object.values(faces)) assert.deepEqual(face.fill, solid('#123abc', 0.5))
  assert.deepEqual(
    Object.values(faces).map((f) => f.opacity),
    [1, 0.25, 1, 1],
  )
  assert.deepEqual(drawn(after, 'dot'), drawn(before, 'dot'))
  assert.deepEqual(drawn(after, 'edge'), drawn(before, 'edge'))

  // Reopening finds the saved color and returns the saved bytes unchanged.
  assert.deepEqual(SymbolFillCopy.layers(out), SymbolFillCopy.layers(source))
  const reopened = new SymbolFillCopy(out, 0)
  assert.equal(reopened.color, '#123abc')
  assert.equal(reopened.instances, 4)
  assert.equal(reopened.modified, false)
  assert.deepEqual(reopened.save(), out)
  assert.deepEqual(new SymbolFillCopy(encode(after), 0).save(), encode(after))

  assert.equal(copy.undo(), true)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), source)
  assert.equal(copy.undo(), false)
  assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), out)
  assert.equal(copy.redo(), false)

  // Choosing the source color again restores the source bytes, uppercase included.
  assert.equal(copy.set_color('#ff8800'), true)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), source)
  assert.equal(copy.redo(), false)
}

{
  // The badge's own fill reaches its one instance and leaves the button alone.
  const copy = new SymbolFillCopy(source, 1)
  assert.equal(copy.color, '#00ff00')
  assert.equal(copy.instances, 1)
  assert.equal(copy.set_color('#0a0b0c'), true)
  const after = decode(copy.save())
  assert.deepEqual(drawn(after, 'dot')['badge-1'].fill, solid('#0a0b0c'))
  assert.deepEqual(drawn(after, 'face'), drawn(before, 'face'))
}

{
  // Fills an instance or variant overrides, or a slot can replace, would not be shared, so
  // the resolver draws something else for at least one instance and the binding refuses.
  const unshared = [
    ['instance fill', (d) => (d.artboards[0].layers[0].overrides = { face: { fill: solid('#0000ff') } })],
    ['instance hidden fill', (d) => (d.artboards[0].layers[0].overrides = { face: { fill: null } })],
    ['variant fill', (d) => (d.symbols[0].variants[0].layerOverrides.face.fill = solid('#0000ff'))],
    ['nested fill', (d) => (d.symbols[1].layers[1].overrides = { face: { fill: null } })],
    [
      'slot',
      (d) => {
        Object.assign(d.symbols[0].layers[0], { isSlot: true, slotName: 'body' })
        d.artboards[0].layers[0].slotContent = { body: [vector('swap', 'Swap', solid('#0000ff'))] }
      },
    ],
  ]
  for (const [label, mutate] of unshared) {
    const doc = design()
    mutate(doc)
    const file = encode(doc)
    // A slot replacement leaves no face at all in that instance.
    const faces = Object.values(drawn(decode(file), 'face'))
    assert.equal(faces.length, 4)
    assert.ok(
      faces.some((f) => f?.fill?.color !== '#FF8800'),
      `${label} should change what an instance draws`,
    )
    assert.deepEqual(SymbolFillCopy.layers(file), ['Dot · Badge'], label)
    assert.equal(new SymbolFillCopy(file, 0).color, '#00ff00', label)
    fails(() => new SymbolFillCopy(file, 1), 'Choose a listed symbol fill')
  }

  // Stored colors that would need a lossy conversion, and locked layers, are unlisted too.
  const refused = [
    (d) => (symbolFace(d).fill.color = '#f80'),
    (d) => (symbolFace(d).fill.color = '#ff8800cc'),
    (d) => (symbolFace(d).fill.color = 'rgb(255, 136, 0)'),
    (d) => (symbolFace(d).locked = true),
    (d) => (d.symbols[0].layers[0].locked = true),
  ]
  for (const mutate of refused) {
    const doc = design()
    mutate(doc)
    assert.deepEqual(SymbolFillCopy.layers(encode(doc)), ['Dot · Badge'])
  }
}

{
  // Bad colors, indices and files are refused without touching the copy.
  const copy = new SymbolFillCopy(source, 0)
  for (const color of [
    '#FF8800',
    '#f80',
    '#ff8800cc',
    'ff8800',
    '#-ff880',
    'rgb(255, 136, 0)',
    0xff8800,
    null,
    undefined,
    new String('#ff8800'),
    ['#ff8800'],
  ]) {
    fails(() => copy.set_color(color), 'Expected color to be lowercase #rrggbb')
  }
  fails(() => copy.set_color(), 'Expected color to be lowercase #rrggbb')
  assert.equal(copy.color, '#ff8800')
  assert.equal(copy.modified, false)
  assert.equal(copy.undo(), false)
  assert.deepEqual(copy.save(), source)

  for (const index of [2, 1000]) fails(() => new SymbolFillCopy(source, index), 'Choose a listed symbol fill')
  for (const index of [-1, 0.5, NaN, Infinity, '0', null, undefined, {}, [0], 0n, true]) {
    fails(() => new SymbolFillCopy(source, index), 'Expected a non-negative integer layer index')
  }
  for (const file of ['DESIGN', [...source], source.buffer, new DataView(source.buffer), null, undefined]) {
    fails(() => new SymbolFillCopy(file, 0), 'Expected file to be a Uint8Array')
    fails(() => SymbolFillCopy.layers(file), 'Expected file to be a Uint8Array')
  }
  for (const file of [source.subarray(0, -1), new Uint8Array(0)]) {
    fails(() => new SymbolFillCopy(file, 0), 'Expected a complete uncompressed .crow v3 file')
    fails(() => SymbolFillCopy.layers(file), 'Expected a complete uncompressed .crow v3 file')
  }

  // A document without symbols lists nothing.
  const plain = design()
  delete plain.symbols
  plain.artboards[0].layers = []
  assert.deepEqual(SymbolFillCopy.layers(encode(plain)), [])
  fails(() => new SymbolFillCopy(encode(plain), 0), 'Choose a listed symbol fill')
}

console.log('SymbolFillCopy checks passed')
