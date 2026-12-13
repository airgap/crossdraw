import { expect, test } from 'bun:test'
import { workingProfile } from '@/io/rgb-profile'
import { encodeTIFF } from '@/io/tiff-encoder'
import { readTIFF } from '@/io/tiff-import'

// A two-point ICC v2 LUT avoids depending on a particular OS or a licensed press profile.
// Its neutral axis runs from paper Lab(100,0,0) to black Lab(0,0,0) as K increases.
function neutralPrinter() {
  const tag = 144
  const data = new Uint8Array(tag + 48 + 4 * 256 + 16 * 3 + 3 * 256)
  const view = new DataView(data.buffer)
  const ascii = (at: number, text: string) => data.set(new TextEncoder().encode(text), at)
  view.setUint32(0, data.length)
  view.setUint32(8, 0x02100000)
  ascii(12, 'prtrCMYKLab ')
  ascii(36, 'acsp')
  view.setUint32(128, 1)
  ascii(132, 'A2B0')
  view.setUint32(136, tag)
  view.setUint32(140, data.length - tag)
  ascii(tag, 'mft1')
  data.set([4, 3, 2], tag + 8)
  for (const offset of [12, 28, 44]) view.setUint32(tag + offset, 65536)
  const ramp = Uint8Array.from({ length: 256 }, (_, i) => i)
  let offset = tag + 48
  for (let i = 0; i < 4; i++, offset += 256) data.set(ramp, offset)
  for (let i = 0; i < 16; i++, offset += 3) data.set([i % 2 ? 0 : 255, 128, 128], offset)
  for (let i = 0; i < 3; i++, offset += 256) data.set(ramp, offset)
  return data
}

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
