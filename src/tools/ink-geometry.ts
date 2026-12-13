import { v4 as uuid } from 'uuid'
import {
  cumulativeArcLengths,
  FLATTEN_STEPS,
  flattenPath,
  interpolateWidth,
  type Point,
} from '@/render/variable-stroke'
import { lineLineIntersectionT, splitCubicAt } from '@/tools/knife'
import type { Layer, Path, Segment, Stroke, VectorLayer } from '@/types'

type Curve = Extract<Segment, { type: 'line' | 'cubic' }>
type Centerline = [Extract<Segment, { type: 'move' }>, ...Curve[]]
type Mark = Omit<VectorLayer, 'paths'> & { stroke: Stroke; paths: [Omit<Path, 'segments'> & { segments: Centerline }] }
type Profile = [number, number][]

export function isInkMark(layer: Layer): layer is Mark {
  if (
    layer.type !== 'vector' ||
    !layer.visible ||
    layer.locked ||
    layer.fill ||
    !layer.stroke ||
    layer.paths.length !== 1
  )
    return false
  const path = layer.paths[0]!
  const t = layer.transform
  return (
    !path.closed &&
    path.segments.length > 1 &&
    path.segments.every((s, i) => (i === 0 ? s.type === 'move' : s.type === 'line' || s.type === 'cubic')) &&
    !t.x &&
    !t.y &&
    !t.rotation &&
    !t.skewX &&
    !t.skewY &&
    t.scaleX === 1 &&
    t.scaleY === 1
  )
}

function measure(path: Path) {
  const points = flattenPath(path)
  const lengths = cumulativeArcLengths(points)
  let left = Infinity,
    top = Infinity,
    right = -Infinity,
    bottom = -Infinity
  for (const p of points) {
    left = Math.min(left, p.x)
    top = Math.min(top, p.y)
    right = Math.max(right, p.x)
    bottom = Math.max(bottom, p.y)
  }
  return { points, lengths, total: lengths.at(-1)!, left, top, right, bottom }
}

// Immer shares untouched paths across edits. Cache only their geometry so recoloring is cheap.
const metrics = new WeakMap<Path, ReturnType<typeof measure>>()
function geometry(mark: Mark) {
  const path = mark.paths[0]
  const found = metrics.get(path)
  if (found) return found
  const result = measure(path)
  metrics.set(path, result)
  return result
}

function location(mark: Mark, edge: number, fraction: number) {
  const { lengths, total } = geometry(mark)
  const distance = lengths[edge - 1]! + (lengths[edge]! - lengths[edge - 1]!) * fraction
  let step = edge - 1
  const segments = mark.paths[0].segments
  for (let i = 1; i < segments.length; i++) {
    const count = segments[i]!.type === 'cubic' ? FLATTEN_STEPS : 1
    if (step < count) return { index: i, t: (step + fraction) / count, position: total ? distance / total : 0 }
    step -= count
  }
  throw new Error('Ink edge outside its centerline')
}

type Cut = ReturnType<typeof location>

export function hitTestInk(children: Layer[], p: Point, tolerance: number) {
  for (let i = children.length - 1; i >= 0; i--) {
    const mark = children[i]!
    if (!isInkMark(mark)) continue
    const { points, top, bottom, left, right } = geometry(mark)
    const { width, widthProfile } = mark.stroke
    const pad = tolerance + (width / 2) * (widthProfile?.reduce((max, [, w]) => Math.max(w, max), 1) ?? 1)
    if (p.x < left - pad || p.x > right + pad || p.y < top - pad || p.y > bottom + pad) continue
    let nearest = Infinity
    let edge = 1
    let fraction = 0
    for (let j = 1; j < points.length; j++) {
      const a = points[j - 1]!,
        b = points[j]!
      const dx = b.x - a.x,
        dy = b.y - a.y
      const len2 = dx * dx + dy * dy
      const f = len2 ? Math.min(1, Math.max(0, ((p.x - a.x) * dx + (p.y - a.y) * dy) / len2)) : 0
      const d = (p.x - a.x - f * dx) ** 2 + (p.y - a.y - f * dy) ** 2
      if (d < nearest) {
        nearest = d
        edge = j
        fraction = f
      }
    }
    const cut = location(mark, edge, fraction)
    const radius = (width / 2) * (widthProfile ? interpolateWidth(widthProfile, cut.position) : 1)
    if (nearest <= (radius + tolerance) ** 2) return { mark, index: i, cut }
  }
  return null
}

