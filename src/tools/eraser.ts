import { usePaintSelection } from '@/tools/paint-region'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import { getRasterData, storeRasterData, getRasterCanvasCtx, syncCanvasToImageData } from '@/store/raster-data'
import { applyPressure } from '@/tools/pressure'
import type { BrushSettings } from '@/types'

let activeChunkId: string | null = null
let preStrokeSnapshot: ImageData | null = null
let lastStampX = 0
let lastStampY = 0
let distRemainder = 0
let strokeStarted = false

const defaultEraser: BrushSettings = {
  size: 20,
  hardness: 1,
  opacity: 1,
  flow: 1,
  color: '#000000',
  spacing: 0.25,
}

let currentEraser: BrushSettings = { ...defaultEraser }

export function getEraserSettings(): BrushSettings {
  return { ...currentEraser }
}

export function setEraserSettings(settings: Partial<BrushSettings>) {
  Object.assign(currentEraser, settings)
}

export function isEraserDrawing() {
  return activeChunkId !== null
}

export function beginEraserStroke(): string | null {
  if (isEraserDrawing()) cancelEraserStroke()
  const store = useEditorStore.getState()
  const artboard = getActiveArtboard()
  if (!artboard || store.readOnlyMode || store.selection.layerIds.length > 1) return null

  // A vector selection must never redirect an erase to an unrelated raster.
  const selectedId = store.selection.layerIds[0]
  const layer = artboard.layers.find((l) => (selectedId ? l.id === selectedId : l.type === 'raster'))
  if (layer?.type !== 'raster' || layer.locked || layer.alphaLock || !layer.visible) return null
  const { x, y, scaleX, scaleY, rotation } = layer.transform
  if (x || y || rotation || scaleX !== 1 || scaleY !== 1) return null

  const existing = getRasterData(layer.imageChunkId)
  if (!existing) throw new Error(`Missing raster data for "${layer.imageChunkId}"`)
  activeChunkId = layer.imageChunkId
  preStrokeSnapshot = new ImageData(new Uint8ClampedArray(existing.data), existing.width, existing.height)
  strokeStarted = false
  distRemainder = 0
  return activeChunkId
}

export function paintEraser(points: Array<{ x: number; y: number }>, size?: number, pressure?: number) {
  if (!activeChunkId) {
    if (!beginEraserStroke()) return
  }

  const {
    size: eraserSize,
    opacity,
    flow,
    hardness,
  } = applyPressure(size === undefined ? currentEraser : { ...currentEraser, size }, pressure)
  const spacingPx = Math.max(1, eraserSize * currentEraser.spacing)
  const halfDab = eraserSize / 2

  const ctx = getRasterCanvasCtx(activeChunkId!)
  if (!ctx) return

  // Save compositing state, switch to erase mode
  ctx.save()
  const area = usePaintSelection.getState()
  if (area.boardId === getActiveArtboard()?.id && area.points.length) {
    ctx.beginPath()
    ctx.moveTo(area.points[0]!.x, area.points[0]!.y)
    for (const p of area.points.slice(1)) ctx.lineTo(p.x, p.y)
    ctx.closePath()
    ctx.clip('evenodd')
  }
  ctx.globalCompositeOperation = 'destination-out'
  ctx.globalAlpha = opacity * flow

  for (let i = 0; i < points.length; i++) {
    const pt = points[i]!

    if (!strokeStarted) {
      stampEraser(ctx, pt.x, pt.y, halfDab, hardness)
      lastStampX = pt.x
      lastStampY = pt.y
      distRemainder = 0
      strokeStarted = true
      continue
    }

    const dx = pt.x - lastStampX
    const dy = pt.y - lastStampY
    const segLen = Math.sqrt(dx * dx + dy * dy)
    if (segLen < 0.5) continue

    const ux = dx / segLen
    const uy = dy / segLen

    let d = Math.max(0, spacingPx - distRemainder)
    while (d <= segLen) {
      const sx = lastStampX + ux * d
      const sy = lastStampY + uy * d
      stampEraser(ctx, sx, sy, halfDab, hardness)
      d += spacingPx
    }
    distRemainder = segLen - (d - spacingPx)
    lastStampX = pt.x
    lastStampY = pt.y
  }

  ctx.restore()
}

function stampEraser(ctx: OffscreenCanvasRenderingContext2D, x: number, y: number, radius: number, hardness: number) {
  if (hardness < 1) {
    const mask = ctx.createRadialGradient(x, y, radius * hardness, x, y, radius)
    mask.addColorStop(0, '#000')
    mask.addColorStop(1, 'transparent')
    ctx.fillStyle = mask
  } else {
    ctx.fillStyle = '#000'
  }
  ctx.beginPath()
  ctx.arc(x, y, radius, 0, Math.PI * 2)
  ctx.fill()
}

function resetEraser() {
  activeChunkId = null
  preStrokeSnapshot = null
  strokeStarted = false
  distRemainder = 0
}

export function cancelEraserStroke() {
  if (!activeChunkId) return
  const id = activeChunkId
  const snapshot = preStrokeSnapshot!
  resetEraser()
  storeRasterData(id, snapshot)
  useEditorStore.setState((state) => ({ document: { ...state.document } }))
}

export function endEraserStroke() {
  if (!activeChunkId) return
  if (!strokeStarted) return resetEraser()
  const id = activeChunkId
  const snapshot = preStrokeSnapshot!
  syncCanvasToImageData(id)
  const after = getRasterData(id)
  if (!after) throw new Error(`Missing erased raster "${id}"`)
  resetEraser()
  useEditorStore.getState().pushRasterHistory('Eraser stroke', id, snapshot, after)
}

export function beforeEraserStroke(id: string) {
  if (id === activeChunkId && preStrokeSnapshot) return preStrokeSnapshot
}
