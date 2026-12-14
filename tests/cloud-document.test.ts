/**
 * Cloud save/open stale-request protection, exercised through public store actions
 * against a real HTTP server on 127.0.0.1. All credentials are synthetic and
 * configured explicitly per test; nothing leaves the loopback interface.
 */
import { afterAll, beforeAll, beforeEach, describe, expect, test } from 'bun:test'

// Bare Bun has no localStorage; a preload (if any) takes precedence.
if (typeof globalThis.localStorage === 'undefined') {
  const data = new Map<string, string>()
  ;(globalThis as { localStorage?: Storage }).localStorage = {
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, String(v)),
    removeItem: (k: string) => void data.delete(k),
    clear: () => data.clear(),
    key: (i: number) => [...data.keys()][i] ?? null,
    get length() {
      return data.size
    },
  } as Storage
}

const { useEditorStore, getActiveCloudFileId, hasCloudConflict } = await import('@/store/editor.store')
const { setCloudConfig, getCloudContextKey, uploadFile, deleteFile, isCloudConflict } =
  await import('@/cloud/cloud-client')
const { decodeDocument, encodeDocument } = await import('@/io/file-format')
const auth = await import('@/auth/auth')

// ── Synthetic loopback server ──

const API_KEY_ALPHA = 'synthetic-api-key-alpha'
const API_KEY_BETA = 'synthetic-api-key-beta'
const API_KEYS = new Set([API_KEY_ALPHA, API_KEY_BETA])

interface StoredFile {
  name: string
  data: Uint8Array
  createdAt: string
  updatedAt: string
}
interface SyntheticUser {
  id: string
  email: string
  username: string
}
interface Gate {
  method: string
  path: string
  arrived: () => void
  released: Promise<void>
}

const accounts = new Map<string, Map<string, StoredFile>>()
const sessions = new Map<string, SyntheticUser>()
/** Refresh tokens are single-use: the server rotates them on every refresh. */
const refreshTokens = new Map<string, SyntheticUser>()
/** File ids whose access was revoked for every account. */
const forbidden = new Set<string>()
const requests: string[] = []
const tokenGrants: string[] = []
const gates: Gate[] = []
/** If-Match header of every PUT/DELETE to a file (null when absent). */
const preconditions: (string | null)[] = []
/** Behave like a server from before CROW-282: no checksum, no ETag, If-Match ignored. */
let legacyServer = false
let nextFileId = 1
let nextToken = 1

const checksumOf = (data: Uint8Array) => new Bun.CryptoHasher('sha256').update(data).digest('hex')
const tagOf = (data: Uint8Array) => `"${checksumOf(data)}"`

/** Pause the next matching request on the server until `release()` is called. */
function hold(method: string, path: string) {
  let release!: () => void
  let arrived!: () => void
  const released = new Promise<void>((r) => (release = r))
  const reached = new Promise<void>((r) => (arrived = r))
  gates.push({ method, path, arrived, released })
  return { reached, release }
}

function ownerOf(req: Request): string | null {
  const bearer = req.headers.get('authorization')?.replace(/^Bearer /, '')
  if (bearer) {
    const user = sessions.get(bearer)
    return user ? `user:${user.id}` : null
  }
  const key = req.headers.get('x-api-key')
  return key && API_KEYS.has(key) ? `key:${key}` : null
}

function filesOf(owner: string): Map<string, StoredFile> {
  let files = accounts.get(owner)
  if (!files) accounts.set(owner, (files = new Map()))
  return files
}

function toEntry(id: string, f: StoredFile) {
  const entry = { id, name: f.name, size: f.data.byteLength, createdAt: f.createdAt, updatedAt: f.updatedAt }
  return legacyServer ? entry : { ...entry, checksum: checksumOf(f.data) }
}

function userFor(email: string): SyntheticUser {
  return { id: `synthetic-${email.split('@')[0]}`, email, username: email.split('@')[0]! }
}

