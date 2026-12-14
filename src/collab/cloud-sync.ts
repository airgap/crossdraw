/**
 * Cloud storage sync for collaborative documents.
 *
 * Features:
 * - Upload/download documents to cloud storage
 * - Track sync status (synced/syncing/conflict/offline)
 * - Conflict resolution strategies (local/remote/merge)
 *
 * @module collab/cloud-sync
 */

// ── Types ──

export type CloudSyncStatus = 'synced' | 'syncing' | 'conflict' | 'offline'

export interface CloudSyncState {
  status: CloudSyncStatus
  lastSync: number
  /** Remote document version hash, for conflict detection */
  remoteHash: string
  /** Local document version hash */
  localHash: string
  /** Document ID in cloud storage */
  cloudDocId: string | null
}

export type ConflictStrategy = 'local' | 'remote' | 'merge'

export interface CloudSyncAdapter {
  upload(docId: string, data: Uint8Array): Promise<{ hash: string }>
  download(docId: string): Promise<{ data: Uint8Array; hash: string }>
  getRemoteHash(docId: string): Promise<string>
}

export interface SyncOptions {
  /**
   * Opt-in receiver for remote bytes when only the remote changed. Awaited before the
   * baseline advances. Without it, a remote-only change is reported as 'conflict'.
   */
  onRemoteData?: (data: Uint8Array, hash: string) => void | Promise<void>
}

// ── State ──

let syncState: CloudSyncState = {
  status: 'offline',
  lastSync: 0,
  remoteHash: '',
  localHash: '',
  cloudDocId: null,
}

let adapter: CloudSyncAdapter | null = null
let stateChangeCallbacks: Array<(state: CloudSyncState) => void> = []

// A conflict's two hashes describe divergent snapshots. Neither can authorize an upload.
const agreed = new Map<string, { hash: string; bytes: Uint8Array }>()
let generation = 0
let writing = new Set<string>()

/** Get the current sync state. */
export function getSyncState(): CloudSyncState {
  return { ...syncState }
}

/** Set the cloud sync adapter (the transport layer). Changing it starts a fresh session. */
export function setCloudSyncAdapter(a: CloudSyncAdapter | null): void {
  if (a === adapter) return
  adapter = a
  generation++
  agreed.clear()
  writing = new Set()
  updateState({ status: 'offline', lastSync: 0, remoteHash: '', localHash: '', cloudDocId: null })
}

/** Register a callback for sync state changes. Returns an unsubscribe function. */
export function onSyncStateChange(callback: (state: CloudSyncState) => void): () => void {
  stateChangeCallbacks.push(callback)
  return () => {
    const idx = stateChangeCallbacks.indexOf(callback)
    if (idx !== -1) stateChangeCallbacks.splice(idx, 1)
  }
}

// ── Hash utility ──

/**
 * Simple hash function for Uint8Array data.
 * Uses DJB2 algorithm — fast, deterministic, good enough for change detection.
 */
export function computeHash(data: Uint8Array): string {
  let hash = 5381
  for (let i = 0; i < data.length; i++) {
    hash = ((hash << 5) + hash + data[i]!) | 0
  }
  return (hash >>> 0).toString(16).padStart(8, '0')
}

// ── Internals ──

function updateState(partial: Partial<CloudSyncState>): void {
  syncState = { ...syncState, ...partial }
  for (const cb of stateChangeCallbacks) {
    cb({ ...syncState })
  }
}

// Only the newest request may advance the visible state or start another transfer.
async function transfer<T>(
  cloudDocId: string,
  run: (client: CloudSyncAdapter, check: () => void) => Promise<T>,
): Promise<T> {
  const client = adapter
  if (!client) throw new Error('No cloud sync adapter configured')
  // An upload already handed to the transport cannot be recalled or allowed to land out of order.
  if (writing.has(cloudDocId)) throw new Error('An upload is still in progress. Retry when it finishes.')
  const id = ++generation
  function check() {
    if (id !== generation) throw new Error('Cloud sync session changed or a newer request superseded this operation')
  }
  updateState({
    status: 'syncing',
    cloudDocId,
    ...(cloudDocId !== syncState.cloudDocId ? { lastSync: 0, remoteHash: '', localHash: '' } : {}),
  })
  try {
    check()
    return await run(client, check)
  } catch (error) {
    if (id === generation) updateState({ status: 'offline' })
    throw error
  }
}

