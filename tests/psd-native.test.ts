import { afterAll, beforeAll, expect, test } from 'bun:test'
import { imageDataToBase64, smartObjectSource } from '@/layers/smart-object'
import { deleteRasterData, storeRasterData, getRasterData } from '@/store/raster-data'
import { Canvas, ImageData as NativeImageData, Path2D as NativePath } from '@napi-rs/canvas'
import { readPsd } from 'ag-psd'
import { clearCanvasPool } from '@/render/canvas-pool'
import { exportArtboardToPSD } from '@/io/psd-export'
import { importPSD } from '@/io/psd-import'
import { encodeDocument, decodeDocument, parseDocument } from '@/io/file-format'
import type { DesignDocument, Layer, TextLayer, VectorLayer } from '@/types'

const globals = {
  OffscreenCanvas: globalThis.OffscreenCanvas,
  ImageData: globalThis.ImageData,
  Path2D: globalThis.Path2D,
}
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, { OffscreenCanvas: Canvas, ImageData: NativeImageData, Path2D: NativePath })
})
afterAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, globals)
})
function drawing(...layers: Layer[]): DesignDocument {
  return {
    id: crypto.randomUUID(),
    metadata: { width: 128, height: 64, colorspace: 'srgb', title: 'Editable', created: '', modified: '', author: '' },
    artboards: [
      { id: 'board', name: 'Artboard', x: 0, y: 0, width: 128, height: 64, layers, backgroundColor: 'transparent' },
    ],
    assets: { gradients: [], colors: [], patterns: [] },
  }
}

const common = {
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal' as const,
  transform: { x: 4, y: 8, scaleX: 1, scaleY: 1, rotation: 0 },
}
const caption: TextLayer = {
  ...common,
  id: 'caption',
  name: 'Caption',
  type: 'text',
  fontFamily: 'Arial',
  fontSize: 16,
  fontStyle: 'italic',
  fontWeight: 'bold',
  textAlign: 'left',
  lineHeight: 1.25,
  letterSpacing: 1,
  color: '#ff6633',
  text: 'Chapter 壹\nPart 1',
}
const panel: VectorLayer = {
  ...common,
  id: 'panel',
  name: 'Frame',
  type: 'vector',
  paths: [
    {
      id: 'outline',
      closed: true,
      segments: [
        { type: 'move', x: 0, y: 0 },
        { type: 'line', x: 72, y: 0 },
        { type: 'cubic', x: 30, y: 48, cp1x: 72, cp1y: 24, cp2x: 70, cp2y: 48 },
        { type: 'close' },
      ],
    },
  ],
  fill: { type: 'solid', opacity: 1, color: '#1248ff' },
  stroke: {
    color: '#112233',
    width: 2,
    position: 'center',
    linecap: 'round',
    linejoin: 'round',
    miterLimit: 4,
    opacity: 1,
  },
}
const read = (bytes: ArrayBuffer) =>
  readPsd(bytes, { skipLayerImageData: true, skipCompositeImageData: true, skipThumbnail: true }).children!

