import { describe, test, expect } from 'bun:test'
import { enablePatches, produceWithPatches } from 'immer'
import { patchesToCollabOps } from '@/collab/patch-bridge'
import { CRDTDocument, type CollabOperation } from '@/collab/crdt-document'
import type { DesignDocument, GroupLayer, Layer, VectorLayer } from '@/types'

enablePatches()

function vector(id: string, x: number, y: number): VectorLayer {
  return {
    id,
    name: id,
    type: 'vector',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x, y, scaleX: 1, scaleY: 1, rotation: 0, skewX: 0.25 },
    paths: [],
    fill: { type: 'solid', color: '#336699', opacity: 1 },
    stroke: null,
    additionalFills: [{ type: 'solid', color: '#000000', opacity: 0.5 }],
  }
}

function group(id: string, children: Layer[]): GroupLayer {
  return {
    id,
    name: id,
    type: 'group',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 10, y: 20, scaleX: 1, scaleY: 1, rotation: 0 },
    children,
  }
}

/**
 * ab-1
 *   rect                (top-level vector)
 *   outer               (group)
 *     inner-vector
 *     inner             (group)
 *       deep-vector
 */
function makeDoc(): DesignDocument {
  return {
    id: 'doc-1',
    metadata: {
      title: 'Patch bridge',
      author: '',
      created: '2026-01-01T00:00:00Z',
      modified: '2026-01-01T00:00:00Z',
      colorspace: 'srgb',
      width: 800,
      height: 600,
    },
    artboards: [
      {
        id: 'ab-1',
        name: 'Main',
        x: 0,
        y: 0,
        width: 800,
        height: 600,
        backgroundColor: '#ffffff',
        layers: [
          vector('rect', 1, 2),
          group('outer', [vector('inner-vector', 3, 4), group('inner', [vector('deep-vector', 5, 6)])]),
        ],
      },
    ],
    assets: { gradients: [], patterns: [], colors: [] },
  }
}

function edit(base: DesignDocument, recipe: (draft: DesignDocument) => void) {
  const [next, patches] = produceWithPatches(base, recipe)
  return { next, patches, ops: patchesToCollabOps(patches, 'client-a', next, base) }
}

/** Deliver ops to a peer that still holds `base`, through the same JSON encoding the socket uses. */
function peerAfter(base: DesignDocument, ops: CollabOperation[]): DesignDocument {
  const peer = new CRDTDocument(base)
  for (const op of ops) {
    expect(peer.applyRemote(JSON.parse(JSON.stringify(op)) as CollabOperation)).toBe(true)
  }
  return peer.getState()
}

function findLayer(layers: Layer[], id: string): Layer | undefined {
  for (const layer of layers) {
    if (layer.id === id) return layer
    if (layer.type === 'group') {
      const found = findLayer(layer.children, id)
      if (found) return found
    }
  }
  return undefined
}

function layerIn(doc: DesignDocument, id: string): Layer {
  const layer = findLayer(doc.artboards[0]!.layers, id)
  if (!layer) throw new Error(`missing layer ${id}`)
  return layer
}

function expectPeerMatches(base: DesignDocument, next: DesignDocument, ops: CollabOperation[]) {
  expect(peerAfter(base, ops).artboards).toEqual(JSON.parse(JSON.stringify(next.artboards)))
}

function asGroup(layer: Layer | undefined): GroupLayer {
  if (layer?.type !== 'group') throw new Error('expected group')
  return layer
}

