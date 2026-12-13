import type { Segment, Path, VectorLayer, Layer, Artboard, GroupLayer, TextLayer, Transform } from '@/types'
import { needsPathRendering, getPathText } from '@/fonts/glyph-paths'

export interface BBox {
  minX: number
  minY: number
  maxX: number
  maxY: number
}

const EMPTY_BBOX: BBox = { minX: Infinity, minY: Infinity, maxX: -Infinity, maxY: -Infinity }

export function mergeBBox(a: BBox, b: BBox): BBox {
  return {
    minX: Math.min(a.minX, b.minX),
    minY: Math.min(a.minY, b.minY),
    maxX: Math.max(a.maxX, b.maxX),
    maxY: Math.max(a.maxY, b.maxY),
  }
}

export function expandBBox(bbox: BBox, amount: number): BBox {
  return {
    minX: bbox.minX - amount,
    minY: bbox.minY - amount,
    maxX: bbox.maxX + amount,
    maxY: bbox.maxY + amount,
  }
}

export function bboxContainsPoint(bbox: BBox, x: number, y: number): boolean {
  return x >= bbox.minX && x <= bbox.maxX && y >= bbox.minY && y <= bbox.maxY
}

/** Compute the bounding box of a cubic bezier segment. */
function cubicBBox(
  x0: number,
  y0: number,
  cp1x: number,
  cp1y: number,
  cp2x: number,
  cp2y: number,
  x3: number,
  y3: number,
): BBox {
  // Find extrema by solving derivative = 0 for each axis
  const bbox: BBox = {
    minX: Math.min(x0, x3),
    minY: Math.min(y0, y3),
    maxX: Math.max(x0, x3),
    maxY: Math.max(y0, y3),
  }

  for (const [p0, p1, p2, p3, axis] of [[x0, cp1x, cp2x, x3, 'x'] as const, [y0, cp1y, cp2y, y3, 'y'] as const]) {
    // Derivative coefficients: at^2 + bt + c = 0
    const a = -3 * p0 + 9 * p1 - 9 * p2 + 3 * p3
    const b = 6 * p0 - 12 * p1 + 6 * p2
    const c = -3 * p0 + 3 * p1

    if (Math.abs(a) < 1e-12) {
      // Linear case
      if (Math.abs(b) > 1e-12) {
        const t = -c / b
        if (t > 0 && t < 1) {
          const val = cubicAt(p0, p1, p2, p3, t)
          if (axis === 'x') {
            bbox.minX = Math.min(bbox.minX, val)
            bbox.maxX = Math.max(bbox.maxX, val)
          } else {
            bbox.minY = Math.min(bbox.minY, val)
            bbox.maxY = Math.max(bbox.maxY, val)
          }
        }
      }
      continue
    }

    const disc = b * b - 4 * a * c
    if (disc < 0) continue

    const sqrtDisc = Math.sqrt(disc)
    for (const t of [(-b + sqrtDisc) / (2 * a), (-b - sqrtDisc) / (2 * a)]) {
      if (t > 0 && t < 1) {
        const val = cubicAt(p0, p1, p2, p3, t)
        if (axis === 'x') {
          bbox.minX = Math.min(bbox.minX, val)
          bbox.maxX = Math.max(bbox.maxX, val)
        } else {
          bbox.minY = Math.min(bbox.minY, val)
          bbox.maxY = Math.max(bbox.maxY, val)
        }
      }
    }
  }

  return bbox
}

function cubicAt(p0: number, p1: number, p2: number, p3: number, t: number): number {
  const mt = 1 - t
  return mt * mt * mt * p0 + 3 * mt * mt * t * p1 + 3 * mt * t * t * p2 + t * t * t * p3
}

