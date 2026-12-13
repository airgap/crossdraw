import { v4 as uuid } from 'uuid'
import { encodeDocument, parseDocument } from '@/io/file-format'
import { checksum } from '@/io/checksum'
import { getRasterData, rasterReferences } from '@/store/raster-data'
import type { DesignDocument, Artboard, Layer, GroupLayer } from '@/types'

// ── Interfaces ──

export interface VersionSnapshot {
  id: string
  name: string
  description: string
  timestamp: string // ISO 8601
  documentData: string // layer metadata for diffing
  artworkChecksum?: number
  pixelChecksums?: Record<string, number>
  parentId?: string
  branchName: string
}

export interface VersionBranch {
  name: string
  headSnapshotId: string
  createdAt: string
}

export interface LayerDiff {
  layerId: string
  layerName: string
  artboardId: string
  before: Layer
  after: Layer
}

export interface VersionDiff {
  addedLayers: { layer: Layer; artboardId: string }[]
  removedLayers: { layer: Layer; artboardId: string }[]
  modifiedLayers: LayerDiff[]
  pixelsChanged?: boolean
  addedArtboards: Artboard[]
  removedArtboards: Artboard[]
}

export interface MergeConflict {
  layerId: string
  layerName: string
  artboardId: string
  oursValue: Layer
  theirsValue: Layer
  resolution?: 'ours' | 'theirs'
}

// ── IndexedDB wrapper ──

const DB_NAME = 'crossdraw-versions'
const DB_VERSION = 2
const ARTWORK_STORE = 'artwork'
const SNAPSHOTS_STORE = 'snapshots'
const BRANCHES_STORE = 'branches'

function openDB(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DB_NAME, DB_VERSION)
    request.onerror = () => reject(request.error)
    request.onsuccess = () => resolve(request.result)
    request.onblocked = () => {
      request.onsuccess = () => request.result.close()
      reject(new Error('Close other Crossdraw tabs to update version storage.'))
    }
    request.onupgradeneeded = () => {
      const db = request.result
      // Keep binary art separate so listing version names never reads all pixel buffers.
      if (!db.objectStoreNames.contains(ARTWORK_STORE)) db.createObjectStore(ARTWORK_STORE, { keyPath: 'key' })
      if (!db.objectStoreNames.contains(SNAPSHOTS_STORE)) {
        const store = db.createObjectStore(SNAPSHOTS_STORE, { keyPath: 'id' })
        store.createIndex('docId', 'docId', { unique: false })
        store.createIndex('branchName', 'branchName', { unique: false })
      }
      if (!db.objectStoreNames.contains(BRANCHES_STORE)) {
        const store = db.createObjectStore(BRANCHES_STORE, { keyPath: 'key' })
        store.createIndex('docId', 'docId', { unique: false })
      }
    }
  })
}

interface StoredSnapshot extends VersionSnapshot {
  docId: string
}

interface StoredBranch extends VersionBranch {
  key: string // `${docId}:${name}`
  docId: string
}

// ── Snapshot CRUD ──

