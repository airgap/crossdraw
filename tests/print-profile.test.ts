import { beforeAll, afterAll, expect, test } from 'bun:test'
import { Canvas, ImageData as NativeImageData } from '@napi-rs/canvas'
import { PDFDocument, PDFArray, PDFName, PDFStream, PDFDict } from 'pdf-lib/es'
import { unzlibSync } from 'fflate'
import { displayTransform, workingProfile } from '@/io/rgb-profile'
import { exportArtboardToPDF } from '@/io/pdf-export'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { useEditorStore } from '@/store/editor.store'
import { neutralPrinter } from './fixtures/neutral-printer'

const previous = useEditorStore.getState()
const globals = { OffscreenCanvas: globalThis.OffscreenCanvas, ImageData: globalThis.ImageData }
beforeAll(() => Object.assign(globalThis, { OffscreenCanvas: Canvas, ImageData: NativeImageData }))
afterAll(() => {
  Object.assign(globalThis, globals)
  useEditorStore.setState(previous)
})

// The shared test profile only decodes ink. Add Lab → K separation so the print
// writer exercises both paper and solid black without needing a system profile.
function bidirectionalPrinter() {
  const gray = neutralPrinter()
  const offset = gray.length + 12
  const data = new Uint8Array(offset + 48 + 3 * 256 + 8 * 4 + 4 * 256)
  data.set(gray.subarray(0, 144))
  data.set(gray.subarray(144), 156)
  const view = new DataView(data.buffer)
  view.setUint32(0, data.length)
  view.setUint32(128, 2)
  view.setUint32(136, 156)
  data.set(new TextEncoder().encode('B2A0'), 144)
  view.setUint32(148, offset)
  view.setUint32(152, data.length - offset)
  data.set(gray.subarray(144, 192), offset)
  data.set([3, 4, 2], offset + 8)
  let p = offset + 48
  const ramp = Uint8Array.from({ length: 256 }, (_, i) => i)
  for (let j = 0; j < 3; j++, p += 256) data.set(ramp, p)
  for (let j = 0; j < 8; j++, p += 4) data[p + 3] = j < 4 ? 255 : 0
  for (let j = 0; j < 4; j++, p += 256) data.set(ramp, p)
  return data
}

test('PDF/X-4 separates every selected page for one embedded press profile at physical size', async () => {
  const state = useEditorStore.getState
  state().newDocument({ title: 'Page & proof <01>', width: 300, height: 150, dpi: 300, backgroundColor: '#000000' })
  state().addArtboard('Page two', 150, 300)
  const printer = bidirectionalPrinter()
  const blob = await exportArtboardToPDF(state().document, undefined, {
    allArtboards: true,
    dpi: 300,
    printerProfile: printer,
    pdfX4: true,
  })
  const bytes = await blob.arrayBuffer()
  expect(new TextDecoder().decode(bytes.slice(0, 8))).toBe('%PDF-1.6')
  const pdf = await PDFDocument.load(bytes, { updateMetadata: false })
  const name = PDFName.of
  const intents = pdf.catalog.lookup(name('OutputIntents'), PDFArray)
  expect(intents.size()).toBe(1)
  const intent = intents.lookup(0, PDFDict)
  expect(String(intent.get(name('S')))).toBe('/GTS_PDFX')
  const profile = intent.lookup(name('DestOutputProfile'), PDFStream)
  expect(unzlibSync(profile.getContents())).toEqual(printer)
  expect(String(profile.dict.get(name('N')))).toBe('4')
  const metadata = pdf.catalog.lookup(name('Metadata'), PDFStream)
  expect(metadata.dict.has(name('Filter'))).toBe(false)
  const xml = new TextDecoder().decode(metadata.getContents())
  expect(xml).toContain('pdfxid:GTS_PDFXVersion="PDF/X-4"')
  expect(xml).toContain('Page &amp; proof &lt;01&gt;')
  expect(xml).toContain('pdf:Trapped="False"')
  expect(pdf.context.trailerInfo.ID).toBeInstanceOf(PDFArray)
  expect(pdf.getPageCount()).toBe(2)
  for (const [i, page] of pdf.getPages().entries()) {
    expect(page.getSize()).toEqual(i ? { width: 36, height: 72 } : { width: 72, height: 36 })
    expect(page.getTrimBox()).toEqual(page.getMediaBox())
    expect(page.getBleedBox()).toEqual(page.getTrimBox())
    const images = page.node.Resources()!.lookup(name('XObject'), PDFDict)
    expect(images.keys()).toHaveLength(1)
    const image = images.lookup(images.keys()[0]!, PDFStream)
    expect(String(image.dict.get(name('ColorSpace')))).toBe('/DeviceCMYK')
    const pixels = unzlibSync(image.getContents())
    expect(pixels).toHaveLength(300 * 150 * 4)
    expect(pixels.slice(0, 3)).toEqual(new Uint8Array(3))
    if (i === 0) expect(pixels[3]).toBeGreaterThan(250)
    else expect(pixels[3]).toBeLessThan(5)
  }
})

test('PDF/X-4 rejects missing, RGB and decode-only printer profiles', async () => {
  const state = useEditorStore.getState
  state().newDocument({ width: 64, height: 64 })
  const run = (printerProfile?: Uint8Array) =>
    exportArtboardToPDF(state().document, undefined, { pdfX4: true, printerProfile })
  await expect(run()).rejects.toThrow('CMYK output profile')
  await expect(run(workingProfile({ colorspace: 'p3' }).data)).rejects.toThrow('CMYK output profile')
  await expect(run(neutralPrinter())).rejects.toThrow('RGB to CMYK')
})

test('wide-gamut display conversion preserves alpha across chunks and keeps the assigned source on undo', async () => {
  const state = useEditorStore.getState
  state().newDocument({ width: 64, height: 64 })
  const profile = workingProfile({ colorspace: 'p3' })
  const doc = state().document
  useEditorStore.setState({ document: { ...doc, metadata: { ...doc.metadata, iccProfile: profile } } })
  const size = 262146
  const rgba = new Uint8ClampedArray(size * 4)
  const sample = [203, 97, 83, 186, 61, 184, 216, 255]
  rgba.set(sample)
  rgba.set(sample, rgba.length - sample.length)
  const preview = await displayTransform(workingProfile(state().document.metadata).data)
  try {
    preview.apply(rgba)
  } finally {
    preview.close()
  }
  // Pillow ImageCms with relative colorimetric intent.
  expect([...rgba.slice(0, 8)]).toEqual([218, 89, 77, 186, 0, 187, 220, 255])
  expect(rgba.slice(-8)).toEqual(rgba.slice(0, 8))
  state().assignRGBProfile('adobe-rgb')
  expect(state().document.metadata.iccProfile).toBeUndefined()
  state().undo()
  const reopened = decodeDocument(encodeDocument(state().document))
  expect(reopened.metadata.iccProfile?.data).toEqual(profile.data)
  state().redo()
  expect(state().document.metadata.colorspace).toBe('adobe-rgb')
  expect(state().document.metadata.iccProfile).toBeUndefined()
})
