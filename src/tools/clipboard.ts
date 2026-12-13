import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import { getRasterData, rasterReferences } from '@/store/raster-data'
import { copyLayerTree } from '@/animation/cels'
import type { Artboard, Layer, GroupLayer } from '@/types'
import { pasteWebTextStyle } from '@/tools/web-text-paste'
import { activeInkLayer, selectedInkMark } from '@/tools/ink'
import { isInkMark } from '@/tools/ink-geometry'
import { isBrushDrawing } from '@/tools/brush'
import { isEraserDrawing } from '@/tools/eraser'
import { isSmudgeDrawing } from '@/tools/smudge'
import { isMixerDrawing } from '@/tools/mixer-brush'
import { isPencilDrawing } from '@/tools/pencil'

let clipboardLayers: Layer[] = []
let clipboardPixels = new Map<string, ImageData>()
let clipboardStroke = false
let pasteCount = 0

function pencilGroup(board: Artboard) {
  const store = useEditorStore.getState()
  if (store.activeTool === 'pencil') return activeInkLayer(board, store.selection)
}

function drawing() {
  return isBrushDrawing() || isPencilDrawing() || isEraserDrawing() || isMixerDrawing() || isSmudgeDrawing()
}

export function copyLayers() {
  const store = useEditorStore.getState()
  const board = getActiveArtboard()
  if (!board || !store.selection.layerIds.length || drawing()) return false
  const group = pencilGroup(board)
  const mark = group && selectedInkMark(group, store.selection)
  if (group && !mark) return false
  const layers =
    group && mark
      ? [{ ...group, children: [mark] }]
      : board.layers.filter((layer) => store.selection.layerIds.includes(layer.id))
  if (!layers.length) return false
  // The source may change or be closed before a paste, including between repeated pastes.
  const pixels = new Map<string, ImageData>()
  for (const id of rasterReferences({ artboards: [{ layers }] })) {
    const image = getRasterData(id)
    if (!image) throw new Error('Missing raster data: ' + id)
    pixels.set(id, new ImageData(new Uint8ClampedArray(image.data), image.width, image.height))
  }
  clipboardLayers = structuredClone(layers)
  clipboardPixels = pixels
  clipboardStroke = !!mark
  pasteCount = 0
  return true
}

function insertStroke(board: Artboard, group: GroupLayer, mark: Layer, operation: 'Paste' | 'Duplicate') {
  if (!isInkMark(mark)) throw new Error('Invalid ink stroke')
  useEditorStore
    .getState()
    .editInk(board.id, group.id, operation + ' ink stroke', (children) => children.push(mark), mark.paths[0].id)
}

export async function pasteLayers() {
  if (drawing()) return
  if (!clipboardLayers.length) {
    await pasteWebTextStyle()
    return
  }

  const store = useEditorStore.getState()
  const board = getActiveArtboard()
  if (!board || store.readOnlyMode) return
  const group = clipboardStroke && pencilGroup(board)
  if (group) {
    if (group.locked || !group.visible || group.autoLayout) return
    const source = clipboardLayers[0] as GroupLayer
    const [mark] = copyLayerTree(source.children, 'duplicate', (id) => clipboardPixels.get(id))
    insertStroke(board, group, mark!, 'Paste')
    return
  }
  const copies = copyLayerTree(clipboardLayers, 'duplicate', (id) => clipboardPixels.get(id))
  const offset = ++pasteCount * 10
  for (const clone of copies) {
    clone.name += ' Copy'
    // Raster painting uses artboard coordinates and needs the original pixel origin.
    if (clone.type !== 'raster') {
      clone.transform.x += offset
      clone.transform.y += offset
    }
  }
  store.importLayersToArtboard(board.id, copies, store.selection)
}

export function duplicateSelection() {
  const store = useEditorStore.getState()
  const board = getActiveArtboard()
  if (!board || store.readOnlyMode || drawing()) return
  const group = pencilGroup(board)
  if (!group) return store.duplicateLayer(board.id, store.selection.layerIds)
  const mark = selectedInkMark(group, store.selection)
  if (!mark || group.locked || !group.visible || group.autoLayout) return
  const [copy] = copyLayerTree([mark], 'duplicate')
  insertStroke(board, group, copy!, 'Duplicate')
}

export function deleteSelection(operation: 'Delete' | 'Cut' = 'Delete') {
  const store = useEditorStore.getState()
  const board = getActiveArtboard()
  if (!board || store.readOnlyMode || drawing() || !store.selection.layerIds.length) return
  const group = pencilGroup(board)
  if (group) {
    // Key repeat after deleting a stroke must never remove the containing ink layer.
    const mark = selectedInkMark(group, store.selection)
    if (!mark || group.locked || !group.visible || group.autoLayout) return
    const index = group.children.indexOf(mark)
    store.editInk(board.id, group.id, operation + ' ink stroke', (children) => children.splice(index, 1))
    return
  }
  store.deleteSelectedLayers(board.id, operation)
}

export function cutLayers() {
  if (!useEditorStore.getState().readOnlyMode && copyLayers()) deleteSelection('Cut')
}

export function hasClipboard(): boolean {
  return clipboardLayers.length > 0
}