function pieces(segments: Centerline, { index, t }: Cut): [Centerline, Centerline] {
  const before = segments.slice(0, index) as Centerline
  const after = segments.slice(index + 1) as Curve[]
  const seg = segments[index]!
  const prev = segments[index - 1]!
  if (t >= 1) before.push(seg)
  else if (t <= 0) after.unshift(seg as Curve)
  else if (seg.type === 'cubic') {
    const [l, r] = splitCubicAt(prev, { x: seg.cp1x, y: seg.cp1y }, { x: seg.cp2x, y: seg.cp2y }, seg, t)
    before.push({ type: 'cubic', cp1x: l[1]!.x, cp1y: l[1]!.y, cp2x: l[2]!.x, cp2y: l[2]!.y, ...l[3]! })
    after.unshift({ ...seg, cp1x: r[1]!.x, cp1y: r[1]!.y, cp2x: r[2]!.x, cp2y: r[2]!.y })
  } else {
    before.push({ type: 'line', x: prev.x + t * (seg.x - prev.x), y: prev.y + t * (seg.y - prev.y) })
    after.unshift(seg as Curve)
  }
  const { x, y } = before.at(-1)!
  return [before, [{ type: 'move', x, y }, ...after]]
}

function portion(mark: Mark, segments: Centerline, from: number, to: number, fresh = false): Mark {
  const path = mark.paths[0]
  const stroke = { ...mark.stroke }
  if (stroke.widthProfile) {
    const profile = stroke.widthProfile
    const stops = new Set([from, to])
    for (let i = 0; i < profile.length; i++) {
      const pos = profile[i]![0]
      if (pos > from && pos < to) stops.add(pos)
      // Smoothstep has zero slope at stops. Sample the clipped ramp to retain its original shape.
      if (!i) continue
      const start = profile[i - 1]![0]
      const a = Math.max(from, start),
        b = Math.min(to, pos)
      if (a < b && (a !== start || b !== pos)) {
        for (let j = 1; j < 12; j++) stops.add(a + ((b - a) * j) / 12)
      }
    }
    stroke.widthProfile = Array.from(stops)
      .sort((a, b) => a - b)
      .map((t) => [(t - from) / (to - from), interpolateWidth(profile, t)])
  }
  return { ...mark, id: fresh ? uuid() : mark.id, paths: [{ ...path, id: fresh ? uuid() : path.id, segments }], stroke }
}

export function splitInk(mark: Mark, cut: Cut) {
  if (cut.position <= 0 || cut.position >= 1) return null
  const [left, right] = pieces(mark.paths[0].segments, cut)
  return [portion(mark, left, 0, cut.position), portion(mark, right, cut.position, 1, true)]
}

export function trimInk(mark: Mark, cut: Cut, children: Layer[]) {
  const g = geometry(mark)
  let first: Cut | undefined
  let last: Cut | undefined
  for (const other of children) {
    if (other.id === mark.id || !isInkMark(other)) continue
    const h = geometry(other)
    if (g.left > h.right || g.right < h.left || g.top > h.bottom || g.bottom < h.top) continue
    for (let i = 1; i < g.points.length; i++) {
      const a = g.points[i - 1]!,
        b = g.points[i]!
      for (let j = 1; j < h.points.length; j++) {
        const c = h.points[j - 1]!,
          d = h.points[j]!
        const t = lineLineIntersectionT(a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y)
        if (t === null) continue
        const hit = location(mark, i, t)
        if (hit.position < 1e-6 || hit.position > 1 - 1e-6) continue
        if (!first || first.position > hit.position) first = hit
        if (!last || last.position < hit.position) last = hit
      }
    }
  }
  if (!first || !last) return null
  if (cut.position < first.position) return portion(mark, pieces(mark.paths[0].segments, first)[1], first.position, 1)
  if (cut.position > last.position) return portion(mark, pieces(mark.paths[0].segments, last)[0], 0, last.position)
  return null
}

export function bendInk(mark: Mark, cut: Cut, dx: number, dy: number) {
  const [left, right] = pieces(mark.paths[0].segments, cut)
  const end = left.pop()!
  end.type === 'cubic'
    ? left.push({ ...end, x: end.x + dx, y: end.y + dy, cp2x: end.cp2x + dx, cp2y: end.cp2y + dy })
    : left.push({ ...end, x: end.x + dx, y: end.y + dy })
  const next = right[1]
  if (next?.type === 'cubic') right[1] = { ...next, cp1x: next.cp1x + dx, cp1y: next.cp1y + dy }
  const path = mark.paths[0]
  return { ...mark, paths: [{ ...path, segments: [...left, ...right.slice(1)] }] }
}

