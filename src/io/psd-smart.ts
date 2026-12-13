import { convertPreview, workingProfile } from '@/io/rgb-profile'
import { extractICCFromPNG, embedPNGProfile } from '@/io/icc-profile'
import JpegEmbedder from 'pdf-lib/es/core/embedders/JpegEmbedder'
import { PNG } from 'pdf-lib/es/utils/png'
import type { LinkedFile, PlacedLayer } from 'ag-psd'
import { parseDocument, encodeDocument } from '@/io/file-format'
import { decodeSource, encodeSource, imageDataToBase64, smartObjectSource } from '@/layers/smart-object'
import { imageDataToBase64PNG } from '@/io/svg-export'
import { deleteRasterData, storeRasterData, restoreRasterChunks, type RasterChunks } from '@/store/raster-data'
import { renderArtboardCanvas } from '@/io/raster-export'
import type { Layer, SmartObjectLayer, DesignDocument } from '@/types'

async function exportProject(project: string, write: (doc: DesignDocument) => Promise<ArrayBuffer>) {
  // parseDocument leaves history, source handles and active artwork untouched. Chunk IDs
  // in a placed copy may collide with its parent, including those of masks and patterns.
  const { document, chunks } = parseDocument(decodeSource(project).buffer)
  if (document.artboards.length !== 1) throw Error('A placed PSD must have one artboard')
  const board = document.artboards[0]!
  if (board.width * board.height > 16 * 1024 * 1024) throw Error('Oversized embedded PSD artboard')
  const temp: RasterChunks = Object.create(null)
  const ids = new Map<string, string>()
  function remap(id: string) {
    if (!chunks[id]) throw Error('Missing embedded PSD pixels')
    if (!ids.has(id)) {
      const fresh = crypto.randomUUID()
      temp[fresh] = chunks[id]!
      ids.set(id, fresh)
    }
    return ids.get(id)!
  }
  function visit(layer: Layer) {
    if (layer.type === 'raster') {
      layer.imageChunkId = remap(layer.imageChunkId)
      if (layer.meshWarp) layer.meshWarp.sourceChunkId = remap(layer.meshWarp.sourceChunkId)
    }
    if (layer.type === 'fill' && layer.patternImageId) layer.patternImageId = remap(layer.patternImageId)
    if (layer.type === 'group') layer.children.forEach(visit)
    if (layer.mask) visit(layer.mask)
  }
  board.layers.forEach(visit)
  document.assets.patterns.forEach((p) => {
    if (p.imageChunkId) p.imageChunkId = remap(p.imageChunkId)
  })
  try {
    restoreRasterChunks(temp)
    return new Uint8Array(await write(document))
  } finally {
    for (const id of ids.values()) deleteRasterData(id)
  }
}

export async function exportPlaced(
  layer: SmartObjectLayer,
  x: number,
  y: number,
  files: LinkedFile[],
  profile: ReturnType<typeof workingProfile>,
  write: (doc: DesignDocument) => Promise<ArrayBuffer>,
) {
  const source = smartObjectSource(layer)
  if (!source) throw Error('Missing smart object pixels')
  const { width, height } = source
  const project = layer.embeddedData!.project
  let data: Uint8Array
  if (project) data = await exportProject(project, write)
  else {
    const bytes = decodeSource(imageDataToBase64PNG(source, width, height).split(',')[1]!)
    const png = await embedPNGProfile(new Blob([bytes]), profile)
    data = new Uint8Array(await png.arrayBuffer())
  }
  if (data.length > 64 * 1024 * 1024) throw Error('Oversized embedded PSD source')
  const id = crypto.randomUUID()
  // Keep only the embedded copy. A local file path must never be written into the exchanged document.
  files.push({ id, data, type: project ? '8BPS' : 'PNG ', name: 'Artwork.' + (project ? 'psd' : 'png') })
  const right = x + width * layer.transform.scaleX,
    bottom = y + height * layer.transform.scaleY
  const placedLayer: PlacedLayer = {
    id,
    placed: crypto.randomUUID(),
    type: 'raster',
    width,
    height,
    transform: [x, y, right, y, right, bottom, x, bottom],
  }
  return placedLayer
}

