import { applyEffects, hasActiveEffects } from '@/effects/render-effects'
import { applyAdjustment } from '@/effects/adjustments'
import { applyFilterLayerToCanvas } from '@/effects/filter-layer'
import { segmentsToPath2D } from '@/math/path'
import { compositeImageData, isCustomBlendMode } from '@/render/blend-modes'
import { acquireCanvas, releaseCanvas } from '@/render/canvas-pool'
import { textGuides } from '@/tools/text-on-path'
import type { Layer, Transform, VectorLayer } from '@/types'

type Context = OffscreenCanvasRenderingContext2D
type Paint = (ctx: Context, layer: Layer, guide?: VectorLayer) => void

function buffer(ctx: Context) {
  const { width, height } = ctx.canvas
  const canvas = acquireCanvas(width, height)
  const target = canvas.getContext('2d')!
  target.setTransform(1, 0, 0, 1, 0, 0)
  target.globalAlpha = 1
  target.globalCompositeOperation = 'source-over'
  target.clearRect(0, 0, width, height)
  return target
}

function transform(ctx: Context, ancestors: Transform[]) {
  for (const t of ancestors) {
    ctx.translate(t.x, t.y)
    ctx.scale(t.scaleX, t.scaleY)
    if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)
    if (t.skewX || t.skewY)
      ctx.transform(1, Math.tan(((t.skewY ?? 0) * Math.PI) / 180), Math.tan(((t.skewX ?? 0) * Math.PI) / 180), 1, 0, 0)
  }
}

function coverage(ctx: Context, layer: Layer, paint: Paint, ancestors: Transform[]) {
  const mask = layer.mask!
  const maskCtx = buffer(ctx)
  const { width, height } = ctx.canvas
  maskCtx.save()
  if (layer.maskDefault) {
    maskCtx.fillStyle = `rgb(${layer.maskDefault},${layer.maskDefault},${layer.maskDefault})`
    maskCtx.fillRect(0, 0, width, height)
  }
  if (mask.type === 'vector' && layer.maskType !== 'alpha') {
    transform(maskCtx, ancestors)
    transform(maskCtx, [mask.transform])
    for (const path of mask.paths) maskCtx.clip(segmentsToPath2D(path.segments), path.fillRule ?? 'nonzero')
    maskCtx.setTransform(1, 0, 0, 1, 0, 0)
    maskCtx.fillStyle = 'white'
    maskCtx.fillRect(0, 0, width, height)
  } else {
    // A group mask needs the same child transforms, nested masks and opacity as a visible group.
    compositeLayers(maskCtx, [mask], paint, ancestors)
  }
  maskCtx.restore()
  const maskData = maskCtx.getImageData(0, 0, width, height).data
  releaseCanvas(maskCtx.canvas)
  for (let i = 0; i < maskData.length; i += 4) {
    const luminance = 0.299 * maskData[i]! + 0.587 * maskData[i + 1]! + 0.114 * maskData[i + 2]!
    maskData[i + 3] = (maskData[i + 3]! * luminance) / 255
  }
  return maskData
}

// A pass-through group modifies the backdrop itself. Source-over would count that backdrop twice.
function mixBackdrop(ctx: Context, result: Context, opacity: number, mask?: Uint8ClampedArray) {
  const { width, height } = ctx.canvas
  const base = ctx.getImageData(0, 0, width, height)
  const pixels = base.data
  const after = result.getImageData(0, 0, width, height).data
  for (let i = 0; i < pixels.length; i += 4) {
    const weight = opacity * (mask ? mask[i + 3]! / 255 : 1)
    const beforeAlpha = pixels[i + 3]! * (1 - weight)
    const afterAlpha = after[i + 3]! * weight
    const alpha = beforeAlpha + afterAlpha
    if (alpha) {
      for (let c = i; c < i + 3; c++) pixels[c] = (pixels[c]! * beforeAlpha + after[c]! * afterAlpha) / alpha
    }
    pixels[i + 3] = alpha
  }
  ctx.putImageData(base, 0, 0)
}

function composite(ctx: Context, result: Context, layer: Layer) {
  if (isCustomBlendMode(layer.blendMode)) {
    const { width, height } = ctx.canvas
    const pixels = ctx.getImageData(0, 0, width, height)
    compositeImageData(pixels, result.getImageData(0, 0, width, height), layer.blendMode, layer.opacity)
    ctx.putImageData(pixels, 0, 0)
    return
  }
  ctx.save()
  ctx.globalAlpha = layer.opacity
  ctx.globalCompositeOperation =
    layer.blendMode === 'normal' || layer.blendMode === 'pass-through'
      ? 'source-over'
      : (layer.blendMode as GlobalCompositeOperation)
  ctx.drawImage(result.canvas, 0, 0)
  ctx.restore()
}

