import { afterAll, beforeAll, expect, test } from 'bun:test'
import { Canvas, ImageData as NativeImageData, Path2D as NativePath } from '@napi-rs/canvas'
import { useEditorStore } from '@/store/editor.store'
import { applyColorBalance } from '@/effects/color-balance'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { exportArtboardToPSD } from '@/io/psd-export'
import { importPSD } from '@/io/psd-import'
import { clearCanvasPool } from '@/render/canvas-pool'
import type { ColorBalanceParams, DesignDocument } from '@/types'

const saved = {
  OffscreenCanvas: globalThis.OffscreenCanvas,
  ImageData: globalThis.ImageData,
  Path2D: globalThis.Path2D,
}
beforeAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, { OffscreenCanvas: Canvas, ImageData: NativeImageData, Path2D: NativePath })
})
afterAll(() => {
  clearCanvasPool()
  Object.assign(globalThis, saved)
})

const state = useEditorStore.getState
const tones: ColorBalanceParams = {
  shadows: [-100, 20, 28],
  midtones: [-7, 13, -4],
  highlights: [100, -96, 38],
  preserveLuminosity: true,
}

function balance(doc: DesignDocument) {
  const layer = doc.artboards[0]!.layers.at(-1)!
  if (layer.type !== 'adjustment' || layer.adjustmentType !== 'color-balance')
    throw Error('Missing editable Color Balance')
  return layer
}

function drawing(params: ColorBalanceParams) {
  state().newDocument({ width: 3, height: 1, title: 'Balance' })
  const id = state().document.artboards[0]!.id
  state().addAdjustmentLayer(id, 'color-balance')
  const layer = balance(state().document)
  state().updateLayer(id, layer.id, { params })
  return state().document
}

function record(data: ArrayBuffer) {
  const pos = Buffer.from(data).indexOf('8BIMblnc')
  if (pos < 0) throw Error('Missing Color Balance record')
  return new DataView(data, pos + 8, 24)
}

test('signed shadows, midtones, highlights and luminosity survive edits, history and PSD plus .crow reopen', async () => {
  const doc = drawing(tones)
  const psd = await exportArtboardToPSD(doc)
  const block = record(psd)
  expect(block.getUint32(0)).toBe(20)
  expect(Array.from({ length: 9 }, (_, i) => block.getInt16(4 + i * 2))).toEqual([
    -100, 20, 28, -7, 13, -4, 100, -96, 38,
  ])
  expect(block.getUint8(22)).toBe(1)
  expect(block.getUint8(23)).toBe(0)
  const reopened = decodeDocument(encodeDocument(await importPSD(psd)))
  expect(balance(reopened).params).toEqual(tones)
  useEditorStore.setState({ document: reopened, history: [], historyIndex: -1 })
  const next: ColorBalanceParams = { ...tones, midtones: [0, -20, 90], preserveLuminosity: false }
  state().updateLayer(reopened.artboards[0]!.id, balance(reopened).id, { params: next })
  expect(balance(state().document).params).toEqual(next)
  state().undo()
  expect(balance(state().document).params).toEqual(tones)
  state().redo()
  const edited = await exportArtboardToPSD(state().document)
  expect(record(edited).getUint8(22)).toBe(0)
  expect(balance(await importPSD(edited)).params).toEqual(next)
})

test('legacy scalar tones expand exactly, fractional or excessive controls cannot export', async () => {
  const psd = await exportArtboardToPSD(drawing({ ...tones, shadows: 30 }))
  const block = record(psd)
  block.setUint32(0, 19)
  block.setInt16(10, -89)
  expect(balance(await importPSD(psd)).params).toEqual({ ...tones, shadows: [30, -15, -15], midtones: [-89, 13, -4] })
  for (const shadows of [31, [1.5, 2, 3], [101, 0, 0]] as const) {
    await expect(
      exportArtboardToPSD(drawing({ ...tones, shadows: typeof shadows === 'number' ? shadows : [...shadows] })),
    ).rejects.toThrow('Unsupported adjustment settings')
  }
})

test('truncation, unrecognized flags, bad channel values and padding cannot silently import', async () => {
  const psd = await exportArtboardToPSD(drawing(tones))
  for (const offset of [4, 22, 23]) {
    const bad = psd.slice(0)
    record(bad).setUint8(offset, 2)
    await expect(importPSD(bad)).rejects.toThrow('Unsupported adjustment')
  }
  record(psd).setUint32(0, 18)
  await expect(importPSD(psd)).rejects.toThrow('Invalid PSD block length')
})

test('preserving luminosity keeps both gamut boundaries, midtone luminance and independent alpha', () => {
  const data = Uint8ClampedArray.of(0, 0, 0, 51, 128, 128, 128, 87, 255, 255, 255, 240)
  const color: ColorBalanceParams = { shadows: [80, 0, 0], midtones: [100, 0, 0], highlights: [0, -50, 0] }
  const normal = data.slice()
  applyColorBalance(normal, color)
  expect([...normal]).toEqual([80, 0, 0, 51, 228, 128, 128, 87, 255, 205, 255, 240])
  applyColorBalance(data, { ...color, preserveLuminosity: true })
  expect([...data]).toEqual([0, 0, 0, 51, 198, 98, 98, 87, 255, 255, 255, 240])
})
