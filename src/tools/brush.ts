import { computeScatterDabs, generateTexturePattern, getScatterSettings, setSeed } from '@/tools/scatter-brush'
import { getSymmetryPoints, isSymmetryEnabled } from '@/tools/symmetry'
import { paintSelection } from '@/tools/paint-region'
import { restoreDab, useHistoryBrush } from '@/tools/history-brush'
import { v4 as uuid } from 'uuid'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import {
  deleteRasterData,
  storeRasterData,
  getRasterData,
  getRasterCanvasCtx,
  syncCanvasToImageData,
} from '@/store/raster-data'
import type { RasterLayer, BrushSettings, SelectionState } from '@/types'
import { applyPressure } from '@/tools/pressure'

const hasOffscreenCanvas = typeof OffscreenCanvas !== 'undefined'

const defaultBrush: BrushSettings = {
  size: 10,
  hardness: 0.8,
  opacity: 1,
  flow: 1,
  color: '#000000',
  spacing: 0.25,
}

let currentBrush: BrushSettings = { ...defaultBrush }

// Secondary (right-click) color
let secondaryColor = '#ffffff'
let secondaryOpacity = 1

export function getSecondaryColor(): { color: string; opacity: number } {
  return { color: secondaryColor, opacity: secondaryOpacity }
}

export function setSecondaryColor(color: string, opacity?: number) {
  secondaryColor = color
  if (opacity !== undefined) secondaryOpacity = opacity
}

// Dab cache — OffscreenCanvas for GPU-accelerated stamping
let cachedDabCanvas: OffscreenCanvas | null = null
let cachedDabKey = ''

function getDabCacheKey(size: number, hardness: number, color: string, opacity: number): string {
  return `${size.toFixed(2)}_${hardness.toFixed(2)}_${color}_${opacity.toFixed(3)}`
}

function getCachedDabCanvas(size: number, hardness: number, color: string, opacity: number): OffscreenCanvas {
  const key = getDabCacheKey(size, hardness, color, opacity)
  if (cachedDabCanvas && cachedDabKey === key) return cachedDabCanvas
  cachedDabCanvas = createDabCanvas(size, hardness, color, opacity)
  cachedDabKey = key
  return cachedDabCanvas
}

function createDabCanvas(size: number, hardness: number, color: string, opacity: number): OffscreenCanvas {
  const dim = Math.max(1, Math.ceil(size))
  const canvas = new OffscreenCanvas(dim, dim)
  const ctx = canvas.getContext('2d')!
  if (dim === 2) {
    ctx.putImageData(createBrushDab(size, hardness, color, opacity), 0, 0)
    return canvas
  }
  const center = dim / 2
  const rgb = parseColor(color)

  if (hardness >= 1) {
    ctx.fillStyle = `rgba(${rgb.r},${rgb.g},${rgb.b},${opacity})`
    ctx.beginPath()
    ctx.arc(center, center, size / 2, 0, Math.PI * 2)
    ctx.fill()
  } else {
    // Radial gradient with smooth Gaussian-like falloff.
    // hardness controls where the solid core ends and the falloff begins.
    // Multiple stops approximate a smooth curve rather than a linear ramp.
    const grad = ctx.createRadialGradient(center, center, 0, center, center, size / 2)
    const h = hardness
    const rgba = (a: number) => `rgba(${rgb.r},${rgb.g},${rgb.b},${a * opacity})`

    if (h > 0) {
      grad.addColorStop(0, rgba(1))
      grad.addColorStop(h, rgba(1))
    } else {
      grad.addColorStop(0, rgba(1))
    }
    // Smooth curve from solid to transparent using Gaussian-like falloff
    const fadeStart = Math.max(h, 0.001)
    const steps = 8
    for (let i = 1; i <= steps; i++) {
      const t = i / steps // 0..1 within the fade zone
      const r = fadeStart + (1 - fadeStart) * t
      // (1-t)^3 — drops quickly from center for a genuinely soft airbrush
      const alpha = (1 - t) * (1 - t) * (1 - t)
      grad.addColorStop(Math.min(r, 1), rgba(alpha))
    }
    ctx.fillStyle = grad
    ctx.fillRect(0, 0, dim, dim)
  }

  return canvas
}