export async function createSnapshot(
  doc: DesignDocument,
  name: string,
  branchName: string,
  description = '',
  parentId?: string,
  mergeFrom?: VersionBranch,
): Promise<VersionSnapshot> {
  const bytes = encodeDocument(doc)
  parseDocument(bytes)
  const snapshot: VersionSnapshot = {
    id: uuid(),
    name,
    description,
    timestamp: new Date().toISOString(),
    documentData: JSON.stringify(doc),
    artworkChecksum: checksum(new Uint8Array(bytes)),
    pixelChecksums: versionPixels(doc),
    parentId,
    branchName,
  }

  const db = await openDB()
  try {
    const tx = db.transaction([SNAPSHOTS_STORE, ARTWORK_STORE, BRANCHES_STORE], 'readwrite', { durability: 'strict' })
    tx.objectStore(ARTWORK_STORE).put({ key: snapshot.id, bytes })
    const key = `${doc.id}:${branchName}`
    const branches = tx.objectStore(BRANCHES_STORE)
    // Check both heads in the write transaction so a second tab cannot lose a newer version.
    const source = mergeFrom && branches.get(`${doc.id}:${mergeFrom.name}`)
    const existing = branches.get(key)
    let failure: Error | undefined
    existing.onsuccess = () => {
      if (
        mergeFrom &&
        (source!.result?.headSnapshotId !== mergeFrom.headSnapshotId || existing.result?.headSnapshotId !== parentId)
      ) {
        failure = new Error('A branch changed. Review the latest versions before merging.')
        tx.abort()
        return
      }
      // A branch's first save must retain its fork point, even before it has named versions.
      snapshot.parentId ??= existing.result?.headSnapshotId
      const stored: StoredSnapshot = { ...snapshot, docId: doc.id }
      tx.objectStore(SNAPSHOTS_STORE).put(stored)
      const branch: StoredBranch = {
        key,
        docId: doc.id,
        name: branchName,
        headSnapshotId: snapshot.id,
        createdAt: existing.result?.createdAt ?? snapshot.timestamp,
      }
      branches.put(branch)
    }
    await new Promise<void>((resolve, reject) => {
      tx.oncomplete = () => resolve()
      tx.onabort = () => reject(failure ?? tx.error)
    })
  } finally {
    db.close()
  }
  return snapshot
}

export async function listSnapshots(docId: string): Promise<VersionSnapshot[]> {
  const db = await openDB()
  const tx = db.transaction(SNAPSHOTS_STORE, 'readonly')
  const index = tx.objectStore(SNAPSHOTS_STORE).index('docId')
  const request = index.getAll(docId)

  const results = await new Promise<StoredSnapshot[]>((resolve, reject) => {
    request.onsuccess = () => resolve(request.result as StoredSnapshot[])
    request.onerror = () => reject(request.error)
  })

  db.close()
  return results.sort((a, b) => new Date(a.timestamp).getTime() - new Date(b.timestamp).getTime())
}

export async function getSnapshot(id: string): Promise<VersionSnapshot | undefined> {
  const db = await openDB()
  const tx = db.transaction(SNAPSHOTS_STORE, 'readonly')
  const request = tx.objectStore(SNAPSHOTS_STORE).get(id)

  const result = await new Promise<StoredSnapshot | undefined>((resolve, reject) => {
    request.onsuccess = () => resolve(request.result as StoredSnapshot | undefined)
    request.onerror = () => reject(request.error)
  })

  db.close()
  return result
}

export function versionPixels(doc: DesignDocument) {
  const hashes: Record<string, number> = Object.create(null)
  for (const id of rasterReferences(doc)) {
    const pixels = getRasterData(id)
    if (!pixels) throw new Error(`Missing pixels in “${id}”`)
    hashes[id] = checksum(pixels.data)
  }
  return hashes
}

export async function readVersionArtwork(snapshot: VersionSnapshot, documentId: string) {
  let bytes: ArrayBuffer
  if (snapshot.artworkChecksum === undefined) {
    const doc = JSON.parse(snapshot.documentData) as DesignDocument
    // Legacy snapshots never captured pixels. Reusing today's chunks would misrepresent the saved version.
    if (rasterReferences(doc).size)
      throw new Error('This older version did not save raster pixels. The drawing is unchanged.')
    bytes = encodeDocument(doc)
  } else {
    const db = await openDB()
    try {
      const request = db.transaction(ARTWORK_STORE).objectStore(ARTWORK_STORE).get(snapshot.id)
      bytes = await new Promise<ArrayBuffer>((resolve, reject) => {
        request.onsuccess = () => resolve(request.result?.bytes)
        request.onerror = () => reject(request.error)
      })
    } finally {
      db.close()
    }
    if (!(bytes instanceof ArrayBuffer) || checksum(new Uint8Array(bytes)) !== snapshot.artworkChecksum)
      throw new Error('The saved artwork is missing or damaged. The drawing is unchanged.')
  }
  if (parseDocument(bytes).document.id !== documentId) throw new Error('This version belongs to another drawing.')
  return bytes
}

