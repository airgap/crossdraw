import { JSDOM } from 'jsdom'
import { describe, it, expect, afterAll, afterEach, beforeAll, beforeEach } from 'bun:test'
import { IDBDatabase as FakeDatabase, IDBFactory, IDBKeyRange } from 'fake-indexeddb'
import {
  exportDraft,
  listDrafts,
  persistDesktopRecovery,
  restoreLastDocument,
  setupSessionPersist,
  type RecoveryStatus,
} from '@/io/session-persist'
import { encodeDocument, parseDocument } from '@/io/file-format'
import { isElectron, electronOpen, electronSaveAs, setupElectronBridge } from '@/io/electron-bridge'
import { useEditorStore } from '@/store/editor.store'

// Save originals
const origWindow = globalThis.window
const origAlert = (globalThis as any).alert
const origConfirm = (globalThis as any).confirm

afterAll(() => {
  globalThis.window = origWindow
  if (origAlert !== undefined) {
    ;(globalThis as any).alert = origAlert
  } else {
    delete (globalThis as any).alert
  }
  if (origConfirm !== undefined) {
    ;(globalThis as any).confirm = origConfirm
  } else {
    delete (globalThis as any).confirm
  }
})

// Suppress alert/confirm in tests
;(globalThis as any).alert = () => {}
;(globalThis as any).confirm = () => false

// NOTE: We intentionally do NOT use mock.module('@/store/editor.store') because
// bun's mock.module is process-global and permanently replaces the module for
// all test files, which breaks any test that uses the real store.

describe('isElectron', () => {
  it('should return false when window.electronAPI is not set', () => {
    const saved = globalThis.window
    globalThis.window = {} as any
    expect(isElectron()).toBe(false)
    globalThis.window = saved
  })

  it('should return true when window.electronAPI is set', () => {
    const saved = globalThis.window
    globalThis.window = { electronAPI: {} } as any
    expect(isElectron()).toBe(true)
    globalThis.window = saved
  })
})

describe('electronOpen', () => {
  it('should do nothing when electronAPI is not available', async () => {
    const saved = globalThis.window
    globalThis.window = {} as any
    // Should not throw
    await expect(electronOpen()).resolves.toBeUndefined()
    globalThis.window = saved
  })

  it('should do nothing when fileOpenDialog returns null', async () => {
    const saved = globalThis.window
    ;(globalThis as any).window = {
      electronAPI: {
        fileOpenDialog: async () => null,
      },
    }
    await expect(electronOpen()).resolves.toBeUndefined()
    globalThis.window = saved
  })

  it('should open .crow file and set document', async () => {
    const saved = globalThis.window

    // Create a minimal valid .crow file data using the encode function
    const { encodeDocument } = require('@/io/file-format')
    const testDoc = {
      id: 'open-test-doc',
      metadata: {
        title: 'Opened',
        author: '',
        created: '2026-01-01T00:00:00.000Z',
        modified: '2026-01-01T00:00:00.000Z',
        colorspace: 'srgb',
        width: 100,
        height: 100,
      },
      artboards: [
        {
          id: 'ab1',
          name: 'Main',
          x: 0,
          y: 0,
          width: 100,
          height: 100,
          backgroundColor: '#ffffff',
          layers: [],
        },
      ],
      assets: { gradients: [], patterns: [], colors: [] },
    }
    const encoded = encodeDocument(testDoc)

    ;(globalThis as any).window = {
      electronAPI: {
        fileOpenDialog: async () => ({
          filePath: '/test/file.crow',
          data: encoded,
        }),
      },
    }

    await electronOpen()
    const state = useEditorStore.getState()
    expect(state.document.id).toBe('open-test-doc')
    expect(state.isDirty).toBe(false)

    globalThis.window = saved
  })

  it('should handle non-xd file via openFileAsDocument', async () => {
    const saved = globalThis.window

    // PNG file (minimal valid PNG is complex, but openFileAsDocument will try to process it)
    ;(globalThis as any).window = {
      electronAPI: {
        fileOpenDialog: async () => ({
          filePath: '/test/image.png',
          data: new ArrayBuffer(8),
        }),
      },
    }

    // This may throw due to invalid PNG data, but it should be caught internally
    try {
      await electronOpen()
    } catch {
      // Expected for invalid file data
    }

    globalThis.window = saved
  })

  it('should alert on open failure', async () => {
    const saved = globalThis.window
    let alertMessage = ''
    ;(globalThis as any).alert = (msg: string) => {
      alertMessage = msg
    }
    ;(globalThis as any).window = {
      electronAPI: {
        fileOpenDialog: async () => ({
          filePath: '/test/file.crow',
          data: new ArrayBuffer(4), // Invalid data
        }),
      },
    }

    await electronOpen()
    expect(alertMessage).toContain('Failed to open file')
    ;(globalThis as any).alert = () => {}
    globalThis.window = saved
  })
})