test('type and stroked paths remain editable inside groups after PSD and .crow reopen', async () => {
  const src = drawing({ ...common, id: 'group', name: 'Page', type: 'group', children: [panel, caption] })
  const data = await exportArtboardToPSD(src)
  const original = data.slice(0)
  const [shape, text] = read(data)[0]!.children!
  expect(shape!.vectorFill).toEqual({ type: 'color', color: { r: 18, g: 72, b: 255 } })
  expect(shape!.vectorMask!.paths[0]!.knots).toHaveLength(3)
  expect(shape!.vectorStroke?.lineWidth).toEqual({ units: 'Pixels', value: 2 })
  expect(text!.text).toMatchObject({
    index: 0,
    text: caption.text,
    transform: [1, 0, 0, 1, 8, 32],
    style: { font: { name: 'Arial' }, fontSize: 16, leading: 20, fauxItalic: true, fauxBold: true },
  })
  await expect(importPSD(data, () => false)).rejects.toThrow('cancelled')
  const reopened = decodeDocument(encodeDocument(await importPSD(data)))
  const group = reopened.artboards[0]!.layers[0]!
  if (group.type !== 'group') throw Error('Lost group')
  const [frame, label] = group.children
  if (frame?.type !== 'vector' || label?.type !== 'text') throw Error('Expected editable native layers')
  expect(frame.stroke).toMatchObject(panel.stroke!)
  expect(frame.paths[0]!.segments[2]).toEqual({ type: 'cubic', x: 38, y: 64, cp1x: 80, cp1y: 40, cp2x: 78, cp2y: 64 })
  expect(label).toMatchObject({
    text: caption.text,
    fontFamily: 'Arial',
    color: '#ff6633',
    fontWeight: 'bold',
    fontStyle: 'italic',
    letterSpacing: 1,
    lineHeight: 1.25,
    transform: { x: 8, y: 16 },
  })
  label.text = 'Revised copy'
  frame.fill!.color = '#454545'
  const [newFrame, newLabel] = read(await exportArtboardToPSD(reopened))[0]!.children!
  expect(newLabel!.text!.text).toBe('Revised copy')
  expect(newFrame!.vectorFill).toEqual({ type: 'color', color: { r: 69, g: 69, b: 69 } })
  expect(data).toEqual(original)
})

test('box layout and character colors retain editable ranges and bounds', async () => {
  const data = await exportArtboardToPSD(
    drawing({
      ...caption,
      text: 'Type',
      textMode: 'area',
      textWidth: 92,
      textHeight: 41,
      characterStyles: [{ start: 1, end: 3, color: '#204060' }],
    }),
  )
  const restored = (await importPSD(data)).artboards[0]!.layers[0]!
  if (restored.type !== 'text') throw Error('Expected type layer')
  expect(restored).toMatchObject({ text: 'Type', textMode: 'area', textWidth: 92, textHeight: 41 })
  expect(restored.characterStyles).toContainEqual({ start: 1, end: 3, color: '#204060' })
})

test('unsupported vertical layout requires visible export review and malformed type aborts before import review', async () => {
  let report: readonly string[] = []
  await expect(
    exportArtboardToPSD(drawing({ ...caption, textOrientation: 'vertical' }), undefined, (w) => {
      report = w
      return false
    }),
  ).rejects.toThrow('cancelled')
  expect(report.join(' ')).toContain('pixel layers')
  const data = await exportArtboardToPSD(drawing(caption))
  const pos = Buffer.from(data).indexOf('8BIMTySh')
  expect(pos).toBeGreaterThan(0)
  new DataView(data).setUint16(pos + 12, 4)
  let reviewed = false
  await expect(importPSD(data, () => (reviewed = true))).rejects.toThrow('Invalid TySh version')
  expect(reviewed).toBe(false)
})

