import { translateLabel } from '@/i18n'
import { v4 as uuid } from 'uuid'
import { segmentsToPath2D } from '@/math/path'
import { getPathBBox } from '@/math/bbox'
import { storeRasterData } from '@/store/raster-data'
import type { Artboard, DesignDocument, Gradient, Layer, Path, Segment, VectorLayer } from '@/types'

export function selectPDFPages(spec: string, count: number) {
  const pages = new Set<number>()
  for (const part of spec.split(',')) {
    const match = /^\s*(\d+)(?:\s*-\s*(\d+))?\s*$/.exec(part)
    if (!match) throw new Error('Enter page numbers or a range such as 1,3-5.')
    const first = Number(match[1]),
      last = Number(match[2] ?? match[1])
    if (first < 1 || last > count || first > last) throw new Error(`Choose pages from 1 to ${count}.`)
    for (let i = first; i <= last; i++) pages.add(i)
  }
  return [...pages]
}

// PDF.js packs path commands separately from the public display-list operators (DrawOPS).
function pathFromOps(data: Float32Array, matrix: DOMMatrix, even: boolean): Path {
  const segments: Segment[] = []
  let i = 0
  function point() {
    const x = data[i++]!,
      y = data[i++]!
    if (!Number.isFinite(x) || !Number.isFinite(y)) throw new Error('Invalid PDF path coordinate')
    return { x: matrix.a * x + matrix.c * y + matrix.e, y: matrix.b * x + matrix.d * y + matrix.f }
  }
  while (i < data.length) {
    const op = data[i++]
    if (op === 0 || op === 1) segments.push({ type: op === 0 ? 'move' : 'line', ...point() })
    else if (op === 2) {
      const a = point(),
        b = point()
      segments.push({ type: 'cubic', cp1x: a.x, cp1y: a.y, cp2x: b.x, cp2y: b.y, ...point() })
    } else if (op === 3) {
      const a = point()
      segments.push({ type: 'quadratic', cpx: a.x, cpy: a.y, ...point() })
    } else if (op === 4) segments.push({ type: 'close' })
    else throw new Error('Unsupported PDF path operator')
  }
  return { id: uuid(), closed: segments.at(-1)?.type === 'close', segments, fillRule: even ? 'evenodd' : 'nonzero' }
}

