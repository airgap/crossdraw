/**
 * CROW-282 — live collab session: credential scoping, share passwords, auth termination,
 * share revoke/expiry, stale socket events and preservation of unsaved work.
 *
 * No network: WebSocket and fetch are replaced by in-memory fakes and `window` is a bare
 * EventTarget whose origin is a synthetic `.test` host.
 */
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from 'bun:test'
import { AUTH_CHANGED_EVENT, attemptOtp, getSession, logout } from '@/auth/auth'
import { CollabProvider, isTrustedCollabServer, type CollabTermination } from '@/collab/collab-provider'
import type { CollabOperation } from '@/collab/crdt-document'
import { useEditorStore } from '@/store/editor.store'
import { useToastStore } from '@/ui/toast'

// ── Fakes ──

const ORIGIN_HOST = 'app.crossdraw.test'
const TRUSTED_WS = `wss://${ORIGIN_HOST}/ws`
const UNTRUSTED_WS = 'wss://collab.elsewhere.test/ws'
const TOKEN = 'synthetic-token-282'

class FakeWebSocket {
  static CONNECTING = 0
  static OPEN = 1
  static CLOSING = 2
  static CLOSED = 3
  static instances: FakeWebSocket[] = []

  readyState = FakeWebSocket.CONNECTING
  onopen: ((ev: Event) => void) | null = null
  onclose: ((ev: CloseEvent) => void) | null = null
  onerror: ((ev: Event) => void) | null = null
  onmessage: ((ev: MessageEvent) => void) | null = null
  sent: string[] = []
  readonly url: string

  constructor(url: string) {
    this.url = url
    FakeWebSocket.instances.push(this)
  }

  send(data: string) {
    this.sent.push(data)
  }

  close() {
    this.readyState = FakeWebSocket.CLOSED
  }

  // Test drivers (what the server / browser would do)
  open() {
    this.readyState = FakeWebSocket.OPEN
    this.onopen?.(new Event('open'))
  }

  receive(msg: unknown) {
    this.onmessage?.(new MessageEvent('message', { data: JSON.stringify(msg) }))
  }

  serverClose(code: number) {
    this.readyState = FakeWebSocket.CLOSED
    this.onclose?.({ code } as CloseEvent)
  }
}

function lastSocket(): FakeWebSocket {
  const ws = FakeWebSocket.instances.at(-1)
  if (!ws) throw new Error('no socket was opened')
  return ws
}

function query(ws: FakeWebSocket): URLSearchParams {
  return new URL(ws.url).searchParams
}

function sentPresenceName(ws: FakeWebSocket): string | undefined {
  for (const raw of ws.sent) {
    const msg = JSON.parse(raw) as { type: string; payload: { name?: string } }
    if (msg.type === 'presence') return msg.payload.name
  }
  return undefined
}

const g = globalThis as unknown as { window?: unknown; WebSocket: unknown; fetch: typeof fetch }
const original = { window: g.window, WebSocket: g.WebSocket, fetch: g.fetch }
const fakeWindow = Object.assign(new EventTarget(), {
  location: { protocol: 'https:', host: ORIGIN_HOST, origin: `https://${ORIGIN_HOST}` },
})

beforeAll(() => {
  g.window = fakeWindow
  g.WebSocket = FakeWebSocket
})

afterAll(() => {
  g.window = original.window
  g.WebSocket = original.WebSocket
  g.fetch = original.fetch
})

/** Sign in a synthetic user through the real OTP flow, answered by an in-memory fetch. */
async function signIn() {
  g.fetch = (async (input: RequestInfo | URL) => {
    const url = String(input)
    if (url.endsWith('/attempt-otp')) return Response.json({ sessionId: TOKEN })
    if (url.endsWith('/get-current-user'))
      return Response.json({ id: 'synthetic-ada', username: 'Synthetic Ada', email: 'ada@crow-282.test' })
    throw new Error(`unexpected request in test: ${url}`)
  }) as typeof fetch
  await attemptOtp('ada@crow-282.test', '000000', 'otp-token')
  g.fetch = original.fetch
}

function remoteInsert(artboardId: string, layerId: string): CollabOperation {
  return {
    id: `op-${layerId}`,
    clientId: 'remote-client',
    timestamp: Date.now(),
    type: 'insert-layer',
    path: ['artboards', artboardId],
    value: { id: layerId, name: 'Remote', type: 'vector', visible: true, locked: false, opacity: 1 },
  }
}

function lastToast(): string | undefined {
  return useToastStore.getState().toasts.at(-1)?.message
}

beforeEach(() => {
  FakeWebSocket.instances = []
})

// ── Trusted endpoint ──

