import { v4 as uuid } from 'uuid'
import type { DesignDocument, Layer, RasterLayer, BlendMode, LevelsParams, ICCProfile } from '@/types'
import { parseICCProfile } from '@/io/icc-profile'
import { storeRasterData } from '@/store/raster-data'

// ── Helpers ──────────────────────────────────────────────────────────────────

/** Big-endian DataView reader with an auto-advancing offset. */
class PSDReader {
  private view: DataView
  offset: number

  constructor(buffer: ArrayBuffer) {
    this.view = new DataView(buffer)
    this.offset = 0
  }

  get length(): number {
    return this.view.byteLength
  }

  u8(): number {
    const v = this.view.getUint8(this.offset)
    this.offset += 1
    return v
  }

  i8(): number {
    const v = this.view.getInt8(this.offset)
    this.offset += 1
    return v
  }

  u16(): number {
    const v = this.view.getUint16(this.offset, false)
    this.offset += 2
    return v
  }

  i16(): number {
    const v = this.view.getInt16(this.offset, false)
    this.offset += 2
    return v
  }

  u32(): number {
    const v = this.view.getUint32(this.offset, false)
    this.offset += 4
    return v
  }

  i32(): number {
    const v = this.view.getInt32(this.offset, false)
    this.offset += 4
    return v
  }

  /** Read `n` bytes as a new Uint8Array (copies). */
  bytes(n: number): Uint8Array {
    const arr = new Uint8Array(this.view.buffer, this.offset, n)
    const copy = new Uint8Array(n)
    copy.set(arr)
    this.offset += n
    return copy
  }

  /** Read `n` bytes as ASCII string. */
  ascii(n: number): string {
    let s = ''
    for (let i = 0; i < n; i++) {
      s += String.fromCharCode(this.view.getUint8(this.offset + i))
    }
    this.offset += n
    return s
  }

  /** Read a Pascal string (first byte = length), padded to even boundary. */
  pascalString(): string {
    const len = this.u8()
    const str = len > 0 ? this.ascii(len) : ''
    // Pascal strings in PSD are padded to make the total (1 + len) even
    if ((len + 1) % 2 !== 0) {
      this.offset += 1
    }
    return str
  }

  skip(n: number): void {
    this.offset = this.end(n)
  }

  end(size: number, limit = this.length): number {
    const end = this.offset + size
    if (size < 0 || end > limit || !Number.isSafeInteger(end)) throw new Error('Invalid PSD block length')
    return end
  }

  size(long: boolean): number {
    return long ? this.u32() * 0x100000000 + this.u32() : this.u32()
  }

  /** Check if we've gone past the end. */
  remaining(): number {
    return this.view.byteLength - this.offset
  }
}

// ── PSD blend mode mapping ──────────────────────────────────────────────────

export const BLEND_MODE_MAP: Record<string, BlendMode> = {
  norm: 'normal',
  dark: 'darken',
  lite: 'lighten',
  'mul ': 'multiply',
  scrn: 'screen',
  over: 'overlay',
  sLit: 'soft-light',
  hLit: 'hard-light',
  diff: 'difference',
  smud: 'exclusion',
  'div ': 'color-dodge',
  idiv: 'color-burn',
  'hue ': 'hue',
  'sat ': 'saturation',
  colr: 'color',
  'lum ': 'luminosity',
  lbrn: 'linear-burn',
  lddg: 'linear-dodge',
  vLit: 'vivid-light',
  lLit: 'linear-light',
  pLit: 'pin-light',
  hMix: 'hard-mix',
  dkCl: 'darker-color',
  lgCl: 'lighter-color',
  fsub: 'subtract',
  fdiv: 'divide',
  diss: 'dissolve',
  pass: 'pass-through',
}

const adjustments = new Set([
  'brit',
  'curv',
  'expA',
  'vibA',
  'hue2',
  'hue ',
  'blnc',
  'blwh',
  'phfl',
  'mixr',
  'clrL',
  'nvrt',
  'post',
  'thrs',
  'grdm',
  'selc',
])
const largeKeys = new Set([
  'LMsk',
  'Lr16',
  'Lr32',
  'Layr',
  'Mt16',
  'Mt32',
  'Mtrn',
  'Alph',
  'FMsk',
  'lnk2',
  'FEid',
  'FXid',
  'PxSD',
  'cinf',
  'lnkE',
])

interface Bounds {
  top: number
  left: number
  width: number
  height: number
}

