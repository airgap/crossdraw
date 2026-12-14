/**
 * CROW-282 — edit-share collaboration room permission checks (server/ws.ts).
 *
 * Runs server/ws.ts in-process: upgrade requests are plain `Request` objects handed to
 * `handleWSUpgrade` with a fake upgrader, and sockets are in-memory fakes driven through
 * `websocketHandlers`. Nothing listens on or connects to a network. Shares are synthetic
 * records held in a Map and served through the same `evaluateShareRoom` main.ts uses.
 *
 * Auth runs in dev mode (no CROSSDRAW_API_KEY), i.e. the normal anonymous WebSocket path.
 */
import { afterAll, afterEach, beforeAll, describe, expect, setSystemTime, test } from 'bun:test'

type WsModule = typeof import('../server/ws')
type WSData = import('../server/ws').WSData
type ShareRoomRecord = import('../server/ws').ShareRoomRecord

let ws: WsModule
const savedApiKey = process.env['CROSSDRAW_API_KEY']

// ── Synthetic share store ──

const shares = new Map<string, ShareRoomRecord>()
let seq = 0
const PASSWORD = 'crow-282-synthetic-password'
let passwordHash = ''

function addShare(overrides: Partial<ShareRoomRecord> = {}): ShareRoomRecord {
  const slug = `crow282t${++seq}${Math.random().toString(36).slice(2, 8)}`
  const record: ShareRoomRecord = {
    slug,
    passwordHash: null,
    expiresAt: null,
    permission: 'edit',
    roomId: `share-${slug}`,
    ...overrides,
  }
  shares.set(slug, record)
  return record
}

const roomOf = (r: ShareRoomRecord) => `share-${r.slug}`

/** Mirrors the resolver main.ts registers, over the synthetic store. */
function testResolver(roomId: string) {
  if (!ws.isShareRoomId(roomId)) return null
  const record = shares.get(roomId.slice(ws.SHARE_ROOM_PREFIX.length))
  return ws.evaluateShareRoom(record, roomId, (pw, hash) => Bun.password.verify(pw, hash))
}

// ── Fake sockets ──

interface FakeSocket {
  data: WSData
  readyState: number
  sent: Array<{ type: string; payload: unknown }>
  closed: { code?: number; reason?: string } | null
  send(data: string | ArrayBuffer | Uint8Array): void
  close(code?: number, reason?: string): void
}

function fakeSocket(data: WSData): FakeSocket {
  const sock: FakeSocket = {
    data,
    readyState: 1,
    sent: [],
    closed: null,
    send(d) {
      sock.sent.push(JSON.parse(String(d)))
    },
    close(code, reason) {
      if (sock.readyState !== 1) return
      sock.readyState = 3
      sock.closed = { code, reason }
      // Synchronous close handler: the harsher ordering for the server.
      ws.websocketHandlers.close(sock)
    },
  }
  return sock
}

type ConnectResult = { socket: FakeSocket; response: null } | { socket: null; response: Response }

async function upgrade(roomId: string, clientId: string, password?: string): Promise<[Response | null, WSData | null]> {
  const url = new URL('http://127.0.0.1/ws')
  url.searchParams.set('room', roomId)
  url.searchParams.set('client', clientId)
  if (password !== undefined) url.searchParams.set('password', password)
  let captured: WSData | null = null
  const res = await ws.handleWSUpgrade(new Request(url), {
    upgrade: (_req, opts) => {
      captured = opts.data
      return true
    },
  })
  return [res, captured]
}

async function connect(roomId: string, clientId: string, password?: string): Promise<ConnectResult> {
  const [res, data] = await upgrade(roomId, clientId, password)
  if (res) return { socket: null, response: res }
  const socket = fakeSocket(data!)
  ws.websocketHandlers.open(socket)
  return { socket, response: null }
}

