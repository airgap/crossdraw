/**
 * Pixel data store — lives outside Immer to avoid proxy overhead on large
 * binary buffers and to keep undo/redo patches lightweight.
 */
const store = new Map<string, ImageData>()

/** Rendering cache: OffscreenCanvas per chunk for fast drawImage(). */
const renderCache = new Map<string, OffscreenCanvas>()

export function storeRasterData(id: string, data: ImageData) {
  store.set(id, data)
  renderCache.delete(id) // invalidate
}

/** Update raster data in-place and refresh the render cache without reallocating. */
export function updateRasterCache(id: string) {
  const data = store.get(id)
  if (!data) return
  let cached = renderCache.get(id)
  if (cached && cached.width === data.width && cached.height === data.height) {
    const ctx = cached.getContext('2d')!
    ctx.putImageData(data, 0, 0)
  } else {
    cached = new OffscreenCanvas(data.width, data.height)
    const ctx = cached.getContext('2d')!
    ctx.putImageData(data, 0, 0)
    renderCache.set(id, cached)
  }
}

export function getRasterData(id: string): ImageData | undefined {
  return store.get(id)
}

export function deleteRasterData(id: string) {
  store.delete(id)
  renderCache.delete(id)
}

/** Get an OffscreenCanvas ready for ctx.drawImage(). Lazily created & cached. */
export function getRasterCanvas(id: string): OffscreenCanvas | undefined {
  let cached = renderCache.get(id)
  if (cached) return cached

  const data = store.get(id)
  if (!data) return undefined

  const canvas = new OffscreenCanvas(data.width, data.height)
  const ctx = canvas.getContext('2d')!
  ctx.putImageData(data, 0, 0)
  renderCache.set(id, canvas)
  return canvas
}

/** Get the OffscreenCanvas 2D context for direct painting (creates if needed). */
export function getRasterCanvasCtx(id: string): OffscreenCanvasRenderingContext2D | undefined {
  const canvas = getRasterCanvas(id)
  if (!canvas) return undefined
  return canvas.getContext('2d') ?? undefined
}

/** Sync the OffscreenCanvas back to ImageData (call after stroke ends for serialization). */
export function syncCanvasToImageData(id: string) {
  const canvas = renderCache.get(id)
  if (!canvas) return
  const ctx = canvas.getContext('2d')
  if (!ctx) return
  const data = ctx.getImageData(0, 0, canvas.width, canvas.height)
  store.set(id, data)
}

type PixelLayer = {
  type: string
  imageChunkId?: string
  patternImageId?: string
  meshWarp?: { sourceChunkId: string }
  mask?: PixelLayer
  children?: PixelLayer[]
  slotDefaultContent?: PixelLayer[]
  slotContent?: Record<string, PixelLayer[]>
}

type PixelDocument = {
  artboards: { layers: PixelLayer[]; animation?: { cels?: Record<string, PixelLayer[]> } }[]
  symbols?: { layers: PixelLayer[] }[]
  assets?: { patterns?: { imageChunkId: string }[] }
}

export type RasterChunks = Record<string, { width: number; height: number; data: Uint8Array }>

export function rasterReferences(doc: PixelDocument) {
  const references = new Set<string>()
  function collect(id: string) {
    if (typeof id !== 'string' || !id) throw new Error('Invalid pixel reference')
    references.add(id)
  }
  function visit(layer: PixelLayer) {
    if (layer.type === 'group' && !Array.isArray(layer.children)) throw new Error('Group has no layer list')
    if (layer.type === 'raster') {
      if (!layer.imageChunkId) throw new Error('Raster layer has no pixel reference')
      collect(layer.imageChunkId)
      if (layer.meshWarp) collect(layer.meshWarp.sourceChunkId)
    }
    if (layer.type === 'fill' && layer.patternImageId) collect(layer.patternImageId)
    if (layer.mask) visit(layer.mask)
    layer.children?.forEach(visit)
    layer.slotDefaultContent?.forEach(visit)
    if (layer.slotContent) {
      for (const content of Object.values(layer.slotContent)) content.forEach(visit)
    }
  }

  for (const board of doc.artboards) {
    board.layers.forEach(visit)
    if (board.animation?.cels) for (const layers of Object.values(board.animation.cels)) layers.forEach(visit)
  }
  doc.symbols?.forEach((symbol) => symbol.layers.forEach(visit))
  doc.assets?.patterns?.forEach((pattern) => collect(pattern.imageChunkId))
  return references
}

export function collectRasterChunks(doc: PixelDocument, pixels = getRasterData): RasterChunks {
  const chunks: RasterChunks = Object.create(null)
  for (const id of rasterReferences(doc)) {
    const image = pixels(id)
    if (!image) throw new Error(`Missing raster data for "${id}"`)
    const { width, height, data } = image
    chunks[id] = { width, height, data: new Uint8Array(data.buffer, data.byteOffset, data.byteLength) }
  }
  return chunks
}

/** Restore raster chunks from deserialized data into the store. */
export function restoreRasterChunks(chunks: RasterChunks) {
  const staged = new Map<string, ImageData>()
  for (const [id, chunk] of Object.entries(chunks)) {
    const pixelData = new Uint8ClampedArray(chunk.data)
    let imageData: ImageData
    if (typeof ImageData !== 'undefined') {
      imageData = new ImageData(pixelData, chunk.width, chunk.height)
    } else {
      // Polyfill for non-browser environments (bun test)
      imageData = {
        data: pixelData,
        width: chunk.width,
        height: chunk.height,
        colorSpace: 'srgb',
      } as unknown as ImageData
    }
    staged.set(id, imageData)
  }
  for (const [id, image] of staged) storeRasterData(id, image)
}
