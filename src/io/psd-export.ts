import { workingProfile } from '@/io/rgb-profile'
import { BLEND_MODE_MAP } from '@/io/psd-import'
import { renderArtboardCanvas } from '@/io/raster-export'
import { getRasterData } from '@/store/raster-data'
import type { Artboard, DesignDocument, GroupLayer, Layer, Transform } from '@/types'

const blendKeys = new Map(Object.entries(BLEND_MODE_MAP).map(([key, mode]) => [mode, key]))

class PSDWriter {
  bytes = new Uint8Array(1024)
  offset = 0

  reserve(size: number) {
    const pos = this.offset
    this.offset += size
    if (this.offset > 0x7fffffff) throw new Error('PSD exceeds 2 GiB')
    if (this.offset > this.bytes.length) {
      const bytes = new Uint8Array(Math.max(this.offset, this.bytes.length * 2))
      bytes.set(this.bytes)
      this.bytes = bytes
    }
    return pos
  }

  u8(value: number) {
    const pos = this.reserve(1)
    this.bytes[pos] = value
  }

  u16(value: number) {
    const pos = this.reserve(2)
    this.bytes[pos] = value >>> 8
    this.bytes[pos + 1] = value
  }

  u32(value: number) {
    this.u16(value >>> 16)
    this.u16(value)
  }

  ascii(value: string) {
    for (let i = 0; i < value.length; i++) this.u8(value.charCodeAt(i))
  }

  append(data: Uint8Array) {
    const pos = this.reserve(data.length)
    this.bytes.set(data, pos)
  }

  finishBlock(pos: number) {
    new DataView(this.bytes.buffer).setUint32(pos, this.offset - pos - 4)
  }
}

// Each PackBits row has its own byte count. Runs must never span a row or exceed 128 bytes.
function writeRow(w: PSDWriter, row: Uint8Array) {
  for (let start = 0; start < row.length; ) {
    const limit = Math.min(start + 128, row.length)
    let end = start + 1
    while (end < limit && row[end] === row[start]) end++
    if (end - start >= 3) {
      w.u8(1 - (end - start))
      w.u8(row[start]!)
    } else {
      while (end < limit && !(row[end] === row[end + 1] && row[end] === row[end + 2])) end++
      w.u8(end - start - 1)
      w.append(row.subarray(start, end))
    }
    start = end
  }
}

function encodePlanes(image: ImageData, ids: number[]) {
  const { width, height, data } = image
  if (width > 30000 || height > 30000) throw new Error('PSD dimensions exceed 30,000 pixels')
  const w = new PSDWriter()
  w.u16(1)
  let count = w.reserve(2 * height * ids.length)
  const row = new Uint8Array(width)
  for (const id of ids) {
    for (let y = 0; y < height; y++) {
      let p = y * width * 4
      for (let x = 0; x < width; x++, p += 4) {
        if (id === -2) {
          const luminance = 0.299 * data[p]! + 0.587 * data[p + 1]! + 0.114 * data[p + 2]!
          row[x] = Math.round((luminance * data[p + 3]!) / 255)
        } else row[x] = data[p + (id === -1 ? 3 : id)]!
      }
      const pos = w.offset
      writeRow(w, row)
      const length = w.offset - pos
      w.bytes[count++] = length >>> 8
      w.bytes[count++] = length
    }
  }
  return w.bytes.subarray(0, w.offset)
}

type Pixels = { image: ImageData; x: number; y: number }

function writeBounds(w: PSDWriter, pixels?: Pixels) {
  if (!pixels) {
    w.reserve(16)
    return
  }
  w.u32(pixels.y)
  w.u32(pixels.x)
  w.u32(pixels.y + pixels.image.height)
  w.u32(pixels.x + pixels.image.width)
}

function translated(t: Transform) {
  return (
    Number.isInteger(t.x) &&
    Number.isInteger(t.y) &&
    t.scaleX === 1 &&
    t.scaleY === 1 &&
    !t.rotation &&
    !t.skewX &&
    !t.skewY
  )
}

async function layerPixels(board: Artboard, layer: Layer, parents: GroupLayer[]): Promise<Pixels> {
  if (layer.type === 'raster' && translated(layer.transform) && parents.every((g) => translated(g.transform))) {
    const image = getRasterData(layer.imageChunkId)
    if (!image) throw new Error(`Missing pixels for “${layer.name}”`)
    return {
      image,
      x: parents.reduce((x, g) => x + g.transform.x, layer.transform.x),
      y: parents.reduce((y, g) => y + g.transform.y, layer.transform.y),
    }
  }
  const props = { visible: true, opacity: 1, mask: undefined, clipToBelow: false, blendMode: 'normal' as const }
  let isolated: Layer = { ...layer, ...props }
  for (let i = parents.length - 1; i >= 0; i--) isolated = { ...parents[i]!, ...props, children: [isolated] }
  const canvas = await renderArtboardCanvas({ ...board, backgroundColor: 'transparent', layers: [isolated] })
  return { image: canvas.getContext('2d')!.getImageData(0, 0, board.width, board.height), x: 0, y: 0 }
}