async function mustConnect(roomId: string, clientId: string, password?: string): Promise<FakeSocket> {
  const r = await connect(roomId, clientId, password)
  if (!r.socket) throw new Error(`expected connection, got ${r.response.status} ${await r.response.text()}`)
  expect(r.socket.closed).toBeNull()
  return r.socket
}

function sendOp(sock: FakeSocket, marker: string): void {
  ws.websocketHandlers.message(sock, JSON.stringify({ type: 'op', payload: { marker } }))
}

function received(sock: FakeSocket, marker: string): boolean {
  return sock.sent.some((m) => m.type === 'op' && (m.payload as { marker?: string })?.marker === marker)
}

// ── Lifecycle ──

beforeAll(async () => {
  delete process.env['CROSSDRAW_API_KEY']
  ws = await import('../server/ws')
  passwordHash = await Bun.password.hash(PASSWORD, { algorithm: 'bcrypt', cost: 4 })
  ws.registerShareRoomResolver(testResolver)
})

afterEach(() => {
  setSystemTime()
})

afterAll(() => {
  ws.registerShareRoomResolver(null)
  if (savedApiKey !== undefined) process.env['CROSSDRAW_API_KEY'] = savedApiKey
  shares.clear()
})

// ── evaluateShareRoom (the rule main.ts applies to share-index records) ──

describe('evaluateShareRoom', () => {
  const verify = async () => true
  const base = (o: Partial<ShareRoomRecord> = {}): ShareRoomRecord => ({
    slug: 'abc123',
    passwordHash: null,
    expiresAt: null,
    permission: 'edit',
    roomId: 'share-abc123',
    ...o,
  })

  test('grants an unexpired edit share for its own room', () => {
    const access = ws.evaluateShareRoom(base(), 'share-abc123', verify)
    expect(access).not.toBeNull()
    expect(access!.expiresAt).toBeNull()
    expect(access!.requiresPassword).toBe(false)
  })

  test('refuses missing, view-only and permission-less shares', () => {
    expect(ws.evaluateShareRoom(undefined, 'share-abc123', verify)).toBeNull()
    expect(ws.evaluateShareRoom(base({ permission: 'view' }), 'share-abc123', verify)).toBeNull()
    expect(ws.evaluateShareRoom(base({ permission: undefined }), 'share-abc123', verify)).toBeNull()
  })

  test('refuses a room id that is not exactly this share', () => {
    expect(ws.evaluateShareRoom(base(), 'share-other', verify)).toBeNull()
    expect(ws.evaluateShareRoom(base({ roomId: undefined }), 'share-abc123', verify)).toBeNull()
    expect(ws.evaluateShareRoom(base({ roomId: 'share-other' }), 'share-other', verify)).toBeNull()
    expect(ws.evaluateShareRoom(base(), 'abc123', verify)).toBeNull()
  })

  test('refuses expired and unparseable expiries', () => {
    const now = Date.parse('2026-06-01T00:00:00.000Z')
    expect(
      ws.evaluateShareRoom(base({ expiresAt: '2026-05-31T23:59:59.000Z' }), 'share-abc123', verify, now),
    ).toBeNull()
    expect(
      ws.evaluateShareRoom(base({ expiresAt: '2026-06-01T00:00:00.000Z' }), 'share-abc123', verify, now),
    ).toBeNull()
    expect(ws.evaluateShareRoom(base({ expiresAt: 'not a date' }), 'share-abc123', verify, now)).toBeNull()
    const ok = ws.evaluateShareRoom(base({ expiresAt: '2026-06-02T00:00:00.000Z' }), 'share-abc123', verify, now)
    expect(ok?.expiresAt).toBe(Date.parse('2026-06-02T00:00:00.000Z'))
  })

  test('password-protected shares require a matching password', async () => {
    const access = ws.evaluateShareRoom(base({ passwordHash }), 'share-abc123', (pw, h) => Bun.password.verify(pw, h))
    expect(access!.requiresPassword).toBe(true)
    expect(await access!.verifyPassword(PASSWORD)).toBe(true)
    expect(await access!.verifyPassword('wrong')).toBe(false)
  })

  test('a throwing verifier fails closed', async () => {
    const access = ws.evaluateShareRoom(base({ passwordHash: 'garbage' }), 'share-abc123', async () => {
      throw new Error('bad hash')
    })
    expect(await access!.verifyPassword('anything')).toBe(false)
  })
})

