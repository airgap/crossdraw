import { afterAll, beforeAll, expect, test } from 'bun:test'
import { Canvas, ImageData as NativeImageData } from '@napi-rs/canvas'
import { readPsd } from 'ag-psd'
import { exportArtboardToPSD } from '@/io/psd-export'
import { importPSD } from '@/io/psd-import'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { renderArtboardCanvas } from '@/io/raster-export'
import { clearCanvasPool } from '@/render/canvas-pool'
import { storeRasterData } from '@/store/raster-data'
import type { DesignDocument, FilterLayer, ColorAdjustEffectParams } from '@/types'

const globals = { OffscreenCanvas: globalThis.OffscreenCanvas, ImageData: globalThis.ImageData }
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, { OffscreenCanvas: Canvas, ImageData: NativeImageData })
})
afterAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, globals)
})

const base = {
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal' as const,
  transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
}
const params: ColorAdjustEffectParams = {
  kind: 'color-adjust',
  adjustType: 'channel-mixer',
  inputCurves: {
    red: [
      [0, 0],
      [30, 120],
      [255, 255],
    ],
    blue: [
      [0, 255],
      [255, 0],
    ],
  },
  channelMatrix: { rr: 0, rg: 0, rb: 1, gr: 1, gg: 0, gb: 0, br: 0, bg: 1, bb: 0 },
  outputCurves: {
    green: [
      [0, 0],
      [120, 45],
      [255, 255],
    ],
  },
}
function fixture() {
  const id = crypto.randomUUID()
  storeRasterData(id, new ImageData(Uint8ClampedArray.of(30, 60, 100, 255), 1, 1))
  const mixer: FilterLayer = {
    ...base,
    type: 'filter',
    name: 'Channels',
    id: 'mix',
    filterParams: structuredClone(params),
  }
  const doc: DesignDocument = {
    id: 'art',
    metadata: { width: 1, height: 1, title: 'Channels', colorspace: 'srgb', author: '', created: '', modified: '' },
    assets: { colors: [], patterns: [], gradients: [] },
    artboards: [
      {
        name: 'Board',
        id: 'board',
        x: 0,
        y: 0,
        width: 1,
        height: 1,
        backgroundColor: 'transparent',
        layers: [
          { ...base, type: 'raster', name: 'Source', id: 'source', width: 1, height: 1, imageChunkId: id },
          mixer,
        ],
      },
    ],
  }
  return { doc, mixer }
}
async function pixel(doc: DesignDocument) {
  const image = await renderArtboardCanvas(doc.artboards[0]!)
  return [...image.getContext('2d')!.getImageData(0, 0, 1, 1).data]
}

test('a reviewed nonlinear mixer exports editable channel curves in application order and survives reopen', async () => {
  const { doc, mixer } = fixture()
  const expected = [155, 45, 60, 255]
  expect(await pixel(doc)).toEqual(expected)
  await expect(exportArtboardToPSD(doc)).rejects.toThrow('Review')
  let warnings: readonly string[] = []
  await expect(
    exportArtboardToPSD(doc, undefined, (w) => {
      warnings = w
      return false
    }),
  ).rejects.toMatchObject({ name: 'AbortError' })
  expect(warnings.join(' ')).toContain('Curves layers')
  const bytes = await exportArtboardToPSD(doc, undefined, () => true)
  expect(mixer.filterParams).toEqual(params)
  const layers = readPsd(bytes, {
    skipCompositeImageData: true,
    skipLayerImageData: true,
    skipThumbnail: true,
  }).children!
  expect(layers.map((l) => l.adjustment?.type)).toEqual([undefined, 'curves', 'channel mixer', 'curves'])
  expect(layers[1]!.adjustment).toMatchObject({
    channels: [
      [],
      [
        { input: 0, output: 0 },
        { input: 30, output: 120 },
        { input: 255, output: 255 },
      ],
      [],
      [
        { input: 0, output: 255 },
        { input: 255, output: 0 },
      ],
    ],
  })
  const doc2 = decodeDocument(encodeDocument(await importPSD(bytes)))
  const [source, input, matrix, output] = doc2.artboards[0]!.layers
  expect(source!.type).toBe('raster')
  expect(input).toMatchObject({ filterParams: { inputCurves: params.inputCurves } })
  expect(matrix).toMatchObject({ filterParams: { channelMatrix: params.channelMatrix } })
  expect(output).toMatchObject({ filterParams: { inputCurves: params.outputCurves } })
  expect(await pixel(doc2)).toEqual(expected)
  const again = await importPSD(await exportArtboardToPSD(doc2, undefined, () => true))
  expect(again.artboards[0]!.layers).toHaveLength(4)
  expect(await pixel(again)).toEqual(expected)
  output!.visible = false
  expect(await pixel(doc2)).toEqual([155, 120, 60, 255])
})
test('splitting is refused when the adjustment has an opacity, mask, clipping or non-normal blending', async () => {
  for (const overrides of [
    { opacity: 0.5 },
    { blendMode: 'screen' as const },
    { clipToBelow: true },
    {
      mask: { ...base, id: 'fill', type: 'fill' as const, name: 'White', fillType: 'solid' as const, color: '#ffffff' },
    },
  ]) {
    const { doc, mixer } = fixture()
    Object.assign(mixer, overrides)
    await expect(exportArtboardToPSD(doc, undefined, () => true)).rejects.toThrow('Splitting')
  }
})

test('only the merged RGB preview is white-matted for Photoshop readers', async () => {
  const { doc } = fixture()
  const board = doc.artboards[0]!
  board.layers.pop()
  const layer = board.layers[0]!
  layer.mask = {
    ...base,
    id: 'offset',
    type: 'raster',
    name: 'mask',
    width: 1,
    height: 1,
    imageChunkId: crypto.randomUUID(),
  }
  layer.maskType = 'alpha'
  layer.maskDefault = 255
  storeRasterData(layer.mask.imageChunkId, new ImageData(Uint8ClampedArray.of(85, 85, 85, 255), 1, 1))
  const bytes = await exportArtboardToPSD(doc)
  // The single-pixel PackBits rows each contain a literal run marker followed by its byte.
  expect([...new Uint8Array(bytes).slice(-8)]).toEqual([0, 180, 0, 190, 0, 203, 0, 85])
  const restored = await importPSD(bytes)
  expect(await pixel(restored)).toEqual([30, 60, 99, 85])
  restored.artboards[0]!.layers[0]!.mask!.visible = false
  expect(await pixel(restored)).toEqual([30, 60, 100, 255])
})

test('the extended guides resource is bounded and reports discarded guide styling', async () => {
  const { readLayoutResource } = await import('@/io/psd-resources')
  const guide = Uint8Array.of(0, 0, 0, 2, 0, 0, 2, 64, 0, 0, 2, 64, 0, 0, 0, 1, 0, 0, 0, 48, 1, 0, 255, 17, 25)
  const board = fixture().doc.artboards[0]!
  const warnings = new Set<string>()
  readLayoutResource(1092, guide, 1, 1, board, warnings)
  expect(board.guides).toEqual({ horizontal: [1.5], vertical: [] })
  expect([...warnings].join()).toContain('guide colors')
  guide[19] = 96
  expect(() => readLayoutResource(1092, guide, 1, 1, board, warnings)).toThrow('Conflicting PSD guide positions')
  guide[15] = 2
  expect(() => readLayoutResource(1092, guide, 1, 1, board, warnings)).toThrow('Invalid PSD guide count')
})