const server = Bun.serve({
  hostname: '127.0.0.1',
  port: 0,
  async fetch(req) {
    const url = new URL(req.url)
    if (url.pathname.startsWith('/api/files')) requests.push(`${req.method} ${url.pathname}`)
    const gateAt = gates.findIndex((g) => g.method === req.method && g.path === url.pathname)
    if (gateAt >= 0) {
      const [gate] = gates.splice(gateAt, 1)
      gate!.arrived()
      await gate!.released
    }

    // Synthetic identity provider
    if (url.pathname === '/attempt-otp' && req.method === 'POST') {
      const { email } = (await req.json()) as { email: string }
      const sessionId = `synthetic-session-${nextToken++}`
      sessions.set(sessionId, userFor(email))
      return Response.json({ sessionId })
    }
    if (url.pathname === '/get-current-user') {
      const sid = /sessionId=([^;]+)/.exec(req.headers.get('cookie') ?? '')?.[1]
      const user = sid ? sessions.get(sid) : undefined
      return user ? Response.json(user) : new Response('unknown session', { status: 401 })
    }
    if (url.pathname === '/submit-registration-otp' && req.method === 'POST') {
      // A registration response without a session id: the client has a profile but no token.
      return Response.json({ sessionId: '' })
    }
    if (url.pathname === '/oauth-token' && req.method === 'POST') {
      const form = new URLSearchParams(await req.text())
      const grant = form.get('grant_type') ?? ''
      tokenGrants.push(grant)
      let user = userFor('oauth@example.test')
      if (grant === 'refresh_token') {
        const presented = form.get('refresh_token') ?? ''
        const owner = refreshTokens.get(presented)
        if (!owner) return new Response('invalid_grant', { status: 400 })
        refreshTokens.delete(presented)
        user = owner
      }
      const accessToken = `synthetic-access-${nextToken++}`
      const refreshToken = `synthetic-refresh-${nextToken++}`
      sessions.set(accessToken, user)
      refreshTokens.set(refreshToken, user)
      return Response.json({ access_token: accessToken, refresh_token: refreshToken, expires_in: 3600 })
    }
    if (url.pathname === '/oauth-userinfo') {
      const user = sessions.get(req.headers.get('authorization')?.replace(/^Bearer /, '') ?? '')
      return user ? Response.json(user) : new Response('unknown token', { status: 401 })
    }

    // Cloud files
    if (!url.pathname.startsWith('/api/files')) return new Response('not found', { status: 404 })
    const owner = ownerOf(req)
    if (!owner) return new Response('unauthorized', { status: 401 })
    const files = filesOf(owner)
    if (url.pathname === '/api/files') {
      if (req.method === 'GET') return Response.json([...files].map(([id, f]) => toEntry(id, f)))
      if (req.method === 'POST') {
        const now = new Date().toISOString()
        const id = `file-${nextFileId++}`
        const file = {
          name: req.headers.get('x-file-name') ?? 'Untitled.crow',
          data: new Uint8Array(await req.arrayBuffer()),
          createdAt: now,
          updatedAt: now,
        }
        files.set(id, file)
        return Response.json(toEntry(id, file))
      }
    }
    const id = decodeURIComponent(url.pathname.slice('/api/files/'.length))
    if (forbidden.has(id)) return new Response('forbidden', { status: 403 })
    const file = files.get(id)
    if (!file) return new Response('missing', { status: 404 })
    if (req.method === 'GET')
      return new Response(file.data.slice(), legacyServer ? undefined : { headers: { ETag: tagOf(file.data) } })
    if (req.method === 'PUT' || req.method === 'DELETE') {
      const ifMatch = req.headers.get('if-match')
      preconditions.push(ifMatch)
      if (!legacyServer && ifMatch !== null && ifMatch !== '*' && ifMatch !== tagOf(file.data))
        return new Response('precondition failed', { status: 412 })
    }
    if (req.method === 'PUT') {
      file.data = new Uint8Array(await req.arrayBuffer())
      file.updatedAt = new Date().toISOString()
      return Response.json(toEntry(id, file))
    }
    if (req.method === 'DELETE') {
      files.delete(id)
      return new Response(null, { status: 204 })
    }
    return new Response('bad method', { status: 405 })
  },
})

const BASE = `http://127.0.0.1:${server.port}`
const store = () => useEditorStore.getState()
const useApiKey = (apiKey: string) => setCloudConfig({ serverUrl: BASE, apiKey })
const artboardNames = () => store().document.artboards.map((a) => a.name)
const writes = () => requests.filter((r) => !r.startsWith('GET'))
const filesFor = (owner: string) => accounts.get(owner) ?? new Map<string, StoredFile>()

async function signIn(email: string) {
  await auth.attemptOtp(email, '000000', 'synthetic-otp-token')
}

beforeAll(() => {
  // Point the identity provider at the loopback server only.
  auth.setAuthConfig({
    apiBaseUrl: BASE,
    authorizeUrl: `${BASE}/oauth-authorize`,
    tokenUrl: `${BASE}/oauth-token`,
    userinfoUrl: `${BASE}/oauth-userinfo`,
    clientId: 'crossdraw-synthetic-test',
    redirectUri: `${BASE}/auth/callback`,
    scopes: ['openid'],
  })
})

