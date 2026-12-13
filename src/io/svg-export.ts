import { translateLabel } from '@/i18n'
import { renderArtboardPixels } from '@/io/raster-export'
import { addToast } from '@/ui/toast'
import { smartCanvas } from '@/layers/smart-object'
import { vectorPivot } from '@/render/vector-transform'
import { zlibSync } from 'fflate'
import { segmentsToSVGPath } from '@/math/path'
import { getRasterCanvas, getRasterData } from '@/store/raster-data'
import { buildVariableStrokeOutline, type Point } from '@/render/variable-stroke'
import type {
  DesignDocument,
  VectorLayer,
  TextLayer,
  RasterLayer,
  GroupLayer,
  Layer,
  Gradient,
  Transform,
} from '@/types'

function needsComposite(layer: Layer): boolean {
  if (!layer.visible) return false
  if (layer.clipToBelow || layer.type === 'adjustment' || layer.type === 'filter') return true
  if (layer.mask?.visible && (layer.mask.type !== 'vector' || layer.maskType === 'alpha' || !!layer.maskDefault))
    return true
  if (layer.effects?.some((effect) => effect.enabled)) return true
  return layer.type === 'group' && layer.children.some(needsComposite)
}

export function exportArtboardToSVG(doc: DesignDocument, artboardId?: string): string {
  const artboard = artboardId ? doc.artboards.find((a) => a.id === artboardId) : doc.artboards[0]

  if (!artboard) throw new Error('No artboard found')

  const lines: string[] = []
  lines.push(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${artboard.width}" height="${artboard.height}" viewBox="0 0 ${artboard.width} ${artboard.height}">`,
  )

  // A clipped or adjusted layer depends on its backdrop. Preserve editable vectors above the last dependency.
  let through = artboard.layers.length - 1
  while (through >= 0 && !needsComposite(artboard.layers[through]!)) through--
  const native = artboard.layers.slice(through + 1)
  if (through >= 0) {
    const canvas = renderArtboardPixels({ ...artboard, layers: artboard.layers.slice(0, through + 1) })
    const pixels = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height)
    const data = imageDataToBase64PNG(pixels, canvas.width, canvas.height)
    lines.push(`  <image width="${artboard.width}" height="${artboard.height}" href="${data}" />`)
    addToast(
      translateLabel(
        'SVG includes a 1× image for layers that depend on masks, clipping or effects. Save a .crow file to keep them editable.',
      ),
      'warning',
      8000,
    )
  } else {
    lines.push(
      `  <rect width="${artboard.width}" height="${artboard.height}" fill="${escapeXml(artboard.backgroundColor)}" />`,
    )
  }

  // Collect gradient definitions (recursively)
  const gradients: Gradient[] = []
  collectGradients(native, gradients)

  if (gradients.length > 0) {
    lines.push('  <defs>')
    for (const grad of gradients) {
      renderGradientDef(lines, grad, artboard.width, artboard.height)
    }
    lines.push('  </defs>')
  }

  for (const layer of native) {
    renderLayerSVG(lines, layer, '  ')
  }

  lines.push('</svg>')
  return lines.join('\n')
}

function renderGradientDef(lines: string[], grad: Gradient, _artboardW: number, _artboardH: number) {
  const stopLines = grad.stops.map((s) => {
    const opacity = s.opacity < 1 ? ` stop-opacity="${s.opacity}"` : ''
    return `      <stop offset="${s.offset}" stop-color="${escapeXml(s.color)}"${opacity} />`
  })

  const gtAttrs = buildGradientTransformAttrs(grad)

  switch (grad.type) {
    case 'linear': {
      const angle = ((grad.angle ?? 0) * Math.PI) / 180
      const cx = grad.x
      const cy = grad.y
      const dx = Math.cos(angle) * 0.5
      const dy = Math.sin(angle) * 0.5
      lines.push(
        `    <linearGradient id="${grad.id}" x1="${cx - dx}" y1="${cy - dy}" x2="${cx + dx}" y2="${cy + dy}"${gtAttrs}>`,
      )
      lines.push(...stopLines)
      lines.push('    </linearGradient>')
      break
    }
    case 'radial': {
      const r = grad.radius ?? 0.5
      lines.push(`    <radialGradient id="${grad.id}" cx="${grad.x}" cy="${grad.y}" r="${r}"${gtAttrs}>`)
      lines.push(...stopLines)
      lines.push('    </radialGradient>')
      break
    }
    case 'conical':
    case 'box':
    case 'mesh':
      // SVG doesn't natively support conical/box/mesh gradients; fallback to first stop color
      // (or could rasterize to image, but that's out of scope)
      break
  }
}

