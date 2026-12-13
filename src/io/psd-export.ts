import { translateLabel } from '@/i18n'
import { writeAdjustment } from './psd-adjustments'
import type { LinkedFile } from 'ag-psd'
import { writeLayoutResources } from './psd-resources'
import { exportEffects } from './psd-effects'
import { encodeTag, exportType, exportShape, psdColor } from './psd-native'
import { toneChannels } from '@/effects/color-balance'
import { workingProfile } from '@/io/rgb-profile'
import { BLEND_MODE_MAP, psdRGBProfile } from '@/io/psd-import'
import { renderArtboardCanvas } from '@/io/raster-export'
import { getRasterData } from '@/store/raster-data'
import type {
  Artboard,
  DesignDocument,
  GroupLayer,
  Layer,
  Transform,
  FilterLayer,
  VectorLayer,
  AdjustmentLayer,
  FilterParams,
  ColorAdjustEffectParams,
} from '@/types'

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
  const props = {
    effects: [],
    visible: true,
    opacity: 1,
    mask: undefined,
    clipToBelow: false,
    blendMode: 'normal' as const,
  }
  let isolated: Layer = { ...layer, ...props }
  for (let i = parents.length - 1; i >= 0; i--) isolated = { ...parents[i]!, ...props, children: [isolated] }
  const canvas = await renderArtboardCanvas({ ...board, backgroundColor: 'transparent', layers: [isolated] })
  return { image: canvas.getContext('2d')!.getImageData(0, 0, board.width, board.height), x: 0, y: 0 }
}

function adjustmentParams(layer: AdjustmentLayer | FilterLayer): FilterParams {
  if (layer.type === 'filter') {
    if (layer.rangeMask) throw new Error(`Rasterize the range mask on “${layer.name}” before PSD export.`)
    return layer.filterParams
  }
  switch (layer.adjustmentType) {
    case 'levels':
      return { ...layer.params, kind: 'levels' }
    case 'curves':
      return { ...layer.params, kind: 'curves' }
    case 'hue-sat':
      return { ...layer.params, kind: 'hue-sat' }
    case 'color-balance':
      return { ...layer.params, kind: 'color-balance' }
  }
}