/** Compute the bounding box of a quadratic bezier segment. */
function quadraticBBox(x0: number, y0: number, cpx: number, cpy: number, x2: number, y2: number): BBox {
  const bbox: BBox = {
    minX: Math.min(x0, x2),
    minY: Math.min(y0, y2),
    maxX: Math.max(x0, x2),
    maxY: Math.max(y0, y2),
  }

  // t = (p0 - p1) / (p0 - 2*p1 + p2) for each axis
  for (const [p0, p1, p2, axis] of [[x0, cpx, x2, 'x'] as const, [y0, cpy, y2, 'y'] as const]) {
    const denom = p0 - 2 * p1 + p2
    if (Math.abs(denom) < 1e-12) continue
    const t = (p0 - p1) / denom
    if (t > 0 && t < 1) {
      const mt = 1 - t
      const val = mt * mt * p0 + 2 * mt * t * p1 + t * t * p2
      if (axis === 'x') {
        bbox.minX = Math.min(bbox.minX, val)
        bbox.maxX = Math.max(bbox.maxX, val)
      } else {
        bbox.minY = Math.min(bbox.minY, val)
        bbox.maxY = Math.max(bbox.maxY, val)
      }
    }
  }

  return bbox
}

/** Compute the bounding box of a path's segments. */
export function pathBBox(segments: Segment[]): BBox {
  let bbox = { ...EMPTY_BBOX }
  let curX = 0
  let curY = 0

  for (const seg of segments) {
    switch (seg.type) {
      case 'move':
        bbox = mergeBBox(bbox, { minX: seg.x, minY: seg.y, maxX: seg.x, maxY: seg.y })
        curX = seg.x
        curY = seg.y
        break
      case 'line':
        bbox = mergeBBox(bbox, {
          minX: Math.min(curX, seg.x),
          minY: Math.min(curY, seg.y),
          maxX: Math.max(curX, seg.x),
          maxY: Math.max(curY, seg.y),
        })
        curX = seg.x
        curY = seg.y
        break
      case 'cubic':
        bbox = mergeBBox(bbox, cubicBBox(curX, curY, seg.cp1x, seg.cp1y, seg.cp2x, seg.cp2y, seg.x, seg.y))
        curX = seg.x
        curY = seg.y
        break
      case 'quadratic':
        bbox = mergeBBox(bbox, quadraticBBox(curX, curY, seg.cpx, seg.cpy, seg.x, seg.y))
        curX = seg.x
        curY = seg.y
        break
      case 'arc':
        // Conservative: use endpoint + current as bbox (exact arc bbox is complex)
        bbox = mergeBBox(bbox, {
          minX: Math.min(curX, seg.x) - Math.max(seg.rx, seg.ry),
          minY: Math.min(curY, seg.y) - Math.max(seg.rx, seg.ry),
          maxX: Math.max(curX, seg.x) + Math.max(seg.rx, seg.ry),
          maxY: Math.max(curY, seg.y) + Math.max(seg.rx, seg.ry),
        })
        curX = seg.x
        curY = seg.y
        break
      case 'close':
        break
    }
  }

  return bbox
}

/** Compute bounding box of a Path (all segments). */
export function getPathBBox(path: Path): BBox {
  return pathBBox(path.segments)
}

/** Map a local-space bbox through a layer transform — skew, then scale, then
 *  translate — matching the render order in applyTransform. Rotation is
 *  intentionally ignored to keep selection bounds axis-aligned. */
export function transformLocalBBox(local: BBox, t: Transform, originX: number, originY: number): BBox {
  const tanX = Math.tan(((t.skewX ?? 0) * Math.PI) / 180)
  const tanY = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
  let minX = Infinity
  let minY = Infinity
  let maxX = -Infinity
  let maxY = -Infinity
  const corners: Array<[number, number]> = [
    [local.minX, local.minY],
    [local.maxX, local.minY],
    [local.minX, local.maxY],
    [local.maxX, local.maxY],
  ]
  for (const [x, y] of corners) {
    const X = (x + tanX * y) * t.scaleX + t.x + originX
    const Y = (tanY * x + y) * t.scaleY + t.y + originY
    if (X < minX) minX = X
    if (X > maxX) maxX = X
    if (Y < minY) minY = Y
    if (Y > maxY) maxY = Y
  }
  return { minX, minY, maxX, maxY }
}