describe('isTrustedCollabServer', () => {
  test('accepts only this origin’s exact /ws endpoint', () => {
    expect(isTrustedCollabServer(TRUSTED_WS)).toBe(true)
    expect(isTrustedCollabServer(`wss://${ORIGIN_HOST.toUpperCase()}/ws`)).toBe(true)

    expect(isTrustedCollabServer(UNTRUSTED_WS)).toBe(false)
    expect(isTrustedCollabServer(`ws://${ORIGIN_HOST}/ws`)).toBe(false) // wrong scheme for https
    expect(isTrustedCollabServer(`wss://${ORIGIN_HOST}:8443/ws`)).toBe(false)
    expect(isTrustedCollabServer(`wss://${ORIGIN_HOST}/`)).toBe(false)
    expect(isTrustedCollabServer(`wss://${ORIGIN_HOST}/ws/other`)).toBe(false)
    expect(isTrustedCollabServer(`wss://${ORIGIN_HOST}/ws?token=x`)).toBe(false)
    expect(isTrustedCollabServer(`wss://user:pw@${ORIGIN_HOST}/ws`)).toBe(false)
    expect(isTrustedCollabServer(`wss://${ORIGIN_HOST}.elsewhere.test/ws`)).toBe(false)
    expect(isTrustedCollabServer('not a url')).toBe(false)
  })

  test('trusts nothing without a web origin', () => {
    g.window = undefined
    try {
      expect(isTrustedCollabServer(TRUSTED_WS)).toBe(false)
    } finally {
      g.window = fakeWindow
    }
  })
})

// ── Provider ──

describe('CollabProvider credentials', () => {
  test('sends token and password to the trusted endpoint', () => {
    const provider = new CollabProvider('share-abc', TRUSTED_WS, 'c1', TOKEN, 'Ada', 'pw 1&2')
    provider.connect()
    const q = query(lastSocket())
    expect(q.get('token')).toBe(TOKEN)
    expect(q.get('password')).toBe('pw 1&2')
    provider.disconnect()
  })

  test('refuses credentials for any other server', () => {
    expect(() => new CollabProvider('r', UNTRUSTED_WS, 'c1', TOKEN)).toThrow()
    expect(() => new CollabProvider('r', UNTRUSTED_WS, 'c1', '', undefined, 'pw')).toThrow()
    const provider = new CollabProvider('r', UNTRUSTED_WS, 'c1')
    expect(() => provider.setAuthToken(TOKEN)).toThrow()
    provider.connect()
    const q = query(lastSocket())
    expect(q.has('token')).toBe(false)
    expect(q.has('password')).toBe(false)
    provider.disconnect()
  })

  test('a refreshed token is used by the next connect', () => {
    const provider = new CollabProvider('r', TRUSTED_WS, 'c1', 'old')
    provider.setAuthToken('new')
    provider.connect()
    expect(query(lastSocket()).get('token')).toBe('new')
    provider.disconnect()
  })
})

describe('CollabProvider termination and stale events', () => {
  const cases: Array<[number, CollabTermination]> = [
    [4403, 'revoked'],
    [4410, 'expired'],
    [4404, 'unavailable'],
    [4409, 'replaced'],
  ]
  for (const [code, reason] of cases) {
    test(`close ${code} ends the session as "${reason}" without reconnecting`, () => {
      const provider = new CollabProvider('share-x', TRUSTED_WS, 'c1')
      const reasons: CollabTermination[] = []
      provider.onTerminated((r) => reasons.push(r))
      provider.connect()
      lastSocket().open()
      lastSocket().serverClose(code)
      expect(reasons).toEqual([reason])
      expect(provider.state).toBe('disconnected')
      expect(FakeWebSocket.instances).toHaveLength(1)
    })
  }

  test('events from a replaced socket are ignored', () => {
    const provider = new CollabProvider('r', TRUSTED_WS, 'c1')
    const received: string[] = []
    provider.onRemoteOperation((op) => received.push(op.id))
    provider.connect()
    const first = lastSocket()
    first.open()
    first.serverClose(1006) // network drop: schedules a reconnect
    provider.connect() // reconnect now instead of waiting for the backoff timer
    const second = lastSocket()
    expect(second).not.toBe(first)
    second.open()

    first.receive({ type: 'op', payload: remoteInsert('ab', 'stale') })
    first.onopen?.(new Event('open'))
    second.receive({ type: 'op', payload: remoteInsert('ab', 'fresh') })

    expect(received).toEqual(['op-fresh'])
    expect(first.sent).toHaveLength(1) // only the presence from its own open
    provider.disconnect()
  })

  test('a late open after disconnect does nothing', () => {
    const provider = new CollabProvider('r', TRUSTED_WS, 'c1')
    provider.connect()
    const ws = lastSocket()
    provider.disconnect()
    ws.open()
    expect(provider.state).toBe('disconnected')
    expect(ws.sent).toHaveLength(0)
  })

  test('malformed messages are ignored', () => {
    const provider = new CollabProvider('r', TRUSTED_WS, 'c1')
    const received: string[] = []
    provider.onRemoteOperation((op) => received.push(op.id))
    provider.connect()
    const ws = lastSocket()
    ws.open()
    ws.onmessage?.(new MessageEvent('message', { data: '{not json' }))
    ws.receive(null)
    ws.receive(42)
    ws.receive({ type: 'op', payload: null })
    expect(received).toEqual([])
    provider.disconnect()
  })
})

