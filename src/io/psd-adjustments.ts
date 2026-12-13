import type { AdjustmentLayer, SelectiveColorAdjustment } from 'ag-psd'
import type { FilterParams, SelectiveColorEffectParams } from '@/types'
import { convertGrayOrLab } from './rgb-profile'
import { encodeTag, psdColor, rgb } from './psd-native'
import { defaultSelectiveColorParams } from '@/filters/selective-color'
import { parseCubeLUT } from '@/filters/lut'

const ranges = ['reds', 'yellows', 'greens', 'cyans', 'blues', 'magentas', 'whites', 'neutrals', 'blacks'] as const
const signed = (v: number) => Number.isInteger(v) && Math.abs(v) <= 100
const warning = 'Adjustment colors and interpolation may differ from Photoshop.'

// Adobe CUBE increments red first. The editor indexes its table with blue changing fastest.
function transpose(values: ArrayLike<number>, n: number) {
  if (!Number.isInteger(n) || n < 2 || n > 65 || values.length !== n * n * n * 3)
    throw Error('Unsupported PSD lookup table dimensions')
  const mapped: number[] = []
  for (let r = 0; r < n; r++)
    for (let g = 0; g < n; g++)
      for (let b = 0; b < n; b++) {
        const start = ((b * n + g) * n + r) * 3
        for (let i = 0; i < 3; i++) {
          const v = values[start + i]!
          if (!Number.isFinite(v)) throw Error('Invalid PSD lookup table entry')
          mapped.push(v)
        }
      }
  return mapped
}

export function writeAdjustment(p: FilterParams, warnings: Set<string>, width: number, height: number) {
  let key: string, adjustment: AdjustmentLayer
  if (p.kind === 'color-adjust' && p.adjustType === 'vibrance') {
    key = 'vibA'
    const value = p.vibranceAmount ?? 50
    const saturation = p.vibranceSaturation ?? 0
    if (!signed(value) || !signed(saturation)) return
    adjustment = { type: 'vibrance', vibrance: value, saturation }
  } else if (p.kind === 'brightness-contrast') {
    if (!signed(p.brightness) || !signed(p.contrast)) return
    key = 'brit'
    adjustment = { type: 'brightness/contrast', brightness: p.brightness, contrast: p.contrast, useLegacy: true }
  } else if (p.kind === 'exposure') {
    if (!(Math.abs(p.exposure) <= 20 && Math.abs(p.offset) <= 0.5 && p.gamma >= 0.01 && p.gamma <= 10)) return
    key = 'expA'
    adjustment = { type: 'exposure', exposure: p.exposure, offset: p.offset, gamma: p.gamma }
  } else if (p.kind === 'photo-filter') {
    if (!signed(p.density) || p.density < 0) return
    key = 'phfl'
    adjustment = {
      type: 'photo filter',
      color: psdColor(p.color),
      density: p.density / 100,
      preserveLuminosity: p.preserveLuminosity,
    }
  } else if (p.kind === 'black-white') {
    key = 'blwh'
    const { reds, yellows, greens, cyans, blues, magentas } = p
    if (![reds, yellows, greens, cyans, blues, magentas].every((v) => Number.isInteger(v) && Math.abs(v) <= 300)) return
    adjustment = {
      type: 'black & white',
      reds,
      yellows,
      greens,
      cyans,
      blues,
      magentas,
      useTint: p.tintColor !== undefined,
      tintColor: p.tintColor !== undefined ? psdColor(p.tintColor) : undefined,
    }
  } else if (p.kind === 'selective-color') {
    key = 'selc'
    const selective: SelectiveColorAdjustment = { type: 'selective color', mode: p.method ?? 'relative' }
    for (const range of ranges) {
      const { cyan: c, magenta: m, yellow: y, black: k } = p[range]
      if (![c, m, y, k].every(signed)) return
      selective[range] = { c, m, y, k }
    }
    adjustment = selective
  } else if (p.kind === 'gradient-map') {
    key = 'grdm'
    adjustment = {
      type: 'gradient map',
      name: 'Gradient',
      gradientType: 'solid',
      dither: false,
      reverse: false,
      smoothness: 1,
      colorStops: [p.color, p.endColor].map((c, location) => ({ location, color: psdColor(c), midpoint: 0.5 })),
      opacityStops: [0, 1].map((location) => ({ location, opacity: 1, midpoint: 0.5 })),
    }
  } else if (p.kind === 'lut') {
    key = 'clrL'
    const entries = transpose(p.lutData, p.size)
    const rows = ['LUT_3D_SIZE ' + p.size]
    for (let i = 0; i < entries.length; i += 3) rows.push(entries[i] + ' ' + entries[i + 1] + ' ' + entries[i + 2])
    const lut3DFileData = new TextEncoder().encode(rows.join('\n') + '\n')
    if (lut3DFileData.length > 16 * 1024 * 1024) throw Error('Oversized PSD lookup table')
    adjustment = {
      type: 'color lookup',
      name: 'Color lookup',
      lookupType: '3dlut',
      dataOrder: 'rgb',
      tableOrder: 'bgr',
      lutFormat: 'cube',
      lut3DFileData,
      lut3DFileName: 'Color lookup.cube',
      dither: false,
    }
  } else return
  warnings.add(warning)
  const tag = encodeTag(key, { adjustment }, width, height)
  if (tag.bytes.length % 4) {
    const padded = new Uint8Array(Math.ceil(tag.bytes.length / 4) * 4)
    padded.set(tag.bytes)
    tag.bytes = padded
  }
  return tag
}

