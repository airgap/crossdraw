import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { useToastStore } from '@/ui/toast'
import { useEditorStore } from '@/store/editor.store'
import { beginPencilStroke, cancelPencilStroke, endPencilStroke, updatePencilStroke } from '@/tools/pencil'
import { activeInkLayer, changeInkStroke, createInkLayer, eraseInkAt, selectedInkMark, useInkTool } from '@/tools/ink'
import { hitTestInk } from '@/tools/ink-geometry'
import { getPenDefaults, setPenDefaults } from '@/ui/tool-options-state'
import { resetPressureMapping, setPressureMapping } from '@/tools/pressure'
import { buildVariableStrokeOutline, interpolateWidth } from '@/render/variable-stroke'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import { exportArtboardToSVG } from '@/io/svg-export'
import type { VectorLayer } from '@/types'

const state = useEditorStore.getState
const board = () => state().document.artboards[0]!
const group = () => activeInkLayer(board(), state().selection)!
const mark = () => selectedInkMark(group(), state().selection)!
const defaults = getPenDefaults()
const tool = useInkTool.getState()

function draw(...points: [number, number, number?][]) {
  const [x, y, p] = points[0]!
  useInkTool.setState({ mode: 'draw' })
  beginPencilStroke(x, y, board().id, p)
  for (const [x, y, p] of points.slice(1)) updatePencilStroke(x, y, p)
  endPencilStroke()
  return mark()
}

function gesture(mode: typeof tool.mode, x: number, y: number, dx = 0, dy = 0) {
  useInkTool.setState({ mode })
  beginPencilStroke(x, y, board().id, 0.5)
  if (dx || dy) updatePencilStroke(x + dx, y + dy, 0.5)
  endPencilStroke()
}

function reversible(edit: () => void) {
  const { document: before, selection, historyIndex } = state()
  edit()
  const { document: after, selection: next } = state()
  expect(state().historyIndex).toBe(historyIndex + 1)
  state().undo()
  expect(state().document).toEqual(before)
  expect(state().selection).toEqual(selection)
  state().redo()
  expect(state().document).toEqual(after)
  expect(state().selection).toEqual(next)
}