// ── Store ──

describe('editor store collab session', () => {
  const store = () => useEditorStore.getState()
  const artboardId = () => store().document.artboards[0]!.id

  beforeEach(() => {
    store().newDocument({ title: 'Collab', width: 200, height: 200 })
  })

  afterEach(() => {
    store().leaveCollabSession()
    logout()
  })

  test('signed-in identity goes only to the trusted endpoint', async () => {
    await signIn()

    store().startCollabSession('room-1', UNTRUSTED_WS)
    const untrusted = lastSocket()
    untrusted.open()
    expect(query(untrusted).has('token')).toBe(false)
    expect(sentPresenceName(untrusted)).not.toBe('Synthetic Ada')

    store().startCollabSession('room-1', TRUSTED_WS)
    const trusted = lastSocket()
    trusted.open()
    expect(query(trusted).get('token')).toBe(TOKEN)
    expect(sentPresenceName(trusted)).toBe('Synthetic Ada')
  })

  test('share password goes to the trusted endpoint; elsewhere it throws and keeps the session', () => {
    store().startCollabSession('share-abc', TRUSTED_WS, 'hunter2')
    const provider = store().collabProvider
    expect(query(lastSocket()).get('password')).toBe('hunter2')
    expect(query(lastSocket()).has('token')).toBe(false) // signed out: no token at all

    expect(() => store().startCollabSession('share-abc', UNTRUSTED_WS, 'hunter2')).toThrow()
    expect(store().collabProvider).toBe(provider)
    expect(FakeWebSocket.instances).toHaveLength(1)
  })

  test('remote edits mark the drawing dirty and survive a revoked share', () => {
    store().startCollabSession('share-abc', TRUSTED_WS)
    const ws = lastSocket()
    ws.open()
    ws.receive({ type: 'op', payload: remoteInsert(artboardId(), 'remote-1') })
    const doc = store().document
    expect(doc.artboards[0]!.layers.some((l) => l.id === 'remote-1')).toBe(true)
    expect(store().isDirty).toBe(true)

    ws.serverClose(4403)
    expect(store().collabProvider).toBeNull()
    expect(store().crdtDocument).toBeNull()
    expect(store().document).toBe(doc)
    expect(store().isDirty).toBe(true)
    expect(lastToast()).toContain('revoked')
  })

  test('logout ends the session, keeps unsaved work and ignores the old socket', async () => {
    await signIn()
    store().startCollabSession('room-1', TRUSTED_WS)
    const ws = lastSocket()
    ws.open()
    useEditorStore.setState({ isDirty: true })
    const doc = store().document

    logout()
    expect(store().collabProvider).toBeNull()
    expect(store().document).toBe(doc)
    expect(store().isDirty).toBe(true)
    expect(lastToast()).toContain('signed out')

    const sentBefore = ws.sent.length
    ws.receive({ type: 'op', payload: remoteInsert(artboardId(), 'late') })
    ws.onopen?.(new Event('open'))
    expect(store().document).toBe(doc)
    expect(ws.sent).toHaveLength(sentBefore)
  })

  test('a refresh for the same account only swaps the reconnect token', async () => {
    await signIn()
    store().startCollabSession('room-1', TRUSTED_WS)
    const provider = store().collabProvider!
    const session = getSession()!
    session.accessToken = 'refreshed-token'
    window.dispatchEvent(new Event(AUTH_CHANGED_EVENT))
    expect(store().collabProvider).toBe(provider)

    lastSocket().serverClose(1006)
    provider.connect()
    expect(query(lastSocket()).get('token')).toBe('refreshed-token')
  })

  test('an expired sign-in that cannot be renewed ends the session', async () => {
    await signIn()
    store().startCollabSession('room-1', TRUSTED_WS)
    lastSocket().open()
    const doc = store().document

    const realNow = Date.now
    const expiresAt = getSession()!.expiresAt
    Date.now = () => expiresAt + 1
    try {
      window.dispatchEvent(new Event(AUTH_CHANGED_EVENT)) // re-arms the expiry check
      await new Promise((resolve) => setTimeout(resolve, 10))
    } finally {
      Date.now = realNow
    }
    expect(store().collabProvider).toBeNull()
    expect(store().document).toBe(doc)
    expect(lastToast()).toContain('expired')
  })

  test('leaving stops the auth watch', async () => {
    await signIn()
    store().startCollabSession('room-1', TRUSTED_WS)
    store().leaveCollabSession()
    const toasts = useToastStore.getState().toasts.length
    logout()
    expect(useToastStore.getState().toasts).toHaveLength(toasts)
  })
})