export async function deleteSnapshot(id: string): Promise<void> {
  const db = await openDB()
  try {
    const tx = db.transaction([SNAPSHOTS_STORE, ARTWORK_STORE], 'readwrite')
    tx.objectStore(SNAPSHOTS_STORE).delete(id)
    tx.objectStore(ARTWORK_STORE).delete(id)
    await new Promise<void>((resolve, reject) => {
      tx.oncomplete = () => resolve()
      tx.onabort = () => reject(tx.error)
    })
  } finally {
    db.close()
  }
}

// ── Branch CRUD ──

export async function createBranch(docId: string, name: string, fromSnapshotId: string): Promise<VersionBranch> {
  const branch: VersionBranch = {
    name,
    headSnapshotId: fromSnapshotId,
    createdAt: new Date().toISOString(),
  }

  const db = await openDB()
  const tx = db.transaction(BRANCHES_STORE, 'readwrite')
  const stored: StoredBranch = {
    key: `${docId}:${name}`,
    docId,
    ...branch,
  }
  tx.objectStore(BRANCHES_STORE).put(stored)

  await new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve()
    tx.onerror = () => reject(tx.error)
  })

  db.close()
  return branch
}

export async function listBranches(docId: string): Promise<VersionBranch[]> {
  const db = await openDB()
  const tx = db.transaction(BRANCHES_STORE, 'readonly')
  const index = tx.objectStore(BRANCHES_STORE).index('docId')
  const request = index.getAll(docId)

  const results = await new Promise<StoredBranch[]>((resolve, reject) => {
    request.onsuccess = () => resolve(request.result as StoredBranch[])
    request.onerror = () => reject(request.error)
  })

  db.close()
  return results
}

export async function deleteBranch(docId: string, name: string): Promise<void> {
  const db = await openDB()
  const tx = db.transaction(BRANCHES_STORE, 'readwrite')
  tx.objectStore(BRANCHES_STORE).delete(`${docId}:${name}`)

  await new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve()
    tx.onerror = () => reject(tx.error)
  })

  db.close()
}

// ── Diff ──

/** Collect all layers from a document's artboards, mapped by layer ID to { layer, artboardId }. */
function collectAllLayers(doc: DesignDocument): Map<string, { layer: Layer; artboardId: string }> {
  const map = new Map<string, { layer: Layer; artboardId: string }>()

  function walkLayers(layers: Layer[], artboardId: string) {
    for (const layer of layers) {
      map.set(layer.id, { layer, artboardId })
      if (layer.type === 'group') {
        walkLayers((layer as GroupLayer).children, artboardId)
      }
    }
  }

  for (const artboard of doc.artboards) {
    walkLayers(artboard.layers, artboard.id)
  }

  return map
}

/** Deep equality check for layers (serialized comparison). */
function layersEqual(a: Layer, b: Layer): boolean {
  return JSON.stringify(a) === JSON.stringify(b)
}

export function diffSnapshots(snapshotA: VersionSnapshot, snapshotB: VersionSnapshot): VersionDiff {
  const docA = JSON.parse(snapshotA.documentData) as DesignDocument
  const docB = JSON.parse(snapshotB.documentData) as DesignDocument

  const diff = diffDocuments(docA, docB)
  if (snapshotA.pixelChecksums && snapshotB.pixelChecksums) {
    const before = snapshotA.pixelChecksums,
      after = snapshotB.pixelChecksums
    diff.pixelsChanged =
      Object.keys(before).length !== Object.keys(after).length ||
      Object.entries(before).some(([id, sum]) => after[id] !== sum)
  }
  return diff
}

