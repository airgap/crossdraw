import { MIN_ZOOM, MAX_ZOOM } from '@/math/viewport-constants'
import { linkedSources, restoreLinkedSources } from '@/layers/linked-sources'
import { v4 as uuid } from 'uuid'
import { translateLabel } from '@/i18n'
import { getRasterData } from '@/store/raster-data'
import { beforeSmudgeStroke, isSmudgeDrawing } from '@/tools/smudge'
import { beforeMixerStroke, isMixerDrawing } from '@/tools/mixer-brush'
import { checksum } from '@/io/checksum'
import { beforeEraserStroke, isEraserDrawing } from '@/tools/eraser'
import { useEditorStore } from '@/store/editor.store'
import { encodeDocument, decodeDocument, parseDocument, beforeDocumentReplacement } from '@/io/file-format'
import { loadDocumentFonts } from '@/fonts/loader'
import { beforeBrushStroke, isBrushDrawing } from '@/tools/brush'
import { isPencilDrawing } from '@/tools/pencil'
import { addToast } from '@/ui/toast'
import type { DesignDocument } from '@/types'

const STORE = 'session'
const LAST = 'last-document'
const CHECKPOINT_MS = 2000
const LAST_VIEW = 'crossdraw:last-draft-view'
export const restoredViews = new WeakSet<DesignDocument>()

export type DraftInfo = {
  id: string
  title: string
  time: number
  thumbnail?: string
  journal?: string[]
  checksum?: number
  previousTime?: number
  previousChecksum?: number
  documentId?: string
  memoryOnly?: boolean
}
type Revision = { bytes: ArrayBuffer; info: DraftInfo; sources?: ReturnType<typeof linkedSources> }

// Save Copy retains the document ID for versions, but each open needs its own recovery history.
const draftKeys = new WeakMap<DesignDocument, string>()
const unsaved = new Map<string, Revision>()

export function startFileDraft(doc: DesignDocument) {
  draftKeys.set(doc, uuid())
}

export function draftKey(doc: DesignDocument) {
  return draftKeys.get(doc) ?? doc.id
}

export function hasUnsavedDrafts() {
  return unsaved.size > 0
}

export async function persistDesktopRecovery(doc: DesignDocument, bytes: ArrayBuffer) {
  const info: DraftInfo = {
    id: draftKey(doc),
    documentId: doc.id,
    title: doc.metadata.title,
    time: Date.now(),
    checksum: checksum(new Uint8Array(bytes)),
  }
  await checkpoint(info, bytes)
}

function checkRevision({ bytes, info }: Revision) {
  if (!(bytes instanceof ArrayBuffer)) throw new Error('Missing recovery data')
  if (info.checksum !== undefined && info.checksum !== checksum(new Uint8Array(bytes)))
    throw new Error('Draft checksum mismatch')
  if (parseDocument(bytes).document.id !== (info.documentId ?? info.id)) throw new Error('Draft identity mismatch')
}

export function viewportThumbnail() {
  const source = document.querySelector<HTMLCanvasElement>('canvas#canvas')
  if (!source?.width || !source.height) return
  const preview = document.createElement('canvas')
  preview.width = 96
  preview.height = Math.max(1, Math.min(128, Math.round((source.height * 96) / source.width)))
  preview.getContext('2d')!.drawImage(source, 0, 0, preview.width, preview.height)
  return preview.toDataURL('image/webp', 0.64)
}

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
  const available = drafts.filter(({ id }) => !unsaved.has(id))
  for (const { info } of unsaved.values()) {
    const stored = drafts.find((d) => d.id === info.id)
    available.push({ ...info, memoryOnly: true, previousTime: stored?.time, previousChecksum: stored?.checksum })
  }
  return available.sort((a, b) => b.time - a.time)
}

