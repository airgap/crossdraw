import { infoHandlersMap } from 'ag-psd/dist/additionalInfo'
import { createReader } from 'ag-psd/dist/psdReader'
import { createWriter, getWriterBufferNoCopy } from 'ag-psd/dist/psdWriter'
import type { Color, LayerAdditionalInfo, LinkedFile, LayerTextData, TextStyle } from 'ag-psd'
import { hexToRgb, rgbToHex } from '@/color/color-spaces'
import type { TextLayer, VectorLayer, CharacterStyleRange, Path, Stroke, Transform } from '@/types'

// Use the pinned descriptor codecs on bounded tag payloads. The PSD reader owns
// all channel data, including ZIP prediction, printer profiles and staged masks.
export function decodeTags(tags: Map<string, Uint8Array>, width: number, height: number) {
  const info: LayerAdditionalInfo & { linkedFiles?: LinkedFile[] } = {}
  for (const [key, bytes] of tags) {
    if (key === 'lrFX' && (tags.has('lfx2') || tags.has('lmfx'))) continue
    const reader = createReader(bytes.buffer, bytes.byteOffset, bytes.byteLength)
    reader.strict = true
    reader.totalMemoryLimit = 64 * 1024 * 1024
    infoHandlersMap[key]!.read(reader, info, () => bytes.length - reader.offset, { width, height }, {})
    if (reader.offset !== bytes.length) throw Error('Invalid PSD descriptor length for ' + key)
  }
  return info
}

export function encodeTag(
  key: string,
  info: LayerAdditionalInfo & { linkedFiles?: LinkedFile[] },
  width: number,
  height: number,
) {
  const w = createWriter()
  infoHandlersMap[key]!.write(w, info, { width, height }, { layerIds: new Set(), layerToId: new Map() })
  return { key, bytes: getWriterBufferNoCopy(w) }
}

export function psdColor(hex: string) {
  if (!/^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(hex)) throw Error('PSD editable layers require solid RGB colors.')
  const [r, g, b] = hexToRgb(hex)
  return { r, g, b }
}

export function rgb(color: Color) {
  if ('r' in color && (!('a' in color) || color.a === 255)) return rgbToHex(color.r, color.g, color.b)
  if ('fr' in color) return rgbToHex(color.fr * 255, color.fg * 255, color.fb * 255)
  if ('k' in color && !('c' in color)) return rgbToHex(color.k, color.k, color.k)
  throw Error('Unsupported PSD layer color. Convert layer colors to RGB first.')
}

function characterStyle(style: TextStyle) {
  const properties: Omit<CharacterStyleRange, 'start' | 'end'> = {}
  if (style.font) properties.fontFamily = style.font.name
  if (style.fontSize !== undefined) properties.fontSize = style.fontSize
  if (style.fillColor) properties.color = rgb(style.fillColor)
  if (style.fauxBold !== undefined) properties.fontWeight = style.fauxBold ? 'bold' : 'normal'
  if (style.fauxItalic !== undefined) properties.fontStyle = style.fauxItalic ? 'italic' : 'normal'
  if (style.underline || style.strikethrough) properties.textDecoration = style.underline ? 'underline' : 'line-through'
  return properties
}

export function importType(t: LayerTextData, warnings: Set<string>) {
  if (
    t.textOnPath ||
    t.orientation === 'vertical' ||
    (t.warp?.style && t.warp.style !== 'none') ||
    t.paragraphStyleRuns?.length
  )
    return
  const [a, b, c, d, tx, ty] = t.transform!
  if (!t.transform!.every(Number.isFinite) || a! <= 0 || d! <= 0 || b || c) return
  const style = { ...t.style, ...t.styleRuns?.[0]?.style }
  // Photoshop's default character sheet uses 12 pt when a run omits FontSize.
  const size = style.fontSize ?? 12
  if (!style.font?.name || !(size > 0 && size <= 16384) || style.strokeFlag || style.fillFlag === false) return
  const box = t.shapeType === 'box'
  const [left, top, right, bottom] = t.boxBounds ?? [0, 0, 0, 0]
  if (box && (!(right! > left!) || !(bottom! > top!))) return
  const paragraph = t.paragraphStyle
  const align = paragraph?.justification ?? 'left'
  const ranges: CharacterStyleRange[] = []
  let start = 0
  for (const run of t.styleRuns ?? []) {
    const end = start + run.length
    if (end > t.text.length || end <= start) throw Error('Invalid PSD character style range')
    const props = characterStyle(run.style)
    if (Object.keys(props).length) ranges.push({ start, end, ...props })
    start = end
  }
  warnings.add('Editable text may reflow when fonts, baseline metrics or typesetting differ.')
  if (ranges.length) warnings.add('Character styles are retained. Some text previews use the first style.')
  const transform: Transform = {
    x: tx! + left! * a!,
    y: ty! + (box ? top! : -size) * d!,
    scaleX: a!,
    scaleY: d!,
    rotation: 0,
  }
  return {
    type: 'text' as const,
    text: t.text,
    transform,
    fontFamily: style.font.name,
    fontSize: size,
    fontWeight: style.fauxBold ? ('bold' as const) : ('normal' as const),
    fontStyle: style.fauxItalic ? ('italic' as const) : ('normal' as const),
    textAlign: align === 'left' || align === 'center' || align === 'right' ? align : ('justify' as const),
    color: style.fillColor ? rgb(style.fillColor) : '#000000',
    textMode: box ? ('area' as const) : ('point' as const),
    ...(box ? { textWidth: right! - left!, textHeight: bottom! - top! } : {}),
    lineHeight: !style.autoLeading && style.leading ? style.leading / size : (paragraph?.autoLeading ?? 1.2),
    letterSpacing: ((style.tracking ?? 0) * size) / 1000,
    baselineShift: style.baselineShift ?? 0,
    textDecoration: style.underline
      ? ('underline' as const)
      : style.strikethrough
        ? ('line-through' as const)
        : ('none' as const),
    ...(ranges.length ? { characterStyles: ranges } : {}),
  }
}

