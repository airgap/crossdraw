import { getRasterCanvas } from '@/store/raster-data'
import type { FillLayer } from '@/types'

export function renderPattern(ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D, layer: FillLayer) {
  if (!layer.patternImageId) return
  const image = getRasterCanvas(layer.patternImageId)
  if (!image) throw new Error('Missing pattern image')
  const pattern = ctx.createPattern(image, 'repeat')!
  pattern.setTransform(new DOMMatrix().rotate(layer.patternRotation ?? 0).scale(layer.patternScale ?? 1))
  ctx.fillStyle = pattern
  ctx.fillRect(0, 0, ctx.canvas.width, ctx.canvas.height)
}