function buildGradientTransformAttrs(grad: Gradient): string {
  const parts: string[] = []
  if (grad.gradientUnits === 'userSpaceOnUse') {
    parts.push(` gradientUnits="userSpaceOnUse"`)
  }
  const gt = grad.gradientTransform
  if (gt) {
    const transforms: string[] = []
    if (gt.translateX || gt.translateY) transforms.push(`translate(${gt.translateX ?? 0} ${gt.translateY ?? 0})`)
    if (gt.rotate) transforms.push(`rotate(${gt.rotate})`)
    if (gt.scaleX !== undefined || gt.scaleY !== undefined)
      transforms.push(`scale(${gt.scaleX ?? 1} ${gt.scaleY ?? 1})`)
    if (transforms.length > 0) parts.push(` gradientTransform="${transforms.join(' ')}"`)
  }
  return parts.join('')
}

/** Recursively collect all gradient fills from layers. */
function collectGradients(layers: Layer[], out: Gradient[]) {
  for (const layer of layers) {
    if (layer.type === 'vector' && layer.fill?.type === 'gradient' && layer.fill.gradient) {
      out.push(layer.fill.gradient)
    }
    if (layer.type === 'group') {
      collectGradients(layer.children, out)
    }
  }
}

/** Build SVG transform attribute parts from a layer transform. */
function buildTransformParts(t: Transform, pivot?: Point | null): string[] {
  const parts: string[] = []
  if (t.x !== 0 || t.y !== 0) parts.push(`translate(${t.x} ${t.y})`)
  if (pivot) parts.push(`translate(${pivot.x} ${pivot.y})`)
  if (t.scaleX !== 1 || t.scaleY !== 1) parts.push(`scale(${t.scaleX} ${t.scaleY})`)
  if (t.rotation) parts.push(`rotate(${t.rotation})`)
  if (t.skewX || t.skewY) {
    const sx = Math.tan(((t.skewX ?? 0) * Math.PI) / 180)
    const sy = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
    parts.push(`matrix(1 ${sy} ${sx} 1 0 0)`)
  }
  if (pivot) parts.push(`translate(${-pivot.x} ${-pivot.y})`)
  return parts
}