async function checkpoint(next: DraftInfo, bytes: ArrayBuffer, sources?: ReturnType<typeof linkedSources>) {
  // Commit can fail after the old revision has been staged for rotation.
  const info = { ...next }
  const db = await openDB()
  try {
    await new Promise<void>((resolve, reject) => {
      // An interrupted write must leave the previous draft and its index together.
      const tx = db.transaction(STORE, 'readwrite', { durability: 'strict' })
      const store = tx.objectStore(STORE)
      // A browser may support opening a file but decline to persist its handle.
      const key = ['sources', info.id]
      const priorSources = store.get(key)
      if (sources?.size) {
        try {
          store.put(sources, key)
        } catch (error) {
          if (!(error instanceof DOMException && error.name === 'DataCloneError')) throw error
          store.delete(key)
          addToast(translateLabel('Relink the source after reopening this draft.'), 'warning')
        }
      } else store.delete(key)
      const prior = store.get(['draft', info.id])
      const metadata = store.get(['info', info.id])
      let failure: unknown
      metadata.onsuccess = () => {
        const old = metadata.result as DraftInfo | undefined
        if (old) {
          info.previousTime = old.previousTime
          info.previousChecksum = old.previousChecksum
          const previous: Revision = { bytes: prior.result, info: old, sources: priorSources.result }
          try {
            checkRevision(previous)
            const existing = new Uint8Array(previous.bytes)
            // Opening a draft must not displace its previous revision or journal.
            if (
              existing.length === bytes.byteLength &&
              (old.checksum === undefined || old.checksum === info.checksum) &&
              new Uint8Array(bytes).every((v, i) => existing[i] === v)
            ) {
              store.put(info.id, LAST)
              return
            }
            store.put(previous, ['previous', info.id])
            info.previousTime = old.time
            info.previousChecksum = old.checksum
          } catch (error) {
            // Never rotate a damaged revision over the last readable backup.
            addToast(`${translateLabel('Skipped damaged recovery revision.')} ${String(error)}`, 'warning')
          }
        }
        store.put(bytes, ['draft', info.id])
        store.put(info, ['info', info.id])
        store.put(info.id, LAST)
        const written = store.get(['draft', info.id])
        written.onsuccess = () => {
          try {
            checkRevision({ bytes: written.result, info })
          } catch (error) {
            failure = error
            tx.abort()
          }
        }
      }
      tx.oncomplete = () => resolve()
      tx.onabort = () => reject(failure ?? tx.error)
    })
  } finally {
    db.close()
  }
}

async function previousRevision(id: string) {
  const previous = await read<Revision | undefined>((store) => store.get(['previous', id]))
  if (!previous || previous.info.id !== id) throw new Error('No earlier revision available')
  checkRevision(previous)
  return previous
}

/**
 * CROW-284: what one stored revision carries. Counts only, so a summary can never reveal
 * artwork, layer IDs, file names, hashes or file handles.
 */
export type DraftAssets = {
  /** Pixel buffers stored in the file (raster layers, warp sources, pattern images). */
  pixelImages: number
  /** Smart objects whose content lives entirely inside the file. */
  embeddedImages: number
  /** Smart objects linked to an outside file. The link itself never travels with a .crow. */
  linkedImages: number
  /** Linked smart objects with no stored copy: they look empty until relinked. */
  linkedWithoutCopy: number
  /** File access grants this device holds for exactly this revision. They stay on this device. */
  heldAccess: number
  colorProfile: boolean
}

export type DraftExport = Readonly<{ file: File; assets: Readonly<DraftAssets> }>

type Walkable = {
  type?: unknown
  id?: unknown
  sourceType?: unknown
  embeddedData?: { data?: unknown }
  linkedHash?: unknown
  linkedPath?: unknown
  mask?: unknown
  children?: unknown
  slotDefaultContent?: unknown
  slotContent?: unknown
}

