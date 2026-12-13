import { expect, test } from 'bun:test'
import { workingProfile } from '@/io/rgb-profile'
import { encodeTIFF } from '@/io/tiff-encoder'
import { readTIFF } from '@/io/tiff-import'
import { neutralPrinter } from './fixtures/neutral-printer'

test('separated TIFF converts through its own printer profile and treats K as ink', async () => {
  const inks = new Uint8Array([0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 0, 255])
  const file = encodeTIFF({ width: 3, height: 1, inks }, neutralPrinter(), 600)
  const original = file.slice()
  const { imageData, iccProfile, dpi } = await readTIFF(file.buffer as ArrayBuffer)
  expect(file).toEqual(original)
  expect(dpi).toBe(600)
  expect(iccProfile!.name).toBe(workingProfile({ colorspace: 'srgb' }).name)
  expect([...imageData.data.slice(0, 4)]).toEqual([255, 255, 255, 255])
  expect([...imageData.data.slice(8, 12)]).toEqual([0, 0, 0, 255])
  expect(imageData.data[7]).toBe(255)
  for (const channel of imageData.data.slice(4, 7)) {
    expect(channel).toBeGreaterThan(115)
    expect(channel).toBeLessThan(124)
  }
})

test('separated TIFF rejects unprofiled inks, RGB profiles and non-CMYK ink sets', async () => {
  const sample = { width: 1, height: 1, inks: new Uint8Array(4) }
  const file = encodeTIFF(sample, neutralPrinter())
  const tag = (id: number) => {
    const view = new DataView(file.buffer)
    for (let offset = 10; offset < 10 + 12 * view.getUint16(8, true); offset += 12)
      if (view.getUint16(offset, true) === id) return offset
    throw new Error('Missing test tag ' + id)
  }
  const missing = file.slice()
  new DataView(missing.buffer).setUint16(tag(34675), 65534, true)
  await expect(readTIFF(missing.buffer)).rejects.toThrow('CMYK printer profile')
  const rgb = encodeTIFF(sample, workingProfile({ colorspace: 'srgb' }).data)
  await expect(readTIFF(rgb.buffer as ArrayBuffer)).rejects.toThrow('CMYK')
  new DataView(file.buffer).setUint16(tag(332) + 8, 2, true)
  await expect(readTIFF(file.buffer as ArrayBuffer)).rejects.toThrow('CMYK')
})

test('RGBA TIFF cannot assign a CMYK printer profile to RGB channels', async () => {
  const file = encodeTIFF(new ImageData(1, 1), neutralPrinter())
  await expect(readTIFF(file.buffer as ArrayBuffer)).rejects.toThrow('RGB ICC profile')
})