function checkLayers(layers: Layer[], warnings: Set<string>) {
  for (const layer of layers) {
    if (!translated(layer.transform))
      warnings.add('Rotated or scaled pixels are rasterized within the artboard bounds.')
    if (layer.effects?.some((e) => e.enabled))
      throw new Error(`Flatten effects on “${layer.name}” before exporting PSD.`)
    if (layer.mask) {
      if (layer.mask.type === 'vector' && layer.maskType !== 'alpha') warnings.add('Vector masks become pixel masks.')
      else if (layer.mask.type === 'raster' && layer.maskType === 'alpha') checkLayers([layer.mask], warnings)
      else throw new Error(`Convert the mask on “${layer.name}” to a raster alpha mask first.`)
    }
    if (layer.type === 'group') checkLayers(layer.children, warnings)
    else if (layer.type === 'raster') {
      if (!getRasterData(layer.imageChunkId)) throw new Error(`Missing pixels for “${layer.name}”`)
    } else if (
      layer.type === 'vector' ||
      layer.type === 'text' ||
      (layer.type === 'fill' && (layer.fillType === 'solid' || layer.fillType === 'pattern'))
    ) {
      if (
        layer.type === 'vector' &&
        (layer.envelope ||
          layer.extrude3d ||
          layer.additionalFills?.length ||
          layer.additionalStrokes?.length ||
          layer.fill?.type === 'pattern' ||
          layer.fill?.type === 'noise')
      ) {
        throw new Error(`Rasterize the advanced vector appearance of “${layer.name}” first.`)
      }
      warnings.add('Text, fills and vector artwork become individual pixel layers.')
    } else if (layer.type !== 'adjustment' || layer.adjustmentType !== 'levels') {
      throw new Error(`Rasterize “${layer.name}” before PSD export. Unsupported layer type ${layer.type}.`)
    }
  }
}