function adjustmentBlock(layer: AdjustmentLayer | FilterLayer, warnings: Set<string>, board: Artboard) {
  const p = adjustmentParams(layer)
  const w = new PSDWriter()
  const invalid = () => new Error(`Rasterize “${layer.name}” before PSD export. Unsupported adjustment settings.`)
  function integer(value: number, min: number, max: number) {
    if (!Number.isFinite(value) || Math.abs(value - Math.round(value)) > 1e-8 || value < min || value > max)
      throw invalid()
    w.u16(Math.round(value))
  }
  if (layer.clipToBelow || layer.blendMode !== 'normal')
    warnings.add('Adjustment clipping and non-normal blending may render differently.')
  let key: string
  if (p.kind === 'levels') {
    key = 'levl'
    w.u16(2)
    integer(p.blackPoint, 0, 254)
    integer(p.whitePoint, p.blackPoint + 1, 255)
    w.u16(0)
    w.u16(255)
    integer(p.gamma * 100, 10, 999)
    for (let i = 1; i < 29; i++) {
      w.u16(0)
      w.u16(255)
      w.u16(0)
      w.u16(255)
      w.u16(100)
    }
  } else if (
    p.kind === 'curves' ||
    (p.kind === 'color-adjust' &&
      p.adjustType === 'channel-mixer' &&
      p.inputCurves &&
      !p.outputCurves &&
      !p.channelMatrix &&
      !p.channelGray)
  ) {
    key = 'curv'
    const channels =
      'points' in p ? [p.points] : [undefined, p.inputCurves!.red, p.inputCurves!.green, p.inputCurves!.blue]
    const mask = channels.reduce((bits, points, i) => (points ? bits | (1 << i) : bits), 0)
    if (!mask) throw invalid()
    w.u8(0)
    w.u16(1)
    w.u32(mask)
    const curves = new Map<number, Uint8Array>()
    for (const [channel, points] of channels.entries()) {
      if (!points) continue
      if (points.length < 2 || points.length > 19 || points[0]![0] !== 0 || points.at(-1)![0] !== 255) throw invalid()
      if (points.length > 2) warnings.add('Photoshop may smooth Curves between the exported control points.')
      const start = w.offset
      w.u16(points.length)
      let previous = -1
      for (const [x, y] of points) {
        integer(y, 0, 255)
        integer(x, previous + 1, 255)
        previous = x
      }
      curves.set(channel, w.bytes.subarray(start, w.offset))
    }
    w.ascii('Crv ')
    w.u16(4)
    w.u32(curves.size)
    for (const [channel, points] of curves) {
      w.u16(channel)
      w.append(points)
    }
  } else if (p.kind === 'color-balance') {
    key = 'blnc'
    warnings.add('Color Balance tonal weighting and luminosity may differ from Photoshop.')
    for (const tone of [p.shadows, p.midtones, p.highlights]) {
      const channels = toneChannels(tone)
      if (!Array.isArray(channels) || channels.length !== 3) throw invalid()
      for (const value of channels) integer(value, -100, 100)
    }
    if (p.preserveLuminosity !== undefined && typeof p.preserveLuminosity !== 'boolean') throw invalid()
    w.u8(p.preserveLuminosity ? 1 : 0)
  } else if (p.kind === 'hue-sat') {
    key = 'hue2'
    warnings.add('Hue/Saturation color rendering may differ in Photoshop.')
    w.u16(2)
    w.u16(0)
    w.u16(0)
    w.u16(25)
    w.u16(0)
    integer(p.hue, -180, 180)
    integer(p.saturation, -100, 100)
    integer(p.lightness, -100, 100)
    for (let center = 0; center < 360; center += 60) {
      for (const delta of [-45, -15, 15, 45]) w.u16((center + delta + 360) % 360)
      w.reserve(6)
    }
  } else if (p.kind === 'color-adjust' && p.adjustType === 'invert') {
    key = 'nvrt'
  } else if (p.kind === 'color-adjust' && p.adjustType === 'posterize') {
    key = 'post'
    warnings.add('Posterize quantization may differ across applications.')
    integer(p.levels ?? 4, 2, 256)
  } else if (p.kind === 'color-adjust' && p.adjustType === 'threshold') {
    key = 'thrs'
    warnings.add('Threshold uses BT.709 luminance and may differ across applications.')
    integer(p.thresholdValue ?? 128, 1, 255)
  } else if (p.kind === 'color-adjust' && p.adjustType === 'channel-mixer') {
    if (p.inputCurves || p.outputCurves) throw invalid()
    key = 'mixr'
    w.u16(1)
    if (p.channelGray && (p.channelMatrix || p.channelGray.length !== 3)) throw invalid()
    w.u16(p.channelGray ? 1 : 0)
    const m = p.channelMatrix ?? { rr: 1, rg: 0, rb: 0, gr: 0, gg: 1, gb: 0, br: 0, bg: 0, bb: 1 }
    for (const row of p.channelGray
      ? [p.channelGray]
      : [
          [m.rr, m.rg, m.rb],
          [m.gr, m.gg, m.gb],
          [m.br, m.bg, m.bb],
        ]) {
      for (const coefficient of row) integer(coefficient * 100, -200, 200)
      w.reserve(4)
    }
    w.reserve(p.channelGray ? 30 : 10)
  } else {
    const tag = writeAdjustment(p, warnings, board.width, board.height)
    if (!tag) throw invalid()
    return tag
  }
  w.reserve((4 - (w.offset % 4)) % 4)
  return { key, bytes: w.bytes.subarray(0, w.offset) }
}