describe('Editable ink', () => {
  beforeEach(() => {
    state().newDocument({ title: 'Ink', width: 300, height: 300 })
    state().setZoom(1)
    setPenDefaults({ strokeWidth: 8, strokeColor: '#274820' })
    setPressureMapping({ sizeMin: 0, sizeMax: 100, enabled: true })
    createInkLayer(board())
  })
  afterEach(() => {
    cancelPencilStroke()
    setPenDefaults(defaults)
    useInkTool.setState(tool)
    resetPressureMapping()
  })
  test('groups pressure by arc length through simplified preview, cancel, Undo, Redo and reopen', () => {
    const old = draw([20, 100, 0.2], [140, 100, 0.5])
    const baseline = state().document
    beginPencilStroke(10, 20, board().id, 0)
    updatePencilStroke(30, 20, 0.3)
    updatePencilStroke(30, 20, 0.5)
    updatePencilStroke(110, 20, 1)
    const preview = board().layers.at(-1) as VectorLayer
    expect(preview.stroke!.widthProfile).toEqual([
      [0, 0],
      [0.2, 0.5],
      [1, 1],
    ])
    cancelPencilStroke()
    expect(state().document).toEqual(baseline)
    reversible(() => draw([10, 20, 0], [30, 20, 0.3], [30, 20, 0.5], [110, 20, 1]))
    expect(board().layers).toHaveLength(1)
    expect(group().children).toHaveLength(2)
    expect(group().children[0]).toEqual(old)
    expect(mark().paths[0].segments).toHaveLength(2)
    expect(mark().stroke).toMatchObject({
      width: 8,
      color: '#274820',
      linecap: 'round',
      widthProfile: preview.stroke!.widthProfile,
    })
    expect(decodeDocument(encodeDocument(state().document)).artboards[0]!.layers[0]).toEqual(group())
    setPressureMapping({ enabled: false })
    expect(draw([10, 180, 0], [130, 180, 0.5]).stroke.widthProfile).toBeUndefined()
  })
  test('leaf vein trimmed at stem, stem bent and restyled, local width and order survive reopen', () => {
    const outline = draw([150, 250, 0.2], [38, 131, 0.8], [150, 24, 0.3])
    const stem = draw([150, 24, 0.4], [150, 275, 1])
    const vein = draw([72, 122, 0.1], [150, 122, 0.6], [192, 122, 0.9])
    reversible(() => gesture('trim', 182, 122))
    expect(mark().id).toBe(vein.id)
    expect(mark().paths[0].segments.at(-1)).toEqual({ type: 'line', x: 150, y: 122 })
    expect(mark().stroke.widthProfile!.at(-1)).toEqual([1, 0.6])
    const trimmed = mark()
    reversible(() => gesture('bend', 150, 200, 22, 0))
    expect(mark().id).toBe(stem.id)
    expect(mark().paths[0].segments[1]).toMatchObject({ x: 172, y: 200 })
    const centerline = mark().paths
    reversible(() =>
      changeInkStroke(board(), group(), { color: '#ff872d', opacity: 0.6, width: 12, linecap: 'square' }),
    )
    expect(mark().stroke.widthProfile).toEqual(stem.stroke.widthProfile)
    expect(mark().stroke).toMatchObject({ linecap: 'square', color: '#ff872d', opacity: 0.6, width: 12 })
    reversible(() => gesture('width', 172, 200, 0, -25))
    expect(mark().stroke.widthProfile!.length).toBeGreaterThan(2)
    expect(mark().paths).toEqual(centerline)
    expect(group().children[0]).toEqual(outline)
    expect(group().children[2]).toEqual(trimmed)
    const reopened = decodeDocument(encodeDocument(state().document))
    expect(reopened.artboards[0]!.layers[0]).toEqual(group())
    expect(exportArtboardToSVG(reopened)).toEqual(exportArtboardToSVG(state().document))
    expect(exportArtboardToSVG(reopened)).toContain('fill="#ff872d"')
  })
  test('join refuses different colors, opacity and outer caps without changing either stroke or history', () => {
    const first = draw([20, 20, 0.2], [100, 20, 0.6])
    draw([240, 20, 0.4], [120, 20, 0.8])
    for (const difference of [{ color: '#ff872d' }, { opacity: 0.6 }, { linecap: 'square' as const }]) {
      gesture('pick', 180, 20)
      changeInkStroke(board(), group(), { ...first.stroke, ...difference })
      gesture('pick', 50, 20)
      const { document, selection, historyIndex } = state()
      const prior = useToastStore.getState().toasts.at(-1)
      gesture('join', 180, 20)
      expect(state().document).toBe(document)
      expect(state().selection).toEqual(selection)
      expect(state().historyIndex).toBe(historyIndex)
      expect(group().children).toHaveLength(2)
      const toast = useToastStore.getState().toasts.at(-1)
      expect(toast).not.toBe(prior)
      expect(toast?.message).toContain('matching color, opacity and caps')
    }
  })

  test('join rescales pressure to preserve physical widths on a wider reversed stroke', () => {
    const first = draw([20, 20, 0.2], [100, 20, 0.6])
    draw([240, 20, 0.7], [120, 20, 0.3])
    changeInkStroke(board(), group(), { width: first.stroke.width * 2 })
    gesture('pick', 50, 20)
    reversible(() => gesture('join', 180, 20))
    expect(group().children).toHaveLength(1)
    const joined = mark().stroke
    expect(joined.width).toBe(first.stroke.width)
    expect(joined.widthProfile).toEqual([
      [0, 0.2],
      [80 / 220, 0.6],
      [100 / 220, 0.6],
      [1, 1.4],
    ])
    expect(decodeDocument(encodeDocument(state().document)).artboards[0]!.layers[0]).toEqual(group())
  })

  test('de Casteljau split, join and erase preserve cubic shape and width, including reversed endpoints', () => {
    const a = draw([20, 20, 0.2], [100, 100, 0.8], [180, 20, 0.2])
    reversible(() => gesture('split', 100, 100))
    expect(group().children).toHaveLength(2)
    const b = group().children[1] as VectorLayer
    expect(b.id).not.toBe(a.id)
    expect(b.paths[0]!.id).not.toBe(a.paths[0].id)
    expect(b.stroke!.widthProfile![0]).toEqual([0, 0.8])
    expect(mark().stroke.widthProfile!.at(-1)).toEqual([1, 0.8])
    reversible(() => gesture('join', 180, 20))
    expect(mark().paths).toEqual(a.paths)
    expect(mark().stroke.widthProfile).toEqual(a.stroke.widthProfile)
    const c = draw([260, 20, 0.7], [200, 20, 0.1])
    gesture('pick', 20, 20)
    expect(mark().id).toBe(a.id)
    reversible(() => gesture('join', 240, 20))
    expect(mark().paths[0].segments.at(-1)).toMatchObject({ x: 260, y: 20 })
    expect(mark().stroke.widthProfile!.at(-1)).toEqual([1, 0.7])
    expect(group().children.map((m) => m.id)).not.toContain(c.id)
    reversible(() => expect(eraseInkAt(100, 100, board().id)).toBe(true))
    expect(group().children).toHaveLength(0)
  })
  test('trim protects internal spans and handles either end, cancellation, locks and ordinary groups', () => {
    draw([80, 20], [80, 180])
    draw([180, 20], [180, 180])
    const h = draw([10, 120, 0], [270, 120, 1])
    const before = state().document
    gesture('trim', 130, 120)
    expect(state().document).toBe(before)
    useInkTool.setState({ mode: 'erase' })
    beginPencilStroke(10, 120, board().id, 1)
    cancelPencilStroke()
    expect(state().document).toBe(before)
    reversible(() => gesture('trim', 24, 120))
    expect(mark().paths[0].segments[0]).toEqual({ type: 'move', x: 80, y: 120 })
    expect(mark().stroke.widthProfile![0]![1]).toBeCloseTo(interpolateWidth(h.stroke.widthProfile!, 70 / 260), 8)
    const id = group().id
    state().updateLayer(board().id, id, { locked: true })
    expect(eraseInkAt(215, 120, board().id)).toBe(false)
    state().updateLayer(board().id, id, { locked: false, inkLayer: undefined })
    expect(eraseInkAt(215, 120, board().id)).toBe(false)
    expect(group()).toBeUndefined()
  })
  test('taper multiplies pressure, hit testing chooses topmost, transformed input stays local', () => {
    useInkTool.setState({ pen: 'taper', opacity: 0.4 })
    const a = draw([10, 10, 0.5], [70, 10, 0.8], [130, 10, 0.5])
    expect(a.stroke.opacity).toBe(0.4)
    expect(a.stroke.widthProfile![0]).toEqual([0, 0])
    expect(a.stroke.widthProfile!.at(-1)).toEqual([1, 0])
    expect(interpolateWidth(a.stroke.widthProfile!, 0.5)).toBe(0.8)
    const b = draw([70, 0, 1], [70, 100, 1])
    expect(hitTestInk(group().children, { x: 70, y: 10 }, 0)!.mark.id).toBe(b.id)
    state().updateLayer(board().id, group().id, { transform: { x: 200, y: 10, rotation: 90, scaleX: 2, scaleY: 1 } })
    const c = draw([120, 30, 0.5], [120, 130, 0.7])
    expect(c.paths[0].segments[0]!.x).toBeCloseTo(20)
    expect(c.paths[0].segments[0]!.y).toBeCloseTo(40)
    expect(eraseInkAt(120, 80, board().id)).toBe(true)
    expect(group().children).toEqual([a, b])
  })
  test('round and square caps extend independently at each endpoint, butt stays flush', () => {
    const {
      paths: [path],
      stroke,
    } = draw([20, 20, 0.5], [120, 20, 1])
    for (const linecap of ['butt', 'round', 'square'] as const) {
      const outline = buildVariableStrokeOutline(path, { ...stroke, linecap })!
      const xs = outline.map((p) => p.x)
      expect(Math.min(...xs)).toBe(linecap === 'butt' ? 20 : 18)
      expect(Math.max(...xs)).toBe(linecap === 'butt' ? 120 : 124)
      expect(outline.some((p) => p.x === 124 && p.y === 16)).toBe(linecap === 'square')
    }
  })

  test('SVG clips identity paths and nested ink groups in parent coordinates and leaves hidden masks off', () => {
    const stroke = draw([20, 60, 0.3], [160, 60, 1])
    const mask: VectorLayer = {
      ...stroke,
      id: 'mask',
      transform: { ...stroke.transform, x: 4, y: 6 },
      stroke: null,
      paths: [
        {
          id: 'cutout',
          closed: true,
          fillRule: 'evenodd',
          segments: [
            { type: 'move', x: 0, y: 0 },
            { type: 'line', x: 60, y: 0 },
            { type: 'line', x: 60, y: 80 },
            { type: 'close' },
          ],
        },
      ],
    }
    const svg = exportArtboardToSVG({
      ...state().document,
      artboards: [
        {
          ...board(),
          layers: [
            {
              ...group(),
              id: 'outer',
              mask,
              children: [
                { ...stroke, id: 'plain', mask },
                { ...stroke, id: 'unmasked', mask: { ...mask, visible: false } },
              ],
            },
          ],
        },
      ],
    })
    expect(svg).toContain('<g clip-path="url(#clip-outer)">')
    expect(svg).toContain('<g clip-path="url(#clip-plain)">')
    expect(svg).toContain('transform="translate(4 6)" clip-rule="evenodd"')
    expect(svg).not.toContain('clip-unmasked')
    expect(svg).not.toContain('<image')
  })
})