export async function exportArtboardToPSD(
  doc: DesignDocument,
  artboardId?: string,
  review?: (warnings: readonly string[]) => boolean,
): Promise<ArrayBuffer> {
  const board = artboardId ? doc.artboards.find((b) => b.id === artboardId) : doc.artboards[0]
  if (!board || board.isInfinite) throw new Error('Choose a finite artboard to export.')
  const { width, height } = board
  if (![width, height].every((x) => Number.isInteger(x) && x > 0 && x <= 30000) || width * height > 128 * 1024 * 1024)
    throw new Error('Invalid or oversized PSD artboard')
  const warnings = new Set<string>()
  if (doc.artboards.length > 1) warnings.add(`Only “${board.name}” will be exported.`)
  checkLayers(board.layers, warnings)
  const profile = workingProfile(doc.metadata).data
  if (warnings.size && review && !review([...warnings])) throw new DOMException('PSD export cancelled', 'AbortError')

  const w = new PSDWriter()
  w.ascii('8BPS')
  w.u16(1)
  w.reserve(6)
  w.u16(4)
  w.u32(height)
  w.u32(width)
  w.u16(8)
  w.u16(3)
  w.u32(0)
  const resources = w.reserve(4)
  if (doc.metadata.dpi) {
    w.ascii('8BIM')
    w.u16(1005)
    w.u16(0)
    w.u32(16)
    for (let axis = 0; axis < 2; axis++) {
      w.u32(Math.round(doc.metadata.dpi * 65536))
      w.u16(1)
      w.u16(1)
    }
  }
  w.ascii('8BIM')
  w.u16(1039)
  w.u16(0)
  w.u32(profile.length)
  w.append(profile)
  if (profile.length % 2) w.u8(0)
  w.finishBlock(resources)

  const maskBlock = w.reserve(4)
  const layerBlock = w.reserve(4)
  const countPos = w.reserve(2)
  let count = 0
  const channels: Uint8Array[] = []

  function record(name: string, layer?: Layer, pixels?: Pixels, mask?: Pixels, divider = 0) {
    if (++count > 32767) throw new Error('Too many layers for PSD')
    const blend = layer ? blendKeys.get(layer.blendMode) : 'norm'
    if (!blend) throw new Error(`Unsupported PSD blend mode in “${name}”`)
    writeBounds(w, pixels)
    const ids = [-1, 0, 1, 2]
    if (mask) ids.push(-2)
    w.u16(ids.length)
    for (const id of ids) {
      const plane = id === -2 ? mask : pixels
      const encoded = plane ? encodePlanes(plane.image, [id]) : new Uint8Array(2)
      channels.push(encoded)
      w.u16(id)
      w.u32(encoded.length)
    }
    w.ascii('8BIM')
    w.ascii(blend === 'pass' ? 'norm' : blend)
    w.u8(Math.round((layer?.opacity ?? 1) * 255))
    w.u8(layer?.clipToBelow ? 1 : 0)
    w.u8((layer?.visible === false ? 2 : 0) | (divider || layer?.type === 'adjustment' ? 24 : 0))
    w.u8(0)
    const extra = w.reserve(4)
    if (mask) {
      w.u32(20)
      writeBounds(w, mask)
      w.u8(layer!.maskDefault ?? 0)
      w.u8(layer!.mask!.visible ? 0 : 2)
      w.u16(0)
    } else w.u32(0)
    w.u32(0)
    const legacy = name.replace(/[^\x20-\x7e]/g, '?').slice(0, 255)
    w.u8(legacy.length)
    w.ascii(legacy)
    w.reserve((3 - (legacy.length % 4)) % 4)
    w.ascii('8BIMluni')
    w.u32(4 + name.length * 2)
    w.u32(name.length)
    for (let i = 0; i < name.length; i++) w.u16(name.charCodeAt(i))
    if (divider) {
      w.ascii('8BIMlsct')
      w.u32(12)
      w.u32(divider)
      w.ascii('8BIM')
      w.ascii(blend)
    }
    if (layer?.type === 'adjustment' && layer.adjustmentType === 'levels') {
      w.ascii('8BIMlevl')
      w.u32(292)
      w.u16(2)
      const { blackPoint, whitePoint, gamma } = layer.params
      for (let i = 0; i < 29; i++) {
        w.u16(i ? 0 : Math.round(blackPoint))
        w.u16(i ? 255 : Math.round(whitePoint))
        w.u16(0)
        w.u16(255)
        w.u16(i ? 100 : Math.round(gamma * 100))
      }
    }
    w.finishBlock(extra)
  }

  async function appendLayers(artboard: Artboard, layers: Layer[], parents: GroupLayer[]) {
    for (const layer of layers) {
      const maskSource =
        layer.mask?.type === 'vector'
          ? { ...layer.mask, fill: { type: 'solid' as const, color: '#ffffff', opacity: 1 }, stroke: null }
          : layer.mask
      const mask = maskSource
        ? await layerPixels(
            artboard,
            maskSource,
            layer.type === 'group' && layer.comicFrame ? [...parents, layer] : parents,
          )
        : undefined
      if (layer.type === 'group') {
        record('</Layer group>', undefined, undefined, undefined, 3)
        await appendLayers(artboard, layer.children, [...parents, layer])
        record(layer.name, layer, undefined, mask, 1)
      } else {
        const pixels = layer.type === 'adjustment' ? undefined : await layerPixels(artboard, layer, parents)
        record(layer.name, layer, pixels, mask)
      }
    }
  }

  const background = await renderArtboardCanvas({ ...board, layers: [] })
  const backgroundCtx = background.getContext('2d')!
  if (backgroundCtx.getImageData(0, 0, 1, 1).data[3] || !board.layers.length) {
    record('Background', undefined, { image: backgroundCtx.getImageData(0, 0, width, height), x: 0, y: 0 })
  }
  await appendLayers(board, board.layers, [])
  // A negative count declares that the fourth merged channel is transparency.
  new DataView(w.bytes.buffer).setInt16(countPos, -count)
  for (const channel of channels) w.append(channel)
  if (w.offset % 2) w.u8(0)
  w.finishBlock(layerBlock)
  w.u32(0)
  w.finishBlock(maskBlock)

  const merged = await renderArtboardCanvas(board)
  w.append(encodePlanes(merged.getContext('2d')!.getImageData(0, 0, width, height), [0, 1, 2, -1]))
  return w.bytes.slice(0, w.offset).buffer
}

export async function downloadPSD(doc: DesignDocument) {
  const { addToast } = await import('@/ui/toast')
  try {
    const { getActiveArtboard } = await import('@/store/editor.store')
    const { writeFileCopy } = await import('@/io/write-artwork')
    const board = getActiveArtboard()
    if (!board) throw new Error('Choose an artboard first.')
    const data = await exportArtboardToPSD(doc, board.id, (warnings) =>
      window.confirm([...warnings, 'Export a layered PSD copy?'].join('\n\n')),
    )
    const outcome = await writeFileCopy(data, `${doc.metadata.title || 'Untitled'}.psd`, '.psd')
    if (outcome === 'verified') addToast('Layered PSD copy saved.', 'success')
  } catch (error) {
    if (error instanceof Error && error.name === 'AbortError') return
    addToast(`Could not export PSD: ${error instanceof Error ? error.message : error}`, 'error')
  }
}
