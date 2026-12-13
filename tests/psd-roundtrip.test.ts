import { afterAll, beforeAll, describe, expect, test } from 'bun:test'
import { Canvas, Path2D as NativePath, ImageData as NativeImageData } from '@napi-rs/canvas'
import { clearCanvasPool } from '@/render/canvas-pool'
import { defaultSelectiveColorParams } from '@/filters/selective-color'
import { zlibSync } from 'fflate'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import { exportArtboardToPSD } from '@/io/psd-export'
import { importPSD } from '@/io/psd-import'
import { renderArtboardCanvas } from '@/io/raster-export'
import { deleteRasterData, getRasterData, storeRasterData } from '@/store/raster-data'
import type { DesignDocument, FilterLayer, GroupLayer, Layer, RasterLayer } from '@/types'

const globals = {
  Path2D: globalThis.Path2D,
  OffscreenCanvas: globalThis.OffscreenCanvas,
  ImageData: globalThis.ImageData,
}
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, { Path2D: NativePath, OffscreenCanvas: Canvas, ImageData: NativeImageData })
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

describe('editable PSD adjustments', () => {
  test('individually preserve render, parameters, RGB profile and print resolution across PSD and cold .crow reopen', async () => {
    const source = [30, 130, 230, 255, 60, 160, 210, 255, 70, 80, 90, 255]
    const layers: Layer[] = [
      {
        ...base('vibA'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: 80 },
      },
      {
        ...base('vibA'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: -40 },
      },
      {
        ...base('vibA'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: 21, vibranceSaturation: -4 },
      },
      {
        ...base('mixr'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'channel-mixer', channelGray: [-0.1, 0.95, 0.15] },
      },
      {
        ...base('blwh'),
        type: 'filter',
        filterParams: {
          kind: 'black-white',
          reds: -40,
          yellows: 235,
          greens: 144,
          cyans: -68,
          blues: -3,
          magentas: -107,
          tintColor: '#389dd7',
        },
      },
      { ...base('expA'), type: 'filter', filterParams: { kind: 'exposure', exposure: -1, offset: 0.125, gamma: 1.25 } },
      { ...base('brit'), type: 'filter', filterParams: { kind: 'brightness-contrast', brightness: 13, contrast: -10 } },
      {
        ...base('blwh'),
        type: 'filter',
        filterParams: { kind: 'black-white', reds: 10, yellows: -5, greens: 15, cyans: 75, blues: 12, magentas: 28 },
      },
      {
        ...base('phfl'),
        type: 'filter',
        filterParams: { kind: 'photo-filter', color: '#fa770c', density: 45, preserveLuminosity: true },
      },
      {
        ...base('grdm'),
        type: 'filter',
        filterParams: { kind: 'gradient-map', color: '#336699', endColor: '#aabbcc' },
      },
      {
        ...base('selc'),
        type: 'filter',
        filterParams: {
          kind: 'selective-color',
          method: 'absolute',
          ...defaultSelectiveColorParams(),
          cyans: { cyan: -46, magenta: 10, yellow: 0, black: 25 },
        },
      },
      {
        ...base('clrL'),
        type: 'filter',
        filterParams: {
          kind: 'lut',
          size: 2,
          lutData: [0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0, 0, 0, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1],
        },
      },
      { ...base('nvrt'), type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'invert' } },
      { ...base('post'), type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'posterize', levels: 8 } },
      {
        ...base('thrs'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'threshold', thresholdValue: 130 },
      },
      {
        ...base('mixr'),
        type: 'filter',
        filterParams: {
          kind: 'color-adjust',
          adjustType: 'channel-mixer',
          channelMatrix: { rr: 0, rg: -0.15, rb: 1.15, gr: 0, gg: 1, gb: 0, br: 1, bg: 0, bb: 0 },
        },
      },
      {
        ...base('hue2'),
        type: 'adjustment',
        adjustmentType: 'hue-sat',
        params: { hue: -135, saturation: 45, lightness: -12 },
      },
      {
        ...base('curv'),
        type: 'adjustment',
        adjustmentType: 'curves',
        params: {
          points: [
            [0, 20],
            [90, 160],
            [255, 240],
          ],
        },
      },
    ]
    for (const adjustment of layers) {
      const doc = documentWith(bitmap('Source', source), adjustment)
      doc.metadata.dpi = 300
      doc.metadata.colorspace = 'adobe-rgb'
      const expected = await pixels(doc)
      expect(expected).not.toEqual(source)
      const bytes = await exportArtboardToPSD(doc)
      expect(new TextDecoder().decode(bytes)).toContain('8BIM' + adjustment.name)
      const imported = await importPSD(bytes)
      expect(imported.metadata.dpi).toBe(300)
      expect(imported.metadata.iccProfile?.name).toContain('Adobe')
      const crow = encodeDocument(imported)
      deleteRasterData((imported.artboards[0]!.layers[0] as RasterLayer).imageChunkId)
      const reopened = decodeDocument(crow)
      expect(await pixels(reopened)).toEqual(expected)
      const restored = reopened.artboards[0]!.layers[1]!
      if (adjustment.type === 'filter')
        expect(restored).toMatchObject({ type: 'filter', filterParams: adjustment.filterParams })
      else if (adjustment.type === 'adjustment')
        expect(restored).toMatchObject({
          type: 'adjustment',
          adjustmentType: adjustment.adjustmentType,
          params: adjustment.params,
        })
      restored.visible = false
      expect(await pixels(reopened)).toEqual(source)
      restored.visible = true
      const again = await importPSD(await exportArtboardToPSD(reopened))
      expect(await pixels(again)).toEqual(expected)
      expect(again.metadata.iccProfile?.data).toEqual(imported.metadata.iccProfile!.data!)
    }
  })

  test('invert honors a pixel mask and remains editable on the returned PSD layer', async () => {
    const doc = documentWith(bitmap('Source', [20, 110, 210, 255, 60, 70, 80, 255, 90, 100, 110, 255]), {
      ...base('Invert'),
      type: 'filter',
      filterParams: { kind: 'color-adjust', adjustType: 'invert' },
      maskType: 'alpha',
      mask: bitmap('mask', [255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255]),
    })
    const imported = await importPSD(await exportArtboardToPSD(doc))
    expect(await pixels(imported)).toEqual([235, 145, 45, 255, 60, 70, 80, 255, 90, 100, 110, 255])
    const filter = imported.artboards[0]!.layers[1]!
    if (filter.type !== 'filter') throw new Error('Expected an editable filter')
    filter.filterParams = { kind: 'color-adjust', adjustType: 'threshold', thresholdValue: 150 }
    const edited = await importPSD(await exportArtboardToPSD(imported))
    expect(await pixels(edited)).toEqual([0, 0, 0, 255, 60, 70, 80, 255, 90, 100, 110, 255])
  })

  test('vibrance percentages are normalized before the pixel transform', async () => {
    const doc = documentWith(bitmap('Base', [100, 80, 60, 255]), {
      ...base('Vibrance'),
      type: 'filter',
      filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: 50 },
    })
    // Saturation is 40%, so the expected shift is 0.5 × 0.6 × 20 on either side of the mean.
    expect((await pixels(doc)).slice(0, 4)).toEqual([106, 80, 54, 255])
    expect((await pixels(await importPSD(await exportArtboardToPSD(doc)))).slice(0, 4)).toEqual([106, 80, 54, 255])
  })

  test('combined vibrance, tint and monochrome controls alter the intended channels', async () => {
    const layer: FilterLayer = {
      ...base('Adjust'),
      type: 'filter',
      filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: 50, vibranceSaturation: -100 },
    }
    const doc = documentWith(bitmap('Base', [100, 80, 60, 255, 128, 128, 128, 255, 0, 0, 0, 255]), layer)
    expect((await pixels(doc)).slice(0, 4)).toEqual([80, 80, 80, 255])
    layer.filterParams = { kind: 'color-adjust', adjustType: 'channel-mixer', channelGray: [0, 0, 1] }
    expect((await pixels(doc)).slice(0, 4)).toEqual([60, 60, 60, 255])
    layer.filterParams = {
      kind: 'black-white',
      reds: 0,
      yellows: 0,
      greens: 0,
      cyans: 0,
      blues: 0,
      magentas: 0,
      tintColor: '#ff0000',
    }
    expect((await pixels(doc)).slice(4)).toEqual([255, 1, 1, 255, 0, 0, 0, 255])
  })

  test('refuses unsupported, lossy or unrepresentable export settings before rendering', async () => {
    const layers: Layer[] = [
      {
        ...base('Invalid'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'posterize', levels: 300 },
      },
      {
        ...base('Mixer input curve'),
        type: 'filter',
        filterParams: {
          kind: 'color-adjust',
          adjustType: 'channel-mixer',
          inputCurves: {
            red: [
              [0, 0],
              [100, 170],
              [255, 255],
            ],
          },
        },
      },
      {
        ...base('Mixer output curve'),
        type: 'filter',
        filterParams: {
          kind: 'color-adjust',
          adjustType: 'channel-mixer',
          outputCurves: {
            blue: [
              [0, 0],
              [100, 170],
              [255, 255],
            ],
          },
        },
      },
      {
        ...base('Invalid gray coefficients'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'channel-mixer', channelGray: [0, 0, 2.1] },
      },
      {
        ...base('Invalid saturation'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceSaturation: -120 },
      },
      {
        ...base('Fractional mixer'),
        type: 'filter',
        filterParams: {
          kind: 'color-adjust',
          adjustType: 'channel-mixer',
          channelMatrix: { rr: 0.125, rg: 0, rb: 0, gr: 0, gg: 1, gb: 0, br: 0, bg: 0, bb: 1 },
        },
      },
      {
        ...base('Range'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'invert' },
        rangeMask: { type: 'hue-range', centerHue: 180, range: 30, feather: 10 },
      },
      {
        ...base('Curves'),
        type: 'filter',
        filterParams: {
          kind: 'curves',
          points: [
            [0, 0],
            [0, 220],
            [255, 255],
          ],
        },
      },
      {
        ...base('HSL'),
        type: 'adjustment',
        adjustmentType: 'hue-sat',
        params: { hue: NaN, saturation: 0, lightness: 0 },
      },
      {
        ...base('Unsupported'),
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'vibrance', vibranceAmount: 101 },
      },
    ]
    for (const layer of layers) await expect(exportArtboardToPSD(documentWith(layer))).rejects.toThrow(layer.name)
    const doc = documentWith({
      ...base('Posterize'),
      type: 'filter',
      filterParams: { kind: 'color-adjust', adjustType: 'posterize', levels: 5 },
    })
    let warnings: readonly string[] = []
    await expect(
      exportArtboardToPSD(doc, undefined, (w) => {
        warnings = w
        return false
      }),
    ).rejects.toMatchObject({ name: 'AbortError' })
    expect(warnings.join(' ')).toContain('Posterize')
    doc.metadata.dpi = 65536
    await expect(exportArtboardToPSD(doc)).rejects.toThrow('resolution')
    doc.metadata.dpi = 300
    doc.metadata.iccProfile = { name: 'invalid', data: new Uint8Array(128) }
    await expect(exportArtboardToPSD(doc)).rejects.toThrow('RGB profile')
  })
})