/** Dispatch to the correct renderer for a layer type. */
function renderLayerSVG(lines: string[], layer: Layer, indent: string) {
  if (!layer.visible) return
  if (layer.mask?.visible && layer.mask.type === 'vector') {
    // Clip in the parent coordinate system. Comic frames keep the panel boundary in group-local coordinates.
    const transforms = layer.type === 'group' && layer.comicFrame ? buildTransformParts(layer.transform) : []
    transforms.push(...buildTransformParts(layer.mask.transform))
    const transform = transforms.length ? ` transform="${transforms.join(' ')}"` : ''
    for (const [i, path] of layer.mask.paths.entries()) {
      const clip = `clip-${escapeXml(layer.id)}${i ? '-' + i : ''}`
      const rule = path.fillRule === 'evenodd' ? ' clip-rule="evenodd"' : ''
      lines.push(
        `${indent}<defs><clipPath id="${clip}"><path d="${segmentsToSVGPath(path.segments)}"${transform}${rule}/></clipPath></defs>`,
      )
      lines.push(`${indent}<g clip-path="url(#${clip})">`)
    }
    renderLayerSVG(lines, { ...layer, mask: undefined }, indent + '  ')
    for (const _ of layer.mask.paths) lines.push(`${indent}</g>`)
    return
  }
  switch (layer.type) {
    case 'fill': {
      if (layer.fillType === 'solid' && layer.color) {
        lines.push(
          `${indent}<rect width="100%" height="100%" fill="${escapeXml(layer.color)}" opacity="${layer.opacity}"/>`,
        )
      }
      if (layer.fillType === 'pattern' && layer.patternImageId) {
        const tile = getRasterData(layer.patternImageId)
        if (!tile) throw new Error('Missing pattern image')
        const src = imageDataToBase64PNG(tile, tile.width, tile.height)
        const id = `pattern-${escapeXml(layer.id)}`
        const size = `width="${tile.width}" height="${tile.height}"`
        const transform = `rotate(${layer.patternRotation ?? 0}) scale(${layer.patternScale ?? 1})`
        lines.push(
          `${indent}<defs><pattern id="${id}" patternUnits="userSpaceOnUse" ${size} patternTransform="${transform}"><image ${size} href="${src}"/></pattern></defs>`,
        )
        lines.push(`${indent}<rect width="100%" height="100%" fill="url(#${id})" opacity="${layer.opacity}"/>`)
      }
      break
    }
    case 'vector':
      renderVectorLayerSVG(lines, layer, indent)
      break
    case 'group':
      renderGroupLayerSVG(lines, layer, indent)
      break
    case 'text':
      renderTextLayerSVG(lines, layer)
      break
    case 'smart-object':
    case 'raster':
      renderRasterLayerSVG(lines, layer)
      break
  }
}

function renderGroupLayerSVG(lines: string[], group: GroupLayer, indent: string) {
  const transforms = buildTransformParts(group.transform)
  const attrs: string[] = []
  if (transforms.length > 0) attrs.push(`transform="${transforms.join(' ')}"`)
  if (group.opacity < 1) attrs.push(`opacity="${group.opacity}"`)

  lines.push(`${indent}<g${attrs.length > 0 ? ' ' + attrs.join(' ') : ''}>`)
  for (const child of group.children) {
    renderLayerSVG(lines, child, indent + '  ')
  }
  lines.push(`${indent}</g>`)
}

function renderVectorLayerSVG(lines: string[], layer: VectorLayer, baseIndent: string = '  ') {
  const transforms = buildTransformParts(layer.transform, vectorPivot(layer))

  const hasGroup = transforms.length > 0 || layer.opacity < 1
  const groupAttrs: string[] = []
  if (transforms.length > 0) groupAttrs.push(`transform="${transforms.join(' ')}"`)
  if (layer.opacity < 1) groupAttrs.push(`opacity="${layer.opacity}"`)

  if (hasGroup) {
    lines.push(`${baseIndent}<g ${groupAttrs.join(' ')}>`)
  }

  for (const path of layer.paths) {
    const d = segmentsToSVGPath(path.segments)
    const attrs: string[] = [`d="${d}"`]
    if (path.fillRule === 'evenodd') attrs.push('fill-rule="evenodd"')

    if (layer.fill) {
      if (layer.fill.type === 'solid' && layer.fill.color) {
        attrs.push(`fill="${escapeXml(layer.fill.color)}"`)
        if (layer.fill.opacity < 1) attrs.push(`fill-opacity="${layer.fill.opacity}"`)
      } else if (layer.fill.type === 'gradient' && layer.fill.gradient) {
        const grad = layer.fill.gradient
        if (grad.type === 'linear' || grad.type === 'radial') {
          attrs.push(`fill="url(#${grad.id})"`)
          if (layer.fill.opacity < 1) attrs.push(`fill-opacity="${layer.fill.opacity}"`)
        } else {
          // Conical/box: fallback to first stop color
          const fallback = grad.stops[0]?.color ?? '#000000'
          attrs.push(`fill="${escapeXml(fallback)}"`)
        }
      } else {
        attrs.push('fill="none"')
      }
    } else {
      attrs.push('fill="none"')
    }

    const outline = layer.stroke ? buildVariableStrokeOutline(path, layer.stroke) : null

    if (layer.stroke && !outline) {
      attrs.push(`stroke="${escapeXml(layer.stroke.color)}"`)
      attrs.push(`stroke-width="${layer.stroke.width}"`)
      if (layer.stroke.opacity < 1) attrs.push(`stroke-opacity="${layer.stroke.opacity}"`)
      attrs.push(`stroke-linecap="${layer.stroke.linecap}"`)
      attrs.push(`stroke-linejoin="${layer.stroke.linejoin}"`)
      if (layer.stroke.dasharray && layer.stroke.dasharray.length > 0) {
        attrs.push(`stroke-dasharray="${layer.stroke.dasharray.join(' ')}"`)
      }
    }

    const indent = hasGroup ? baseIndent + '  ' : baseIndent
    lines.push(`${indent}<path ${attrs.join(' ')} />`)

    if (layer.stroke && outline) {
      // Same polygon the canvas preview fills; SVG strokes cannot vary in width.
      const strokeAttrs = [`d="${outlineToSVGPath(outline)}"`, `fill="${escapeXml(layer.stroke.color)}"`]
      if (layer.stroke.opacity < 1) strokeAttrs.push(`fill-opacity="${layer.stroke.opacity}"`)
      lines.push(`${indent}<path ${strokeAttrs.join(' ')} />`)
    }
  }

  if (hasGroup) {
    lines.push(`${baseIndent}</g>`)
  }
}

