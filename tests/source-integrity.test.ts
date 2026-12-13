import { expect, test } from 'bun:test'
import { useEditorStore } from '@/store/editor.store'
import { storeRasterData, getRasterData, deleteRasterData } from '@/store/raster-data'
import { beginMeshWarp, commitMeshWarp, cancelMeshWarp, dragGridPoint, getMeshWarpGrid } from '@/tools/mesh-warp'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import { editSmartObject, rasterizeSmartObject } from '@/layers/smart-object'
import type { RasterLayer, SmartObjectLayer } from '@/types'

const state = useEditorStore.getState
const bounds = { x: 0, y: 0, width: 32, height: 32 }
function drawing() {
  state().newDocument(bounds)
  const board = state().document.artboards[0]!
  const data = new ImageData(32, 32)
  for (let i = 0; i < data.data.length; i += 4) {
    data.data[i] = ((i / 4) % 32) * 8
    data.data[i + 3] = 255
  }
  storeRasterData('source', data)
  state().addLayer(board.id, {
    id: 'sample',
    imageChunkId: 'source',
    name: 'Source',
    type: 'raster',
    width: 32,
    height: 32,
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    effects: [],
    transform: { ...bounds, scaleX: 0.5, scaleY: 0.5, rotation: 20 },
  })
  state().selectLayer('sample')
  return { board, source: data.data.slice() }
}

test('a second warp reuses the original after Undo, Redo and cold file decode', () => {
  const { source } = drawing()
  const current = () => state().document.artboards[0]!.layers[0] as RasterLayer
  expect(beginMeshWarp(bounds)).toBe(true)
  dragGridPoint(2, 2, 20, 16)
  expect(commitMeshWarp()).toBe(true)
  const first = current().imageChunkId
  expect(getRasterData(first)!.data).not.toEqual(source)
  expect(getRasterData('source')!.data).toEqual(source)
  state().undo()
  expect(current().imageChunkId).toBe('source')
  state().redo()
  expect(current().imageChunkId).toBe(first)
  const bytes = encodeDocument(state().document)
  deleteRasterData('source')
  deleteRasterData(first)
  useEditorStore.setState({ document: decodeDocument(bytes), history: [], historyIndex: -1 })
  expect(beginMeshWarp(bounds)).toBe(true)
  expect(getMeshWarpGrid().points[2]![2]).toEqual({ x: 20, y: 16 })
  dragGridPoint(2, 2, 16, 16)
  expect(commitMeshWarp()).toBe(true)
  expect(getRasterData(current().imageChunkId)!.data).toEqual(source)
  getRasterData(current().imageChunkId)!.data[0] = 45
  expect(() => beginMeshWarp(bounds)).toThrow('Bake')
  cancelMeshWarp()
  for (const id of [first, current().imageChunkId, 'source']) deleteRasterData(id)
})

test('embedded pixels survive conversion, editing, scaling, file save and rasterization', () => {
  const { board, source } = drawing()
  state().convertToSmartObject(board.id, 'sample')
  const bytes = encodeDocument(state().document)
  deleteRasterData('source')
  useEditorStore.setState({ document: decodeDocument(bytes), history: [], historyIndex: -1 })
  const smart = state().document.artboards[0]!.layers[0] as SmartObjectLayer
  expect(smart.transform.scaleX).toBe(0.5)
  expect(smart.embeddedData!.originalWidth).toBe(32)
  const child = editSmartObject(smart)!.artboards[0]!.layers[0] as RasterLayer
  const data = getRasterData(child.imageChunkId)!
  expect(data.data).toEqual(source)
  data.data[0] = 200
  expect(rasterizeSmartObject(smart)!.data).toEqual(source)
  state().rasterizeSmartObject(board.id, smart.id)
  const raster = state().document.artboards[0]!.layers[0] as RasterLayer
  expect(getRasterData(raster.imageChunkId)!.data).toEqual(source)
  deleteRasterData(child.imageChunkId)
  deleteRasterData(raster.imageChunkId)
})
