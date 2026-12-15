// Checks the comic_pdf and export_svg bindings against a three-board document written by the
// browser's own encoder: a vector page with a cubic path, a stroke and a masked comic panel, a
// pattern tone page and a raster page sharing one chunk. Every PDF is parsed through its
// cross-reference table and inflated, so pages, clips, patterns and images are judged by what a
// reader would see. Unsupported content must refuse the whole export.
// Usage: bun wasm/check-comic-export.mjs [path/to/crossdraw_wasm.js]   (default: wasm/pkg)
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { inflateSync } from 'node:zlib'
import { buildVariableStrokeOutline } from '../../src/render/variable-stroke.ts'
import { encodeDocument, parseDocument } from '../../src/io/file-format.ts'

const glue = process.argv[2]
  ? resolve(process.argv[2])
  : fileURLToPath(new URL('./pkg/crossdraw_wasm.js', import.meta.url))
const wasm = await import(pathToFileURL(glue).href)
// The web target needs its module bytes; the nodejs target loads itself.
if (typeof wasm.default === 'function') {
  await wasm.default({ module_or_path: readFileSync(glue.replace(/\.js$/, '_bg.wasm')) })
}
const { comic_pdf, export_svg } = wasm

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

const at = (x, y) => ({ x, y, scaleX: 1, scaleY: 1, rotation: 0 })
const base = (id, name, type, extra) => ({
  id,
  name,
  type,
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal',
  transform: at(0, 0),
  effects: [],
  ...extra,
})
const solid = (color, opacity = 1) => ({ type: 'solid', color, opacity })
const path = (id, segments) => ({ id, closed: segments.at(-1).type === 'close', segments })
const box = (id, w, h) =>
  path(id, [
    { type: 'move', x: 0, y: 0 },
    { type: 'line', x: w, y: 0 },
    { type: 'line', x: w, y: h },
    { type: 'line', x: 0, y: h },
    { type: 'close' },
  ])
const vector = (id, name, fill, paths, extra = {}) => base(id, name, 'vector', { paths, fill, stroke: null, ...extra })
const stamp = '2026-12-14T00:00:00.000Z'

// Straight RGBA where pixel (i, j) is [40i, 60j, 200, 255], except a fully transparent
// colored pixel at (0, 0) and a half-transparent blue one at (1, 0).
const tile = (() => {
  const data = new Uint8ClampedArray(4 * 3 * 4)
  for (let j = 0; j < 3; j++) for (let i = 0; i < 4; i++) data.set([40 * i, 60 * j, 200, 255], 4 * (4 * j + i))
  data.set([99, 99, 99, 0, 0, 0, 255, 128])
  return { width: 4, height: 3, data }
})()
const rgb = Uint8Array.from([...tile.data].filter((_, i) => i % 4 !== 3))
const alpha = Uint8Array.from([...tile.data].filter((_, i) => i % 4 === 3))

// A stroked shape with a cubic edge, then a half-opaque comic panel whose mask sits inside
// the frame's own transform; a pattern tone; a raster placed at (2, 1).
function design() {
  const ink = vector(
    'ink',
    'Ink',
    solid('#336699'),
    [
      path('edge', [
        { type: 'move', x: 2, y: 3 },
        { type: 'line', x: 12, y: 3 },
        { type: 'cubic', cp1x: 14, cp1y: 3, cp2x: 16, cp2y: 5, x: 16, y: 8 },
        { type: 'close' },
      ]),
    ],
    {
      transform: at(1, 2),
      stroke: { color: '#000000', opacity: 1, width: 2, position: 'center', linecap: 'round', linejoin: 'miter' },
    },
  )
  const panel = base('panel', 'Panel', 'group', {
    opacity: 0.5,
    transform: at(20, 4),
    maskType: 'vector',
    mask: vector('clip', 'Mask', solid('#ffffff'), [box('window', 10, 8)], { transform: at(1, 1) }),
    comicFrame: { kind: 'panel', width: 12, height: 10, gutter: 0 },
    children: [vector('red', 'Red', solid('#ff0000'), [box('red-box', 12, 12)])],
  })
  const tone = base('tone', 'Tone', 'fill', {
    fillType: 'pattern',
    patternImageId: 'tile',
    patternScale: 1,
    patternRotation: 0,
  })
  const paint = base('paint', 'Paint', 'raster', { transform: at(2, 1), imageChunkId: 'tile', width: 4, height: 3 })
  const board = (id, name, x, width, height, backgroundColor, layers) => ({
    id,
    name,
    x,
    y: 0,
    width,
    height,
    backgroundColor,
    layers,
  })
  return {
    id: 'comic-doc',
    metadata: { title: 'Comic', author: '', created: stamp, modified: stamp, colorspace: 'srgb', width: 40, height: 30 },
    artboards: [
      board('opening', 'Opening', 0, 40, 30, '#ffffff', [ink, panel]),
      board('tone', 'Tone', 60, 24, 16, '#ffd211', [tone]),
      board('paint', 'Paint', 100, 10, 8, '#ffffff', [paint]),
    ],
  }
}

const encode = (doc) => new Uint8Array(encodeDocument(doc, (id) => (id === 'tile' ? tile : undefined)))
const blank = new Uint8Array()
const pdf = (bytes, boards) => comic_pdf(bytes, boards, blank, blank)
const source = encode(design())
// The browser writes the shared chunk once, whichever layers name it.
assert.deepEqual(Object.keys(parseDocument(source.slice().buffer).chunks), ['tile'])
const reference = { pdf: pdf(source, [0, 1, 2]), svg: export_svg(source, 0) }

