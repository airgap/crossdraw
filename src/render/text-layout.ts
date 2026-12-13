import { flattenPath } from './variable-stroke'
import { vectorPivot } from './vector-transform'
import { getPointOnPolyline, polylineLength } from '@/tools/text-on-path'
import type { PathText } from '@/fonts/glyph-paths'
import type { TextLayer, VectorLayer } from '@/types'

export function layoutText(layer: TextLayer, measure: (text: string) => number) {
  const lineHeight = layer.fontSize * (layer.lineHeight ?? 1.4)
  const area = layer.textMode === 'area' && !!layer.textWidth
  const columns = area ? Math.max(1, layer.columns ?? 1) : 1
  const gap = layer.columnGap ?? 16
  const width = area ? (layer.textWidth! - (columns - 1) * gap) / columns : 0
  const maxLines = area && layer.textHeight ? Math.max(1, Math.floor(layer.textHeight / lineHeight)) : Infinity
  const letter = layer.letterSpacing ?? 0
  const word = layer.wordSpacing ?? 0
  const runs: { text: string; x: number; y: number; line: number; start: number; width: number }[] = []
  let line = 0
  function advance(text: string) {
    return measure(text) + Math.max(0, [...text].length - 1) * letter + (text.match(/ /g)?.length ?? 0) * word
  }
  function emit(text: string, start: number, last: boolean) {
    const column = Math.floor(line / maxLines)
    if (column >= columns) return
    const y = (line % maxLines) * lineHeight - (layer.baselineShift ?? 0)
    const extra = width - advance(text)
    const spaces = text.match(/ /g)?.length ?? 0
    // A paragraph's final line keeps its natural word spacing.
    const justify = layer.textAlign === 'justify' && !last && spaces > 0 ? Math.max(0, extra) / spaces : 0
    let x =
      column * (width + gap) + (layer.textAlign === 'center' ? extra / 2 : layer.textAlign === 'right' ? extra : 0)
    const parts = justify || word ? text.split(' ') : [text]
    for (const part of parts) {
      const size = advance(part)
      runs.push({ text: part, x, y, line, start, width: size })
      x += size + advance(' ') + justify + (part.length ? 2 : 1) * letter
      start += part.length + 1
    }
    line++
  }
  let offset = 0
  for (const paragraph of layer.text.split('\n')) {
    let start = 0
    if (area) {
      let end = 0
      for (const part of paragraph.split(' ')) {
        const next = end + part.length
        if (end > start && advance(paragraph.slice(start, next)) > width) {
          emit(paragraph.slice(start, end - 1), offset + start, false)
          start = end
        }
        end = next + 1
      }
    }
    emit(paragraph.slice(start), offset + start, true)
    offset += paragraph.length + 1
  }
  return runs
}

export function drawHorizontalText(
  ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D,
  layer: TextLayer,
  font: PathText | null,
  guide?: VectorLayer,
) {
  const measure = (text: string) => (font ? font.measureWidth(text) : ctx.measureText(text).width)
  const letter = layer.letterSpacing ?? 0
  ctx.textAlign = 'left'
  function draw(text: string, x: number, y: number) {
    if (font) font.fillText(ctx as CanvasRenderingContext2D, text, x, y, letter)
    else if (!letter) ctx.fillText(text, x, y)
    else
      for (const char of text) {
        ctx.fillText(char, x, y)
        x += measure(char) + letter
      }
  }
  const path = guide?.paths[layer.pathIndex ?? 0]
  if (guide) {
    const t = path ? guide.transform : layer.transform
    const pivot = path && vectorPivot(guide)
    ctx.translate(t.x, t.y)
    if (pivot) ctx.translate(pivot.x, pivot.y)
    ctx.scale(t.scaleX, t.scaleY)
    ctx.rotate((t.rotation * Math.PI) / 180)
    if (t.skewX || t.skewY) {
      const sx = Math.tan(((t.skewX ?? 0) * Math.PI) / 180)
      const sy = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
      ctx.transform(1, sy, sx, 1, 0, 0)
    }
    if (pivot) ctx.translate(-pivot.x, -pivot.y)
  }
  if (path) {
    const points = flattenPath(path)
    const length = polylineLength(points)
    const chars = [...layer.text.replaceAll('\n', ' ')]
    const advances = chars.map((ch) => measure(ch) + letter + (ch === ' ' ? (layer.wordSpacing ?? 0) : 0))
    const total = advances.reduce((a, b) => a + b, 0)
    let distance =
      (layer.pathOffset ?? 0) * length -
      (layer.textAlign === 'center' ? total / 2 : layer.textAlign === 'right' ? total : 0)
    for (const [i, char] of chars.entries()) {
      const center = distance + advances[i]! / 2
      distance += advances[i]!
      if (center < 0 || center > length) continue
      const point = getPointOnPolyline(points, center)
      if (!point) continue
      ctx.save()
      ctx.translate(point.x, point.y)
      ctx.rotate(point.angle)
      draw(char, -measure(char) / 2, -layer.fontSize - (layer.baselineShift ?? 0))
      ctx.restore()
    }
    return
  }
  if (layer.textMode === 'area' && layer.textWidth && layer.textHeight) {
    ctx.beginPath()
    ctx.rect(0, 0, layer.textWidth, layer.textHeight)
    ctx.clip()
  }
  let previous = -1
  for (const run of layoutText(layer, measure)) {
    let x = run.x
    if (layer.opticalMarginAlignment && previous !== run.line && run.text) {
      const first = run.text[0]!
      const factor = /["'“”‘’]/.test(first)
        ? 1
        : /[.,-]/.test(first)
          ? 0.5
          : /[–—]/.test(first)
            ? 0.7
            : /[()]/.test(first)
              ? 0.6
              : 0
      x -= factor * measure(first)
    }
    draw(run.text, x, run.y)
    previous = run.line
  }
}
