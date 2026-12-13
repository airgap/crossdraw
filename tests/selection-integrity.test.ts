import { afterEach, beforeEach, expect, test } from 'bun:test'
import { useEditorStore } from '@/store/editor.store'
import { deleteRasterData, getRasterData, rasterReferences, storeRasterData } from '@/store/raster-data'
import { deleteSelection, duplicateSelection, copyLayers, cutLayers, pasteLayers } from '@/tools/clipboard'
import { activeInkLayer, createInkLayer, selectedInkMark, useInkTool } from '@/tools/ink'
import { beginPencilStroke, updatePencilStroke, endPencilStroke } from '@/tools/pencil'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import type { GroupLayer, RasterLayer, VectorLayer } from '@/types'

const state = useEditorStore.getState
const board = () => state().document.artboards[0]!
const group = () => activeInkLayer(board(), state().selection)!
const mark = () => selectedInkMark(group(), state().selection)!
const initialInk = useInkTool.getState()

beforeEach(() => {
  state().newDocument({ width: 100, height: 100 })
  state().setActiveTool('pencil')
})
afterEach(() => {
  for (const id of rasterReferences(state().document)) deleteRasterData(id)
  useInkTool.setState(initialInk)
  state().newDocument()
})

async function reversible(edit: () => void | Promise<void>) {
  const before = { document: state().document, selection: state().selection }
  const index = state().historyIndex
  await edit()
  const after = { document: state().document, selection: state().selection }
  expect(state().historyIndex).toBe(index + 1)
  state().undo()
  expect(state().document).toEqual(before.document)
  expect(state().selection).toEqual(before.selection)
  state().redo()
  expect(state().document).toEqual(after.document)
  expect(state().selection).toEqual(after.selection)
}

function draw(y: number) {
  beginPencilStroke(5, y, board().id, 0.3)
  updatePencilStroke(80, y, 0.7)
  endPencilStroke()
  return mark()
}

test('Pencil Delete, Cut, Paste and Duplicate affect only the selected stroke with reversible selection', async () => {
  createInkLayer(board())
  const first = draw(20)
  const neighbor = draw(60)
  useInkTool.setState({ mode: 'pick' })
  beginPencilStroke(20, 20, board().id, 0.5)
  endPencilStroke()
  expect(mark()).toEqual(first)
  await reversible(deleteSelection)
  expect(group().children).toEqual([neighbor])
  const remaining = state().document
  deleteSelection()
  expect(state().document).toBe(remaining)
  state().undo()
  expect(mark()).toEqual(first)
  await reversible(cutLayers)
  expect(group().children).toEqual([neighbor])
  await reversible(pasteLayers)
  expect(group().children).toHaveLength(2)
  expect(mark().id).not.toBe(first.id)
  expect(mark().paths[0].id).not.toBe(first.paths[0].id)
  expect(mark().paths[0].segments).toEqual(first.paths[0].segments)
  expect(mark().stroke).toEqual(first.stroke)
  await reversible(duplicateSelection)
  expect(group().children[0]).toEqual(neighbor)
  const strokes = group().children as VectorLayer[]
  expect(new Set(strokes.map((s) => s.id)).size).toBe(3)
  expect(new Set(strokes.map((s) => s.paths[0]!.id)).size).toBe(3)
  expect(decodeDocument(encodeDocument(state().document))).toEqual(state().document)
  state().updateLayer(board().id, group().id, { locked: true })
  const locked = state().document
  cutLayers()
  await pasteLayers()
  deleteSelection()
  duplicateSelection()
  expect(state().document).toBe(locked)
})

test('copying an ink stroke to a fresh document brings an editable ink group containing only that mark', async () => {
  createInkLayer(board())
  draw(25)
  const second = draw(70)
  copyLayers()
  state().newDocument({ width: 100, height: 100 })
  await reversible(pasteLayers)
  expect(group().children).toHaveLength(1)
  expect((group().children[0] as VectorLayer).paths[0]!.segments).toEqual(second.paths[0].segments)
})

function raster(id: string, value: number): RasterLayer {
  const image = new ImageData(2, 2)
  image.data[3] = value
  storeRasterData(id, image)
  return {
    type: 'raster',
    id,
    name: id,
    imageChunkId: id,
    width: 2,
    height: 2,
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
  }
}

test('duplicated and pasted layers have isolated pixel references including masks and mesh sources', async () => {
  const layer = raster('original', 255)
  layer.mask = raster('mask', 172)
  layer.meshWarp = { sourceChunkId: raster('source', 37).imageChunkId, grid: [[{ x: 0, y: 0 }]], renderedChecksum: 0 }
  state().addLayer(board().id, layer, state().selection)
  copyLayers()
  await reversible(duplicateSelection)
  const duplicate = board().layers[1] as RasterLayer
  expect(state().selection).toEqual({ layerIds: [duplicate.id] })
  expect(duplicate.mask!.id).not.toBe(layer.mask.id)
  expect(duplicate.meshWarp!.sourceChunkId).not.toBe('source')
  expect(getRasterData(duplicate.meshWarp!.sourceChunkId)!.data[3]).toBe(37)
  expect(getRasterData((duplicate.mask as RasterLayer).imageChunkId)!.data[3]).toBe(172)
  getRasterData(duplicate.imageChunkId)!.data[3] = 1
  expect(getRasterData(layer.imageChunkId)!.data[3]).toBe(255)
  getRasterData(layer.imageChunkId)!.data[3] = 2
  await reversible(pasteLayers)
  const pasted = board().layers[2] as RasterLayer
  expect(pasted.transform).toEqual(layer.transform)
  expect(getRasterData(pasted.imageChunkId)!.data[3]).toBe(255)
  expect(rasterReferences(state().document).size).toBe(9)
  const bytes = encodeDocument(state().document)
  for (const id of rasterReferences(state().document)) deleteRasterData(id)
  expect(decodeDocument(bytes)).toEqual(state().document)
  expect(board().layers.map((l) => getRasterData((l as RasterLayer).imageChunkId)!.data[3])).toEqual([2, 1, 255])
  for (const id of rasterReferences(state().document)) deleteRasterData(id)
  state().newDocument({ width: 2, height: 2 })
  await reversible(pasteLayers)
  expect(getRasterData((board().layers[0] as RasterLayer).imageChunkId)!.data[3]).toBe(255)
})

test('whole ink layers get fresh child and path IDs and multi-layer operations undo in one step', async () => {
  createInkLayer(board())
  draw(30)
  const original = group()
  state().setActiveTool('select')
  await reversible(duplicateSelection)
  const copy = board().layers[1] as GroupLayer
  expect(copy.children[0]!.id).not.toBe(original.children[0]!.id)
  expect((copy.children[0] as VectorLayer).paths[0]!.id).not.toBe((original.children[0] as VectorLayer).paths[0]!.id)
  state().selectLayer(original.id, true)
  await reversible(cutLayers)
  expect(board().layers).toHaveLength(0)
  await reversible(pasteLayers)
  expect(state().selection.layerIds).toHaveLength(2)
  await reversible(duplicateSelection)
  expect(board().layers).toHaveLength(4)
  await reversible(deleteSelection)
  expect(board().layers).toHaveLength(2)
})
