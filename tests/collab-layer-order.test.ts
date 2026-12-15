import { expect, test } from 'bun:test'
import { enablePatches, produceWithPatches } from 'immer'
import { CRDTDocument } from '@/collab/crdt-document'
import { patchesToCollabOps } from '@/collab/patch-bridge'
import { parseDocument } from '@/io/file-format'

enablePatches()

test('a shared layer keeps its stack position through insert, delete, replace, move and their inverses', async () => {
  const bytes = await Bun.file(new URL('../native/fixtures/layers.crow', import.meta.url)).arrayBuffer()
  const { document: original } = parseDocument(bytes)
  const copy = { ...original.artboards[0]!.layers[0]!, id: 'new-layer' }
  const peer = new CRDTDocument(original)
  let timestamp = Date.now()
  for (const action of ['insert', 'delete', 'move', 'filter', 'clear', 'replace', 'replace and move']) {
    const [edited, patches, inverse] = produceWithPatches(original, (draft) => {
      const board = draft.artboards[0]!
      const layers = board.layers
      if (action === 'insert') layers.splice(1, 0, copy)
      if (action === 'delete') layers.splice(0, 1)
      if (action === 'move') layers.unshift(layers.pop()!)
      if (action === 'filter') board.layers = layers.filter((_, i) => i !== 1)
      if (action === 'clear') board.layers = []
      if (action.startsWith('replace')) {
        const layer = { ...layers[0]!, name: 'Peer ink', opacity: 0.35, locked: true }
        layers[0] = layer
        if (action === 'replace and move') layers.push(layers.shift()!)
      }
    })
    expect(edited).not.toEqual(original)
    for (const [changes, before, after] of [
      [patches, original, edited],
      [inverse, edited, original],
    ] as const) {
      for (const op of patchesToCollabOps(changes, 'host', after, before)) {
        op.timestamp = ++timestamp
        expect(peer.applyRemote(JSON.parse(JSON.stringify(op)))).toBe(true)
      }
      expect(peer.getState()).toEqual(after)
    }
  }
})

test('an incomplete update cannot block the next peer edit', async () => {
  const bytes = await Bun.file(new URL('../native/fixtures/layers.crow', import.meta.url)).arrayBuffer()
  const { document } = parseDocument(bytes)
  const peer = new CRDTDocument(document)
  const board = document.artboards[0]!
  const op = {
    id: 'edit',
    type: 'update-layer' as const,
    clientId: 'host',
    timestamp: Date.now(),
    value: { name: 'New' },
  }
  expect(peer.applyRemote(JSON.parse(JSON.stringify(op)))).toBe(false)
  expect(peer.getState()).toEqual(document)
  expect(peer.applyRemote({ ...op, path: ['artboards', board.id, 'layers', board.layers[0]!.id] })).toBe(true)
  expect(peer.getState().artboards[0]!.layers[0]!.name).toBe('New')
})
