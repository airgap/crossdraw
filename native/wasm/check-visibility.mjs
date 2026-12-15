// Checks the VisibilityCopy binding against the native mask fixture and a nested document
// written by the browser's own encoder, then reads every save back with the browser reader.
// Usage: bun wasm/check-visibility.mjs [path/to/crossdraw_wasm.js]   (default: wasm/pkg)
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'

const glue = process.argv[2]
  ? resolve(process.argv[2])
  : fileURLToPath(new URL('./pkg/crossdraw_wasm.js', import.meta.url))
const wasm = await import(pathToFileURL(glue).href)
// The web target needs its module bytes; the nodejs target loads itself.
if (typeof wasm.default === 'function') {
  await wasm.default({ module_or_path: readFileSync(glue.replace(/\.js$/, '_bg.wasm')) })
}
const { VisibilityCopy } = wasm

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

const decode = (bytes) => parseDocument(new Uint8Array(bytes).buffer).document
const states = (copy, count) => Array.from({ length: count }, (_, i) => copy.visible(i))

// Native fixture: a masked group holding a vector on "Cover", a masked vector on "Page".
const native = new Uint8Array(readFileSync(new URL('../fixtures/masks.crow', import.meta.url)))
assert.deepEqual(VisibilityCopy.layers(native), ['Panel · Cover', 'Panel / Ink 2 · Cover', 'Ink · Page'])

{
  const copy = new VisibilityCopy(native)
  const expected = decode(native)
  const group = expected.artboards[0].layers[0]
  assert.equal(copy.blend_mode(1), group.children[0].blendMode)
  for (const mode of ['multiply', 'screen', 'darken', 'lighten', 'normal']) {
    assert.equal(copy.set_blend_mode(1, mode), true)
    group.children[0].blendMode = mode
    assert.deepEqual(decode(copy.save()), expected)
  }
  copy.set_opacity(1, 0.375)
  group.children[0].opacity = 0.375
  copy.set_blend_mode(0, 'multiply')
  assert.equal(copy.undo(), true)
  fails(() => copy.set_blend_mode(1, 'overlay'), 'Expected blend')
  assert.equal(copy.set_blend_mode(1, 'normal'), false)
  assert.equal(copy.redo(), true)
  group.blendMode = 'multiply'
  assert.deepEqual(decode(copy.save()), expected)
  for (const [index, layer] of [[0, group], [1, group.children[0]]]) {
    const { x, y } = layer.transform
    const previous = copy.save()
    assert.equal(copy.can_translate(index), true)
    assert.deepEqual([...copy.position(index)], [x, y])
    assert.equal(copy.translate(index, 2.5, -3), true)
    layer.transform.x += 2.5
    layer.transform.y -= 3
    const after = copy.save()
    assert.deepEqual(decode(after), expected)
    assert.equal(copy.undo(), true)
    assert.deepEqual(copy.save(), previous)
    fails(() => copy.translate(index, '1', 0), 'Expected dx')
    fails(() => copy.translate(index, 0, null), 'Expected dy')
    fails(() => copy.translate(index, 0, Infinity), 'finite')
    assert.equal(copy.translate(index, 0, 0), false)
    assert.equal(copy.redo(), true)
    assert.deepEqual(copy.save(), after)
    const cold = new VisibilityCopy(after)
    assert.deepEqual([...cold.position(index)], [x + 2.5, y - 3])
    cold.free()
  }
  const reopened = new VisibilityCopy(copy.save())
  assert.equal(reopened.blend_mode(0), 'multiply')
  assert.equal(reopened.opacity(1), 0.375)
  while (copy.undo()) {}
  assert.deepEqual(copy.save(), native)
  reopened.free()
  copy.free()
}

