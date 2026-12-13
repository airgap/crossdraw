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

// Cels keep their layer IDs for per-frame visibility and opacity overrides.
// Layer duplicates coexist with the source and need fresh IDs throughout.
export function copyLayerTree(layers: Layer[], mode: 'cel' | 'duplicate', source = getRasterData) {
  const copy = structuredClone(layers)
  const copied = new Map<string, string>()
  const staged = new Map<string, ImageData>()
  const ids = new Map<string, string>()
  const nodes: Layer[] = []
  function fresh(id: string) {
    const next = uuid()
    ids.set(id, next)
    return next
  }
  function duplicate(id: string) {
    const existing = copied.get(id)
    if (existing) return existing
    const pixels = source(id)
    if (!pixels) throw new Error('Missing raster data: ' + id)
    const next = uuid()
    staged.set(next, new ImageData(new Uint8ClampedArray(pixels.data), pixels.width, pixels.height))
    copied.set(id, next)
    return next
  }
  function visit(layer: Layer) {
    if (mode === 'duplicate') {
      nodes.push(layer)
      layer.id = fresh(layer.id)
      if (layer.type === 'vector') for (const path of layer.paths) path.id = fresh(path.id)
    }
    if (layer.type === 'fill' && layer.patternImageId) layer.patternImageId = duplicate(layer.patternImageId)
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
  for (const layer of nodes) {
    if (layer.type === 'clone') layer.sourceLayerId = ids.get(layer.sourceLayerId) ?? layer.sourceLayerId
    if (layer.type === 'text' && layer.pathReference)
      layer.pathReference = ids.get(layer.pathReference) ?? layer.pathReference
    for (const { action } of layer.interactions ?? []) {
      if (action.type === 'scroll-to') action.targetLayerId = ids.get(action.targetLayerId) ?? action.targetLayerId
    }
  }
  for (const [id, image] of staged) storeRasterData(id, image)
  return copy
}
