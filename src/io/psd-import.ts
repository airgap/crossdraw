import { translateLabel } from '@/i18n'
import { v4 as uuid } from 'uuid'
import type {
  DesignDocument,
  Artboard,
  Layer,
  RasterLayer,
  BlendMode,
  LevelsParams,
  ICCProfile,
  AdjustmentParams,
  Path,
  FilterParams,
  ColorAdjustEffectParams,
} from '@/types'
import { convertFromPrint, convertGrayOrLab, workingProfile } from '@/io/rgb-profile'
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
  'levl',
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
  adjustment?: PSDAdjustment
  unsupportedAdjustment?: string
  vectorMask?: { path: Path; visible: boolean }
  tags?: Map<string, Uint8Array>
  unsupportedVectorMask?: boolean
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
  r.end(2, end)
  if (r.u16() !== 2) return
  r.end(29 * 10, end)
  let levels: LevelsParams | undefined
  for (let c = 0; c < 29; c++) {
    const blackPoint = r.u16()
    const whitePoint = r.u16()
    const outBlack = r.u16()
    const outWhite = r.u16()
    const gamma = r.u16() / 100
    if (
      outBlack !== 0 ||
      outWhite !== 255 ||
      blackPoint >= whitePoint ||
      whitePoint > 255 ||
      gamma < 0.1 ||
      gamma > 9.99
    )
      return
    if (c && (blackPoint !== 0 || whitePoint !== 255 || gamma !== 1)) return
    if (!c) levels = { blackPoint, whitePoint, gamma }
  }
  if (end > r.offset) {
    r.end(8, end)
    if (r.ascii(4) !== 'Lvls' || r.u16() !== 3) return
    const count = r.u16()
    if (count < 29 || count > 62) return
    r.end((count - 29) * 10, end)
    for (let c = 29; c < count; c++) {
      if (r.u16() !== 0 || r.u16() !== 255 || r.u16() !== 0 || r.u16() !== 255 || r.u16() !== 100) return
    }
  }
  if (end - r.offset > 3 || r.bytes(end - r.offset).some(Boolean)) return
  return levels
}

type PSDAdjustment = ({ type: 'adjustment' } & AdjustmentParams) | { type: 'filter'; filterParams: FilterParams }