export async function importAdjustment(p: AdjustmentLayer, warnings: Set<string>): Promise<FilterParams | undefined> {
  warnings.add(warning)
  if (p.type === 'vibrance') {
    if (!signed(p.saturation ?? 0) || !signed(p.vibrance ?? 0)) return
    return {
      kind: 'color-adjust',
      adjustType: 'vibrance',
      vibranceAmount: p.vibrance ?? 0,
      vibranceSaturation: p.saturation ?? 0,
    }
  }
  if (p.type === 'brightness/contrast' && !p.labColorOnly && !p.auto) {
    if (p.brightness === undefined || p.contrast === undefined || !signed(p.brightness) || !signed(p.contrast)) return
    if (!p.useLegacy) warnings.add('Brightness and contrast use a linear adjustment.')
    return { kind: 'brightness-contrast', brightness: p.brightness, contrast: p.contrast }
  }
  if (p.type === 'exposure') {
    const { exposure, offset, gamma } = p
    if (
      exposure === undefined ||
      offset === undefined ||
      gamma === undefined ||
      !(Math.abs(exposure) <= 20 && Math.abs(offset) <= 0.5 && gamma >= 0.00999999 && gamma <= 10)
    )
      return
    return { kind: 'exposure', exposure, offset, gamma }
  }
  if (p.type === 'photo filter' && p.color && p.density !== undefined) {
    const c = p.color
    let color: string
    if ('l' in c) {
      const lab = Uint8ClampedArray.of(c.l * 255, 128 + c.a * (c.a < 0 ? 128 : 127), 128 + c.b * (c.b < 0 ? 128 : 127))
      const result = await convertGrayOrLab(lab, 'Lab', undefined)
      color = rgb({ r: result[0]!, g: result[1]!, b: result[2]! })
    } else color = rgb(c)
    return {
      kind: 'photo-filter',
      color,
      density: Math.round(p.density * 100),
      preserveLuminosity: !!p.preserveLuminosity,
    }
  }
  if (p.type === 'black & white') {
    const { reds, yellows, greens, cyans, blues, magentas } = p
    if (
      reds === undefined ||
      yellows === undefined ||
      greens === undefined ||
      cyans === undefined ||
      blues === undefined ||
      magentas === undefined
    )
      return
    if (![reds, yellows, greens, cyans, blues, magentas].every((v) => Number.isInteger(v) && Math.abs(v) <= 300)) return
    if (p.useTint && !p.tintColor) return
    return {
      kind: 'black-white',
      reds,
      yellows,
      greens,
      cyans,
      blues,
      magentas,
      tintColor: p.useTint ? rgb(p.tintColor!) : undefined,
    }
  }
  if (p.type === 'selective color') {
    const output: SelectiveColorEffectParams = {
      kind: 'selective-color',
      ...defaultSelectiveColorParams(),
      method: p.mode,
    }
    for (const range of ranges) {
      const c = p[range]
      if (!c || ![c.c, c.m, c.y, c.k].every(signed)) return
      output[range] = { cyan: c.c, magenta: c.m, yellow: c.y, black: c.k }
    }
    return output
  }
  if (
    p.type === 'gradient map' &&
    p.gradientType === 'solid' &&
    p.colorStops?.length === 2 &&
    p.opacityStops?.every((s) => s.opacity === 1)
  ) {
    const [first, last] = p.colorStops
    if (first!.location !== 0 || last!.location !== 1 || first!.midpoint !== 0.5) return
    if (p.dither) warnings.add('Gradient map dithering is omitted.')
    return {
      kind: 'gradient-map',
      color: rgb(p.reverse ? last!.color : first!.color),
      endColor: rgb(p.reverse ? first!.color : last!.color),
    }
  }
  if (p.type === 'color lookup' && p.lookupType === '3dlut' && p.lutFormat === 'cube' && p.lut3DFileData) {
    if (p.dataOrder === 'bgr' || p.tableOrder === 'rgb') return
    const text = new TextDecoder().decode(p.lut3DFileData)
    for (const line of text.split(/\r?\n/)) {
      const [key, ...args] = line.trim().split(/\s+/)
      if (
        key === 'LUT_1D_SIZE' ||
        (key === 'DOMAIN_MIN' && args.some((v) => Number(v) !== 0)) ||
        (key === 'DOMAIN_MAX' && args.some((v) => Number(v) !== 1))
      )
        return
    }
    const lut = parseCubeLUT(text)
    if (lut.size > 65) return
    if (p.profile || p.dither)
      warnings.add('Color Lookup uses the embedded CUBE table. Dithering and separate profiles are omitted.')
    return { kind: 'lut', size: lut.size, lutData: transpose(lut.data, lut.size) }
  }
}
