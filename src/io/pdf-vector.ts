import fontkit from '@pdf-lib/fontkit'
import {
  PDFDocument,
  PDFDict,
  PDFHexString,
  PDFString,
  type PDFRef,
  PDFName,
  PDFOperator,
  PDFOperatorNames,
  appendBezierCurve,
  beginText,
  clip,
  clipEvenOdd,
  closePath,
  concatTransformationMatrix as cm,
  drawObject,
  endPath,
  endText,
  fill,
  lineTo,
  moveTo,
  popGraphicsState as restore,
  pushGraphicsState as save,
  rectangle,
  rotateDegrees,
  scale,
  setCharacterSpacing,
  setDashPattern,
  setFillingRgbColor,
  setFontAndSize,
  setGraphicsState,
  setLineCap,
  setLineJoin,
  setLineWidth,
  setStrokingRgbColor,
  setTextMatrix,
  showText,
  stroke,
  translate,
  type PDFFont,
} from 'pdf-lib/es'
import { svgPathToOperators } from 'pdf-lib/es/api/svgPath'
import { hasActiveEffects } from '@/effects/render-effects'
import { rasterizeSmartObject } from '@/layers/smart-object'
import { segmentsToSVGPath } from '@/math/path'
import { checkGlyphs, fontBytes, fontKey } from '@/io/export-fonts'
import { printSheet, renderArtboardCanvas } from '@/io/raster-export'
import { workingProfile } from '@/io/rgb-profile'
import { imageDataToBase64PNG } from '@/io/svg-export'
import { getPathBBox, mergeBBox } from '@/math/bbox'
import { layoutText } from '@/render/text-layout'
import { vectorPivot } from '@/render/vector-transform'
import { getRasterData } from '@/store/raster-data'
import type { Artboard, DesignDocument, Layer, Path } from '@/types'

function rgb(hex: string): [number, number, number] {
  if (!/^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i.test(hex)) throw new Error(`Unsupported PDF color “${hex}”`)
  const value = hex.length === 4 ? [...hex.slice(1)].map((c) => c + c).join('') : hex.slice(1)
  return [0, 2, 4].map((i) => parseInt(value.slice(i, i + 2), 16) / 255) as [number, number, number]
}

function pathOps(path: Path) {
  let x = 0,
    y = 0,
    startX = 0,
    startY = 0
  const ops: PDFOperator[] = []
  for (const s of path.segments) {
    if (s.type === 'move') {
      startX = s.x
      startY = s.y
      ops.push(moveTo(s.x, s.y))
    } else if (s.type === 'line') ops.push(lineTo(s.x, s.y))
    else if (s.type === 'quadratic')
      ops.push(
        appendBezierCurve(
          (x + 2 * s.cpx) / 3,
          (y + 2 * s.cpy) / 3,
          (s.x + 2 * s.cpx) / 3,
          (s.y + 2 * s.cpy) / 3,
          s.x,
          s.y,
        ),
      )
    else if (s.type === 'cubic') ops.push(appendBezierCurve(s.cp1x, s.cp1y, s.cp2x, s.cp2y, s.x, s.y))
    else if (s.type === 'close') {
      x = startX
      y = startY
      ops.push(closePath())
    } else if (x !== s.x || y !== s.y) {
      if (!s.rx || !s.ry) ops.push(lineTo(s.x, s.y))
      else {
        // Only the cubic operators belong in the existing subpath.
        const arc = segmentsToSVGPath([{ type: 'move', x, y }, s])
        ops.push(...svgPathToOperators(arc).slice(1))
      }
    }
    if ('x' in s) {
      x = s.x
      y = s.y
    }
  }
  if (path.closed && path.segments.at(-1)?.type !== 'close') ops.push(closePath())
  return ops
}

function needsBackdrop(layer: Layer): boolean {
  return (
    layer.visible &&
    (layer.type === 'adjustment' ||
      layer.type === 'filter' ||
      (layer.blendMode !== 'normal' && layer.blendMode !== 'pass-through') ||
      (layer.type === 'group' && layer.blendMode === 'pass-through' && layer.children.some(needsBackdrop)))
  )
}

