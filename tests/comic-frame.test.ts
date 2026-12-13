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
  const { imageData, iccProfile } = readTIFF(buffer)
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
