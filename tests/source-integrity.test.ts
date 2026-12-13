import { expect, test } from 'bun:test'
import { checksum } from '@/io/checksum'
import { performContentAwareScale } from '@/tools/content-aware-scale'
import { useEditorStore } from '@/store/editor.store'
import { storeRasterData, getRasterData, deleteRasterData } from '@/store/raster-data'
import {
  beginMeshWarp,
  commitMeshWarp,
  cancelMeshWarp,
  dragGridPoint,
  getMeshWarpGrid,
  resetMeshGrid,
  meshPreview,
} from '@/tools/mesh-warp'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import {
  editSmartObject,
  rasterizeSmartObject,
  smartObjectSource,
  updateSmartObject,
  imageDataToBase64,
} from '@/layers/smart-object'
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

test('content-aware resize keeps unrelated shared pixels and the editable original through undo, redo and reopen', () => {
  const { board, source } = drawing()
  const layers = () => state().document.artboards[0]!.layers as RasterLayer[]
  state().addLayer(board.id, { ...layers()[0]!, id: 'shared' })
  state().selectLayer('sample')
  const target = layers()[0]!
  const pixels = getRasterData(target.imageChunkId)!
  const mask = new Uint8Array(32 * 32)
  for (let y = 0; y < 32; y++) mask.fill(1, y * 32, y * 32 + 8)
  const resized = performContentAwareScale(pixels, 24, 32, mask)
  for (let y = 0; y < 32; y++) {
    const row = y * 24 * 4
    expect(resized.data.slice(row, row + 32)).toEqual(source.slice(y * 128, y * 128 + 32))
  }
  const before = state().historyIndex
  expect(state().insertScaledCopy(target, checksum(pixels.data), resized)).toBe(true)
  expect(state().historyIndex).toBe(before + 1)
  const copy = layers()[1]!
  expect(copy.id).not.toBe(target.id)
  expect(copy.imageChunkId).not.toBe(target.imageChunkId)
  expect(copy.transform).toEqual(target.transform)
  expect(layers().map((l) => [l.id, l.visible])).toEqual([
    ['sample', false],
    [copy.id, true],
    ['shared', true],
  ])
  expect(state().selection.layerIds).toEqual([copy.id])
  state().undo()
  expect(state().selection.layerIds).toEqual(['sample'])
  expect(layers().map((l) => [l.id, l.visible])).toEqual([
    ['sample', true],
    ['shared', true],
  ])
  state().redo()
  expect(state().selection.layerIds).toEqual([copy.id])
  expect(layers()[1]).toEqual(copy)
  const binary = encodeDocument(state().document)
  deleteRasterData('source')
  deleteRasterData(copy.imageChunkId)
  const reopened = decodeDocument(binary).artboards[0]!.layers as RasterLayer[]
  expect(reopened.map((l) => l.imageChunkId)).toEqual(['source', copy.imageChunkId, 'source'])
  expect(getRasterData('source')!.data).toEqual(source)
  expect(getRasterData(copy.imageChunkId)!.data).toEqual(resized.data)
  deleteRasterData('source')
  deleteRasterData(copy.imageChunkId)
})

test('rejected scale operations leave history and original untouched', () => {
  const { source } = drawing()
  const target = state().document.artboards[0]!.layers[0] as RasterLayer
  const before = state().historyIndex
  const pixels = getRasterData('source')!
  expect(() => performContentAwareScale(pixels, 31.5, 32)).toThrow('whole pixel')
  expect(() => performContentAwareScale(pixels, 31, 32, new Uint8Array(32))).toThrow('mask size')
  expect(() => performContentAwareScale(pixels, 31, 32, new Uint8Array(32 * 32).fill(1))).toThrow('protected pixels')
  const resized = performContentAwareScale(pixels, 31, 32)
  expect(state().insertScaledCopy(target, checksum(source) + 1, resized)).toBe(false)
  state().deselectAll()
  expect(state().insertScaledCopy(target, checksum(source), resized)).toBe(false)
  expect(state().historyIndex).toBe(before)
  expect(state().document.artboards[0]!.layers).toEqual([target])
  expect(pixels.data).toEqual(source)
  deleteRasterData('source')
})

test('smart warps render from the embedded source after edit, cancel, history and cold reopen', () => {
  const { board, source } = drawing()
  state().convertToSmartObject(board.id, 'sample')
  const current = () => state().document.artboards[0]!.layers[0]! as SmartObjectLayer
  state().selectLayer(current().id)
  const before = state().historyIndex
  expect(beginMeshWarp(bounds, smartObjectSource(current())!)).toBe(true)
  resetMeshGrid('arch')
  expect(meshPreview().data).not.toEqual(source)
  cancelMeshWarp()
  expect(state().historyIndex).toBe(before)
  expect(current().sourceWarp).toBeUndefined()
  expect(beginMeshWarp(bounds, smartObjectSource(current())!)).toBe(true)
  resetMeshGrid('perspective')
  dragGridPoint(0, 0, 30, 30)
  expect(() => commitMeshWarp()).toThrow('corners')
  expect(state().historyIndex).toBe(before)
  dragGridPoint(0, 0, 6, 3)
  const preview = meshPreview()
  expect(preview.data).not.toEqual(source)
  expect(commitMeshWarp()).toBe(true)
  expect(state().historyIndex).toBe(before + 1)
  expect(rasterizeSmartObject(current())!.data).toEqual(preview.data)
  state().undo()
  expect(rasterizeSmartObject(current())!.data).toEqual(source)
  state().redo()
  const bytes = encodeDocument(state().document)
  deleteRasterData('source')
  useEditorStore.setState({ document: decodeDocument(bytes), history: [], historyIndex: -1 })
  expect(current().sourceWarp!.perspective).toBe(true)
  expect(smartObjectSource(current())!.data).toEqual(source)
  expect(rasterizeSmartObject(current())!.data).toEqual(preview.data)
  const replacement = new ImageData(64, 16)
  const changed = updateSmartObject(current(), imageDataToBase64(replacement), 64, 16)
  expect(changed.sourceWarp!.grid[0]![0]).toEqual({ x: 12, y: 1.5 })
  expect(current().sourceWarp!.grid[0]![0]).toEqual({ x: 6, y: 3 })
  expect(beginMeshWarp(bounds, smartObjectSource(current())!)).toBe(true)
  resetMeshGrid('mesh')
  expect(commitMeshWarp()).toBe(true)
  expect(rasterizeSmartObject(current())!.data).toEqual(source)
})
