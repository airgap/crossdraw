import { hexToRgba } from '@/math/color'
import type { Effect } from '@/types'

type Style = Extract<Effect['params'], { kind: 'inner-glow' | 'edge-stroke' | 'gradient-map' }>

/** A two-pass chamfer distance avoids a radius² neighborhood search for every output pixel. */
export function applyEdgeStyle(image: ImageData, style: Style, opacity: number) {
  const { width: w, height: h, data } = image
  const from = hexToRgba(style.color)
  const to = hexToRgba(style.kind === 'inner-glow' ? style.color : (style.endColor ?? style.color))
  if (style.kind === 'gradient-map') {
    for (let i = 0; i < data.length; i += 4) {
      const t = (data[i]! * 0.299 + data[i + 1]! * 0.587 + data[i + 2]! * 0.114) / 255
      data[i] = from.r + (to.r - from.r) * t
      data[i + 1] = from.g + (to.g - from.g) * t
      data[i + 2] = from.b + (to.b - from.b) * t
    }
    return image
  }
  const inside = (i: number) => data[i * 4 + 3]! >= 128
  const distances = new Float32Array(w * h).fill(Infinity)
  const diagonal = Math.SQRT2
  function relax(i: number, j: number, step: number) {
    const d = inside(i) === inside(j) ? distances[j]! + step : step / 2
    if (d < distances[i]!) distances[i] = d
  }
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const i = y * w + x
      if ((!x || !y || x === w - 1 || y === h - 1) && inside(i)) distances[i] = 0.5
      if (x) relax(i, i - 1, 1)
      if (y) {
        relax(i, i - w, 1)
        if (x) relax(i, i - w - 1, diagonal)
        if (x < w - 1) relax(i, i - w + 1, diagonal)
      }
    }
  for (let y = h - 1; y >= 0; y--)
    for (let x = w - 1; x >= 0; x--) {
      const i = y * w + x
      if (x < w - 1) relax(i, i + 1, 1)
      if (y < h - 1) {
        relax(i, i + w, 1)
        if (x) relax(i, i + w - 1, diagonal)
        if (x < w - 1) relax(i, i + w + 1, diagonal)
      }
    }
  for (let i = 0; i < distances.length; i++) {
    const j = i * 4
    const d = distances[i]!
    const alpha = data[j + 3]! / 255
    let amount = opacity
    if (style.kind === 'inner-glow') {
      if (!inside(i) || d >= style.size) continue
      amount *= Math.min(1, (1 - d / style.size) / Math.max(0.001, 1 - style.choke))
    } else {
      if (style.position !== 'center' && (style.position === 'inside') !== inside(i)) continue
      const radius = style.position === 'center' ? style.size / 2 : style.size
      amount *= Math.max(0, Math.min(1, radius + 0.5 - d))
    }
    if (!amount) continue
    const t = (i % w) / Math.max(1, w - 1)
    const outAlpha = inside(i) ? alpha : amount + alpha * (1 - amount)
    const ratio = inside(i) ? amount : amount / outAlpha
    const channel = (value: number, lo: number, hi: number) => {
      let color = lo + (hi - lo) * t
      if (style.kind === 'inner-glow') {
        if (style.blendMode === 'screen') color = 255 - ((255 - color) * (255 - value)) / 255
        if (style.blendMode === 'multiply') color = (color * value) / 255
      }
      return value * (1 - ratio) + color * ratio
    }
    data[j] = channel(data[j]!, from.r, to.r)
    data[j + 1] = channel(data[j + 1]!, from.g, to.g)
    data[j + 2] = channel(data[j + 2]!, from.b, to.b)
    data[j + 3] = outAlpha * 255
  }
  return image
}
