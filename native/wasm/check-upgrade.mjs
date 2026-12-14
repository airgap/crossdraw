// Checks upgrade_project against the web editor's own migrators: each legacy file is decoded
// with msgpackr, migrated by src/io/migrations.ts and compared whole with the Wasm output.
// Usage: bun wasm/check-upgrade.mjs path/to/crossdraw_wasm.js
import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { pack, unpack } from 'msgpackr'
import { migrateData } from '../../src/io/migrations.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, upgrade_project } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })

// Rust errors arrive as thrown strings, not Error objects.
function fails(run, text) {
  let error
  try {
    run()
  } catch (e) {
    error = e
  }
  assert.equal(typeof error, 'string', `expected a refusal mentioning ${text}`)
  assert.ok(error.includes(text), `${error} should mention ${text}`)
}

// Every call, accepted or refused, must leave the caller's bytes as they were.
function upgrade(bytes) {
  const before = bytes.slice()
  try {
    return upgrade_project(bytes)
  } finally {
    assert.deepEqual(bytes, before)
  }
}

// The encodeDocument layout with any version and header bytes.
function file(version, payload, { flags = 0, reserved = 0 } = {}) {
  const body = pack(payload)
  const bytes = new Uint8Array(16 + body.length)
  const view = new DataView(bytes.buffer)
  bytes.set(new TextEncoder().encode('DESIGN'))
  view.setUint32(6, version, true)
  bytes[10] = flags
  bytes[11] = reserved
  view.setUint32(12, body.length, true)
  bytes.set(body, 16)
  return bytes
}

// The production web path: the decoded payload through the registered migrators.
function webUpgrade(bytes) {
  const version = new DataView(bytes.buffer, bytes.byteOffset).getUint32(6, true)
  return migrateData(unpack(bytes.subarray(16)), version, 3)
}

// encodeDocument passes the document through JSON.stringify, which drops undefined fields
// such as the filterParams of an effect that had no params.
function saved(value) {
  if (Array.isArray(value)) return value.map(saved)
  if (!value || typeof value !== 'object' || ArrayBuffer.isView(value)) return value
  return Object.fromEntries(
    Object.entries(value)
      .filter(([, v]) => v !== undefined)
      .map(([k, v]) => [k, saved(v)]),
  )
}

// The decoded payload of a complete, uncompressed v3 file.
function current(out) {
  assert.ok(out instanceof Uint8Array)
  const view = new DataView(out.buffer, out.byteOffset, out.byteLength)
  assert.equal(String.fromCharCode(...out.subarray(0, 6)), 'DESIGN')
  assert.equal(view.getUint32(6, true), 3)
  assert.equal(view.getUint16(10), 0)
  assert.equal(view.getUint32(12, true), out.length - 16)
  return unpack(out.subarray(16))
}

function byId(value, id, found = []) {
  if (Array.isArray(value)) value.forEach((v) => byId(v, id, found))
  else if (value && typeof value === 'object' && !ArrayBuffer.isView(value)) {
    if (value.id === id) found.push(value)
    Object.values(value).forEach((v) => byId(v, id, found))
  }
  return found
}

const stamp = '2020-01-01T00:00:00.000Z'
const transform = (x = 0, y = 0) => ({ x, y, scaleX: 1, scaleY: 1, rotation: 0 })
const plane = (seed) => Uint8Array.from({ length: 3 * 2 * 4 }, (_, i) => (seed + i * 29) & 255)
const frontPixels = plane(7)
const backPixels = plane(150)
const layer = (id, type, extra = {}) => ({
  id,
  name: id,
  type,
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal',
  transform: transform(),
  effects: [],
  ...extra,
})