describe('patchesToCollabOps layer updates', () => {
  test('nested transform field on a top-level layer sends the whole final transform', () => {
    const base = makeDoc()
    const { next, patches, ops } = edit(base, (d) => {
      d.artboards[0]!.layers[0]!.transform.x = 50
    })

    expect(patches.map((p) => p.path)).toEqual([['artboards', 0, 'layers', 0, 'transform', 'x']])
    expect(ops).toHaveLength(1)
    expect(ops[0]!.type).toBe('update-layer')
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'rect'])
    expect(ops[0]!.value).toEqual({ transform: { x: 50, y: 2, scaleX: 1, scaleY: 1, rotation: 0, skewX: 0.25 } })

    const peer = peerAfter(base, ops)
    expect(layerIn(peer, 'rect').transform).toEqual({ x: 50, y: 2, scaleX: 1, scaleY: 1, rotation: 0, skewX: 0.25 })
    expect(peer.artboards).toEqual(JSON.parse(JSON.stringify(next.artboards)))
  })

  test('direct property updates keep their value', () => {
    const base = makeDoc()
    const { next, ops } = edit(base, (d) => {
      d.artboards[0]!.layers[0]!.opacity = 0.4
    })

    expect(ops).toHaveLength(1)
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'rect'])
    expect(ops[0]!.value).toEqual({ opacity: 0.4 })
    expectPeerMatches(base, next, ops)
  })

  test('edits inside a group target the child layer, not the group children', () => {
    const base = makeDoc()
    const { next, ops } = edit(base, (d) => {
      const outer = asGroup(d.artboards[0]!.layers[1])
      outer.children[0]!.transform.y = 99
      outer.children[0]!.visible = false
    })

    expect(ops).toHaveLength(1)
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'inner-vector'])
    expect(ops[0]!.value).toEqual({
      transform: { x: 3, y: 99, scaleX: 1, scaleY: 1, rotation: 0, skewX: 0.25 },
      visible: false,
    })

    const peer = peerAfter(base, ops)
    const peerOuter = asGroup(layerIn(peer, 'outer'))
    expect(peerOuter.children.map((c) => c.id)).toEqual(['inner-vector', 'inner'])
    expect(peerOuter.transform).toEqual(base.artboards[0]!.layers[1]!.transform)
    expect(peer.artboards).toEqual(JSON.parse(JSON.stringify(next.artboards)))
  })

  test('edits in nested groups target the innermost layer', () => {
    const base = makeDoc()
    const { next, patches, ops } = edit(base, (d) => {
      const inner = asGroup(asGroup(d.artboards[0]!.layers[1]).children[1])
      inner.children[0]!.transform.rotation = 45
    })

    expect(patches[0]!.path).toEqual([
      'artboards',
      0,
      'layers',
      1,
      'children',
      1,
      'children',
      0,
      'transform',
      'rotation',
    ])
    expect(ops).toHaveLength(1)
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'deep-vector'])
    expect(ops[0]!.value).toEqual({ transform: { x: 5, y: 6, scaleX: 1, scaleY: 1, rotation: 45, skewX: 0.25 } })
    expectPeerMatches(base, next, ops)
  })

  test('nested removals send the property without the removed field', () => {
    const base = makeDoc()
    const { next, patches, ops } = edit(base, (d) => {
      const outer = asGroup(d.artboards[0]!.layers[1])
      delete outer.children[0]!.transform.skewX
    })

    expect(patches[0]!.op).toBe('remove')
    expect(ops).toHaveLength(1)
    expect(ops[0]!.value).toEqual({ transform: { x: 3, y: 4, scaleX: 1, scaleY: 1, rotation: 0 } })

    const peer = peerAfter(base, ops)
    expect('skewX' in layerIn(peer, 'inner-vector').transform).toBe(false)
    expect(peer.artboards).toEqual(JSON.parse(JSON.stringify(next.artboards)))
  })

  test('nested sets of new fields and array edits send the final property', () => {
    const base = makeDoc()
    const { next, patches, ops } = edit(base, (d) => {
      const inner = asGroup(asGroup(d.artboards[0]!.layers[1]).children[1])
      const deep = inner.children[0] as VectorLayer
      deep.transform.anchorX = 0
      deep.additionalFills!.push({ type: 'solid', color: '#ff0000', opacity: 1 })
      deep.additionalFills![0]!.opacity = 0.25
    })

    expect(patches.some((p) => p.op === 'add')).toBe(true)
    expect(ops).toHaveLength(1)
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'deep-vector'])
    expect(ops[0]!.value).toEqual({
      transform: { x: 5, y: 6, scaleX: 1, scaleY: 1, rotation: 0, skewX: 0.25, anchorX: 0 },
      additionalFills: [
        { type: 'solid', color: '#000000', opacity: 0.25 },
        { type: 'solid', color: '#ff0000', opacity: 1 },
      ],
    })
    expectPeerMatches(base, next, ops)
  })

  test('repeated changes to one layer property in a batch are coalesced', () => {
    const base = makeDoc()
    const { next, patches, ops } = edit(base, (d) => {
      const t = d.artboards[0]!.layers[0]!.transform
      t.x = 7
      t.y = 8
      t.scaleX = 2
      delete t.skewX
    })

    expect(patches.length).toBe(4)
    expect(ops).toHaveLength(1)
    expect(ops[0]!.value).toEqual({ transform: { x: 7, y: 8, scaleX: 2, scaleY: 1, rotation: 0 } })
    expectPeerMatches(base, next, ops)
  })

  test('changes to several layers and properties all reach the peer', () => {
    const base = makeDoc()
    const { next, ops } = edit(base, (d) => {
      const layers = d.artboards[0]!.layers
      layers[0]!.transform.x = -1
      layers[0]!.opacity = 0.5
      const outer = asGroup(layers[1])
      outer.transform.x = 100
      outer.children[0]!.transform.x = 200
      asGroup(outer.children[1]).children[0]!.blendMode = 'multiply'
    })

    expect(ops.map((op) => op.path[3]).sort()).toEqual(['deep-vector', 'inner-vector', 'outer', 'rect'])
    const valueFor = (id: string) => ops.find((op) => op.path[3] === id)!.value
    expect(valueFor('rect')).toEqual({ transform: layerIn(next, 'rect').transform, opacity: 0.5 })
    expect(valueFor('outer')).toEqual({ transform: layerIn(next, 'outer').transform })
    expect(valueFor('inner-vector')).toEqual({ transform: layerIn(next, 'inner-vector').transform })
    expect(valueFor('deep-vector')).toEqual({ blendMode: 'multiply' })
    expectPeerMatches(base, next, ops)
  })

  test('adding and removing group children updates the group children', () => {
    const base = makeDoc()
    const { next, ops } = edit(base, (d) => {
      const outer = asGroup(d.artboards[0]!.layers[1])
      outer.children.splice(0, 1)
      outer.children.push(vector('added', 9, 9))
    })

    expect(ops.every((op) => op.type === 'update-layer')).toBe(true)
    expect(ops).toHaveLength(1)
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'outer'])
    expect((ops[0]!.value as { children: Layer[] }).children.map((c) => c.id)).toEqual(['inner', 'added'])
    expectPeerMatches(base, next, ops)
  })

  test('removing a direct layer property sends it as undefined', () => {
    const base = makeDoc()
    const { next, ops } = edit(base, (d) => {
      delete (d.artboards[0]!.layers[0] as VectorLayer).additionalFills
    })

    expect(ops).toHaveLength(1)
    expect(ops[0]!.value).toEqual({ additionalFills: undefined })
    expect(Object.hasOwn(ops[0]!.value as object, 'additionalFills')).toBe(true)
    const peer = peerAfter(base, ops)
    expect(Object.hasOwn(layerIn(peer, 'rect'), 'additionalFills')).toBe(false)
    expect(peer).toEqual(next)

    const local = new CRDTDocument(base)
    for (const op of ops) local.applyLocal(op)
    expect((layerIn(local.getState(), 'rect') as VectorLayer).additionalFills).toBeUndefined()
    expect(layerIn(next, 'rect')).toEqual(layerIn(local.getState(), 'rect'))
  })

  test('local CRDT can keep editing layers it received from a frozen Immer result', () => {
    const base = makeDoc()
    const local = new CRDTDocument(base)

    const first = edit(base, (d) => {
      asGroup(d.artboards[0]!.layers[1]).children.push(vector('added', 9, 9))
    })
    expect(Object.isFrozen(asGroup(first.next.artboards[0]!.layers[1]).children)).toBe(true)
    for (const op of first.ops) local.applyLocal(op)

    const second = edit(first.next, (d) => {
      asGroup(d.artboards[0]!.layers[1]).children[2]!.transform.x = 42
    })
    expect(second.ops[0]!.path).toEqual(['artboards', 'ab-1', 'layers', 'added'])
    expect(() => {
      for (const op of second.ops) local.applyLocal(op)
    }).not.toThrow()
    expect(layerIn(local.getState(), 'added').transform.x).toBe(42)
    expect(local.getState().artboards).toEqual(JSON.parse(JSON.stringify(second.next.artboards)))
  })
})

describe('patchesToCollabOps structural operations', () => {
  test('top-level layer insert is unchanged', () => {
    const base = makeDoc()
    const { ops } = edit(base, (d) => {
      d.artboards[0]!.layers.push(vector('new-top', 0, 0))
    })
    expect(ops).toHaveLength(1)
    expect(ops[0]!.type).toBe('insert-layer')
    expect(ops[0]!.path).toEqual(['artboards', 'ab-1'])
    expect((ops[0]!.value as Layer).id).toBe('new-top')
  })
})