afterAll(() => {
  auth.logout()
  localStorage.clear()
  server.stop(true)
})

beforeEach(() => {
  auth.logout()
  localStorage.clear()
  accounts.clear()
  sessions.clear()
  refreshTokens.clear()
  forbidden.clear()
  tokenGrants.length = 0
  requests.length = 0
  gates.length = 0
  preconditions.length = 0
  legacyServer = false
  store().setReadOnlyMode(false)
  store().newDocument()
  useApiKey(API_KEY_ALPHA)
})

describe('cloud document saves and loads', () => {
  test('round-trips a drawing and links it to the cloud file', async () => {
    store().addArtboard('Round trip', 64, 64)
    expect(store().isDirty).toBe(true)

    const saved = await store().saveToCloud()
    expect(saved.status).toBe('saved')
    if (saved.status !== 'saved') return
    expect(saved.created).toBe(true)
    expect(store().isDirty).toBe(false)
    expect(getActiveCloudFileId(store())).toBe(saved.entry.id)

    store().newDocument()
    expect(store().cloudFileId).toBeNull()
    const opened = await store().openFromCloud(saved.entry.id)
    expect(opened.status).toBe('loaded')
    expect(artboardNames()).toContain('Round trip')
    expect(store().isDirty).toBe(false)
    expect(getActiveCloudFileId(store())).toBe(saved.entry.id)

    // A second save updates the same file instead of creating another.
    store().addArtboard('Second edit', 32, 32)
    const updated = await store().saveToCloud()
    expect(updated.status === 'saved' && !updated.created).toBe(true)
    expect(filesFor(`key:${API_KEY_ALPHA}`).size).toBe(1)
  })

  test('edits made during an upload stay dirty and the next save updates the same file', async () => {
    store().addArtboard('Before upload', 64, 64)
    const gate = hold('POST', '/api/files')
    const saving = store().saveToCloud()
    await gate.reached
    store().addArtboard('During upload', 64, 64)
    gate.release()

    const result = await saving
    expect(result.status === 'saved' && !result.upToDate).toBe(true)
    expect(store().isDirty).toBe(true)
    expect(artboardNames()).toContain('During upload')

    const next = await store().saveToCloud()
    expect(next.status === 'saved' && !next.created && next.upToDate).toBe(true)
    expect(store().isDirty).toBe(false)
    expect(writes()).toEqual(['POST /api/files', `PUT /api/files/${result.status === 'saved' ? result.entry.id : ''}`])
  })

  for (const change of ['account', 'document']) {
    test('a queued save never follows a changed ' + change, async () => {
      store().addArtboard('Private project', 16, 16)
      const gate = hold('POST', '/api/files')
      const first = store().saveToCloud()
      await gate.reached
      const queued = store().saveToCloud()
      if (change === 'account') useApiKey(API_KEY_BETA)
      else store().newDocument()
      gate.release()
      expect((await first).status).toBe('stale')
      expect((await queued).status).toBe('skipped')
      expect(writes()).toEqual(['POST /api/files'])
      expect(filesFor(`key:${API_KEY_BETA}`).size).toBe(0)
    })
  }

  test('editing and restoring account settings preserves the drawing link', async () => {
    const result = await store().saveToCloud()
    if (result.status !== 'saved') throw new Error('setup save failed')
    for (let i = 0; i < 8; i++) useApiKey(API_KEY_ALPHA + '-'.repeat(i + 1))
    useApiKey(API_KEY_ALPHA)
    store().addArtboard('Same file', 16, 16)
    const next = await store().saveToCloud()
    expect(next.status === 'saved' && !next.created && next.entry.id === result.entry.id).toBe(true)
    expect(filesFor(`key:${API_KEY_ALPHA}`).size).toBe(1)
  })

  test('concurrent saves of an unlinked drawing create one file', async () => {
    store().addArtboard('Once', 16, 16)
    const [a, b] = await Promise.all([store().saveToCloud(), store().saveToCloud()])
    expect(a.status).toBe('saved')
    expect(b.status === 'saved' && !b.created).toBe(true)
    expect(filesFor(`key:${API_KEY_ALPHA}`).size).toBe(1)
  })

  test('refuses to open over unsaved changes unless discarding was confirmed', async () => {
    store().addArtboard('Remote', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    store().newDocument()
    store().addArtboard('Unsaved local', 16, 16)
    requests.length = 0

    const refused = await store().openFromCloud(saved.entry.id)
    expect(refused.status).toBe('skipped')
    expect(requests).toEqual([])
    expect(artboardNames()).toContain('Unsaved local')

    const opened = await store().openFromCloud(saved.entry.id, { discardChanges: true })
    expect(opened.status).toBe('loaded')
    expect(artboardNames()).toContain('Remote')
  })

  test('a download never replaces edits made while it was in flight', async () => {
    store().addArtboard('Remote', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    store().newDocument()

    const gate = hold('GET', `/api/files/${saved.entry.id}`)
    const opening = store().openFromCloud(saved.entry.id)
    await gate.reached
    store().addArtboard('Typed while loading', 16, 16)
    gate.release()

    expect((await opening).status).toBe('stale')
    expect(artboardNames()).toContain('Typed while loading')
    expect(artboardNames()).not.toContain('Remote')
    expect(store().isDirty).toBe(true)
    expect(store().cloudFileId).toBeNull()
  })

  test('the newest open wins when responses arrive out of order', async () => {
    store().addArtboard('First file', 16, 16)
    const first = await store().saveToCloud()
    store().newDocument()
    store().addArtboard('Second file', 16, 16)
    const second = await store().saveToCloud()
    if (first.status !== 'saved' || second.status !== 'saved') throw new Error('setup save failed')
    store().newDocument()

    const gate = hold('GET', `/api/files/${first.entry.id}`)
    const older = store().openFromCloud(first.entry.id)
    await gate.reached
    expect((await store().openFromCloud(second.entry.id)).status).toBe('loaded')
    gate.release()

    expect((await older).status).toBe('stale')
    expect(artboardNames()).toContain('Second file')
    expect(store().cloudFileId).toBe(second.entry.id)
  })

  test('a download that finishes after the API key changes is discarded', async () => {
    store().addArtboard('Alpha artwork', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    store().newDocument()
    const before = store().document

    const gate = hold('GET', `/api/files/${saved.entry.id}`)
    const opening = store().openFromCloud(saved.entry.id)
    await gate.reached
    useApiKey(API_KEY_BETA)
    gate.release()

    expect((await opening).status).toBe('stale')
    expect(store().document).toBe(before)
  })

  test('opening with a file list from an older context is refused before any request', async () => {
    const listedUnder = getCloudContextKey()
    useApiKey(API_KEY_BETA)
    const result = await store().openFromCloud('file-1', { expectedContextKey: listedUnder })
    expect(result.status).toBe('skipped')
    expect(requests).toEqual([])
  })

  test('never uploads while read-only', async () => {
    store().addArtboard('Shared view', 16, 16)
    store().setReadOnlyMode(true)
    expect((await store().saveToCloud()).status).toBe('skipped')
    expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
    expect(requests).toEqual([])
    expect(store().cloudFileId).toBeNull()
  })

  test('auto-save skips clean drawings', async () => {
    expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
    expect(requests).toEqual([])
  })
})

describe('cloud saves across account changes', () => {
  test('a link from one account is never used to overwrite a file in another', async () => {
    useApiKey('')
    await signIn('alpha@example.test')
    store().addArtboard('Alpha artwork', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    const alphaFiles = filesFor('user:synthetic-alpha')
    const alphaBytes = alphaFiles.get(saved.entry.id)!.data

    auth.logout()
    await signIn('beta@example.test')
    expect(getActiveCloudFileId(store())).toBeNull()

    store().addArtboard('Edited as beta', 16, 16)
    requests.length = 0
    const auto = await store().saveToCloud({ auto: true })
    expect(auto.status).toBe('skipped')
    expect(requests).toEqual([])

    const explicit = await store().saveToCloud()
    expect(explicit.status === 'saved' && explicit.created).toBe(true)
    expect(writes()).toEqual(['POST /api/files'])
    expect(filesFor('user:synthetic-beta').size).toBe(1)
    expect(alphaFiles.get(saved.entry.id)!.data).toBe(alphaBytes)
  })

  test('a save that completes after logout is not linked and keeps the drawing dirty', async () => {
    useApiKey(API_KEY_ALPHA)
    await signIn('alpha@example.test')
    store().addArtboard('Pending', 16, 16)

    const gate = hold('POST', '/api/files')
    const saving = store().saveToCloud()
    await gate.reached
    auth.logout()
    gate.release()

    const result = await saving
    expect(result.status).toBe('stale')
    expect(store().cloudFileId).toBeNull()
    expect(store().isDirty).toBe(true)
  })

  test('a token refresh that finishes after logout does not restore the session', async () => {
    localStorage.setItem('crossdraw:auth-verifier', 'synthetic-verifier')
    await auth.handleCallback('synthetic-code')
    expect(auth.getCurrentUser()?.email).toBe('oauth@example.test')

    const gate = hold('POST', '/oauth-token')
    const refreshing = auth.refreshToken()
    await gate.reached
    auth.logout()
    gate.release()

    expect(await refreshing).toBeNull()
    expect(auth.getSession()).toBeNull()
  })

  test('a link made with a bearer token is not used once only the API key is sent', async () => {
    useApiKey(API_KEY_ALPHA)
    await signIn('alpha@example.test')
    store().addArtboard('Saved as the user', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    const userFiles = filesFor('user:synthetic-alpha')
    const userBytes = userFiles.get(saved.entry.id)!.data

    // Same API key, but no token: requests now go to the API key's account.
    auth.logout()
    expect(getActiveCloudFileId(store())).toBeNull()
    store().addArtboard('Edited with the key only', 16, 16)
    requests.length = 0
    expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
    expect(requests).toEqual([])

    const explicit = await store().saveToCloud()
    expect(explicit.status === 'saved' && explicit.created).toBe(true)
    expect(writes()).toEqual(['POST /api/files'])
    expect(filesFor(`key:${API_KEY_ALPHA}`).size).toBe(1)
    expect(userFiles.get(saved.entry.id)!.data).toBe(userBytes)
  })

  test('the link records the account the request was sent as, not the signed-in profile', async () => {
    useApiKey(API_KEY_ALPHA)
    await auth.submitRegistrationOtp('tokenless@example.test', '000000', 'tokenless', 'synthetic-otp-token')
    expect(auth.getCurrentUser()?.email).toBe('tokenless@example.test')
    expect(auth.getAccessToken()).toBe('')

    store().addArtboard('Sent with the API key', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    expect(filesFor(`key:${API_KEY_ALPHA}`).has(saved.entry.id)).toBe(true)

    // Logging out changes nothing that is sent, so the link stays valid.
    auth.logout()
    expect(getCloudContextKey()).toBe(saved.contextKey)
    expect(getActiveCloudFileId(store())).toBe(saved.entry.id)
  })

  test('context keys compare credentials exactly and contain none of them', async () => {
    const config = { serverUrl: BASE, apiKey: API_KEY_ALPHA }
    const keyOnly = getCloudContextKey(config)
    expect(getCloudContextKey({ ...config })).toBe(keyOnly)
    expect(getCloudContextKey({ ...config, serverUrl: `${BASE}/` })).toBe(keyOnly)
    expect(getCloudContextKey({ ...config, apiKey: API_KEY_BETA })).not.toBe(keyOnly)
    expect(getCloudContextKey({ ...config, apiKey: `${API_KEY_ALPHA} ` })).not.toBe(keyOnly)

    await signIn('alpha@example.test')
    const token = auth.getAccessToken()!
    const signedIn = getCloudContextKey(config)
    expect(signedIn).not.toBe(keyOnly)

    store().addArtboard('Linked', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    const exposed = [keyOnly, signedIn, saved.contextKey, JSON.stringify(store().cloudLink)]
    for (const text of exposed) {
      expect(text).not.toContain(API_KEY_ALPHA)
      expect(text).not.toContain(token)
      expect(text).not.toContain('alpha@example.test')
    }
  })

  test('a request is not sent once its credentials no longer match the expected context', async () => {
    const listedUnder = getCloudContextKey()
    useApiKey(API_KEY_BETA)
    await expect(uploadFile('Late.crow', new ArrayBuffer(8), undefined, listedUnder)).rejects.toThrow()
    expect(requests).toEqual([])
  })
})

describe('cloud links to deleted or revoked files', () => {
  async function linkedDrawing() {
    store().addArtboard('Linked', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    store().addArtboard('Unsaved edit', 16, 16)
    requests.length = 0
    return saved.entry.id
  }

  test('auto-save to a deleted file unlinks the drawing and never creates a replacement', async () => {
    const id = await linkedDrawing()
    filesFor(`key:${API_KEY_ALPHA}`).delete(id) // deleted from another tab

    const auto = await store().saveToCloud({ auto: true })
    expect(auto.status).toBe('error')
    expect(writes()).toEqual([`PUT /api/files/${id}`])
    expect(store().cloudFileId).toBeNull()
    expect(store().cloudSyncStatus).toBe('error')
    expect(store().isDirty).toBe(true)

    requests.length = 0
    expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
    expect(requests).toEqual([])

    const explicit = await store().saveToCloud()
    expect(explicit.status === 'saved' && explicit.created).toBe(true)
    expect(writes()).toEqual(['POST /api/files'])
  })

  test('a save to a file whose access was revoked unlinks it and leaves the file untouched', async () => {
    const id = await linkedDrawing()
    const bytes = filesFor(`key:${API_KEY_ALPHA}`).get(id)!.data
    forbidden.add(id)

    const result = await store().saveToCloud()
    expect(result.status).toBe('error')
    expect(writes()).toEqual([`PUT /api/files/${id}`])
    expect(store().cloudFileId).toBeNull()
    expect(getActiveCloudFileId(store())).toBeNull()
    expect(filesFor(`key:${API_KEY_ALPHA}`).get(id)!.data).toBe(bytes)
  })

  test('a credential failure (401) keeps the link', async () => {
    useApiKey('')
    await signIn('alpha@example.test')
    const id = await linkedDrawing()
    sessions.delete(auth.getAccessToken()!) // server-side session expiry

    expect((await store().saveToCloud({ auto: true })).status).toBe('error')
    expect(getActiveCloudFileId(store())).toBe(id)
    expect(writes()).toEqual([`PUT /api/files/${id}`])
  })

  test('auto-save never creates a cloud file for a drawing that was never saved there', async () => {
    store().addArtboard('Never saved', 16, 16)
    expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
    expect(requests).toEqual([])
  })
})

describe('cloud links when another drawing is opened', () => {
  /** Replace the drawing the way the share/embed loaders do: decode + setState, cloudFileId untouched. */
  function openLocalCopy(source = store().document) {
    const copy = decodeDocument(encodeDocument(source))
    useEditorStore.setState({
      document: copy,
      history: [],
      historyIndex: -1,
      selection: { layerIds: [] },
      isDirty: true,
    })
    return copy
  }

  test('a local copy with the same document id does not inherit the cloud link', async () => {
    store().addArtboard('Cloud version', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    const cloudBytes = filesFor(`key:${API_KEY_ALPHA}`).get(saved.entry.id)!.data
    const linkedDocumentId = store().document.id

    const copy = openLocalCopy()
    expect(copy.id).toBe(linkedDocumentId)
    expect(store().cloudFileId).toBeNull()
    expect(getActiveCloudFileId(store())).toBeNull()

    requests.length = 0
    expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
    expect(requests).toEqual([])
    expect(filesFor(`key:${API_KEY_ALPHA}`).get(saved.entry.id)!.data).toBe(cloudBytes)
  })

  test('an upload that finishes after a same-id local copy was opened is not linked to it', async () => {
    store().addArtboard('Uploading', 16, 16)
    const original = store().document
    const gate = hold('POST', '/api/files')
    const saving = store().saveToCloud()
    await gate.reached
    const copy = openLocalCopy(original)
    expect(copy.id).toBe(original.id)
    gate.release()

    expect((await saving).status).toBe('stale')
    expect(store().cloudFileId).toBeNull()
    expect(store().isDirty).toBe(true)
  })
})

describe('cloud optimistic concurrency (CROW-282)', () => {
  const alphaFiles = () => filesFor(`key:${API_KEY_ALPHA}`)

  /** Another tab or device saves a different version of the file. Returns the bytes it stored. */
  function editElsewhere(id: string) {
    const doc = store().document
    const remote = { ...doc, artboards: doc.artboards.map((a) => ({ ...a, name: `${a.name} (elsewhere)` })) }
    const file = alphaFiles().get(id)!
    file.data = new Uint8Array(encodeDocument(remote))
    file.updatedAt = new Date().toISOString()
    return file.data
  }

  /** A clean drawing opened from the cloud; request logs cleared. */
  async function openLinked() {
    store().addArtboard('Linked', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    store().newDocument()
    if ((await store().openFromCloud(saved.entry.id)).status !== 'loaded') throw new Error('setup open failed')
    requests.length = 0
    preconditions.length = 0
    return saved.entry.id
  }

  test('updates send the tag from the opening GET, then the tag from each save response', async () => {
    store().addArtboard('Linked', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    const id = saved.entry.id
    expect(store().cloudLink?.etag).toBe(tagOf(alphaFiles().get(id)!.data))

    store().newDocument()
    requests.length = 0
    expect((await store().openFromCloud(id)).status).toBe('loaded')
    // Bytes and tag come from one GET; no separate metadata request that could see another version.
    expect(requests).toEqual([`GET /api/files/${id}`])
    const openedTag = tagOf(alphaFiles().get(id)!.data)
    expect(store().cloudLink?.etag).toBe(openedTag)

    store().addArtboard('Manual edit', 16, 16)
    expect((await store().saveToCloud()).status).toBe('saved')
    const afterManual = tagOf(alphaFiles().get(id)!.data)
    expect(afterManual).not.toBe(openedTag)
    expect(store().cloudLink?.etag).toBe(afterManual)

    store().addArtboard('Auto edit', 16, 16)
    expect((await store().saveToCloud({ auto: true })).status).toBe('saved')
    expect(preconditions).toEqual([openedTag, afterManual])
    expect(store().cloudLink?.etag).toBe(tagOf(alphaFiles().get(id)!.data))
  })

  test('a manual update of a stale version gets 412, writes nothing, keeps local work and is not retried', async () => {
    const id = await openLinked()
    const elsewhere = editElsewhere(id)
    store().addArtboard('Local work', 16, 16)

    const result = await store().saveToCloud()
    expect(result.status).toBe('conflict')
    expect(writes()).toEqual([`PUT /api/files/${id}`])
    expect(alphaFiles().get(id)!.data).toBe(elsewhere)
    expect(artboardNames()).toContain('Local work')
    expect(store().isDirty).toBe(true)
    expect(getActiveCloudFileId(store())).toBe(id)
    expect(hasCloudConflict(store())).toBe(true)
    expect(store().cloudSyncStatus).toBe('error')

    // Neither manual nor automatic saves touch the file again until the user resolves the conflict.
    requests.length = 0
    expect((await store().saveToCloud()).status).toBe('conflict')
    expect((await store().saveToCloud({ auto: true })).status).toBe('conflict')
    expect(requests).toEqual([])
    expect(alphaFiles().get(id)!.data).toBe(elsewhere)
  })

  test('an auto-save of a stale version, and saves queued behind it, write nothing', async () => {
    const id = await openLinked()
    const elsewhere = editElsewhere(id)
    store().addArtboard('Local work', 16, 16)

    const [auto, queued] = await Promise.all([store().saveToCloud({ auto: true }), store().saveToCloud({ auto: true })])
    expect(auto.status).toBe('conflict')
    expect(queued.status).toBe('conflict')
    expect(writes()).toEqual([`PUT /api/files/${id}`])
    expect(alphaFiles().get(id)!.data).toBe(elsewhere)
    expect(artboardNames()).toContain('Local work')
    expect(store().isDirty).toBe(true)
  })

  test('a conflict can be resolved by saving local work as a separate copy', async () => {
    const id = await openLinked()
    const elsewhere = editElsewhere(id)
    store().addArtboard('Local work', 16, 16)
    expect((await store().saveToCloud()).status).toBe('conflict')
    requests.length = 0
    preconditions.length = 0

    const copy = await store().saveToCloud({ asCopy: true })
    if (copy.status !== 'saved') throw new Error(`copy failed: ${copy.status}`)
    expect(copy.created).toBe(true)
    expect(copy.entry.id).not.toBe(id)
    expect(copy.entry.name).toContain('(copy)')
    expect(writes()).toEqual(['POST /api/files'])
    expect(alphaFiles().get(id)!.data).toBe(elsewhere)
    expect(store().isDirty).toBe(false)
    expect(getActiveCloudFileId(store())).toBe(copy.entry.id)
    expect(hasCloudConflict(store())).toBe(false)
    const copyTag = tagOf(alphaFiles().get(copy.entry.id)!.data)
    expect(store().cloudLink?.etag).toBe(copyTag)

    // Further updates go to the copy, conditional on the copy's version.
    store().addArtboard('After copy', 16, 16)
    const next = await store().saveToCloud()
    expect(next.status === 'saved' && !next.created).toBe(true)
    expect(preconditions).toEqual([copyTag])
    expect(alphaFiles().get(id)!.data).toBe(elsewhere)
  })

  test('a conflict can be resolved by explicitly re-opening the newer cloud version', async () => {
    const id = await openLinked()
    const elsewhere = editElsewhere(id)
    store().addArtboard('Local work', 16, 16)
    expect((await store().saveToCloud()).status).toBe('conflict')

    // Local work is only replaced when the user explicitly discards it.
    expect((await store().openFromCloud(id)).status).toBe('skipped')
    expect(artboardNames()).toContain('Local work')

    expect((await store().openFromCloud(id, { discardChanges: true })).status).toBe('loaded')
    expect(artboardNames()).toContain('Linked (elsewhere)')
    expect(artboardNames()).not.toContain('Local work')
    expect(hasCloudConflict(store())).toBe(false)
    expect(store().cloudLink?.etag).toBe(tagOf(elsewhere))

    preconditions.length = 0
    store().addArtboard('On top of the newer version', 16, 16)
    expect((await store().saveToCloud()).status).toBe('saved')
    expect(preconditions).toEqual([tagOf(elsewhere)])
  })

  test('a delete conditional on a stale version gets 412 and keeps the file', async () => {
    const id = await openLinked()
    const openedTag = store().cloudLink!.etag!
    const elsewhere = editElsewhere(id)

    const err = await deleteFile(id, undefined, undefined, openedTag).catch((e: unknown) => e)
    expect(isCloudConflict(err)).toBe(true)
    expect(alphaFiles().get(id)!.data).toBe(elsewhere)

    await deleteFile(id, undefined, undefined, tagOf(elsewhere))
    expect(alphaFiles().has(id)).toBe(false)
    expect(preconditions).toEqual([openedTag, tagOf(elsewhere)])
  })

  test('an older server without checksums or ETags still opens and saves, unconditionally', async () => {
    legacyServer = true
    store().addArtboard('Old server', 16, 16)
    const saved = await store().saveToCloud()
    if (saved.status !== 'saved') throw new Error('setup save failed')
    expect(saved.entry.checksum).toBeUndefined()
    expect(store().cloudLink?.etag).toBeNull()

    store().newDocument()
    expect((await store().openFromCloud(saved.entry.id)).status).toBe('loaded')
    expect(store().cloudLink?.etag).toBeNull()

    store().addArtboard('Manual edit', 16, 16)
    expect((await store().saveToCloud()).status).toBe('saved')
    store().addArtboard('Auto edit', 16, 16)
    expect((await store().saveToCloud({ auto: true })).status).toBe('saved')
    expect(preconditions).toEqual([null, null])
    expect(hasCloudConflict(store())).toBe(false)
    expect(alphaFiles().size).toBe(1)
  })
})

describe('token refresh across tabs', () => {
  const KEY = auth.AUTH_SESSION_STORAGE_KEY

  async function oauthSignIn() {
    localStorage.setItem('crossdraw:auth-verifier', 'synthetic-verifier')
    return auth.handleCallback('synthetic-code')
  }

  /** What another tab does: spend the refresh token and store the rotated session. */
  async function refreshInOtherTab(session: Awaited<ReturnType<typeof oauthSignIn>>) {
    const res = await fetch(`${BASE}/oauth-token`, {
      method: 'POST',
      body: new URLSearchParams({ grant_type: 'refresh_token', refresh_token: session.refreshToken }),
    })
    if (!res.ok) throw new Error('other tab refresh failed')
    const data = (await res.json()) as { access_token: string; refresh_token: string }
    const rotated = { ...session, accessToken: data.access_token, refreshToken: data.refresh_token }
    localStorage.setItem(KEY, JSON.stringify(rotated))
    return rotated
  }

  test('a refresh rejected because another tab rotated the token first keeps that tab signed in', async () => {
    const original = await oauthSignIn()
    const gate = hold('POST', '/oauth-token')
    const refreshing = auth.refreshToken()
    await gate.reached
    const rotated = await refreshInOtherTab(original)
    gate.release()

    const result = await refreshing
    expect(result?.accessToken).toBe(rotated.accessToken)
    expect(auth.getSession()?.accessToken).toBe(rotated.accessToken)
    expect(JSON.parse(localStorage.getItem(KEY)!).refreshToken).toBe(rotated.refreshToken)
  })

  test('a tab whose stored session was already rotated does not spend its old token', async () => {
    const original = await oauthSignIn()
    const rotated = await refreshInOtherTab(original)
    tokenGrants.length = 0

    expect((await auth.refreshToken())?.accessToken).toBe(rotated.accessToken)
    expect(tokenGrants).toEqual([])
  })

  test('a rejected refresh never adopts a different account stored by another tab', async () => {
    const original = await oauthSignIn()
    const gate = hold('POST', '/oauth-token')
    const refreshing = auth.refreshToken()
    await gate.reached
    refreshTokens.clear()
    const other = {
      ...original,
      user: { ...original.user, id: 'synthetic-other', email: 'other@example.test' },
      accessToken: 'synthetic-access-other',
      refreshToken: 'synthetic-refresh-other',
    }
    localStorage.setItem(KEY, JSON.stringify(other))
    gate.release()

    expect(await refreshing).toBeNull()
    // Follows the other tab instead of logging it out.
    expect(auth.getCurrentUser()?.id).toBe('synthetic-other')
    expect(localStorage.getItem(KEY)).not.toBeNull()
  })

  test('a revoked refresh token with no newer session signs out', async () => {
    await oauthSignIn()
    refreshTokens.clear()
    expect(await auth.refreshToken()).toBeNull()
    expect(auth.getSession()).toBeNull()
    expect(localStorage.getItem(KEY)).toBeNull()
  })
})
