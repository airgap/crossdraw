import { describe, test, expect, beforeEach, afterEach } from 'bun:test'
import type { Layer, VectorLayer, GroupLayer } from '@/types'
import { useEditorStore, createDefaultVectorLayer, findLayerDeep } from '@/store/editor.store'
import {
  createCrossdrawPluginAPI,
  getPluginEventBus,
  startPluginEventForwarding,
  stopPluginEventForwarding,
  type PluginEvent,
} from '@/plugins/plugin-api'
import {
  registerPlugin,
  enablePlugin,
  disablePlugin,
  unregisterPlugin,
  isPluginEnabled,
  getPlugin,
  getLoadedPlugins,
  clearAllPlugins,
  type PluginManifest,
} from '@/plugins/plugin-manager'
import { init as autoNameLayersInit } from '@/plugins/examples/auto-name-layers'

const MANIFEST: PluginManifest = {
  id: 'crossdraw.examples.auto-name-layers',
  name: 'Auto-Name Layers',
  version: '1.0.0',
  description: 'Names layers from their type and fill',
  author: 'crossdraw',
  entryPoint: 'src/plugins/examples/auto-name-layers.ts',
}

function store() {
  return useEditorStore.getState()
}

function firstArtboardId(): string {
  return store().document.artboards[0]!.id
}

function vector(name: string, color: string, shape?: 'rectangle' | 'ellipse'): VectorLayer {
  return {
    ...createDefaultVectorLayer(name),
    fill: { type: 'solid', color, opacity: 1 },
    ...(shape ? { shapeParams: { shapeType: shape, width: 10, height: 10 } } : {}),
  }
}

function group(name: string, children: Layer[]): GroupLayer {
  const base = createDefaultVectorLayer(name)
  return {
    id: base.id,
    name,
    type: 'group',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: base.transform,
    effects: [],
    children,
  }
}

function nameOf(layerId: string): string | undefined {
  for (const ab of store().document.artboards) {
    const found = findLayerDeep(ab.layers, layerId)
    if (found) return found.name
  }
  return undefined
}

function installAutoName(): void {
  registerPlugin(MANIFEST, autoNameLayersInit)
  enablePlugin(MANIFEST.id)
}

const cleanups: Array<() => void> = []

function recordEvents(...events: PluginEvent[]): Array<{ event: PluginEvent; args: unknown[] }> {
  const log: Array<{ event: PluginEvent; args: unknown[] }> = []
  for (const event of events) {
    cleanups.push(getPluginEventBus().on(event, (...args) => log.push({ event, args })))
  }
  return log
}

beforeEach(() => {
  clearAllPlugins()
  store().newDocument()
  useEditorStore.setState({ readOnlyMode: false })
})

afterEach(() => {
  while (cleanups.length) cleanups.pop()!()
  clearAllPlugins()
})

describe('auto-name-layers: lifecycle in the real editor store', () => {
  test('enable renames default-named layers (including group children) and keeps custom names', () => {
    const ab = firstArtboardId()
    const plain = vector('Layer 1', '#000000')
    const rect = vector('Untitled', '#0000ff', 'rectangle')
    const logo = vector('Logo', '#ff0000', 'ellipse')
    const grp = group('Layer 2', [rect, logo])
    store().addLayer(ab, plain)
    store().addLayer(ab, grp)

    installAutoName()

    expect(isPluginEnabled(MANIFEST.id)).toBe(true)
    expect(nameOf(plain.id)).toBe('Black Empty Path')
    expect(nameOf(grp.id)).toBe('Group (2 layers)')
    expect(nameOf(rect.id)).toBe('Blue Rectangle')
    expect(nameOf(logo.id)).toBe('Logo')
  })

  test('layers added through the plugin API are named; custom names are left alone', () => {
    installAutoName()
    const api = createCrossdrawPluginAPI()
    const ab = firstArtboardId()
    const generic = vector('Layer 7', '#ff0000', 'ellipse')
    const custom = vector('Hero', '#ff0000', 'ellipse')

    api.addLayer(ab, generic)
    api.addLayer(ab, custom)

    expect(nameOf(generic.id)).toBe('Red Ellipse')
    expect(nameOf(custom.id)).toBe('Hero')
  })

  test('disable stops naming; re-enable names what was added meanwhile and resumes listening', () => {
    installAutoName()
    const api = createCrossdrawPluginAPI()
    const ab = firstArtboardId()

    disablePlugin(MANIFEST.id)
    expect(isPluginEnabled(MANIFEST.id)).toBe(false)
    expect(getPlugin(MANIFEST.id)?.enabled).toBe(false)

    const whileOff = vector('Layer 3', '#00ff00', 'rectangle')
    api.addLayer(ab, whileOff)
    expect(nameOf(whileOff.id)).toBe('Layer 3')

    enablePlugin(MANIFEST.id)
    expect(isPluginEnabled(MANIFEST.id)).toBe(true)
    expect(nameOf(whileOff.id)).toBe('Green Rectangle')

    const afterOn = vector('Untitled 2', '#0000ff', 'ellipse')
    api.addLayer(ab, afterOn)
    expect(nameOf(afterOn.id)).toBe('Blue Ellipse')
  })

  test('document switch: after newDocument the plugin names layers in the new document', () => {
    installAutoName()
    const oldArtboard = firstArtboardId()

    store().newDocument()
    const newArtboard = firstArtboardId()
    expect(newArtboard).not.toBe(oldArtboard)

    const layer = vector('Layer 1', '#ffff00', 'rectangle')
    createCrossdrawPluginAPI().addLayer(newArtboard, layer)
    expect(nameOf(layer.id)).toBe('Yellow Rectangle')
  })

  test('tab switch: the plugin follows the active infinite-canvas tab and back to overview', () => {
    installAutoName()
    const api = createCrossdrawPluginAPI()
    const bounded = firstArtboardId()

    store().addInfiniteArtboard('Canvas')
    const infinite = store().activeTabId
    expect(infinite).not.toBe('overview')

    const onInfinite = vector('Layer 1', '#ff00ff', 'ellipse')
    api.addLayer(infinite, onInfinite)
    expect(nameOf(onInfinite.id)).toBe('Magenta Ellipse')

    store().switchTab('overview')
    const onBounded = vector('Layer 2', '#00ffff', 'rectangle')
    api.addLayer(bounded, onBounded)
    expect(nameOf(onBounded.id)).toBe('Cyan Rectangle')
  })

  test('new editor API instance shares the event bus; unregister tears the listener down', () => {
    installAutoName()
    const otherEditor = createCrossdrawPluginAPI()
    const ab = firstArtboardId()

    const viaOther = vector('Layer 4', '#ff0000', 'rectangle')
    otherEditor.addLayer(ab, viaOther)
    expect(nameOf(viaOther.id)).toBe('Red Rectangle')

    unregisterPlugin(MANIFEST.id)
    expect(getPlugin(MANIFEST.id)).toBeUndefined()

    const afterUnregister = vector('Layer 5', '#ff0000', 'rectangle')
    otherEditor.addLayer(ab, afterUnregister)
    expect(nameOf(afterUnregister.id)).toBe('Layer 5')
  })

  test('manager snapshots are copies; mutating them does not change plugin state', () => {
    installAutoName()
    const [snapshot] = getLoadedPlugins()
    snapshot!.enabled = false
    snapshot!.manifest.name = 'Tampered'

    expect(isPluginEnabled(MANIFEST.id)).toBe(true)
    expect(getPlugin(MANIFEST.id)?.manifest.name).toBe('Auto-Name Layers')
    expect(() => registerPlugin(MANIFEST, autoNameLayersInit)).toThrow('already registered')
  })
})

