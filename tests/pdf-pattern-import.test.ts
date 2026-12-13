import { afterAll, beforeAll, expect, test } from 'bun:test'
import {
  Canvas,
  DOMMatrix as NativeDOMMatrix,
  ImageData as NativeImageData,
  Path2D as NativePath,
} from '@napi-rs/canvas'
import { clearCanvasPool } from '@/render/canvas-pool'
import { importPDF } from '@/io/pdf-import'
import { renderArtboardPixels } from '@/io/raster-export'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { getRasterData } from '@/store/raster-data'

const globals = {
  OffscreenCanvas: globalThis.OffscreenCanvas,
  DOMMatrix: globalThis.DOMMatrix,
  ImageData: globalThis.ImageData,
  Path2D: globalThis.Path2D,
}
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, {
    OffscreenCanvas: Canvas,
    DOMMatrix: NativeDOMMatrix,
    ImageData: NativeImageData,
    Path2D: NativePath,
  })
})
afterAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, globals)
})

function patternPDF(
  content: string,
  tile = '1 0 0 rg 0 0 6 9 re f 0 0 1 rg 6 0 6 3 re f',
  opts = '/PaintType 1 /Matrix [1 0 0 1 3 0]',
) {
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 54] /Resources << /ColorSpace << /RGBP [/Pattern /DeviceRGB] >> /Shading << /Axial 7 0 R >> /Pattern << /P 5 0 R /S 6 0 R >> >> /Contents 4 0 R >>',
    '<< /Length ' + content.length + ' >>\nstream\n' + content + '\nendstream',
    '<< /Type /Pattern /PatternType 1 /TilingType 1 ' +
      opts +
      ' /BBox [0 0 12 9] /XStep 12 /YStep 9 /Resources << >> /Length ' +
      tile.length +
      ' >>\nstream\n' +
      tile +
      '\nendstream',
    '<< /Type /Pattern /PatternType 2 /Shading 7 0 R /Matrix [1 0 0 1 6 0] >>',
    '<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 60 0] /Extend [true true] /Function << /FunctionType 2 /Domain [0 1] /C0 [0 0 1] /C1 [1 0 0] /N 1 >> >>',
  ]
  let source = '%PDF-1.7\n',
    xref = 'xref\n0 ' + (objects.length + 1) + '\n0000000000 65535 f \n'
  for (let i = 0; i < objects.length; i++) {
    xref += String(source.length).padStart(10, '0') + ' 00000 n \n'
    source += i + 1 + ' 0 obj\n' + objects[i] + '\nendobj\n'
  }
  return new TextEncoder().encode(
    source +
      xref +
      'trailer\n<< /Size ' +
      (objects.length + 1) +
      ' /Root 1 0 R >>\nstartxref\n' +
      source.length +
      '\n%%EOF\n',
  ).buffer as ArrayBuffer
}

const paths = '0 1 0 rg 0 0 72 54 re f q /Pattern cs /P scn 9 6 48 42 re 24 21 12 12 re f* Q 0 0 0 rg 60 6 6 42 re f'

test('PDF tiling fill keeps its translated repeat, even-odd boundary and neighboring shapes through .crow', async () => {
  const warnings: string[] = []
  const doc = await importPDF(patternPDF(paths), undefined, (items) => {
    warnings.push(...items)
    return true
  })
  expect(warnings.join(' ')).toContain('repeating image tiles')
  const board = decodeDocument(encodeDocument(doc)).artboards[0]!
  expect(board.layers.map((l) => l.type)).toEqual(['vector', 'fill', 'vector'])
  const fill = board.layers[1]!
  if (fill.type !== 'fill') throw Error('Missing repeat')
  expect(fill.fillType).toBe('pattern')
  expect(fill.mask).toMatchObject({ type: 'vector', paths: [{ fillRule: 'evenodd' }] })
  const image = getRasterData(fill.patternImageId!)!
  expect([image.width, image.height]).toEqual([16, 12])
  const pixels = renderArtboardPixels(board).getContext('2d')!
  expect(pixels.getImageData(0, 0, 96, 72).data).toEqual(
    renderArtboardPixels(doc.artboards[0]!).getContext('2d')!.getImageData(0, 0, 96, 72).data,
  )
  const pixel = (x: number, y: number) => Array.from(pixels.getImageData(x, y, 1, 1).data)
  expect(Array.from(image.data.slice((10 * image.width + 4) * 4, (10 * image.width + 5) * 4))).toEqual([255, 0, 0, 255])
  expect(pixel(24, 10)).toEqual([255, 0, 0, 255])
  expect(pixel(14, 10)).toEqual([0, 0, 255, 255])
  expect(pixel(14, 14)).toEqual([0, 255, 0, 255])
  expect(pixel(38, 33)).toEqual([0, 255, 0, 255])
  expect(pixel(84, 11)).toEqual([0, 0, 0, 255])
})

test('PDF uncolored tiles use the supplied base color', async () => {
  const doc = await importPDF(patternPDF('/RGBP cs 0.2 0.3 1 /P scn 0 0 72 54 re f', '0 0 6 9 re f', '/PaintType 2'))
  const board = doc.artboards[0]!
  expect(board.layers[0]).toMatchObject({ type: 'fill', fillType: 'pattern' })
  const pixels = renderArtboardPixels(board).getContext('2d')!
  expect(Array.from(pixels.getImageData(2, 2, 1, 1).data)).toEqual([51, 76, 255, 255])
  expect(Array.from(pixels.getImageData(11, 2, 1, 1).data)).toEqual([255, 255, 255, 255])
})

test('PDF rotated tiles keep orientation and review may reject image cells', async () => {
  const data = patternPDF(paths, undefined, '/PaintType 1 /Matrix [0 1 -1 0 6 0]')
  const doc = await importPDF(data)
  expect(doc.artboards[0]!.layers[1]).toMatchObject({ type: 'fill', patternRotation: -90 })
  await expect(importPDF(data, undefined, () => false)).rejects.toThrow('Import cancelled')
})

test('PDF shading pattern matrix positions native gradient stops', async () => {
  const doc = await importPDF(patternPDF('/Pattern cs /S scn 6 12 60 24 re f'))
  const board = decodeDocument(encodeDocument(doc)).artboards[0]!
  expect(board.layers[0]).toMatchObject({ type: 'vector', fill: { type: 'gradient', gradient: { type: 'linear' } } })
  const pixels = renderArtboardPixels(board).getContext('2d')!
  expect(pixels.getImageData(9, 40, 1, 1).data[2]).toBeGreaterThan(245)
  expect(pixels.getImageData(85, 40, 1, 1).data[0]).toBeGreaterThan(240)
})

test('PDF direct page shading under shear preserves color along transformed vertical lines', async () => {
  const doc = await importPDF(patternPDF('1 0 .5 1 0 0 cm /Axial sh'))
  const board = doc.artboards[0]!
  expect(board.layers[0]).toMatchObject({ type: 'vector', fill: { type: 'gradient', gradient: { type: 'linear' } } })
  const pixels = renderArtboardPixels(board).getContext('2d')!
  expect(pixels.getImageData(52, 20, 1, 1).data).toEqual(pixels.getImageData(32, 60, 1, 1).data)
})