function vectorMaskBlock(mask: VectorLayer, board: Artboard, parents: GroupLayer[]) {
  const path = mask.paths[0]
  if (!path || mask.paths.length !== 1 || mask.effects?.some((e) => e.enabled) || mask.mask)
    throw new Error(`Convert the compound mask “${mask.name}” to a raster alpha mask first.`)
  const first = path.segments[0]
  if (
    first?.type !== 'move' ||
    !path.closed ||
    !translated(mask.transform) ||
    !parents.every((g) => translated(g.transform))
  )
    return
  const offsetX = parents.reduce((x, g) => x + g.transform.x, mask.transform.x)
  const offsetY = parents.reduce((y, g) => y + g.transform.y, mask.transform.y)
  type Point = { x: number; y: number }
  const knots: { before: Point; anchor: Point; after: Point }[] = [{ before: first, anchor: first, after: first }]
  for (const [i, segment] of path.segments.entries()) {
    if (i === 0 || (segment.type === 'close' && i === path.segments.length - 1)) continue
    if (segment.type !== 'line' && segment.type !== 'cubic') return
    if (segment.type === 'cubic') knots.at(-1)!.after = { x: segment.cp1x, y: segment.cp1y }
    knots.push({
      before: segment.type === 'cubic' ? { x: segment.cp2x, y: segment.cp2y } : segment,
      anchor: segment,
      after: segment,
    })
  }
  // PSD closes a path with the incoming handle of its first knot.
  const last = knots.at(-1)!
  if (last.anchor.x === first.x && last.anchor.y === first.y && knots.length > 1) {
    knots[0]!.before = last.before
    knots.pop()
  }
  if (knots.length < 2 || knots.length > 65535) return
  const w = new PSDWriter()
  w.u32(3)
  w.u32(mask.visible ? 0 : 4)
  w.u16(6)
  w.reserve(24)
  w.u16(8)
  w.reserve(24)
  w.u16(0)
  w.u16(knots.length)
  w.u16(1)
  w.u16(path.fillRule === 'evenodd' ? 1 : 2)
  w.reserve(18)
  for (const knot of knots) {
    w.u16(2)
    for (const { x, y } of [knot.before, knot.anchor, knot.after]) {
      for (const fraction of [(y + offsetY) / board.height, (x + offsetX) / board.width]) {
        const value = Math.round(fraction * 0x1000000)
        if (!Number.isFinite(value) || value < -0x80000000 || value > 0x7fffffff)
          throw new Error(`Invalid vector mask coordinate in “${mask.name}”.`)
        w.u32(value)
      }
    }
  }
  w.reserve((4 - (w.offset % 4)) % 4)
  return w.bytes.subarray(0, w.offset)
}