test('effects are editable descriptors and do not bake into the shape preview twice', async () => {
  const artwork: VectorLayer = {
    ...panel,
    effects: [
      {
        id: 'cast',
        type: 'drop-shadow',
        enabled: true,
        opacity: 1,
        params: { kind: 'shadow', color: '#123456', offsetX: 3, offsetY: 4, blurRadius: 5, opacity: 0.75, spread: 1 },
      },
      {
        id: 'light',
        type: 'outer-glow',
        enabled: true,
        opacity: 1,
        params: { kind: 'glow', color: '#00ffff', radius: 5, spread: 0, opacity: 0.5 },
      },
      {
        id: 'edge',
        type: 'edge-stroke',
        enabled: true,
        opacity: 0.6,
        params: { kind: 'edge-stroke', color: '#ff6633', size: 2, position: 'inside' },
      },
      {
        id: 'relief',
        type: 'bevel-emboss',
        enabled: false,
        opacity: 1,
        params: {
          kind: 'bevel-emboss',
          style: 'inner-bevel',
          depth: 125,
          direction: 'up',
          size: 4,
          soften: 1,
          angle: 105,
          altitude: 20,
          highlightMode: 'screen',
          highlightOpacity: 0.5,
          highlightColor: '#ffffff',
          shadowMode: 'multiply',
          shadowOpacity: 0.7,
          shadowColor: '#112233',
        },
      },
    ],
  }
  const output = await exportArtboardToPSD(drawing(artwork))
  expect(Buffer.from(output).includes('8BIMlfx2')).toBe(true)
  const channels = (bytes: ArrayBuffer) =>
    readPsd(bytes, { useRawData: true, skipCompositeImageData: true, skipThumbnail: true }).children![0]!.rawData!
      .channels
  expect(channels(output)).toEqual(channels(await exportArtboardToPSD(drawing(panel))))
  const parsed = read(output)[0]!
  expect(parsed.effects!.dropShadow![0]).toMatchObject({ distance: { value: 5, units: 'Pixels' }, opacity: 0.75 })
  expect(parsed.effects!.bevel).toMatchObject({ enabled: false, strength: 1.25, style: 'inner bevel' })
  const imported = decodeDocument(encodeDocument(await importPSD(output)))
  const effects = imported.artboards[0]!.layers[0]!.effects!
  expect(effects.map((e) => e.params.kind)).toEqual(['shadow', 'glow', 'edge-stroke', 'bevel-emboss'])
  const cast = effects[0]!.params
  if (cast.kind !== 'shadow') throw Error('Expected shadow')
  expect(cast.offsetX).toBeCloseTo(3)
  expect(cast.offsetY).toBeCloseTo(4)
  expect(effects[1]!.params).toEqual(artwork.effects![1]!.params)
  expect(effects[2]!.opacity).toBe(0.6)
  expect(effects[3]!.params).toEqual(artwork.effects![3]!.params)
  cast.opacity = 0.23
  expect(read(await exportArtboardToPSD(imported))[0]!.effects!.dropShadow![0]!.opacity).toBe(0.23)
})

test('PSD guides preserve signed 1/32 pixels and image slices retain named bounds', async () => {
  const doc = drawing(panel)
  const board = doc.artboards[0]!
  board.guides = { vertical: [-0.03125, 42], horizontal: [11.5] }
  board.slices = [{ id: 'region', name: 'Page 1', x: 5, y: 6, width: 77, height: 35, format: 'png', scale: 1 }]
  const data = await exportArtboardToPSD(doc)
  const result = decodeDocument(encodeDocument(await importPSD(data))).artboards[0]!
  expect(result.guides).toEqual(board.guides)
  expect(result.slices).toHaveLength(1)
  expect(result.slices![0]).toMatchObject({
    name: 'Page 1',
    x: 5,
    y: 6,
    width: 77,
    height: 35,
    format: 'png',
    scale: 1,
  })
  const offset = Buffer.from(data).indexOf(Buffer.from([56, 66, 73, 77, 4, 8]))
  expect(offset).toBeGreaterThan(0)
  new DataView(data).setUint32(offset + 24, 4)
  await expect(importPSD(data)).rejects.toThrow('Invalid PSD guide count')
})

test('placed copies preserve source pixels and placement without exposing the linked path', async () => {
  const image = new ImageData(Uint8ClampedArray.of(22, 33, 111, 255, 10, 200, 120, 92), 2, 1)
  const data = await exportArtboardToPSD(
    drawing({
      ...common,
      type: 'smart-object',
      sourceType: 'linked',
      linkedPath: '/private/local/source.png',
      cachedWidth: 2,
      cachedHeight: 1,
      name: 'Placed',
      id: 'placed',
      transform: { ...common.transform, scaleX: 2, scaleY: 3 },
      embeddedData: { format: 'png', data: imageDataToBase64(image), originalWidth: 2, originalHeight: 1 },
    }),
  )
  expect(Buffer.from(data).includes('/private')).toBe(false)
  const placed = read(data)[0]!.placedLayer!
  expect(placed.transform).toEqual([4, 8, 8, 8, 8, 11, 4, 11])
  const copy = (await importPSD(data)).artboards[0]!.layers[0]!
  if (copy.type !== 'smart-object') throw Error('Lost placed PNG')
  expect(copy.sourceType).toBe('embedded')
  expect(copy.transform).toMatchObject({ x: 4, y: 8, scaleX: 2, scaleY: 3 })
  expect(smartObjectSource(copy)!.data).toEqual(image.data)
})

