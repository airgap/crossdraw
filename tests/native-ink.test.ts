import { frameLayers, selectCel } from '@/animation/cels'
import { expect, test } from 'bun:test'
import { createCanvas, loadImage } from '@napi-rs/canvas'
import { encodeDocument, parseDocument } from '@/io/file-format'
import { exportArtboardToSVG } from '@/io/svg-export'

test('native pressure ink stays editable with a tapered path, round tap and fractional coordinates', async () => {
  const file = Bun.file(new URL('../native/fixtures/pressure.crow', import.meta.url))
  const { document } = parseDocument(await file.arrayBuffer())
  const copy = parseDocument(encodeDocument(document))
  expect(copy.document).toEqual(document)
  const [board] = copy.document.artboards
  expect(board!.layers.map((layer) => layer.type)).toEqual(['vector', 'vector', 'vector'])
  const first = board!.layers[0]!
  if (first.type !== 'vector') throw new Error('Expected an editable vector')
  expect(first.paths[0]!.segments[1]).toEqual({
    type: 'line',
    x: 384.5,
    y: 200,
  })
  const svg = exportArtboardToSVG(copy.document)
  const image = await loadImage(Buffer.from(svg))
  const canvas = createCanvas(image.width, image.height)
  const ctx = canvas.getContext('2d')
  ctx.drawImage(image, 0, 0)
  const pixels = ctx.getImageData(0, 0, image.width, image.height).data
  const ink = (x: number, y: number) => pixels[4 * (y * image.width + x)]! < 128
  const width = (x: number) => Array.from({ length: 30 }, (_, i) => ink(x, 185 + i)).filter(Boolean).length
  expect(ink(256, 400)).toBe(true)
  expect(ink(256, 410)).toBe(false)
  expect(width(144)).toBeGreaterThan(0)
  expect(width(144)).toBeLessThan(width(384))
  expect(width(384)).toBeLessThan(width(860))
})

test('native hidden layers remain editable and stacking order survives browser history and save', async () => {
  const { useEditorStore } = await import('@/store/editor.store')
  const previous = useEditorStore.getState()
  const file = Bun.file(new URL('../native/fixtures/layers.crow', import.meta.url))
  const { document } = parseDocument(await file.arrayBuffer())
  const board = document.artboards[0]!
  const [red, blue, green] = board.layers
  expect(board.layers.map((l) => l.visible)).toEqual([true, true, false])
  const state = useEditorStore.getState
  const sample = async () => {
    const svg = exportArtboardToSVG(state().document)
    const image = await loadImage(Buffer.from(svg))
    const ctx = createCanvas(image.width, image.height).getContext('2d')
    ctx.drawImage(image, 0, 0)
    return [ctx.getImageData(510, 384, 1, 1), ctx.getImageData(215, 620, 1, 1)].map((p) => [...p.data])
  }
  try {
    useEditorStore.setState({ document })
    const initial = await sample()
    expect(initial).toEqual([
      [46, 94, 216, 255],
      [255, 255, 255, 255],
    ])
    state().setLayerVisibility(board.id, green!.id, true)
    const shown = await sample()
    expect(shown[1]).toEqual([33, 136, 87, 255])
    state().reorderLayer(board.id, red!.id, 2)
    const moved = await sample()
    expect(moved[0]).toEqual([220, 56, 85, 255])
    state().undo()
    expect(await sample()).toEqual(shown)
    state().undo()
    expect(await sample()).toEqual(initial)
    state().redo()
    state().redo()
    const copy = parseDocument(encodeDocument(state().document)).document
    expect(copy.artboards[0]!.layers).toEqual([blue!, { ...green!, visible: true }, red!])
    useEditorStore.setState({ document: copy })
    expect(await sample()).toEqual(moved)
  } finally {
    useEditorStore.setState(previous, true)
  }
})