function outlineToSVGPath(outline: Point[]): string {
  const fmt = (v: number) => String(Math.round(v * 1000) / 1000)
  const parts = outline.map((p, i) => `${i === 0 ? 'M' : 'L'}${fmt(p.x)} ${fmt(p.y)}`)
  parts.push('Z')
  return parts.join(' ')
}

function renderRasterLayerSVG(lines: string[], layer: RasterLayer | import('@/types').SmartObjectLayer) {
  const canvas = layer.type === 'raster' ? getRasterCanvas(layer.imageChunkId) : smartCanvas(layer)
  if (!canvas) return

  const width = layer.type === 'raster' ? layer.width : layer.cachedWidth
  const height = layer.type === 'raster' ? layer.height : layer.cachedHeight
  const tempCanvas = new OffscreenCanvas(width, height)
  const ctx = tempCanvas.getContext('2d')!
  ctx.drawImage(canvas, 0, 0)

  // Use canvas to get data URL synchronously via a regular canvas
  // OffscreenCanvas doesn't have toDataURL, so we encode the pixel data manually
  const imageData = ctx.getImageData(0, 0, width, height)
  const dataUrl = imageDataToBase64PNG(imageData, width, height)

  const t = layer.transform
  const attrs: string[] = []
  attrs.push(`x="${t.x}"`)
  attrs.push(`y="${t.y}"`)
  attrs.push(`width="${width}"`)
  attrs.push(`height="${height}"`)
  if (layer.opacity < 1) attrs.push(`opacity="${layer.opacity}"`)

  const transforms = buildTransformParts({ ...t, x: 0, y: 0 })
  if (transforms.length > 0) {
    transforms.unshift(`translate(${t.x} ${t.y})`)
    transforms.push(`translate(${-t.x} ${-t.y})`)
    attrs.push(`transform="${transforms.join(' ')}"`)
  }

  attrs.push(`href="${dataUrl}"`)
  lines.push(`  <image ${attrs.join(' ')} />`)
}

