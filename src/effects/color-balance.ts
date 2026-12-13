import type { BalanceShift, ColorBalanceParams } from '@/types'

export function toneChannels(value: BalanceShift): [number, number, number] {
  // Single-value adjustments in existing drawings shift red against green and blue.
  return typeof value === 'number' ? [value, -value * 0.5, -value * 0.5] : value
}

export function applyColorBalance(data: Uint8ClampedArray, p: ColorBalanceParams) {
  const dark = toneChannels(p.shadows)
  const mid = toneChannels(p.midtones)
  const light = toneChannels(p.highlights)
  const shifted = new Float64Array(3)
  for (let i = 0; i < data.length; i += 4) {
    const lum = (data[i]! * 0.299 + data[i + 1]! * 0.587 + data[i + 2]! * 0.114) / 255
    const shadowW = Math.max(0, 1 - lum * 3)
    const highlightW = Math.max(0, lum * 3 - 2)
    const midW = 1 - shadowW - highlightW
    for (let c = 0; c < 3; c++) {
      shifted[c] = data[i + c]! + (dark[c]! * shadowW + mid[c]! * midW + light[c]! * highlightW)
    }
    if (p.preserveLuminosity) {
      // Compress chroma around the original gray when clipping would change luminosity.
      const gray = lum * 255
      const mean = shifted[0]! * 0.299 + shifted[1]! * 0.587 + shifted[2]! * 0.114
      const low = mean - Math.min(shifted[0]!, shifted[1]!, shifted[2]!)
      const high = Math.max(shifted[0]!, shifted[1]!, shifted[2]!) - mean
      const scale = Math.min(low > gray ? gray / low : 1, high > 255 - gray ? (255 - gray) / high : 1)
      for (let c = 0; c < 3; c++) shifted[c] = gray + (shifted[c]! - mean) * scale
    }
    for (let c = 0; c < 3; c++) data[i + c] = shifted[c]!
  }
}