{
  const copy = new VisibilityCopy(native)
  assert.deepEqual(states(copy, 3), [true, true, true])
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), native)

  assert.equal(copy.set_visible(1, true), false)
  assert.equal(copy.modified, false)
  assert.equal(copy.undo(), false)
  assert.equal(copy.set_visible(1, false), true)
  assert.deepEqual(states(copy, 3), [true, false, true])
  assert.equal(copy.modified, true)

  // One boolean marker changes, and it is the nested layer's own `visible`.
  const hidden = copy.save()
  const [at, ...rest] = changed(native, hidden)
  assert.deepEqual(rest, [])
  assert.deepEqual([native[at], hidden[at]], [0xc3, 0xc2])
  assert.deepEqual([...native.subarray(at - 8, at)], [0xa7, ...new TextEncoder().encode('visible')])
  const expected = decode(native)
  expected.artboards[0].layers[0].children[0].visible = false
  assert.deepEqual(decode(hidden), expected)
  assert.deepEqual(VisibilityCopy.layers(hidden), VisibilityCopy.layers(native))
  assert.equal(new VisibilityCopy(hidden).visible(1), false)

  assert.equal(copy.undo(), true)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), native)
  assert.equal(copy.undo(), false)
  assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), hidden)
  assert.equal(copy.redo(), false)
}

{
  // Hiding the group keeps its child's and its mask's own flags.
  const copy = new VisibilityCopy(native)
  assert.equal(copy.set_visible(0, false), true)
  assert.equal(copy.visible(1), true)
  const out = copy.save()
  assert.equal(changed(native, out).length, 1)
  const expected = decode(native)
  expected.artboards[0].layers[0].visible = false
  assert.deepEqual(decode(out), expected)
}

{
  // Bad indices, flags and files are refused without touching the copy.
  const copy = new VisibilityCopy(native)
  for (const index of [3, 1000]) {
    fails(() => copy.visible(index), 'Choose a listed layer')
    fails(() => copy.set_visible(index, false), 'Choose a listed layer')
  }
  for (const index of [-1, 0.5, NaN, Infinity, '0', null, undefined, {}, [0], 0n, true]) {
    fails(() => copy.visible(index), 'Expected a non-negative integer layer index')
    fails(() => copy.set_visible(index, false), 'Expected a non-negative integer layer index')
  }
  for (const visible of ['false', 'true', 0, 1, null, undefined, new Boolean(false), []]) {
    fails(() => copy.set_visible(0, visible), 'Expected visible to be a boolean')
  }
  fails(() => copy.set_visible(0), 'Expected visible to be a boolean')
  assert.equal(copy.modified, false)
  assert.equal(copy.undo(), false)
  assert.deepEqual(copy.save(), native)

  for (const file of ['DESIGN', [...native], native.buffer, new DataView(native.buffer), null, undefined]) {
    fails(() => new VisibilityCopy(file), 'Expected file to be a Uint8Array')
    fails(() => VisibilityCopy.layers(file), 'Expected file to be a Uint8Array')
  }
  for (const file of [native.subarray(0, -1), new Uint8Array(0)]) {
    fails(() => new VisibilityCopy(file), 'Expected a complete uncompressed .crow v3 file')
    fails(() => VisibilityCopy.layers(file), 'Expected a complete uncompressed .crow v3 file')
  }
}

