import { afterEach, beforeEach, expect, test } from 'bun:test'
import { getRasterData, storeRasterData, deleteRasterData } from '@/store/raster-data'
import { getSnapshot, storeSnapshot } from '@/store/raster-undo'
import { useEditorStore } from '@/store/editor.store'
import { useToastStore } from '@/ui/toast'
import { beginStroke, paintStroke, endStroke, cancelBrushStroke, isBrushDrawing } from '@/tools/brush'
import { sampleHistory, useHistoryBrush } from '@/tools/history-brush'
import { decodeDocument, encodeDocument } from '@/io/file-format'

const state = useEditorStore.getState
const originalWindow = globalThis.window
beforeEach(() => {
  state().newDocument({ width: 24, height: 24, title: 'Proof' })
  useToastStore.setState({ toasts: [] })
})
afterEach(() => {
  if (originalWindow === undefined) Reflect.deleteProperty(globalThis, 'window')
  else globalThis.window = originalWindow
  state().newDocument()
})

test('a vector branch and a document reset release detached snapshot regions', () => {
  const a = new ImageData(2, 2),
    b = new ImageData(2, 2)
  b.data[1] = 7
  const id = 'recovery-test-branch'
  storeRasterData(id, b)
  try {
    state().pushRasterHistory('paint', id, a, b)
    const entry = state().history[0]!
    state().undo()
    expect(getSnapshot(entry.rasterBeforeId!)).toBeDefined()
    state().addArtboard('branch', 1, 1)
    expect(getSnapshot(entry.rasterBeforeId!)).toBeUndefined()
    expect(getSnapshot(entry.rasterAfterId!)).toBeUndefined()
    state().pushRasterHistory('paint', id, a, b)
    const last = state().history.at(-1)!
    state().newDocument()
    expect(getSnapshot(last.rasterBeforeId!)).toBeUndefined()
    expect(getSnapshot(last.rasterAfterId!)).toBeUndefined()
  } finally {
    deleteRasterData(id)
  }
})

test('the byte limit drops an oversized undo after the next edit', () => {
  const region = {
    chunkId: 'large',
    x: 0,
    y: 0,
    width: 4097,
    height: 4096,
    data: new Uint8ClampedArray(4097 * 4096 * 4),
  }
  const before = storeSnapshot(region)
  const after = storeSnapshot({ ...region, data: new Uint8ClampedArray(region.data.length) })
  useEditorStore.setState({
    historyIndex: 0,
    history: [{ description: 'Large', patches: [], inversePatches: [], rasterBeforeId: before, rasterAfterId: after }],
  })
  state().addArtboard('next', 1, 1)
  expect(state().history).toHaveLength(1)
  expect(getSnapshot(before)).toBeUndefined()
  expect(getSnapshot(after)).toBeUndefined()
})

test('painting from an earlier state restores only the sampled area and supports Undo and Redo', () => {
  const paint = (color: string, size: number) => {
    const id = beginStroke()!
    paintStroke([{ x: 12, y: 12 }], { color, size, hardness: 1, opacity: 1, flow: 1 })
    endStroke()
    return id
  }
  const id = paint('#ff0000', 16)
  const rgb = (x: number) =>
    getRasterData(id)!
      .data.slice((12 * 24 + x) * 4, (12 * 24 + x) * 4 + 3)
      .join(',')
  try {
    paint('#0000ff', 16)
    state().undo()
    expect(rgb(12)).toBe('255,0,0')
    sampleHistory(state().document.id, id, 'red')
    state().redo()
    expect(rgb(12)).toBe('0,0,255')
    paint('#111111', 6)
    expect(rgb(12)).toBe('255,0,0')
    expect(rgb(17)).toBe('0,0,255')
    state().undo()
    expect(rgb(12)).toBe('0,0,255')
    state().redo()
    expect(rgb(12)).toBe('255,0,0')
    state().newDocument()
    expect(useHistoryBrush.getState().source).toBeNull()
  } finally {
    deleteRasterData(id)
  }
})

test('Save Copy verifies bytes without clearing dirty, and rejects a corrupted readback', async () => {
  let written: ArrayBuffer,
    corrupt = false
  globalThis.window = {
    showSaveFilePicker: async () => ({
      createWritable: async () => ({
        write: async (bytes: ArrayBuffer) => {
          written = bytes.slice(0)
        },
        close: async () => {},
      }),
      getFile: async () => new Blob([corrupt ? written.slice(1) : written]),
    }),
  } as unknown as Window & typeof globalThis
  useEditorStore.setState({ filePath: 'original.crow', isDirty: true })
  await state().saveCopy()
  expect(decodeDocument(written!).id).toBe(state().document.id)
  expect(state().filePath).toBe('original.crow')
  expect(state().isDirty).toBe(true)
  corrupt = true
  await state().saveAs()
  expect(state().isDirty).toBe(true)
  expect(useToastStore.getState().toasts.at(-1)?.message).toContain('differs')
})

test('a later edit stays dirty when the picker completes', async () => {
  let written: ArrayBuffer
  globalThis.window = {
    showSaveFilePicker: async () => ({
      createWritable: async () => ({
        write: async (bytes: ArrayBuffer) => {
          written = bytes
          state().addArtboard('Later', 2, 2)
        },
        close: async () => {},
      }),
      getFile: async () => new Blob([written]),
    }),
  } as unknown as Window & typeof globalThis
  await state().save()
  expect(decodeDocument(written!).artboards).toHaveLength(1)
  expect(state().document.artboards).toHaveLength(2)
  expect(state().isDirty).toBe(true)
})

test('a canceled gesture cannot restore old pixels into another file sharing chunk ids', () => {
  const id = beginStroke()!
  paintStroke([{ x: 4, y: 4 }], { size: 3, hardness: 1, color: '#ff0000' })
  endStroke()
  const copy = encodeDocument({ ...state().document, id: 'another-file' })
  const original = getRasterData(id)!.data.slice()
  beginStroke()
  paintStroke([{ x: 16, y: 12 }], { size: 5, hardness: 1, color: '#0022dd' })
  endStroke()
  expect(getRasterData(id)!.data).not.toEqual(original)
  beginStroke()
  paintStroke([{ x: 12, y: 12 }], { size: 5, hardness: 1, color: '#00cc00' })
  const incoming = decodeDocument(copy)
  expect(isBrushDrawing()).toBe(false)
  useEditorStore.setState({ document: incoming, history: [], historyIndex: -1 })
  cancelBrushStroke()
  expect(getRasterData(id)!.data).toEqual(original)
  deleteRasterData(id)
})