const legacy = () => ({
  id: 'legacy-doc',
  metadata: {
    title: 'Legacy',
    author: 'Ink',
    created: stamp,
    modified: stamp,
    colorspace: 'srgb',
    width: 64,
    height: 48,
    custom: { tags: ['a', 'b'], ratio: 1.25, nested: { depth: [1, [2, -3]] } },
  },
  artboards: [
    {
      id: 'front',
      name: 'Front',
      x: 0,
      y: 0,
      width: 64,
      height: 48,
      backgroundColor: '#ffffff',
      guides: { horizontal: [12.5, 24], vertical: [-3] },
      layers: [
        layer('outer', 'group', {
          opacity: 0.75,
          blendMode: 'multiply',
          transform: transform(5, 6),
          effects: [
            { id: 'glow', type: 'outer-glow', enabled: true, opacity: 0.25, params: { radius: 6, spread: [1, 2] } },
          ],
          children: [
            layer('levels', 'adjustment', {
              transform: transform(1, 2),
              adjustmentType: 'levels',
              params: { black: 10, white: 240, gamma: 1.2, channels: { r: [0, 255] } },
            }),
            layer('inner', 'group', {
              children: [
                layer('paint', 'raster', {
                  imageChunkId: 'front-pixels',
                  mask: {
                    id: 'paint-mask',
                    type: 'adjustment',
                    adjustmentType: 'curves',
                    params: { kind: 'curves', points: [[0, 0], [128, 140], [255, 255]] },
                  },
                  effects: [
                    {
                      id: 'shadow',
                      type: 'drop-shadow',
                      enabled: false,
                      opacity: 0.5,
                      params: { offsetX: 2, offsetY: -3, blur: 4.5, color: '#00000080' },
                    },
                    { id: 'soft', type: 'gaussian-blur', enabled: null, opacity: null, params: { radius: 2 } },
                    { id: 'bare', type: 'noise' },
                  ],
                }),
                layer('tone', 'adjustment'),
              ],
            }),
          ],
        }),
      ],
    },
    {
      id: 'back',
      name: 'Back',
      x: 80,
      y: 0,
      width: 32,
      height: 32,
      guides: { horizontal: [], vertical: [16] },
      layers: [layer('solo', 'raster', { imageChunkId: 'back-pixels' })],
    },
  ],
  assets: { colors: [{ id: 'swatch', value: '#123456' }], gradients: [], patterns: [] },
  symbols: [{ id: 'stamp', name: 'Stamp', layers: [layer('stamp-ink', 'vector')] }],
  comments: [{ id: 'note', text: 'keep', layerId: 'paint' }],
  rasterChunks: {
    'front-pixels': { width: 3, height: 2, data: frontPixels },
    'back-pixels': { width: 3, height: 2, data: backPixels },
  },
})

{
  // v1 and v2: nested groups, a mask, adjustments and effects match the web result exactly.
  const outputs = []
  for (const version of [1, 2]) {
    const bytes = file(version, legacy())
    const out = upgrade(bytes)
    const native = current(out)
    const web = webUpgrade(bytes)
    const [bare] = byId(web, 'bare-filter')
    assert.ok(Object.hasOwn(bare, 'filterParams') && bare.filterParams === undefined)
    assert.deepEqual(native, saved(web))

    // The same result spelled out, so a migration that did nothing could not pass.
    const source = legacy()
    const [outer] = native.artboards[0].layers.slice(1)
    assert.deepEqual(
      native.artboards[0].layers.map((l) => l.id),
      ['glow-filter', 'outer'],
    )
    assert.deepEqual(
      outer.children.map((l) => l.id),
      ['levels', 'inner'],
    )
    const inner = outer.children[1].children
    assert.deepEqual(
      inner.map((l) => l.id),
      ['shadow-filter', 'soft-filter', 'bare-filter', 'paint', 'tone'],
    )
    const filter = { type: 'filter', locked: false, blendMode: 'normal', transform: transform(), effects: [] }
    assert.deepEqual(native.artboards[0].layers[0], {
      ...filter,
      id: 'glow-filter',
      name: 'Outer Glow',
      visible: true,
      opacity: 0.25,
      filterParams: { radius: 6, spread: [1, 2] },
    })
    assert.deepEqual(inner.slice(0, 3), [
      {
        ...filter,
        id: 'shadow-filter',
        name: 'Drop Shadow',
        visible: false,
        opacity: 0.5,
        filterParams: { offsetX: 2, offsetY: -3, blur: 4.5, color: '#00000080' },
      },
      { ...filter, id: 'soft-filter', name: 'gaussian-blur', visible: true, opacity: 1, filterParams: { radius: 2 } },
      { ...filter, id: 'bare-filter', name: 'Noise', visible: true, opacity: 1 },
    ])
    assert.equal(outer.effects, undefined)
    assert.equal(inner[3].effects, undefined)
    assert.deepEqual(outer.children[0].filterParams, { kind: 'levels', black: 10, white: 240, gamma: 1.2, channels: { r: [0, 255] } })
    assert.equal(outer.children[0].type, 'filter')
    assert.equal(outer.children[0].adjustmentType, undefined)
    assert.deepEqual(inner[3].mask, {
      id: 'paint-mask',
      type: 'filter',
      filterParams: { kind: 'curves', points: [[0, 0], [128, 140], [255, 255]] },
    })
    assert.deepEqual(inner[4], layer('tone', 'filter'))
    // Everything the migration does not rewrite is kept: metadata, guides, the second board,
    // symbols, comments, assets and every raster chunk.
    for (const key of ['id', 'metadata', 'assets', 'symbols', 'comments']) assert.deepEqual(native[key], source[key])
    assert.deepEqual(native.artboards[0].guides, source.artboards[0].guides)
    assert.deepEqual(native.artboards[1], source.artboards[1])
    assert.deepEqual(Object.keys(native.rasterChunks).sort(), ['back-pixels', 'front-pixels'])
    assert.deepEqual(new Uint8Array(native.rasterChunks['front-pixels'].data), frontPixels)
    assert.deepEqual(new Uint8Array(native.rasterChunks['back-pixels'].data), backPixels)
    assert.deepEqual(
      [native.rasterChunks['front-pixels'].width, native.rasterChunks['front-pixels'].height],
      [3, 2],
    )

    // Already current, so a second upgrade changes nothing.
    assert.deepEqual(upgrade(out), out)
    // The result is a copy: changing it leaves the input alone.
    const kept = bytes.slice()
    upgrade(bytes).fill(0)
    assert.deepEqual(bytes, kept)
    // A view into a larger buffer is read from its own offset.
    const shifted = new Uint8Array(bytes.length + 3)
    shifted.set(bytes, 3)
    assert.deepEqual(upgrade(shifted.subarray(3)), out)
    outputs.push(out)
  }
  // v1 → v2 changes nothing, in the web migrators and here.
  assert.deepEqual(outputs[0], outputs[1])
  assert.deepEqual(webUpgrade(file(1, legacy())), webUpgrade(file(2, legacy())))
}