function needsComposite(layers: Layer[]): boolean {
  return layers.some(
    (layer) =>
      layer.visible &&
      ((layer.type === 'text' && layer.pathReference) ||
        layer.clipToBelow ||
        layer.mask?.visible ||
        (layer.effects && hasActiveEffects(layer.effects)) ||
        (layer.type === 'fill' && layer.fillType === 'pattern') ||
        needsBackdrop(layer) ||
        (layer.type === 'group' && (layer.opacity !== 1 || needsComposite(layer.children))) ||
        (layer.type === 'vector' &&
          (layer.stroke?.widthProfile?.length ||
            (layer.fill?.gradient &&
              (!['radial', 'linear'].includes(layer.fill.gradient.type) ||
                layer.fill.gradient.stops.some((s) => s.opacity !== 1)))))),
  )
}

// The fixed CMYK sheets are already separated for this specific press.
// A DeviceCMYK image plus one output intent avoids a second conversion by the RIP.
async function preparePrintJob(pdf: PDFDocument, title: string, printer: PDFRef, profile: Uint8Array) {
  const context = pdf.context
  const date = new Date()
  date.setUTCMilliseconds(0)
  const stamp = date.toISOString().replace('.000Z', 'Z')
  const id = crypto.randomUUID()
  const fileId = PDFHexString.of(id.replaceAll('-', ''))
  context.trailerInfo.ID = context.obj([fileId, fileId])
  if (
    profile.length < 132 ||
    profile.length > 16 * 1024 * 1024 ||
    String.fromCharCode(...profile.subarray(12, 20)) !== 'prtrCMYK'
  )
    throw new Error('PDF/X-4 requires a CMYK output profile.')
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', profile.slice()))
  const name = PDFString.of('CMYK SHA-256 ' + Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join(''))
  const intent = context.register(
    context.obj({
      Type: 'OutputIntent',
      S: 'GTS_PDFX',
      OutputConditionIdentifier: name,
      Info: PDFString.of('Custom CMYK printing condition specified by the embedded output profile'),
      DestOutputProfile: printer,
    }),
  )
  pdf.catalog.set(PDFName.of('OutputIntents'), context.obj([intent]))
  const text = title.trim() || 'Untitled'
  if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ufffe\uffff]/u.test(text))
    throw new Error('Invalid character in PDF title.')
  const escaped = text
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('\r', '&#13;')
  pdf.setTitle(text)
  pdf.setProducer('Crossdraw')
  pdf.setCreator('Crossdraw')
  pdf.setCreationDate(date)
  pdf.setModificationDate(date)
  const info = context.lookup(context.trailerInfo.Info, PDFDict)
  info.set(PDFName.of('Trapped'), PDFName.of('False'))
  info.set(PDFName.of('GTS_PDFXVersion'), PDFString.of('PDF/X-4'))
  const metadata = `<?xpacket begin="\ufeff" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about=""
 xmlns:dc="http://purl.org/dc/elements/1.1/"
 xmlns:xmp="http://ns.adobe.com/xap/1.0/"
 xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
 xmlns:pdf="http://ns.adobe.com/pdf/1.3/"
 xmlns:pdfxid="http://www.npes.org/pdfx/ns/id/"
 xmp:CreateDate="${stamp}" xmp:ModifyDate="${stamp}" xmp:MetadataDate="${stamp}"
 xmpMM:DocumentID="uuid:${id}" xmpMM:VersionID="1" xmpMM:RenditionClass="default"
 pdf:Producer="Crossdraw" xmp:CreatorTool="Crossdraw" pdf:Trapped="False" pdfxid:GTS_PDFXVersion="PDF/X-4">
 <dc:title><rdf:Alt><rdf:li xml:lang="x-default">${escaped}</rdf:li></rdf:Alt></dc:title>
</rdf:Description>
</rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>`
  pdf.catalog.set(
    PDFName.of('Metadata'),
    context.register(context.stream(new TextEncoder().encode(metadata), { Type: 'Metadata', Subtype: 'XML' })),
  )
}