{
  const decode = (bytes) => parseDocument(bytes.slice().buffer)
  const original = decode(source)
  const cases = [
    [8, 5, 0.75],
    [2, 10, 0, 36, 10, 1],
    [4, 8, 0.25, 16, 8, 0.99, 16, 23, 0.1, 30, 23, 0.5],
    [7, 12, 0.5, 27, 12, 0.9, 7, 12, 0.5],
    [2.5, 17.9, 1, 4.8, 14.7, 0.24, 32.5, 18.1, 0.44, 32.5, 18.1, 0],
  ]
  for (const points of cases) {
    const result = wasm.sketch(source, 0, '#ac5a2f', 5, new Float32Array(points))
    const { document, chunks } = decode(result)
    const stroke = document.artboards[0].layers.pop()
    assert.deepEqual(document, original.document)
    assert.deepEqual(chunks, original.chunks)
    assert.equal(stroke.type, 'vector')
    assert.equal(stroke.stroke.color, '#ac5a2f')
    assert.equal(stroke.stroke.widthProfile.length, stroke.paths[0].segments.length)
    assert.ok(stroke.stroke.widthProfile.length >= 2)
    const web = buildVariableStrokeOutline(stroke.paths[0], stroke.stroke)
    const svg = export_svg(result, 0)
    const path = /<path d="([^"]+)" fill="#ac5a2f"/.exec(svg)
    assert.ok(path)
    const coords = path[1].match(/-?\d+(?:\.\d+)?(?:e[+-]?\d+)?/gi).map(Number)
    assert.equal(coords.length, web.length * 2)
    for (const [i, { x, y }] of web.entries()) {
      assert.ok(Math.hypot(x - coords[2*i], y - coords[2*i+1]) < 1e-8, 'browser contour vertex ' + i)
    }
    assert.notDeepEqual(wasm.proof_artboard(result, 0, blank, blank), wasm.proof_artboard(source, 0, blank, blank))
    assert.deepEqual(wasm.proof_artboard(result, 1, blank, blank), wasm.proof_artboard(source, 1, blank, blank))
    parse(pdf(result, [0, 1, 0]))
  }
  for (const points of [[], [0, 0], [1, 1, NaN], [1, 1, 2], [-1, 1, 1], [41, 0, 1]]) {
    assert.throws(() => wasm.sketch(source, 0, '#ac5a2f', 5, new Float32Array(points)))
  }
  assert.throws(() => wasm.sketch(source, 0, '#ac5a2f', 5, [1,1,1]))
  assert.deepEqual(decode(source), original)
}