/** Reads the inventory from stored bytes only; never opens a file, asks for permission or uses the network. */
export function inventoryDraft(bytes: ArrayBuffer, sources?: unknown): DraftAssets {
  // parseDocument validates and migrates older formats without touching the open drawing's pixels.
  const { document, chunks } = parseDocument(bytes)
  const doc = document as unknown as {
    artboards: { layers?: unknown; animation?: { cels?: unknown } }[]
    symbols?: unknown
    metadata: { iccProfile?: { data?: unknown } }
  }
  const embedded = new Set<string>()
  const linked = new Map<string, Walkable>()
  const visited = new Set<object>()
  function list(layers: unknown) {
    if (Array.isArray(layers)) for (const layer of layers) visit(layer)
  }
  function visit(value: unknown) {
    if (!value || typeof value !== 'object' || visited.has(value)) return
    visited.add(value)
    const layer = value as Walkable
    if (layer.type === 'smart-object' && typeof layer.id === 'string') {
      if (layer.sourceType === 'linked') linked.set(layer.id, layer)
      else embedded.add(layer.id)
    }
    visit(layer.mask)
    list(layer.children)
    list(layer.slotDefaultContent)
    if (layer.slotContent && typeof layer.slotContent === 'object')
      for (const content of Object.values(layer.slotContent)) list(content)
  }
  for (const board of doc.artboards) {
    list(board.layers)
    const cels = board.animation?.cels
    if (cels && typeof cels === 'object') for (const layers of Object.values(cels)) list(layers)
  }
  if (Array.isArray(doc.symbols))
    for (const symbol of doc.symbols) list((symbol as { layers?: unknown } | undefined)?.layers)

  let linkedWithoutCopy = 0
  let heldAccess = 0
  for (const [id, layer] of linked) {
    const data = layer.embeddedData?.data
    if (typeof data !== 'string' || !data.length) linkedWithoutCopy++
    // Older drafts have no source record; a damaged one must not count as access.
    const binding: { file?: { name?: unknown }; hash?: unknown } | undefined =
      sources instanceof Map ? sources.get(id) : undefined
    if (
      binding &&
      typeof binding.hash === 'string' &&
      binding.hash === layer.linkedHash &&
      binding.file?.name === layer.linkedPath
    )
      heldAccess++
  }
  const profile = doc.metadata.iccProfile?.data
  return {
    pixelImages: Object.keys(chunks).length,
    embeddedImages: embedded.size,
    linkedImages: linked.size,
    linkedWithoutCopy,
    heldAccess,
    colorProfile: profile instanceof Uint8Array && profile.byteLength > 0,
  }
}

/** A draft without links keeps the one-click export; anything linked must be reviewed first. */
export function linkWarningNeeded(assets: DraftAssets) {
  return assets.linkedImages > 0 || assets.heldAccess > 0
}