test('a translated single vector mask stays editable, including closing cubic handles and disabled state', async () => {
  const source = new Array(4).fill([240, 150, 65, 255]).flat()
  const child = bitmap('Child', source)
  child.maskType = 'vector'
  child.mask = {
    ...base('Path'),
    type: 'vector',
    fill: null,
    stroke: null,
    paths: [
      {
        id: 'path',
        closed: true,
        fillRule: 'evenodd',
        segments: [
          { type: 'move', x: -1, y: 0 },
          { type: 'line', x: 1, y: 0 },
          { type: 'line', x: 1, y: 1 },
          { type: 'line', x: -1, y: 1 },
          { type: 'cubic', x: -1, y: 0, cp1x: -1.5, cp1y: 0.75, cp2x: -1.5, cp2y: 0.25 },
          { type: 'close' },
        ],
      },
    ],
  }
  const group: GroupLayer = { ...base('Translated'), type: 'group', children: [child] }
  group.transform.x = 1
  const doc = documentWith(group)
  doc.artboards[0]!.width = 4
  const before = await pixels(doc)
  expect(before).toEqual([0, 0, 0, 0, 240, 150, 65, 255, 0, 0, 0, 0, 0, 0, 0, 0])
  const bytes = await exportArtboardToPSD(doc)
  expect(new TextDecoder().decode(bytes)).toContain('8BIMvmsk')
  const reopened = decodeDocument(encodeDocument(await importPSD(bytes)))
  expect(await pixels(reopened)).toEqual(before)
  const layer = (reopened.artboards[0]!.layers[0] as GroupLayer).children[0]!
  expect(layer.maskType).toBe('vector')
  const mask = layer.mask!
  if (mask.type !== 'vector') throw new Error('Expected an editable vector mask')
  expect(mask.paths[0]!.segments[4]).toEqual({
    type: 'cubic',
    x: 0,
    y: 0,
    cp1x: -0.5,
    cp1y: 0.75,
    cp2x: -0.5,
    cp2y: 0.25,
  })
  mask.visible = false
  const disabled = await importPSD(await exportArtboardToPSD(reopened))
  expect(await pixels(disabled)).toEqual([0, 0, 0, 0, ...source.slice(0, 12)])
  mask.visible = true
  mask.transform.x = 1
  expect(await pixels(await importPSD(await exportArtboardToPSD(reopened)))).toEqual(await pixels(reopened))
  mask.paths.push({ ...mask.paths[0]!, id: 'second' })
  await expect(exportArtboardToPSD(reopened)).rejects.toThrow('compound mask')
})

test('rejects damaged embedded RGB profile lengths and tag offsets before import or export', async () => {
  const doc = documentWith(bitmap('Source', [12, 34, 56, 255]))
  const original = await exportArtboardToPSD(doc)
  const bytes = new Uint8Array(original)
  const start =
    bytes.findIndex((_, i) => bytes[i] === 97 && bytes[i + 1] === 99 && bytes[i + 2] === 115 && bytes[i + 3] === 112) -
    36
  expect(start).toBeGreaterThan(26)
  for (const offset of [0, 128, 136, 140]) {
    const damaged = original.slice(0)
    new DataView(damaged).setUint32(start + offset, 0xffffffff)
    await expect(importPSD(damaged, () => true)).rejects.toThrow('Invalid RGB profile')
  }
  const profile = (await importPSD(original)).metadata.iccProfile!
  profile.data![16] = 0x43
  doc.metadata.iccProfile = profile
  await expect(exportArtboardToPSD(doc)).rejects.toThrow('Invalid RGB profile')
})