// PDF.js 6.5 exposes the tile's own display list. Its origin is in default page space,
// independent of the current transform used to paint the enclosing path.
function patternTile(args: any[], page: DOMMatrix, ops: typeof import('pdfjs-dist/legacy/build/pdf.mjs').OPS) {
  const [, color, list, matrix, [x0, y0, x1, y1], xStep, yStep, paintType] = args
  const m = page.multiply(new DOMMatrix(matrix))
  const sx = Math.hypot(m.a, m.b)
  const sy = (m.a * m.d - m.b * m.c) / sx
  // A skew lattice or overlapping cells cannot be represented by a rectangular image repeat.
  if (
    !sx ||
    !sy ||
    Math.abs(m.a * m.c + m.b * m.d) > 1e-6 * sx * Math.abs(sy) ||
    x1 - x0 > Math.abs(xStep) ||
    y1 - y0 > Math.abs(yStep)
  )
    return
  const periodX = Math.abs(xStep * sx),
    periodY = Math.abs(yStep * sy)
  // Preserve the repeat spacing at 96 dpi even when a PDF point occupies 4/3 of a pixel.
  const density = [1, 2, 3, 4, 6, 8, 12].find((d) =>
    [periodX, periodY].every((v) => Math.abs(v * d - Math.round(v * d)) < 1e-5),
  )
  if (!density) return
  const width = Math.round(periodX * density),
    height = Math.round(periodY * density)
  if (width < 1 || height < 1 || width > 4096 || height > 4096 || width * height > 4194304) return
  const ctx = new OffscreenCanvas(width, height).getContext('2d')!
  const angle = Math.atan2(m.b, m.a)
  const tx = (m.e * m.a + m.f * m.b) / sx
  const ty = (m.f * m.a - m.e * m.b) / sx
  // Bake the phase into the tile so a translated cell wraps at the artboard origin.
  const left = x0 * sx,
    top = Math.min(y0 * sy, y1 * sy)
  const wrap = (offset: number, period: number) => ((offset % period) + period) % period
  const startX = wrap(tx + left, periodX)
  const startY = wrap(ty + top, periodY)
  for (const x of startX ? [startX - periodX, startX] : [0]) {
    for (const y of startY ? [startY - periodY, startY] : [0]) {
      ctx.save()
      ctx.setTransform(sx * density, 0, 0, sy * density, (x - left) * density, (y - top) * density)
      ctx.beginPath()
      ctx.rect(x0, y0, x1 - x0, y1 - y0)
      ctx.clip()
      if (paintType === 2) ctx.fillStyle = ctx.strokeStyle = color
      let depth = 0
      for (let i = 0; i < list.fnArray.length; i++) {
        const op = list.fnArray[i],
          a = list.argsArray[i]
        if (op === ops.save) {
          ctx.save()
          depth++
        } else if (op === ops.restore && depth > 0) {
          ctx.restore()
          depth--
        } else if (op === ops.transform) ctx.transform(a[0], a[1], a[2], a[3], a[4], a[5])
        else if (op === ops.setFillRGBColor && paintType === 1) ctx.fillStyle = a[0]
        else if (op === ops.setStrokeRGBColor && paintType === 1) ctx.strokeStyle = a[0]
        else if (op === ops.setLineWidth && a[0] > 0) ctx.lineWidth = a[0]
        else if (op === ops.setLineCap) ctx.lineCap = a[0] === 1 ? 'round' : a[0] === 2 ? 'square' : 'butt'
        else if (op === ops.setLineJoin) ctx.lineJoin = a[0] === 1 ? 'round' : a[0] === 2 ? 'bevel' : 'miter'
        else if (op === ops.setMiterLimit) ctx.miterLimit = a[0]
        else if (op === ops.setDash) {
          ctx.setLineDash(a[0])
          ctx.lineDashOffset = a[1]
        } else if (op === ops.constructPath) {
          const [paint, [commands]] = a
          if (!commands || paint === ops.endPath) continue
          const path = segmentsToPath2D(pathFromOps(commands, new DOMMatrix(), false).segments)
          if ([ops.closeStroke, ops.closeFillStroke, ops.closeEOFillStroke].includes(paint)) path.closePath()
          if (![ops.stroke, ops.closeStroke].includes(paint))
            ctx.fill(
              path,
              [ops.eoFill, ops.eoFillStroke, ops.closeEOFillStroke].includes(paint) ? 'evenodd' : 'nonzero',
            )
          if (![ops.fill, ops.eoFill].includes(paint)) ctx.stroke(path)
        } else return
      }
      if (depth !== 0) return
      ctx.restore()
    }
  }
  return { image: ctx.getImageData(0, 0, width, height), scale: 1 / density, rotation: (angle * 180) / Math.PI }
}

function pdfGradient(shading: any[], m: DOMMatrix, path: Path): Gradient | undefined {
  const [kind, type, bbox, stops, p0, p1, r0, r1] = shading
  // The vector raster exporter applies nonzero winding to gradients.
  if (kind !== 'RadialAxial' || bbox || path.fillRule === 'evenodd') return
  const radial = type === 'radial'
  const scale = Math.hypot(m.a, m.b)
  if (
    radial &&
    (r0 !== 0 ||
      r1 <= 0 ||
      p0[0] !== p1[0] ||
      p0[1] !== p1[1] ||
      Math.abs(scale - Math.hypot(m.c, m.d)) > 1e-5 ||
      Math.abs(m.a * m.c + m.b * m.d) > 1e-5)
  )
    return
  const bounds = getPathBBox(path)
  const w = bounds.maxX - bounds.minX,
    h = bounds.maxY - bounds.minY
  if (!w || !h) return
  const start = m.transformPoint({ x: p0[0], y: p0[1] })
  const end = m.transformPoint({ x: p1[0], y: p1[1] })
  // The gradient direction is normal to the transformed equal-color lines.
  // With a shear, the line between the transformed endpoints points elsewhere.
  const u = p1[0] - p0[0],
    v = p1[1] - p0[1]
  const nx = m.d * u - m.b * v,
    ny = m.a * v - m.c * u
  const projection = radial ? 0 : ((end.x - start.x) * nx + (end.y - start.y) * ny) / (nx * nx + ny * ny)
  const dx = nx * projection,
    dy = ny * projection
  const length = Math.max(w, h)
  const span = radial ? 1 : Math.hypot(dx, dy) / length
  if (!(span > 0 && span <= 1.00001)) return
  return {
    id: uuid(),
    name: 'PDF shading',
    type: radial ? 'radial' : 'linear',
    x: (start.x + end.x) / 2 / w,
    y: (start.y + end.y) / 2 / h,
    radius: radial ? (r1 * scale) / length : undefined,
    angle: (Math.atan2(dy, dx) * 180) / Math.PI,
    stops: stops.map(([offset, color]: [number, string]) => ({
      offset: 0.5 + (offset - 0.5) * span,
      color: color === 'transparent' ? '#000000' : color,
      opacity: color === 'transparent' ? 0 : 1,
    })),
    dithering: { enabled: false, algorithm: 'none', strength: 0, seed: 0 },
  }
}

