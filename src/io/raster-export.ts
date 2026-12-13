import { smartCanvas } from '@/layers/smart-object'
import { renderPattern } from '@/render/pattern-fill'
import { vectorPivot } from '@/render/vector-transform'
import { segmentsToPath2D } from '@/math/path'
import { getRasterCanvas } from '@/store/raster-data'
import { drawHorizontalText } from '@/render/text-layout'
import { compositeLayers } from '@/render/layer-stack'
import { createCanvasGradient, renderBoxGradient } from '@/render/gradient'
import { renderMeshGradient } from '@/render/mesh-gradient'
import { renderVariableStroke } from '@/render/variable-stroke'
import { needsPathRendering, getPathText, ensurePathTextReady } from '@/fonts/glyph-paths'
import { encodeGIF } from '@/io/gif-encoder'
import { convertForPrint, workingProfile } from '@/io/rgb-profile'
import { embedPNGProfile } from '@/io/icc-profile'
import { encodeTIFF } from '@/io/tiff-encoder'
import type { DesignDocument, Layer, VectorLayer, RasterLayer, GroupLayer, Artboard, TextLayer } from '@/types'

export type ExportFormat = 'png' | 'jpeg' | 'webp' | 'gif' | 'tiff'

export interface ExportOptions {
  format: ExportFormat
  embedICC?: boolean
  printerProfile?: Uint8Array
  opaque?: boolean
  quality?: number // 0-1, for JPEG
  scale?: number // 1x, 2x (retina), etc.
}

export async function renderArtboardCanvas(artboard: Artboard, scale = 1) {
  // Pre-load fonts for text layers that use variable axes or OT features
  // so getPathText() returns ready=true synchronously during render.
  const textFamilies = new Set<string>()
  collectTextFamilies(artboard.layers, textFamilies)
  if (textFamilies.size > 0) {
    await Promise.all([...textFamilies].map((f) => ensurePathTextReady(f)))
  }

  return renderArtboardPixels(artboard, scale)
}

// SVG export is synchronous. Its raster portions share the PNG compositing path.
export function renderArtboardPixels(artboard: Artboard, scale = 1) {
  const canvas = new OffscreenCanvas(artboard.width * scale, artboard.height * scale)
  const ctx = canvas.getContext('2d')!
  ctx.save()
  ctx.scale(scale, scale)

  // Background
  ctx.fillStyle = artboard.backgroundColor
  ctx.fillRect(0, 0, artboard.width, artboard.height)

  ctx.restore()
  compositeLayers(
    ctx,
    artboard.layers,
    (target, layer) => renderLayer(target, layer, artboard),
    scale === 1 ? [] : [{ x: 0, y: 0, scaleX: scale, scaleY: scale, rotation: 0 }],
  )
  return canvas
}

export async function printSheet(
  doc: DesignDocument,
  board: Artboard,
  scale: number,
  printer: Uint8Array,
  proof = false,
) {
  const canvas = await renderArtboardCanvas(board, scale)
  const { width, height } = canvas
  const ctx = canvas.getContext('2d')!
  ctx.globalCompositeOperation = 'destination-over'
  ctx.fillStyle = '#ffffff'
  ctx.fillRect(0, 0, width, height)
  const pixels = ctx.getImageData(0, 0, width, height)
  const inks = await convertForPrint(pixels, workingProfile(doc.metadata).data, printer, proof)
  return { width, height, inks }
}