interface PSDLayerInfo extends Bounds {
  name: string
  channels: { id: number; length: number; data?: Uint8Array }[]
  blendMode: BlendMode
  opacity: number
  visible: boolean
  sectionDivider: number
  mask?: Bounds & { defaultColor: number; flags: number }
  clipped: boolean
  levels?: LevelsParams
}

function readBounds(r: PSDReader): Bounds {
  const top = r.i32()
  const left = r.i32()
  const height = r.i32() - top
  const width = r.i32() - left
  if (width < 0 || height < 0) throw new Error('Invalid PSD layer bounds')
  return { top, left, width, height }
}

async function readPixels(r: PSDReader, end: number, width: number, rows: number, depth: number, isPSB: boolean) {
  const stride = width * (depth / 8)
  const length = stride * rows
  if (length > 512 * 1024 * 1024) throw new Error('PSD image data exceeds 512 MiB')
  const compression = r.u16()
  if (compression === 0) {
    r.end(length, end)
    return r.bytes(length)
  }
  if (compression > 3) throw new Error(`Unsupported PSD compression ${compression}`)
  const out = new Uint8Array(length)
  if (compression === 1) {
    r.end(rows * (isPSB ? 4 : 2), end)
    const counts = Uint32Array.from({ length: rows }, () => (isPSB ? r.u32() : r.u16()))
    let pos = 0
    for (const count of counts) {
      const rowEnd = r.end(count, end)
      const target = pos + stride
      while (r.offset < rowEnd) {
        const n = r.i8()
        if (n === -128) continue
        const run = Math.abs(n) + 1
        if (pos + run > target) throw new Error('Invalid PSD PackBits run')
        if (n < 0) out.fill(r.u8(), pos, pos + run)
        else for (let i = 0; i < run; i++) out[pos + i] = r.u8()
        pos += run
      }
      if (pos !== target || r.offset !== rowEnd) throw new Error('Invalid PSD PackBits row')
    }
    return out
  }

  // ZIP streams include a zlib header and checksum. Bound decompression by the declared geometry.
  const bytes = r.bytes(end - r.offset)
  const stream = new Blob([bytes.buffer as ArrayBuffer]).stream().pipeThrough(new DecompressionStream('deflate'))
  const reader = stream.getReader()
  let pos = 0
  while (true) {
    const { value, done } = await reader.read()
    if (done) break
    if (pos + value.length > length) {
      await reader.cancel()
      throw new Error('PSD ZIP output exceeds channel bounds')
    }
    out.set(value, pos)
    pos += value.length
  }
  if (pos !== length) throw new Error('Incomplete PSD ZIP channel')
  if (compression === 3) {
    const view = new DataView(out.buffer)
    for (let start = 0; start < length; start += stride) {
      if (depth === 8) {
        for (let i = start + 1; i < start + stride; i++) out[i] = out[i]! + out[i - 1]!
      } else {
        for (let i = start + 2; i < start + stride; i += 2) view.setUint16(i, view.getUint16(i) + view.getUint16(i - 2))
      }
    }
  }
  return out
}

function readLevels(r: PSDReader, end: number): LevelsParams | undefined {
  // Crossdraw Levels has a single RGB input range. Per-channel and output ranges need separate controls.
  if (r.u16() !== 2 || end - r.offset < 4 * 10) return
  let levels: LevelsParams | undefined
  for (let c = 0; c < 4; c++) {
    const blackPoint = r.u16()
    const whitePoint = r.u16()
    const outBlack = r.u16()
    const outWhite = r.u16()
    const gamma = r.u16() / 100
    if (outBlack !== 0 || outWhite !== 255 || blackPoint >= whitePoint || whitePoint > 255 || !gamma) return
    if (c && (blackPoint !== 0 || whitePoint !== 255 || gamma !== 1)) return
    if (!c) levels = { blackPoint, whitePoint, gamma }
  }
  return levels
}