function readAdjustment(r: PSDReader, key: string, end: number, warnings: Set<string>): PSDAdjustment | undefined {
  if (key === 'levl') {
    const params = readLevels(r, end)
    if (params) return { type: 'adjustment', adjustmentType: 'levels', params }
    return
  }
  const size = end - r.offset
  if (key === 'nvrt' && !size) return { type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'invert' } }
  if (key === 'post' || key === 'thrs') {
    r.end(2, end)
    const value = r.u16()
    if (size !== 2 && (size !== 4 || r.u16() !== 0)) return
    if (key === 'post' && value >= 2 && value <= 256) {
      warnings.add('Posterize quantization may differ across applications.')
      return { type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'posterize', levels: value } }
    }
    if (key === 'thrs' && value >= 1 && value <= 255) {
      warnings.add('Threshold uses BT.709 luminance and may differ across applications.')
      return { type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'threshold', thresholdValue: value } }
    }
  } else if (key === 'hue2') {
    r.end(100, end)
    if (size !== 100 || r.u16() !== 2 || r.u16() !== 0) return
    r.skip(6)
    const hue = r.i16(),
      saturation = r.i16(),
      lightness = r.i16()
    if (Math.abs(hue) > 180 || Math.abs(saturation) > 100 || Math.abs(lightness) > 100) return
    for (let i = 0; i < 6; i++) {
      r.skip(8)
      if (r.i16() || r.i16() || r.i16()) return
    }
    warnings.add('Hue/Saturation uses master HSL controls. Color rendering may differ.')
    return { type: 'adjustment', adjustmentType: 'hue-sat', params: { hue, saturation, lightness } }
  } else if (key === 'blnc') {
    r.end(19, end)
    const triplet = (): [number, number, number] => [r.i16(), r.i16(), r.i16()]
    const shadows = triplet(),
      midtones = triplet(),
      highlights = triplet()
    const preserve = r.u8()
    if (size !== 19 && (size !== 20 || r.u8() !== 0)) return
    if (preserve > 1 || [...shadows, ...midtones, ...highlights].some((v) => Math.abs(v) > 100)) return
    warnings.add('Color Balance tonal weighting and luminosity may differ from Photoshop.')
    return {
      type: 'adjustment',
      adjustmentType: 'color-balance',
      params: { shadows, midtones, highlights, preserveLuminosity: preserve === 1 },
    }
  } else if (key === 'mixr') {
    r.end(4, end)
    if (r.u16() !== 1) return
    const mono = r.u16()
    if (mono > 1) return
    r.end(40, end)
    if (size !== 44) return
    const rows = Array.from(
      { length: 3 },
      () => [r.i16() / 100, r.i16() / 100, r.i16() / 100, r.i16(), r.i16()] as const,
    )
    if (
      rows.some(
        ([r, g, b, unused, constant]) => unused || constant || Math.max(Math.abs(r), Math.abs(g), Math.abs(b)) > 2,
      )
    )
      return
    const [rr, rg, rb] = rows[0]!
    const extra = r.bytes(10).some(Boolean)
    if (mono) {
      if (extra || rows[1]!.some(Boolean) || rows[2]!.some(Boolean)) return
      return {
        type: 'filter',
        filterParams: { kind: 'color-adjust', adjustType: 'channel-mixer', channelGray: [rr, rg, rb] },
      }
    }
    if (extra) warnings.add('The inactive monochrome Channel Mixer preset is omitted.')
    const [gr, gg, gb] = rows[1]!,
      [br, bg, bb] = rows[2]!
    return {
      type: 'filter',
      filterParams: {
        kind: 'color-adjust',
        adjustType: 'channel-mixer',
        channelMatrix: { rr, rg, rb, gr, gg, gb, br, bg, bb },
      },
    }
  } else if (key === 'curv') {
    r.end(7, end)
    if (r.u8() !== 0 || r.u16() !== 1) return
    const mask = r.u32()
    if (!mask || mask > 15) return
    const channels = new Map<number, [number, number][]>()
    for (let channel = 0; channel < 4; channel++) {
      if (!(mask & (1 << channel))) continue
      r.end(2, end)
      const count = r.u16()
      if (count < 2 || count > 19) return
      r.end(4 * count, end)
      const points: [number, number][] = []
      for (let i = 0; i < count; i++) {
        const output = r.u16(),
          input = r.u16()
        if (input > 255 || output > 255 || input <= (points.at(-1)?.[0] ?? -1)) return
        points.push([input, output])
      }
      if (points[0]![0] !== 0 || points.at(-1)![0] !== 255) return
      channels.set(channel, points)
    }
    // Cross-check channel IDs against the extended table before handing RGB controls to the mixer.
    // The legacy table stores only a bit mask. A conflicting override would change the composite.
    if (end - r.offset >= 4) {
      r.end(10, end)
      if (r.ascii(4) !== 'Crv ' || r.u16() !== 4 || r.u32() !== channels.size) return
      const unseen = new Map(channels)
      while (unseen.size) {
        r.end(4, end)
        const index = r.u16()
        const points = unseen.get(index)
        if (!points || r.u16() !== points.length) return
        unseen.delete(index)
        r.end(4 * points.length, end)
        for (const [x, y] of points) if (r.u16() !== y || r.u16() !== x) return
      }
    } else if (mask !== 1) return
    if (end - r.offset > 3 || r.bytes(end - r.offset).some(Boolean)) return
    if ([...channels.values()].some((points) => points.length > 2))
      warnings.add('Curves use linear interpolation between control points and may differ from Photoshop.')
    const master = channels.get(0)
    if (mask === 1) return { type: 'adjustment', adjustmentType: 'curves', params: { points: master! } }
    if (master?.some(([x, y]) => x !== y)) return
    const inputCurves: ColorAdjustEffectParams['inputCurves'] = {}
    const keys = ['red', 'green', 'blue'] as const
    for (const [index, points] of channels) if (index) inputCurves[keys[index - 1]!] = points
    return { type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'channel-mixer', inputCurves } }
  }
}