// ── Upgrade / join gate ──

describe('share room join', () => {
  test('an existing unexpired edit share can be joined and relays ops', async () => {
    const share = addShare({ expiresAt: new Date(Date.now() + 3_600_000).toISOString() })
    const a = await mustConnect(roomOf(share), 'client-a')
    const b = await mustConnect(roomOf(share), 'client-b')
    sendOp(a, 'hello')
    expect(received(b, 'hello')).toBe(true)
    ws.closeShareRoom(roomOf(share))
  })

  test('unknown share rooms are refused', async () => {
    const r = await connect('share-doesnotexist282', 'client-a')
    expect(r.response?.status).toBe(404)
  })

  test('view-only shares are refused', async () => {
    const share = addShare({ permission: 'view' })
    const r = await connect(roomOf(share), 'client-a')
    expect(r.response?.status).toBe(404)
  })

  test('expired shares are refused', async () => {
    const share = addShare({ expiresAt: new Date(Date.now() - 1_000).toISOString() })
    const r = await connect(roomOf(share), 'client-a')
    expect(r.response?.status).toBe(404)
  })

  test('password shares need the right password, which is not kept on the socket', async () => {
    const share = addShare({ passwordHash })
    expect((await connect(roomOf(share), 'client-a')).response?.status).toBe(403)
    expect((await connect(roomOf(share), 'client-a', 'wrong')).response?.status).toBe(403)
    const sock = await mustConnect(roomOf(share), 'client-a', PASSWORD)
    expect(JSON.stringify(sock.data)).not.toContain(PASSWORD)
    ws.closeShareRoom(roomOf(share))
  })

  test('a share revoked between upgrade and open is closed without joining', async () => {
    const share = addShare()
    const watcher = await mustConnect(roomOf(share), 'watcher')
    const [res, data] = await upgrade(roomOf(share), 'late')
    expect(res).toBeNull()
    shares.delete(share.slug)
    const late = fakeSocket(data!)
    ws.websocketHandlers.open(late)
    expect(late.closed?.code).toBe(ws.SHARE_CLOSE.unavailable)
    expect(watcher.sent.some((m) => m.type === 'join')).toBe(false)
    ws.closeShareRoom(roomOf(share))
  })
})

// ── Revocation / expiry while connected ──

