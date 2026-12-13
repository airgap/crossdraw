import { translateLabel } from '@/i18n'
import { v4 as uuid } from 'uuid'
import { create } from 'zustand'
import type { Artboard, GroupLayer, Layer, SelectionState, Stroke, VectorLayer } from '@/types'
import { useEditorStore } from '@/store/editor.store'
import { interpolateWidth, WIDTH_PRESETS } from '@/render/variable-stroke'
import { addToast } from '@/ui/toast'
import { adjustInkWidth, bendInk, hitTestInk, isInkMark, joinInk, splitInk, trimInk } from './ink-geometry'

export const inkModes = {
  draw: 'Draw',
  pick: 'Select stroke',
  bend: 'Bend by dragging',
  width: 'Drag up to widen, down to narrow',
  trim: 'Trim end to crossing',
  split: 'Split at point',
  join: 'Join to selected stroke',
  erase: 'Erase stroke',
}

export const useInkTool = create<{
  mode: keyof typeof inkModes
  pen: 'round' | 'square' | 'taper'
  opacity: number
}>(() => ({ mode: 'draw', pen: 'round', opacity: 1 }))

export function createInkLayer(board: Artboard) {
  const store = useEditorStore.getState()
  const group: GroupLayer = {
    id: uuid(),
    name: `Ink ${board.layers.filter((l) => l.type === 'group' && l.inkLayer).length + 1}`,
    type: 'group',
    inkLayer: true,
    children: [],
    visible: true,
    locked: false,
    opacity: 1,
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    blendMode: 'normal',
  }
  useInkTool.setState({ mode: 'draw' })
  store.addLayer(board.id, group, store.selection)
}

export function activeInkLayer(board: Artboard, selection: SelectionState) {
  if (selection.layerIds.length !== 1) return
  const group = board.layers.find((l) => l.id === selection.layerIds[0])
  if (group?.type === 'group' && group.inkLayer) return group
}

export function selectedInkMark(group: GroupLayer, selection: SelectionState) {
  const path = selection.pathIds?.[0]
  if (!path) return
  const mark = group.children.find((l) => l.type === 'vector' && l.paths[0]?.id === path)
  if (mark && isInkMark(mark)) return mark
}

export function changeInkStroke(board: Artboard, group: GroupLayer, patch: Partial<Stroke>) {
  const store = useEditorStore.getState()
  const mark = selectedInkMark(group, store.selection)
  if (!mark || !activeInkLayer(board, store.selection)) return
  const index = group.children.indexOf(mark)
  const current = store.document.artboards.find((a) => a.id === board.id)
  if (!current || activeInkLayer(current, store.selection) !== group) return
  if (Object.entries(patch).every(([k, v]) => mark.stroke[k as keyof Stroke] === v)) return
  store.editInk(
    board.id,
    group.id,
    'Change ink stroke',
    (children) => {
      children[index] = { ...mark, stroke: { ...mark.stroke, ...patch } }
    },
    mark.paths[0].id,
  )
}

export function startInk(artboardId: string, docX: number, docY: number) {
  const store = useEditorStore.getState()
  const board = store.document.artboards.find((a) => a.id === artboardId)
  if (!board) return false
  const group = activeInkLayer(board, store.selection)
  if (!group) return
  const t = group.transform
  const sx = Math.tan(((t.skewX ?? 0) * Math.PI) / 180),
    sy = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
  const determinant = 1 - sx * sy
  if (
    !group.visible ||
    group.locked ||
    group.autoLayout ||
    !t.scaleX ||
    !t.scaleY ||
    Math.abs(determinant) < 1e-8 ||
    store.readOnlyMode
  )
    return false
  const sin = Math.sin((t.rotation * Math.PI) / 180),
    cos = Math.cos((t.rotation * Math.PI) / 180)
  const local = (x: number, y: number) => {
    const dx = (x - board.x - t.x) / t.scaleX,
      dy = (y - board.y - t.y) / t.scaleY
    const u = cos * dx + sin * dy,
      v = cos * dy - sin * dx
    return { x: (u - sx * v) / determinant, y: (v - sy * u) / determinant }
  }
  const from = local(docX, docY)
  const tolerance = 6 / (store.viewport.zoom * Math.min(Math.abs(t.scaleX), Math.abs(t.scaleY)))
  return { board, group, local, from, to: from, tolerance, ...useInkTool.getState() }
}