export function getBrushSettings(): BrushSettings {
  return { ...currentBrush }
}

export function setBrushSettings(settings: Partial<BrushSettings>) {
  Object.assign(currentBrush, settings)
  cachedDabCanvas = null
}

/**
 * Generate a circular brush dab as ImageData (kept for tests/compat).
 */
export function createBrushDab(
  size: number,
  hardness: number,
  color: string,
  opacity: number,
  angle = 0,
  roundness = 1,
): ImageData {
  const cos = Math.cos(angle)
  const sin = Math.sin(angle)
  const dim = Math.ceil(size)
  const center = dim / 2
  const r = parseColor(color)
  const pixels = new Uint8ClampedArray(dim * dim * 4)

  function coverage(dx: number, dy: number) {
    const u = dx * cos + dy * sin
    const v = (dy * cos - dx * sin) / Math.max(0.01, roundness)
    const dist = Math.sqrt(u * u + v * v) / (size / 2)
    if (dist > 1) return 0
    if (dist <= hardness) return 1
    const fade = 1 - (dist - hardness) / (1 - hardness)
    return fade * fade * fade
  }

  for (let y = 0; y < dim; y++) {
    for (let x = 0; x < dim; x++) {
      let alpha = 0
      if (dim === 2) {
        // A fine tip can fall entirely between the four pixel centres during a taper.
        for (let sy = 0; sy < 8; sy++) {
          for (let sx = 0; sx < 8; sx++) {
            alpha += coverage(x + (sx + 0.5) / 8 - center, y + (sy + 0.5) / 8 - center) / 64
          }
        }
      } else {
        alpha = coverage(x + 0.5 - center, y + 0.5 - center)
      }
      if (!alpha) continue
      alpha *= opacity

      const idx = (y * dim + x) * 4
      pixels[idx] = r.r
      pixels[idx + 1] = r.g
      pixels[idx + 2] = r.b
      pixels[idx + 3] = Math.round(alpha * 255)
    }
  }

  return new ImageData(pixels, dim, dim)
}

function parseColor(hex: string): { r: number; g: number; b: number } {
  const h = hex.replace('#', '')
  return {
    r: parseInt(h.substring(0, 2), 16) || 0,
    g: parseInt(h.substring(2, 4), 16) || 0,
    b: parseInt(h.substring(4, 6), 16) || 0,
  }
}

// Track current stroke state
let lastSample: { x: number; y: number; time: number } | null = null
let alphaLock = false
let selectionMask: Uint8Array | undefined
let activeChunkId: string | null = null
let newLayer: { boardId: string; layer: RasterLayer; selection: SelectionState } | null = null

export function isBrushDrawing() {
  return activeChunkId !== null
}

/** Snapshot of ImageData before the stroke started, for undo */
let preStrokeSnapshot: ImageData | null = null
/** Last point stamped — prevents double-stamping at segment boundaries */
let lastStampX = 0
let lastStampY = 0
/** Distance remainder from last segment for consistent spacing */
let distRemainder = 0
let strokeStarted = false
let filteredPoint: { x: number; y: number } | null = null
let tip: { x: number; y: number; brush: BrushSettings } | null = null

/**
 * Ensure a raster layer exists and return its chunk ID.
 * Call at stroke start.
 */