// Browser-encoded nesting: two group levels, locked layers and a second board.
const transform = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
const layer = (id, name, extra = {}) => ({
  id,
  name,
  type: 'vector',
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal',
  transform,
  effects: [],
  paths: [],
  fill: null,
  stroke: null,
  ...extra,
})
const group = (id, name, children, extra = {}) => layer(id, name, { type: 'group', children, ...extra })
const board = (id, name, layers) => ({
  id,
  name,
  x: 0,
  y: 0,
  width: 32,
  height: 32,
  backgroundColor: '#ffffff',
  layers,
})
const stamp = '2026-12-14T00:00:00.000Z'
const browser = new Uint8Array(
  encodeDocument({
    id: 'nested-doc',
    metadata: {
      title: 'Nested',
      author: '',
      created: stamp,
      modified: stamp,
      colorspace: 'srgb',
      width: 32,
      height: 32,
    },
    artboards: [
      board('front', 'Front', [
        group('outer', 'Outer', [
          group('inner', 'Inner', [layer('deep', 'Deep'), layer('shy', 'Shy', { visible: false })], {
            visible: false,
          }),
          layer('side', 'Side'),
        ]),
        layer('pinned', 'Pinned', { locked: true }),
        group('sealed', 'Sealed', [layer('sealed-ink', 'Sealed ink')], { locked: true }),
      ]),
      board('back', 'Back', [layer('solo', 'Solo', { visible: false })]),
    ],
    assets: { colors: [], gradients: [], patterns: [] },
  }),
)

{
  // Locked layers and everything inside a locked group are unlisted, so no index reaches them.
  assert.deepEqual(VisibilityCopy.layers(browser), [
    'Outer · Front',
    'Outer / Inner · Front',
    'Outer / Inner / Deep · Front',
    'Outer / Inner / Shy · Front',
    'Outer / Side · Front',
    'Solo · Back',
  ])
  const copy = new VisibilityCopy(browser)
  assert.deepEqual(states(copy, 6), [true, false, true, false, true, false])
  assert.deepEqual(copy.save(), browser)
  fails(() => copy.visible(6), 'Choose a listed layer')

  for (const [index, visible] of [
    [2, false],
    [3, true],
    [5, true],
    [0, false],
  ]) {
    assert.equal(copy.set_visible(index, visible), true)
  }
  assert.deepEqual(states(copy, 6), [false, false, false, true, true, true])
  const out = copy.save()
  assert.equal(changed(browser, out).length, 4)
  // The browser reader sees only those four flags changed; the hidden inner group, the side
  // layer and the locked layers keep what the file stored.
  const expected = decode(browser)
  const [outer] = expected.artboards[0].layers
  outer.visible = false
  outer.children[0].children[0].visible = false
  outer.children[0].children[1].visible = true
  expected.artboards[1].layers[0].visible = true
  assert.deepEqual(decode(out), expected)
  assert.deepEqual(new VisibilityCopy(out).save(), out)

  for (let i = 0; i < 4; i++) assert.equal(copy.undo(), true)
  assert.equal(copy.undo(), false)
  assert.equal(copy.modified, false)
  assert.deepEqual(copy.save(), browser)
}

{
  const copy = new VisibilityCopy(browser)
  assert.equal(copy.opacity(0), 1)
  fails(() => copy.set_opacity(0, '0.5'), 'Expected opacity to be a number')
  for (const bad of [-1, 2, NaN, Infinity]) {
    fails(() => copy.set_opacity(0, bad), 'Opacity must be between 0 and 1')
  }
  assert.equal(copy.set_opacity(0, 1), false)
  assert.equal(copy.undo(), false)
  assert.equal(copy.set_opacity(0, 0.75), true)
  assert.equal(copy.set_visible(1, true), true)
  assert.equal(copy.set_opacity(2, 0), true)
  const edited = copy.save()
  const expected = decode(browser)
  const [outer] = expected.artboards[0].layers
  outer.opacity = 0.75
  outer.children[0].visible = true
  outer.children[0].children[0].opacity = 0
  assert.deepEqual(decode(edited), expected)
  const reopened = new VisibilityCopy(edited)
  assert.equal(reopened.opacity(0), 0.75)
  assert.equal(reopened.opacity(2), 0)
  assert.deepEqual(reopened.save(), edited)
  for (let i = 0; i < 3; i++) assert.equal(copy.undo(), true)
  assert.deepEqual(copy.save(), browser)
  for (let i = 0; i < 3; i++) assert.equal(copy.redo(), true)
  assert.deepEqual(copy.save(), edited)
}

console.log('VisibilityCopy checks passed')
