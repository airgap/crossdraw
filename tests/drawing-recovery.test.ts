import { afterEach, beforeEach, expect, test } from 'bun:test'
import { getRasterCanvas } from '@/store/raster-data'
import { copyLayers, duplicateSelection, cutLayers, pasteLayers, deleteSelection } from '@/tools/clipboard'
import { getRasterData, storeRasterData, deleteRasterData } from '@/store/raster-data'
import { getSnapshot, storeSnapshot } from '@/store/raster-undo'
import { useEditorStore } from '@/store/editor.store'
import { useToastStore } from '@/ui/toast'
import { beginStroke, paintStroke, endStroke, cancelBrushStroke, isBrushDrawing } from '@/tools/brush'
import { sampleHistory, useHistoryBrush } from '@/tools/history-brush'
import { beforeDocumentReplacement, decodeDocument, encodeDocument, parseDocument } from '@/io/file-format'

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

test('replacing a redo branch frees first-stroke pixels and its canvas, keeping live and redo pixels', () => {
  const initial = beginStroke()!
  paintStroke([{ x: 9, y: 9 }])
  endStroke()
  state().undo()
  expect(getRasterData(initial)).toBeDefined()
  state().redo()
  expect(getRasterData(initial)).toBeDefined()
  state().undo()
  const second = beginStroke()!
  paintStroke([{ x: 11, y: 10 }])
  endStroke()
  expect(getRasterData(initial)).toBeUndefined()
  expect(getRasterCanvas(initial)).toBeUndefined()
  expect(getRasterData(second)).toBeDefined()
  state().newDocument()
  expect(getRasterData(second)).toBeUndefined()
})

test('a pending first brush mark cannot be deleted or duplicated into undo history', async () => {
  state().setActiveTool('brush')
  const preview = beginStroke()!
  paintStroke([{ x: 9, y: 9 }])
  expect(copyLayers()).toBe(false)
  duplicateSelection()
  cutLayers()
  await pasteLayers()
  deleteSelection()
  cancelBrushStroke()
  state().undo()
  expect(state().history).toHaveLength(0)
  expect(state().document.artboards[0]!.layers).toHaveLength(0)
  expect(getRasterData(preview)).toBeUndefined()
  expect(decodeDocument(encodeDocument(state().document))).toEqual(state().document)
})

test('an asynchronous layer edit commits a pending first mark before generating inverse patches', () => {
  const board = state().document.artboards[0]!
  const preview = beginStroke()!
  paintStroke([{ x: 9, y: 9 }])
  state().deleteSelectedLayers(board.id, 'Delete')
  cancelBrushStroke()
  state().undo()
  expect(getRasterData(preview)).toBeDefined()
  expect(decodeDocument(encodeDocument(state().document))).toEqual(state().document)
  state().undo()
  expect(state().document.artboards[0]!.layers).toHaveLength(0)
  state().redo()
  state().redo()
  expect(state().document.artboards[0]!.layers).toHaveLength(0)
  state().addArtboard('next', 12, 12)
  expect(getRasterData(preview)).toBeDefined()
  state().undo()
  state().undo()
  expect(getRasterData(preview)).toBeDefined()
})

test('retiring a shared reference retains the surviving layer across undo, branch and eviction', () => {
  const id = beginStroke()!
  paintStroke([{ x: 4, y: 6 }])
  endStroke()
  const board = state().document.artboards[0]!
  const original = board.layers[0]!
  const pixels = getRasterData(id)
  expect(pixels).toBeDefined()
  state().addLayer(board.id, { ...original, id: 'also-here' })
  state().selectLayer(original.id)
  state().deleteSelectedLayers(board.id, 'Delete')
  state().undo()
  state().selectLayer('also-here')
  state().deleteSelectedLayers(board.id, 'Delete')
  for (let i = 0; i < 205; i++) state().setDocumentUnit(i % 2 ? 'px' : 'pt')
  expect(getRasterData(id)).toBe(pixels)
  expect(decodeDocument(encodeDocument(state().document))).toEqual(state().document)
})

test('New checkpoints committed paint before freeing chunks, excluding the active preview', () => {
  const id = beginStroke()!
  paintStroke([{ x: 3, y: 3 }], { size: 4, color: '#f04050' })
  endStroke()
  const previous = getRasterData(id)!.data.slice()
  const currentId = state().document.id
  beginStroke()
  paintStroke([{ x: 15, y: 15 }], { size: 6, color: '#00aa55' })
  const saved: ArrayBuffer[] = []
  const checkpoint = () => {
    saved.push(encodeDocument(state().document))
  }
  beforeDocumentReplacement.add(checkpoint)
  try {
    state().newDocument()
  } finally {
    beforeDocumentReplacement.delete(checkpoint)
  }
  expect(saved).toHaveLength(1)
  const { document, chunks } = parseDocument(saved[0]!)
  expect(document.id).toBe(currentId)
  expect(chunks[id]!.data).toEqual(new Uint8Array(previous.buffer))
  expect(getRasterData(id)).toBeUndefined()
})
