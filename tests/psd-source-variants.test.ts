import { expect, test } from 'bun:test'
import { getRasterData } from '@/store/raster-data'
import { writePsd } from 'ag-psd'
import { importPSD } from '@/io/psd-import'

function shadowDocument(radii: number[]) {
  const imageData = { width: 1, height: 1, data: Uint8ClampedArray.of(12, 140, 90, 255) }
  return writePsd({
    width: 1,
    height: 1,
    imageData,
    children: [
      {
        imageData,
        name: 'Shadow',
        effects: {
          dropShadow: radii.map((value) => ({
            enabled: true,
            angle: 90,
            distance: { units: 'Pixels', value: 20 },
            size: { units: 'Pixels', value },
            color: { r: 220, g: 80, b: 10 },
            opacity: 0.4,
            blendMode: 'multiply',
          })),
        },
      },
    ],
  })
}

test('a legacy lrFX-only shadow remains editable without a modern descriptor', async () => {
  const bytes = shadowDocument([5])
  const index = Buffer.from(bytes).indexOf('8BIMlfx2')
  expect(index).toBeGreaterThan(0)
  expect(Buffer.from(bytes).indexOf('8BIMlrFX')).toBeGreaterThan(0)
  new Uint8Array(bytes, index + 4, 4).set(new TextEncoder().encode('xxxx'))
  const doc = await importPSD(bytes)
  const effects = doc.artboards[0]!.layers[0]!.effects!
  expect(effects).toHaveLength(1)
  expect(effects[0]).toMatchObject({
    type: 'drop-shadow',
    enabled: true,
    params: { kind: 'shadow', color: '#dc500a', offsetY: 20, blurRadius: 5, opacity: 0.4 },
  })
})

test('multiple shadow extents cannot exceed the PSD image budget even on a single pixel', async () => {
  const bytes = shadowDocument([1000, 1000])
  let reviewed = false
  await expect(importPSD(bytes, () => (reviewed = true))).rejects.toThrow('Oversized PSD layer effect canvas')
  expect(reviewed).toBe(false)
})

test('Lr16 ZIP-predicted layer and mask reduce independently after review', async () => {
  const imageData = {
    width: 2,
    height: 1,
    data: Uint16Array.of(65535, 16384, 8192, 0xff11, 0x3333, 0x5555, 0x7777, 0xaaaa),
  }
  const maskData = { width: 1, height: 1, data: Uint16Array.of(0x8080, 0x8080, 0x8080, 0xffff) }
  const bytes = writePsd({
    width: 2,
    height: 1,
    bitsPerChannel: 16,
    imageData,
    children: [{ name: 'Words', imageData, mask: { imageData: maskData, left: 1, top: 0, defaultColor: 255 } }],
  })
  expect(Buffer.from(bytes).includes('8BIMLr16')).toBe(true)
  const source = bytes.slice(0)
  let warnings: readonly string[] = []
  await expect(
    importPSD(bytes, (w) => {
      warnings = w
      return false
    }),
  ).rejects.toMatchObject({ name: 'AbortError' })
  expect(warnings).toContain('16-bit channels are reduced to 8 bits.')
  const doc = await importPSD(bytes, () => true)
  const layer = doc.artboards[0]!.layers[0]!
  if (layer.type !== 'raster' || layer.mask?.type !== 'raster') throw Error('Lost masked layer')
  expect([...getRasterData(layer.imageChunkId)!.data]).toEqual([255, 64, 32, 255, 51, 85, 119, 170])
  expect(layer.maskDefault).toBe(255)
  expect(layer.mask.transform.x).toBe(1)
  expect([...getRasterData(layer.mask.imageChunkId)!.data]).toEqual([128, 128, 128, 255])
  expect(bytes).toEqual(source)
})