describe('electronSaveAs', () => {
  it('should do nothing when electronAPI is not available', async () => {
    const saved = globalThis.window
    globalThis.window = {} as any
    await expect(electronSaveAs()).resolves.toBeUndefined()
    globalThis.window = saved
  })

  it('should do nothing when fileSaveDialog returns null', async () => {
    const saved = globalThis.window
    ;(globalThis as any).window = {
      electronAPI: {
        fileSaveDialog: async () => null,
      },
    }
    await expect(electronSaveAs()).resolves.toBeUndefined()
    globalThis.window = saved
  })

  it('should save document and update state', async () => {
    const saved = globalThis.window
    let savedPath = ''
    let savedBuffer: ArrayBuffer | null = null

    ;(globalThis as any).window = {
      electronAPI: {
        fileSaveDialog: async () => '/test/saved.crow',
        fileSave: async (path: string, buffer: ArrayBuffer) => {
          savedPath = path
          savedBuffer = buffer
        },
      },
    }

    // Ensure we have a document to save
    useEditorStore.getState().newDocument({ title: 'SaveTest', width: 100, height: 100 })
    useEditorStore.setState({ isDirty: true })

    await electronSaveAs()
    expect(savedPath).toBe('/test/saved.crow')
    expect(savedBuffer).not.toBeNull()

    const state = useEditorStore.getState()
    expect(state.isDirty).toBe(false)
    expect(state.filePath).toBe('/test/saved.crow')

    globalThis.window = saved
  })
})