{
  // A legacy file with nothing to convert only changes version.
  const doc = legacy()
  doc.artboards[0].layers = [layer('plain', 'raster', { imageChunkId: 'front-pixels' })]
  const bytes = file(1, doc)
  const native = current(upgrade(bytes))
  assert.deepEqual(native, unpack(bytes.subarray(16)))
  assert.deepEqual(native, saved(webUpgrade(bytes)))
}

{
  // v3 is returned byte for byte; the web applies no migrator to it either, so v3 effects keep
  // their v3 meaning.
  const v3 = file(3, legacy())
  assert.deepEqual(upgrade(v3), v3)
  assert.deepEqual(webUpgrade(v3), unpack(v3.subarray(16)))
  const native = new Uint8Array(readFileSync(new URL('../fixtures/masks.crow', import.meta.url)))
  assert.deepEqual(upgrade(native), native)
}
console.log('v1, v2 and v3 upgrades match the web migrators object for object')

{
  // Conversions the web editor would make lossy or ambiguous are refused, and the web result
  // shows what would have been lost. v3 copies of the same documents are not migrated.
  const EFFECT = 'This legacy effect cannot become a filter layer without losing settings'
  const ADJUSTMENT = 'This adjustment layer cannot become a filter layer without losing settings'
  const UNVISITED = 'Legacy effects outside artboard layer stacks would change meaning in v3'
  const one = (doc, id) => byId(doc, id)[0]
  const cases = [
    [
      (d) => (one(d, 'paint-mask').effects = [{ id: 'mask-blur', type: 'blur', params: { radius: 1 } }]),
      'Effects on a layer mask would be discarded',
      (w) => assert.deepEqual([byId(w, 'mask-blur-filter').length, one(w, 'paint-mask').effects], [0, undefined]),
    ],
    [
      (d) => (one(d, 'levels').params.kind = 'curves'),
      ADJUSTMENT,
      (w) => assert.equal(one(w, 'levels').filterParams.kind, 'curves'),
    ],
    [
      (d) => delete one(d, 'levels').params,
      ADJUSTMENT,
      (w) => assert.deepEqual([one(w, 'levels').adjustmentType, one(w, 'levels').filterParams], [undefined, undefined]),
    ],
    [
      (d) => (one(d, 'shadow').blendMode = 'multiply'),
      EFFECT,
      (w) => assert.equal(one(w, 'shadow-filter').blendMode, 'normal'),
    ],
    [
      (d) => (one(d, 'soft').type = 'toString'),
      EFFECT,
      (w) => assert.equal(typeof one(w, 'soft-filter').name, 'function'),
    ],
    [(d) => (one(d, 'shadow').enabled = 1), EFFECT, (w) => assert.equal(one(w, 'shadow-filter').visible, 1)],
    [(d) => (one(d, 'shadow').opacity = 2), EFFECT, (w) => assert.equal(one(w, 'shadow-filter').opacity, 2)],
    [
      (d) => delete one(d, 'shadow').id,
      EFFECT,
      (w) => assert.equal(byId(w, 'undefined-filter').length, 1),
    ],
    [
      (d) => (one(d, 'soft').id = 'shadow'),
      'Converted filter layer ID "shadow-filter" is already in use',
      (w) => assert.equal(byId(w, 'shadow-filter').length, 2),
    ],
    [
      (d) => (d.comments[0].layerId = 'soft-filter'),
      'Converted filter layer ID "soft-filter" is already in use',
      (w) => assert.deepEqual([w.comments[0].layerId, one(w, 'soft-filter').type], ['soft-filter', 'filter']),
    ],
    [
      (d) => (one(d, 'paint-mask').id = 'levels'),
      'Invalid or repeated legacy layer ID',
      (w) => assert.equal(byId(w, 'levels').length, 2),
    ],
    [
      (d) => (one(d, 'stamp-ink').type = 'adjustment'),
      UNVISITED,
      (w) => assert.equal(one(w, 'stamp-ink').type, 'adjustment'),
    ],
    [
      (d) => (d.artboards[0].animation = { cels: { c1: [layer('cel-ink', 'raster', { effects: [{ id: 'cb', type: 'blur' }] })] } }),
      UNVISITED,
      (w) => assert.equal(one(w, 'cel-ink').effects.length, 1),
    ],
    [
      (d) => (one(d, 'paint').slotContent = { body: [layer('slotted', 'adjustment')] }),
      UNVISITED,
      (w) => assert.equal(one(w, 'slotted').type, 'adjustment'),
    ],
    [
      (d) => (one(d, 'paint').children = [layer('nested', 'raster', { effects: [{ id: 'nb', type: 'blur' }] })]),
      UNVISITED,
      (w) => assert.equal(one(w, 'nested').effects.length, 1),
    ],
  ]
  for (const [edit, message, lost] of cases) {
    const doc = legacy()
    edit(doc)
    for (const version of [1, 2]) {
      const bytes = file(version, doc)
      fails(() => upgrade(bytes), message)
      lost(webUpgrade(bytes))
    }
    const v3 = file(3, doc)
    assert.deepEqual(upgrade(v3), v3)
  }

  // Documents and chunks the web editor would not open.
  const invalid = [
    [(d) => (d.artboards[1].width = -1), 'Invalid artboard dimensions'],
    [(d) => (d.artboards[1].height = 0), 'Invalid artboard dimensions'],
    [(d) => delete d.metadata, 'Invalid legacy .crow document'],
    [(d) => (d.id = 7), 'Invalid legacy .crow document'],
    [(d) => delete d.artboards, 'Invalid legacy .crow document'],
  ]
  for (const [edit, message] of invalid) {
    const doc = legacy()
    edit(doc)
    for (const version of [1, 2]) fails(() => upgrade(file(version, doc)), message)
  }
  const short = legacy()
  short.rasterChunks['front-pixels'].data = frontPixels.subarray(4)
  for (const version of [1, 2, 3]) fails(() => upgrade(file(version, short)), 'Invalid raster data for "front-pixels"')
}
console.log('Lossy, ambiguous and invalid conversions were refused with the input unchanged')