function commit(docId: string, hash: string, bytes: Uint8Array) {
  // Keep comparisons exact without retaining every drawing opened in a session.
  agreed.delete(docId)
  if (agreed.size === 4) agreed.delete(agreed.keys().next().value!)
  agreed.set(docId, { hash, bytes: new Uint8Array(bytes) })
  updateState({
    status: 'synced',
    lastSync: Date.now(),
    remoteHash: hash,
    localHash: computeHash(bytes),
    cloudDocId: docId,
  })
}

function equal(a: Uint8Array, b: Uint8Array) {
  return a.length === b.length && a.every((v, i) => v === b[i])
}

async function send(client: CloudSyncAdapter, check: () => void, id: string, bytes: Uint8Array) {
  const pending = writing
  pending.add(id)
  try {
    const result = await client.upload(id, bytes)
    check()
    commit(id, result.hash, bytes)
    return result.hash
  } finally {
    pending.delete(id)
  }
}

export async function uploadDocument(cloudDocId: string, data: Uint8Array): Promise<string> {
  const bytes = new Uint8Array(data)
  return transfer(cloudDocId, (client, check) => send(client, check, cloudDocId, bytes))
}

export async function downloadDocument(cloudDocId: string): Promise<Uint8Array> {
  return transfer(cloudDocId, async (client, check) => {
    const { data, hash } = await client.download(cloudDocId)
    check()
    commit(cloudDocId, hash, data)
    return data
  })
}

/** A remote-only edit needs an explicit receiver before it can be recorded as applied. */
export async function syncDocument(
  cloudDocId: string,
  localData: Uint8Array,
  options: SyncOptions = {},
): Promise<'synced' | 'uploaded' | 'conflict'> {
  const bytes = new Uint8Array(localData)
  return transfer(cloudDocId, async (client, check) => {
    const remoteHash = await client.getRemoteHash(cloudDocId)
    check()
    const localHash = computeHash(bytes)
    const base = agreed.get(cloudDocId)
    // An absent remote can also mean someone deleted it. Creation requires explicit upload.
    if (remoteHash !== '') {
      // A 32-bit document hash can collide. Check the bytes before declaring equality
      // or deciding that the remote copy is safe to replace.
      const remote = await client.download(cloudDocId)
      check()
      if (remote.hash !== remoteHash) throw new Error('Remote drawing changed during comparison')
      if (equal(remote.data, bytes)) {
        commit(cloudDocId, remote.hash, bytes)
        return 'synced'
      }
      if (base && remoteHash === base.hash && equal(remote.data, base.bytes)) {
        await send(client, check, cloudDocId, bytes)
        return 'uploaded'
      }
      if (base && equal(base.bytes, bytes) && options.onRemoteData) {
        if (!equal(localData, bytes)) throw new Error('Local drawing changed during comparison')
        await options.onRemoteData(new Uint8Array(remote.data), remote.hash)
        check()
        commit(cloudDocId, remote.hash, remote.data)
        return 'synced'
      }
    }
    agreed.delete(cloudDocId)
    updateState({ status: 'conflict', remoteHash, localHash })
    return 'conflict'
  })
}

export async function resolveConflict(
  cloudDocId: string,
  strategy: ConflictStrategy,
  localData: Uint8Array,
  mergedData?: Uint8Array,
): Promise<Uint8Array> {
  if (strategy === 'remote') return downloadDocument(cloudDocId)
  const data = strategy === 'local' ? localData : mergedData
  if (!data) throw new Error('mergedData is required for merge strategy')
  const bytes = new Uint8Array(data)
  await uploadDocument(cloudDocId, bytes)
  return bytes
}

/** Reset sync state (for testing). */
export function resetSyncState(): void {
  syncState = {
    status: 'offline',
    lastSync: 0,
    remoteHash: '',
    localHash: '',
    cloudDocId: null,
  }
  adapter = null
  generation++
  agreed.clear()
  writing = new Set()
  stateChangeCallbacks = []
}
