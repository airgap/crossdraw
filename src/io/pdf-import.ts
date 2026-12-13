import { v4 as uuid } from 'uuid'
import { getPathBBox } from '@/math/bbox'
import { storeRasterData } from '@/store/raster-data'
import type { Artboard, DesignDocument, Layer, Path, Segment, VectorLayer } from '@/types'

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
      let state = {
        matrix: new DOMMatrix(viewport.transform),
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
      let clip: Path | undefined
      let clipping = false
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
        if (op === OPS.save) stack.push({ ...state })
        else if (op === OPS.restore) {
          if (!stack.length) throw new Error('Unbalanced PDF restore')
          state = stack.pop()!
        } else if (op === OPS.transform) state.matrix = m.multiply(new DOMMatrix(args))
        else if (op === OPS.setFillRGBColor) state.fill = args[0]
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
        } else if (op === OPS.clip || op === OPS.eoClip) clipping = true
        else if (op === OPS.constructPath) {
          const [paint, [commands]] = args
          if (!commands) continue
          const path = pathFromOps(commands, m, [OPS.eoFill, OPS.eoFillStroke, OPS.closeEOFillStroke].includes(paint))
          if (clipping) {
            clip = path
            clipping = false
            if (fnArray[i + 1] !== OPS.shadingFill) rasterize = true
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
          layers.push(layer)
        } else if (op === OPS.shadingFill) {
          const [kind, type, , stops, p0, p1, r0, r1] = await object(args[0])
          if (
            !clip ||
            kind !== 'RadialAxial' ||
            (type === 'radial' && (r0 !== 0 || p0[0] !== p1[0] || p0[1] !== p1[1]))
          ) {
            rasterize = true
            continue
          }
          const bounds = getPathBBox(clip)
          const w = bounds.maxX - bounds.minX,
            h = bounds.maxY - bounds.minY
          const start = m.transformPoint({ x: p0[0], y: p0[1] }),
            end = m.transformPoint({ x: p1[0], y: p1[1] })
          const dx = end.x - start.x,
            dy = end.y - start.y
          const gradient = {
            id: uuid(),
            name: 'PDF shading',
            type: type === 'radial' ? ('radial' as const) : ('linear' as const),
            x: (start.x + end.x) / 2 / w,
            y: (start.y + end.y) / 2 / h,
            radius: r1 ? (r1 * Math.hypot(m.a, m.b)) / Math.max(w, h) : undefined,
            angle: (Math.atan2(dy, dx) * 180) / Math.PI,
            stops: stops.map(([offset, color]: [number, string]) => ({ offset, color, opacity: 1 })),
            dithering: { enabled: false, algorithm: 'none' as const, strength: 0, seed: 0 },
          }
          layers.push({
            ...common('Gradient'),
            type: 'vector',
            paths: [clip],
            fill: { type: 'gradient', gradient, opacity: state.alpha },
            stroke: null,
          })
          clip = undefined
        } else if (op === OPS.showText || op === OPS.showSpacedText) {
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
            OPS.setFillColorN,
            OPS.setStrokeColorN,
            OPS.rawFillPath,
          ].includes(op)
        )
          rasterize = true
      }
      if (rasterize || textIndex !== runs.length) {
        for (const layer of layers) if (layer.type === 'raster') pending.delete(layer.imageChunkId)
        layers.length = 0
        const canvas = new OffscreenCanvas(width, height)
        const ctx = canvas.getContext('2d')!
        await page.render({ canvas: null, canvasContext: ctx as unknown as CanvasRenderingContext2D, viewport }).promise
        state.alpha = 1
        imageLayer(ctx.getImageData(0, 0, width, height), { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 })
        warnings.add(`Page ${n} contains complex content and will become a single image.`)
      }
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
