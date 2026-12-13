import { useEditorStore } from '@/store/editor.store'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { loadDocumentFonts } from '@/fonts/loader'
import { isBrushDrawing } from '@/tools/brush'
import { isPencilDrawing } from '@/tools/pencil'
import { addToast } from '@/ui/toast'
import type { DesignDocument } from '@/types'

const STORE = 'session'
const LAST = 'last-document'
const CHECKPOINT_MS = 2000

export type DraftInfo = { id: string; title: string; time: number }
export type RecoveryStatus = 'Pending' | 'Saving draft' | 'Draft saved' | 'Draft failed' | ''

function openDB(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open('crossdraw', 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE)
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error)
  })
}

async function read<T>(request: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await openDB()
  try {
    return await new Promise<T>((resolve, reject) => {
      const req = request(db.transaction(STORE).objectStore(STORE))
      req.onsuccess = () => resolve(req.result)
      req.onerror = () => reject(req.error)
    })
  } finally {
    db.close()
  }
}

export async function listDrafts(): Promise<DraftInfo[]> {
  const range = IDBKeyRange.bound(['info'], ['info', []])
  const drafts = await read<DraftInfo[]>((store) => store.getAll(range))
  return drafts.sort((a, b) => b.time - a.time)
}

async function checkpoint(info: DraftInfo, bytes: ArrayBuffer) {
  const db = await openDB()
  try {
    await new Promise<void>((resolve, reject) => {
      // An interrupted write must leave the previous draft and its index together.
      const tx = db.transaction(STORE, 'readwrite', { durability: 'strict' })
      const store = tx.objectStore(STORE)
      store.put(bytes, ['draft', info.id])
      store.put(info, ['info', info.id])
      store.put(info.id, LAST)
      tx.oncomplete = () => resolve()
      tx.onabort = () => reject(tx.error)
    })
  } finally {
    db.close()
  }
}

export async function restoreLastDocument(id?: string): Promise<boolean> {
  // Older installations keep the .crow bytes directly under LAST.
  const last = id ?? (await read<string | ArrayBuffer | undefined>((store) => store.get(LAST)))
  if (last === undefined) return false
  const bytes = typeof last === 'string' ? await read<ArrayBuffer>((store) => store.get(['draft', last])) : last
  if (!(bytes instanceof ArrayBuffer)) throw new Error('Missing recovery data')
  const doc = decodeDocument(bytes)
  useEditorStore.setState({
    document: doc,
    history: [],
    historyIndex: -1,
    selection: { layerIds: [] },
    isDirty: true,
    filePath: null,
    cloudFileId: null,
    activeTabId: 'overview',
    tabViewports: {},
  })
  loadDocumentFonts(doc)
  return true
}

export function setupSessionPersist(report: (status: RecoveryStatus) => void) {
  let timer: ReturnType<typeof setTimeout> | undefined
  let pending: DesignDocument | undefined
  let writes = Promise.resolve()
  let revision = 0

  function flush() {
    clearTimeout(timer)
    timer = undefined
    if (!pending) return writes
    const doc = pending
    pending = undefined
    const version = revision
    report('Saving draft')
    const info = { id: doc.id, title: doc.metadata.title, time: Date.now() }
    function failed(error: unknown) {
      if (version === revision) {
        pending = doc
        report('Draft failed')
      }
      addToast(`Could not save draft "${info.title}". ${String(error)}`, 'error')
    }
    // Pixel buffers live outside the immutable document and can change before an await.
    try {
      const bytes = encodeDocument(doc)
      writes = writes
        .then(() => checkpoint(info, bytes))
        .then(() => {
          if (version === revision) report('Draft saved')
        }, failed)
    } catch (error) {
      failed(error)
    }
    return writes
  }

  const unsubscribe = useEditorStore.subscribe((state, prev) => {
    if (state.document.id !== prev.document.id) {
      flush()
      revision++
      pending = undefined
      report('')
    }
    if (state.document === prev.document && state.history === prev.history && state.historyIndex === prev.historyIndex)
      return
    if (isPencilDrawing() || isBrushDrawing()) return
    pending = state.document
    revision++
    report('Pending')
    // Continuous painting must not postpone the next checkpoint indefinitely.
    if (!timer) timer = setTimeout(flush, CHECKPOINT_MS)
  })

  function onVisibility() {
    if (document.hidden) flush()
  }
  document.addEventListener('visibilitychange', onVisibility)
  window.addEventListener('pagehide', flush)
  return () => {
    unsubscribe()
    document.removeEventListener('visibilitychange', onVisibility)
    window.removeEventListener('pagehide', flush)
    flush()
  }
}