export function exportType(layer: TextLayer, x: number, y: number, index: number): LayerTextData | undefined {
  const { fontSize: size, transform: t } = layer
  if (
    layer.pathReference ||
    layer.textOrientation === 'vertical' ||
    layer.characterTransforms?.length ||
    layer.textWarp ||
    layer.fontVariationAxes?.length ||
    layer.openTypeFeatures ||
    layer.wordSpacing ||
    layer.paragraphIndent ||
    layer.paragraphSpacing ||
    (layer.textTransform && layer.textTransform !== 'none') ||
    (layer.columns ?? 1) > 1 ||
    t.rotation ||
    t.skewX ||
    t.skewY ||
    t.scaleX <= 0 ||
    t.scaleY <= 0 ||
    layer.text.includes('\r') ||
    layer.text.endsWith('\n')
  )
    return
  const box = layer.textMode === 'area'
  if (box && (!layer.textWidth || !layer.textHeight)) return
  const style: TextStyle = {
    font: { name: layer.fontFamily },
    fontSize: size,
    fauxBold: layer.fontWeight === 'bold',
    fauxItalic: layer.fontStyle === 'italic',
    fillColor: psdColor(layer.color),
    autoLeading: false,
    leading: layer.lineHeight * size,
    tracking: (layer.letterSpacing * 1000) / size,
    baselineShift: layer.baselineShift ?? 0,
    underline: layer.textDecoration === 'underline',
    strikethrough: layer.textDecoration === 'line-through',
  }
  const styleRuns: NonNullable<LayerTextData['styleRuns']> = []
  let start = 0
  for (const range of layer.characterStyles ?? []) {
    if (range.start < start || range.end <= range.start || range.end > layer.text.length) return
    if (range.start > start) styleRuns.push({ length: range.start - start, style })
    const current = { ...style }
    if (range.fontFamily) current.font = { name: range.fontFamily }
    if (range.fontSize) current.fontSize = range.fontSize
    if (range.color) current.fillColor = psdColor(range.color)
    if (range.fontWeight) current.fauxBold = range.fontWeight === 'bold'
    if (range.fontStyle) current.fauxItalic = range.fontStyle === 'italic'
    if (range.textDecoration) {
      current.underline = range.textDecoration === 'underline'
      current.strikethrough = range.textDecoration === 'line-through'
    }
    styleRuns.push({ length: range.end - range.start, style: current })
    start = range.end
  }
  if (styleRuns.length && start < layer.text.length) styleRuns.push({ length: layer.text.length - start, style })
  return {
    text: layer.text,
    index,
    style,
    styleRuns,
    paragraphStyle: { justification: layer.textAlign === 'justify' ? 'justify-left' : layer.textAlign },
    shapeType: box ? 'box' : 'point',
    ...(box ? { boxBounds: [0, 0, layer.textWidth!, layer.textHeight!] } : {}),
    // Point type originates on the first baseline. Crossdraw positions the text box at its top.
    transform: [t.scaleX, 0, 0, t.scaleY, x, y + (box ? 0 : size * t.scaleY)],
  }
}

export function importShape(info: LayerAdditionalInfo, path: Path) {
  const s = info.vectorStroke,
    f = info.vectorFill
  if (f?.type !== 'color') return
  let stroke: Stroke | null = null
  if (s?.strokeEnabled) {
    if (
      s.content?.type !== 'color' ||
      s.lineWidth?.units !== 'Pixels' ||
      s.lineDashOffset?.value ||
      s.blendMode !== 'normal' ||
      s.lineDashSet?.some((d) => d.units !== 'Pixels')
    )
      return
    stroke = {
      color: rgb(s.content.color),
      width: s.lineWidth.value,
      opacity: s.opacity!,
      position: s.lineAlignment!,
      linecap: s.lineCapType!,
      linejoin: s.lineJoinType!,
      miterLimit: s.miterLimit!,
      dasharray: s.lineDashSet?.map((d) => d.value),
    }
  }
  return {
    type: 'vector' as const,
    paths: [path],
    fill: s?.fillEnabled === false ? null : { type: 'solid' as const, color: rgb(f.color), opacity: 1 },
    stroke,
  }
}

export function exportShape(layer: VectorLayer): LayerAdditionalInfo | undefined {
  const { stroke: s, fill: f } = layer
  if (
    (!f && !s) ||
    (f && (f.type !== 'solid' || f.opacity !== 1 || !f.color)) ||
    s?.wiggle?.enabled ||
    s?.widthProfile?.length
  )
    return
  const fill = psdColor(f?.color ?? s!.color)
  const info: LayerAdditionalInfo = { vectorFill: { type: 'color', color: fill } }
  if (s)
    info.vectorStroke = {
      strokeEnabled: true,
      fillEnabled: !!f,
      lineWidth: { units: 'Pixels', value: s.width },
      lineAlignment: s.position,
      lineCapType: s.linecap,
      lineJoinType: s.linejoin,
      miterLimit: s.miterLimit,
      lineDashSet: s.dasharray?.map((value) => ({ units: 'Pixels', value })),
      blendMode: 'normal',
      opacity: s.opacity,
      content: { type: 'color', color: psdColor(s.color) },
    }
  return info
}