{
  const good = file(2, legacy())
  const complete = 'Expected a complete uncompressed .crow file up to 16 MiB'
  const magic = good.slice()
  magic[5] = 'X'.charCodeAt(0)
  const longer = new Uint8Array(good.length + 1)
  longer.set(good)
  for (const bad of [
    good.subarray(0, -1),
    longer,
    magic,
    file(2, legacy(), { flags: 1 }),
    file(2, legacy(), { reserved: 1 }),
    good.subarray(0, 15),
    new Uint8Array(),
    new Uint8Array(16 * 2 ** 20),
  ]) {
    fails(() => upgrade(bad), complete)
  }
  for (const version of [0, 4, 2 ** 32 - 1]) {
    fails(() => upgrade(file(version, legacy())), `Cannot upgrade .crow format version ${version}`)
  }
  const garbage = file(2, 0)
  garbage[16] = 0xc1
  assert.throws(() => upgrade(garbage), (e) => typeof e === 'string')

  // Anything but a Uint8Array of at most 16 MiB is refused before it is copied.
  for (const bad of [
    'DESIGN',
    null,
    undefined,
    0,
    [...good],
    { length: good.length },
    good.buffer,
    new DataView(good.buffer),
    Uint8ClampedArray.from(good),
    Int8Array.from(good),
    new Proxy(good, {}),
    Object.create(Uint8Array.prototype),
    new Uint8Array(16 * 2 ** 20 + 1),
  ]) {
    fails(() => upgrade_project(bad), 'Expected file to be a Uint8Array of at most 16 MiB')
  }
  const gone = good.slice()
  structuredClone(gone.buffer, { transfer: [gone.buffer] })
  fails(() => upgrade_project(gone), complete)
  assert.deepEqual(good, file(2, legacy()))
}
console.log('Malformed headers, versions and inputs were refused')
