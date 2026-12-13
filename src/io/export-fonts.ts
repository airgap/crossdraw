import fontkit from '@pdf-lib/fontkit'
import { getFontBuffer, getFontSources } from '@/fonts/loader'
import { layoutText } from '@/render/text-layout'
import { parseSVGPathD } from '@/io/svg-import'
import { exportArtboardToSVG } from '@/io/svg-export'
import type { DesignDocument, Layer, Segment, TextLayer } from '@/types'

export function fontKey(layer: TextLayer) {
  return JSON.stringify([layer.fontFamily, layer.fontWeight, layer.fontStyle])
}

export async function fontBytes(layer: TextLayer) {
  const bold = layer.fontWeight === 'bold'
  const italic = layer.fontStyle === 'italic'
  const weight = bold ? 700 : 400
  const sources = getFontSources(layer.fontFamily)?.filter((s) => {
    const [min, max] = s.weight.split(' ').map(Number)
    return s.style === layer.fontStyle && weight >= min! && weight <= (max ?? min!)
  })
  const face = sources?.find((s) => !s.unicodeRange || s.unicodeRange.includes('U+0000')) ?? sources?.[0]
  const bytes = face && getFontBuffer(face.src)
  if (bytes) {
    const data = new Uint8Array(bytes)
    if (String.fromCharCode(...data.subarray(0, 4)) === 'wOF2') {
      const { default: decompress } = await import('../fonts/vendor/wawoff2-decompress.mjs' as string)
      return new Uint8Array(await decompress(data))
    }
    return data
  }
  if (!['sans-serif', 'Arial', 'Helvetica', 'Liberation Sans'].includes(layer.fontFamily))
    throw new Error(`No embeddable font data for “${layer.fontFamily}”. Load the font or choose sans-serif.`)
  // Liberation Sans ships with PDF.js and has compatible metrics for the standard Latin sans family.
  const asset = bold
    ? italic
      ? await import('pdfjs-dist/standard_fonts/LiberationSans-BoldItalic.ttf?url')
      : await import('pdfjs-dist/standard_fonts/LiberationSans-Bold.ttf?url')
    : italic
      ? await import('pdfjs-dist/standard_fonts/LiberationSans-Italic.ttf?url')
      : await import('pdfjs-dist/standard_fonts/LiberationSans-Regular.ttf?url')
  const response = await fetch(asset.default)
  if (!response.ok) throw new Error('Could not load the bundled sans-serif font')
  return new Uint8Array(await response.arrayBuffer())
}

export function checkGlyphs(layer: TextLayer, font: fontkit.Font) {
  for (const symbol of layer.text.replace(/[\r\n]/g, '')) {
    if (!font.hasGlyphForCodePoint(symbol.codePointAt(0)!))
      throw new Error(`“${layer.fontFamily}” has no glyph for “${symbol}”.`)
  }
}

function outline(layer: TextLayer, font: fontkit.Font): Layer {
  const scale = layer.fontSize / font.unitsPerEm
  const segments: Segment[] = []
  for (const piece of layoutText(layer, (text) => font.layout(text).advanceWidth * scale)) {
    const run = font.layout(piece.text)
    let x = piece.x
    const baseline = piece.y + font.ascent * scale
    for (const [j, glyph] of run.glyphs.entries()) {
      const p = run.positions[j]!
      const dx = x + p.xOffset * scale,
        dy = baseline - p.yOffset * scale
      for (const s of parseSVGPathD(glyph.path.toSVG())) {
        if ('x' in s) {
          s.x = dx + s.x * scale
          s.y = dy - s.y * scale
        }
        if (s.type === 'quadratic') {
          s.cpx = dx + s.cpx * scale
          s.cpy = dy - s.cpy * scale
        }
        if (s.type === 'cubic') {
          s.cp1x = dx + s.cp1x * scale
          s.cp1y = dy - s.cp1y * scale
          s.cp2x = dx + s.cp2x * scale
          s.cp2y = dy - s.cp2y * scale
        }
        segments.push(s)
      }
      x += p.xAdvance * scale + layer.letterSpacing
    }
  }
  return {
    ...layer,
    type: 'vector',
    paths: [{ id: layer.id, segments, closed: true }],
    fill: { type: 'solid', color: layer.color, opacity: 1 },
    stroke: null,
  }
}

export async function exportSVGWithFonts(
  doc: DesignDocument,
  artboardId: string | undefined,
  mode: 'embed' | 'outline',
) {
  const artboard = artboardId ? doc.artboards.find((b) => b.id === artboardId) : doc.artboards[0]
  if (!artboard) throw new Error('No artboard found')
  const css: string[] = []
  const fonts = new Map<string, fontkit.Font>()
  async function convert(layers: Layer[]) {
    const converted: Layer[] = []
    for (const layer of layers) {
      if (!layer.visible) continue
      if (layer.type === 'group') converted.push({ ...layer, children: await convert(layer.children) })
      else if (layer.type === 'text') {
        const key = fontKey(layer)
        let font = fonts.get(key)
        if (!font) {
          const bytes = await fontBytes(layer)
          font = fontkit.create(bytes)
          fonts.set(key, font)
          if (mode === 'embed') {
            const pieces: string[] = []
            for (let i = 0; i < bytes.length; i += 24576)
              pieces.push(btoa(String.fromCharCode(...bytes.subarray(i, i + 24576))))
            const family = JSON.stringify(layer.fontFamily).replaceAll('&', '&amp;').replaceAll('<', '&lt;')
            css.push(
              `@font-face{font-family:${family};font-weight:${layer.fontWeight};font-style:${layer.fontStyle};src:url(data:font/ttf;base64,${pieces.join('')})}`,
            )
          }
        }
        checkGlyphs(layer, font)
        converted.push(mode === 'outline' ? outline(layer, font) : layer)
      } else converted.push(layer)
    }
    return converted
  }
  const layers = await convert(artboard.layers)
  const svg = exportArtboardToSVG({ ...doc, artboards: [{ ...artboard, layers }] })
  if (!css.length) return svg
  const index = svg.indexOf('>') + 1
  return svg.slice(0, index) + '<style>' + css.join('\n') + '</style>' + svg.slice(index)
}