export function imageDataToBase64PNG(imageData: ImageData, width: number, height: number): string {
  const stride = width * 4
  const rows = new Uint8Array((stride + 1) * height)
  for (let y = 0; y < height; y++) {
    rows.set(imageData.data.subarray(y * stride, (y + 1) * stride), y * (stride + 1) + 1)
  }
  const deflated = zlibSync(rows)
  const png = new Uint8Array(8 + 3 * 12 + 13 + deflated.length)
  const view = new DataView(png.buffer)
  png.set([137, 80, 78, 71, 13, 10, 26, 10])
  const header = new Uint8Array(13)
  const fields = new DataView(header.buffer)
  fields.setUint32(0, width)
  fields.setUint32(4, height)
  header[8] = 8
  header[9] = 6
  let offset = 8
  for (const [type, data] of [
    ['IHDR', header],
    ['IDAT', deflated],
    ['IEND', new Uint8Array()],
  ] as const) {
    view.setUint32(offset, data.length)
    png.set(new TextEncoder().encode(type), offset + 4)
    png.set(data, offset + 8)
    const end = offset + 8 + data.length
    view.setUint32(end, crc32(png.subarray(offset + 4, end), pngCrcTable))
    offset = end + 4
  }
  // The JS argument limit is smaller than a single typical IDAT chunk.
  const segments: string[] = []
  for (let i = 0; i < png.length; i += 24576) segments.push(btoa(String.fromCharCode(...png.subarray(i, i + 24576))))
  return 'data:image/png;base64,' + segments.join('')
}

const pngCrcTable = buildCrc32Table()

function buildCrc32Table(): Uint32Array {
  const table = new Uint32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    }
    table[n] = c
  }
  return table
}

function crc32(data: Uint8Array, table: Uint32Array): number {
  let crc = 0xffffffff
  for (let i = 0; i < data.length; i++) {
    crc = table[(crc ^ data[i]!) & 0xff]! ^ (crc >>> 8)
  }
  return (crc ^ 0xffffffff) >>> 0
}

function renderTextLayerSVG(lines: string[], layer: TextLayer) {
  const t = layer.transform
  const attrs: string[] = []
  attrs.push(`x="${t.x}"`)
  attrs.push(`y="${t.y}"`)
  attrs.push(`fill="${escapeXml(layer.color)}"`)
  attrs.push(`font-family="${escapeXml(layer.fontFamily)}"`)
  attrs.push(`font-size="${layer.fontSize}"`)
  if (layer.fontWeight === 'bold') attrs.push('font-weight="bold"')
  if (layer.fontStyle === 'italic') attrs.push('font-style="italic"')
  if (layer.opacity < 1) attrs.push(`opacity="${layer.opacity}"`)

  const transforms: string[] = []
  if (t.scaleX !== 1 || t.scaleY !== 1) transforms.push(`scale(${t.scaleX} ${t.scaleY})`)
  if (t.rotation) transforms.push(`rotate(${t.rotation})`)
  if (transforms.length > 0) attrs.push(`transform="${transforms.join(' ')}"`)

  // Apply OpenType features and variable font axes as CSS style attributes
  const styleParts: string[] = []
  if (layer.openTypeFeatures && Object.keys(layer.openTypeFeatures).length > 0) {
    const featureStr = Object.entries(layer.openTypeFeatures)
      .map(([tag, enabled]) => `"${tag}" ${enabled ? 1 : 0}`)
      .join(', ')
    styleParts.push(`font-feature-settings: ${featureStr}`)
  }
  if (layer.fontVariationAxes && layer.fontVariationAxes.length > 0) {
    const variationStr = layer.fontVariationAxes.map((a) => `"${a.tag}" ${a.value}`).join(', ')
    styleParts.push(`font-variation-settings: ${variationStr}`)
  }
  if (styleParts.length > 0) {
    attrs.push(`style="${styleParts.join('; ')}"`)
  }

  lines.push(`  <text ${attrs.join(' ')} dominant-baseline="text-before-edge">${escapeXml(layer.text)}</text>`)
}

function escapeXml(str: string): string {
  return str.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')
}

export function downloadSVG(svgString: string, filename = 'export.svg') {
  const blob = new Blob([svgString], { type: 'image/svg+xml' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  a.click()
  URL.revokeObjectURL(url)
}