export type InkGesture = Exclude<ReturnType<typeof startInk>, false | undefined>

export function inkPen(stroke: Stroke, ink: InkGesture) {
  stroke.opacity = ink.opacity
  if (ink.pen === 'square') stroke.linecap = 'square'
  if (ink.pen === 'taper') {
    const taper = WIDTH_PRESETS.taper!
    const raw = stroke.widthProfile
    const stops = new Set(taper.map(([t]) => t))
    if (raw) for (const [t] of raw) stops.add(t)
    stroke.widthProfile = Array.from(stops)
      .sort((a, b) => a - b)
      .map((t) => [t, interpolateWidth(taper, t) * (raw ? interpolateWidth(raw, t) : 1)])
  }
}

export function commitInkMark(ink: InkGesture, layer: VectorLayer) {
  const store = useEditorStore.getState()
  const current = store.document.artboards.find((a) => a.id === ink.board.id)
  if (!current || activeInkLayer(current, store.selection) !== ink.group) return
  const mark = {
    ...layer,
    name: `Stroke ${ink.group.children.length + 1}`,
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
  }
  store.editInk(ink.board.id, ink.group.id, 'Draw ink stroke', (children) => children.push(mark), mark.paths[0]!.id)
}

export function eraseInkAt(docX: number, docY: number, artboardId: string): boolean {
  const ink = startInk(artboardId, docX, docY)
  if (!ink) return false
  ink.mode = 'erase'
  return commitInkGesture(ink)
}

export function commitInkGesture(ink: InkGesture): boolean {
  const { board, group, from, to, tolerance, mode } = ink
  const store = useEditorStore.getState()
  const current = store.document.artboards.find((a) => a.id === board.id)
  if (!current || activeInkLayer(current, store.selection) !== group || store.readOnlyMode) return false
  const hit = hitTestInk(group.children, from, tolerance)
  if (!hit) return false
  const { mark, index, cut } = hit
  const path = mark.paths[0].id
  const replace = (label: string, ...layers: Layer[]) => {
    store.editInk(
      board.id,
      group.id,
      label,
      (children) => children.splice(index, 1, ...layers),
      layers.length ? path : undefined,
    )
    return true
  }
  switch (mode) {
    case 'pick':
      useEditorStore.setState({ selection: { layerIds: [group.id], pathIds: [path] } })
      return true
    case 'erase':
      return replace('Erase ink stroke')
    case 'bend':
      if (to.x === from.x && to.y === from.y) return false
      return replace('Bend ink stroke', bendInk(mark, cut, to.x - from.x, to.y - from.y))
    case 'width':
      if (to.y === from.y) return false
      return replace(
        'Adjust local width',
        adjustInkWidth(mark, cut.position, ((from.y - to.y) * store.viewport.zoom) / 50),
      )
    case 'split': {
      const parts = splitInk(mark, cut)
      if (parts) return replace('Split ink stroke', ...parts)
      addToast(translateLabel('Split between the stroke endpoints.'), 'info')
      return false
    }
    case 'trim': {
      const trimmed = trimInk(mark, cut, group.children)
      if (trimmed) return replace('Trim ink stroke', trimmed)
      addToast(translateLabel('Tap the end beyond a crossing on this ink layer.'), 'info')
      return false
    }
    case 'join': {
      const first = selectedInkMark(group, store.selection)
      if (!first || first.id === mark.id) {
        useEditorStore.setState({ selection: { layerIds: [group.id], pathIds: [path] } })
        addToast(translateLabel('Tap another stroke to join the closest ends.'), 'info')
        return false
      }
      const joined = joinInk(first, mark)
      if (!joined) {
        addToast(
          translateLabel(
            'Join needs two non-empty strokes with matching color, opacity and caps. Width and pressure can differ.',
          ),
          'info',
        )
        return false
      }
      store.editInk(
        board.id,
        group.id,
        'Join ink strokes',
        (children) => {
          children[group.children.indexOf(first)] = joined
          children.splice(index, 1)
        },
        first.paths[0].id,
      )
      return true
    }
    case 'draw':
      return false
  }
}
