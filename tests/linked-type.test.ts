import { test, expect } from 'bun:test'
import { Canvas } from '@napi-rs/canvas'
import { drawHorizontalText } from '@/render/text-layout'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { useEditorStore } from '@/store/editor.store'
import type { TextLayer, VectorLayer } from '@/types'

test('text on a secondary arc follows the guide transform and retains path, spacing and OpenType settings on reopen', () => {
  useEditorStore.getState().newDocument({ width: 300, height: 200 })
  const doc = useEditorStore.getState().document
  const board = doc.artboards[0]!
  const common = {
    visible: true,
    locked: false,
    blendMode: 'normal' as const,
    opacity: 1,
    effects: [],
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
  }
  const guide: VectorLayer = {
    ...common,
    type: 'vector',
    id: 'line',
    name: 'Guides',
    fill: null,
    stroke: null,
    transform: { ...common.transform, x: 30, skewX: 20 },
    paths: [
      {
        id: 'straight',
        closed: false,
        segments: [
          { type: 'move', x: 0, y: 30 },
          { type: 'line', x: 200, y: 30 },
        ],
      },
      {
        id: 'arc',
        closed: false,
        segments: [
          { type: 'move', x: 0, y: 180 },
          { type: 'arc', rx: 80, ry: 80, rotation: 0, largeArc: false, sweep: true, x: 160, y: 180 },
        ],
      },
    ],
  }
  const label: TextLayer = {
    ...common,
    type: 'text',
    id: 'label',
    name: 'Label',
    text: '888',
    fontSize: 16,
    fontWeight: 'normal',
    fontStyle: 'normal',
    textMode: 'point',
    fontFamily: 'monospace',
    color: '#000000',
    textAlign: 'center',
    letterSpacing: 1,
    lineHeight: 1.2,
    pathReference: guide.id,
    pathIndex: 1,
    pathOffset: 0.5,
    wordSpacing: 3,
    baselineShift: 4,
    openTypeFeatures: { liga: true, salt: true, tnum: true },
  }
  const [path, text] = decodeDocument(encodeDocument({ ...doc, artboards: [{ ...board, layers: [guide, label] }] }))
    .artboards[0]!.layers
  expect(text).toEqual(label)
  expect(path).toEqual(guide)
  const ctx = new Canvas(board.width, board.height).getContext('2d')
  ctx.textBaseline = 'top'
  ctx.font = '16px monospace'
  drawHorizontalText(ctx as unknown as CanvasRenderingContext2D, text as TextLayer, null, path as VectorLayer)
  const hasInk = (x: number, y: number, w: number, h: number) => ctx.getImageData(x, y, w, h).data.some((v) => v > 0)
  expect(hasInk(0, 0, 300, 65)).toBe(false)
  expect(hasInk(0, 65, 120, 70)).toBe(false)
  expect(hasInk(130, 70, 40, 40)).toBe(true)
  expect(hasInk(0, 135, 300, 65)).toBe(false)
})
