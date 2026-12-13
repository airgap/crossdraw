import { create } from 'zustand'
import { getRasterData } from '@/store/raster-data'

type Source = { documentId: string; chunkId: string; label: string; pixels: ImageData }

export const useHistoryBrush = create<{ source: Source | null }>(() => ({ source: null }))

export function sampleHistory(documentId: string, chunkId: string, label: string) {
  const image = getRasterData(chunkId)
  if (!image) throw new Error('Missing history source pixels')
  if (image.data.byteLength > 64 * 1024 * 1024) throw new Error('History brush source exceeds 64 MiB.')
  const pixels = new ImageData(image.data.slice(), image.width, image.height)
  useHistoryBrush.setState({ source: { documentId, chunkId, label, pixels } })
}

export function restoreDab(
  target: ImageData,
  source: ImageData,
  dab: ImageData,
  ox: number,
  oy: number,
  alphaLock = false,
  selection?: Uint8Array,
) {
  const left = Math.round(ox),
    top = Math.round(oy)
  for (let y = Math.max(0, -top); y < Math.min(dab.height, target.height - top); y++) {
    for (let x = Math.max(0, -left); x < Math.min(dab.width, target.width - left); x++) {
      const i = ((top + y) * target.width + left + x) * 4
      const strength = (dab.data[(y * dab.width + x) * 4 + 3]! / 255) * (selection ? selection[i / 4]! / 255 : 1)
      if (!strength || (alphaLock && (!target.data[i + 3] || !source.data[i + 3]))) continue
      const a = target.data[i + 3]! * (1 - strength)
      const b = source.data[i + 3]! * strength
      for (let c = i; c < i + 3; c++) target.data[c] = a + b ? (a * target.data[c]! + b * source.data[c]!) / (a + b) : 0
      if (!alphaLock) target.data[i + 3] = a + b
    }
  }
}