export function beginStroke(): string | null {
  if (isBrushDrawing()) cancelBrushStroke()
  const store = useEditorStore.getState()
  if (store.readOnlyMode) return null
  const artboard = getActiveArtboard()
  if (!artboard) return null

  let rasterLayer: RasterLayer | undefined
  const selectedId = store.selection.layerIds[0]
  if (selectedId) {
    const layer = artboard.layers.find((l) => l.id === selectedId)
    if (layer?.type === 'raster') rasterLayer = layer
  }

  const source = useHistoryBrush.getState().source
  if (
    source &&
    (source.documentId !== store.document.id ||
      source.chunkId !== rasterLayer?.imageChunkId ||
      source.pixels.width !== rasterLayer.width ||
      source.pixels.height !== rasterLayer.height)
  )
    return null

  if (!rasterLayer) {
    const chunkId = uuid()
    const w = artboard.width
    const h = artboard.height
    storeRasterData(chunkId, new ImageData(w, h))

    rasterLayer = {
      id: uuid(),
      name: 'Paint Layer',
      type: 'raster',
      visible: true,
      locked: false,
      opacity: 1,
      blendMode: 'normal',
      transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
      effects: [],
      imageChunkId: chunkId,
      width: w,
      height: h,
    }
    activeChunkId = chunkId
    newLayer = { boardId: artboard.id, layer: rasterLayer, selection: store.selection }
    store.addLayerSilent(artboard.id, rasterLayer)
    store.selectLayer(rasterLayer.id)
  } else {
    if (rasterLayer.locked || !rasterLayer.visible) return null
    const existing = getRasterData(rasterLayer.imageChunkId)
    if (existing)
      preStrokeSnapshot = new ImageData(new Uint8ClampedArray(existing.data), existing.width, existing.height)
    activeChunkId = rasterLayer.imageChunkId
  }
  // A repeated controlled stroke with the same preset must reproduce its grain.
  setSeed(42)
  alphaLock = rasterLayer.alphaLock === true
  selectionMask = paintSelection(artboard.id, rasterLayer.width, rasterLayer.height)
  strokeStarted = false
  distRemainder = 0
  return activeChunkId
}

/**
 * Paint dabs along points directly onto the OffscreenCanvas (GPU-accelerated).
 * Tracks distance accumulator across calls for consistent spacing without
 * double-stamping at segment boundaries.
 */
export function paintStroke(
  points: Array<{ x: number; y: number }>,
  brush?: Partial<BrushSettings>,
  pressure?: number,
  timestamp = performance.now(),
) {
  // Validate active chunk's layer still exists in the current document
  if (activeChunkId) {
    const artboard = getActiveArtboard()
    const layerExists = artboard?.layers.some(
      (l) => l.type === 'raster' && (l as RasterLayer).imageChunkId === activeChunkId,
    )
    if (!layerExists) cancelBrushStroke()
  }
  if (!activeChunkId) {
    if (!beginStroke()) return
  }

  if (!newLayer && !preStrokeSnapshot) {
    const id = activeChunkId
    resetStroke()
    throw new Error(`Missing raster data for "${id}"`)
  }
  const raw = { ...currentBrush, ...brush }
  const b = applyPressure(raw, pressure)
  const speed = getScatterSettings().speedCurve
  const sample = points.at(-1)
  if (sample && speed && speed !== 'constant') {
    if (lastSample && timestamp > lastSample.time) {
      const distance = Math.hypot(sample.x - lastSample.x, sample.y - lastSample.y)
      const ratio = Math.min(1, distance / ((timestamp - lastSample.time) * 1.2))
      const factor = speed === 'linear' ? ratio : ratio * ratio * (3 - 2 * ratio)
      b.size = Math.max(1, b.size * (1 - 0.7 * factor))
    }
    lastSample = { ...sample, time: timestamp }
  }

  const smoothing = useEditorStore.getState().penStabilization / 100
  if (pressure !== undefined && smoothing > 0) {
    points = points.map(({ x, y }) => {
      tip = { x, y, brush: b }
      if (filteredPoint) {
        x += (filteredPoint.x - x) * smoothing
        y += (filteredPoint.y - y) * smoothing
      }
      filteredPoint = { x, y }
      return filteredPoint
    })
  }
  paintPoints(points, b)
}

