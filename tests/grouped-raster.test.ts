import { describe, expect, test } from 'bun:test'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { useEditorStore } from '@/store/editor.store'
import { deleteRasterData, getRasterData, storeRasterData } from '@/store/raster-data'
import type { RasterLayer, GroupLayer } from '@/types'

function pixel(id: string, red: number): RasterLayer {
  const bytes = new Uint8ClampedArray([99, 99, 99, 99, red, 17, 39, 128])
  storeRasterData(id, new ImageData(bytes.subarray(4), 1, 1))
  return {
    type: 'raster',
    id,
    imageChunkId: id,
    name: id,
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, rotation: 0, scaleX: 1, scaleY: 1 },
    width: 1,
    height: 1,
  }
}

function drawing() {
  useEditorStore.getState().newDocument({ title: 'Layer study', width: 1, height: 1 })
  const doc = structuredClone(useEditorStore.getState().document)
  const top = pixel('top', 1)
  const hidden = pixel('hidden', 2)
  hidden.visible = false
  const group: GroupLayer = {
    id: 'group',
    name: 'Ink',
    type: 'group',
    opacity: 0.6,
    blendMode: 'normal',
    visible: true,
    locked: false,
    transform: top.transform,
    children: [hidden],
    mask: pixel('mask', 3),
    maskType: 'alpha',
  }
  doc.artboards[0]!.layers = [top, { ...group, id: 'outer', mask: undefined, children: [group, pixel('bottom', 4)] }]
  return doc
}

describe('grouped raster files', () => {
  test('cold reopen preserves nested pixels, masks, visibility, ordering and byte offsets', () => {
    const doc = drawing()
    const buffer = encodeDocument(doc)
    const ids = ['top', 'hidden', 'mask', 'bottom']
    for (const id of ids) deleteRasterData(id)
    const reopened = decodeDocument(buffer)
    expect(reopened.artboards).toEqual(doc.artboards)
    for (const [index, id] of ids.entries()) {
      expect(getRasterData(id)?.data).toEqual(new Uint8ClampedArray([index + 1, 17, 39, 128]))
    }
  })

  test('refuses a save with a missing nested pixel buffer', () => {
    const doc = drawing()
    deleteRasterData('hidden')
    expect(() => encodeDocument(doc)).toThrow('hidden')
  })
})
