import { translateLabel } from '@/i18n'
import { create } from 'zustand'
import { v4 as uuid } from 'uuid'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { getRasterData, storeRasterData } from '@/store/raster-data'
import { getFillDefaults } from '@/ui/tool-options-state'
import { addToast } from '@/ui/toast'
import { rasterizePolygon } from '@/tools/polygonal-lasso'
import { floodRegion, paintRegion, paintSelection, selectPaintArea, usePaintSelection } from './paint-region'
import type { Artboard, RasterLayer, VectorLayer } from '@/types'

type Point = { x: number; y: number }
type FillMode = 'object' | 'bucket' | 'lasso' | 'select'
export const usePaintFill = create<{
  mode: FillMode
  tolerance: number
  gap: number
  expand: number
  reference: string
  separate: boolean
  preview: { boardId: string; points: Point[]; canvas?: OffscreenCanvas } | null
}>(() => ({ mode: 'object', tolerance: 24, gap: 1, expand: 1, reference: '', separate: true, preview: null }))

let gesture: {
  board: Artboard
  target?: RasterLayer
  points: Point[]
  reference?: ImageData
  settings: ReturnType<typeof usePaintFill.getState>
  color: string
  region?: Uint8Array
  released: boolean
  historyIndex: number
  beforeId?: string
} | null = null

export function cancelPaintFill() {
  gesture = null
  usePaintFill.setState({ preview: null })
}

export function isFilling() {
  return !!gesture
}

export function beginPaintFill(x: number, y: number) {
  cancelPaintFill()
  const board = getActiveArtboard()
  const store = useEditorStore.getState()
  const settings = usePaintFill.getState()
  if (!board || board.isInfinite || store.readOnlyMode || settings.mode === 'object') return
  const point = { x: Math.floor(x - board.x), y: Math.floor(y - board.y) }
  if (point.x < 0 || point.y < 0 || point.x >= board.width || point.y >= board.height) return
  const selected = board.layers.find((l) => l.id === store.selection.layerIds[0])
  const target = settings.separate || settings.mode === 'select' ? undefined : selected
  if (!settings.separate && settings.mode !== 'select') {
    if (target?.type !== 'raster' || target.locked || !target.visible) {
      addToast(translateLabel('Select a visible, unlocked paint layer or choose a new layer.'), 'warning')
      return
    }
    const t = target.transform
    if (
      target.width !== board.width ||
      target.height !== board.height ||
      t.x ||
      t.y ||
      t.rotation ||
      t.scaleX !== 1 ||
      t.scaleY !== 1 ||
      t.skewX ||
      t.skewY
    ) {
      addToast(translateLabel('Use a new layer to fill over transformed artwork.'), 'warning')
      return
    }
  }
  const ref = board.layers.find((l) => l.id === settings.reference)
  if (settings.mode === 'bucket' && settings.reference && (!ref || !ref.visible)) {
    addToast(translateLabel('Choose a visible reference layer.'), 'warning')
    return
  }
  // Keep a clipped stack together when inserting flats beneath its reference.
  let insertion = ref ? board.layers.indexOf(ref) : board.layers.map((l) => l.visible).lastIndexOf(true)
  while (insertion > 0 && board.layers[insertion]!.clipToBelow) insertion--
  gesture = {
    board,
    settings,
    target: target?.type === 'raster' ? target : undefined,
    points: [point],
    released: false,
    color: getFillDefaults().fillColor,
    historyIndex: store.historyIndex,
    beforeId: board.layers[insertion]?.id,
  }
  if (settings.mode === 'bucket') {
    const active = gesture
    void import('@/io/raster-export')
      .then(({ renderArtboardCanvas }) =>
        renderArtboardCanvas({
          ...board,
          layers: ref ? [{ ...ref, clipToBelow: false }] : board.layers,
          backgroundColor: '#00000000',
        }),
      )
      .then((canvas) => {
        if (gesture !== active) return
        active.reference = canvas.getContext('2d')!.getImageData(0, 0, board.width, board.height)
        updatePreview()
        if (active.released) endPaintFill()
      })
      .catch((error: Error) => {
        if (gesture === active) cancelPaintFill()
        addToast(`${translateLabel('Could not fill artwork —')} ${error.message}`, 'error')
      })
  }
}

export function updatePaintFill(x: number, y: number) {
  if (!gesture || gesture.released) return
  const { board, settings, points } = gesture
  const point = { x: Math.floor(x - board.x), y: Math.floor(y - board.y) }
  const last = points.at(-1)!
  if (last.x === point.x && last.y === point.y) return
  if (settings.mode === 'bucket') points[0] = point
  else points.push(point)
  updatePreview()
}