async function checkLayers(
  layers: Layer[],
  warnings: Set<string>,
  adjustments: Map<Layer, ReturnType<typeof adjustmentBlock>>,
  vectorMasks: Map<Layer, Uint8Array>,
  board: Artboard,
  context: {
    native: Map<Layer, ReturnType<typeof encodeTag>[]>
    files: LinkedFile[]
    textIndex: number
    profile: ReturnType<typeof workingProfile>
  },
  embedded: boolean,
  parents: GroupLayer[] = [],
) {
  const { native, files } = context
  for (const layer of layers) {
    const tags: ReturnType<typeof encodeTag>[] = []
    native.set(layer, tags)
    if (layer.type !== 'text' && layer.type !== 'smart-object' && !translated(layer.transform))
      warnings.add('Rotated or scaled pixels are rasterized within the artboard bounds.')
    if (layer.effects?.length) {
      const effects = exportEffects(layer.effects, layer.name, warnings)
      if (effects) {
        const multi = Object.values(effects).some((v) => Array.isArray(v) && v.length > 1)
        tags.push(
          encodeTag(layer.type === 'group' ? 'lfxs' : multi ? 'lmfx' : 'lfx2', { effects }, board.width, board.height),
        )
      }
    }
    if (layer.mask) {
      if (layer.mask.type === 'vector' && layer.maskType !== 'alpha') {
        if (layer.maskDefault)
          throw new Error(`Convert the inverted mask on “${layer.name}” to a raster alpha mask first.`)
        const bytes = vectorMaskBlock(
          layer.mask,
          board,
          layer.type === 'group' && layer.comicFrame ? [...parents, layer] : parents,
        )
        if (bytes) vectorMasks.set(layer, bytes)
        else warnings.add('Unsupported vector masks become pixel masks.')
      } else if (layer.mask.type === 'raster' && layer.maskType === 'alpha')
        await checkLayers([layer.mask], warnings, adjustments, vectorMasks, board, context, embedded, parents)
      else throw new Error(`Convert the mask on “${layer.name}” to a raster alpha mask first.`)
    }
    if (layer.type === 'group')
      await checkLayers(layer.children, warnings, adjustments, vectorMasks, board, context, embedded, [
        ...parents,
        layer,
      ])
    else if (layer.type === 'smart-object') {
      const t = layer.transform
      if (
        layer.sourceWarp ||
        layer.smartFilters?.length ||
        t.rotation ||
        t.skewX ||
        t.skewY ||
        t.scaleX <= 0 ||
        t.scaleY <= 0 ||
        !parents.every((g) => translated(g.transform)) ||
        (embedded && layer.embeddedData?.project)
      )
        throw Error('Rasterize warped, filtered or nested smart objects before PSD export.')
      if (layer.sourceType === 'linked')
        warnings.add('Linked smart objects export their embedded copy without the external file path.')
      const { exportPlaced } = await import('./psd-smart')
      const x = parents.reduce((n, g) => n + g.transform.x, t.x)
      const y = parents.reduce((n, g) => n + g.transform.y, t.y)
      const placedLayer = await exportPlaced(layer, x, y, files, context.profile, (project) =>
        writePSD(
          project,
          undefined,
          (messages) => {
            for (const message of messages) warnings.add(message)
            return true
          },
          true,
        ),
      )
      for (const key of ['PlLd', 'SoLd']) tags.push(encodeTag(key, { placedLayer }, board.width, board.height))
    } else if (layer.type === 'raster') {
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
      const { width, height } = board
      if (layer.type === 'text' && parents.every((g) => translated(g.transform))) {
        const x = parents.reduce((n, g) => n + g.transform.x, layer.transform.x)
        const y = parents.reduce((n, g) => n + g.transform.y, layer.transform.y)
        const text = exportType(layer, x, y, context.textIndex)
        if (text) {
          context.textIndex++
          tags.push(encodeTag('TySh', { text }, width, height))
          warnings.add('Editable text may reflow when fonts, baseline metrics or typesetting differ.')
          continue
        }
      }
      if (layer.type === 'vector' && layer.mask?.type !== 'vector') {
        const info = exportShape(layer)
        const path = info && vectorMaskBlock({ ...layer, visible: true, effects: [], mask: undefined }, board, parents)
        if (info && path) {
          tags.push(encodeTag(info.vectorStroke ? 'vscg' : 'SoCo', info, width, height))
          if (info.vectorStroke) tags.push(encodeTag('vstk', info, width, height))
          tags.push({ key: info.vectorStroke ? 'vsms' : 'vmsk', bytes: path })
          continue
        }
      }
      if (layer.type === 'fill' && layer.fillType === 'solid' && layer.color && layer.mask?.type !== 'vector') {
        tags.push(encodeTag('SoCo', { vectorFill: { type: 'color', color: psdColor(layer.color) } }, width, height))
        continue
      }
      warnings.add('Unsupported text, fill or shape settings use individual pixel layers.')
    } else if (layer.type === 'adjustment' || layer.type === 'filter') {
      adjustments.set(layer, adjustmentBlock(layer, warnings, board))
    } else {
      throw new Error(`Rasterize “${layer.name}” before PSD export. Unsupported layer type ${layer.type}.`)
    }
  }
}

