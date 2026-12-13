import { computeLayerTransition } from '@/animation/smart-animate'
import type { Artboard, Layer, Transition } from '@/types'
import { getLayerBBox } from '@/math/bbox'

export function interpolateLayers(from: Layer[], to: Layer[], t: number, transition: Transition): Layer[] {
  if (t <= 0) return from
  if (t >= 1) return to
  const remaining = new Set(to.filter((l) => l.visible))
  const output: Layer[] = []
  for (const a of from) {
    if (!a.visible) continue
    const candidates = Array.from(remaining)
    const b =
      candidates.find((l) => l.id === a.id && l.type === a.type) ??
      candidates.find((l) => l.name === a.name && l.type === a.type)
    if (!b) {
      output.push({ ...a, opacity: a.opacity * (1 - t) })
      continue
    }
    remaining.delete(b)
    const state = computeLayerTransition(a, b, t, { ...transition, matchByName: true })
    const layer: Layer = {
      ...a,
      opacity: state.opacity,
      transform: {
        ...a.transform,
        x: state.x,
        y: state.y,
        scaleX: state.scaleX,
        scaleY: state.scaleY,
        rotation: state.rotation,
      },
    }
    if (layer.type === 'group' && b.type === 'group')
      layer.children = interpolateLayers(layer.children, b.children, t, transition)
    if (layer.type === 'vector') {
      if (layer.fill && state.fillColor) layer.fill = { ...layer.fill, color: state.fillColor }
      if (layer.stroke && state.strokeColor) layer.stroke = { ...layer.stroke, color: state.strokeColor }
    } else if (layer.type === 'text' && state.fillColor) layer.color = state.fillColor
    output.push(layer)
  }
  for (const entering of remaining) output.push({ ...entering, opacity: entering.opacity * t })
  return output
}

export function scrollRegions(board: Artboard) {
  return board.layers.flatMap((group) => {
    if (group.type !== 'group' || !group.visible || !group.scrollRegion) return []
    const { width, height } = group.scrollRegion
    const items = group.children
      .filter((l) => l.visible)
      .map((layer) => {
        const box = getLayerBBox(layer, board)
        return {
          id: layer.id,
          x: box.minX - board.x,
          y: box.minY - board.y,
          right: box.maxX - board.x,
          bottom: box.maxY - board.y,
        }
      })
    return [
      {
        id: group.id,
        width,
        height,
        transform: group.transform,
        items,
        maxX: items.reduce((m, item) => Math.max(m, item.right - width), 0),
        maxY: items.reduce((m, item) => Math.max(m, item.bottom - height), 0),
      },
    ]
  })
}

export function clampScroll(region: { maxX: number; maxY: number }, x: number, y: number) {
  return { x: Math.max(0, Math.min(region.maxX, x)), y: Math.max(0, Math.min(region.maxY, y)) }
}
