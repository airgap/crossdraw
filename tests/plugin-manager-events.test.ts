import { describe, test, expect, beforeEach, afterEach } from 'bun:test'
import type { VectorLayer } from '@/types'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import {
  registerPlugin,
  enablePlugin,
  disablePlugin,
  unregisterPlugin,
  clearAllPlugins,
  getLoadedPlugins,
  isPluginEnabled,
  type PluginManifest,
} from '@/plugins/plugin-manager'
import { stopPluginEventForwarding, type CrossdrawPluginAPI, type PluginEvent } from '@/plugins/plugin-api'
import { init as autoNameInit } from '@/plugins/examples/auto-name-layers'

function manifest(id: string): PluginManifest {
  return { id, name: id, version: '1.0.0', description: '', author: 'test', entryPoint: 'index.js' }
}

function vector(id: string, name: string): VectorLayer {
  return {
    id,
    name,
    type: 'vector',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    paths: [],
    fill: { type: 'solid', color: '#0000ff', opacity: 1 },
    stroke: null,
    shapeParams: { shapeType: 'rectangle', width: 10, height: 10 },
  }
}

const store = () => useEditorStore.getState()

function boardId(): string {
  const ab = getActiveArtboard()
  if (!ab) throw new Error('no artboard')
  return ab.id
}

function findLayer(id: string) {
  return getActiveArtboard()?.layers.find((l) => l.id === id)
}

/** Register + enable a plugin that records the given events; does NOT return a cleanup. */
function recorder(id: string, events: PluginEvent[]) {
  const log: Array<[PluginEvent, unknown[]]> = []
  let api: CrossdrawPluginAPI | null = null
  registerPlugin(manifest(id), (a) => {
    api = a
    for (const e of events) a.on(e, (...args) => log.push([e, args]))
  })
  enablePlugin(id)
  return { log, api: () => api!, count: (e: PluginEvent) => log.filter(([x]) => x === e).length }
}

beforeEach(() => {
  clearAllPlugins()
  stopPluginEventForwarding()
  store().newDocument()
  store().setActiveTool('select')
})

afterEach(() => {
  clearAllPlugins()
  stopPluginEventForwarding()
})

describe('plugin manager registration', () => {
  test('register, duplicate id, enable, disable, unregister', () => {
    registerPlugin(manifest('p'), () => {})
    expect(() => registerPlugin(manifest('p'), () => {})).toThrow('already registered')
    expect(getLoadedPlugins().map((p) => p.manifest.id)).toEqual(['p'])
    expect(isPluginEnabled('p')).toBe(false)
    enablePlugin('p')
    expect(isPluginEnabled('p')).toBe(true)
    disablePlugin('p')
    expect(isPluginEnabled('p')).toBe(false)
    unregisterPlugin('p')
    expect(getLoadedPlugins()).toEqual([])
  })
})

describe('event forwarding without duplicates', () => {
  test('API setActiveTool/selectLayer notify exactly once', () => {
    const r = recorder('dup', ['toolChanged', 'selectionChanged'])
    r.api().setActiveTool('pen')
    expect(r.log.filter(([e]) => e === 'toolChanged')).toEqual([['toolChanged', ['pen']]])

    store().addLayer(boardId(), vector('v1', 'Shape'))
    r.log.length = 0
    r.api().selectLayer('v1')
    expect(r.log).toEqual([['selectionChanged', [['v1']]]])
  })

  test('store-driven tool and selection changes notify once', () => {
    const r = recorder('dup2', ['toolChanged', 'selectionChanged'])
    store().setActiveTool('rectangle')
    store().setActiveTool('rectangle') // no-op
    store().deselectAll()
    expect(r.count('toolChanged')).toBe(1)
    expect(r.count('selectionChanged')).toBe(1)
  })

  test('ordinary store edits emit layerAdded/layerRemoved once', () => {
    const r = recorder('layers', ['layerAdded', 'layerRemoved'])
    const ab = boardId()
    store().addLayer(ab, vector('v1', 'Shape'))
    expect(r.log).toEqual([['layerAdded', [ab, 'v1']]])

    store().updateLayer(ab, 'v1', { opacity: 0.5 }) // non-structural edit
    expect(r.log.length).toBe(1)

    r.api().addLayer(ab, vector('v2', 'Shape 2'))
    r.api().removeLayer(ab, 'v2')
    store().deleteLayer(ab, 'v1')
    expect(r.log).toEqual([
      ['layerAdded', [ab, 'v1']],
      ['layerAdded', [ab, 'v2']],
      ['layerRemoved', [ab, 'v2']],
      ['layerRemoved', [ab, 'v1']],
    ])
  })
})

