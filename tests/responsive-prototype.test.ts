import { test, expect } from 'bun:test'
import type { GroupLayer, VectorLayer, SymbolDefinition, SymbolInstanceLayer, Layer } from '@/types'
import { useEditorStore } from '@/store/editor.store'
import { resolveInstance } from '@/tools/symbols'
import { clampScroll, scrollRegions, interpolateLayers } from '@/prototype/motion'
import { decodeDocument, encodeDocument } from '@/io/file-format'

function rect(id: string, x = 0, y = 0): VectorLayer {
  return {
    type: 'vector',
    id,
    name: id,
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x, y, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    paths: [
      {
        id: 'path-' + id,
        segments: [
          { type: 'move', x: 0, y: 0 },
          { type: 'line', x: 100, y: 50 },
        ],
        closed: false,
      },
    ],
    fill: { type: 'solid', color: '#000000', opacity: 1 },
    stroke: null,
    shapeParams: { shapeType: 'rectangle', width: 100, height: 50 },
  }
}
function instance(id: string, symbolId: string): SymbolInstanceLayer {
  return { ...rect(id), type: 'symbol-instance', symbolId }
}
const state = useEditorStore.getState

test('resizing an artboard applies pins and wraps children atomically', () => {
  state().newDocument({ width: 500, height: 500 })
  const id = state().document.artboards[0]!.id
  const pin = rect('pin', 400, 450)
  pin.constraints = { horizontal: 'right', vertical: 'bottom' }
  const group: GroupLayer = {
    ...rect('group'),
    type: 'group',
    children: [rect('a'), rect('b')],
    autoLayout: {
      wrap: true,
      direction: 'horizontal',
      gap: 10,
      paddingTop: 0,
      paddingLeft: 0,
      paddingBottom: 0,
      paddingRight: 0,
      alignItems: 'start',
      justifyContent: 'start',
    },
  }
  state().addLayer(id, pin)
  state().addLayer(id, group)
  const before = state().document
  state().resizeArtboard(id, 200, 300)
  const after = state().document
  expect(after.artboards[0]!.layers[0]!.transform).toMatchObject({ x: 100, y: 250 })
  expect((after.artboards[0]!.layers[1] as GroupLayer).children[1]!.transform).toMatchObject({ x: 0, y: 60 })
  state().undo()
  expect(state().document).toEqual(before)
  state().redo()
  expect(state().document).toEqual(after)
})

test('scroll targets clamp to real content bounds and smart transitions interpolate matched contents once', () => {
  state().newDocument()
  const group: GroupLayer = {
    ...rect('group'),
    type: 'group',
    children: [rect('a'), rect('b', 30, 170)],
    scrollRegion: { width: 105, height: 110 },
  }
  const region = scrollRegions({ ...state().document.artboards[0]!, layers: [group] })[0]!
  expect(clampScroll(region, -20, 600)).toEqual({ x: 0, y: 110 })
  expect(clampScroll(region, 30, 40)).toEqual({ x: 25, y: 40 })
  const dest = rect('new', 100, 50)
  dest.name = 'a'
  dest.fill!.color = '#ffffff'
  const transition = { type: 'smart-animate', duration: 220, easing: 'linear' } as const
  const atHalf = interpolateLayers(group.children, [dest], 0.5, transition)
  expect(atHalf[0]).toMatchObject({ transform: { x: 50, y: 25 }, fill: { color: '#808080' } })
  expect(atHalf[1]!.opacity).toBe(0.5)
  expect(group.children[0]!.transform.x).toBe(0)
})

test('nested overrides survive detach, undo and reopen while linked siblings follow master edits', () => {
  state().newDocument()
  const id = state().document.artboards[0]!.id
  const inner: SymbolDefinition = { id: 'inner', name: 'Inner', width: 100, height: 50, layers: [rect('a'), rect('b')] }
  const nested = instance('nested', 'inner')
  nested.overrides = { a: { visible: false } }
  const outer: SymbolDefinition = { id: 'outer', name: 'Outer', width: 100, height: 50, layers: [nested] }
  state().importSymbolFromLibrary(inner)
  state().importSymbolFromLibrary(outer)
  state().addLayer(id, instance('first', 'outer'))
  state().addLayer(id, instance('second', 'outer'))
  const linked = state().document
  state().detachInstance(id, 'first')
  const detached = state().document
  state().undo()
  expect(state().document).toEqual(linked)
  state().redo()
  expect(state().document).toEqual(detached)
  state().importSymbolFromLibrary({ ...inner, layers: [rect('a'), rect('b', 50)] })
  const reopened = decodeDocument(encodeDocument(state().document))
  const [first, second] = reopened.artboards[0]!.layers
  const children = (group: Layer) => ((group as GroupLayer).children[0] as GroupLayer).children
  expect(first!.type).toBe('group')
  expect(children(first!)[0]!.visible).toBe(false)
  expect(children(first!)[1]!.transform.x).toBe(0)
  expect(children(first!)[1]!.id).not.toBe('b')
  expect(second!.type).toBe('symbol-instance')
  const resolved = resolveInstance(second as SymbolInstanceLayer, outer, reopened.symbols!)
  expect(children(resolved)[1]!.transform.x).toBe(50)
  expect(children(resolved)[0]!.visible).toBe(false)
})
