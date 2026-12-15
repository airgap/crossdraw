/**
 * Translates Immer patches into CollabOperations for CRDT broadcast.
 *
 * Immer patches look like:
 *   { op: 'replace', path: ['artboards', 0, 'layers', 2, 'opacity'], value: 0.5 }
 *
 * We convert array indices to stable IDs and map to CollabOperation types:
 *   insert-layer, delete-layer, update-layer, move-layer, add-artboard, delete-artboard
 */

import type { Patch } from 'immer'
import type { DesignDocument, Layer } from '@/types'
import type { CollabOperation, CollabOperationType } from '@/collab/crdt-document'

export function patchesToCollabOps(
  patches: Patch[],
  clientId: string,
  doc: DesignDocument,
  before: DesignDocument,
): CollabOperation[] {
  const ops: CollabOperation[] = []
  const now = Date.now()
  // Immer may replace an entire stack or encode a splice as several index changes.
  // Compare stable IDs once, while both the original and final positions are available.
  const stacks = new Set<string>()
  const layerUpdates = new Map<string, Record<string, unknown>>()

  for (const patch of patches) {
    const { op, path, value } = patch
    if (path.length === 0) continue

    // Top-level path[0] should be 'artboards' for most operations
    if (path[0] === 'artboards') {
      const artboardIndex = path[1] as number
      const artboard = doc.artboards[artboardIndex]

      // Artboard-level operations
      if (path.length === 2) {
        if (op === 'add') {
          ops.push(makeOp(clientId, now, 'add-artboard', [], value))
        } else if (op === 'remove') {
          if (artboard) {
            ops.push(makeOp(clientId, now, 'delete-artboard', ['artboards', artboard.id]))
          }
        }
        continue
      }

      if (!artboard) continue
      const artboardId = artboard.id

      // Layer operations: path = ['artboards', N, 'layers', M, ...]
      if (path[2] === 'layers') {
        const layerIndex = path[3] as number
        const layer = artboard.layers[layerIndex] as Layer | undefined

        if (path.length <= 4) {
          if (stacks.has(artboardId)) continue
          stacks.add(artboardId)
          const previous = before.artboards.find((board) => board.id === artboardId)
          if (!previous) continue
          const remaining = new Map(artboard.layers.map((item) => [item.id, item]))
          for (const old of previous.layers) {
            const replacement = remaining.get(old.id)
            if (!replacement || replacement === old) continue
            // A splice can move a layer and change its contents in the same edit.
            const key = JSON.stringify([artboardId, old.id])
            const updates = layerUpdates.get(key) ?? {}
            for (const prop of new Set([...Object.keys(old), ...Object.keys(replacement)])) {
              const value = Reflect.get(replacement, prop)
              if (value !== Reflect.get(old, prop)) updates[prop] = detach(value)
            }
            if (!layerUpdates.has(key) && Object.keys(updates).length) {
              layerUpdates.set(key, updates)
              ops.push(makeOp(clientId, now, 'update-layer', ['artboards', artboardId, 'layers', old.id], updates))
            }
          }
          const order: string[] = []
          for (const { id } of previous.layers) {
            if (remaining.has(id)) order.push(id)
            else ops.push(makeOp(clientId, now, 'delete-layer', ['artboards', artboardId, 'layers', id]))
          }
          for (const [index, item] of artboard.layers.entries()) {
            if (order[index] === item.id) continue
            let from = order.indexOf(item.id, index)
            if (from < 0) {
              ops.push(makeOp(clientId, now, 'insert-layer', ['artboards', artboardId], structuredClone(item)))
              from = order.length
              order.push(item.id)
            }
            if (from !== index) {
              ops.push(
                makeOp(clientId, now, 'move-layer', ['artboards', artboardId, 'layers', item.id], { newIndex: index }),
              )
              order.splice(from, 1)
              order.splice(index, 0, item.id)
            }
          }
        } else if (layer) {
          // Layer property update: path = ['artboards', N, 'layers', M, ('children', K)*, 'prop', ...]
          // Peers shallow-merge the update into the layer, so a nested change must send the
          // whole top-level property as it ended up, never the leaf value from the patch.
          const { target, prop } = resolveLayerProperty(layer, path)
          const key = JSON.stringify([artboardId, target.id])
          let partialUpdate = layerUpdates.get(key)
          if (!partialUpdate) {
            partialUpdate = {}
            layerUpdates.set(key, partialUpdate)
            ops.push(
              makeOp(clientId, now, 'update-layer', ['artboards', artboardId, 'layers', target.id], partialUpdate),
            )
          }
          // The value is already final, so repeated patches to this property add nothing.
          if (!Object.hasOwn(partialUpdate, prop)) {
            partialUpdate[prop] = detach((target as unknown as Record<string, unknown>)[prop])
          }
        }
        continue
      }

      // Other artboard property changes (backgroundColor, width, etc.)
      if (path.length >= 3 && op === 'replace') {
        // Treat as artboard-level update — broadcast as a generic update
        ops.push(
          makeOp(clientId, now, 'update-layer', ['artboards', artboardId], {
            [path[2] as string]: value,
          }),
        )
      }
    }

    // Document metadata, assets, comments, etc. — broadcast as generic updates
    // These are less common and don't have dedicated CRDT op types,
    // so we use update-layer with a root path marker
    if (path[0] === 'metadata' || path[0] === 'comments' || path[0] === 'assets') {
      ops.push(makeOp(clientId, now, 'update-layer', [path[0] as string], { [path.slice(1).join('.')]: value }))
    }
  }

  for (const op of ops) {
    if (op.type !== 'update-layer' || !op.value) continue
    const unset = Object.entries(op.value)
      .filter(([, value]) => value === undefined)
      .map(([key]) => key)
    if (unset.length) op.unset = unset
  }
  return ops
}

/**
 * Walk `children` segments down to the innermost layer the patch edits, starting at the
 * top-level layer for path[3]. A patch that adds, removes or replaces a child itself
 * stops at the group, whose `children` property is then the one that changed.
 */
function resolveLayerProperty(layer: Layer, path: Patch['path']): { target: Layer; prop: string } {
  let target = layer
  let i = 4
  while (path[i] === 'children' && target.type === 'group' && path.length > i + 2) {
    const index = path[i + 1]
    const child = typeof index === 'number' ? target.children[index] : undefined
    if (!child) break
    target = child
    i += 2
  }
  return { target, prop: String(path[i]) }
}

/** Immer freezes the produced document, but the CRDT mutates layers it receives in place. */
function detach(value: unknown): unknown {
  return value !== null && typeof value === 'object' ? structuredClone(value) : value
}

function makeOp(
  clientId: string,
  timestamp: number,
  type: CollabOperationType,
  path: string[],
  value?: unknown,
): CollabOperation {
  return {
    id: crypto.randomUUID(),
    clientId,
    timestamp,
    type,
    path,
    value,
  }
}
