import { describe, test, expect, beforeEach, afterEach } from 'bun:test'
import {
  computeHash,
  getSyncState,
  onSyncStateChange,
  resetSyncState,
  resolveConflict,
  setCloudSyncAdapter,
  syncDocument,
  uploadDocument,
  type CloudSyncAdapter,
} from '../src/collab/cloud-sync'

type Store = Map<string, { data: Uint8Array; hash: string }>

const A = new Uint8Array([1, 2, 3])
const L = new Uint8Array([5, 5, 5])
const R = new Uint8Array([9, 9, 9])

function put(store: Store, id: string, data: Uint8Array) {
  store.set(id, { data: new Uint8Array(data), hash: computeHash(data) })
}

function deferred() {
  let resolve!: () => void
  const promise = new Promise<void>((r) => (resolve = r))
  return { promise, resolve }
}

/** Real in-memory adapter; `hold` pauses every call until the gate opens. */
function makeAdapter(store: Store = new Map()) {
  const uploads: Uint8Array[] = []
  let gate: Promise<void> | null = null
  const adapter: CloudSyncAdapter = {
    async upload(id, data) {
      if (gate) await gate
      uploads.push(new Uint8Array(data))
      put(store, id, data)
      return { hash: computeHash(data) }
    },
    async download(id) {
      if (gate) await gate
      const e = store.get(id)
      if (!e) throw new Error('Not found')
      return { data: new Uint8Array(e.data), hash: e.hash }
    },
    async getRemoteHash(id) {
      if (gate) await gate
      return store.get(id)?.hash ?? ''
    },
  }
  return { adapter, store, uploads, hold: (p: Promise<void>) => (gate = p) }
}

describe('cloud-sync boundaries (CROW-282)', () => {
  beforeEach(() => resetSyncState())
  afterEach(() => resetSyncState())

  test('repeated unresolved conflict never auto-uploads', async () => {
    const m = makeAdapter()
    setCloudSyncAdapter(m.adapter)
    await uploadDocument('doc', A)
    put(m.store, 'doc', R)

    expect(await syncDocument('doc', L)).toBe('conflict')
    expect(await syncDocument('doc', L)).toBe('conflict')
    expect(m.uploads).toHaveLength(1)
    expect(m.store.get('doc')!.data).toEqual(R)

    // Even if remote returns to the old baseline, the pending conflict still blocks upload.
    put(m.store, 'doc', A)
    expect(await syncDocument('doc', L)).toBe('conflict')
    expect(m.uploads).toHaveLength(1)
  })

  test('explicit resolution clears the pending conflict', async () => {
    const m = makeAdapter()
    setCloudSyncAdapter(m.adapter)
    await uploadDocument('doc', A)
    put(m.store, 'doc', R)
    expect(await syncDocument('doc', L)).toBe('conflict')

    await resolveConflict('doc', 'local', L)
    expect(await syncDocument('doc', A)).toBe('uploaded')
    expect(m.store.get('doc')!.data).toEqual(A)
  })

  test('doc change does not reuse previous baseline', async () => {
    const m = makeAdapter()
    setCloudSyncAdapter(m.adapter)
    await uploadDocument('doc-1', A)
    put(m.store, 'doc-2', A) // same hash as doc-1's baseline

    expect(await syncDocument('doc-2', L)).toBe('conflict')
    expect(m.store.get('doc-2')!.data).toEqual(A)
  })

  test('adapter change does not reuse previous baseline', async () => {
    const m1 = makeAdapter()
    setCloudSyncAdapter(m1.adapter)
    await uploadDocument('doc', A)

    const m2 = makeAdapter()
    put(m2.store, 'doc', A) // other account, same hash as old baseline
    setCloudSyncAdapter(m2.adapter)

    expect(await syncDocument('doc', L)).toBe('conflict')
    expect(m2.uploads).toHaveLength(0)
    expect(m2.store.get('doc')!.data).toEqual(A)
  })

  test('work delayed past logout neither uploads via new adapter nor publishes state', async () => {
    const m1 = makeAdapter()
    setCloudSyncAdapter(m1.adapter)
    await uploadDocument('doc', A)

    const gate = deferred()
    m1.hold(gate.promise)
    const pending = syncDocument('doc', L)

    setCloudSyncAdapter(null) // logout
    const m2 = makeAdapter()
    put(m2.store, 'doc', A)
    setCloudSyncAdapter(m2.adapter) // login elsewhere
    const seen: string[] = []
    onSyncStateChange((s) => seen.push(s.status))

    gate.resolve()
    await expect(pending).rejects.toThrow('session changed')
    expect(m1.uploads).toHaveLength(1)
    expect(m2.uploads).toHaveLength(0)
    expect(seen).toEqual([])
    expect(getSyncState().status).toBe('offline')
  })

  test('input mutated while waiting does not change uploaded bytes', async () => {
    const m = makeAdapter()
    setCloudSyncAdapter(m.adapter)

    const gate = deferred()
    m.hold(gate.promise)
    const buf = new Uint8Array([1, 2, 3])
    const up = uploadDocument('doc', buf)
    buf[0] = 42
    gate.resolve()
    await up
    expect(m.uploads[0]).toEqual(new Uint8Array([1, 2, 3]))
    expect(getSyncState().localHash).toBe(computeHash(new Uint8Array([1, 2, 3])))

    const gate2 = deferred()
    m.hold(gate2.promise)
    const buf2 = new Uint8Array([7, 7, 7])
    const sync = syncDocument('doc', buf2)
    buf2.fill(0)
    gate2.resolve()
    expect(await sync).toBe('uploaded')
    expect(m.store.get('doc')!.data).toEqual(new Uint8Array([7, 7, 7]))
  })

  test('remote-only change delivers actual new bytes to opted-in callback', async () => {
    const m = makeAdapter()
    setCloudSyncAdapter(m.adapter)
    await uploadDocument('doc', A)
    put(m.store, 'doc', R)

    const got: Uint8Array[] = []
    const result = await syncDocument('doc', A, { onRemoteData: (d) => void got.push(d) })
    expect(result).toBe('synced')
    expect(got).toEqual([R])
    expect(getSyncState().localHash).toBe(computeHash(R))
    expect(m.uploads).toHaveLength(1)
  })

  test('remote-only change without callback reports conflict and keeps remote', async () => {
    const m = makeAdapter()
    setCloudSyncAdapter(m.adapter)
    await uploadDocument('doc', A)
    put(m.store, 'doc', R)

    expect(await syncDocument('doc', A)).toBe('conflict')
    expect(getSyncState().status).toBe('conflict')
    expect(m.store.get('doc')!.data).toEqual(R)
    expect(m.uploads).toHaveLength(1)
  })
})
