import { hexToRgba } from '@/math/color'
import { rasterizePolygon } from '@/tools/polygonal-lasso'
import { setSelectionMask, type SelectionMask } from '@/tools/raster-selection'
import { create } from 'zustand'

type Point = { x: number; y: number }

export const usePaintSelection = create<{
  boardId: string
  points: Point[]
  mask: SelectionMask | null
}>(() => ({ boardId: '', points: [], mask: null }))

export function selectPaintArea(boardId: string, width: number, height: number, points: Point[]) {
  const mask = points.length >= 3 ? rasterizePolygon(points, width, height) : null
  setSelectionMask(mask)
  usePaintSelection.setState({ boardId, points, mask })
}

export function transformPaintArea(dx: number, dy: number, scale: number) {
  const { boardId, points, mask } = usePaintSelection.getState()
  if (!mask) return
  const cx = points.reduce((sum, p) => sum + p.x, 0) / points.length
  const cy = points.reduce((sum, p) => sum + p.y, 0) / points.length
  selectPaintArea(
    boardId,
    mask.width,
    mask.height,
    points.map((p) => ({ x: cx + (p.x - cx) * scale + dx, y: cy + (p.y - cy) * scale + dy })),
  )
}

export function paintSelection(boardId: string, width: number, height: number) {
  const area = usePaintSelection.getState()
  return area.boardId === boardId && area.mask?.width === width && area.mask.height === height
    ? area.mask.data
    : undefined
}

/** Four-connected fill against premultiplied color, so invisible RGB doesn't form barriers. */
export function floodRegion(image: ImageData, x: number, y: number, tolerance: number, gap: number, expand: number) {
  const { data, width, height } = image
  const n = width * height
  const seed = y * width + x
  const pixels = new Uint8Array(n)
  if (x < 0 || x >= width || y < 0 || y >= height) return pixels
  const a = data[seed * 4 + 3]!
  const r = data[seed * 4]! * a,
    g = data[seed * 4 + 1]! * a,
    b = data[seed * 4 + 2]! * a
  for (let i = 0; i < n; i++) {
    const alpha = data[i * 4 + 3]!
    if (
      Math.abs(alpha - a) <= tolerance &&
      Math.abs(data[i * 4]! * alpha - r) <= tolerance * 255 &&
      Math.abs(data[i * 4 + 1]! * alpha - g) <= tolerance * 255 &&
      Math.abs(data[i * 4 + 2]! * alpha - b) <= tolerance * 255
    )
      pixels[i] = 1
  }
  if (gap > 0) {
    // Close only bounded holes. A separate value prevents each bridged pixel growing another bridge.
    for (const stride of [1, width]) {
      const span = stride === 1 ? width : height
      for (let row = 0; row < n / span; row++) {
        let previous = -1
        for (let j = 0; j < span; j++) {
          const i = (stride === 1 ? row * width : row) + j * stride
          if (pixels[i] !== 0) continue
          if (previous >= 0 && j - previous - 1 <= gap) {
            for (let k = 1; k < j - previous; k++) pixels[i - k * stride] = 2
          }
          previous = j
        }
      }
    }
  }
  const queue = new Int32Array(n)
  let size = 0
  const add = (i: number, edge: boolean) => {
    if (edge ? pixels[i] === 255 || pixels[i] === 1 : pixels[i] !== 1) return
    pixels[i] = 255
    queue[size++] = i
  }
  const adjacent = (i: number, edge: boolean) => {
    if (i >= width) add(i - width, edge)
    if (i < n - width) add(i + width, edge)
    if (i % width) add(i - 1, edge)
    if (i % width < width - 1) add(i + 1, edge)
  }
  add(seed, false)
  let next = 0
  while (next < size) adjacent(queue[next++]!, false)
  // Grow into the ink only, never into an unvisited region on its far side.
  let start = 0
  for (let i = 0; i < expand; i++) {
    const limit = size
    while (start < limit) adjacent(queue[start++]!, true)
  }
  for (let i = 0; i < n; i++) if (pixels[i] !== 255) pixels[i] = 0
  return pixels
}

export function paintRegion(
  before: ImageData,
  region: Uint8Array,
  color: string,
  alphaLock: boolean,
  selection?: Uint8Array,
) {
  const { r, g, b, a } = hexToRgba(color)
  const pixels = new ImageData(before.data.slice(), before.width, before.height)
  const data = pixels.data
  for (let i = 0; i < region.length; i++) {
    const amount = a * (region[i]! / 255) * (selection ? selection[i]! / 255 : 1)
    if (!amount) continue
    const index = i * 4
    const original = data[index + 3]! / 255
    if (alphaLock && !original) continue
    const alpha = alphaLock ? original : amount + original * (1 - amount)
    const ratio = alphaLock ? amount : amount / alpha
    data[index] = r * ratio + data[index]! * (1 - ratio)
    data[index + 1] = g * ratio + data[index + 1]! * (1 - ratio)
    data[index + 2] = b * ratio + data[index + 2]! * (1 - ratio)
    data[index + 3] = alpha * 255
  }
  return pixels
}