describe('setupElectronBridge', () => {
  const originalDocument = globalThis.document
  beforeAll(() => {
    globalThis.document = new JSDOM().window.document
  })
  afterAll(() => {
    globalThis.document = originalDocument
  })

  it('should do nothing when electronAPI is not available', () => {
    const saved = globalThis.window
    globalThis.window = {} as any
    // Should not throw
    setupElectronBridge()
    globalThis.window = saved
  })

  it('registers menu handlers and confines native commands to the innermost source editor', async () => {
    const saved = globalThis.window
    const handlers: Record<string, Function> = {}

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: (fn: Function) => {
          handlers['new'] = fn
        },
        onMenuUndo: (fn: Function) => {
          handlers['undo'] = fn
        },
        onMenuRedo: (fn: Function) => {
          handlers['redo'] = fn
        },
        onMenuZoomIn: (fn: Function) => {
          handlers['zoomIn'] = fn
        },
        onMenuZoomOut: (fn: Function) => {
          handlers['zoomOut'] = fn
        },
        onMenuZoomFit: (fn: Function) => {
          handlers['zoomFit'] = fn
        },
        onMenuExportSVG: (fn: Function) => {
          handlers['exportSVG'] = fn
        },
        onMenuExportPNG: (fn: Function) => {
          handlers['exportPNG'] = fn
        },
        onFileOpened: (fn: Function) => {
          handlers['fileOpened'] = fn
        },
        onRequestSave: (fn: Function) => {
          handlers['requestSave'] = fn
        },
        onAutosaveTick: (fn: Function) => {
          handlers['autosaveTick'] = fn
        },
        autosaveCheck: async () => ({ exists: false }),
      },
    }

    setupElectronBridge()

    // Verify all handlers were registered
    expect(handlers['new']).toBeDefined()
    expect(handlers['undo']).toBeDefined()
    expect(handlers['redo']).toBeDefined()
    expect(handlers['zoomIn']).toBeDefined()
    expect(handlers['zoomOut']).toBeDefined()
    expect(handlers['zoomFit']).toBeDefined()
    expect(handlers['exportSVG']).toBeDefined()
    expect(handlers['exportPNG']).toBeDefined()
    expect(handlers['fileOpened']).toBeDefined()
    expect(handlers['requestSave']).toBeDefined()
    expect(handlers['autosaveTick']).toBeDefined()

    const dialog = document.createElement('dialog')
    dialog.open = true
    document.body.append(dialog)
    const parent = useEditorStore.getState()
    const commands: string[] = []
    const outer = document.createElement('iframe')
    Object.assign(outer, {
      sourceProject: 'outer',
      sourceCommand: (action: string) => commands.push('outer:' + action),
    })
    dialog.append(outer)
    const nested = outer.contentDocument!.createElement('dialog')
    nested.open = true
    outer.contentDocument!.body.append(nested)
    try {
      handlers.undo!()
      expect(commands).toEqual([])
      const inner = outer.contentDocument!.createElement('iframe')
      Object.assign(inner, {
        sourceProject: 'inner',
        sourceCommand: (action: string) => commands.push('inner:' + action),
      })
      nested.append(inner)
      handlers.undo!()
      handlers.redo!()
      await handlers.requestSave!()
      handlers.zoomIn!()
      handlers.zoomOut!()
      handlers.zoomFit!()
      handlers.new!()
      await handlers.requestSave!('/other.crow')
      const { encodeDocument } = await import('@/io/file-format')
      await handlers.fileOpened!(encodeDocument(parent.document), '/other.crow')
      nested.remove()
      handlers.undo!()
      expect(commands).toEqual([
        'inner:undo',
        'inner:redo',
        'inner:save',
        'inner:zoom-in',
        'inner:zoom-out',
        'inner:zoom-fit',
        'outer:undo',
      ])
      expect(useEditorStore.getState()).toBe(parent)
    } finally {
      dialog.remove()
      globalThis.window = saved
    }
  })

  it('should handle onMenuNew by creating new document', () => {
    const saved = globalThis.window
    let newHandler: Function | null = null

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: (fn: Function) => {
          newHandler = fn
        },
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: () => {},
        onAutosaveTick: () => {},
        autosaveCheck: async () => ({ exists: false }),
      },
    }

    setupElectronBridge()
    expect(newHandler).not.toBeNull()

    const docIdBefore = useEditorStore.getState().document.id
    newHandler!()
    const docIdAfter = useEditorStore.getState().document.id
    // New document should have a different id
    expect(docIdAfter).not.toBe(docIdBefore)

    globalThis.window = saved
  })

  it('should handle zoom in/out/fit', () => {
    const saved = globalThis.window
    const handlers: Record<string, Function> = {}

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: (fn: Function) => {
          handlers['zoomIn'] = fn
        },
        onMenuZoomOut: (fn: Function) => {
          handlers['zoomOut'] = fn
        },
        onMenuZoomFit: (fn: Function) => {
          handlers['zoomFit'] = fn
        },
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: () => {},
        onAutosaveTick: () => {},
        autosaveCheck: async () => ({ exists: false }),
      },
    }

    useEditorStore.getState().setZoom(1)
    setupElectronBridge()

    handlers['zoomIn']!()
    expect(useEditorStore.getState().viewport.zoom).toBeCloseTo(1.25, 2)

    handlers['zoomOut']!()
    expect(useEditorStore.getState().viewport.zoom).toBeCloseTo(1, 2)

    handlers['zoomFit']!()
    expect(useEditorStore.getState().viewport.zoom).toBe(1)

    globalThis.window = saved
  })

  it('should handle onRequestSave', async () => {
    const saved = globalThis.window
    let saveHandler: Function | null = null
    let savedPath = ''
    let savedData: ArrayBuffer | null = null

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: (fn: Function) => {
          saveHandler = fn
        },
        onAutosaveTick: () => {},
        autosaveCheck: async () => ({ exists: false }),
        fileSave: async (path: string, data: ArrayBuffer) => {
          savedPath = path
          savedData = data
        },
      },
    }

    useEditorStore.getState().newDocument({ title: 'SaveTest', width: 100, height: 100 })
    useEditorStore.setState({ isDirty: true })

    setupElectronBridge()
    expect(saveHandler).not.toBeNull()

    await saveHandler!('/test/saved.crow')
    expect(savedPath).toBe('/test/saved.crow')
    expect(savedData).not.toBeNull()
    expect(useEditorStore.getState().isDirty).toBe(false)

    globalThis.window = saved
  })

  it('should handle autosaveTick when dirty', async () => {
    const saved = globalThis.window
    let autosaveHandler: Function | null = null
    let autosaveData: ArrayBuffer | null = null

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: () => {},
        onAutosaveTick: (fn: Function) => {
          autosaveHandler = fn
        },
        autosaveCheck: async () => ({ exists: false }),
        autosaveWrite: async (data: ArrayBuffer) => {
          autosaveData = data
        },
      },
    }

    useEditorStore.getState().newDocument({ title: 'AutoSave', width: 100, height: 100 })
    useEditorStore.setState({ isDirty: true })

    setupElectronBridge()
    expect(autosaveHandler).not.toBeNull()

    await autosaveHandler!()
    expect(autosaveData).not.toBeNull()

    globalThis.window = saved
  })

  it('should skip autosaveTick when not dirty', async () => {
    const saved = globalThis.window
    let autosaveHandler: Function | null = null
    let autosaveWriteCalled = false

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: () => {},
        onAutosaveTick: (fn: Function) => {
          autosaveHandler = fn
        },
        autosaveCheck: async () => ({ exists: false }),
        autosaveWrite: async () => {
          autosaveWriteCalled = true
        },
      },
    }

    useEditorStore.setState({ isDirty: false })

    setupElectronBridge()
    await autosaveHandler!()
    expect(autosaveWriteCalled).toBe(false)

    globalThis.window = saved
  })

  it('should handle onFileOpened with .crow file', async () => {
    const saved = globalThis.window
    let fileOpenedHandler: Function | null = null

    const { encodeDocument } = require('@/io/file-format')
    const testDoc = {
      id: 'opened-doc',
      metadata: {
        title: 'Opened',
        author: '',
        created: '2026-01-01T00:00:00.000Z',
        modified: '2026-01-01T00:00:00.000Z',
        colorspace: 'srgb',
        width: 100,
        height: 100,
      },
      artboards: [
        {
          id: 'ab1',
          name: 'Main',
          x: 0,
          y: 0,
          width: 100,
          height: 100,
          backgroundColor: '#ffffff',
          layers: [],
        },
      ],
      assets: { gradients: [], patterns: [], colors: [] },
    }
    const encoded = encodeDocument(testDoc)

    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: (fn: Function) => {
          fileOpenedHandler = fn
        },
        onRequestSave: () => {},
        onAutosaveTick: () => {},
        autosaveCheck: async () => ({ exists: false }),
      },
    }

    setupElectronBridge()
    expect(fileOpenedHandler).not.toBeNull()

    await fileOpenedHandler!(encoded, '/path/to/file.crow')
    expect(useEditorStore.getState().document.id).toBe('opened-doc')
    expect(useEditorStore.getState().isDirty).toBe(false)

    globalThis.window = saved
  })

  it('should handle recovery check with existing recovery file', async () => {
    const saved = globalThis.window
    let autosaveClearCalled = false

    const { encodeDocument } = require('@/io/file-format')
    const recoveryDoc = {
      id: 'recovery-doc',
      metadata: {
        title: 'Recovered',
        author: '',
        created: '2026-01-01T00:00:00.000Z',
        modified: '2026-01-01T00:00:00.000Z',
        colorspace: 'srgb',
        width: 100,
        height: 100,
      },
      artboards: [
        {
          id: 'ab1',
          name: 'Main',
          x: 0,
          y: 0,
          width: 100,
          height: 100,
          backgroundColor: '#ffffff',
          layers: [],
        },
      ],
      assets: { gradients: [], patterns: [], colors: [] },
    }
    const encoded = encodeDocument(recoveryDoc)

    // Set confirm to return true to accept recovery
    ;(globalThis as any).confirm = () => true
    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: () => {},
        onAutosaveTick: () => {},
        autosaveCheck: async () => ({ exists: true, data: encoded }),
        autosaveClear: async () => {
          autosaveClearCalled = true
        },
      },
    }

    const { indexedDB, IDBKeyRange: savedKeyRange } = globalThis
    Object.assign(globalThis, { indexedDB: new IDBFactory(), IDBKeyRange })
    try {
      expect(await setupElectronBridge()).toBe(true)
      expect(useEditorStore.getState().document.id).toBe('recovery-doc')
      expect(autosaveClearCalled).toBe(true)
      const drafts = await listDrafts()
      expect(drafts).toHaveLength(1)
      expect(drafts[0]!.id).not.toBe('recovery-doc')
      useEditorStore.getState().newDocument()
      expect(await restoreLastDocument()).toBe(true)
      expect(useEditorStore.getState().document.id).toBe('recovery-doc')
    } finally {
      if (indexedDB === undefined) Reflect.deleteProperty(globalThis, 'indexedDB')
      else Object.assign(globalThis, { indexedDB })
      if (savedKeyRange === undefined) Reflect.deleteProperty(globalThis, 'IDBKeyRange')
      else Object.assign(globalThis, { IDBKeyRange: savedKeyRange })
    }
    ;(globalThis as any).confirm = () => false
    globalThis.window = saved
  })

  it('should handle recovery check declined', async () => {
    const saved = globalThis.window
    let autosaveClearCalled = false

    ;(globalThis as any).confirm = () => false
    ;(globalThis as any).window = {
      electronAPI: {
        onMenuNew: () => {},
        onMenuUndo: () => {},
        onMenuRedo: () => {},
        onMenuZoomIn: () => {},
        onMenuZoomOut: () => {},
        onMenuZoomFit: () => {},
        onMenuExportSVG: () => {},
        onMenuExportPNG: () => {},
        onFileOpened: () => {},
        onRequestSave: () => {},
        onAutosaveTick: () => {},
        autosaveCheck: async () => ({ exists: true, data: new ArrayBuffer(100) }),
        autosaveClear: async () => {
          autosaveClearCalled = true
        },
      },
    }

    setupElectronBridge()

    await new Promise((resolve) => setTimeout(resolve, 50))

    // Document should not have changed (declined recovery)
    expect(autosaveClearCalled).toBe(true)

    globalThis.window = saved
  })
})

