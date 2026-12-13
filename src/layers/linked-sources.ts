import type { SmartObjectLayer, Layer, DesignDocument } from '@/types'

type Binding = { file: FileSystemFileHandle; hash: string }
export const handles = new Map<string, Binding>()

export function* smartLayers(layers: Layer[], editable = false): Generator<SmartObjectLayer> {
  for (const layer of layers) {
    if (editable && layer.locked) continue
    if (layer.type === 'group') yield* smartLayers(layer.children, editable)
    else if (layer.type === 'smart-object') yield layer
  }
}

export function editableSmartObject(layers: Layer[], id: string) {
  for (const layer of smartLayers(layers, true)) if (layer.id === id) return layer
}

// Local capabilities belong to the exact draft revision, never to an imported document ID.
export function linkedSources(doc: DesignDocument) {
  const active = new Map<string, Binding>()
  if (!handles.size) return active
  for (const board of doc.artboards) {
    for (const layer of smartLayers(board.layers)) {
      if (layer.sourceType !== 'linked') continue
      const binding = handles.get(layer.id)
      if (binding && layer.linkedHash === binding.hash && layer.linkedPath === binding.file.name)
        active.set(layer.id, binding)
    }
  }
  return active
}

export function restoreLinkedSources(saved: Map<string, Binding>) {
  for (const [id, binding] of saved) handles.set(id, binding)
}