export function diffDocuments(docA: DesignDocument, docB: DesignDocument): VersionDiff {
  const layersA = collectAllLayers(docA)
  const layersB = collectAllLayers(docB)

  const artboardsA = new Map(docA.artboards.map((a) => [a.id, a]))
  const artboardsB = new Map(docB.artboards.map((a) => [a.id, a]))

  // Added/removed artboards
  const addedArtboards: Artboard[] = []
  const removedArtboards: Artboard[] = []

  for (const [id, artboard] of artboardsB) {
    if (!artboardsA.has(id)) {
      addedArtboards.push(artboard)
    }
  }
  for (const [id, artboard] of artboardsA) {
    if (!artboardsB.has(id)) {
      removedArtboards.push(artboard)
    }
  }

  // Added/removed/modified layers
  const addedLayers: { layer: Layer; artboardId: string }[] = []
  const removedLayers: { layer: Layer; artboardId: string }[] = []
  const modifiedLayers: LayerDiff[] = []

  for (const [id, entryB] of layersB) {
    const entryA = layersA.get(id)
    if (!entryA) {
      addedLayers.push({ layer: entryB.layer, artboardId: entryB.artboardId })
    } else if (!layersEqual(entryA.layer, entryB.layer)) {
      modifiedLayers.push({
        layerId: id,
        layerName: entryB.layer.name,
        artboardId: entryB.artboardId,
        before: entryA.layer,
        after: entryB.layer,
      })
    }
  }

  for (const [id, entryA] of layersA) {
    if (!layersB.has(id)) {
      removedLayers.push({ layer: entryA.layer, artboardId: entryA.artboardId })
    }
  }

  return { addedLayers, removedLayers, modifiedLayers, addedArtboards, removedArtboards }
}

// ── Three-way merge ──

export function mergeSnapshots(
  base: VersionSnapshot,
  theirs: VersionSnapshot,
  ours: VersionSnapshot,
  resolutions?: MergeConflict[],
): { merged: DesignDocument; conflicts: MergeConflict[] } {
  const baseDoc = JSON.parse(base.documentData) as DesignDocument
  const theirsDoc = JSON.parse(theirs.documentData) as DesignDocument
  const oursDoc = JSON.parse(ours.documentData) as DesignDocument

  if (baseDoc.id !== oursDoc.id || theirsDoc.id !== oursDoc.id)
    throw new Error('Cannot merge versions from different drawings.')

  // The structural merger cannot resolve edits to shared pixel buffers.
  for (const [snapshot, doc] of [
    [base, baseDoc],
    [theirs, theirsDoc],
    [ours, oursDoc],
  ] as const) {
    for (const [id, hash] of Object.entries(versionPixels(doc))) {
      if (hash !== snapshot.pixelChecksums?.[id])
        throw new Error('Raster versions differ. Restore each version separately before combining artwork.')
    }
  }
  const result = mergeDocuments(baseDoc, theirsDoc, oursDoc)
  if (!resolutions) return result
  if (resolutions.length !== result.conflicts.length)
    throw new Error('Merge conflicts changed. Review the merge again.')
  for (const [index, conflict] of result.conflicts.entries()) {
    const { resolution, ...reviewed } = resolutions[index]!
    if (!resolution || JSON.stringify(reviewed) !== JSON.stringify(conflict))
      throw new Error('Merge conflicts changed. Review the merge again.')
    if (resolution === 'theirs')
      applyLayerToMerged(result.merged, conflict.layerId, conflict.theirsValue, conflict.artboardId)
  }
  return { merged: result.merged, conflicts: [] }
}

