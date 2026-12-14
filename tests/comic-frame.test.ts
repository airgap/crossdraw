import { afterAll, beforeAll, expect, test } from 'bun:test'
import {
  Canvas,
  DOMMatrix as NativeDOMMatrix,
  ImageData as NativeImageData,
  Path2D as NativePath,
} from '@napi-rs/canvas'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { exportArtboardToPDF } from '@/io/pdf-export'
import { renderArtboardCanvas } from '@/io/raster-export'
import { readTIFF } from '@/io/tiff-import'
import { DEFAULT_EXPORT_SETTINGS, performExport } from '@/ui/quick-export'
import { clearCanvasPool } from '@/render/canvas-pool'
import { drawHorizontalText, layoutText } from '@/render/text-layout'
import { useEditorStore } from '@/store/editor.store'
import { createComicFrame, insertComicFrame, updateFrame } from '@/tools/comic-frame'
import type { GroupLayer, TextLayer, VectorLayer } from '@/types'

const saved = {
  OffscreenCanvas: globalThis.OffscreenCanvas,
  DOMMatrix: globalThis.DOMMatrix,
  ImageData: globalThis.ImageData,
  Path2D: globalThis.Path2D,
}
const previous = useEditorStore.getState()
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, {
    OffscreenCanvas: Canvas,
    DOMMatrix: NativeDOMMatrix,
    ImageData: NativeImageData,
    Path2D: NativePath,
  })
})
afterAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, saved)
  useEditorStore.setState(previous)
})

test('panel resizing reflows lettering and preserves the gutter, dot tile and canvas after undo, redo and cold reopen', async () => {
  const store = useEditorStore.getState
  store().newDocument({ width: 600, height: 400, dpi: 300 })
  insertComicFrame('panel')
  const board = () => store().document.artboards[0]!
  const panel = () => board().layers.at(-1)! as GroupLayer
  const text = () => panel().children.find((l) => l.comicRole === 'lettering')! as TextLayer
  const caption = 'A panel with a longer caption'
  const original = updateFrame(panel(), { gutter: 20 }, caption)
  store().updateLayer(board().id, panel().id, original)
  const wide = layoutText(text(), (s) => s.length * 8)
  store().updateLayer(board().id, panel().id, updateFrame(panel(), { width: 160 }))
  const narrow = layoutText(text(), (s) => s.length * 8)
  expect(narrow.length).toBeGreaterThan(wide.length)
  expect(text().textWidth).toBe(128)
  store().undo()
  expect(panel().comicFrame!.width).toBe(300)
  expect(text().textWidth).toBe(268)
  store().redo()
  expect(text().textWidth).toBe(128)
  const second = createComicFrame(board(), 'panel', 300)
  const tone = panel().children[0]!,
    reused = second.children[0]!
  if (tone.type !== 'fill' || reused.type !== 'fill') throw new Error('Missing pattern')
  expect(tone.patternImageId).toBe(reused.patternImageId)
  const doc = decodeDocument(encodeDocument(store().document))
  const art = doc.artboards[0]!
  const restored = art.layers.at(-1)! as GroupLayer
  expect(restored.comicFrame).toMatchObject({ width: 160, height: 200, gutter: 20 })
  expect(restored.children.at(-1)).toMatchObject({ text: caption, textWidth: 128 })
  const before = await renderArtboardCanvas(board())
  const after = await renderArtboardCanvas(art)
  const data = after.getContext('2d')!.getImageData(0, 0, 600, 400).data
  expect(data).toEqual(before.getContext('2d')!.getImageData(0, 0, 600, 400).data)
  const red = (x: number, y: number) => data[(600 * y + x) * 4]!
  expect(red(8, 152)).toBe(255)
  expect(red(24, 152)).toBeLessThan(200)
  expect(red(184, 152)).toBe(255)
  const tiff = await performExport({ ...DEFAULT_EXPORT_SETTINGS, format: 'tiff', scale: 1, embedICC: true })
  expect(tiff.type).toBe('image/tiff')
  const buffer = await tiff.arrayBuffer()
  expect([...new Uint8Array(buffer, 0, 4)]).toEqual([73, 73, 42, 0])
  const { imageData, iccProfile } = await readTIFF(buffer)
  expect(imageData.data).toEqual(data)
  expect(iccProfile!.name).toBe('sRGB IEC61966-2.1')
  const pdf = await exportArtboardToPDF(doc, undefined, { dpi: 300 })
  expect(await pdf.text()).toContain('/MediaBox [ 0 0 144 96 ]')
})