export async function vectorPDF(
  doc: DesignDocument,
  boards: Artboard[],
  embedICC: boolean,
  dpi: number,
  printerProfile?: Uint8Array,
  pdfX4 = false,
) {
  const pdf = await PDFDocument.create()
  const context = pdf.context
  pdf.setTitle(doc.metadata.title)
  pdf.registerFontkit(fontkit)
  const fonts = new Map<string, { font: PDFFont; source: fontkit.Font }>()
  const printer = printerProfile
    ? context.register(context.flateStream(printerProfile, { N: 4, Alternate: 'DeviceCMYK' }))
    : undefined
  const profile =
    embedICC && !printer
      ? context.register(context.flateStream(workingProfile(doc.metadata).data, { N: 3, Alternate: 'DeviceRGB' }))
      : undefined

  if (pdfX4) {
    if (!printer || !printerProfile) throw new Error('PDF/X-4 requires a CMYK output profile.')
    await preparePrintJob(pdf, doc.metadata.title, printer, printerProfile)
  }
  const resolution = doc.metadata.dpi ?? 96
  if (!Number.isFinite(resolution) || resolution <= 0 || !Number.isFinite(dpi) || dpi <= 0)
    throw new Error('Invalid PDF resolution.')
  const pt = 72 / resolution
  for (const board of boards) {
    if (board.isInfinite) throw new Error('Choose finite artboards for PDF export.')
    if (
      pdfX4 &&
      ![board.width, board.height].every((n) => n * pt >= 3 && n * pt <= 14400 && (n * dpi) / resolution >= 1)
    )
      throw new Error('Invalid PDF/X-4 page dimensions.')
    const page = pdf.addPage([board.width * pt, board.height * pt])
    if (printer && printerProfile) {
      if (pdfX4) {
        page.setTrimBox(0, 0, page.getWidth(), page.getHeight())
        page.setBleedBox(0, 0, page.getWidth(), page.getHeight())
      }
      const sheet = await printSheet(doc, board, dpi / resolution, printerProfile)
      const image = context.flateStream(sheet.inks, {
        Type: 'XObject',
        Subtype: 'Image',
        Width: sheet.width,
        Height: sheet.height,
        ColorSpace: pdfX4 ? 'DeviceCMYK' : ['ICCBased', printer],
        BitsPerComponent: 8,
      })
      const key = page.node.newXObject('Print', context.register(image))
      page.pushOperators(scale(board.width * pt, board.height * pt), drawObject(key))
      continue
    }
    const resources = page.node.normalizedEntries().Resources
    if (profile) resources.set(PDFName.of('ColorSpace'), context.obj({ DefaultRGB: ['ICCBased', profile] }))
    const shadings = context.obj({})
    resources.set(PDFName.of('Shading'), shadings)
    page.pushOperators(cm(pt, 0, 0, -pt, 0, board.height * pt))
    async function drawPixels(image: ImageData, width: number, height: number) {
      const png = await pdf.embedPng(imageDataToBase64PNG(image, image.width, image.height))
      const key = page.node.newXObject('Image', png.ref)
      page.pushOperators(cm(width, 0, 0, -height, 0, height), drawObject(key))
    }

    async function draw(layer: Layer) {
      if (!layer.visible) return
      const t = layer.transform
      const pivot = layer.type === 'vector' ? vectorPivot(layer) : null
      page.pushOperators(save(), translate(t.x, t.y))
      if (pivot) page.pushOperators(translate(pivot.x, pivot.y))
      page.pushOperators(scale(t.scaleX, t.scaleY), rotateDegrees(t.rotation))
      if (t.skewX || t.skewY)
        page.pushOperators(
          cm(1, Math.tan(((t.skewY ?? 0) * Math.PI) / 180), Math.tan(((t.skewX ?? 0) * Math.PI) / 180), 1, 0, 0),
        )
      if (pivot) page.pushOperators(translate(-pivot.x, -pivot.y))
      const ca = layer.opacity * (layer.type === 'vector' ? (layer.fill?.opacity ?? 1) : 1)
      const CA = layer.opacity * (layer.type === 'vector' ? (layer.stroke?.opacity ?? 1) : 1)
      if (ca !== 1 || CA !== 1)
        page.pushOperators(setGraphicsState(page.node.newExtGState('Opacity', context.obj({ ca, CA }))))
      if (layer.type === 'group') {
        for (const child of layer.children) await draw(child)
      } else if (layer.type === 'vector') {
        for (const path of layer.paths) {
          const ops = pathOps(path)
          const even = path.fillRule === 'evenodd'
          if (layer.fill?.type === 'solid' && layer.fill.color) {
            page.pushOperators(
              setFillingRgbColor(...rgb(layer.fill.color)),
              ...ops,
              even ? PDFOperator.of(PDFOperatorNames.FillEvenOdd) : fill(),
            )
          } else if (layer.fill?.gradient) {
            const g = layer.fill.gradient
            const stops = [...g.stops].sort((a, b) => a.offset - b.offset)
            if (
              stops.length < 2 ||
              stops[0]!.offset !== 0 ||
              stops.at(-1)!.offset !== 1 ||
              stops.some((s, i) => i > 0 && s.offset <= stops[i - 1]!.offset)
            )
              throw new Error('PDF gradients need distinct stops including both endpoints.')
            const functions = stops
              .slice(1)
              .map((s, i) =>
                context.register(
                  context.obj({ FunctionType: 2, Domain: [0, 1], C0: rgb(stops[i]!.color), C1: rgb(s.color), N: 1 }),
                ),
              )
            const bounds = layer.paths.map(getPathBBox).reduce(mergeBBox)
            const w = bounds.maxX - bounds.minX,
              h = bounds.maxY - bounds.minY
            const x = w * g.x,
              y = h * g.y,
              len = Math.max(w, h),
              angle = ((g.angle ?? 0) * Math.PI) / 180
            const dx = (Math.cos(angle) * len) / 2,
              dy = (Math.sin(angle) * len) / 2
            const radial = g.type === 'radial'
            const shading = context.obj({
              ShadingType: radial ? 3 : 2,
              ColorSpace: 'DeviceRGB',
              Coords: radial ? [x, y, 0, x, y, len * (g.radius ?? 0.5)] : [x - dx, y - dy, x + dx, y + dy],
              Extend: [true, true],
              Function:
                functions.length === 1
                  ? functions[0]!
                  : {
                      FunctionType: 3,
                      Domain: [0, 1],
                      Functions: functions,
                      Bounds: stops.slice(1, -1).map((s) => s.offset),
                      Encode: functions.flatMap(() => [0, 1]),
                    },
            })
            const key = PDFName.of('Gradient' + shadings.keys().length)
            shadings.set(key, context.register(shading))
            page.pushOperators(
              save(),
              ...ops,
              even ? clipEvenOdd() : clip(),
              endPath(),
              PDFOperator.of(PDFOperatorNames.ShadingFill, [key]),
              restore(),
            )
          } else if (layer.fill) throw new Error('Unsupported PDF vector fill')
          if (layer.stroke) {
            const s = layer.stroke
            page.pushOperators(
              setStrokingRgbColor(...rgb(s.color)),
              setLineWidth(s.width),
              setLineCap(s.linecap === 'butt' ? 0 : s.linecap === 'round' ? 1 : 2),
              setLineJoin(s.linejoin === 'miter' ? 0 : s.linejoin === 'round' ? 1 : 2),
            )
            if (s.dasharray) page.pushOperators(setDashPattern(s.dasharray, 0))
            page.pushOperators(...ops, stroke())
          }
        }
      } else if (layer.type === 'text') {
        const key = fontKey(layer)
        let loaded = fonts.get(key)
        if (!loaded) {
          const bytes = await fontBytes(layer)
          const source = fontkit.create(bytes)
          // PDF subset names require six uppercase letters followed by a plus sign.
          const prefix = Array.from(crypto.getRandomValues(new Uint8Array(6)), (n) =>
            String.fromCharCode(65 + (n % 26)),
          ).join('')
          loaded = {
            font: await pdf.embedFont(bytes, { subset: true, customName: prefix + '+' + source.postscriptName }),
            source,
          }
          fonts.set(key, loaded)
        }
        const { font, source } = loaded
        checkGlyphs(layer, source)
        const fontName = page.node.newFontDictionary('Font', font.ref)
        page.pushOperators(
          beginText(),
          setFontAndSize(fontName, layer.fontSize),
          setFillingRgbColor(...rgb(layer.color)),
          setCharacterSpacing(layer.letterSpacing),
        )
        for (const run of layoutText(layer, (text) => font.widthOfTextAtSize(text, layer.fontSize))) {
          const y = run.y + (layer.fontSize * source.ascent) / source.unitsPerEm
          page.pushOperators(setTextMatrix(1, 0, 0, -1, run.x, y), showText(font.encodeText(run.text)))
        }
        page.pushOperators(endText())
      } else if (layer.type === 'smart-object') {
        const image = rasterizeSmartObject(layer)
        if (!image) throw new Error(`Missing pixels in “${layer.name}”`)
        await drawPixels(image, layer.cachedWidth, layer.cachedHeight)
      } else if (layer.type === 'raster') {
        const image = getRasterData(layer.imageChunkId)
        if (!image) throw new Error(`Missing pixels in “${layer.name}”`)
        await drawPixels(image, layer.width, layer.height)
      } else if (layer.type === 'fill' && layer.fillType === 'solid' && layer.color) {
        page.pushOperators(setFillingRgbColor(...rgb(layer.color)), rectangle(0, 0, board.width, board.height), fill())
      } else throw new Error(`Unsupported layer “${layer.name}” in PDF`)
      page.pushOperators(restore())
    }

    async function composite(first: number, end: number, backgroundColor: string) {
      // Hidden guides still supply geometry for text on paths.
      const layers = board.layers.map((layer, index) =>
        index >= first && index < end ? layer : { ...layer, visible: false },
      )
      const canvas = await renderArtboardCanvas({ ...board, layers, backgroundColor }, dpi / resolution)
      page.pushOperators(save())
      await drawPixels(
        canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height),
        board.width,
        board.height,
      )
      page.pushOperators(restore())
    }

    // Backdrop-dependent layers share a render pass with all content below them.
    // Independent masks and clipping stacks should leave nearby type and vectors editable.
    let index = 0
    for (const [i, layer] of board.layers.entries()) {
      if (!layer.clipToBelow && needsBackdrop(layer)) index = i + 1
    }
    if (index) {
      while (board.layers[index]?.clipToBelow) index++
      await composite(0, index, board.backgroundColor)
    } else if (!['transparent', '#00000000'].includes(board.backgroundColor)) {
      page.pushOperators(
        setFillingRgbColor(...rgb(board.backgroundColor)),
        rectangle(0, 0, board.width, board.height),
        fill(),
      )
    }
    while (index < board.layers.length) {
      const first = index
      const layer = board.layers[index++]!
      while (board.layers[index]?.clipToBelow) index++
      if (!layer.visible || layer.clipToBelow || !layer.opacity) continue
      if (index > first + 1 || needsComposite([layer])) await composite(first, index, 'transparent')
      else await draw(layer)
    }
  }
  const data = await pdf.save({ useObjectStreams: false })
  // pdf-lib 1.17.1 emits a fixed 1.7 header. This branch uses only PDF 1.6 features.
  if (pdfX4) data.set(new TextEncoder().encode('%PDF-1.6'))
  return new Blob([data.buffer as ArrayBuffer], { type: 'application/pdf' })
}