export function mergeDocuments(
  baseDoc: DesignDocument,
  theirsDoc: DesignDocument,
  oursDoc: DesignDocument,
): { merged: DesignDocument; conflicts: MergeConflict[] } {
  const baseLayers = collectAllLayers(baseDoc)
  const theirsLayers = collectAllLayers(theirsDoc)
  const oursLayers = collectAllLayers(oursDoc)

  const conflicts: MergeConflict[] = []

  // Start from our document as the base for the merge result
  const merged = JSON.parse(JSON.stringify(oursDoc)) as DesignDocument

  // Identify layers that changed in theirs relative to base
  for (const [id, theirsEntry] of theirsLayers) {
    const baseEntry = baseLayers.get(id)
    const oursEntry = oursLayers.get(id)

    if (!baseEntry) {
      // Added in theirs — add to merged if not already present in ours
      if (!oursEntry) {
        // Find the target artboard in merged
        const targetArtboard = merged.artboards.find((a) => a.id === theirsEntry.artboardId)
        if (targetArtboard) {
          targetArtboard.layers.push(JSON.parse(JSON.stringify(theirsEntry.layer)) as Layer)
        }
      }
      continue
    }

    if (!oursEntry) {
      // Layer was deleted in ours but modified in theirs — conflict
      if (!layersEqual(baseEntry.layer, theirsEntry.layer)) {
        conflicts.push({
          layerId: id,
          layerName: theirsEntry.layer.name,
          artboardId: theirsEntry.artboardId,
          oursValue: baseEntry.layer, // was deleted in ours
          theirsValue: theirsEntry.layer,
        })
      }
      continue
    }

    const theirsChanged = !layersEqual(baseEntry.layer, theirsEntry.layer)
    const oursChanged = !layersEqual(baseEntry.layer, oursEntry.layer)

    if (theirsChanged && oursChanged) {
      // Both modified — check if they're the same modification
      if (!layersEqual(theirsEntry.layer, oursEntry.layer)) {
        conflicts.push({
          layerId: id,
          layerName: oursEntry.layer.name,
          artboardId: oursEntry.artboardId,
          oursValue: oursEntry.layer,
          theirsValue: theirsEntry.layer,
        })
      }
      // If both made same change, no conflict, ours already has it
    } else if (theirsChanged && !oursChanged) {
      // Only theirs changed — apply their change to merged
      applyLayerToMerged(merged, id, theirsEntry.layer, theirsEntry.artboardId)
    }
    // If only ours changed, merged already has our version
  }

  // Handle artboards added in theirs
  const baseArtboardIds = new Set(baseDoc.artboards.map((a) => a.id))
  const oursArtboardIds = new Set(oursDoc.artboards.map((a) => a.id))

  for (const artboard of theirsDoc.artboards) {
    if (!baseArtboardIds.has(artboard.id) && !oursArtboardIds.has(artboard.id)) {
      merged.artboards.push(JSON.parse(JSON.stringify(artboard)) as Artboard)
    }
  }

  // Handle layers deleted in theirs but not in ours
  for (const [id, baseEntry] of baseLayers) {
    const theirsEntry = theirsLayers.get(id)
    const oursEntry = oursLayers.get(id)

    if (!theirsEntry && oursEntry) {
      // Deleted in theirs — if ours didn't modify, delete from merged
      if (layersEqual(baseEntry.layer, oursEntry.layer)) {
        removeLayerFromMerged(merged, id)
      }
      // If ours modified, keep ours (no conflict — they deleted, we modified)
    }
  }

  return { merged, conflicts }
}

/** Replace a specific layer in the merged document. */
function applyLayerToMerged(doc: DesignDocument, layerId: string, newLayer: Layer, artboardId: string): void {
  for (const artboard of doc.artboards) {
    if (replaceLayerInList(artboard.layers, layerId, newLayer)) {
      return
    }
  }
  // If layer not found in current artboards, try adding to the specified artboard
  const targetArtboard = doc.artboards.find((a) => a.id === artboardId)
  if (targetArtboard) {
    targetArtboard.layers.push(JSON.parse(JSON.stringify(newLayer)) as Layer)
  }
}

function replaceLayerInList(layers: Layer[], layerId: string, newLayer: Layer): boolean {
  for (let i = 0; i < layers.length; i++) {
    if (layers[i]!.id === layerId) {
      layers[i] = JSON.parse(JSON.stringify(newLayer)) as Layer
      return true
    }
    const layer = layers[i]!
    if (layer.type === 'group') {
      if (replaceLayerInList((layer as GroupLayer).children, layerId, newLayer)) {
        return true
      }
    }
  }
  return false
}

/** Remove a layer from the merged document. */
function removeLayerFromMerged(doc: DesignDocument, layerId: string): void {
  for (const artboard of doc.artboards) {
    if (removeLayerFromList(artboard.layers, layerId)) {
      return
    }
  }
}

function removeLayerFromList(layers: Layer[], layerId: string): boolean {
  const idx = layers.findIndex((l) => l.id === layerId)
  if (idx >= 0) {
    layers.splice(idx, 1)
    return true
  }
  for (const layer of layers) {
    if (layer.type === 'group') {
      if (removeLayerFromList((layer as GroupLayer).children, layerId)) {
        return true
      }
    }
  }
  return false
}
