import { describe, expect, test } from 'bun:test'
import { pack } from 'msgpackr'
import { createCanvas, loadImage } from '@napi-rs/canvas'
import { decodeDocument, encodeDocument, parseDocument } from '@/io/file-format'
import { getRasterData, storeRasterData, deleteRasterData } from '@/store/raster-data'
import { imageDataToBase64PNG } from '@/io/svg-export'
import type { DesignDocument } from '@/types'

const file = {
  id: 'drawing',
  metadata: { title: 'Integrity' },
  artboards: [
    {
      layers: [
        {
          type: 'group',
          children: [{ type: 'raster', imageChunkId: 'ink' }],
          mask: { type: 'raster', imageChunkId: 'cutout' },
        },
      ],
    },
  ],
} as unknown as DesignDocument

function damagedFile(chunks: unknown) {
  const payload = pack({ ...file, rasterChunks: chunks })
  const data = new Uint8Array(payload.byteLength + 16)
  data.set(new Uint8Array(encodeDocument({ ...file, artboards: [] }), 0, 16))
  new DataView(data.buffer).setUint32(12, payload.byteLength, true)
  data.set(payload, 16)
  return data.buffer
}

describe('isolated file reads', () => {
  test('missing or malformed mask never reuses or overwrites pixels from another drawing', () => {
    const live = new ImageData(1, 1)
    const ink = { width: 1, height: 1, data: new Uint8Array([5, 6, 7, 255]) }
    storeRasterData('ink', live)
    storeRasterData('cutout', live)
    try {
      expect(() => decodeDocument(damagedFile({ ink }))).toThrow('Missing raster data')
      for (const cutout of [
        { ...ink, height: 2 },
        { ...ink, width: -1, height: -1 },
        { ...ink, data: [5, 6, 7, 255] },
      ]) {
        expect(() => decodeDocument(damagedFile({ ink, cutout }))).toThrow('Invalid raster data')
      }
      const ok = damagedFile({ ink, cutout: ink })
      expect(() => decodeDocument(ok.slice(0, -1))).toThrow('length')
      expect(parseDocument(ok).chunks.ink!.data[1]).toBe(6)
      expect(getRasterData('ink')).toBe(live)
      expect(getRasterData('cutout')).toBe(live)
    } finally {
      deleteRasterData('ink')
      deleteRasterData('cutout')
    }
  })
})

test('large inline SVG raster decodes with all rows and channel values intact', async () => {
  const size = 512
  const pixels = new ImageData(size, size)
  let n = 81
  for (let i = 0; i < pixels.data.length; i++) {
    n = (Math.imul(n, 1664525) + 1013904223) >>> 0
    pixels.data[i] = i % 4 === 3 ? 255 : n >>> 24
  }
  const uri = imageDataToBase64PNG(pixels, size, size)
  const image = await loadImage(Buffer.from(uri.split(',')[1]!, 'base64'))
  const ctx = createCanvas(size, size).getContext('2d')
  ctx.drawImage(image, 0, 0)
  expect(Buffer.from(ctx.getImageData(0, 0, size, size).data).equals(Buffer.from(pixels.data))).toBe(true)
})

test('refuse negative artboard dimensions and groups with no child list', () => {
  const board = { width: 2, height: -4, layers: [] }
  const invalid = { ...file, artboards: [board] } as unknown as DesignDocument
  expect(() => decodeDocument(encodeDocument(invalid))).toThrow('Invalid artboard dimensions')
  const group = { type: 'group', id: 'broken' }
  const malformed = { ...file, artboards: [{ ...board, height: 4, layers: [group] }] } as unknown as DesignDocument
  expect(() => encodeDocument(malformed)).toThrow('Group has no layer list')
})