/** Compute bounding box for any layer type. */
export function getLayerBBox(layer: Layer, artboard: Artboard): BBox {
  switch (layer.type) {
    case 'vector':
      return getVectorLayerBBox(layer, artboard)
    case 'smart-object':
      return transformLocalBBox(
        { minX: 0, minY: 0, maxX: layer.cachedWidth, maxY: layer.cachedHeight },
        layer.transform,
        artboard.x,
        artboard.y,
      )
    case 'raster':
      return transformLocalBBox(
        { minX: 0, minY: 0, maxX: layer.width, maxY: layer.height },
        layer.transform,
        artboard.x,
        artboard.y,
      )
    case 'group':
      return getGroupLayerBBox(layer, artboard)
    case 'text':
      return getTextLayerBBox(layer, artboard)
    case 'adjustment':
      // Adjustment layers affect the entire artboard
      return {
        minX: artboard.x,
        minY: artboard.y,
        maxX: artboard.x + artboard.width,
        maxY: artboard.y + artboard.height,
      }
    default:
      return {
        minX: artboard.x,
        minY: artboard.y,
        maxX: artboard.x + artboard.width,
        maxY: artboard.y + artboard.height,
      }
  }
}

function getGroupLayerBBox(group: GroupLayer, artboard: Artboard): BBox {
  const visibleChildren = group.children.filter((c) => c.visible)
  if (visibleChildren.length === 0) return { ...EMPTY_BBOX }

  let bbox = { ...EMPTY_BBOX }
  for (const child of visibleChildren) {
    const childBBox = getLayerBBox(child, artboard)
    if (childBBox.minX === Infinity) continue
    bbox = mergeBBox(bbox, childBBox)
  }

  if (bbox.minX === Infinity) return { ...EMPTY_BBOX }

  // Apply group's own transform (skew and scale relative to group origin, then translate)
  const t = group.transform
  if (t.skewX || t.skewY) {
    const tanX = Math.tan(((t.skewX ?? 0) * Math.PI) / 180)
    const tanY = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
    const originX = artboard.x + t.x
    const originY = artboard.y + t.y
    let mnX = Infinity
    let mnY = Infinity
    let mxX = -Infinity
    let mxY = -Infinity
    const corners: Array<[number, number]> = [
      [bbox.minX, bbox.minY],
      [bbox.maxX, bbox.minY],
      [bbox.minX, bbox.maxY],
      [bbox.maxX, bbox.maxY],
    ]
    for (const [cx, cy] of corners) {
      const lx = cx - originX
      const ly = cy - originY
      const X = originX + lx + tanX * ly
      const Y = originY + tanY * lx + ly
      if (X < mnX) mnX = X
      if (X > mxX) mxX = X
      if (Y < mnY) mnY = Y
      if (Y > mxY) mxY = Y
    }
    bbox = { minX: mnX, minY: mnY, maxX: mxX, maxY: mxY }
  }
  if (t.scaleX !== 1 || t.scaleY !== 1) {
    const originX = artboard.x + t.x
    const originY = artboard.y + t.y
    const x1 = (bbox.minX - originX) * t.scaleX + originX
    const x2 = (bbox.maxX - originX) * t.scaleX + originX
    const y1 = (bbox.minY - originY) * t.scaleY + originY
    const y2 = (bbox.maxY - originY) * t.scaleY + originY
    bbox = {
      minX: Math.min(x1, x2),
      minY: Math.min(y1, y2),
      maxX: Math.max(x1, x2),
      maxY: Math.max(y1, y2),
    }
  }
  if (t.x !== 0 || t.y !== 0) {
    bbox = {
      minX: bbox.minX + t.x,
      minY: bbox.minY + t.y,
      maxX: bbox.maxX + t.x,
      maxY: bbox.maxY + t.y,
    }
  }

  return bbox
}

