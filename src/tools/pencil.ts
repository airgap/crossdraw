import { v4 as uuid } from 'uuid'
import type { Segment, SelectionState, Stroke, VectorLayer } from '@/types'
import { useEditorStore } from '@/store/editor.store'
import { commitInkGesture, commitInkMark, inkPen, startInk, type InkGesture } from '@/tools/ink'
import { getPressureMapping } from '@/tools/pressure'
import { getPenDefaults } from '@/ui/tool-options-state'

/** Raw pressure change that forces a new width sample; smaller changes only move the pending tail. */
const PRESSURE_STEP = 0.02
const MAX_PROFILE_ENTRIES = 64

interface PressureSample {
  /** Distance traveled along the raw stroke when the sample was taken. */
  d: number
  p: number
}

interface PencilState {
  ink: InkGesture | undefined
  active: boolean
  artboardId: string
  preview: { layerId: string; selectionBefore: SelectionState } | null
  points: Array<{ x: number; y: number }>
  tip: { x: number; y: number; pressure: number } | null
  /** Size range in % of base width, or null when this stroke ignores pressure. */
  sizeRange: { min: number; max: number } | null
  traveled: number
  samples: PressureSample[]
  pending: PressureSample | null
}

const state: PencilState = {
  ink: undefined,
  active: false,
  artboardId: '',
  preview: null,
  points: [],
  tip: null,
  sizeRange: null,
  traveled: 0,
  samples: [],
  pending: null,
}

function discardPreview(preview: NonNullable<PencilState['preview']>) {
  useEditorStore.getState().removeLayerSilent(state.artboardId, preview.layerId)
  useEditorStore.setState({ selection: preview.selectionBefore })
}

function resetState() {
  state.ink = undefined
  state.active = false
  state.preview = null
  state.points = []
  state.tip = null
  state.sizeRange = null
  state.traveled = 0
  state.samples = []
  state.pending = null
}

function recordPressure(pressure: number | undefined) {
  if (!state.sizeRange || pressure === undefined || !Number.isFinite(pressure)) return
  const sample = { d: state.traveled, p: Math.max(0, Math.min(1, pressure)) }
  const last = state.samples[state.samples.length - 1]
  if (!last) {
    state.samples.push(sample)
    return
  }
  // Repeated coordinates add no distance; the newest pressure at that spot wins.
  if (sample.d === last.d) {
    last.p = sample.p
    state.pending = null
    return
  }
  if (Math.abs(sample.p - last.p) < PRESSURE_STEP) {
    state.pending = sample
    return
  }
  // Keep the end of the plateau so the ramp starts where pressure actually changed.
  if (state.pending && state.pending.d < sample.d) state.samples.push(state.pending)
  state.pending = null
  state.samples.push(sample)
  if (state.samples.length > MAX_PROFILE_ENTRIES * 4) state.samples = decimate(state.samples, MAX_PROFILE_ENTRIES * 2)
}

/** Evenly thin items by index, always keeping the first and last. */
function decimate<T>(items: T[], max: number): T[] {
  if (items.length <= max) return items
  const out: T[] = []
  const step = (items.length - 1) / (max - 1)
  for (let i = 0; i < max; i++) out.push(items[Math.round(i * step)]!)
  return out
}

function buildWidthProfile(): [number, number][] | undefined {
  const range = state.sizeRange
  if (!range || state.samples.length === 0) return undefined
  const samples = state.pending ? [...state.samples, state.pending] : state.samples
  const toWidth = (p: number) => Math.round((range.min + (range.max - range.min) * p) * 10) / 1000
  const total = state.traveled
  let profile: [number, number][]
  if (total === 0) {
    const w = toWidth(samples[samples.length - 1]!.p)
    profile = [
      [0, w],
      [1, w],
    ]
  } else {
    profile = []
    for (const sample of decimate(samples, MAX_PROFILE_ENTRIES)) {
      const t = Math.round((sample.d / total) * 10000) / 10000
      const last = profile.at(-1)
      if (last && last[0] === t) last[1] = toWidth(sample.p)
      else profile.push([t, toWidth(sample.p)])
    }
    if (profile[0]![0] > 0) profile.unshift([0, profile[0]![1]])
    if (profile[profile.length - 1]![0] < 1) profile.push([1, profile[profile.length - 1]![1]])
  }
  return profile.every(([, w]) => w === 1) ? undefined : profile
}