describe('share room teardown', () => {
  test('revocation closes every socket and nothing is broadcast afterwards', async () => {
    const share = addShare()
    const a = await mustConnect(roomOf(share), 'client-a')
    const b = await mustConnect(roomOf(share), 'client-b')
    const before = b.sent.length

    shares.delete(share.slug)
    expect(ws.closeShareRoom(roomOf(share), 'revoked')).toBe(2)

    expect(a.closed?.code).toBe(ws.SHARE_CLOSE.revoked)
    expect(b.closed?.code).toBe(ws.SHARE_CLOSE.revoked)
    // No leave notifications from the teardown itself.
    expect(b.sent.length).toBe(before)

    // A straggling message from a closed socket goes nowhere.
    sendOp(a, 'after-revoke')
    expect(received(b, 'after-revoke')).toBe(false)

    // Reconnecting is refused.
    expect((await connect(roomOf(share), 'client-a')).response?.status).toBe(404)
  })

  test('expiry is enforced on the next packet even before the timer fires', async () => {
    const start = Date.now()
    const share = addShare({ expiresAt: new Date(start + 60_000).toISOString() })
    const a = await mustConnect(roomOf(share), 'client-a')
    const b = await mustConnect(roomOf(share), 'client-b')

    setSystemTime(new Date(start + 61_000))
    sendOp(a, 'after-expiry')

    expect(received(b, 'after-expiry')).toBe(false)
    expect(a.closed?.code).toBe(ws.SHARE_CLOSE.expired)
    expect(b.closed?.code).toBe(ws.SHARE_CLOSE.expired)
  })

  test('the expiry timer closes idle sockets', async () => {
    const share = addShare({ expiresAt: new Date(Date.now() + 250).toISOString() })
    const a = await mustConnect(roomOf(share), 'client-a')
    const b = await mustConnect(roomOf(share), 'client-b')
    expect(a.closed).toBeNull()
    await Bun.sleep(600)
    expect(a.closed?.code).toBe(ws.SHARE_CLOSE.expired)
    expect(b.closed?.code).toBe(ws.SHARE_CLOSE.expired)
  })

  test('a reconnect with the same clientId drops the old socket, which cannot evict the new one', async () => {
    const share = addShare()
    const old = await mustConnect(roomOf(share), 'dup')
    const peer = await mustConnect(roomOf(share), 'peer')
    const fresh = await mustConnect(roomOf(share), 'dup')
    expect(old.closed?.code).toBe(ws.SHARE_CLOSE.replaced)

    sendOp(old, 'from-old')
    expect(received(peer, 'from-old')).toBe(false)
    sendOp(fresh, 'from-fresh')
    expect(received(peer, 'from-fresh')).toBe(true)

    expect(ws.closeShareRoom(roomOf(share))).toBe(2)
    expect(fresh.closed?.code).toBe(ws.SHARE_CLOSE.revoked)
  })

  test('the last client leaving cleans up the share room', async () => {
    const share = addShare({ expiresAt: new Date(Date.now() + 3_600_000).toISOString() })
    const roomsBefore = ws.getWSStats().rooms
    const a = await mustConnect(roomOf(share), 'client-a')
    expect(ws.getWSStats().rooms).toBe(roomsBefore + 1)
    a.close(1000, 'bye')
    expect(ws.getWSStats().rooms).toBe(roomsBefore)
    // Closing an already-removed room is a no-op.
    expect(ws.closeShareRoom(roomOf(share))).toBe(0)
  })
})

// ── Other rooms keep their behaviour ──

describe('non-share rooms', () => {
  test('a replaced socket cannot evict the reconnected client or send stale edits', async () => {
    const id = 'plain-' + crypto.randomUUID()
    const old = await mustConnect(id, 'reconnecting')
    const other = await mustConnect(id, 'peer')
    const fresh = await mustConnect(id, 'reconnecting')
    expect(old.closed?.code).toBe(ws.SHARE_CLOSE.replaced)
    old.close(1000, 'late close')
    sendOp(old, 'stale')
    expect(received(other, 'stale')).toBe(false)
    sendOp(other, 'live')
    expect(received(fresh, 'live')).toBe(true)
    fresh.close(1000, 'bye')
    other.close(1000, 'bye')
  })

  test('ordinary rooms need no share and are untouched by share teardown', async () => {
    const roomId = `crow282-plain-${crypto.randomUUID()}`
    const a = await mustConnect(roomId, 'plain-a')
    const b = await mustConnect(roomId, 'plain-b')

    const share = addShare()
    await mustConnect(roomOf(share), 'share-a')
    ws.closeShareRoom(roomOf(share))

    sendOp(a, 'plain-op')
    expect(received(b, 'plain-op')).toBe(true)
    expect(a.closed).toBeNull()
    expect(b.closed).toBeNull()

    a.close(1000, 'bye')
    expect(b.sent.some((m) => m.type === 'leave')).toBe(true)
    b.close(1000, 'bye')
  })

  test('without a resolver every share room fails closed', async () => {
    const share = addShare()
    ws.registerShareRoomResolver(null)
    try {
      expect((await connect(roomOf(share), 'client-a')).response?.status).toBe(404)
    } finally {
      ws.registerShareRoomResolver(testResolver)
    }
  })
})