test('justification expands wrapped lines only, and explicit spacing survives reopen', () => {
  const doc = useEditorStore.getState().document
  const board = doc.artboards[0]!
  const balloon = createComicFrame(board, 'balloon', 96)
  const layer = balloon.children.find((l) => l.type === 'text')! as TextLayer
  const letter: TextLayer = {
    ...layer,
    text: 'abc de fghi\nnext',
    textWidth: 85,
    textHeight: 150,
    fontSize: 12,
    textAlign: 'justify',
    wordSpacing: 3,
    baselineShift: 2,
    lineHeight: 1,
  }
  const reopened = decodeDocument(encodeDocument({ ...doc, artboards: [{ ...board, layers: [letter] }] })).artboards[0]!
    .layers[0]! as TextLayer
  const runs = layoutText(reopened, (text) => text.length * 10)
  expect(runs.map((r) => [r.text, r.x, r.y])).toEqual([
    ['abc', 0, -2],
    ['de', 65, -2],
    ['fghi', 0, 10],
    ['next', 0, 22],
  ])
  expect(layoutText({ ...letter, text: 'a b' }, (s) => s.length * 10)[1]!.x).toBe(23)
})

test('text follows a linked vector and moves with its start offset', () => {
  const board = useEditorStore.getState().document.artboards[0]!
  const group = createComicFrame(board, 'balloon', 96)
  const layer = group.children.find((l) => l.type === 'text')! as TextLayer
  const guide = group.children[0]! as VectorLayer
  guide.paths[0]!.segments = [
    { type: 'move', x: 0, y: 20 },
    { type: 'line', x: 100, y: 20 },
  ]
  const letter: TextLayer = {
    ...layer,
    text: 'Hi',
    textMode: 'point',
    textAlign: 'left',
    fontSize: 12,
    pathReference: guide.id,
    pathOffset: 0.5,
  }
  const canvas = new Canvas(100, 30)
  const ctx = canvas.getContext('2d')
  drawHorizontalText(ctx as unknown as CanvasRenderingContext2D, letter, null, guide)
  expect(ctx.getImageData(0, 0, 50, 30).data.every((v) => v === 0)).toBe(true)
  expect(ctx.getImageData(50, 0, 50, 30).data.some((v) => v > 0)).toBe(true)
})