function readVectorMask(r: PSDReader, end: number, width: number, height: number): PSDLayerInfo['vectorMask'] {
  r.end(8, end)
  if (r.u32() !== 3) return
  const flags = r.u32()
  if (flags !== 0 && flags !== 4) return
  // Only an initially empty, single closed component has the same clipping semantics in both editors.
  while (end - r.offset >= 26) {
    const selector = r.u16()
    if (selector === 6 || selector === 7) {
      r.skip(24)
      continue
    }
    if (selector === 8) {
      if (r.u16() !== 0) return
      r.skip(22)
      continue
    }
    if (selector !== 0) return
    const count = r.u16(),
      operation = r.i16(),
      rule = r.u16()
    r.skip(18)
    if (count < 2 || ![-1, 0, 1].includes(operation) || rule > 2) return
    r.end(26 * count, end)
    if (end - r.offset - 26 * count > 3) return
    const point = () => ({ y: (r.i32() * height) / 0x1000000, x: (r.i32() * width) / 0x1000000 })
    const knots = []
    for (let i = 0; i < count; i++) {
      const kind = r.u16()
      if (kind !== 1 && kind !== 2) return
      knots.push({ before: point(), anchor: point(), after: point() })
    }
    if (r.bytes(end - r.offset).some(Boolean)) return
    const segments: Path['segments'] = [{ type: 'move', ...knots[0]!.anchor }]
    for (let i = 0; i < count; i++) {
      const { anchor: from, after } = knots[i]!,
        { anchor: to, before } = knots[(i + 1) % count]!
      if (from.x === after.x && from.y === after.y && to.x === before.x && to.y === before.y) {
        if (i < count - 1) segments.push({ type: 'line', ...to })
      } else segments.push({ type: 'cubic', ...to, cp1x: after.x, cp1y: after.y, cp2x: before.x, cp2y: before.y })
    }
    segments.push({ type: 'close' })
    return {
      visible: flags !== 4,
      path: { id: uuid(), segments, closed: true, fillRule: rule === 2 ? 'nonzero' : 'evenodd' },
    }
  }
}

function readRecord(
  r: PSDReader,
  blockEnd: number,
  isPSB: boolean,
  warnings: Set<string>,
  index: number,
  width: number,
  height: number,
) {
  const bounds = readBounds(r)
  const channelCount = r.u16()
  if (channelCount > 56) throw new Error('Invalid PSD layer channel count')
  const channels = Array.from({ length: channelCount }, () => ({ id: r.i16(), length: r.size(isPSB) }))
  if (new Set(channels.map((c) => c.id)).size !== channelCount) throw new Error('Duplicate PSD channel ID')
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
  let adjustment: PSDAdjustment | undefined
  let unsupportedAdjustment: string | undefined
  let vectorMask: PSDLayerInfo['vectorMask']
  const tags = new Map<string, Uint8Array>()
  let shape = false
  let hasVectorMask = false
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
    } else if (
      ['TySh', 'tySh', 'SoCo', 'vscg', 'vstk', 'lrFX', 'lfx2', 'lmfx', 'lfxs', 'SoLd', 'SoLE', 'PlLd', 'plLd'].includes(
        key,
      )
    ) {
      if (tags.has(key)) throw Error('Duplicate PSD layer tag ' + key)
      if (len > 16 * 1024 * 1024) throw Error('Oversized PSD descriptor')
      tags.set(key, r.bytes(len))
      if (['SoCo', 'vscg', 'vstk'].includes(key)) shape = true
    } else if (key === 'vmsk' || key === 'vsms') {
      if (hasVectorMask) throw new Error('Conflicting PSD vector masks')
      hasVectorMask = true
      vectorMask = readVectorMask(r, end, width, height)
    } else if (['GdFl', 'PtFl'].includes(key)) {
      shape = true
      warnings.add('Shapes, fills and vector masks may lose their paths or appearance.')
    } else if (key === 'CgEd') {
      if (tags.has(key) || len > 16 * 1024 * 1024) throw Error('Invalid PSD adjustment settings')
      tags.set(key, r.bytes(len))
    } else if (adjustments.has(key)) {
      if (adjustment || unsupportedAdjustment) throw new Error('Conflicting PSD adjustment records')
      if (['brit', 'selc', 'phfl', 'vibA', 'blwh', 'clrL', 'expA', 'grdm'].includes(key)) {
        if (len > 16 * 1024 * 1024) throw Error('Oversized PSD adjustment')
        const bytes = r.bytes(len)
        if (key === 'selc' && (len !== 84 || new DataView(bytes.buffer).getUint16(2) > 1))
          throw Error('Invalid PSD selective color settings')
        tags.set(key, bytes)
      } else adjustment = readAdjustment(r, key, end, warnings)
      if (!adjustment) unsupportedAdjustment = key
    } else if (key === 'iOpa' && r.u8() !== 255) {
      warnings.add('Separate fill opacity is omitted.')
    }
    if (r.offset > end) throw new Error('Invalid PSD tag length')
    r.offset = end + (len % 2)
  }
  if (r.offset > extraEnd) throw new Error('Invalid PSD layer record length')
  r.offset = extraEnd
  if (!shape && mask) vectorMask = undefined
  if (!tags.has('brit')) tags.delete('CgEd')
  if (!BLEND_MODE_MAP[blendKey])
    warnings.add(
      translateLabel('Unknown blend mode “{mode}” becomes Normal.').replace('{mode}', () => String(blendKey)),
    )
  const blendMode = BLEND_MODE_MAP[blendKey] ?? 'normal'
  if (adjustment && (clipped || blendMode !== 'normal'))
    warnings.add('Adjustment clipping and non-normal blending may render differently.')
  return {
    ...bounds,
    name,
    channels,
    blendMode,
    opacity,
    visible,
    clipped,
    sectionDivider,
    mask,
    adjustment,
    unsupportedAdjustment,
    vectorMask,
    tags,
    unsupportedVectorMask: hasVectorMask && !vectorMask,
  }
}