export async function importPDF(
  buffer: ArrayBuffer,
  choose?: (count: number) => number[],
  review?: (warnings: readonly string[]) => boolean,
): Promise<DesignDocument> {
  const { getDocument, GlobalWorkerOptions, OPS, ImageKind } = await import('pdfjs-dist/legacy/build/pdf.mjs')
  if (!GlobalWorkerOptions.workerSrc)
    GlobalWorkerOptions.workerSrc = (await import('pdfjs-dist/legacy/build/pdf.worker.min.mjs?url')).default
  const task = getDocument({
    data: new Uint8Array(buffer.slice(0)),
    fontExtraProperties: true,
    isOffscreenCanvasSupported: false,
    isImageDecoderSupported: false,
    stopAtErrors: true,
  })
  const artboards: Artboard[] = []
  const pending = new Map<string, ImageData>()
  const warnings = new Set<string>()
  try {
    const pdf = await task.promise
    const selected = choose ? choose(pdf.numPages) : Array.from({ length: pdf.numPages }, (_, i) => i + 1)
    let x = 0
    for (const n of selected) {
      const page = await pdf.getPage(n)
      const viewport = page.getViewport({ scale: 96 / 72 })
      const width = Math.round(viewport.width),
        height = Math.round(viewport.height)
      if (width <= 0 || height <= 0 || width * height > 128 * 1024 * 1024)
        throw new Error('PDF page dimensions are too large or invalid.')
      const layers: Layer[] = []
      const { fnArray, argsArray } = await page.getOperatorList()
      const text = await page.getTextContent()
      const runs = text.items.filter((item) => 'str' in item && item.str.length)
      let textIndex = 0
      const pageMatrix = new DOMMatrix(viewport.transform)
      const tiles = new Map<any[], { patternImageId: string; patternRotation: number; patternScale: number }>()
      let state = {
        matrix: pageMatrix,
        clip: undefined as Path | undefined,
        pattern: undefined as any[] | undefined,
        fill: '#000000',
        stroke: '#000000',
        lineWidth: 1,
        alpha: 1,
        strokeAlpha: 1,
        fontName: '',
        spacing: 0,
        cap: 0,
        join: 0,
      }
      const stack: (typeof state)[] = []
      let clipping: number | undefined
      let rasterize = false
      function common(name: string) {
        return {
          id: uuid(),
          name,
          visible: true,
          locked: false,
          opacity: 1,
          blendMode: 'normal' as const,
          transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
        }
      }
      function imageLayer(image: ImageData, transform: Layer['transform']) {
        const id = uuid()
        pending.set(id, image)
        layers.push({
          ...common('Image'),
          type: 'raster',
          imageChunkId: id,
          width: image.width,
          height: image.height,
          transform,
          opacity: state.alpha,
        })
      }
      const object = (id: string) =>
        new Promise<any>((resolve, reject) =>
          (id.startsWith('g_') ? page.commonObjs : page.objs).get(id, resolve, reject),
        )
      for (let i = 0; i < fnArray.length && !rasterize; i++) {
        const op = fnArray[i]!
        const args = argsArray[i]
        const m = state.matrix
        if (
          state.clip &&
          [
            OPS.constructPath,
            OPS.showText,
            OPS.showSpacedText,
            OPS.paintImageXObject,
            OPS.paintInlineImageXObject,
          ].includes(op)
        ) {
          rasterize = true
          continue
        }
        if (op === OPS.save) stack.push({ ...state })
        else if (op === OPS.restore) {
          if (!stack.length) throw new Error('Unbalanced PDF restore')
          state = stack.pop()!
        } else if (op === OPS.transform) state.matrix = m.multiply(new DOMMatrix(args))
        else if (op === OPS.setFillRGBColor) {
          state.pattern = undefined
          state.fill = args[0]
        } else if (op === OPS.setFillColorN) state.pattern = args
        else if (op === OPS.setStrokeRGBColor) state.stroke = args[0]
        else if (op === OPS.setLineWidth) state.lineWidth = args[0]
        else if (op === OPS.setLineCap) state.cap = args[0]
        else if (op === OPS.setLineJoin) state.join = args[0]
        else if (op === OPS.setFont) state.fontName = args[0]
        else if (op === OPS.setCharSpacing) state.spacing = args[0]
        else if (op === OPS.setGState) {
          for (const [key, value] of args[0]) {
            if (key === 'ca') state.alpha = value
            else if (key === 'CA') state.strokeAlpha = value
            else if ((key === 'SMask' && value) || (key === 'BM' && value !== 'source-over')) rasterize = true
          }
        } else if (op === OPS.clip || op === OPS.eoClip) clipping = op
        else if (op === OPS.constructPath) {
          const [paint, [commands]] = args
          if (!commands) continue
          const path = pathFromOps(commands, m, [OPS.eoFill, OPS.eoFillStroke, OPS.closeEOFillStroke].includes(paint))
          if (clipping !== undefined) {
            if (paint !== OPS.endPath || fnArray[i + 1] !== OPS.shadingFill) rasterize = true
            state.clip = { ...path, fillRule: clipping === OPS.eoClip ? 'evenodd' : 'nonzero' }
            clipping = undefined
            continue
          }
          if (paint === OPS.endPath) continue
          const noFill = [OPS.stroke, OPS.closeStroke].includes(paint)
          const noStroke = [OPS.fill, OPS.eoFill].includes(paint)
          const layer: VectorLayer = {
            ...common('Path'),
            type: 'vector',
            paths: [path],
            fill: noFill ? null : { type: 'solid', color: state.fill, opacity: state.alpha },
            stroke: noStroke
              ? null
              : {
                  color: state.stroke,
                  opacity: state.strokeAlpha,
                  width: state.lineWidth * Math.hypot(m.a, m.b),
                  position: 'center',
                  linecap: state.cap === 1 ? 'round' : state.cap === 2 ? 'square' : 'butt',
                  linejoin: state.join === 1 ? 'round' : state.join === 2 ? 'bevel' : 'miter',
                  miterLimit: 10,
                },
          }
          if (state.pattern && !noFill) {
            const pattern = state.pattern
            if (pattern[0] === 'TilingPattern') {
              let tile = tiles.get(pattern)
              if (!tile) {
                const cell = patternTile(pattern, pageMatrix, OPS)
                if (!cell) {
                  rasterize = true
                  continue
                }
                tile = { patternImageId: uuid(), patternScale: cell.scale, patternRotation: cell.rotation }
                pending.set(tile.patternImageId, cell.image)
                tiles.set(pattern, tile)
              }
              layers.push({
                ...common('PDF pattern'),
                type: 'fill',
                fillType: 'pattern',
                ...tile,
                opacity: state.alpha,
                mask: { ...common('Pattern boundary'), type: 'vector', paths: [path], fill: null, stroke: null },
              })
              if (!layer.stroke) continue
              layer.fill = null
            } else if (pattern[0] === 'Shading') {
              const matrix = pattern[2] ? pageMatrix.multiply(new DOMMatrix(pattern[2])) : pageMatrix
              const gradient = pdfGradient(await object(pattern[1]), matrix, path)
              if (!gradient) {
                rasterize = true
                continue
              }
              layer.fill = { type: 'gradient', gradient, opacity: state.alpha }
            } else {
              rasterize = true
              continue
            }
          }
          layers.push(layer)
        } else if (op === OPS.shadingFill) {
          const clip: Path = state.clip ?? {
            id: uuid(),
            closed: true,
            fillRule: 'nonzero',
            segments: [
              { type: 'move', x: 0, y: 0 },
              { type: 'line', x: width, y: 0 },
              { type: 'line', x: width, y: height },
              { type: 'line', x: 0, y: height },
              { type: 'close' },
            ],
          }
          const gradient = pdfGradient(await object(args[0]), m, clip)
          if (!gradient) {
            rasterize = true
            continue
          }
          layers.push({
            ...common('Gradient'),
            type: 'vector',
            paths: [clip],
            fill: { type: 'gradient', gradient, opacity: state.alpha },
            stroke: null,
          })
        } else if (op === OPS.showText || op === OPS.showSpacedText) {
          if (state.pattern) {
            rasterize = true
            continue
          }
          const item = runs[textIndex++]
          if (!item || !('str' in item)) {
            rasterize = true
            continue
          }
          const font = await object(item.fontName)
          const matrix = new DOMMatrix(viewport.transform).multiply(new DOMMatrix(item.transform))
          const size = Math.hypot(matrix.c, matrix.d)
          const style = text.styles[item.fontName]!
          const family = (font.name ?? style.fontFamily)
            .replace(/^[A-Z]{6}\+/, '')
            .replace(/[-,](Bold|Italic|Regular|BoldItalic)$/i, '')
          const transform = {
            x: matrix.e,
            y: matrix.f - size * (style.ascent ?? 1),
            rotation: (Math.atan2(matrix.b, matrix.a) * 180) / Math.PI,
            scaleX: Math.hypot(matrix.a, matrix.b) / size,
            scaleY: 1,
          }
          layers.push({
            ...common(item.str.slice(0, 36)),
            type: 'text',
            text: item.str,
            fontFamily: family === 'LiberationSans' ? 'Liberation Sans' : family,
            fontSize: size,
            fontWeight: font.bold ? 'bold' : 'normal',
            fontStyle: font.italic ? 'italic' : 'normal',
            textAlign: 'left',
            lineHeight: 1.2,
            letterSpacing: state.spacing,
            color: state.fill,
            opacity: state.alpha,
            transform,
          })
          warnings.add('Text is editable. Fonts unavailable on this device may display differently.')
        } else if (op === OPS.paintImageXObject || op === OPS.paintInlineImageXObject) {
          const image = op === OPS.paintImageXObject ? await object(args[0]) : args[0]
          if (![ImageKind.RGB_24BPP, ImageKind.RGBA_32BPP].includes(image.kind) || m.b || m.c) {
            rasterize = true
            continue
          }
          const rgba = new ImageData(image.width, image.height)
          if (image.kind === ImageKind.RGBA_32BPP) rgba.data.set(image.data)
          else
            for (let p = 0, j = 0; p < rgba.data.length; p += 4, j += 3) {
              rgba.data[p] = image.data[j]
              rgba.data[p + 1] = image.data[j + 1]
              rgba.data[p + 2] = image.data[j + 2]
              rgba.data[p + 3] = 255
            }
          imageLayer(rgba, {
            x: m.e,
            y: m.f + m.d,
            scaleX: m.a / image.width,
            scaleY: -m.d / image.height,
            rotation: 0,
          })
        } else if (
          [
            OPS.paintFormXObjectBegin,
            OPS.paintImageMaskXObject,
            OPS.paintImageXObjectRepeat,
            OPS.beginGroup,
            OPS.setStrokeColorN,
            OPS.rawFillPath,
          ].includes(op)
        )
          rasterize = true
      }
      if (rasterize || textIndex !== runs.length) {
        for (const layer of layers) if (layer.type === 'raster') pending.delete(layer.imageChunkId)
        for (const tile of tiles.values()) pending.delete(tile.patternImageId)
        layers.length = 0
        const canvas = new OffscreenCanvas(width, height)
        const ctx = canvas.getContext('2d')!
        await page.render({ canvas: null, canvasContext: ctx as unknown as CanvasRenderingContext2D, viewport }).promise
        state.alpha = 1
        imageLayer(ctx.getImageData(0, 0, width, height), { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 })
        warnings.add(
          translateLabel('Page {n} contains complex content and will become a single image.').replace('{n}', () =>
            String(n),
          ),
        )
      } else if (tiles.size)
        warnings.add(
          translateLabel('Page {n} uses repeating image tiles with editable vector boundaries.').replace('{n}', () =>
            String(n),
          ),
        )
      artboards.push({ id: uuid(), name: `Page ${n}`, x, y: 0, width, height, backgroundColor: '#ffffff', layers })
      x += width + 64
      page.cleanup()
    }
  } finally {
    await task.destroy()
  }
  if (!artboards.length) throw new Error('No PDF pages selected.')
  if (review && !review([...warnings])) throw new DOMException('Import cancelled', 'AbortError')
  for (const [id, image] of pending) storeRasterData(id, image)
  const now = new Date().toISOString()
  return {
    id: uuid(),
    metadata: {
      title: 'PDF Import',
      width: artboards[0]!.width,
      height: artboards[0]!.height,
      colorspace: 'srgb',
      created: now,
      modified: now,
      author: '',
    },
    artboards,
    assets: { colors: [], patterns: [], gradients: [] },
  }
}
