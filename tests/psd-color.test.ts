import { neutralPrinter } from './fixtures/neutral-printer'
import { expect, test } from 'bun:test'
import { importPSD } from '@/io/psd-import'
import { workingProfile } from '@/io/rgb-profile'
import { getRasterData } from '@/store/raster-data'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import type { DesignDocument } from '@/types'

function merged(mode: number, channels: number[][], icc?: Uint8Array, depth = 8) {
  const header = new Uint8Array(26)
  const view = new DataView(header.buffer)
  header.set(new TextEncoder().encode('8BPS'))
  view.setUint16(4, 1)
  view.setUint16(12, channels.length)
  view.setUint32(14, 1)
  view.setUint32(18, (channels[0]!.length * 8) / depth)
  view.setUint16(22, depth)
  view.setUint16(24, mode)
  const resource = icc ? new Uint8Array(12 + icc.length + (icc.length % 2)) : new Uint8Array()
  if (icc) {
    resource.set(new TextEncoder().encode('8BIM'))
    const table = new DataView(resource.buffer)
    table.setUint16(4, 1039)
    table.setUint32(8, icc.length)
    resource.set(icc, 12)
  }
  const data = new Uint8Array([...header, 0, 0, 0, 0, 0, 0, 0, 0, ...resource, 0, 0, 0, 0, 0, 0, ...channels.flat()])
  new DataView(data.buffer).setUint32(30, resource.length)
  return data.buffer
}

function pixels(doc: DesignDocument) {
  const layer = doc.artboards[0]!.layers[0]!
  if (layer.type !== 'raster') throw Error('Expected pixel layer')
  return Array.from(getRasterData(layer.imageChunkId)!.data)
}

test('grayscale preserves alpha independently of luminosity in 8 and 16-bit merged images', async () => {
  const values = [15, 195, 120, 0]
  const opacity = [0, 19, 245, 255]
  const expected = values.flatMap((g, i) => [g, g, g, opacity[i]!])
  for (const depth of [8, 16]) {
    const planes = [values, opacity].map((a) => (depth === 8 ? a : a.flatMap((x) => [x, 17])))
    const doc = await importPSD(merged(1, planes, undefined, depth))
    expect(pixels(doc)).toEqual(expected)
    expect(pixels(decodeDocument(encodeDocument(doc)))).toEqual(expected)
  }
})

test('Lab uses D50 and preserves the independent alpha plane after conversion and .crow reopen', async () => {
  const doc = await importPSD(
    merged(9, [
      [0, 255, 128, 128],
      [128, 128, 128, 178],
      [128, 128, 128, 78],
      [255, 201, 94, 40],
    ]),
  )
  const rgba = pixels(doc)
  // Native Pillow ImageCms, D50 Lab to sRGB with relative colorimetric intent, rounds the endpoints.
  expect(rgba).toEqual([1, 0, 1, 255, 254, 255, 254, 201, 119, 119, 119, 94, 167, 83, 206, 40])
  expect(pixels(decodeDocument(encodeDocument(doc)))).toEqual(rgba)
})

test('unsupported modes, missing CMYK profile and mismatched ICC data never reach review', async () => {
  const rgb = workingProfile({ colorspace: 'srgb' }).data
  let reviewed = false
  const review = () => (reviewed = true)
  await expect(importPSD(merged(2, [[120]]), review)).rejects.toThrow('Unsupported PSD color mode')
  await expect(importPSD(merged(4, [[0], [0], [0], [255]]), review)).rejects.toThrow('CMYK printer profile')
  await expect(importPSD(merged(4, [[0], [0], [0], [255]], rgb), review)).rejects.toThrow('CMYK')
  await expect(importPSD(merged(1, [[255]], rgb), review)).rejects.toThrow('GRAY')
  await expect(importPSD(merged(9, [[100], [140], [170]], rgb), review)).rejects.toThrow('Lab')
  expect(reviewed).toBe(false)
})

test('CMYK PSD decodes inverse ink coverage and retains a fifth transparency channel independently of K', async () => {
  const k = [255, 128, 0]
  const alpha = [94, 201, 255]
  const paper = [255, 255, 255]
  const data = merged(4, [paper, paper, paper, k, alpha], neutralPrinter())
  const original = data.slice(0)
  const doc = await importPSD(data)
  expect(data).toEqual(original)
  const rgba = pixels(doc)
  expect(rgba.slice(0, 4)).toEqual([255, 255, 255, 94])
  expect(rgba.slice(8)).toEqual([0, 0, 0, 255])
  expect(rgba[7]).toBe(201)
  for (const v of rgba.slice(4, 7)) {
    expect(v).toBeGreaterThan(115)
    expect(v).toBeLessThan(124)
  }
  expect(doc.metadata.iccProfile!.name).toEqual(workingProfile({ colorspace: 'srgb' }).name)
  expect(pixels(decodeDocument(encodeDocument(doc)))).toEqual(rgba)
  const noAlpha = await importPSD(merged(4, [paper, paper, paper, k], neutralPrinter()))
  expect(pixels(noAlpha).filter((_, i) => i % 4 === 3)).toEqual([255, 255, 255])
})