/** Coordinates stay in the artboard's pixel space so even deeply nested adjustments see the correct backdrop. */
export function compositeLayers(
  ctx: Context,
  layers: Layer[],
  paint: Paint,
  ancestors: Transform[] = [],
  root = { layers, ancestors },
) {
  const { width, height } = ctx.canvas
  for (let i = 0; i < layers.length; ) {
    const layer = layers[i++]!
    const clipStart = i
    while (layers[i]?.clipToBelow) i++
    if (!layer.visible || layer.clipToBelow || !layer.opacity) continue
    const clipped = i > clipStart
    const masked = layer.mask?.visible === true
    const styled = layer.effects && hasActiveEffects(layer.effects)
    const modifiesBackdrop =
      layer.type === 'adjustment' ||
      layer.type === 'filter' ||
      (layer.type === 'group' && layer.blendMode === 'pass-through' && !clipped && !styled)
    const isolate = modifiesBackdrop
      ? masked || layer.opacity !== 1
      : styled || layer.type === 'group' || clipped || masked || isCustomBlendMode(layer.blendMode)
    const target = isolate ? buffer(ctx) : ctx
    let placement = ancestors
    if (isolate && modifiesBackdrop) target.drawImage(ctx.canvas, 0, 0)
    if (layer.type === 'adjustment') {
      const image = target.getImageData(0, 0, width, height)
      applyAdjustment(image, layer)
      target.putImageData(image, 0, 0)
    } else if (layer.type === 'filter') {
      applyFilterLayerToCanvas(target, layer, width, height)
    } else if (layer.type === 'group') {
      compositeLayers(target, layer.children, paint, [...ancestors, layer.transform], root)
    } else {
      let guide: VectorLayer | undefined
      if (layer.type === 'text' && layer.pathReference) {
        for (const candidate of textGuides(root.layers)) {
          if (candidate.guide.id !== layer.pathReference) continue
          if (candidate.guide.paths[layer.pathIndex ?? 0]) {
            // The guide owns placement. Keep export scale and the text's own compositing order.
            placement = [...root.ancestors, ...candidate.parents.map((group) => group.transform)]
            guide = candidate.guide
          }
          break
        }
      }
      target.save()
      transform(target, placement)
      paint(
        target,
        isolate ? { ...layer, opacity: 1, blendMode: 'normal', mask: undefined, effects: [] } : layer,
        guide,
      )
      target.restore()
    }
    if (!isolate) continue
    if (styled) {
      // Effects use the composited silhouette, before sibling clipping and the layer's own mask.
      target.save()
      transform(target, placement)
      const matrix = target.getTransform()
      target.restore()
      const scale = Math.hypot(matrix.a, matrix.b)
      const effects = layer.effects!.map((effect) => {
        const p = effect.params
        if (p.kind === 'edge-stroke' || p.kind === 'inner-glow' || p.kind === 'bevel-emboss' || p.kind === 'satin') {
          const params = { ...p, size: p.size * scale }
          if (params.kind === 'satin') params.distance *= scale
          if (params.kind === 'bevel-emboss') params.soften *= scale
          return { ...effect, params }
        }
        return effect
      })
      const result = applyEffects(target.canvas, effects)
      if (result !== target.canvas) {
        target.clearRect(0, 0, width, height)
        target.drawImage(result, (width - result.width) / 2, (height - result.height) / 2)
      }
    }
    const mask = masked
      ? coverage(
          ctx,
          layer,
          paint,
          layer.type === 'group' && layer.comicFrame ? [...ancestors, layer.transform] : ancestors,
        )
      : undefined
    if (modifiesBackdrop) {
      mixBackdrop(ctx, target, layer.opacity, mask)
    } else {
      if (clipped || mask) {
        const image = target.getImageData(0, 0, width, height)
        const pixels = image.data
        if (clipped) {
          // Coverage belongs to the base alone. Blend colors first, then restore its original alpha once.
          const base = pixels.slice()
          for (let p = 3; p < pixels.length; p += 4) pixels[p] = 255
          target.putImageData(image, 0, 0)
          for (let j = clipStart; j < i; j++) {
            compositeLayers(target, [{ ...layers[j]!, clipToBelow: false }], paint, ancestors, root)
          }
          pixels.set(target.getImageData(0, 0, width, height).data)
          for (let p = 3; p < pixels.length; p += 4) pixels[p] = base[p]!
        }
        if (mask) {
          for (let p = 3; p < pixels.length; p += 4) pixels[p] = (pixels[p]! * mask[p]!) / 255
        }
        target.putImageData(image, 0, 0)
      }
      composite(ctx, target, layer)
    }
    releaseCanvas(target.canvas)
  }
}