test('native paint retains straight alpha and a separate editable ink layer in a browser save', async () => {
  const file = Bun.file(new URL('../native/fixtures/paint.crow', import.meta.url))
  const { document, chunks } = parseDocument(await file.arrayBuffer())
  const [paint, ink] = document.artboards[0]!.layers
  if (paint?.type !== 'raster' || ink?.type !== 'vector') throw new Error('Expected paint under ink')
  expect([paint.opacity, ink.blendMode, ink.opacity]).toEqual([0.75, 'multiply', 0.5])
  const source = chunks[paint.imageChunkId]!
  const at = (x: number, y: number) => 4 * (y * source.width + x)
  expect([...source.data.slice(at(16, 6), at(17, 6))]).toEqual([192, 80, 136, 128])
  expect(source.data[3]).toBe(0)
  const ctx = createCanvas(source.width, source.height).getContext('2d')
  const pixels = ctx.createImageData(source.width, source.height)
  pixels.data.set(source.data)
  pixels.data.set([1, 2, 3, 4], 0)
  const edited = parseDocument(
    encodeDocument(document, (id) => (id === paint.imageChunkId ? (pixels as ImageData) : undefined)),
  )
  expect(edited.document).toEqual(document)
  expect(edited.chunks[paint.imageChunkId]!.data).toEqual(new Uint8Array(pixels.data))
  expect(source.data[3]).toBe(0)
})

test('native animation keeps frame timing, editable adjustments and unmodified paint in the web editor', async () => {
  const { applyFrame, getFrameDuration, reorderFrame } = await import('@/animation/timeline')
  const { applyInvert } = await import('@/filters/color-adjust')
  const file = Bun.file(new URL('../native/fixtures/animation.crow', import.meta.url))
  const { document, chunks } = parseDocument(await file.arrayBuffer())
  const board = document.artboards[0]!
  const timeline = board.animation!
  const paint = board.layers[0]!
  if (paint.type !== 'raster') throw new Error('Expected paint under ink')
  expect(paint.effects![0]!.params).toEqual({
    kind: 'color-adjust',
    adjustType: 'invert',
  })
  expect(board.layers[1]!.effects![0]!.params).toEqual({
    kind: 'color-adjust',
    adjustType: 'posterize',
    levels: 4,
  })
  const source = chunks[paint.imageChunkId]!
  const pixels = createCanvas(32, 16).getContext('2d').createImageData(32, 16) as ImageData
  pixels.data.set(source.data)
  const offset = 4 * (6 * source.width + 16)
  expect([...applyInvert(pixels).data.slice(offset, offset + 4)]).toEqual([63, 175, 119, 128])
  const states = (i: number) => applyFrame(timeline, i, board).layers.map((l) => [l.visible, l.opacity])
  expect(states(0)).toEqual([
    [true, 0.75],
    [true, 0.5],
  ])
  expect(states(1)).toEqual([
    [true, 1],
    [false, 0.5],
  ])
  board.animation = reorderFrame(timeline, 0, 1)
  const saved = parseDocument(encodeDocument(document, (id) => (id === paint.imageChunkId ? pixels : undefined)))
  const reopened = saved.document.artboards[0]!
  expect(reopened).toEqual(board)
  expect([0, 1].map((i) => getFrameDuration(reopened.animation!, i))).toEqual([230, 120])
  expect(saved.chunks[paint.imageChunkId]!.data).toEqual(source.data)
})

test('shape geometry and moved paint survive a browser project copy', async () => {
  const file = Bun.file(new URL('../native/fixtures/shapes.crow', import.meta.url))
  const { document, chunks } = parseDocument(await file.arrayBuffer())
  const layers = document.artboards[0]!.layers
  expect(layers.map((l) => l.name)).toEqual(['夕陽', 'Panel', 'Sun', 'Hills', 'Hills copy', 'Line 5'])
  const paint = layers[0]!
  if (paint.type !== 'raster') throw new Error('Expected a paint layer')
  const data = chunks[paint.imageChunkId]!
  const at = (x: number, y: number) => [...data.data.slice((y * data.width + x) * 4, (y * data.width + x + 1) * 4)]
  expect(at(96, 80)).toEqual([0, 0, 0, 0])
  expect(at(225, 80)).toEqual([255, 201, 101, 255])
  const paths = layers.slice(1).map((l) => {
    if (l.type !== 'vector') throw new Error('Expected an editable vector layer')
    return l.paths[0]!
  })
  expect(new Set(paths.map((p) => p.id)).size).toBe(5)
  expect(paths.map((p) => p.segments.length)).toEqual([5, 29, 31, 31, 2])
  expect(paths[3]!.segments).toEqual(
    paths[2]!.segments.map((s) => {
      if (s.type !== 'line' && s.type !== 'move') throw new Error('Expected editable points')
      return { ...s, y: s.y + 19 }
    }),
  )
  const pixels = createCanvas(data.width, data.height)
    .getContext('2d')
    .createImageData(data.width, data.height) as ImageData
  pixels.data.set(data.data)
  const saved = parseDocument(encodeDocument(document, (id) => (id === paint.imageChunkId ? pixels : undefined)))
  expect(saved.document).toEqual(document)
  expect(saved.chunks[paint.imageChunkId]!.data).toEqual(data.data)
})