export function adjustInkWidth(mark: Mark, position: number, delta: number) {
  const profile: Profile = mark.stroke.widthProfile ?? [
    [0, 1],
    [1, 1],
  ]
  const width = Math.max(0, interpolateWidth(profile, position) + delta)
  const points = new Map(profile)
  for (const t of [Math.max(0, position - 0.1), Math.min(1, position + 0.1)])
    points.set(t, interpolateWidth(profile, t))
  points.set(position, width)
  return { ...mark, stroke: { ...mark.stroke, widthProfile: Array.from(points).sort(([a], [b]) => a - b) } }
}

function orient(mark: Mark, reverse: boolean) {
  const segments = mark.paths[0].segments
  const profile: Profile = mark.stroke.widthProfile ?? [
    [0, 1],
    [1, 1],
  ]
  if (!reverse) return { segments, profile }
  const { x, y } = segments.at(-1)!
  const reversed: Centerline = [{ type: 'move', x, y }]
  for (let i = segments.length - 1; i > 0; i--) {
    const s = segments[i]!,
      prev = segments[i - 1]!
    reversed.push(
      s.type === 'cubic'
        ? { type: 'cubic', x: prev.x, y: prev.y, cp1x: s.cp2x, cp1y: s.cp2y, cp2x: s.cp1x, cp2y: s.cp1y }
        : { type: 'line', x: prev.x, y: prev.y },
    )
  }
  return { segments: reversed, profile: profile.map(([t, w]): [number, number] => [1 - t, w]).reverse() }
}

export function joinInk(first: Mark, second: Mark) {
  // A joined path can vary width along its length, but the rest of its appearance is shared.
  const leftStyle = first.stroke
  const rightStyle = second.stroke
  if (
    first.opacity !== second.opacity ||
    first.blendMode !== second.blendMode ||
    leftStyle.color.toLowerCase() !== rightStyle.color.toLowerCase() ||
    leftStyle.opacity !== rightStyle.opacity ||
    leftStyle.linecap !== rightStyle.linecap ||
    leftStyle.linejoin !== rightStyle.linejoin ||
    leftStyle.position !== rightStyle.position ||
    (leftStyle.linejoin === 'miter' && leftStyle.miterLimit !== rightStyle.miterLimit) ||
    JSON.stringify(leftStyle.dasharray ?? []) !== JSON.stringify(rightStyle.dasharray ?? []) ||
    JSON.stringify(leftStyle.wiggle) !== JSON.stringify(rightStyle.wiggle)
  )
    return null

  const a = first.paths[0].segments,
    b = second.paths[0].segments
  let gap = Infinity,
    flipA = false,
    flipB = false
  for (const start of [false, true]) {
    for (const end of [false, true]) {
      const p = start ? a[0] : a.at(-1)!,
        q = end ? b.at(-1)! : b[0]
      const distance = Math.hypot(p.x - q.x, p.y - q.y)
      if (distance < gap) {
        gap = distance
        flipA = start
        flipB = end
      }
    }
  }
  const left = orient(first, flipA),
    right = orient(second, flipB)
  const segments: Segment[] = [...left.segments]
  if (gap) segments.push({ ...right.segments[0], type: 'line' })
  segments.push(...right.segments.slice(1))
  const la = geometry(first).total,
    lb = geometry(second).total
  if (!la || !lb || !first.stroke.width) return null
  const total = la + gap + lb
  const profile: Profile = left.profile.map(([t, w]) => [(t * la) / total, w])
  const ratio = second.stroke.width / first.stroke.width
  for (const [t, w] of right.profile) {
    const pos = (la + gap + t * lb) / total
    if (!gap && t === 0) {
      if (Math.abs(profile.at(-1)![1] - w * ratio) < 1e-8) continue
      profile.at(-1)![0] = (la - Math.min(la * 1e-6, 1e-5)) / total
    }
    profile.push([pos, w * ratio])
  }
  return { ...first, paths: [{ ...first.paths[0], segments }], stroke: { ...first.stroke, widthProfile: profile } }
}
