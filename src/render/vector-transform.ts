import type { VectorLayer } from '@/types'

/** Custom pivots must use the same local bounds that the viewport uses. */
export function vectorPivot(layer: VectorLayer) {
  const ax = layer.transform.anchorX ?? 0.5
  const ay = layer.transform.anchorY ?? 0.5
  if (Math.abs(ax - 0.5) <= 0.001 && Math.abs(ay - 0.5) <= 0.001) return null
  let w = 100
  let h = 100
  for (const path of layer.paths) {
    for (const seg of path.segments) {
      if ('x' in seg) {
        w = Math.max(w, seg.x)
        h = Math.max(h, seg.y)
      }
    }
  }
  return { x: ax * w, y: ay * h }
}