function pencilStroke(widthProfile: [number, number][] | undefined): Stroke {
  const defaults = getPenDefaults()
  const stroke: Stroke = {
    width: defaults.strokeWidth,
    color: defaults.strokeColor,
    opacity: 1,
    position: 'center',
    linecap: 'round',
    linejoin: 'round',
    miterLimit: 10,
  }
  if (widthProfile) stroke.widthProfile = widthProfile
  else if (state.traveled === 0)
    stroke.widthProfile = [
      [0, 1],
      [1, 1],
    ]
  if (state.ink && state.traveled) inkPen(stroke, state.ink)
  else if (state.ink) stroke.opacity = state.ink.opacity
  return stroke
}

/** Simplify a polyline using Ramer-Douglas-Peucker algorithm */
function simplify(points: Array<{ x: number; y: number }>, epsilon: number): Array<{ x: number; y: number }> {
  if (points.length <= 2) return points

  let maxDist = 0
  let maxIdx = 0
  const first = points[0]!
  const last = points[points.length - 1]!

  for (let i = 1; i < points.length - 1; i++) {
    const d = pointToLineDistance(points[i]!, first, last)
    if (d > maxDist) {
      maxDist = d
      maxIdx = i
    }
  }

  if (maxDist > epsilon) {
    const left = simplify(points.slice(0, maxIdx + 1), epsilon)
    const right = simplify(points.slice(maxIdx), epsilon)
    return left.slice(0, -1).concat(right)
  }
  return [first, last]
}

function pointToLineDistance(
  p: { x: number; y: number },
  a: { x: number; y: number },
  b: { x: number; y: number },
): number {
  const dx = b.x - a.x
  const dy = b.y - a.y
  const lenSq = dx * dx + dy * dy
  if (lenSq === 0) return Math.sqrt((p.x - a.x) ** 2 + (p.y - a.y) ** 2)
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / lenSq))
  const projX = a.x + t * dx
  const projY = a.y + t * dy
  return Math.sqrt((p.x - projX) ** 2 + (p.y - projY) ** 2)
}

/** `pressure` is raw pen pressure (0-1); pass undefined for mouse and touch input. */
export function beginPencilStroke(docX: number, docY: number, artboardId: string, pressure?: number) {
  if (state.active) cancelPencilStroke()
  if (useEditorStore.getState().readOnlyMode) return
  resetState()
  const ink = startInk(artboardId, docX, docY)
  if (ink === false) return
  state.ink = ink
  state.active = true
  state.artboardId = artboardId
  if (ink && ink.mode !== 'draw') return
  state.points = [{ x: docX, y: docY }]
  if (pressure !== undefined) {
    const mapping = getPressureMapping()
    if (mapping.enabled) state.sizeRange = { min: mapping.sizeMin, max: mapping.sizeMax }
  }
  if (pressure !== undefined) appendPoint(docX, docY, pressure)
}

export function updatePencilStroke(docX: number, docY: number, pressure?: number) {
  if (!state.active) return

  if (state.ink && state.ink.mode !== 'draw') {
    state.ink.to = state.ink.local(docX, docY)
    return
  }
  const smoothing = useEditorStore.getState().penStabilization / 100
  if (pressure !== undefined && smoothing > 0) {
    state.tip = { x: docX, y: docY, pressure }
    const prev = state.points[state.points.length - 1]!
    docX += (prev.x - docX) * smoothing
    docY += (prev.y - docY) * smoothing
  }
  appendPoint(docX, docY, pressure)
}