test('embedded PSD projects keep their own raster chunks during export, cancellation and reimport', async () => {
  const image = new ImageData(Uint8ClampedArray.of(125, 60, 203, 255), 1, 1)
  const current = new ImageData(Uint8ClampedArray.of(240, 70, 2, 255), 1, 1)
  const imageChunkId = crypto.randomUUID()
  storeRasterData(imageChunkId, current)
  try {
    const inside = drawing(
      { ...common, type: 'raster', name: 'Inside', id: 'inside', imageChunkId, width: 1, height: 1 },
      caption,
    )
    const project = Buffer.from(encodeDocument(inside, () => image)).toString('base64')
    const cache = new ImageData(128, 64)
    const source = drawing({
      ...common,
      type: 'smart-object',
      sourceType: 'embedded',
      cachedWidth: 128,
      cachedHeight: 64,
      name: 'Project',
      id: 'placed',
      embeddedData: { format: 'psd', project, data: imageDataToBase64(cache), originalWidth: 128, originalHeight: 64 },
    })
    const data = await exportArtboardToPSD(source)
    expect(getRasterData(imageChunkId)).toBe(current)
    await expect(importPSD(data, () => false)).rejects.toThrow('cancelled')
    expect(getRasterData(imageChunkId)).toBe(current)
    const placed = (await importPSD(data)).artboards[0]!.layers[0]!
    if (placed.type !== 'smart-object' || !placed.embeddedData?.project) throw Error('Lost nested project')
    const nested = parseDocument(Uint8Array.from(Buffer.from(placed.embeddedData.project, 'base64')).buffer)
    const [ink, label] = nested.document.artboards[0]!.layers
    if (ink?.type !== 'raster') throw Error('Lost nested layer')
    expect(ink.imageChunkId).not.toBe(imageChunkId)
    expect(getRasterData(ink.imageChunkId)).toBeUndefined()
    expect([...nested.chunks[ink.imageChunkId]!.data]).toEqual([...image.data])
    expect(label).toMatchObject({ type: 'text', text: caption.text })
    expect(getRasterData(imageChunkId)).toBe(current)
  } finally {
    deleteRasterData(imageChunkId)
  }
})

test('a Display P3 source keeps original pixels while its smart preview uses the parent profile', async () => {
  const pixel = new ImageData(Uint8ClampedArray.of(203, 97, 83, 255), 1, 1)
  const inside = drawing({
    ...common,
    type: 'raster',
    name: 'Swatch',
    id: 'plate',
    imageChunkId: 'plate-rgb',
    width: 1,
    height: 1,
  })
  inside.metadata.colorspace = 'p3'
  const project = Buffer.from(encodeDocument(inside, () => pixel)).toString('base64')
  const cache = new ImageData(128, 64)
  const offset = (8 * 128 + 4) * 4
  for (const colorspace of ['srgb', 'p3'] as const) {
    // Relative colorimetric reference from ImageCms.
    const expected = colorspace === 'srgb' ? [218, 89, 77, 255] : [...pixel.data]
    cache.data.set(expected, offset)
    const doc = drawing({
      ...common,
      type: 'smart-object',
      sourceType: 'embedded',
      cachedWidth: 128,
      cachedHeight: 64,
      name: 'Swatches',
      id: 'placed',
      embeddedData: { format: 'psd', project, data: imageDataToBase64(cache), originalWidth: 128, originalHeight: 64 },
    })
    doc.metadata.colorspace = colorspace
    const copy = await importPSD(await exportArtboardToPSD(doc))
    const placed = copy.artboards[0]!.layers[0]!
    if (placed.type !== 'smart-object' || !placed.embeddedData?.project) throw Error('Lost embedded project')
    expect([...smartObjectSource(placed)!.data.slice(offset, offset + 4)]).toEqual(expected)
    const nested = parseDocument(Uint8Array.from(Buffer.from(placed.embeddedData.project, 'base64')).buffer)
    const layer = nested.document.artboards[0]!.layers[0]!
    if (layer.type !== 'raster') throw Error('Lost source plate')
    expect(nested.document.metadata.iccProfile?.name).toBe('Display P3')
    expect([...nested.chunks[layer.imageChunkId]!.data]).toEqual([...pixel.data])
  }
})