export async function exportArtboardToPSD(
  doc: DesignDocument,
  artboardId?: string,
  review?: (warnings: readonly string[]) => boolean,
): Promise<ArrayBuffer> {
  return writePSD(doc, artboardId, review, false)
}
async function writePSD(
  doc: DesignDocument,
  artboardId: string | undefined,
  review: ((warnings: readonly string[]) => boolean) | undefined,
  embedded: boolean,
): Promise<ArrayBuffer> {
  const board = artboardId ? doc.artboards.find((b) => b.id === artboardId) : doc.artboards[0]
  if (!board || board.isInfinite) throw new Error('Choose a finite artboard to export.')
  const { width, height } = board
  if (![width, height].every((x) => Number.isInteger(x) && x > 0 && x <= 30000) || width * height > 128 * 1024 * 1024)
    throw new Error('Invalid or oversized PSD artboard')
  const warnings = new Set<string>()
  if (doc.artboards.length > 1)
    warnings.add(translateLabel('Only “{artboard}” will be exported.').replace('{artboard}', () => String(board.name)))
  // PSD's Channel Mixer has only linear coefficients. Place editable channel Curves
  // immediately below and above it so the input → matrix → output order survives.
  function expandMixers(layers: Layer[]): Layer[] {
    const expanded: Layer[] = []
    for (const [index, layer] of layers.entries()) {
      if (layer.type === 'group') {
        expanded.push({ ...layer, children: expandMixers(layer.children) })
        continue
      }
      if (
        layer.type !== 'filter' ||
        layer.filterParams.kind !== 'color-adjust' ||
        layer.filterParams.adjustType !== 'channel-mixer' ||
        !(layer.filterParams.inputCurves || layer.filterParams.outputCurves)
      ) {
        expanded.push(layer)
        continue
      }
      const { inputCurves, outputCurves, ...mixer } = layer.filterParams
      const hasMatrix = !!(mixer.channelMatrix || mixer.channelGray)
      const split = hasMatrix || !!(inputCurves && outputCurves)
      if (!review) throw Error('Review the conversion of channel curves on “' + layer.name + '” before PSD export.')
      if (
        split &&
        (layer.opacity !== 1 ||
          layer.blendMode !== 'normal' ||
          layer.mask ||
          layer.clipToBelow ||
          layer.effects?.length ||
          layers[index + 1]?.clipToBelow)
      )
        throw Error('Rasterize “' + layer.name + '” before PSD export. Splitting the mixer would change its blending.')
      warnings.add('Channel curves become editable Curves layers. Mixer coefficients stay in a separate adjustment.')
      const curves = (name: string, points: ColorAdjustEffectParams['inputCurves']): FilterLayer => ({
        ...layer,
        name: split ? layer.name + ' · ' + name : layer.name,
        filterParams: { kind: 'color-adjust', adjustType: 'channel-mixer', inputCurves: points },
      })
      if (inputCurves) expanded.push(curves('Input', inputCurves))
      if (hasMatrix) expanded.push({ ...layer, filterParams: mixer })
      if (outputCurves) expanded.push(curves('Output', outputCurves))
    }
    return expanded
  }
  const layers = expandMixers(board.layers)
  const adjustments = new Map<Layer, ReturnType<typeof adjustmentBlock>>()
  const vectorMasks = new Map<Layer, Uint8Array>()
  const native = new Map<Layer, ReturnType<typeof encodeTag>[]>()
  const files: LinkedFile[] = []
  const profile = workingProfile(doc.metadata)
  await checkLayers(
    layers,
    warnings,
    adjustments,
    vectorMasks,
    board,
    { native, files, textIndex: 0, profile },
    embedded,
  )
  const layout = writeLayoutResources(board, warnings)
  psdRGBProfile(profile.data)
  if (
    doc.metadata.dpi !== undefined &&
    (!Number.isFinite(doc.metadata.dpi) ||
      Math.round(doc.metadata.dpi * 65536) < 1 ||
      Math.round(doc.metadata.dpi * 65536) > 0xffffffff)
  )
    throw new Error('Invalid PSD print resolution')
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
  w.u32(profile.data.length)
  w.append(profile.data)
  if (profile.data.length % 2) w.u8(0)
  for (const { id, bytes } of layout) {
    w.ascii('8BIM')
    w.u16(id)
    w.u16(0)
    w.u32(bytes.length)
    w.append(bytes)
    if (bytes.length % 2) w.u8(0)
  }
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
    const adjustment = layer && adjustments.get(layer)
    // Shape and type pixels are previews. Editors use these flags to retain the native objects.
    const editable = layer && native.get(layer)?.some(({ key }) => ['TySh', 'vmsk', 'vsms', 'SoCo'].includes(key))
    w.u8((layer?.visible === false ? 2 : 0) | (divider || adjustment || editable ? 24 : 0))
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
    if (adjustment) {
      w.ascii('8BIM' + adjustment.key)
      w.u32(adjustment.bytes.length)
      w.append(adjustment.bytes)
    }
    if (layer)
      for (const tag of native.get(layer) ?? []) {
        w.ascii('8BIM' + tag.key)
        const pad = (4 - (tag.bytes.length % 4)) % 4
        w.u32(tag.bytes.length + pad)
        w.append(tag.bytes)
        w.reserve(pad)
      }
    const vectorMask = layer && vectorMasks.get(layer)
    if (vectorMask) {
      w.ascii('8BIMvmsk')
      w.u32(vectorMask.length)
      w.append(vectorMask)
    }
    w.finishBlock(extra)
  }

  async function appendLayers(artboard: Artboard, layers: Layer[], parents: GroupLayer[]) {
    for (const layer of layers) {
      const maskSource =
        layer.mask?.type === 'vector'
          ? { ...layer.mask, fill: { type: 'solid' as const, color: '#ffffff', opacity: 1 }, stroke: null }
          : layer.mask
      const mask =
        maskSource && !vectorMasks.has(layer)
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
        const pixels = adjustments.has(layer) ? undefined : await layerPixels(artboard, layer, parents)
        record(layer.name, layer, pixels, mask)
      }
    }
  }

  const background = await renderArtboardCanvas({ ...board, layers: [] })
  const backgroundCtx = background.getContext('2d')!
  if (backgroundCtx.getImageData(0, 0, 1, 1).data[3] || !board.layers.length) {
    record('Background', undefined, { image: backgroundCtx.getImageData(0, 0, width, height), x: 0, y: 0 })
  }
  await appendLayers(board, layers, [])
  // A negative count declares that the fourth merged channel is transparency.
  new DataView(w.bytes.buffer).setInt16(countPos, -count)
  for (const channel of channels) w.append(channel)
  if (w.offset % 2) w.u8(0)
  w.finishBlock(layerBlock)
  w.u32(0)
  if (files.length) {
    const { bytes } = encodeTag('lnk2', { linkedFiles: files }, width, height)
    w.ascii('8BIMlnk2')
    w.u32(bytes.length)
    w.append(bytes)
    w.reserve((4 - (bytes.length % 4)) % 4)
  }
  w.finishBlock(maskBlock)

  const merged = await renderArtboardCanvas(board)
  const preview = merged.getContext('2d')!.getImageData(0, 0, width, height)
  // Photoshop removes a white matte from partially transparent merged RGB samples.
  // Individual layers and their masks must retain their original straight channels.
  const rgba = preview.data
  for (let i = 0; i < rgba.length; i += 4) {
    const alpha = rgba[i + 3]!
    if (alpha && alpha !== 255) for (let c = i; c < i + 3; c++) rgba[c] = 255 - ((255 - rgba[c]!) * alpha) / 255
  }
  w.append(encodePlanes(preview, [0, 1, 2, -1]))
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
      window.confirm([...warnings.map(translateLabel), translateLabel('Export a layered PSD copy?')].join('\n\n')),
    )
    const outcome = await writeFileCopy(data, `${doc.metadata.title || 'Untitled'}.psd`, '.psd')
    if (outcome === 'verified') addToast(translateLabel('Layered PSD copy saved.'), 'success')
  } catch (error) {
    if (error instanceof Error && error.name === 'AbortError') return
    addToast(`${translateLabel('Could not export PSD:')} ${error instanceof Error ? error.message : error}`, 'error')
  }
}