export async function exportArtboardToBlob(
  doc: DesignDocument,
  options: ExportOptions,
  artboardId?: string,
): Promise<Blob> {
  const artboard = artboardId ? doc.artboards.find((a) => a.id === artboardId) : doc.artboards[0]

  if (!artboard) throw new Error('No artboard found')

  if (options.printerProfile) {
    if (options.format !== 'tiff' && options.format !== 'png')
      throw new Error('Use TIFF for CMYK output or PNG to proof.')
    const scale = options.scale ?? 1
    const sheet = await printSheet(doc, artboard, scale, options.printerProfile, options.format === 'png')
    if (options.format === 'tiff') {
      const bytes = encodeTIFF(sheet, options.printerProfile, (doc.metadata.dpi ?? 72) * scale)
      return new Blob([bytes.buffer as ArrayBuffer], { type: 'image/tiff' })
    }
    const preview = new OffscreenCanvas(sheet.width, sheet.height)
    preview
      .getContext('2d')!
      .putImageData(new ImageData(new Uint8ClampedArray(sheet.inks.buffer), sheet.width, sheet.height), 0, 0)
    return preview.convertToBlob({ type: 'image/png' })
  }
  const canvas = await renderArtboardCanvas(artboard, options.scale)
  const ctx = canvas.getContext('2d')!

  if (options.opaque) {
    ctx.globalCompositeOperation = 'destination-over'
    ctx.fillStyle = '#ffffff'
    ctx.fillRect(0, 0, canvas.width, canvas.height)
  }
  const profile = options.embedICC ? workingProfile(doc.metadata) : undefined

  // GIF and TIFF need pixel-level access; encode from ImageData
  if (options.format === 'gif') {
    const imgData = ctx.getImageData(0, 0, canvas.width, canvas.height)
    const gifBytes = encodeGIF(imgData)
    return new Blob([gifBytes.buffer as ArrayBuffer], { type: 'image/gif' })
  }

  if (options.format === 'tiff') {
    const imgData = ctx.getImageData(0, 0, canvas.width, canvas.height)
    const tiffBytes = encodeTIFF(imgData, profile?.data, (doc.metadata.dpi ?? 72) * (options.scale ?? 1))
    return new Blob([tiffBytes.buffer as ArrayBuffer], { type: 'image/tiff' })
  }

  // PNG, JPEG, and WebP are natively supported by canvas
  const mimeMap: Record<string, string> = {
    png: 'image/png',
    jpeg: 'image/jpeg',
    webp: 'image/webp',
  }
  const mimeType = mimeMap[options.format] ?? 'image/png'
  const blob = await canvas.convertToBlob({
    type: mimeType,
    quality: options.quality ?? (options.format === 'jpeg' ? 0.92 : options.format === 'webp' ? 0.9 : undefined),
  })
  return profile && options.format === 'png' ? embedPNGProfile(blob, profile) : blob
}

function blendToComposite(mode: string): GlobalCompositeOperation {
  return mode === 'normal' ? 'source-over' : (mode as GlobalCompositeOperation)
}

function renderLayer(ctx: OffscreenCanvasRenderingContext2D, layer: Layer, artboard: Artboard) {
  if (!layer.visible) return

  ctx.save()
  ctx.globalCompositeOperation = blendToComposite(layer.blendMode)
  ctx.globalAlpha = layer.opacity

  switch (layer.type) {
    case 'vector':
      renderVectorLayer(ctx, layer)
      break
    case 'smart-object':
    case 'raster':
      renderRasterLayer(ctx, layer)
      break
    case 'fill':
      if (layer.fillType === 'pattern') renderPattern(ctx, layer)
      if (layer.fillType === 'solid' && layer.color) {
        ctx.fillStyle = layer.color
        ctx.fillRect(0, 0, ctx.canvas.width, ctx.canvas.height)
      }
      break
    case 'text':
      renderTextLayer(ctx, layer, artboard)
      break
  }

  ctx.globalCompositeOperation = 'source-over'
  ctx.restore()
}

function renderVectorLayer(ctx: OffscreenCanvasRenderingContext2D, layer: VectorLayer) {
  ctx.save()
  const t = layer.transform
  ctx.translate(t.x, t.y)
  const pivot = vectorPivot(layer)
  if (pivot) ctx.translate(pivot.x, pivot.y)
  ctx.scale(t.scaleX, t.scaleY)
  if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)
  if (t.skewX || t.skewY) {
    ctx.transform(1, Math.tan(((t.skewY ?? 0) * Math.PI) / 180), Math.tan(((t.skewX ?? 0) * Math.PI) / 180), 1, 0, 0)
  }
  if (pivot) ctx.translate(-pivot.x, -pivot.y)

  // Compute bounding box for gradient sizing
  let bboxX = 0,
    bboxY = 0,
    bboxW = 100,
    bboxH = 100
  if (layer.fill?.type === 'gradient' && layer.fill.gradient) {
    let minX = Infinity,
      minY = Infinity,
      maxX = -Infinity,
      maxY = -Infinity
    for (const p of layer.paths) {
      for (const seg of p.segments) {
        if ('x' in seg) {
          if (seg.x < minX) minX = seg.x
          if (seg.x > maxX) maxX = seg.x
          if (seg.y < minY) minY = seg.y
          if (seg.y > maxY) maxY = seg.y
        }
      }
    }
    if (minX !== Infinity) {
      bboxX = minX
      bboxY = minY
      bboxW = maxX - minX || 100
      bboxH = maxY - minY || 100
    }
  }

  for (const path of layer.paths) {
    const path2d = segmentsToPath2D(path.segments)

    if (layer.fill) {
      ctx.globalAlpha = layer.opacity * layer.fill.opacity
      if (layer.fill.type === 'solid' && layer.fill.color) {
        ctx.fillStyle = layer.fill.color
        ctx.fill(path2d)
      } else if (layer.fill.type === 'gradient' && layer.fill.gradient) {
        const grad = layer.fill.gradient
        if (grad.type === 'mesh' && grad.mesh) {
          ctx.save()
          ctx.clip(path2d)
          renderMeshGradient(ctx as unknown as CanvasRenderingContext2D, grad.mesh, {
            x: bboxX,
            y: bboxY,
            width: bboxW,
            height: bboxH,
          })
          ctx.restore()
        } else if (grad.type === 'box') {
          const boxCanvas = renderBoxGradient(ctx, grad, bboxW, bboxH)
          ctx.save()
          ctx.clip(path2d)
          ctx.drawImage(boxCanvas, 0, 0)
          ctx.restore()
        } else {
          const canvasGrad = createCanvasGradient(ctx, grad, bboxW, bboxH)
          if (canvasGrad) {
            ctx.fillStyle = canvasGrad
            ctx.fill(path2d)
          }
        }
      }
    }

    if (layer.stroke) {
      ctx.strokeStyle = layer.stroke.color
      ctx.lineWidth = layer.stroke.width
      ctx.lineCap = layer.stroke.linecap
      ctx.lineJoin = layer.stroke.linejoin
      ctx.globalAlpha = layer.opacity * layer.stroke.opacity
      if (layer.stroke.dasharray) ctx.setLineDash(layer.stroke.dasharray)
      if (layer.stroke.widthProfile && layer.stroke.widthProfile.length > 0) {
        renderVariableStroke(ctx, path, layer.stroke, path2d)
      } else {
        ctx.stroke(path2d)
      }
      ctx.setLineDash([])
    }
  }

  ctx.restore()
}

