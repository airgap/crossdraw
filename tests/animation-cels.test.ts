import { test, expect } from 'bun:test'
import { useEditorStore } from '@/store/editor.store'
import { getRasterData, storeRasterData, deleteRasterData, rasterReferences } from '@/store/raster-data'
import { applyFrame } from '@/animation/timeline'
import { frameLayers } from '@/animation/cels'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import type { RasterLayer } from '@/types'

const state = useEditorStore.getState
const board = () => state().document.artboards[0]!

test('held cels share edits, duplicate pixels and warp sources separate, and inactive cels survive .crow', () => {
  state().newDocument({ width: 3, height: 2, backgroundColor: 'transparent' })
  const id = board().id
  const layer: RasterLayer = {
    type: 'raster',
    id: 'paint',
    name: 'Paint',
    width: 3,
    height: 2,
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    imageChunkId: 'cel-painted',
    meshWarp: { sourceChunkId: 'cel-mesh', renderedChecksum: 10, grid: [[{ x: 0, y: 0 }]] },
  }
  const image = new ImageData(3, 2)
  image.data[3] = 255
  storeRasterData('cel-painted', image)
  storeRasterData('cel-mesh', new ImageData(3, 2))
  state().addLayer(id, layer)
  state().initTimeline(id)
  state().holdAnimationFrame(id, 0)
  state().updateLayer(id, layer.id, { opacity: 0.75 })
  const selected = (i: number) => frameLayers(board(), i)[0] as RasterLayer
  expect(selected(0).opacity).toBe(0.75)
  state().duplicateAnimationFrame(id, 1)
  const duplicate = selected(2)
  expect(duplicate.imageChunkId).not.toBe(layer.imageChunkId)
  expect(duplicate.meshWarp!.sourceChunkId).not.toBe('cel-mesh')
  const pixels = getRasterData(duplicate.imageChunkId)!
  expect(pixels.data[3]).toBe(255)
  pixels.data[3] = 100
  expect(getRasterData(selected(0).imageChunkId)!.data[3]).toBe(255)
  state().setFrameLayerOpacity(id, 2, layer.id, 0.25)
  state().goToFrame(id, 0)
  expect(applyFrame(board().animation!, 2, board()).layers[0]!.opacity).toBe(0.25)
  const all = [...rasterReferences(state().document)]
  expect(all).toHaveLength(4)
  const binary = encodeDocument(state().document)
  for (const ref of all) deleteRasterData(ref)
  expect(() => encodeDocument(state().document)).toThrow('Missing raster data')
  const restored = decodeDocument(binary)
  expect(restored).toEqual(state().document)
  expect(getRasterData(duplicate.imageChunkId)!.data[3]).toBe(100)
  expect(getRasterData('cel-painted')!.data[3]).toBe(255)
  state().deleteAnimationFrame(id, 2)
  expect([...rasterReferences(state().document)].sort()).toEqual(['cel-mesh', 'cel-painted'])
  state().undo()
  expect(state().document).toEqual(restored)
  state().redo()
  expect(board().animation!.frames.length).toBe(2)
  for (const ref of all) deleteRasterData(ref)
  state().newDocument()
})

test('blank frames are independent and insert, reorder and active deletion retain the selected drawing', () => {
  state().newDocument()
  const id = board().id
  state().initTimeline(id)
  state().addAnimationFrame(id)
  const first = board().animation!.frames[0]!.id
  state().addAnimationFrame(id, 0)
  state().reorderAnimationFrame(id, 0, 2)
  expect(board().animation!.frames[2]!.id).toBe(first)
  state().goToFrame(id, 2)
  state().deleteAnimationFrame(id, 2)
  expect(board().animation!.currentFrame).toBe(1)
  expect(Object.keys(board().animation!.cels!)).toHaveLength(1)
  state().undo()
  expect(board().animation!.frames[2]!.id).toBe(first)
  expect(board().animation!.currentFrame).toBe(2)
})