function paintPoints(points: Array<{ x: number; y: number }>, b: BrushSettings) {
  const dabSize = Math.max(1, Math.ceil(b.size))
  const halfDab = dabSize / 2
  const spacingPx = Math.max(1, b.size * b.spacing)

  const source = useHistoryBrush.getState().source
  if (source && source.chunkId === activeChunkId) {
    const ctx = hasOffscreenCanvas ? getRasterCanvasCtx(activeChunkId!) : undefined
    const dab = createBrushDab(b.size, b.hardness, b.color, b.opacity * b.flow)
    stampPoints(points, spacingPx, halfDab, (x, y) => {
      const left = Math.round(x - halfDab),
        top = Math.round(y - halfDab)
      const target = getRasterData(activeChunkId!)!
      restoreDab(target, source.pixels, dab, left, top, alphaLock, selectionMask)
      ctx?.putImageData(target, 0, 0, left, top, dab.width, dab.height)
    })
    return
  }
  const ctx = hasOffscreenCanvas ? getRasterCanvasCtx(activeChunkId!) : undefined
  const scatter = getScatterSettings()
  const scattered =
    scatter.textureEnabled ||
    scatter.count > 1 ||
    scatter.scatterX ||
    scatter.scatterY ||
    scatter.angleJitter ||
    scatter.roundnessJitter ||
    scatter.sizeJitter ||
    scatter.countJitter
  if (scattered || isSymmetryEnabled()) {
    const image = getRasterData(activeChunkId!)!
    stampPoints(points, spacingPx, halfDab, (x, y) => {
      for (const mark of computeScatterDabs(x, y, scatter, b.size)) {
        const dab = createBrushDab(
          Math.max(1, b.size * mark.size),
          b.hardness,
          b.color,
          b.opacity * b.flow,
          mark.angle,
          mark.roundness,
        )
        if (scatter.textureEnabled) {
          const texture = generateTexturePattern(scatter.texturePattern, dab.width, dab.height, scatter.textureScale)
          const depth = scatter.textureDepth / 100
          for (let i = 0; i < texture.length; i++) {
            const j = i * 4 + 3
            dab.data[j] = dab.data[j]! * (1 - depth + depth * texture[i]!)
          }
        }
        for (const point of getSymmetryPoints(mark.x, mark.y, image.width / 2, image.height / 2)) {
          const left = Math.round(point.x - dab.width / 2)
          const top = Math.round(point.y - dab.height / 2)
          stampDab(image, dab, dab.width, left, top)
          ctx?.putImageData(image, 0, 0, left, top, dab.width, dab.height)
        }
      }
    })
  } else if (ctx && !selectionMask) {
    const dabCanvas = getCachedDabCanvas(b.size, b.hardness, b.color, b.opacity * b.flow)
    ctx.save()
    if (alphaLock) ctx.globalCompositeOperation = 'source-atop'
    stampPoints(points, spacingPx, halfDab, (x, y) => {
      ctx.drawImage(dabCanvas, x - halfDab, y - halfDab)
    })
    ctx.restore()
  } else {
    const imageData = getRasterData(activeChunkId!)!
    const dab = createBrushDab(b.size, b.hardness, b.color, b.opacity * b.flow)
    stampPoints(points, spacingPx, halfDab, (x, y) => {
      const left = Math.round(x - halfDab)
      const top = Math.round(y - halfDab)
      stampDab(imageData, dab, dabSize, left, top)
      ctx?.putImageData(imageData, 0, 0, left, top, dab.width, dab.height)
    })
  }
}

/**
 * Walk along points with consistent spacing, calling stamp() at each dab position.
 * Tracks state across incremental calls to avoid double-stamping at boundaries.
 */
function stampPoints(
  points: Array<{ x: number; y: number }>,
  spacingPx: number,
  _halfDab: number,
  stamp: (x: number, y: number) => void,
) {
  for (let i = 0; i < points.length; i++) {
    const pt = points[i]!

    if (!strokeStarted) {
      // First dab of the entire stroke
      stamp(pt.x, pt.y)
      lastStampX = pt.x
      lastStampY = pt.y
      distRemainder = 0
      strokeStarted = true
      continue
    }

    // Walk from lastStamp to this point with spacing
    const dx = pt.x - lastStampX
    const dy = pt.y - lastStampY
    const segLen = Math.sqrt(dx * dx + dy * dy)
    if (segLen < 0.5) continue

    const ux = dx / segLen
    const uy = dy / segLen

    // A drop in pressure can shrink spacing below the accumulated distance.
    let d = Math.max(0, spacingPx - distRemainder)
    while (d <= segLen) {
      const sx = lastStampX + ux * d
      const sy = lastStampY + uy * d
      stamp(sx, sy)
      d += spacingPx
    }
    distRemainder = segLen - (d - spacingPx)
    lastStampX = pt.x
    lastStampY = pt.y
  }
}

