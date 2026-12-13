import { afterAll, beforeAll, describe, expect, test } from 'bun:test'
import { Canvas, ImageData as NativeImageData } from '@napi-rs/canvas'
import { clearCanvasPool } from '@/render/canvas-pool'
import { zlibSync } from 'fflate'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import { exportArtboardToPSD } from '@/io/psd-export'
import { importPSD } from '@/io/psd-import'
import { renderArtboardCanvas } from '@/io/raster-export'
import { deleteRasterData, getRasterData, storeRasterData } from '@/store/raster-data'
import type { DesignDocument, GroupLayer, Layer, RasterLayer } from '@/types'

const globals = { OffscreenCanvas: globalThis.OffscreenCanvas, ImageData: globalThis.ImageData }
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, { OffscreenCanvas: Canvas, ImageData: NativeImageData })
})
afterAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, globals)
})

function base(name: string) {
  return {
    id: crypto.randomUUID(),
    name,
    opacity: 1,
    blendMode: 'normal' as const,
    locked: false,
    visible: true,
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
  }
}
function bitmap(name: string, values: number[]): RasterLayer {
  const id = crypto.randomUUID()
  const image = new ImageData(new Uint8ClampedArray(values), values.length / 4, 1)
  storeRasterData(id, image)
  return { ...base(name), type: 'raster', width: image.width, height: image.height, imageChunkId: id }
}

function documentWith(...layers: Layer[]): DesignDocument {
  return {
    id: crypto.randomUUID(),
    metadata: { width: 3, height: 1, colorspace: 'srgb', title: 'Layers', created: '', modified: '', author: '' },
    artboards: [
      { id: 'board', name: 'Board', x: 0, y: 0, width: 3, height: 1, layers, backgroundColor: 'transparent' },
    ],
    assets: { colors: [], patterns: [], gradients: [] },
  }
}

async function pixels(doc: DesignDocument) {
  const canvas = await renderArtboardCanvas(doc.artboards[0]!)
  return [...canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height).data]
}

function zipFixture(depth: number, compression: number, data: number[]) {
  const header = new Uint8Array([
    56,
    66,
    80,
    83,
    0,
    1,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    3,
    0,
    0,
    0,
    2,
    0,
    0,
    0,
    2,
    0,
    depth,
    0,
    3,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    compression,
  ])
  return new Uint8Array([...header, ...zlibSync(new Uint8Array(data))]).buffer
}

describe('PSD interchange', () => {
  test('ZIP with and without prediction resets each row, including 16-bit carry', async () => {
    const plane = [250, 5, 9, 50]
    const delta = [250, 11, 9, 41]
    const words = [250, 255, 10, 1, 9, 255, 40, 1]
    for (const [depth, mode, bytes] of [
      [8, 2, plane],
      [8, 3, delta],
      [16, 3, words],
    ] as const) {
      const doc = await importPSD(zipFixture(depth, mode, [...bytes, ...bytes, ...bytes]))
      const layer = doc.artboards[0]!.layers[0] as RasterLayer
      expect([...getRasterData(layer.imageChunkId)!.data]).toEqual(plane.flatMap((v) => [v, v, v, 255]))
    }
  })
  test('wrong compressed geometry and unknown compression fail before commit', async () => {
    for (const size of [11, 13])
      await expect(importPSD(zipFixture(8, 2, new Array(size).fill(0)))).rejects.toThrow('ZIP')
    await expect(importPSD(zipFixture(8, 9, []))).rejects.toThrow('compression')
  })
  test('clipped stack retains base transparency, mask bounds and hierarchy across PSD and cold .crow reopen', async () => {
    const bottom = bitmap('Base 🖋️', [255, 0, 0, 0, 255, 0, 0, 128, 255, 0, 0, 255])
    bottom.mask = bitmap('Mask', [64, 64, 64, 255])
    bottom.maskType = 'alpha'
    bottom.maskDefault = 255
    bottom.mask.transform.x = 2
    const top = bitmap('Clip', [0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255])
    top.clipToBelow = true
    const another = bitmap('Detail', [0, 0, 255, 255])
    another.clipToBelow = true
    another.transform.x = 1
    const hidden = bitmap('Hidden', [255, 255, 255, 255])
    hidden.visible = false
    hidden.opacity = 0.4
    hidden.blendMode = 'multiply'
    const board = documentWith({ ...base('Group'), type: 'group', children: [bottom, top, another, hidden] })
    const expected = [0, 0, 0, 0, 0, 0, 255, 128, 0, 255, 0, 64]
    expect(await pixels(board)).toEqual(expected)
    const bytes = await exportArtboardToPSD(board)
    const imported = await importPSD(bytes)
    expect(await pixels(imported)).toEqual(expected)
    const crow = encodeDocument(imported)
    const group = imported.artboards[0]!.layers[0] as GroupLayer
    for (const layer of group.children as RasterLayer[]) {
      deleteRasterData(layer.imageChunkId)
      if (layer.mask?.type === 'raster') deleteRasterData(layer.mask.imageChunkId)
    }
    const reopened = decodeDocument(crow)
    const layers = (reopened.artboards[0]!.layers[0] as GroupLayer).children
    expect(layers.map((l) => l.name)).toEqual(['Base 🖋️', 'Clip', 'Detail', 'Hidden'])
    expect(layers[0]!.mask!.transform.x).toBe(2)
    expect(layers[3]).toMatchObject({ visible: false, opacity: 0.4, blendMode: 'multiply' })
    expect(await pixels(reopened)).toEqual(expected)
  })
  test('Levels inside pass-through group sees outside pixels, isolated group does not', async () => {
    const bottom = bitmap('Base', [120, 100, 60, 255])
    const group: GroupLayer = {
      ...base('Folder'),
      type: 'group',
      children: [
        {
          ...base('Lighten'),
          type: 'adjustment',
          adjustmentType: 'levels',
          params: { blackPoint: 0, whitePoint: 150, gamma: 1 },
        },
      ],
    }
    const doc = documentWith(bottom, group)
    for (const [mode, opacity, expected] of [
      ['normal', 1, [120, 100, 60]],
      ['pass-through', 1, [204, 170, 102]],
      ['pass-through', 0.5, [162, 135, 81]],
    ] as const) {
      group.blendMode = mode
      group.opacity = opacity
      expect((await pixels(doc)).slice(0, 3)).toEqual([...expected])
      const restored = await importPSD(await exportArtboardToPSD(doc))
      expect((await pixels(restored)).slice(0, 3)).toEqual([...expected])
    }
  })
  test('long PackBits literal rows and repeats survive without mutating source', async () => {
    const row = Array.from({ length: 600 }, (_, i) => [i % 256, Math.min(i, 50), 120, 255]).flat()
    const layer = bitmap('Wide', row)
    const doc = documentWith(layer)
    doc.artboards[0]!.width = layer.width
    const bytes = await exportArtboardToPSD(doc)
    const original = bytes.slice(0)
    await expect(importPSD(bytes, () => false)).rejects.toMatchObject({ name: 'AbortError' })
    expect(bytes).toEqual(original)
    const restored = await importPSD(bytes)
    expect(await pixels(restored)).toEqual(row)
  })
})