async function readLayerBlock(
  r: PSDReader,
  end: number,
  isPSB: boolean,
  depth: number,
  colorChannels: number,
  maxBytes: number,
  warnings: Set<string>,
  width: number,
  height: number,
) {
  const count = Math.abs(r.i16())
  const layers: PSDLayerInfo[] = Array.from({ length: count }, (_, i) =>
    readRecord(r, end, isPSB, warnings, i, width, height),
  )
  let decoded = 0
  let rgbaBytes = 0
  for (const layer of layers) {
    for (const channel of layer.channels) {
      const chanEnd = r.end(channel.length, end)
      if (channel.id < -2 || channel.id >= colorChannels) {
        warnings.add('Additional color or mask channels are omitted.')
      } else {
        const bounds = channel.id === -2 ? layer.mask : layer
        if (!bounds) throw new Error('Missing PSD mask rectangle')
        // ibisPaint writes no compression marker for a zero-byte, empty plane.
        if (!channel.length && (!bounds.width || !bounds.height)) continue
        if (channel.length < 2) throw new Error('Incomplete PSD channel')
        if (bounds.width && bounds.height) {
          decoded += (bounds.width * bounds.height * depth) / 8
          // Grayscale layers and masks can expand fourfold when staged as RGBA for review.
          if (channel.id === 0 || channel.id === -2) rgbaBytes += bounds.width * bounds.height * 4
          if (Math.max(decoded, rgbaBytes) > maxBytes)
            throw new Error('PSD layers exceed ' + maxBytes / (1024 * 1024) + ' MiB of image data')
          channel.data = await readPixels(r, chanEnd, bounds.width, bounds.height, depth, isPSB)
          if (r.offset !== chanEnd) throw new Error('Invalid PSD channel length')
        }
      }
      r.offset = chanEnd
    }
  }
  return layers
}

export function psdRGBProfile(bytes: Uint8Array): ICCProfile {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length)
  const invalid = () => new Error('Invalid RGB profile in PSD')
  if (
    bytes.length < 132 ||
    view.getUint32(0) !== bytes.length ||
    String.fromCharCode(...bytes.subarray(16, 20)) !== 'RGB ' ||
    String.fromCharCode(...bytes.subarray(36, 40)) !== 'acsp'
  )
    throw invalid()
  const count = view.getUint32(128)
  const tableEnd = 132 + 12 * count
  if (tableEnd > bytes.length || !count) throw invalid()
  let description: string | undefined
  for (let i = 132; i < tableEnd; i += 12) {
    const offset = view.getUint32(i + 4),
      length = view.getUint32(i + 8)
    if (offset < tableEnd || length < 8 || offset + length > bytes.length) throw invalid()
    // ICC v4 stores the profile description in a localized UTF-16 table.
    if (
      String.fromCharCode(...bytes.subarray(i, i + 4)) === 'desc' &&
      String.fromCharCode(...bytes.subarray(offset, offset + 4)) === 'mluc'
    ) {
      if (length < 28 || !view.getUint32(offset + 8) || view.getUint32(offset + 12) !== 12) throw invalid()
      const n = view.getUint32(offset + 20),
        start = view.getUint32(offset + 24)
      if (n % 2 || start < 28 || start + n > length) throw invalid()
      description = new TextDecoder('utf-16be')
        .decode(bytes.subarray(offset + start, offset + start + n))
        .replace(/\0+$/, '')
    }
  }
  return description ? { name: description, data: bytes } : parseICCProfile(bytes)
}

