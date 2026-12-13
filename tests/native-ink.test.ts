import { expect, test } from 'bun:test'
import { createCanvas, loadImage } from '@napi-rs/canvas'
import { encodeDocument, parseDocument } from '@/io/file-format'
import { exportArtboardToSVG } from '@/io/svg-export'

test('native pressure ink stays editable with a tapered path, round tap and fractional coordinates', async () => {
  const file = Bun.file(new URL('../native/fixtures/pressure.crow', import.meta.url))
  const { document } = parseDocument(await file.arrayBuffer())
  const copy = parseDocument(encodeDocument(document))
  expect(copy.document).toEqual(document)
  const [board] = copy.document.artboards
  expect(board!.layers.map((layer) => layer.type)).toEqual(['vector', 'vector', 'vector'])
  const first = board!.layers[0]!
  if (first.type !== 'vector') throw new Error('Expected an editable vector')
  expect(first.paths[0]!.segments[1]).toEqual({ type: 'line', x: 384.5, y: 200 })
  const svg = exportArtboardToSVG(copy.document)
  const image = await loadImage(Buffer.from(svg))
  const canvas = createCanvas(image.width, image.height)
  const ctx = canvas.getContext('2d')
  ctx.drawImage(image, 0, 0)
  const pixels = ctx.getImageData(0, 0, image.width, image.height).data
  const ink = (x: number, y: number) => pixels[4 * (y * image.width + x)]! < 128
  const width = (x: number) => Array.from({ length: 30 }, (_, i) => ink(x, 185 + i)).filter(Boolean).length
  expect(ink(256, 400)).toBe(true)
  expect(ink(256, 410)).toBe(false)
  expect(width(144)).toBeGreaterThan(0)
  expect(width(144)).toBeLessThan(width(384))
  expect(width(384)).toBeLessThan(width(860))
})