test('linked type inherits its guide’s group chain exactly once through edits, undo and reopen', async () => {
  const state = useEditorStore.getState
  state().newDocument({ width: 400, height: 300, backgroundColor: 'transparent' })
  const board = () => state().document.artboards[0]!
  const source = createComicFrame(board(), 'balloon', 96)
  const origin = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
  const guide: VectorLayer = {
    ...(source.children[0] as VectorLayer),
    visible: false,
    transform: { ...origin, x: 5, y: 20 },
    paths: [
      {
        id: 'rail',
        closed: false,
        segments: [
          { type: 'move', x: 0, y: 0 },
          { type: 'line', x: 100, y: 0 },
        ],
      },
    ],
  }
  const label: TextLayer = {
    ...source.children.find((item) => item.type === 'text')!,
    transform: origin,
    textMode: 'point',
    text: 'Ink',
    fontSize: 16,
    textAlign: 'left',
  }
  const outer: GroupLayer = {
    ...source,
    id: 'outer',
    transform: { ...origin, x: 260, y: 30, rotation: 90 },
    children: [
      { ...source, id: 'inner', transform: { ...origin, x: 20, y: 40, scaleX: 2, skewX: 15 }, children: [guide] },
    ],
  }
  const captions: GroupLayer = { ...source, id: 'captions', transform: { ...origin, x: 33, y: 100 }, children: [label] }
  state().addLayer(board().id, outer)
  state().addLayer(board().id, captions)
  const read = async (art = board(), scale = 1) => {
    const canvas = await renderArtboardCanvas(art, scale)
    return canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data
  }
  const plain = await read()
  state().updateLayer(board().id, label.id, { pathReference: guide.id })
  const attached = await read()
  const bounds = (data: Uint8ClampedArray, scale = 1): [number, number, number, number] => {
    const x: number[] = [],
      y: number[] = []
    for (let i = 0; i < data.length / 4; i++)
      if (data[i * 4 + 3]) {
        x.push(i % (400 * scale))
        y.push(Math.floor(i / (400 * scale)))
      }
    expect(x.length).toBeGreaterThan(0)
    return [Math.min(...x), Math.min(...y), Math.max(...x), Math.max(...y)]
  }
  const [left, top, right, bottom] = bounds(attached)
  expect(left).toBeGreaterThanOrEqual(198)
  expect(right).toBeLessThanOrEqual(218)
  expect(top).toBeGreaterThan(60)
  expect(bottom).toBeLessThan(150)
  state().undo()
  expect(await read()).toEqual(plain)
  state().redo()
  expect(await read()).toEqual(attached)
  state().updateLayer(board().id, outer.id, { transform: { ...outer.transform, x: 300 } })
  const moved = await read()
  expect(bounds(moved)).toEqual([left + 40, top, right + 40, bottom])
  const reopened = decodeDocument(encodeDocument(state().document)).artboards[0]!
  expect(await read(reopened)).toEqual(moved)
  const inner = outer.children[0] as GroupLayer
  const together: GroupLayer = {
    ...outer,
    transform: { ...outer.transform, x: 300 },
    children: [{ ...inner, children: [guide, { ...label, pathReference: guide.id }] }],
  }
  expect(await read({ ...reopened, layers: [together] })).toEqual(moved)
  state().deleteLayer(board().id, outer.id)
  expect(await read()).toEqual(plain)
  state().undo()
  expect(await read()).toEqual(moved)
  const double = bounds(await read(reopened, 2), 2)
  for (const [i, coord] of bounds(moved).entries()) expect(Math.abs(coord * 2 - double[i]!)).toBeLessThanOrEqual(3)
})

test('raster export preserves the fill rule of each compound path after reopening', async () => {
  const store = useEditorStore.getState()
  store.newDocument({ width: 64, height: 32, dpi: 300 })
  const doc = structuredClone(useEditorStore.getState().document)
  const board = doc.artboards[0]!
  const square = (x: number, y: number, side: number): VectorLayer['paths'][number]['segments'] => [
    { type: 'move', x, y },
    { type: 'line', x: x + side, y },
    { type: 'line', x: x + side, y: y + side },
    { type: 'line', x, y: y + side },
    { type: 'close' },
  ]
  board.backgroundColor = '#ffffff'
  board.layers = [
    {
      type: 'vector',
      id: 'rings',
      name: 'Rings',
      visible: true,
      locked: false,
      opacity: 1,
      blendMode: 'normal',
      transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
      effects: [],
      fill: { type: 'solid', color: '#000000', opacity: 1 },
      stroke: null,
      paths: [
        { id: 'left', closed: true, fillRule: 'evenodd', segments: [...square(2, 2, 28), ...square(8, 8, 16)] },
        { id: 'right', closed: true, fillRule: 'nonzero', segments: [...square(34, 2, 28), ...square(40, 8, 16)] },
      ],
    },
  ]
  for (const page of [board, decodeDocument(encodeDocument(doc)).artboards[0]!]) {
    const ctx = (await renderArtboardCanvas(page)).getContext('2d')!
    const pixel = (x: number) => [...ctx.getImageData(x, 16, 1, 1).data]
    expect(pixel(4)).toEqual([0, 0, 0, 255])
    expect(pixel(16)).toEqual([255, 255, 255, 255])
    expect(pixel(48)).toEqual([0, 0, 0, 255])
  }
})