describe('editor events and active artboard', () => {
  test('layers added through the editor store (tool path) are named', () => {
    installAutoName()
    const layer = vector('Layer 9', '#0000ff', 'rectangle')
    store().addLayer(firstArtboardId(), layer)
    expect(nameOf(layer.id)).toBe('Blue Rectangle')
  })

  test('newDocument from an infinite tab still leaves an active artboard for plugins', () => {
    installAutoName()
    store().addInfiniteArtboard('Canvas')
    store().newDocument()
    const ab = firstArtboardId()

    const api = createCrossdrawPluginAPI()
    expect(api.getActiveArtboard()?.id).toBe(ab)

    const layer = vector('Layer 1', '#ff0000', 'ellipse')
    api.addLayer(ab, layer)
    expect(nameOf(layer.id)).toBe('Red Ellipse')
  })

  test('layer edits emit documentChanged', () => {
    installAutoName()
    const log = recordEvents('documentChanged')
    const layer = vector('Hero', '#000000')
    store().addLayer(firstArtboardId(), layer)
    store().updateLayer(firstArtboardId(), layer.id, { name: 'Hero 2' })
    expect(log).toHaveLength(2)
  })

  test('api.selectLayer announces selectionChanged exactly once', () => {
    installAutoName()
    const layer = vector('Hero', '#000000')
    store().addLayer(firstArtboardId(), layer)
    const log = recordEvents('selectionChanged')

    createCrossdrawPluginAPI().selectLayer(layer.id)
    expect(log).toHaveLength(1)
  })

  test('api.setActiveTool announces toolChanged exactly once', () => {
    installAutoName()
    store().setActiveTool('select')
    const log = recordEvents('toolChanged')

    createCrossdrawPluginAPI().setActiveTool('pen')
    expect(log).toHaveLength(1)
  })

  test('re-enabling after forwarding was stopped restores state notifications', () => {
    installAutoName()
    stopPluginEventForwarding()
    try {
      unregisterPlugin(MANIFEST.id)
      installAutoName()
      const layer = vector('Hero', '#000000')
      store().addLayer(firstArtboardId(), layer)
      const log = recordEvents('selectionChanged')

      store().selectLayer(layer.id)
      expect(log).toHaveLength(1)
    } finally {
      startPluginEventForwarding()
    }
  })
})

test('direct API reports committed edits only and stays silent after forwarding stops', () => {
  const api = createCrossdrawPluginAPI()
  const layer = vector('Hero', '#000000')
  const id = firstArtboardId()
  const log = recordEvents('layerAdded', 'layerRemoved')
  store().setReadOnlyMode(true)
  try {
    api.addLayer(id, layer)
    expect(log).toEqual([])
  } finally {
    store().setReadOnlyMode(false)
  }
  api.addLayer(id, layer)
  expect(log).toEqual([{ event: 'layerAdded', args: [id, layer.id] }])
  stopPluginEventForwarding()
  api.removeLayer(id, layer.id)
  expect(nameOf(layer.id)).toBeUndefined()
  expect(log).toHaveLength(1)
})