function readRecord(r: PSDReader, blockEnd: number, isPSB: boolean, warnings: Set<string>, index: number) {
  const bounds = readBounds(r)
  const channelCount = r.u16()
  if (channelCount > 56) throw new Error('Invalid PSD layer channel count')
  const channels = Array.from({ length: channelCount }, () => ({ id: r.i16(), length: r.size(isPSB) }))
  if (r.ascii(4) !== '8BIM') throw new Error('Invalid PSD layer signature')
  let blendKey = r.ascii(4)
  const opacity = r.u8() / 255
  const clipped = r.u8() === 1
  const visible = !(r.u8() & 2)
  r.skip(1)
  const extraEnd = r.end(r.u32(), blockEnd)
  const maskLength = r.u32()
  const maskEnd = r.end(maskLength, extraEnd)
  let mask: PSDLayerInfo['mask']
  if (maskLength) {
    if (maskLength < 18) throw new Error('Incomplete PSD mask bounds')
    mask = { ...readBounds(r), defaultColor: r.u8(), flags: r.u8() }
    if (mask.flags & 16) warnings.add('Mask density and feather settings are omitted.')
    if (mask.flags & 1) {
      mask.top += bounds.top
      mask.left += bounds.left
    }
    r.offset = maskEnd
  }
  r.skip(r.u32())
  const nameLen = r.u8()
  let name = nameLen ? r.ascii(nameLen) : `Layer ${index + 1}`
  r.skip((3 - (nameLen % 4)) % 4)
  let sectionDivider = 0
  let levels: LevelsParams | undefined
  while (extraEnd - r.offset >= 12) {
    const signature = r.ascii(4)
    if (signature !== '8BIM' && signature !== '8B64') throw new Error('Invalid PSD layer tag')
    const key = r.ascii(4)
    const len = r.size(isPSB && largeKeys.has(key))
    const end = r.end(len, extraEnd)
    if (key === 'lsct' || key === 'lsdk') {
      sectionDivider = r.u32()
      if (len >= 12 && r.ascii(4) === '8BIM') blendKey = r.ascii(4)
    } else if (key === 'luni') {
      const bytes = r.u32() * 2
      r.end(bytes, end)
      name = new TextDecoder('utf-16be').decode(r.bytes(bytes)).replace(/\0+$/, '')
    } else if (key === 'TySh' || key === 'tySh') {
      warnings.add('Text layers use their raster previews.')
    } else if (['SoLd', 'SoLE', 'PlLd', 'plLd'].includes(key)) {
      warnings.add('Smart objects use raster previews. Embedded originals and links are omitted.')
    } else if (['vmsk', 'vsms', 'SoCo', 'GdFl', 'PtFl', 'vstk'].includes(key)) {
      warnings.add('Shapes, fills and vector masks may lose their paths or appearance.')
    } else if (['lrFX', 'lfx2', 'lmfx'].includes(key)) {
      warnings.add('Layer effects are omitted.')
    } else if (key === 'levl') {
      levels = readLevels(r, end)
      if (!levels) warnings.add('Advanced Levels settings are omitted.')
    } else if (adjustments.has(key)) {
      warnings.add('Unsupported adjustments are omitted.')
    } else if (key === 'iOpa' && r.u8() !== 255) {
      warnings.add('Separate fill opacity is omitted.')
    }
    if (r.offset > end) throw new Error('Invalid PSD tag length')
    r.offset = end + (len % 2)
  }
  if (r.offset > extraEnd) throw new Error('Invalid PSD layer record length')
  r.offset = extraEnd
  if (!BLEND_MODE_MAP[blendKey]) warnings.add(`Unknown blend mode “${blendKey}” becomes Normal.`)
  const blendMode = BLEND_MODE_MAP[blendKey] ?? 'normal'
  return { ...bounds, name, channels, blendMode, opacity, visible, clipped, sectionDivider, mask, levels }
}

async function readLayerBlock(r: PSDReader, end: number, isPSB: boolean, depth: number, warnings: Set<string>) {
  const count = Math.abs(r.i16())
  const layers: PSDLayerInfo[] = Array.from({ length: count }, (_, i) => readRecord(r, end, isPSB, warnings, i))
  let decoded = 0
  for (const layer of layers) {
    for (const channel of layer.channels) {
      const chanEnd = r.end(channel.length, end)
      if (channel.id < -2 || channel.id > 2) {
        warnings.add('Additional color or mask channels are omitted.')
      } else {
        const bounds = channel.id === -2 ? layer.mask : layer
        if (!bounds) throw new Error('Missing PSD mask rectangle')
        if (bounds.width && bounds.height) {
          decoded += (bounds.width * bounds.height * depth) / 8
          if (decoded > 512 * 1024 * 1024) throw new Error('PSD layers exceed 512 MiB of image data')
          if (channel.length < 2) throw new Error('Incomplete PSD channel')
          channel.data = await readPixels(r, chanEnd, bounds.width, bounds.height, depth, isPSB)
          if (r.offset !== chanEnd) throw new Error('Invalid PSD channel length')
        }
      }
      r.offset = chanEnd
    }
  }
  return layers
}