function appendPoint(docX: number, docY: number, pressure?: number) {
  const prev = state.points[state.points.length - 1]!
  state.traveled += Math.hypot(docX - prev.x, docY - prev.y)
  if (docX !== prev.x || docY !== prev.y) state.points.push({ x: docX, y: docY })
  recordPressure(pressure)

  const store = useEditorStore.getState()
  const artboard = store.document.artboards.find((a) => a.id === state.artboardId)
  if (!artboard) return

  // Build segments from raw points (live preview)
  const segments: Segment[] = state.points.map((p, i) => {
    const local = state.ink?.local(p.x, p.y)
    const lx = local?.x ?? p.x - artboard.x
    const ly = local?.y ?? p.y - artboard.y
    return i === 0 ? { type: 'move' as const, x: lx, y: ly } : { type: 'line' as const, x: lx, y: ly }
  })

  // Round caps on a zero-length segment make a stationary pen tap visible.
  if (segments.length === 1) {
    const p = segments[0]!
    if (p.type === 'move') segments.push({ type: 'line', x: p.x, y: p.y })
  }

  if (!state.preview) {
    const layer: VectorLayer = {
      id: uuid(),
      name: `Pencil ${artboard.layers.length + 1}`,
      type: 'vector',
      visible: true,
      locked: false,
      opacity: 1,
      blendMode: 'normal',
      transform: state.ink?.group.transform ?? { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
      effects: [],
      paths: [{ id: uuid(), segments, closed: false }],
      fill: null,
      stroke: pencilStroke(buildWidthProfile()),
    }
    // Preview is inserted silently; the single undo entry is recorded on endPencilStroke
    // so redo replays the completed curve rather than this first partial path.
    state.preview = { layerId: layer.id, selectionBefore: store.selection }
    store.addLayerSilent(state.artboardId, layer)
    if (!state.ink) store.selectLayer(layer.id)
  } else {
    const updates: Partial<VectorLayer> = { paths: [{ id: uuid(), segments, closed: false }] }
    updates.stroke = pencilStroke(buildWidthProfile())
    store.updateLayerSilent(state.artboardId, state.preview.layerId, updates as Partial<VectorLayer>)
  }
}

export function endPencilStroke() {
  if (!state.active) return
  const ink = state.ink
  if (ink && ink.mode !== 'draw') {
    resetState()
    commitInkGesture(ink)
    return
  }
  // Filtering lags behind the tip. The final point must land at the last real sample.
  if (state.tip) appendPoint(state.tip.x, state.tip.y, state.tip.pressure)
  const { preview, artboardId, points } = state
  if (!preview) {
    resetState()
    return
  }

  const artboard = useEditorStore.getState().document.artboards.find((a) => a.id === artboardId)
  const previewLayer = artboard?.layers.find((l) => l.id === preview.layerId)
  if (!artboard || previewLayer?.type !== 'vector') return resetState()
  let paths = previewLayer.paths
  if (points.length > 2) {
    const simplified = simplify(points, 2)
    const segments = ink
      ? fitCurves(
          simplified.map((p) => ink.local(p.x, p.y)),
          { x: 0, y: 0 },
        )
      : fitCurves(simplified, artboard)
    paths = [{ id: uuid(), segments, closed: false }]
  }
  const stroke = state.sizeRange ? pencilStroke(buildWidthProfile()) : previewLayer.stroke
  // Rewind to the pre-stroke document so the history entry's patches contain the final curve
  discardPreview(preview)
  // Recovery subscribers skip snapshots while drawing, so the stroke must be inactive
  // before addLayer notifies them or the committed path would never be checkpointed.
  resetState()
  const layer = { ...previewLayer, paths, stroke }
  if (ink) commitInkMark(ink, layer)
  else useEditorStore.getState().addLayer(artboardId, layer, preview.selectionBefore)
}

/** Abort the in-progress stroke without creating history, restoring the prior selection. */
export function cancelPencilStroke() {
  if (!state.active) return
  if (state.preview) discardPreview(state.preview)
  resetState()
}

/** Convert simplified points to smooth cubic bezier curves */
function fitCurves(points: Array<{ x: number; y: number }>, artboard: { x: number; y: number }): Segment[] {
  if (points.length < 2) return []

  const segments: Segment[] = [{ type: 'move', x: points[0]!.x - artboard.x, y: points[0]!.y - artboard.y }]

  if (points.length === 2) {
    segments.push({ type: 'line', x: points[1]!.x - artboard.x, y: points[1]!.y - artboard.y })
    return segments
  }

  // Catmull-Rom to cubic bezier conversion
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)]!
    const p1 = points[i]!
    const p2 = points[i + 1]!
    const p3 = points[Math.min(points.length - 1, i + 2)]!

    const cp1x = p1.x + (p2.x - p0.x) / 6 - artboard.x
    const cp1y = p1.y + (p2.y - p0.y) / 6 - artboard.y
    const cp2x = p2.x - (p3.x - p1.x) / 6 - artboard.x
    const cp2y = p2.y - (p3.y - p1.y) / 6 - artboard.y

    segments.push({
      type: 'cubic',
      x: p2.x - artboard.x,
      y: p2.y - artboard.y,
      cp1x,
      cp1y,
      cp2x,
      cp2y,
    })
  }

  return segments
}

export function isPencilDrawing(): boolean {
  return state.active
}