function stampDab(target: ImageData, dab: ImageData, dabSize: number, ox: number, oy: number) {
  const ix = Math.round(ox)
  const iy = Math.round(oy)
  for (let dy = 0; dy < dabSize; dy++) {
    for (let dx = 0; dx < dabSize; dx++) {
      const tx = ix + dx
      const ty = iy + dy
      if (tx < 0 || ty < 0 || tx >= target.width || ty >= target.height) continue
      const dabIdx = (dy * dabSize + dx) * 4
      const tgtIdx = (ty * target.width + tx) * 4
      const dabAlpha = (dab.data[dabIdx + 3]! / 255) * (selectionMask ? selectionMask[tgtIdx / 4]! / 255 : 1)
      if (dabAlpha === 0) continue
      const tgtAlpha = target.data[tgtIdx + 3]! / 255
      if (alphaLock) {
        if (tgtAlpha > 0) {
          for (let c = 0; c < 3; c++) {
            target.data[tgtIdx + c] = dab.data[dabIdx + c]! * dabAlpha + target.data[tgtIdx + c]! * (1 - dabAlpha)
          }
        }
        continue
      }
      const outAlpha = dabAlpha + tgtAlpha * (1 - dabAlpha)
      if (outAlpha === 0) continue
      target.data[tgtIdx] = Math.round(
        (dab.data[dabIdx]! * dabAlpha + target.data[tgtIdx]! * tgtAlpha * (1 - dabAlpha)) / outAlpha,
      )
      target.data[tgtIdx + 1] = Math.round(
        (dab.data[dabIdx + 1]! * dabAlpha + target.data[tgtIdx + 1]! * tgtAlpha * (1 - dabAlpha)) / outAlpha,
      )
      target.data[tgtIdx + 2] = Math.round(
        (dab.data[dabIdx + 2]! * dabAlpha + target.data[tgtIdx + 2]! * tgtAlpha * (1 - dabAlpha)) / outAlpha,
      )
      target.data[tgtIdx + 3] = Math.round(outAlpha * 255)
    }
  }
}

function resetStroke() {
  lastSample = null
  alphaLock = false
  selectionMask = undefined
  tip = null
  filteredPoint = null
  activeChunkId = null
  newLayer = null
  preStrokeSnapshot = null
  strokeStarted = false
  distRemainder = 0
}

export function cancelBrushStroke() {
  if (!activeChunkId) return
  if (newLayer) {
    const { boardId, layer, selection } = newLayer
    useEditorStore.getState().removeLayerSilent(boardId, layer.id)
    useEditorStore.setState({ selection })
    deleteRasterData(activeChunkId)
  } else if (preStrokeSnapshot) {
    storeRasterData(activeChunkId, preStrokeSnapshot)
    useEditorStore.setState((state) => ({ document: { ...state.document } }))
  }
  resetStroke()
}

export function endStroke() {
  if (!activeChunkId) return
  if (!strokeStarted) return cancelBrushStroke()
  const store = useEditorStore.getState()
  const id = activeChunkId
  if (tip) paintPoints([tip], tip.brush)
  syncCanvasToImageData(id)
  if (newLayer) {
    // The first stroke owns its layer. Redo reattaches the same pixel buffer.
    const { boardId, layer, selection } = newLayer
    store.removeLayerSilent(boardId, layer.id)
    resetStroke()
    store.addLayer(boardId, layer, selection)
  } else {
    const before = preStrokeSnapshot!
    resetStroke()
    store.pushRasterHistory(
      useHistoryBrush.getState().source ? 'History brush' : 'Brush stroke',
      id,
      before,
      getRasterData(id)!,
    )
  }
}

export function beforeBrushStroke(id: string) {
  if (id === activeChunkId && preStrokeSnapshot) return preStrokeSnapshot
}