export async function importPSD(
  buffer: ArrayBuffer,
  review?: (warnings: readonly string[]) => boolean,
): Promise<DesignDocument> {
  const r = new PSDReader(buffer)
  const warnings = new Set<string>()
  const signature = r.ascii(4)
  if (signature !== '8BPS') throw new Error(`Not a PSD file (invalid signature "${signature}")`)
  const version = r.u16()
  if (version !== 1 && version !== 2) throw new Error(`Unsupported PSD version ${version}`)
  const isPSB = version === 2
  r.skip(6)
  const numChannels = r.u16()
  const height = r.u32()
  const width = r.u32()
  const depth = r.u16()
  const colorMode = r.u16()
  if (colorMode !== 3) throw new Error(`Only RGB color mode is supported (got mode ${colorMode})`)
  if (depth !== 8 && depth !== 16) throw new Error(`Only 8-bit and 16-bit channels are supported (got ${depth})`)
  if (depth === 16) warnings.add('16-bit channels are reduced to 8 bits.')
  if (!width || !height || width * height > 128 * 1024 * 1024 || numChannels < 3 || numChannels > 56)
    throw new Error('Invalid or oversized PSD document')
  r.skip(r.u32())
  let iccProfile: ICCProfile | undefined
  let dpi: number | undefined
  const resourcesEnd = r.end(r.u32())
  while (r.offset < resourcesEnd) {
    if (r.ascii(4) !== '8BIM') throw new Error('Invalid PSD image resource')
    const id = r.u16()
    r.pascalString()
    const len = r.u32()
    r.end(len + (len % 2), resourcesEnd)
    if (id === 1005 && len === 16) {
      const horizontal = r.u32() / 65536
      r.skip(4)
      const vertical = r.u32() / 65536
      r.skip(4)
      if (horizontal > 0) dpi = horizontal
      if (horizontal !== vertical)
        warnings.add('Different horizontal and vertical resolutions are converted to one print resolution.')
    } else if (id === 1039) {
      const bytes = r.bytes(len)
      iccProfile = parseICCProfile(bytes)
      if (
        String.fromCharCode(...bytes.subarray(16, 20)) !== 'RGB ' ||
        String.fromCharCode(...bytes.subarray(36, 40)) !== 'acsp'
      )
        throw new Error('Invalid RGB profile in PSD')
      warnings.add(`Embedded profile “${iccProfile.name}” is preserved. Preview assumes sRGB and may differ.`)
    } else r.skip(len)
    r.skip(len % 2)
  }
  const maskEnd = r.end(r.size(isPSB))
  let records: PSDLayerInfo[] = []
  if (maskEnd > r.offset) {
    const infoEnd = r.end(r.size(isPSB), maskEnd)
    if (infoEnd > r.offset) records = await readLayerBlock(r, infoEnd, isPSB, depth, warnings)
    r.offset = infoEnd
    if (maskEnd - r.offset >= 4) r.offset = r.end(r.u32(), maskEnd)
    // 16-bit files can place the entire layer table in a global tagged block.
    while (!records.length && maskEnd - r.offset >= 12) {
      const sig = r.ascii(4)
      if (sig !== '8BIM' && sig !== '8B64') throw new Error('Invalid global PSD layer tag')
      const key = r.ascii(4)
      const len = r.size(isPSB && largeKeys.has(key))
      const end = r.end(len, maskEnd)
      if (key === 'Layr' || key === 'Lr16')
        records = await readLayerBlock(r, end, isPSB, key === 'Lr16' ? 16 : depth, warnings)
      r.offset = end + ((4 - (len % 4)) % 4)
    }
    r.offset = maskEnd
  }
  if (!records.length && r.remaining()) {
    const planes = await readPixels(r, r.length, width, height * numChannels, depth, isPSB)
    const length = width * height * (depth / 8)
    const channels = Array.from({ length: Math.min(numChannels, 4) }, (_, i) => ({
      id: i === 3 ? -1 : i,
      length,
      data: planes.subarray(i * length, (i + 1) * length),
    }))
    records.push({
      name: 'Background',
      top: 0,
      left: 0,
      width,
      height,
      channels,
      blendMode: 'normal',
      opacity: 1,
      visible: true,
      sectionDivider: 0,
      clipped: false,
    })
    warnings.add('Only the merged image is available.')
  }

  // Keep conversion transactional. A malformed final layer or cancelled review must leave the raster store untouched.
  const pending = new Map<string, ImageData>()
  const stack: Layer[][] = [[]]
  for (const record of records) {
    if (record.sectionDivider === 3) {
      stack.push([])
      continue
    }
    let layer: Layer
    const common = {
      id: uuid(),
      name: record.name,
      visible: record.visible,
      locked: false,
      opacity: record.opacity,
      blendMode: record.blendMode,
      clipToBelow: record.clipped,
      transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
      effects: [],
    }
    if (record.sectionDivider === 1 || record.sectionDivider === 2) {
      if (stack.length === 1) throw new Error('Unbalanced PSD group')
      layer = { ...common, type: 'group', children: stack.pop()! }
    } else if (record.levels) {
      layer = { ...common, type: 'adjustment', adjustmentType: 'levels', params: record.levels }
    } else {
      if (!record.width || !record.height) {
        warnings.add('Empty layers without pixel data are omitted.')
        continue
      }
      const planes = new Map(record.channels.map((c) => [c.id, c.data]))
      const red = planes.get(0),
        green = planes.get(1),
        blue = planes.get(2),
        alpha = planes.get(-1)
      if (!red || !green || !blue) throw new Error(`Missing RGB channels in “${record.name}”`)
      const rgba = new Uint8ClampedArray(record.width * record.height * 4)
      for (let i = 0, p = 0; i < rgba.length; i += 4, p += depth / 8) {
        rgba[i] = red[p]!
        rgba[i + 1] = green[p]!
        rgba[i + 2] = blue[p]!
        rgba[i + 3] = alpha ? alpha[p]! : 255
      }
      layer = { ...common, ...raster(record, rgba, pending) }
    }
    const mask = record.mask
    const maskPlane = record.channels.find((c) => c.id === -2)?.data
    if (mask && maskPlane) {
      const rgba = new Uint8ClampedArray(mask.width * mask.height * 4)
      const invert = (mask.flags & 4) !== 0
      for (let i = 0, p = 0; i < rgba.length; i += 4, p += depth / 8) {
        const value = maskPlane[p]!
        rgba[i] = rgba[i + 1] = rgba[i + 2] = invert ? 255 - value : value
        rgba[i + 3] = 255
      }
      layer.maskType = 'alpha'
      layer.maskDefault = invert ? 255 - mask.defaultColor : mask.defaultColor
      layer.mask = {
        ...common,
        id: uuid(),
        ...raster(mask, rgba, pending),
        name: 'Layer mask',
        clipToBelow: false,
        blendMode: 'normal',
        visible: !(mask.flags & 2),
        opacity: 1,
      }
    } else if (mask) warnings.add('Mask without pixel data is omitted.')
    stack.at(-1)!.push(layer)
  }
  if (stack.length !== 1) throw new Error('Unbalanced PSD group')
  const layers = stack[0]!
  if (review && !layers.length) throw new Error('No readable layers or merged image in PSD')
  if (review && !review([...warnings])) throw new DOMException('PSD import cancelled', 'AbortError')
  for (const [id, image] of pending) storeRasterData(id, image)
  const now = new Date().toISOString()
  return {
    id: uuid(),
    metadata: {
      title: 'PSD Import',
      author: '',
      created: now,
      modified: now,
      colorspace: 'srgb',
      width,
      height,
      iccProfile,
      dpi,
    },
    artboards: [{ id: uuid(), name: 'Artboard 1', x: 0, y: 0, width, height, backgroundColor: 'transparent', layers }],
    assets: { gradients: [], patterns: [], colors: [] },
  }
}

function raster(
  bounds: Bounds,
  data: Uint8ClampedArray<ArrayBuffer>,
  pending: Map<string, ImageData>,
): Pick<RasterLayer, 'type' | 'transform' | 'imageChunkId' | 'width' | 'height'> {
  const { width, height, left, top } = bounds
  const id = uuid()
  const image =
    typeof ImageData !== 'undefined'
      ? new ImageData(data, width, height)
      : ({ data, width, height, colorSpace: 'srgb' } as ImageData)
  pending.set(id, image)
  return {
    type: 'raster',
    imageChunkId: id,
    width,
    height,
    transform: { x: left, y: top, scaleX: 1, scaleY: 1, rotation: 0 },
  }
}
