import { describe, test, expect, afterEach } from 'bun:test'
import { floodRegion, selectPaintArea, transformPaintArea, paintSelection } from '@/tools/paint-region'

function source() {
  const width = 17,
    height = 13,
    data = new Uint8ClampedArray(width * height * 4)
  for (let y = 2; y <= 10; y++) {
    for (let x = 2; x <= 14; x++) {
      if ((x === 8 && y === 2) || (x > 2 && x < 14 && y > 2 && y < 10)) continue
      data[(y * width + x) * 4 + 3] = 255
    }
  }
  return { width, height, data, colorSpace: 'srgb' } as ImageData
}
describe('Flat fill regions', () => {
  afterEach(() => selectPaintArea('', 0, 0, []))
  test('seals a one-pixel break and expands into ink while protecting the surrounding transparent pixels', () => {
    const img = source()
    const before = img.data.slice()
    expect(floodRegion(img, 6, 4, 10, 0, 0)[0]).toBe(255)
    const base = floodRegion(img, 6, 4, 10, 1, 0)
    expect(base[0]).toBe(0)
    expect(base[5 * 17 + 2]).toBe(0)
    const flat = floodRegion(img, 6, 4, 10, 1, 2)
    for (let y = 0; y < img.height; y++)
      for (let x = 0; x < img.width; x++) {
        expect(flat[y * 17 + x]).toBe(x >= 2 && x <= 14 && y >= 2 && y <= 10 ? 255 : 0)
      }
    expect(img.data).toEqual(before)
  })
  test('uses tolerance on premultiplied color and rejects out-of-bounds seeds', () => {
    const img = source()
    img.data[0] = 253
    img.data[7] = 6
    expect(floodRegion(img, 0, 0, 0, 0, 0)[1]).toBe(0)
    expect(floodRegion(img, 0, 0, 6, 0, 0)[1]).toBe(255)
    expect(floodRegion(img, -1, 2, 0, 0, 0).some(Boolean)).toBe(false)
  })
  test('lasso transforms are scoped to the artboard and raster size', () => {
    selectPaintArea('a', 10, 10, [
      { x: 1, y: 1 },
      { x: 5, y: 1 },
      { x: 5, y: 5 },
      { x: 1, y: 5 },
    ])
    const mask = paintSelection('a', 10, 10)!
    expect(mask[11]).toBe(255)
    expect(paintSelection('b', 10, 10)).toBeUndefined()
    expect(paintSelection('a', 11, 10)).toBeUndefined()
    transformPaintArea(3, 0, 0.5)
    expect(paintSelection('a', 10, 10)![11]).toBe(0)
    expect(paintSelection('a', 10, 10)![26]).toBe(255)
  })
})
