import { afterAll, beforeAll, expect, test } from 'bun:test'
import {
  Canvas,
  DOMMatrix as NativeDOMMatrix,
  ImageData as NativeImageData,
  Path2D as NativePath,
} from '@napi-rs/canvas'
import { __testInjectFontSource } from '@/fonts/loader'
import { exportSVGWithFonts } from '@/io/export-fonts'
import { embedPNGProfile, extractICCFromPNG } from '@/io/icc-profile'
import { exportArtboardToPDF } from '@/io/pdf-export'
import { importPDF, selectPDFPages } from '@/io/pdf-import'
import { workingProfile } from '@/io/rgb-profile'
import { encodeTIFF } from '@/io/tiff-encoder'
import { readTIFF } from '@/io/tiff-import'
import { getRasterData, storeRasterData } from '@/store/raster-data'
import type { DesignDocument, Layer } from '@/types'

const globals = {
  OffscreenCanvas: globalThis.OffscreenCanvas,
  DOMMatrix: globalThis.DOMMatrix,
  ImageData: globalThis.ImageData,
  Path2D: globalThis.Path2D,
}
beforeAll(() => {
  Object.assign(globalThis, {
    OffscreenCanvas: Canvas,
    DOMMatrix: NativeDOMMatrix,
    ImageData: NativeImageData,
    Path2D: NativePath,
  })
})
afterAll(() => {
  Object.assign(globalThis, globals)
})

test('ICC assignment survives PNG and TIFF for each RGB working space', async () => {
  const sample = new ImageData(new Uint8ClampedArray([100, 25, 5, 255, 50, 50, 25, 128]), 2, 1)
  const canvas = new Canvas(2, 1)
  const source = new Blob([new Uint8Array(canvas.toBuffer('image/png'))], { type: 'image/png' })
  for (const colorspace of ['srgb', 'adobe-rgb', 'p3'] as const) {
    const profile = workingProfile({ colorspace })
    const png = await embedPNGProfile(source, profile)
    const embedded = extractICCFromPNG(new Uint8Array(await png.arrayBuffer()))!
    expect(embedded.data).toEqual(profile.data)
    expect(embedded.name).toEqual(profile.name)
    const tif = readTIFF(encodeTIFF(sample, profile.data).buffer as ArrayBuffer)
    expect(tif.iccProfile!.data).toEqual(profile.data)
    expect(tif.imageData.data).toEqual(sample.data)
  }
})

test('PDF page selection preserves chosen order and refuses invalid ranges', () => {
  expect(selectPDFPages('3, 1-2, 1', 3)).toEqual([3, 1, 2])
  for (const spec of ['', '0', '2-1', '1,4', 'x']) expect(() => selectPDFPages(spec, 3)).toThrow()
})

function props(x: number, y: number) {
  return {
    id: crypto.randomUUID(),
    name: 'Layer',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal' as const,
    transform: { x, y, scaleX: 1, scaleY: 1, rotation: 0 },
  }
}

test('two-page PDF preserves vector path, subset text, image alpha, RGB profile and gradient', async () => {
  const font = await Bun.file('node_modules/pdfjs-dist/standard_fonts/LiberationSans-Regular.ttf').arrayBuffer()
  __testInjectFontSource('Interchange Sans', 'fixture:interchange', font)
  const pixels = new ImageData(new Uint8ClampedArray([0, 0, 255, 255, 0, 255, 0, 128]), 2, 1)
  const imageChunkId = crypto.randomUUID()
  storeRasterData(imageChunkId, pixels)
  const shape: Layer = {
    ...props(5, 5),
    type: 'vector',
    paths: [
      {
        id: 'triangle',
        segments: [
          { type: 'move', x: 0, y: 0 },
          { type: 'line', x: 40, y: 0 },
          { type: 'line', x: 40, y: 20 },
          { type: 'close' },
        ],
        closed: true,
      },
    ],
    fill: { type: 'solid', color: '#ff0000', opacity: 1 },
    stroke: null,
  }
  const layers: Layer[] = [
    shape,
    {
      ...props(5, 30),
      type: 'text',
      text: 'Test PDF',
      fontFamily: 'Interchange Sans',
      fontWeight: 'normal',
      fontStyle: 'normal',
      lineHeight: 1.2,
      textAlign: 'left',
      fontSize: 10,
      letterSpacing: 0,
      color: '#002255',
    },
    { ...props(5, 55), type: 'raster', imageChunkId, width: 2, height: 1 },
  ]
  const gradient: Layer = {
    ...shape,
    fill: {
      type: 'gradient',
      opacity: 1,
      gradient: {
        id: 'gradient',
        name: 'Colors',
        type: 'linear',
        x: 0.5,
        y: 0.5,
        angle: 0,
        stops: [
          { offset: 0, color: '#ff0000', opacity: 1 },
          { offset: 1, color: '#0000ff', opacity: 1 },
        ],
        dithering: { enabled: false, algorithm: 'none', seed: 0, strength: 0 },
      },
    },
  }
  const board = {
    id: 'first',
    name: 'First',
    width: 100,
    height: 80,
    x: 0,
    y: 0,
    layers,
    backgroundColor: 'transparent',
  }
  const doc: DesignDocument = {
    id: 'test',
    metadata: {
      title: 'Interchange',
      author: '',
      created: '',
      modified: '',
      colorspace: 'srgb',
      width: 100,
      height: 80,
    },
    artboards: [board, { ...board, id: 'last', layers: [gradient] }],
    assets: { colors: [], patterns: [], gradients: [] },
  }
  const blob = await exportArtboardToPDF(doc, undefined, { allArtboards: true, embedICC: true })
  const raw = await blob.text()
  expect(raw).toContain('/DefaultRGB [ /ICCBased')
  expect(raw).toMatch(/\/BaseFont \/[A-Z]{6}\+LiberationSans/)
  expect(raw).toContain('/FontFile2 ')
  expect(raw).toContain('/ShadingType 2')
  const restored = await importPDF(await blob.arrayBuffer())
  expect(restored.artboards).toHaveLength(2)
  const [vector, text, raster] = restored.artboards[0]!.layers
  expect(vector).toMatchObject({ type: 'vector', fill: { color: '#ff0000' } })
  expect(text).toMatchObject({ type: 'text', text: 'Test PDF', fontFamily: 'Liberation Sans', fontSize: 10 })
  expect(raster).toMatchObject({ type: 'raster', transform: { x: 5, y: 55 } })
  if (raster?.type !== 'raster') throw new Error('Missing raster')
  expect(getRasterData(raster.imageChunkId)!.data).toEqual(pixels.data)
  expect(restored.artboards[1]!.layers[0]).toMatchObject({
    type: 'vector',
    fill: { type: 'gradient', gradient: { type: 'linear' } },
  })
  const svg = await exportSVGWithFonts(doc, 'first', 'embed')
  expect(svg).toContain('@font-face')
  expect(svg).toContain('font/ttf;base64,')
  const outline = await exportSVGWithFonts(doc, 'first', 'outline')
  expect(outline).not.toContain('<text')
  expect(outline.match(/<path/g)!.length).toBeGreaterThan(1)
})