describe('bundled Auto-Name example', () => {
  test('renames ordinary adds; undo/redo keep the redo stack', () => {
    registerPlugin(manifest('auto-name'), autoNameInit)
    enablePlugin('auto-name')
    const ab = boardId()
    const base = store().historyIndex

    store().addLayer(ab, vector('v1', 'Layer 1'))
    expect(findLayer('v1')?.name).toBe('Blue Rectangle')
    expect(store().historyIndex).toBe(base + 2) // add + rename
    const historyLength = store().history.length

    store().undo() // rename
    expect(findLayer('v1')?.name).toBe('Layer 1')
    store().undo() // add
    expect(findLayer('v1')).toBeUndefined()

    store().redo() // re-add: plugin must not write history here
    expect(findLayer('v1')?.name).toBe('Layer 1')
    expect(store().history.length).toBe(historyLength)
    expect(store().canRedo()).toBe(true)
    store().redo()
    expect(findLayer('v1')?.name).toBe('Blue Rectangle')
  })

  test('stops renaming after disable, unregister and clearAllPlugins', () => {
    const ab = boardId()
    registerPlugin(manifest('auto-name'), autoNameInit)
    enablePlugin('auto-name')
    disablePlugin('auto-name')
    store().addLayer(ab, vector('v1', 'Layer 1'))
    expect(findLayer('v1')?.name).toBe('Layer 1')

    enablePlugin('auto-name') // renames existing default-named layers on activation
    expect(findLayer('v1')?.name).toBe('Blue Rectangle')
    unregisterPlugin('auto-name')
    store().addLayer(ab, vector('v2', 'Layer 2'))
    expect(findLayer('v2')?.name).toBe('Layer 2')

    registerPlugin(manifest('auto-name'), autoNameInit)
    enablePlugin('auto-name')
    clearAllPlugins()
    store().addLayer(ab, vector('v3', 'Layer 3'))
    expect(findLayer('v3')?.name).toBe('Layer 3')
  })
})

describe('stale callbacks', () => {
  test('subscriptions without cleanup are dropped on disable/clearAllPlugins', () => {
    const r = recorder('leaky', ['toolChanged'])
    store().setActiveTool('pen')
    expect(r.count('toolChanged')).toBe(1)

    disablePlugin('leaky')
    store().setActiveTool('rectangle')
    expect(r.count('toolChanged')).toBe(1)

    enablePlugin('leaky') // re-subscribes once, not twice
    store().setActiveTool('pen')
    expect(r.count('toolChanged')).toBe(2)

    clearAllPlugins()
    store().setActiveTool('rectangle')
    expect(r.count('toolChanged')).toBe(2)
    expect(getLoadedPlugins()).toEqual([])
  })

  test('failed init does not leave listeners behind', () => {
    let calls = 0
    registerPlugin(manifest('broken'), (api) => {
      api.on('toolChanged', () => calls++)
      throw new Error('boom')
    })
    expect(() => enablePlugin('broken')).toThrow('boom')
    store().setActiveTool('pen')
    expect(calls).toBe(0)
  })
})

test('a preview is only announced as a layer after the tool commits it', () => {
  const { log } = recorder('preview', ['layerAdded', 'layerRemoved'])
  const id = boardId()
  const line = vector('line', 'Ink')
  store().addLayerSilent(id, line)
  store().removeLayerSilent(id, line.id)
  expect(log).toEqual([])
  store().addLayer(id, line)
  expect(log).toEqual([['layerAdded', [id, line.id]]])
})

test('an incoming document update refreshes observers without running auto-name on remote layers', () => {
  const { log } = recorder('external', ['documentChanged', 'layerAdded'])
  const doc = structuredClone(store().document)
  doc.artboards[0]!.layers.push(vector('received', 'Layer 1'))
  useEditorStore.setState({ document: doc })
  expect(log).toEqual([['documentChanged', []]])
  expect(findLayer('received')?.name).toBe('Layer 1')
})