function getTextLayerBBox(layer: TextLayer, artboard: Artboard): BBox {
  const t = layer.transform
  let localW: number
  let localH: number

  if (layer.textMode === 'area' && layer.textWidth != null && layer.textWidth > 0) {
    localW = layer.textWidth
    const lineH = layer.fontSize * (layer.lineHeight ?? 1.4)
    const lines = layer.text.split('\n')
    localH = layer.textHeight ?? lines.length * lineH
  } else {
    const lines = layer.text.split('\n')
    const lineH = layer.fontSize * (layer.lineHeight ?? 1.4)
    localW = 0
    // When the path renderer is active (non-wght variable axes or OT
    // features), use its measureWidth — native measureText can't drive
    // those axes and would return stale widths.
    const usePath = needsPathRendering(layer.fontVariationAxes, layer.openTypeFeatures)
    let pathAxes = layer.fontVariationAxes
    if (usePath && pathAxes && !pathAxes.some((a) => a.tag === 'wght')) {
      const fw = layer.fontWeight
      const wVal = fw === 'bold' ? 700 : fw === 'normal' ? 400 : Number(fw) || 400
      pathAxes = [...pathAxes, { tag: 'wght', name: 'Weight', min: 100, max: 1000, default: 400, value: wVal }]
    }
    const pt = usePath ? getPathText(layer.fontFamily, pathAxes, layer.openTypeFeatures, layer.fontSize) : null
    if (pt && pt.ready) {
      for (const line of lines) {
        localW = Math.max(localW, pt.measureWidth(line))
      }
    } else {
      try {
        const canvas = new OffscreenCanvas(1, 1)
        const mctx = canvas.getContext('2d')!
        const style = layer.fontStyle === 'italic' ? 'italic ' : ''
        const wghtAxisEntry = layer.fontVariationAxes?.find((a) => a.tag === 'wght')
        const rawWeight = wghtAxisEntry ? String(Math.round(wghtAxisEntry.value)) : (layer.fontWeight ?? 'normal')
        const weight = rawWeight === 'normal' ? '' : rawWeight === 'bold' ? 'bold ' : `${rawWeight} `
        mctx.font = `${style}${weight}${layer.fontSize}px ${layer.fontFamily}`
        for (const line of lines) {
          localW = Math.max(localW, mctx.measureText(line).width)
        }
      } catch {
        for (const line of lines) {
          localW = Math.max(localW, layer.fontSize * line.length * 0.6)
        }
      }
    }
    localH = lines.length * lineH
  }

  return transformLocalBBox({ minX: 0, minY: 0, maxX: localW, maxY: localH }, t, artboard.x, artboard.y)
}

/** Compute the union bounding box of all layers in an infinite artboard, with padding.
 *  Falls back to 1920x1080 if the artboard has no layers or all bounds are empty. */
export function getInfiniteArtboardBounds(artboard: Artboard): {
  width: number
  height: number
  offsetX: number
  offsetY: number
} {
  const padding = 20
  let union = { ...EMPTY_BBOX }

  for (const layer of artboard.layers) {
    if (!layer.visible) continue
    const lb = getLayerBBox(layer, artboard)
    if (lb.minX === Infinity) continue
    union = mergeBBox(union, lb)
  }

  if (union.minX === Infinity) {
    // Empty — fallback
    return { width: 1920, height: 1080, offsetX: artboard.x, offsetY: artboard.y }
  }

  return {
    width: Math.ceil(union.maxX - union.minX + padding * 2),
    height: Math.ceil(union.maxY - union.minY + padding * 2),
    offsetX: union.minX - padding,
    offsetY: union.minY - padding,
  }
}

function getVectorLayerBBox(layer: VectorLayer, artboard: Artboard): BBox {
  if (layer.paths.length === 0) return { ...EMPTY_BBOX }

  let bbox = { ...EMPTY_BBOX }
  for (const path of layer.paths) {
    bbox = mergeBBox(bbox, getPathBBox(path))
  }

  // Apply layer transform (skew, scale, translate)
  bbox = transformLocalBBox(bbox, layer.transform, artboard.x, artboard.y)

  // Expand for stroke
  if (layer.stroke) {
    bbox = expandBBox(bbox, layer.stroke.width / 2)
  }

  return bbox
}