test('web migration leaves native ink and paint intact and promotes legacy effects to filter layers', async () => {
  for (const version of [1, 2]) {
    for (const name of ['pressure', 'paint', 'animation']) {
      const bytes = await Bun.file(new URL(`../native/fixtures/${name}.crow`, import.meta.url)).arrayBuffer()
      const expected = parseDocument(bytes.slice(0))
      new DataView(bytes).setUint32(6, version, true)
      const migrated = parseDocument(bytes)
      if (name === 'animation') {
        expect(migrated.document.artboards[0]!.layers.map((l) => l.type)).toEqual([
          'filter',
          'raster',
          'filter',
          'vector',
        ])
      } else {
        expect(migrated.document).toEqual(expected.document)
        expect(migrated.chunks).toEqual(expected.chunks)
      }
    }
  }
})

test('native independent drawings retain frame-specific edits through web selection and save', async () => {
  const file = Bun.file(new URL('../native/fixtures/independent.crow', import.meta.url))
  const { document } = parseDocument(await file.arrayBuffer())
  const board = document.artboards[0]!
  expect(board.animation!.currentFrame).toBe(1)
  expect(board.animation!.frames.map((f) => f.duration)).toEqual([100, 100])
  const first = frameLayers(board, 0)
  const second = frameLayers(board, 1)
  expect(first).toHaveLength(4)
  expect(second).toHaveLength(4)
  expect(first.slice(0, 3)).toEqual(second.slice(0, 3))
  expect(first[3]!.id).not.toBe(second[3]!.id)
  selectCel(board, 0)
  expect(board.layers).toEqual(first)
  board.layers[3]!.name = 'Web cel edit'
  const saved = parseDocument(encodeDocument(document)).document.artboards[0]!
  selectCel(saved, 1)
  expect(saved.layers).toEqual(second)
  selectCel(saved, 0)
  expect(saved.layers[3]!.name).toBe('Web cel edit')
})

test('native raster cels keep independent pixel chunks when a browser edit changes frames and saves', async () => {
  const file = Bun.file(new URL('../native/fixtures/raster-cels.crow', import.meta.url))
  const { document, chunks } = parseDocument(await file.arrayBuffer())
  const board = document.artboards[0]!
  const first = frameLayers(board, 0)[0]!
  const second = frameLayers(board, 1)[0]!
  if (first.type !== 'raster' || second.type !== 'raster') throw new Error('Expected raster cels')
  expect(first.id).toBe(second.id)
  expect(first.imageChunkId).not.toBe(second.imageChunkId)
  expect(board.animation!.currentFrame).toBe(1)
  expect(board.animation!.frames.map((frame) => frame.duration)).toEqual([120, 240])
  const pixels = new Map<string, ImageData>()
  for (const [id, chunk] of Object.entries(chunks)) {
    const { width, height } = chunk
    const image = createCanvas(width, height).getContext('2d').createImageData(width, height) as ImageData
    image.data.set(chunk.data)
    pixels.set(id, image)
  }
  expect(pixels.size).toBe(2)
  const sky = pixels.get(first.imageChunkId)!
  expect([...sky.data.slice(0, 4)]).toEqual([24, 52, 74, 255])
  expect([...pixels.get(second.imageChunkId)!.data.slice(0, 4)]).toEqual([243, 146, 50, 255])
  selectCel(board, 0)
  sky.data.set([41, 72, 185, 255])
  const saved = parseDocument(encodeDocument(document, (id) => pixels.get(id)))
  expect(saved.document).toEqual(document)
  expect(saved.chunks[first.imageChunkId]!.data).toEqual(new Uint8Array(sky.data))
  expect(saved.chunks[second.imageChunkId]!.data).toEqual(chunks[second.imageChunkId]!.data)
  selectCel(saved.document.artboards[0]!, 1)
  expect(saved.document.artboards[0]!.layers[0]).toEqual(second)
})