export async function importPlaced(
  placed: PlacedLayer,
  data: Uint8Array,
  budget: { bytes: number },
  parent: Uint8Array,
  read: (buf: ArrayBuffer, pending: Map<string, ImageData>) => Promise<DesignDocument>,
) {
  const { transform: t, warp } = placed
  if (
    placed.external ||
    placed.filter ||
    placed.crop ||
    t.length !== 8 ||
    !t.every(Number.isFinite) ||
    t[0] !== t[6] ||
    t[2] !== t[4] ||
    t[1] !== t[3] ||
    t[5] !== t[7] ||
    t[2]! <= t[0]! ||
    t[5]! <= t[1]! ||
    placed.nonAffineTransform?.some((v, i) => v !== t[i])
  )
    return
  if (warp && warp.style !== 'none') {
    const points = warp.customEnvelopeWarp?.meshPoints
    if (
      warp.style !== 'custom' ||
      points?.length !== 16 ||
      !placed.width ||
      !placed.height ||
      points.some(
        (p, i) =>
          Math.abs(p.x - (placed.width! * (i % 4)) / 3) > 0.001 ||
          Math.abs(p.y - (placed.height! * Math.floor(i / 4)) / 3) > 0.001,
      )
    )
      return
  }
  const view = new DataView(data.buffer, data.byteOffset, data.length)
  if (data.length < 26) return
  const png = view.getUint32(0) === 0x89504e47 && view.getUint32(4) === 0x0d0a1a0a
  const jpeg = view.getUint16(0) === 0xffd8 && typeof createImageBitmap === 'function'
  if (!png && !jpeg && view.getUint32(0) !== 0x38425053) return
  const jpegInfo = jpeg ? await JpegEmbedder.for(data.slice()) : undefined
  const width = jpegInfo?.width ?? view.getUint32(png ? 16 : 18),
    height = jpegInfo?.height ?? view.getUint32(png ? 20 : 14)
  budget.bytes -= width * height * 4
  if (!width || !height || width * height > 16 * 1024 * 1024 || budget.bytes < 0)
    throw Error('Oversized PSD smart object')
  let pixels: ImageData, project: string | undefined
  let source = workingProfile({ colorspace: 'srgb' }).data
  if (jpeg) {
    const bitmap = await createImageBitmap(new Blob([data.slice()], { type: 'image/jpeg' }), {
      imageOrientation: 'none',
    })
    try {
      if (bitmap.width !== width || bitmap.height !== height) throw Error('Invalid embedded JPEG dimensions')
      const canvas = new OffscreenCanvas(width, height)
      const ctx = canvas.getContext('2d')!
      ctx.drawImage(bitmap, 0, 0)
      pixels = ctx.getImageData(0, 0, width, height)
    } finally {
      bitmap.close()
    }
  } else if (png) {
    source = extractICCFromPNG(data)?.data ?? source
    const image = PNG.load(data.slice())
    const bytes = new Uint8ClampedArray(width * height * 4)
    for (let i = 0, j = 0; i < bytes.length; i += 4, j += 3) {
      bytes[i] = image.rgbChannel[j]!
      bytes[i + 1] = image.rgbChannel[j + 1]!
      bytes[i + 2] = image.rgbChannel[j + 2]!
      bytes[i + 3] = image.alphaChannel?.[i / 4] ?? 255
    }
    pixels = new ImageData(bytes, width, height)
  } else {
    const pending = new Map<string, ImageData>()
    const nested = await read(data.slice().buffer, pending)
    source = workingProfile(nested.metadata).data
    const encoded = encodeDocument(nested, (id) => pending.get(id))
    budget.bytes -= encoded.byteLength
    if (budget.bytes < 0) throw Error('Oversized nested PSD layers')
    project = encodeSource(new Uint8Array(encoded))
    try {
      for (const [id, image] of pending) storeRasterData(id, image)
      const canvas = await renderArtboardCanvas(nested.artboards[0]!)
      pixels = canvas.getContext('2d')!.getImageData(0, 0, width, height)
    } finally {
      for (const id of pending.keys()) deleteRasterData(id)
    }
  }
  await convertPreview(pixels, source, parent)
  const embeddedData: SmartObjectLayer['embeddedData'] = {
    format: project ? 'psd' : 'png',
    data: imageDataToBase64(pixels),
    project,
    originalWidth: width,
    originalHeight: height,
  }
  return {
    type: 'smart-object' as const,
    sourceType: 'embedded' as const,
    embeddedData,
    cachedWidth: width,
    cachedHeight: height,
    transform: { x: t[0]!, y: t[1]!, scaleX: (t[2]! - t[0]!) / width, scaleY: (t[5]! - t[1]!) / height, rotation: 0 },
  }
}