function renderRasterLayer(
  ctx: OffscreenCanvasRenderingContext2D,
  layer: RasterLayer | import('@/types').SmartObjectLayer,
) {
  const rasterCanvas = layer.type === 'raster' ? getRasterCanvas(layer.imageChunkId) : smartCanvas(layer)
  if (!rasterCanvas) return

  ctx.save()
  const t = layer.transform
  ctx.translate(t.x, t.y)
  ctx.scale(t.scaleX, t.scaleY)
  if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)
  ctx.drawImage(rasterCanvas, 0, 0)
  ctx.restore()
}

function renderTextLayer(ctx: OffscreenCanvasRenderingContext2D, layer: TextLayer, artboard: Artboard) {
  ctx.save()
  const guide = layer.pathReference
    ? artboard.layers.find(
        (candidate): candidate is VectorLayer => candidate.type === 'vector' && candidate.id === layer.pathReference,
      )
    : undefined
  if (!guide) {
    const t = layer.transform
    ctx.translate(t.x, t.y)
    ctx.scale(t.scaleX, t.scaleY)
    if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)
  }

  const style = layer.fontStyle === 'italic' ? 'italic ' : ''
  // Prefer wght axis value when present, fall back to fontWeight
  const wghtAxisEntry = layer.fontVariationAxes?.find((a: { tag: string; value: number }) => a.tag === 'wght')
  const rawWeight = wghtAxisEntry ? String(Math.round(wghtAxisEntry.value)) : (layer.fontWeight ?? 'normal')
  const weight = rawWeight === 'normal' ? '' : rawWeight === 'bold' ? 'bold ' : `${rawWeight} `

  const family = layer.fontFamily.includes(' ') ? `"${layer.fontFamily}"` : layer.fontFamily
  ctx.font = `${style}${weight}${layer.fontSize}px ${family}`
  ctx.fillStyle = layer.color
  ctx.textBaseline = 'top'

  // Path-based rendering for variable axes and OpenType features
  let pathAxes = layer.fontVariationAxes
  if (pathAxes && !pathAxes.some((a: { tag: string }) => a.tag === 'wght')) {
    const wVal = rawWeight === 'bold' ? 700 : rawWeight === 'normal' ? 400 : Number(rawWeight) || 400
    pathAxes = [...pathAxes, { tag: 'wght', name: 'Weight', min: 100, max: 1000, default: 400, value: wVal }]
  }
  const pathText = needsPathRendering(layer.fontVariationAxes, layer.openTypeFeatures)
    ? getPathText(layer.fontFamily, pathAxes, layer.openTypeFeatures, layer.fontSize)
    : null
  const pathReady = pathText !== null && pathText.ready

  drawHorizontalText(ctx, layer, pathReady ? pathText : null, guide)
  ctx.restore()
}

function collectTextFamilies(layers: Layer[], out: Set<string>) {
  for (const layer of layers) {
    if (layer.type === 'text' && layer.visible) {
      const tl = layer as TextLayer
      if (needsPathRendering(tl.fontVariationAxes, tl.openTypeFeatures)) {
        out.add(tl.fontFamily)
      }
    } else if (layer.type === 'group' && layer.visible) {
      collectTextFamilies((layer as GroupLayer).children, out)
    }
  }
}

export async function downloadBlob(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  a.click()
  URL.revokeObjectURL(url)
}