export async function importPSD(
  buffer: ArrayBuffer,
  review?: (warnings: readonly string[]) => boolean,
): Promise<DesignDocument> {
  return readPSD(buffer, review)
}

async function readPSD(
  buffer: ArrayBuffer,
  review: ((warnings: readonly string[]) => boolean) | undefined,
  staged?: Map<string, ImageData>,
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
  const space =
    colorMode === 1 ? 'GRAY' : colorMode === 3 ? 'RGB' : colorMode === 4 ? 'CMYK' : colorMode === 9 ? 'Lab' : undefined
  if (!space) throw new Error(`Unsupported PSD color mode ${colorMode}`)
  const colorChannels = space === 'GRAY' ? 1 : space === 'CMYK' ? 4 : 3
  if (depth !== 8 && depth !== 16) throw new Error(`Only 8-bit and 16-bit channels are supported (got ${depth})`)
  if (depth === 16) warnings.add('16-bit channels are reduced to 8 bits.')
  if (!width || !height || width * height > 128 * 1024 * 1024 || numChannels < colorChannels || numChannels > 56)
    throw new Error('Invalid or oversized PSD document')
  r.skip(r.u32())
  let embedded: Uint8Array | undefined
  let dpi: number | undefined
  const layout: Pick<Artboard, 'guides' | 'slices'> = {}
  const resourcesEnd = r.end(r.u32())
  while (r.offset < resourcesEnd) {
    if (r.ascii(4) !== '8BIM') throw new Error('Invalid PSD image resource')
    const id = r.u16()
    r.pascalString()
    const len = r.u32()
    r.end(len + (len % 2), resourcesEnd)
    if (id === 1005) {
      if (len !== 16) throw Error('Invalid PSD resolution resource')
      const horizontal = r.u32() / 65536
      r.skip(4)
      const vertical = r.u32() / 65536
      r.skip(4)
      if (horizontal > 0) dpi = horizontal
      if (horizontal !== vertical)
        warnings.add('Different horizontal and vertical resolutions are converted to one print resolution.')
    } else if (id === 1032 || id === 1050 || id === 1092) {
      if (len > 16 * 1024 * 1024) throw Error('Oversized PSD layout resource')
      const { readLayoutResource } = await import('./psd-resources')
      readLayoutResource(id, r.bytes(len), width, height, layout, warnings)
    } else if (id === 1039) {
      if (embedded) throw new Error('Conflicting PSD color profiles')
      if (len > 16 * 1024 * 1024) throw new Error('PSD ICC profile exceeds 16 MiB')
      embedded = r.bytes(len)
    } else {
      if ([1028, 1058, 1059, 1060].includes(id))
        warnings.add('IPTC, EXIF and XMP metadata are omitted from converted copies.')
      r.skip(len)
    }
    r.skip(len % 2)
  }
  let iccProfile: ICCProfile | undefined
  if (space === 'RGB') {
    if (embedded) {
      iccProfile = psdRGBProfile(embedded)
      const profileName = iccProfile.name
      warnings.add(
        translateLabel('Embedded profile “{profile}” is preserved. The editor previews colors in sRGB.').replace(
          '{profile}',
          () => profileName,
        ),
      )
    }
  } else {
    if (space === 'CMYK' && !embedded) throw new Error('A CMYK PSD requires an embedded CMYK printer profile.')
    if (embedded && new TextDecoder().decode(embedded.subarray(16, 20)).trim() !== space)
      throw new Error(`Expected a ${space} ICC profile in PSD`)
    iccProfile = workingProfile({ colorspace: 'srgb' })
    warnings.add(
      space === 'GRAY' && !embedded
        ? 'Untagged grayscale values are copied into all three sRGB channels.'
        : translateLabel(
            '{space} layers convert individually to sRGB. Blending and adjustments can change appearance.',
          ).replace('{space}', () => String(space)),
    )
  }
  const maskEnd = r.end(r.size(isPSB))
  let records: PSDLayerInfo[] = []
  const linked = new Map<string, Uint8Array>()
  const budget = { bytes: 128 * 1024 * 1024 }
  const maxBytes = (staged ? 64 : 512) * 1024 * 1024
  if (maskEnd > r.offset) {
    const infoEnd = r.end(r.size(isPSB), maskEnd)
    if (infoEnd > r.offset)
      records = await readLayerBlock(r, infoEnd, isPSB, depth, colorChannels, maxBytes, warnings, width, height)
    r.offset = infoEnd
    if (maskEnd - r.offset >= 4) r.offset = r.end(r.u32(), maskEnd)
    // 16-bit files can place the entire layer table in a global tagged block.
    while (maskEnd - r.offset >= 12) {
      const sig = r.ascii(4)
      if (sig !== '8BIM' && sig !== '8B64') throw new Error('Invalid global PSD layer tag')
      const key = r.ascii(4)
      const len = r.size(isPSB && largeKeys.has(key))
      const end = r.end(len, maskEnd)
      if (!staged && ['lnk2', 'lnk3', 'lnkD'].includes(key)) {
        budget.bytes -= len
        if (budget.bytes < 0) throw Error('Oversized embedded PSD sources')
        const { decodeTags } = await import('./psd-native')
        const info = decodeTags(new Map([[key, r.bytes(len)]]), width, height)
        for (const file of info.linkedFiles ?? []) {
          if (!file.data || file.linkedFile) continue
          if (linked.has(file.id)) throw Error('Duplicate PSD source identifier')
          linked.set(file.id, file.data)
        }
      }
      if (!records.length && (key === 'Layr' || key === 'Lr16'))
        records = await readLayerBlock(
          r,
          end,
          isPSB,
          key === 'Lr16' ? 16 : depth,
          colorChannels,
          maxBytes,
          warnings,
          width,
          height,
        )
      r.offset = end + ((4 - (len % 4)) % 4)
    }
    r.offset = maskEnd
  }
  if (!records.length && r.remaining()) {
    if (staged && (width * height * numChannels * depth) / 8 > maxBytes) throw Error('Oversized nested PSD image')
    const planes = await readPixels(r, r.length, width, height * numChannels, depth, isPSB)
    const length = width * height * (depth / 8)
    if (numChannels > colorChannels)
      warnings.add('The first extra merged channel is treated as transparency. Any remaining channels are omitted.')
    const channels = Array.from({ length: Math.min(numChannels, colorChannels + 1) }, (_, i) => ({
      id: i === colorChannels ? -1 : i,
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
  const pending = staged ?? new Map<string, ImageData>()
  const stack: Layer[][] = [[]]
  for (const record of records) {
    if (record.sectionDivider === 3) {
      stack.push([])
      continue
    }
    if (record.unsupportedVectorMask) {
      const message = translateLabel(
        'Unsupported vector mask on “{layer}” will be omitted. Layer visibility may change.',
      ).replace('{layer}', () => String(record.name))
      if (!review) throw new Error(message)
      warnings.add(message)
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
    let effects: Layer['effects']
    let editable: Layer | undefined
    if (record.tags?.size) {
      const native = await import('./psd-native')
      const info = native.decodeTags(record.tags, width, height)
      if (info.adjustment) {
        const filterParams = await (await import('./psd-adjustments')).importAdjustment(info.adjustment, warnings)
        if (filterParams) {
          record.adjustment = { type: 'filter', filterParams }
          record.unsupportedAdjustment = undefined
        }
      }
      if (info.effects)
        effects = (await import('./psd-effects')).importEffects(info.effects, warnings, width, height, maxBytes)
      if (info.placedLayer) {
        const bytes = linked.get(info.placedLayer.id)
        if (bytes) {
          const { importPlaced } = await import('./psd-smart')
          const source = await importPlaced(
            info.placedLayer,
            bytes,
            budget,
            iccProfile?.data ?? workingProfile({ colorspace: 'srgb' }).data,
            (buf, pixels) =>
              readPSD(
                buf,
                review
                  ? (messages) => {
                      for (const message of messages) warnings.add(message)
                      return true
                    }
                  : undefined,
                pixels,
              ),
          )
          if (source) {
            editable = { ...common, ...source }
            if (bytes[0] === 255 && bytes[1] === 216)
              warnings.add('Embedded JPEG sources are converted to lossless pixel copies.')
          }
        }
        if (!editable)
          warnings.add('Unsupported or linked smart objects use raster previews. External files are never opened.')
      }
      if (info.text) {
        const text = native.importType(info.text, warnings)
        if (text) editable = { ...common, ...text }
        else warnings.add('Unsupported text layout uses its raster preview.')
      }
      if (info.vectorFill || info.vectorStroke) {
        if (record.vectorMask?.visible) {
          const shape = native.importShape(info, record.vectorMask.path)
          if (shape) editable = { ...common, ...shape }
        } else if (
          !record.vectorMask &&
          info.vectorFill?.type === 'color' &&
          !info.vectorStroke &&
          !record.unsupportedVectorMask
        ) {
          editable = { ...common, type: 'fill', fillType: 'solid', color: native.rgb(info.vectorFill.color) }
        }
        if (!editable) warnings.add('Unsupported shape styling uses its raster preview.')
        record.vectorMask = undefined
      }
    }
    if (record.sectionDivider === 1 || record.sectionDivider === 2) {
      if (stack.length === 1) throw new Error('Unbalanced PSD group')
      layer = { ...common, type: 'group', children: stack.pop()! }
    } else if (record.unsupportedAdjustment) {
      const message = translateLabel('Unsupported adjustment “{name}” ({type}) will be omitted.')
        .replace('{type}', () => String(record.unsupportedAdjustment))
        .replace('{name}', () => record.name)
      if (!review) throw new Error(message)
      warnings.add(message)
      continue
    } else if (editable) {
      layer = editable
    } else if (record.adjustment) {
      layer = { ...common, ...record.adjustment }
    } else {
      if (!record.width || !record.height) {
        warnings.add('Empty layers without pixel data are omitted.')
        continue
      }
      const planes = new Map(record.channels.map((c) => [c.id, c.data]))
      const alpha = planes.get(-1)
      const colors = Array.from({ length: colorChannels }, (_, id) => {
        const plane = planes.get(id)
        if (!plane) throw new Error(`Missing ${space} channels in “${record.name}”`)
        return plane
      })
      const count = record.width * record.height
      let rgba: Uint8ClampedArray<ArrayBuffer>
      if (space === 'RGB' || (space === 'GRAY' && !embedded)) {
        const [red, green = red, blue = red] = colors
        rgba = new Uint8ClampedArray(count * 4)
        for (let i = 0, p = 0; i < rgba.length; i += 4, p += depth / 8) {
          rgba[i] = red![p]!
          rgba[i + 1] = green![p]!
          rgba[i + 2] = blue![p]!
          rgba[i + 3] = alpha ? alpha[p]! : 255
        }
      } else {
        const samples = new Uint8ClampedArray(count * colorChannels)
        // Photoshop stores inverse ink coverage. K is the fourth ink and alpha is independent.
        for (let i = 0, p = 0; i < samples.length; p += depth / 8) {
          for (const plane of colors) samples[i++] = space === 'CMYK' ? 255 - plane[p]! : plane[p]!
        }
        const converted =
          space === 'CMYK'
            ? await convertFromPrint(samples, embedded!)
            : await convertGrayOrLab(samples, space, embedded)
        rgba = new Uint8ClampedArray(converted.buffer)
        if (alpha) for (let i = 3, p = 0; i < rgba.length; i += 4, p += depth / 8) rgba[i] = alpha[p]!
      }
      layer = { ...common, ...raster(record, rgba, pending) }
    }
    // Photoshop may cache a rasterized copy of the path as channel -2. Applying it twice darkens antialiased edges.
    const mask = layer.type === 'vector' && record.mask && record.mask.flags & 8 ? undefined : record.mask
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
    if (record.vectorMask) {
      layer.maskType = 'vector'
      layer.mask = {
        ...common,
        id: uuid(),
        name: 'Vector mask',
        type: 'vector',
        visible: record.vectorMask.visible,
        blendMode: 'normal',
        opacity: 1,
        clipToBelow: false,
        paths: [record.vectorMask.path],
        fill: { type: 'solid', color: '#ffffff', opacity: 1 },
        stroke: null,
      }
    }
    if (effects) layer.effects = effects
    stack.at(-1)!.push(layer)
  }
  if (stack.length !== 1) throw new Error('Unbalanced PSD group')
  const layers = stack[0]!
  if ((review || space !== 'RGB') && !layers.length) throw new Error('No readable layers or merged image in PSD')
  if (review && !review([...warnings])) throw new DOMException('PSD import cancelled', 'AbortError')
  if (!staged) for (const [id, image] of pending) storeRasterData(id, image)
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
    artboards: [
      { id: uuid(), name: 'Artboard 1', x: 0, y: 0, width, height, backgroundColor: 'transparent', layers, ...layout },
    ],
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