function updatePreview() {
  if (!gesture) return
  const { board, settings, reference, points, color, target } = gesture
  const { width, height } = board
  if (settings.mode === 'bucket') {
    if (!reference) return
    const { x, y } = points[0]!
    gesture.region = floodRegion(reference, x, y, settings.tolerance, settings.gap, settings.expand)
    const base = target?.alphaLock ? getRasterData(target.imageChunkId) : new ImageData(width, height)
    if (!base) throw new Error('Missing target pixels')
    const overlay = paintRegion(
      base,
      gesture.region,
      color,
      !!target?.alphaLock,
      paintSelection(board.id, width, height),
    )
    const canvas = new OffscreenCanvas(width, height)
    canvas.getContext('2d')!.putImageData(overlay, 0, 0)
    usePaintFill.setState({ preview: { boardId: board.id, points: [], canvas } })
  } else {
    usePaintFill.setState({ preview: { boardId: board.id, points } })
  }
}

export function endPaintFill() {
  if (!gesture) return
  const { board, settings, target, points, color, historyIndex, beforeId } = gesture
  const store = useEditorStore.getState()
  if (
    getActiveArtboard() !== board ||
    store.readOnlyMode ||
    historyIndex !== store.historyIndex ||
    store.activeTool !== 'fill'
  ) {
    cancelPaintFill()
    return
  }
  if (settings.mode === 'bucket' && !gesture.reference) {
    gesture.released = true
    return
  }
  const { width, height } = board
  const region = gesture.region
  cancelPaintFill()
  if (settings.mode === 'select') {
    selectPaintArea(board.id, width, height, points.length >= 3 ? points : [])
    return
  }
  const coverage = region ?? rasterizePolygon(points, width, height).data
  if (!coverage.some(Boolean)) return
  const before = target ? getRasterData(target.imageChunkId) : new ImageData(width, height)
  if (!before) throw new Error('Missing target pixels')
  const after = paintRegion(before, coverage, color, !!target?.alphaLock, paintSelection(board.id, width, height))
  if (!after.data.some((v, i) => v !== before.data[i])) return
  if (target) {
    storeRasterData(target.imageChunkId, after)
    store.pushRasterHistory('Fill flats', target.imageChunkId, before, after)
  } else {
    const id = uuid()
    storeRasterData(id, after)
    const layer: RasterLayer = {
      type: 'raster',
      id: uuid(),
      name: 'Flats',
      width,
      height,
      imageChunkId: id,
      visible: true,
      locked: false,
      opacity: 1,
      blendMode: 'normal',
      effects: [],
      transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    }
    store.addLayer(board.id, layer, store.selection, beforeId)
    usePaintFill.setState({ separate: false })
  }
}

export function drawPaintOverlay(ctx: CanvasRenderingContext2D, board: Artboard, zoom: number) {
  const { preview, mode } = usePaintFill.getState()
  const area = usePaintSelection.getState()
  if (preview?.boardId !== board.id && area.boardId !== board.id) return
  ctx.save()
  ctx.translate(board.x, board.y)
  ctx.beginPath()
  ctx.rect(0, 0, board.width, board.height)
  ctx.clip()
  if (preview?.boardId === board.id && preview.canvas) {
    ctx.globalAlpha = 0.7
    ctx.drawImage(preview.canvas, 0, 0)
    ctx.globalAlpha = 1
  }
  for (const points of [
    preview?.boardId === board.id ? preview.points : [],
    area.boardId === board.id ? area.points : [],
  ]) {
    if (points.length < 2) continue
    ctx.beginPath()
    ctx.moveTo(points[0]!.x, points[0]!.y)
    for (let i = 1; i < points.length; i++) ctx.lineTo(points[i]!.x, points[i]!.y)
    ctx.closePath()
    if (mode === 'lasso' && points === preview?.points) {
      ctx.fillStyle = getFillDefaults().fillColor
      ctx.globalAlpha = 0.65
      ctx.fill('evenodd')
      ctx.globalAlpha = 1
    }
    ctx.lineWidth = 1 / zoom
    ctx.setLineDash([])
    ctx.strokeStyle = '#fff'
    ctx.stroke()
    ctx.setLineDash([4 / zoom, 4 / zoom])
    ctx.strokeStyle = '#111'
    ctx.stroke()
  }
  ctx.restore()
}

export function maskPaintArea(board: Artboard, layer: RasterLayer) {
  const { points, boardId } = usePaintSelection.getState()
  if (board.id !== boardId || !points.length || layer.locked) return
  const mask: VectorLayer = {
    type: 'vector',
    id: uuid(),
    name: 'Selection mask',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    effects: [],
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    fill: { type: 'solid', color: '#ffffff', opacity: 1 },
    stroke: null,
    paths: [
      {
        id: uuid(),
        closed: true,
        fillRule: 'evenodd',
        segments: [
          ...points.map(({ x, y }, i) => ({ type: i ? ('line' as const) : ('move' as const), x, y })),
          { type: 'close' },
        ],
      },
    ],
  }
  useEditorStore.getState().updateLayer(board.id, layer.id, { mask })
}