// Checks the header, cross-reference table and trailer, then returns object n at index n - 1,
// each bounded by the next object's offset so binary stream data cannot end it early.
function parse(bytes) {
  const text = Buffer.from(bytes).toString('latin1')
  assert.ok(text.startsWith('%PDF-1.7\n'))
  const xref = Number(/startxref\n(\d+)\n%%EOF\n$/.exec(text)[1])
  const table = /^xref\n0 (\d+)\n0000000000 65535 f \n/.exec(text.slice(xref))
  assert.ok(table, 'xref table')
  const count = Number(table[1])
  const entries = xref + table[0].length
  const trailer = `trailer\n<< /Size ${count} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  assert.equal(text.slice(entries + 20 * (count - 1)), trailer)
  const offsets = []
  for (let id = 1; id < count; id++) {
    const entry = text.slice(entries + 20 * (id - 1), entries + 20 * id)
    assert.match(entry, /^\d{10} 00000 n \n$/)
    offsets.push(Number(entry.slice(0, 10)))
  }
  return offsets.map((start, i) => {
    const head = `${i + 1} 0 obj\n`
    const end = i + 1 < offsets.length ? offsets[i + 1] : xref
    assert.ok(text.startsWith(head, start), `object ${i + 1}`)
    const body = text.slice(start + head.length, end)
    assert.ok(body.endsWith('\nendobj\n'), `object ${i + 1} end`)
    const stream = body.indexOf('>>\nstream\n')
    if (stream === -1) return { dict: body.slice(0, -8), data: new Uint8Array() }
    const dict = body.slice(0, stream + 2)
    const length = Number(/ \/Filter \/FlateDecode \/Length (\d+) >>$/.exec(dict)[1])
    const from = start + head.length + stream + 10
    assert.equal(body.slice(stream + 10 + length), '\nendstream\nendobj\n')
    return { dict, data: new Uint8Array(inflateSync(bytes.subarray(from, from + length))) }
  })
}

const ref = (dict, key) => Number(new RegExp(`${key} (\\d+) 0 R`).exec(dict)[1])
const text = (object) => Buffer.from(object.data).toString('latin1')
// Page objects in /Kids order.
const pages = (objects) =>
  [...objects[1].dict.matchAll(/(\d+) 0 R/g)].map(([, id]) => {
    const page = objects[Number(id) - 1]
    assert.ok(page.dict.startsWith('<< /Type /Page '), page.dict)
    return page
  })
const contents = (objects, page) => text(objects[ref(page.dict, '/Contents') - 1])
// Object numbers named by prefix (such as /X) right before operator in content.
function operands(content, prefix, operator) {
  const tokens = content.split(/\s+/)
  return tokens.flatMap((t, i) => (tokens[i + 1] === operator && t.startsWith(prefix) ? [Number(t.slice(prefix.length))] : []))
}
const alphas = (objects, content) => operands(content, '/G', 'gs').map((id) => objects[id - 1].dict)
const count = (haystack, needle) => haystack.split(needle).length - 1
// Content of every form XObject, which excludes image and profile bytes.
const forms = (objects) => objects.filter((o) => o.dict.includes('/Subtype /Form')).map(text)

{
  const bytes = pdf(source, [0, 1, 2])
  assert.deepEqual(pdf(source, [0, 1, 2]), bytes, 'deterministic')
  const objects = parse(bytes)
  assert.equal(objects[0].dict, '<< /Type /Catalog /Pages 2 0 R >>')
  assert.match(objects[1].dict, /\/Count 3 >>$/)
  const [opening, tone, paint] = pages(objects)
  assert.ok(opening.dict.includes('/MediaBox [0 0 40 30]'))
  assert.ok(tone.dict.includes('/MediaBox [0 0 24 16]'))
  assert.ok(paint.dict.includes('/MediaBox [0 0 10 8]'))

  // Vector page: paths stay paths, the cubic stays a cubic, and the stroke keeps its style.
  const page = contents(objects, opening)
  assert.ok(page.startsWith('q 1 0 0 -1 0 30 cm\n/CS0 cs 1 1 1 sc\n0 0 40 30 re f\n'), page)
  assert.ok(page.endsWith('Q\n'), page)
  const edge = '3 5 m\n13 5 l\n15 5 17 7 17 10 c\nh\n'
  assert.ok(page.includes(`/CS0 cs 0.2 0.4 0.6 sc\n${edge}f\n`), page)
  assert.ok(page.includes(`/CS0 CS 0 0 0 SC\n2 w 1 J 0 j 10 M\n${edge}S\n`), page)

  // The panel's mask clips in the frame's transform, and the panel is one isolated group
  // drawn with its opacity while its children paint at full strength inside it.
  assert.ok(page.includes('q\n21 5 m\n31 5 l\n31 13 l\n21 13 l\nh\nW n\n/G'), page)
  const drawn = operands(page, '/X', 'Do')
  assert.equal(drawn.length, 1, page)
  assert.equal(alphas(objects, page).at(-1), '<< /Type /ExtGState /CA 0.5 /ca 0.5 >>')
  const form = objects[drawn[0] - 1]
  assert.ok(
    form.dict.includes('/Subtype /Form /BBox [0 0 40 30] /Group << /Type /Group /S /Transparency /I true /K false'),
    form.dict,
  )
  const inner = text(form)
  assert.ok(inner.includes('/CS0 cs 1 0 0 sc\n20 4 m\n32 4 l\n32 16 l\n20 16 l\nh\nf\n'), inner)
  for (const state of alphas(objects, inner)) assert.equal(state, '<< /Type /ExtGState /CA 1 /ca 1 >>')

  // Tone page: a tiling pattern over the chunk, flipped again for the page's y-up space.
  const toned = contents(objects, tone)
  assert.ok(toned.includes('/CS0 cs 1 0.823529 0.066667 sc\n0 0 24 16 re f\n'), toned)
  assert.ok(toned.includes('scn\n0 0 24 16 re f\nQ\n'), toned)
  const pattern = objects[operands(toned, '/P', 'scn')[0] - 1]
  assert.ok(
    pattern.dict.includes(
      '/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 4 3] /XStep 4 /YStep 3 /Matrix [1 0 0 -1 0 16]',
    ),
    pattern.dict,
  )
  assert.ok(text(pattern).startsWith('q 4 0 0 -3 0 3 cm /X'), text(pattern))
  const cell = operands(text(pattern), '/X', 'Do')[0]

  // Raster page: the same lossless image, with its top-left at (2, 1).
  const painted = contents(objects, paint)
  assert.ok(painted.includes('4 0 0 -3 2 4 cm\n/X'), painted)
  const [placed] = operands(painted, '/X', 'Do')
  assert.equal(placed, cell, 'one image object for the shared unscaled chunk')
  const image = objects[placed - 1]
  assert.ok(image.dict.includes('/Subtype /Image /Width 4 /Height 3 /ColorSpace '), image.dict)
  assert.ok(image.dict.includes('/BitsPerComponent 8 /Interpolate false'), image.dict)
  assert.deepEqual(image.data, rgb)
  const soft = objects[ref(image.dict, '/SMask') - 1]
  assert.ok(soft.dict.includes('/ColorSpace /DeviceGray'), soft.dict)
  assert.deepEqual(soft.data, alpha)

  // Nominal colors tagged with an sRGB profile; no fonts or lossy filters anywhere.
  const icc = objects.find((o) => o.dict.includes('/N 3 /Alternate /DeviceRGB'))
  assert.equal(Buffer.from(icc.data.subarray(36, 40)).toString(), 'acsp')
  for (const o of objects) {
    for (const word of ['/Font', '/DCTDecode', '/JPXDecode']) assert.ok(!o.dict.includes(word), o.dict)
  }

  // Pages follow the requested order, and a board may repeat.
  const again = parse(pdf(source, [2, 0, 2]))
  assert.deepEqual(
    pages(again).map((p) => /\/MediaBox \[([^\]]+)\]/.exec(p.dict)[1]),
    ['0 0 10 8', '0 0 40 30', '0 0 10 8'],
  )

  // Display P3 documents keep their nominal colors under a different profile.
  const wide = design()
  wide.metadata.colorspace = 'p3'
  const p3 = parse(pdf(encode(wide), [0])).find((o) => o.dict.includes('/N 3 /Alternate /DeviceRGB'))
  assert.notDeepEqual(p3.data, icc.data)
}
console.log('Multi-page comic PDF: vector, cubic, stroke, panel mask, pattern, raster and ICC passed')

{
  const svg = export_svg(source, 0)
  const lines = svg.split('\n').map((l) => l.trim())
  assert.ok(svg.startsWith('<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30" viewBox="0 0 40 30">\n'))
  assert.ok(svg.endsWith('</svg>\n'))
  assert.equal(svg.split('<g').length, svg.split('</g>').length)
  const expected = [
    '<rect width="40" height="30" fill="#ffffff"/>',
    '<g transform="translate(1 2)">',
    '<path d="M2 3 L12 3 C14 3 16 5 16 8 Z" fill="#336699" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="miter" stroke-miterlimit="10"/>',
    '</g>',
    '<defs><clipPath id="clip-1"><path d="M0 0 L10 0 L10 8 L0 8 Z" transform="translate(20 4) translate(1 1)"/></clipPath></defs>',
    '<g clip-path="url(#clip-1)">',
    '<g transform="translate(20 4)" opacity="0.5">',
    '<g>',
    '<path d="M0 0 L12 0 L12 12 L0 12 Z" fill="#ff0000"/>',
    '</g>',
    '</g>',
    '</g>',
    '</svg>',
  ]
  assert.deepEqual(lines.slice(1, -1), expected)

  // Pattern tones become exact one-pixel runs; the transparent pixel is left out.
  const toned = export_svg(source, 1)
  assert.ok(toned.includes('<defs><pattern id="pattern-1" patternUnits="userSpaceOnUse" width="4" height="3">'), toned)
  const runs = toned.split('\n').filter((l) => l.trim().startsWith('<rect x="'))
  assert.equal(runs.length, 11)
  assert.ok(toned.includes(`<rect x="1" y="0" width="1" height="1" fill="#0000ff" fill-opacity="${128 / 255}"/>`))
  assert.ok(toned.includes('<rect x="0" y="1" width="1" height="1" fill="#003cc8"/>'))
  assert.ok(!toned.includes('<rect x="0" y="0"'))
  assert.ok(toned.includes('<rect width="24" height="16" fill="url(#pattern-1)"/>'))

  fails(() => export_svg(source, 2), 'Raster layers cannot be exported as vectors')
}
console.log('Artboard SVG: paths, cubic, stroke, panel clip and exact pattern runs passed')

// Mask paths: even-odd clips are kept by SVG as clip-rule and by the PDF as W* n, changing
// nothing else, while a hidden mask is dropped by the PDF but cannot be kept by plain SVG.
{
  const evenodd = design()
  evenodd.artboards[0].layers[1].mask.paths[0].fillRule = 'evenodd'
  const file = encode(evenodd)
  assert.ok(export_svg(file, 0).includes('transform="translate(20 4) translate(1 1)" clip-rule="evenodd"/>'))
  assert.equal(export_svg(file, 0).replace(' clip-rule="evenodd"', ''), reference.svg)
  const clipped = parse(pdf(file, [0]))
  const clipPage = contents(clipped, pages(clipped)[0])
  assert.ok(clipPage.includes('q\n21 5 m\n31 5 l\n31 13 l\n21 13 l\nh\nW* n\n/G'), clipPage)
  const plain = parse(pdf(source, [0]))
  assert.equal(clipPage.replace('W* n', 'W n'), contents(plain, pages(plain)[0]))
  for (const inner of forms(clipped)) assert.ok(!inner.includes('f*'), inner)

  const implicit = design()
  assert.equal(implicit.artboards[0].layers[1].mask.paths[0].segments.pop().type, 'close')
  const implicitFile = encode(implicit)
  assert.equal(export_svg(implicitFile, 0), reference.svg)
  assert.deepEqual(pdf(implicitFile, [0]), pdf(source, [0]))

  const hidden = design()
  hidden.artboards[0].layers[1].mask.visible = false
  const unmasked = encode(hidden)
  fails(() => export_svg(unmasked, 0), 'Hidden masks are not supported')
  const objects = parse(pdf(unmasked, [0]))
  const page = contents(objects, pages(objects)[0])
  assert.ok(!page.includes('W n'), page)
  assert.equal(operands(page, '/X', 'Do').length, 1, 'still isolated for its opacity')

  // An empty mask path hides the panel in the PDF.
  const empty = design()
  empty.artboards[0].layers[1].mask.paths = [path('dot', [{ type: 'move', x: 1, y: 1 }])]
  const dropped = parse(pdf(encode(empty), [0]))
  assert.deepEqual(operands(contents(dropped, pages(dropped)[0]), '/X', 'Do'), [])

  // A scaled tone is resampled: the PDF smooths it, SVG cannot keep it exact.
  const scaled = design()
  scaled.artboards[1].layers[0].patternScale = 2
  const zoomed = encode(scaled)
  fails(() => export_svg(zoomed, 1), 'Only unscaled patterns are supported')
  const tones = parse(pdf(zoomed, [1]))
  const pattern = tones[operands(contents(tones, pages(tones)[0]), '/P', 'scn')[0] - 1]
  assert.ok(pattern.dict.includes('/Matrix [2 0 0 -2 0 16]'), pattern.dict)
  const smooth = tones[operands(text(pattern), '/X', 'Do')[0] - 1]
  assert.ok(smooth.dict.includes('/Interpolate true'), smooth.dict)
  assert.deepEqual(smooth.data, rgb)

  // A hidden layer is skipped by the PDF but stays in an SVG, so it must be exportable there.
  const blended = design()
  Object.assign(blended.artboards[0].layers[0], { visible: false, blendMode: 'multiply' })
  const kept = encode(blended)
  const shown = parse(pdf(kept, [0]))
  assert.ok(!contents(shown, pages(shown)[0]).includes('0.2 0.4 0.6 sc'))
  fails(() => export_svg(kept, 0), 'Blend modes and layer effects are not supported')
}
console.log('Mask paths, hidden masks, empty clips, scaled tones and hidden layers passed')

// Fill rules, as in the editor viewport: each path fills or clips with its own rule, written as
// SVG fill-rule or clip-rule and as PDF f* or W* n. Strokes have no rule, fill and clip rules
// never leak into each other, and any value but nonzero or evenodd refuses the export.
{
  const ink = (d) => d.artboards[0].layers[0]
  const mask = (d) => d.artboards[0].layers[1].mask
  const plain = parse(pdf(source, [0]))
  const plainPage = contents(plain, pages(plain)[0])
  const edge = '3 5 m\n13 5 l\n15 5 17 7 17 10 c\nh\n'
  const color = '/CS0 cs 0.2 0.4 0.6 sc\n'

  // An explicit nonzero rule is the default, in fills and clips alike.
  const nonzero = design()
  ink(nonzero).paths[0].fillRule = 'nonzero'
  mask(nonzero).paths[0].fillRule = 'nonzero'
  const explicit = encode(nonzero)
  assert.deepEqual(pdf(explicit, [0, 1, 2]), reference.pdf)
  assert.equal(export_svg(explicit, 0), reference.svg)

  // An even-odd fill changes that fill alone: its stroke and the panel's clip stay as they were.
  const filled = design()
  ink(filled).paths[0].fillRule = 'evenodd'
  const fillFile = encode(filled)
  const fillPdf = parse(pdf(fillFile, [0]))
  const fillPage = contents(fillPdf, pages(fillPdf)[0])
  assert.ok(fillPage.includes(`${color}${edge}f*\n`), fillPage)
  assert.ok(fillPage.includes(`2 w 1 J 0 j 10 M\n${edge}S\n`), fillPage)
  assert.equal(count(fillPage, 'f*'), 1, fillPage)
  assert.ok(!fillPage.includes('W* n'), fillPage)
  assert.equal(fillPage.replace(`${edge}f*\n`, `${edge}f\n`), plainPage)
  for (const inner of forms(fillPdf)) assert.ok(!inner.includes('f*'), inner)
  const fillSvg = export_svg(fillFile, 0)
  const fillLine = fillSvg.split('\n').find((l) => l.includes('<path d="M2 3 L12 3 C14 3 16 5 16 8 Z" '))
  assert.ok(fillLine.includes(' fill-rule="evenodd"'), fillLine)
  assert.equal(count(fillSvg, 'fill-rule='), 1, fillSvg)
  assert.ok(!fillSvg.includes('clip-rule'), fillSvg)
  assert.equal(fillSvg.replace(' fill-rule="evenodd"', ''), reference.svg)

  // Rules are per path: one even-odd path between nonzero ones changes only its own fill.
  const mixed = design()
  ink(mixed).paths = [
    { ...box('lead', 4, 4), fillRule: 'nonzero' },
    { ...ink(design()).paths[0], fillRule: 'evenodd' },
    box('tail', 6, 2),
  ]
  const mixedFile = encode(mixed)
  const mixedPdf = parse(pdf(mixedFile, [0]))
  const mixedPage = contents(mixedPdf, pages(mixedPdf)[0])
  const lead = '1 2 m\n5 2 l\n5 6 l\n1 6 l\nh\n'
  const tail = '1 2 m\n7 2 l\n7 4 l\n1 4 l\nh\n'
  const fills = [`${color}${lead}f\n`, `${color}${edge}f*\n`, `${color}${tail}f\n`]
  const found = fills.map((op) => mixedPage.indexOf(op))
  assert.ok(found.every((at) => at !== -1), mixedPage)
  assert.deepEqual([...found].sort((a, b) => a - b), found, 'fills keep path order')
  assert.equal(count(mixedPage, 'f*'), 1, mixedPage)
  for (const shape of [lead, edge, tail]) assert.ok(mixedPage.includes(`${shape}S\n`), mixedPage)
  const style =
    'fill="#336699" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="miter" stroke-miterlimit="10"/>'
  const shapes = export_svg(mixedFile, 0)
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l.startsWith('<path ') && l.includes('fill="#336699"'))
  assert.deepEqual(
    shapes.map((l) => l.replace(' fill-rule="evenodd"', '')),
    [
      `<path d="M0 0 L4 0 L4 4 L0 4 Z" ${style}`,
      `<path d="M2 3 L12 3 C14 3 16 5 16 8 Z" ${style}`,
      `<path d="M0 0 L6 0 L6 2 L0 2 Z" ${style}`,
    ],
  )
  assert.deepEqual(
    shapes.map((l) => count(l, ' fill-rule="evenodd"')),
    [0, 1, 0],
  )

  // Mask paths keep their own rules too, and never change a fill.
  const masked = design()
  mask(masked).paths = [{ ...box('window', 10, 8), fillRule: 'evenodd' }, box('inner', 6, 4)]
  const maskFile = encode(masked)
  const maskPdf = parse(pdf(maskFile, [0]))
  const maskPage = contents(maskPdf, pages(maskPdf)[0])
  assert.ok(
    maskPage.includes('q\n21 5 m\n31 5 l\n31 13 l\n21 13 l\nh\nW* n\n21 5 m\n27 5 l\n27 9 l\n21 9 l\nh\nW n\n/G'),
    maskPage,
  )
  assert.equal(count(maskPage, 'W* n'), 1, maskPage)
  assert.ok(maskPage.includes(`${color}${edge}f\n`), maskPage)
  assert.ok(!maskPage.includes('f*'), maskPage)
  for (const inner of forms(maskPdf)) assert.ok(!inner.includes('f*'), inner)
  const maskSvg = export_svg(maskFile, 0)
  assert.ok(
    maskSvg.includes(
      '<defs><clipPath id="clip-1"><path d="M0 0 L10 0 L10 8 L0 8 Z" transform="translate(20 4) translate(1 1)" clip-rule="evenodd"/></clipPath></defs>',
    ),
    maskSvg,
  )
  assert.ok(
    maskSvg.includes(
      '<defs><clipPath id="clip-2"><path d="M0 0 L6 0 L6 4 L0 4 Z" transform="translate(20 4) translate(1 1)"/></clipPath></defs>',
    ),
    maskSvg,
  )
  assert.equal(count(maskSvg, 'clip-rule='), 1, maskSvg)
  assert.ok(!maskSvg.includes('fill-rule'), maskSvg)

  // A stroke has no fill rule, so an even-odd outline with no fill draws as a nonzero one.
  const outline = (rule) => {
    const doc = design()
    ink(doc).fill = null
    if (rule) ink(doc).paths[0].fillRule = rule
    return encode(doc)
  }
  assert.deepEqual(pdf(outline('evenodd'), [0]), pdf(outline(), [0]))
  assert.equal(export_svg(outline('evenodd'), 0).replace(' fill-rule="evenodd"', ''), export_svg(outline(), 0))

  // Unknown rules are refused wherever a path is read, even with no fill or after a valid path.
  const unknown = ['even-odd', 'EvenOdd', 'evenOdd', 'NONZERO', 'nonzero ', ' evenodd', 'winding', '', 0, 1, true, false, {}, [], ['evenodd']]
  for (const rule of unknown) {
    const places = [
      (d) => (ink(d).paths[0].fillRule = rule),
      (d) => {
        ink(d).fill = null
        ink(d).paths[0].fillRule = rule
      },
      (d) => (ink(d).paths = [{ ...ink(d).paths[0], fillRule: 'evenodd' }, { ...box('late', 4, 4), fillRule: rule }]),
      (d) => (mask(d).paths[0].fillRule = rule),
      (d) => (mask(d).paths = [{ ...mask(d).paths[0], fillRule: 'evenodd' }, { ...box('late', 4, 4), fillRule: rule }]),
    ]
    for (const mutate of places) {
      const doc = design()
      mutate(doc)
      const file = encode(doc)
      fails(() => pdf(file, [0]), 'Invalid path fill rule')
      fails(() => export_svg(file, 0), 'Invalid path fill rule')
    }
  }
  // Refused calls leave later exports unchanged.
  assert.deepEqual(pdf(source, [0, 1, 2]), reference.pdf)
  assert.equal(export_svg(source, 0), reference.svg)
}
console.log('Per-path nonzero and even-odd fills and clips passed; unknown rules are refused')

{
  const doc = design()
  const paint = doc.artboards[2].layers[0]
  paint.effects = [{
    id: '1b4e28ba-2fa1-11d2-883f-0016d3cca427', type: 'color-adjust', enabled: true, opacity: 1,
    params: { kind: 'color-adjust', adjustType: 'invert' },
  }]
  doc.artboards[1].layers[0].opacity = 0.55
  const objects = parse(pdf(encode(doc), [1, 2]))
  const [tones, adjusted] = pages(objects)
  const page = contents(objects, tones)
  assert.deepEqual(alphas(objects, page), ['<< /Type /ExtGState /CA 0.55 /ca 0.55 >>'])
  const inner = text(objects[operands(page, '/X', 'Do')[0] - 1])
  assert.deepEqual(alphas(objects, inner), ['<< /Type /ExtGState /CA 1 /ca 1 >>'])
  const cell = objects[operands(inner, '/P', 'scn')[0] - 1]
  const original = objects[operands(text(cell), '/X', 'Do')[0] - 1]
  const inverted = objects[operands(contents(objects, adjusted), '/X', 'Do')[0] - 1]
  assert.deepEqual(original.data, rgb)
  assert.deepEqual(inverted.data, rgb.map((v, i) => alpha[Math.floor(i / 3)] === 0 ? 0 : 255 - v))
  for (const image of [original, inverted]) assert.deepEqual(objects[ref(image.dict, '/SMask') - 1].data, alpha)
  paint.effects[0].type = 'blur'
  fails(() => pdf(encode(doc), [1, 2]), 'Unsupported layer effects')
}
console.log('Shared original and adjusted image, soft masks and isolated screentone opacity passed')

// Blend modes, as in the proof: an unclipped vector blends each fill and stroke on the page
// inside a saved state, and a group blends once as its isolated form. SVG refuses them all.
{
  const svgRefusal = 'Blend modes and layer effects are not supported'
  const edge = '3 5 m\n13 5 l\n15 5 17 7 17 10 c\nh\n'
  const normal = (alpha) => `<< /Type /ExtGState /CA ${alpha} /ca ${alpha} >>`
  for (const [mode, name] of [['multiply', 'Multiply'], ['screen', 'Screen'], ['darken', 'Darken'], ['lighten', 'Lighten']]) {
    const state = (alpha) => `<< /Type /ExtGState /CA ${alpha} /ca ${alpha} /BM /${name} >>`

    // The stroke blends over the vector's own fill, then the mode ends before the panel.
    const direct = design()
    Object.assign(direct.artboards[0].layers[0], { blendMode: mode, opacity: 0.5 })
    const directFile = encode(direct)
    fails(() => export_svg(directFile, 0), svgRefusal)
    const objects = parse(pdf(directFile, [0]))
    const page = contents(objects, pages(objects)[0])
    const [g] = operands(page, '/G', 'gs')
    const strokes = `/G${g} gs\n/CS0 CS 0 0 0 SC\n2 w 1 J 0 j 10 M\n${edge}S\n`
    assert.ok(page.includes(`q\n/G${g} gs\n/CS0 cs 0.2 0.4 0.6 sc\n${edge}f\n${strokes}Q\nq\n21 5 m\n`), page)
    assert.deepEqual(alphas(objects, page), [state(0.5), state(0.5), normal(0.5)])

    // The real files' panel: a masked normal group with one translucent blended child keeps its
    // clip and opacity, while the child blends inside it with the group's empty backdrop.
    const child = design()
    Object.assign(child.artboards[0].layers[1].children[0], { blendMode: mode, opacity: 0.75 })
    const childFile = encode(child)
    fails(() => export_svg(childFile, 0), svgRefusal)
    const panelled = parse(pdf(childFile, [0]))
    const panelPage = contents(panelled, pages(panelled)[0])
    assert.ok(panelPage.includes('q\n21 5 m\n31 5 l\n31 13 l\n21 13 l\nh\nW n\n/G'), panelPage)
    assert.equal(alphas(panelled, panelPage).at(-1), normal(0.5))
    const drawn = operands(panelPage, '/X', 'Do')
    assert.equal(drawn.length, 1, panelPage)
    const inner = text(panelled[drawn[0] - 1])
    const [h] = operands(inner, '/G', 'gs')
    assert.equal(inner, `q\n/G${h} gs\n/CS0 cs 1 0 0 sc\n20 4 m\n32 4 l\n32 16 l\n20 16 l\nh\nf\nQ\n`)
    assert.deepEqual(alphas(panelled, inner), [state(0.75)])

    // A blended panel blends once, with its opacity; its content stays at full strength.
    const grouped = design()
    grouped.artboards[0].layers[1].blendMode = mode
    const groupFile = encode(grouped)
    fails(() => export_svg(groupFile, 0), svgRefusal)
    const blended = parse(pdf(groupFile, [0]))
    const groupPage = contents(blended, pages(blended)[0])
    assert.equal(alphas(blended, groupPage).at(-1), state(0.5))
    const [form] = operands(groupPage, '/X', 'Do')
    for (const s of alphas(blended, text(blended[form - 1]))) assert.equal(s, normal(1))
    assert.deepEqual(pdf(groupFile, [1, 2]), pdf(source, [1, 2]))
  }

  // Modes the proof does not composite refuse, as in the proof.
  for (const mode of ['overlay', 'color-dodge', 'hue', 'Multiply', 'multiply ', '']) {
    const odd = design()
    odd.artboards[0].layers[1].children[0].blendMode = mode
    const file = encode(odd)
    fails(() => pdf(file, [0]), 'Unsupported blend mode')
    fails(() => export_svg(file, 0), svgRefusal)
  }
  // A clipped layer would blend over its empty run instead of over its base.
  const clipped = design()
  clipped.artboards[0].layers.reverse()
  Object.assign(clipped.artboards[0].layers[1], { clipToBelow: true, blendMode: 'multiply' })
  const clippedFile = encode(clipped)
  fails(() => pdf(clippedFile, [0]), 'Blend modes inside clipping runs are not supported in PDFs')
  fails(() => export_svg(clippedFile, 0), 'Clipping groups are not supported')
  const images = design()
  images.artboards[1].layers[0].blendMode = 'darken'
  images.artboards[2].layers[0].blendMode = 'multiply'
  const imageFile = encode(images)
  const painted = parse(pdf(imageFile, [1, 2]))
  const [tone, raster] = pages(painted)
  assert.deepEqual(alphas(painted, contents(painted, tone)), ['<< /Type /ExtGState /CA 1 /ca 1 /BM /Darken >>'])
  assert.deepEqual(alphas(painted, contents(painted, raster)), ['<< /Type /ExtGState /CA 1 /ca 1 /BM /Multiply >>'])
  const inner = text(painted[operands(contents(painted, tone), '/X', 'Do')[0] - 1])
  assert.deepEqual(alphas(painted, inner), [normal(1)])
  fails(() => export_svg(imageFile, 1), svgRefusal)
  assert.deepEqual(pdf(source, [0, 1, 2]), reference.pdf)
  assert.equal(export_svg(source, 0), reference.svg)
}
console.log('Multiply, screen, darken and lighten blend per paint and per group; other blends are refused')

{
  const ink = (d) => d.artboards[0].layers[0]
  const panel = (d) => d.artboards[0].layers[1]
  const both = (text) => [text, text]
  const clipped = design()
  clipped.artboards[0].layers.reverse()
  clipped.artboards[0].layers[1].clipToBelow = true
  const fileWithClip = encode(clipped)
  const groups = parse(pdf(fileWithClip, [0]))
  const mask = groups.find(({dict}) => dict.includes('/SMask << /Type /Mask /S /Alpha /G '))
  assert.ok(mask, 'the panel alpha must constrain the ink')
  const maskId = Number(mask.dict.match(/\/G (\d+) 0 R/)[1])
  assert.match(text(groups[maskId - 1]), /20 4 m\n32 4 l\n32 16 l\n20 16 l\nh\nf/)
  assert.match(contents(groups, pages(groups)[0]), /21 5 m\n31 5 l\n31 13 l\n21 13 l\nh\nW n/)
  assert.ok(groups.some((obj) => obj.dict.includes('/Subtype /Form') && text(obj).includes('15 5 17 7 17 10 c')))
  fails(() => export_svg(fileWithClip, 0), 'Clipping groups are not supported')
  assert.deepEqual(pdf(fileWithClip, [1]), pdf(source, [1]))
  assert.equal(export_svg(fileWithClip, 1), export_svg(source, 1))

  // Each mutation breaks board 0 only; [PDF message, SVG message].
  const refused = [
    ['blend mode', (d) => (ink(d).blendMode = 'overlay'), ['Unsupported blend mode', 'Blend modes and layer effects are not supported']],
    ['effects', (d) => (ink(d).effects = [{ type: 'shadow' }]), ['Only raster color adjustments are supported as layer effects', 'Blend modes and layer effects are not supported']],
    ['rotation', (d) => (ink(d).transform.rotation = 30), both('Scaled, rotated or skewed layers are not supported')],
    ['scale', (d) => (ink(d).transform.scaleX = 2), both('Scaled, rotated or skewed layers are not supported')],
    ['unknown fill rule', (d) => (ink(d).paths[0].fillRule = 'even-odd'), both('Invalid path fill rule')],
    ['unknown clip rule', (d) => (panel(d).mask.paths[0].fillRule = 'evenOdd'), both('Invalid path fill rule')],
    [
      'arc segment',
      (d) => (ink(d).paths[0].segments[1].type = 'arc'),
      both('Only move, line, cubic and close path segments are supported'),
    ],
    [
      'no leading move',
      (d) => (ink(d).paths[0].segments[0].type = 'line'),
      both('Paths must start with a move'),
    ],
    [
      'closed flag',
      (d) => (ink(d).paths[0].closed = false),
      both("A path's closed flag must match its last segment"),
    ],
    [
      'visible path missing close',
      (d) => assert.equal(ink(d).paths[0].segments.pop().type, 'close'),
      both("A path's closed flag must match its last segment"),
    ],
    ['gradient fill', (d) => (ink(d).fill.type = 'gradient'), both('Only solid vector fills are supported')],
    ['dashed stroke', (d) => (ink(d).stroke.dasharray = [2, 2]), both('Only plain centered strokes are supported')],
    ['inside stroke', (d) => (ink(d).stroke.position = 'inside'), both('Only plain centered strokes are supported')],
    ['alpha mask', (d) => (panel(d).maskType = 'alpha'), both('Only vector clip masks are supported')],
    ['frame border', (d) => (panel(d).comicFrame.border = '#ff0000'), both('Unsupported field "border"')],
    ['mask feather', (d) => (panel(d).mask.feather = 5), both('Unsupported layer field "feather"')],
    ['background', (d) => (d.artboards[0].backgroundColor = 'red'), both('Colors must be #rrggbb')],
    ['board size', (d) => (d.artboards[0].width = 9000), both("Artboard exceeds the proof's size limit")],
    ['color space', (d) => (d.metadata.colorspace = 'cmyk'), ['Unsupported document color space', 'sRGB documents only']],
    ['embedded profile', (d) => (d.metadata.iccProfile = { name: 'custom' }), both('Embedded working profiles are unsupported')],
  ]
  for (const [label, mutate, [inPdf, inSvg]] of refused) {
    const doc = design()
    mutate(doc)
    const file = encode(doc)
    fails(() => pdf(file, [0]), inPdf)
    fails(() => export_svg(file, 0), inSvg)
    // The board itself is refused, not the document, unless the change is document-wide.
    if (!['color space', 'embedded profile'].includes(label)) {
      assert.ok(pdf(file, [1]).length > 0, label)
      assert.ok(export_svg(file, 1).length > 0, label)
    }
  }

  // Text needs fonts in the PDF and is never written as SVG text.
  const lettered = design()
  lettered.artboards[0].layers.push(
    base('words', 'Words', 'text', {
      text: 'H',
      fontFamily: 'sans-serif',
      fontSize: 10,
      fontWeight: 'normal',
      fontStyle: 'normal',
      textAlign: 'left',
      lineHeight: 1,
      letterSpacing: 0,
      color: '#000000',
    }),
  )
  const words = encode(lettered)
  assert.throws(() => pdf(words, [0]))
  fails(() => export_svg(words, 0), 'Text layers are not supported')

  // One unsupported board refuses every page: no partial document.
  const mixed = design()
  mixed.artboards[2].layers[0].transform.x = 2.5
  const file = encode(mixed)
  assert.equal(pages(parse(pdf(file, [0, 1]))).length, 2)
  fails(() => pdf(file, [0, 2]), 'Raster layers must sit on whole pixels')
  fails(() => pdf(file, [2, 0]), 'Raster layers must sit on whole pixels')

  const rotated = design()
  rotated.artboards[1].layers[0].patternRotation = 45
  fails(() => pdf(encode(rotated), [1]), 'Rotated patterns are not supported')
  fails(() => export_svg(encode(rotated), 1), 'Rotated patterns are not supported')
}
console.log('Unsupported layers, paths, strokes, masks, boards and documents are refused')

{
  // Board lists, indices, files and fonts are checked before anything is exported.
  for (const boards of [[], new Array(257).fill(0)]) fails(() => pdf(source, boards), 'Choose 1 to 256 artboards')
  for (const boards of [[3], [0, 7]]) fails(() => pdf(source, boards), 'Choose an existing artboard')
  for (const boards of [[-1], [0.5], ['0'], [null], [undefined], [2 ** 32], [NaN], [0n], [true], [0, , 1]]) {
    fails(() => pdf(source, boards), 'Expected a non-negative integer artboard index')
  }
  for (const boards of [0, '0', null, undefined, {}, { length: 1, 0: 0 }, new Uint32Array([0]), new Set([0])]) {
    fails(() => pdf(source, boards), 'Expected boards to be an array of artboard indices')
  }
  for (const index of [3, 1000]) fails(() => export_svg(source, index), 'Choose an existing artboard')
  for (const index of [-1, 0.5, NaN, Infinity, '0', null, undefined, {}, [0], 0n, true]) {
    fails(() => export_svg(source, index), 'Expected a non-negative integer artboard index')
  }
  for (const file of ['DESIGN', [...source], source.buffer, new DataView(source.buffer), null, undefined]) {
    fails(() => pdf(file, [0]), 'Expected file to be a Uint8Array')
    fails(() => export_svg(file, 0), 'Expected file to be a Uint8Array')
  }
  for (const file of [source.subarray(0, -1), new Uint8Array(0)]) {
    fails(() => pdf(file, [0]), 'Expected a complete uncompressed .crow v3 file')
    fails(() => export_svg(file, 0), 'Expected a complete uncompressed .crow v3 file')
  }
  for (const font of ['font', [0], blank.buffer, null, undefined, new Uint8Array(16 * 1024 * 1024 + 1)]) {
    fails(() => comic_pdf(source, [0], font, blank), 'Expected regular to be a Uint8Array of at most 16 MiB')
    fails(() => comic_pdf(source, [0], blank, font), 'Expected bold to be a Uint8Array of at most 16 MiB')
  }
  // Refused calls leave later exports unchanged.
  assert.deepEqual(pdf(source, [0, 1, 2]), reference.pdf)
  assert.equal(export_svg(source, 0), reference.svg)
}
console.log('Comic export checks passed')