// Recovery may fall back to a backup, but an export must match the selected revision.
export async function prepareDraftExport(draft: DraftInfo, previous = false): Promise<DraftExport | undefined> {
  let revision: Revision | undefined
  if (previous && !draft.memoryOnly)
    revision = await read<Revision | undefined>((store) => store.get(['previous', draft.id]))
  else if (!previous && draft.memoryOnly) revision = unsaved.get(draft.id)
  else {
    const db = await openDB()
    try {
      const store = db.transaction(STORE).objectStore(STORE)
      const current = store.get(['draft', draft.id])
      const metadata = store.get(['info', draft.id])
      // Same transaction: the grants belong to these bytes, not to a later checkpoint.
      const links = store.get(['sources', draft.id])
      await new Promise<void>((resolve, reject) => {
        store.transaction.oncomplete = () => resolve()
        store.transaction.onabort = () => reject(store.transaction.error)
      })
      if (metadata.result) revision = { bytes: current.result, info: metadata.result, sources: links.result }
    } finally {
      db.close()
    }
  }
  const time = previous ? draft.previousTime : draft.time
  if (!revision || time === undefined || revision.info.id !== draft.id || revision.info.time !== time) return
  const expected = previous ? draft.previousChecksum : draft.checksum
  if (expected !== undefined && expected !== revision.info.checksum) return
  if ((revision.info.documentId ?? revision.info.id) !== (draft.documentId ?? draft.id)) return
  checkRevision(revision)
  const { bytes } = revision
  const title = revision.info.title.replace(/[\\/:*?"<>|\u202a-\u202e\u2066-\u2069]/gu, '_')
  // The summary and the file come from the same verified buffer, so a confirmation cannot apply to other bytes.
  const file = new File([bytes], `${title}.crow`, { type: 'application/x-crossdraw' })
  return Object.freeze({ file, assets: Object.freeze(inventoryDraft(bytes, revision.sources)) })
}

export async function exportDraft(draft: DraftInfo, previous = false): Promise<File | undefined> {
  return (await prepareDraftExport(draft, previous))?.file
}

export async function restoreLastDocument(id?: string, previous = false): Promise<boolean> {
  const last = id ?? (await read<string | ArrayBuffer | undefined>((store) => store.get(LAST)))
  if (last === undefined) return false
  let bytes: ArrayBuffer
  let sources: ReturnType<typeof linkedSources> | undefined
  const pending = typeof last === 'string' && !previous && unsaved.get(last)
  if (pending) {
    checkRevision(pending)
    sources = pending.sources
    bytes = pending.bytes
  } else if (typeof last !== 'string') {
    bytes = last
  } else if (previous) {
    ;({ bytes, sources } = await previousRevision(last))
  } else {
    const db = await openDB()
    try {
      const store = db.transaction(STORE).objectStore(STORE)
      const current = store.get(['draft', last])
      const metadata = store.get(['info', last])
      const links = store.get(['sources', last])
      await new Promise<void>((resolve, reject) => {
        store.transaction.oncomplete = () => resolve()
        store.transaction.onabort = () => reject(store.transaction.error)
      })
      bytes = current.result
      try {
        const info = metadata.result as DraftInfo | undefined
        if (!info || info.id !== last) throw new Error('Missing recovery metadata')
        checkRevision({ bytes, info })
        sources = links.result
      } catch (error) {
        addToast(
          `${translateLabel('Latest draft unavailable. Trying the previous revision.')} ${String(error)}`,
          'warning',
        )
        ;({ bytes, sources } = await previousRevision(last))
      }
    } finally {
      db.close()
    }
  }
  const doc = decodeDocument(bytes)
  if (typeof last === 'string') draftKeys.set(doc, last)
  if (sources) restoreLinkedSources(sources)
  let viewport = { ...useEditorStore.getState().viewport, artboardId: null as string | null }
  try {
    const raw = localStorage.getItem(LAST_VIEW)
    if (raw && !previous) {
      const { key, zoom, panX, panY, artboardId } = JSON.parse(raw)
      if (
        key === draftKey(doc) &&
        (artboardId === null || doc.artboards.some((b) => b.id === artboardId)) &&
        [zoom, panX, panY].every(Number.isFinite) &&
        zoom >= MIN_ZOOM &&
        zoom <= MAX_ZOOM
      ) {
        viewport = { ...viewport, zoom, panX, panY, artboardId }
        restoredViews.add(doc)
      }
    }
  } catch (error) {
    addToast(translateLabel('Could not restore canvas position.') + ' ' + String(error), 'warning')
  }
  useEditorStore.setState({
    document: doc,
    history: [],
    historyIndex: -1,
    selection: { layerIds: [] },
    isDirty: true,
    filePath: null,
    cloudFileId: null,
    viewport,
    activeTabId: viewport.artboardId ?? 'overview',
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
  let journal: string[] = []
  let viewTimer: ReturnType<typeof setTimeout> | undefined
  let viewFailed = false

  // Panning must not rewrite the artwork or rotate its recovery history.
  function saveView() {
    if (!viewTimer) return
    clearTimeout(viewTimer)
    viewTimer = undefined
    const {
      document,
      viewport: { zoom, panX, panY, artboardId },
    } = useEditorStore.getState()
    try {
      localStorage.setItem(LAST_VIEW, JSON.stringify({ key: draftKey(document), zoom, panX, panY, artboardId }))
      viewFailed = false
    } catch (error) {
      if (!viewFailed) addToast(translateLabel('Could not save canvas position.') + ' ' + String(error), 'warning')
      viewFailed = true
    }
  }

  function flush() {
    clearTimeout(timer)
    timer = undefined
    if (!pending) return writes
    const doc = pending
    pending = undefined
    const version = revision
    report('Saving draft')
    const info: DraftInfo = {
      id: draftKey(doc),
      documentId: doc.id,
      title: doc.metadata.title,
      time: Date.now(),
      journal: journal.slice(),
    }
    function failed(error: unknown) {
      if (version === revision) {
        pending = doc
        report('Draft failed')
      }
      addToast(
        `${translateLabel('Could not save draft "{title}".').replace('{title}', () => info.title)} ${String(error)}`,
        'error',
      )
    }
    // Pixel buffers live outside the immutable document and can change before an await.
    try {
      // CPU brush previews share the live pixel buffer until a gesture commits.
      const bytes = encodeDocument(
        doc,
        (id) =>
          beforeBrushStroke(id) ??
          beforeEraserStroke(id) ??
          beforeSmudgeStroke(id) ??
          beforeMixerStroke(id) ??
          getRasterData(id),
      )
      info.checksum = checksum(new Uint8Array(bytes))
      try {
        if (!(isPencilDrawing() || isSmudgeDrawing() || isMixerDrawing() || isBrushDrawing() || isEraserDrawing()))
          info.thumbnail = viewportThumbnail()
      } catch (error) {
        addToast(`${translateLabel('Draft preview unavailable.')} ${String(error)}`, 'warning')
      }
      const sources = linkedSources(doc)
      writes = writes
        .then(async () => {
          try {
            await checkpoint(info, bytes, sources)
            unsaved.delete(info.id)
          } catch (error) {
            // The live store may already own a different drawing when a quota error arrives.
            unsaved.set(info.id, { info, bytes, sources })
            throw error
          }
        })
        .then(() => {
          if (version === revision) report('Draft saved')
        }, failed)
    } catch (error) {
      failed(error)
    }
    return writes
  }

  function beforeSwitch() {
    saveView()
    flush()
    if (pending) throw new Error('Could not capture the outgoing drawing. Save a copy before switching.')
  }

  beforeDocumentReplacement.add(beforeSwitch)
  const unsubscribe = useEditorStore.subscribe((state, prev) => {
    if (state.document.id === prev.document.id && !draftKeys.has(state.document)) {
      const key = draftKeys.get(prev.document)
      if (key) draftKeys.set(state.document, key)
    }
    if (draftKey(state.document) !== draftKey(prev.document)) {
      flush()
      revision++
      pending = undefined
      journal = []
      report('')
    }
    if (state.viewport !== prev.viewport && !viewTimer) viewTimer = setTimeout(saveView, 300)
    if (state.document === prev.document && state.history === prev.history && state.historyIndex === prev.historyIndex)
      return
    if (isPencilDrawing() || isSmudgeDrawing() || isMixerDrawing() || isBrushDrawing() || isEraserDrawing()) return
    if (state.historyIndex !== prev.historyIndex || state.history !== prev.history) {
      const action =
        state.historyIndex < prev.historyIndex && state.history === prev.history
          ? 'Undo ' + prev.history[prev.historyIndex]!.description
          : state.history[state.historyIndex]?.description
      if (action) journal = [...journal.slice(-31), action]
    }
    pending = state.document
    revision++
    report('Pending')
    // Continuous painting must not postpone the next checkpoint indefinitely.
    if (!timer) timer = setTimeout(flush, CHECKPOINT_MS)
  })

  // Regranting the same image from a different file does not change document bytes or history.
  function onRelink() {
    pending = useEditorStore.getState().document
    revision++
    flush()
  }
  function onVisibility() {
    if (document.hidden) {
      saveView()
      flush()
    }
  }
  document.addEventListener('visibilitychange', onVisibility)
  window.addEventListener('crossdraw:source-relinked', onRelink)
  window.addEventListener('pagehide', saveView)
  window.addEventListener('pagehide', flush)
  return () => {
    beforeDocumentReplacement.delete(beforeSwitch)
    unsubscribe()
    document.removeEventListener('visibilitychange', onVisibility)
    window.removeEventListener('crossdraw:source-relinked', onRelink)
    window.removeEventListener('pagehide', saveView)
    saveView()
    window.removeEventListener('pagehide', flush)
    flush()
  }
}
