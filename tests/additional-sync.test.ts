import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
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
  type CloudSyncState,
} from '../src/collab/cloud-sync'

const b = (...xs: number[]) => new Uint8Array(xs)

function deferred() {
  let resolve!: () => void
  let reject!: (e: Error) => void
  const promise = new Promise<void>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

/** Byte-accurate storage. `seed` = out-of-band write by someone else (not counted in `writes`). */
class ByteStore implements CloudSyncAdapter {
  blobs = new Map<string, Uint8Array>()
  writes: string[] = []
  private gates = new Map<string, ReturnType<typeof deferred>[]>()
  seed(id: string, data: Uint8Array) {
    this.blobs.set(id, data.slice())
  }
  /** Next upload to `id` blocks until this gate resolves (write lands) or rejects (network error). FIFO. */
  hold(id: string) {
    const d = deferred()
    if (!this.gates.has(id)) this.gates.set(id, [])
    this.gates.get(id)!.push(d)
    return d
  }
  async upload(id: string, data: Uint8Array) {
    await this.gates.get(id)?.shift()?.promise
    this.blobs.set(id, data.slice())
    this.writes.push(id)
    return { hash: computeHash(data) }
  }
  async download(id: string) {
    const d = this.blobs.get(id)
    if (!d) throw new Error(`404 ${id}`)
    return { data: d.slice(), hash: computeHash(d) }
  }
  async getRemoteHash(id: string) {
    const d = this.blobs.get(id)
    return d ? computeHash(d) : ''
  }
}

let active: ByteStore | null
let lies: string[]
const login = (s: ByteStore) => {
  active = s
  setCloudSyncAdapter(s)
}
const logout = () => {
  active = null
  setCloudSyncAdapter(null)
}

function truthful(s: CloudSyncState): boolean {
  if (s.status !== 'synced') return true
  const remote = s.cloudDocId && active?.blobs.get(s.cloudDocId)
  return !!remote && computeHash(remote) === s.remoteHash && s.remoteHash === s.localHash
}

beforeEach(() => {
  resetSyncState()
  active = null
  lies = []
  onSyncStateChange((s) => {
    if (!truthful(s)) lies.push(JSON.stringify(s))
  })
})
afterEach(() => resetSyncState())

describe('CROW-282: pending conflict and project switch', () => {
  test('retrying or editing further while a conflict is pending never overwrites the remote', async () => {
    const store = new ByteStore()
    login(store)
    await uploadDocument('A', b(1))
    store.seed('A', b(2)) // collaborator edit
    expect(await syncDocument('A', b(3))).toBe('conflict')
    const retry = await syncDocument('A', b(3)) // e.g. autosave tick
    const edited = await syncDocument('A', b(3, 4)) // more local edits
    expect([retry, edited]).toEqual(['conflict', 'conflict'])
    expect(store.writes).toEqual(['A']) // only the initial upload
    expect(store.blobs.get('A')).toEqual(b(2))
    expect(getSyncState().status).not.toBe('synced')
    expect(lies).toEqual([])
  })

  test("a resolution aimed at project B neither clears A's conflict nor labels A synced", async () => {
    const store = new ByteStore()
    login(store)
    await uploadDocument('A', b(1))
    store.seed('A', b(2))
    store.seed('B', b(5))
    expect(await syncDocument('A', b(3))).toBe('conflict')
    await resolveConflict('B', 'local', b(3)) // user has switched to project B
    expect(store.blobs.get('A')).toEqual(b(2))
    expect(getSyncState()).not.toMatchObject({ cloudDocId: 'A', status: 'synced' })
    expect(lies).toEqual([])
  })
})

describe('CROW-282: logout / account switch (logout = setCloudSyncAdapter(null))', () => {
  test("Alice's stale baseline neither writes to nor falsely syncs with Bob's same-id doc", async () => {
    const alice = new ByteStore(),
      bob = new ByteStore()
    login(alice)
    await uploadDocument('doc', b(1))
    logout()
    const statusAfterLogout = getSyncState().status
    bob.seed('doc', b(9))
    login(bob)
    const r = await syncDocument('doc', b(1)) // editor still holds Alice's bytes
    expect(bob.writes).toEqual([])
    expect(bob.blobs.get('doc')).toEqual(b(9))
    expect(r).not.toBe('synced') // the API returns no bytes, so the caller cannot be holding b(9)
    expect(statusAfterLogout).not.toBe('synced') // no adapter, no account
  })

  test("Alice's edits are never pushed into Bob's byte-identical template-derived doc", async () => {
    const alice = new ByteStore(),
      bob = new ByteStore()
    login(alice)
    await uploadDocument('tpl', b(7))
    logout()
    bob.seed('tpl', b(7))
    login(bob)
    const r = await syncDocument('tpl', b(7, 1))
    expect(bob.writes).toEqual([])
    expect(bob.blobs.get('tpl')).toEqual(b(7))
    expect(r).not.toBe('uploaded')
  })
})

describe('CROW-282: concurrent failure', () => {
  test("B's failed upload is not reported as synced by A's late success", async () => {
    const store = new ByteStore()
    login(store)
    const gA = store.hold('A'),
      gB = store.hold('B')
    const pa = uploadDocument('A', b(1)),
      pb = uploadDocument('B', b(2))
    const both = Promise.allSettled([pa, pb])
    gB.reject(new Error('network down'))
    await Bun.sleep(0)
    gA.resolve()
    expect((await both).map((r) => r.status)).toEqual(['rejected', 'rejected'])
    expect(getSyncState().status).toBe('offline')
    expect(store.blobs.has('B')).toBe(false)
    expect(getSyncState()).not.toMatchObject({ cloudDocId: 'B', status: 'synced' })
    expect(lies).toEqual([])
  })

  test('if the newest sync fails, an older one finishing later cannot leave state synced', async () => {
    const store = new ByteStore()
    login(store)
    await uploadDocument('A', b(1))
    const gNew = store.hold('A')
    const older = syncDocument('A', b(1, 1)),
      newer = syncDocument('A', b(1, 2))
    const both = Promise.allSettled([older, newer])
    await Bun.sleep(0)
    gNew.reject(new Error('network down'))
    await Bun.sleep(0)
    expect((await both).map((r) => r.status)).toEqual(['rejected', 'rejected'])
    expect(store.writes).toEqual(['A'])
    expect(store.blobs.get('A')).toEqual(b(1))
    expect(getSyncState().status).toBe('offline')
    const s = getSyncState()
    const claimsUnsavedEditSynced = s.status === 'synced' && s.localHash !== computeHash(b(1, 2))
    expect(claimsUnsavedEditSynced).toBe(false) // editor holds b(1,2), which never reached the cloud
    expect(lies).toEqual([])
  })
})

test('a switch between two projects retains each baseline', async () => {
  const store = new ByteStore()
  login(store)
  await uploadDocument('A', b(1))
  await uploadDocument('B', b(2))
  expect(await syncDocument('A', b(3))).toBe('uploaded')
  store.blobs.delete('A')
  expect(await syncDocument('A', b(3))).toBe('conflict')
  expect(await syncDocument('A', b(4))).toBe('conflict')
  expect(store.blobs.has('A')).toBe(false)
})
test('same-project retry cannot cancel or race an in-flight write', async () => {
  const store = new ByteStore()
  login(store)
  const gate = store.hold('A')
  const first = uploadDocument('A', b(1))
  await expect(syncDocument('A', b(2))).rejects.toThrow('in progress')
  gate.resolve()
  expect(await first).toBe(computeHash(b(1)))
  expect(await syncDocument('A', b(2))).toBe('uploaded')
  expect(store.blobs.get('A')).toEqual(b(2))
})
test('logout detaches pending writes even if the next account has the same project ID', async () => {
  const alice = new ByteStore(),
    bob = new ByteStore()
  login(alice)
  const gate = alice.hold('A')
  const stale = uploadDocument('A', b(1))
  logout()
  login(bob)
  const current = bob.hold('A')
  const next = uploadDocument('A', b(2))
  gate.resolve()
  await expect(stale).rejects.toThrow('session changed')
  await expect(syncDocument('A', b(3))).rejects.toThrow('in progress')
  current.resolve()
  expect(await next).toBe(computeHash(b(2)))
  expect(bob.blobs.get('A')).toEqual(b(2))
  expect(lies).toEqual([])
})
test('a colliding hash never authorizes replacing changed remote bytes', async () => {
  const store = new ByteStore()
  login(store)
  expect(computeHash(b(0, 33))).toBe(computeHash(b(1, 0)))
  await uploadDocument('A', b(0, 33))
  store.seed('A', b(1, 0))
  expect(await syncDocument('A', b(0, 33))).toBe('conflict')
  expect(store.blobs.get('A')).toEqual(b(1, 0))
})