describe('exportDraft', () => {
  const originalDocument = globalThis.document
  const { indexedDB: originalIndexedDB, IDBKeyRange: originalKeyRange } = globalThis
  beforeAll(() => {
    globalThis.document = new JSDOM().window.document
  })
  afterAll(() => {
    globalThis.document = originalDocument
  })
  beforeEach(() => {
    Object.assign(globalThis, { indexedDB: new IDBFactory(), IDBKeyRange })
  })
  afterEach(() => {
    if (originalIndexedDB === undefined) Reflect.deleteProperty(globalThis, 'indexedDB')
    else Object.assign(globalThis, { indexedDB: originalIndexedDB })
    if (originalKeyRange === undefined) Reflect.deleteProperty(globalThis, 'IDBKeyRange')
    else Object.assign(globalThis, { IDBKeyRange: originalKeyRange })
  })

  function draftDocument(title: string): any {
    return {
      id: 'export-doc',
      metadata: {
        title,
        author: '',
        created: '2026-01-01T00:00:00.000Z',
        modified: '2026-01-01T00:00:00.000Z',
        colorspace: 'srgb',
        width: 100,
        height: 100,
      },
      artboards: [
        { id: 'ab1', name: 'Main', x: 0, y: 0, width: 100, height: 100, backgroundColor: '#ffffff', layers: [] },
      ],
      assets: { gradients: [], patterns: [], colors: [] },
    }
  }

  async function persist(title: string) {
    await new Promise((resolve) => setTimeout(resolve, 2))
    const doc = draftDocument(title)
    const bytes = encodeDocument(doc)
    await persistDesktopRecovery(doc, bytes)
    return bytes
  }

  async function session<T>(mode: IDBTransactionMode, run: (store: IDBObjectStore) => IDBRequest<T>) {
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const req = indexedDB.open('crossdraw', 1)
      req.onsuccess = () => resolve(req.result)
      req.onerror = () => reject(req.error)
    })
    try {
      return await new Promise<T>((resolve, reject) => {
        const tx = db.transaction('session', mode)
        const req = run(tx.objectStore('session'))
        tx.oncomplete = () => resolve(req.result)
        tx.onabort = () => reject(tx.error)
      })
    } finally {
      db.close()
    }
  }

  it('exports the listed latest and previous revisions without touching the editor or recovery store', async () => {
    const first = await persist('First')
    const second = await persist('Second')
    const [draft] = await listDrafts()
    const state = useEditorStore.getState()
    const keys = await session('readonly', (store) => store.getAllKeys())
    const values = await session('readonly', (store) => store.getAll())

    const latest = await exportDraft(draft!)
    expect(latest!.name).toBe('Second.crow')
    expect(latest!.type).toBe('application/x-crossdraw')
    expect(new Uint8Array(await latest!.arrayBuffer())).toEqual(new Uint8Array(second))
    const prior = await exportDraft(draft!, true)
    expect(prior!.name).toBe('First.crow')
    expect(new Uint8Array(await prior!.arrayBuffer())).toEqual(new Uint8Array(first))

    expect(useEditorStore.getState()).toBe(state)
    expect(await session('readonly', (store) => store.getAllKeys())).toEqual(keys)
    expect(await session('readonly', (store) => store.getAll())).toEqual(values)
  })

  it('refuses a selection that is no longer the listed revision', async () => {
    await persist('First')
    await persist('Second')
    const [stale] = await listDrafts()
    const third = await persist('Third')

    expect(await exportDraft(stale!)).toBeUndefined()
    expect(await exportDraft(stale!, true)).toBeUndefined()
    const [fresh] = await listDrafts()
    expect(new Uint8Array(await (await exportDraft(fresh!))!.arrayBuffer())).toEqual(new Uint8Array(third))
  })

  it('rejects a swapped backup with the same timestamp and keeps older unchecksummed projects exportable', async () => {
    await persist('First')
    await persist('Second')
    const [stale] = await listDrafts()
    const backup = await session('readonly', (store) => store.get(['previous', 'export-doc']))
    await persist('Third')
    const replacement = await session('readonly', (store) => store.get(['previous', 'export-doc']))
    replacement.info.time = backup.info.time
    await session('readwrite', (store) => store.put(replacement, ['previous', 'export-doc']))
    expect(await exportDraft(stale!, true)).toBeUndefined()
    const current = await session('readonly', (store) => store.get(['info', 'export-doc']))
    delete current.checksum
    await session('readwrite', (store) => store.put(current, ['info', 'export-doc']))
    const [legacy] = await listDrafts()
    expect((await exportDraft(legacy!))!.name).toBe('Third.crow')
  })

  it('rejects a damaged latest revision instead of exporting the previous one', async () => {
    await persist('First')
    const second = await persist('Second')
    const damaged = second.slice(0)
    const view = new Uint8Array(damaged)
    view[20] = view[20]! ^ 1
    await session('readwrite', (store) => store.put(damaged, ['draft', 'export-doc']))
    const [draft] = await listDrafts()

    await expect(exportDraft(draft!)).rejects.toThrow('Draft checksum mismatch')
    expect((await exportDraft(draft!, true))!.name).toBe('First.crow')
  })

  it('exports a memory-only revision that could not be checkpointed', async () => {
    const savedWindow = globalThis.window
    const dom = new JSDOM().window
    ;(globalThis as any).window = dom
    let settle = (_status: RecoveryStatus) => {}
    const reported = (wanted: RecoveryStatus) =>
      new Promise<void>((resolve) => {
        settle = (status) => status === wanted && resolve()
      })
    const transaction = FakeDatabase.prototype.transaction
    let saved: Promise<void> | undefined
    try {
      const stop = setupSessionPersist((status) => settle(status))
      try {
        useEditorStore.getState().newDocument({ title: 'Unsaved', width: 100, height: 100 })
        const current = useEditorStore.getState().document
        const prior = { ...current, metadata: { ...current.metadata, title: 'Durable' } }
        const bytes = encodeDocument(prior)
        await persistDesktopRecovery(prior, bytes)
        FakeDatabase.prototype.transaction = function (this: IDBDatabase, ...args: Parameters<typeof transaction>) {
          if (args[1] === 'readwrite') throw new DOMException('Quota exceeded', 'QuotaExceededError')
          return transaction.apply(this, args)
        }
        const failed = reported('Draft failed')
        dom.dispatchEvent(new dom.Event('pagehide'))
        await failed

        const draft = (await listDrafts()).find((info) => info.memoryOnly)
        expect(draft!.title).toBe('Unsaved')
        const state = useEditorStore.getState()
        const file = await exportDraft(draft!)
        expect(file!.name).toBe('Unsaved.crow')
        const previous = await exportDraft(draft!, true)
        expect(previous!.name).toBe('Durable.crow')
        expect(new Uint8Array(await previous!.arrayBuffer())).toEqual(new Uint8Array(bytes))
        expect(parseDocument(await file!.arrayBuffer()).document.id).toBe(state.document.id)
        expect(useEditorStore.getState()).toBe(state)
        saved = reported('Draft saved')
      } finally {
        FakeDatabase.prototype.transaction = transaction
        stop()
      }
      await saved
      expect((await listDrafts()).some((info) => info.memoryOnly)).toBe(false)
    } finally {
      globalThis.window = savedWindow
    }
  })
})
