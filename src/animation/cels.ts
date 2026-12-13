import { v4 as uuid } from 'uuid'
import { getRasterData, storeRasterData } from '@/store/raster-data'
import type { Artboard, AnimationTimeline, Layer } from '@/types'

// The visible cel lives in artboard.layers so every drawing and selection tool
// edits the same source of truth. Only inactive cels are stored on the timeline.
export function frameLayers(board: Artboard, index: number) {
  const tl = board.animation!
  const id = tl.frames[index]!.celId
  if (id === tl.frames[tl.currentFrame]!.celId) return board.layers
  const layers = tl.cels?.[id!]
  if (!layers) throw new Error('Missing cel for frame ' + (index + 1))
  return layers
}

export function selectCel(board: Artboard, index: number) {
  const tl = board.animation!
  const previous = tl.frames[tl.currentFrame]!.celId
  const next = tl.frames[index]!.celId
  if (previous !== next) {
    const layers = frameLayers(board, index)
    tl.cels![previous!] = board.layers
    delete tl.cels![next!]
    board.layers = layers
  }
  tl.currentFrame = index
}

export function prepareCels(tl: AnimationTimeline) {
  if (tl.cels) return
  // Existing visibility-based timelines share one drawing across exposures.
  const id = uuid()
  for (const frame of tl.frames) frame.celId = id
  tl.cels = {}
}

export function copyCel(layers: Layer[]) {
  const copy = structuredClone(layers)
  const copied = new Map<string, string>()
  function duplicate(id: string) {
    const existing = copied.get(id)
    if (existing) return existing
    const pixels = getRasterData(id)
    if (!pixels) throw new Error('Missing cel pixels: ' + id)
    const next = uuid()
    storeRasterData(next, new ImageData(new Uint8ClampedArray(pixels.data), pixels.width, pixels.height))
    copied.set(id, next)
    return next
  }
  function visit(layer: Layer) {
    if (layer.type === 'raster') {
      layer.imageChunkId = duplicate(layer.imageChunkId)
      if (layer.meshWarp) layer.meshWarp.sourceChunkId = duplicate(layer.meshWarp.sourceChunkId)
    }
    if (layer.mask) visit(layer.mask)
    if (layer.type === 'group') {
      layer.children.forEach(visit)
      layer.slotDefaultContent?.forEach(visit)
    }
    if (layer.type === 'symbol-instance' && layer.slotContent)
      Object.values(layer.slotContent).forEach((children) => children.forEach(visit))
  }
  copy.forEach(visit)
  return copy
}
