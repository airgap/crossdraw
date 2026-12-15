/**
 * WebSocket collaboration server for real-time multiplayer editing.
 *
 * Handles:
 * - Room creation/joining via URL params (?room=<id>&client=<id>&token=<jwt>)
 * - Broadcasting CRDT operations to all clients in a room
 * - Relaying presence updates (cursors, selections, tools)
 * - JWT authentication on connect
 * - Edit-share rooms (`share-<slug>`): on top of normal auth, a join requires that specific
 *   share to exist with edit permission, be unexpired, and (if set) its password via
 *   `?password=`. Sockets are closed and the room torn down on expiry or revocation.
 *
 * Designed to integrate with Bun.serve's websocket option.
 *
 * @module server/ws
 */

import { authenticateWebSocket, type AuthenticatedUser } from './auth'

// ── Types ──

interface CollabMessage {
  type: 'op' | 'presence' | 'ack' | 'sync' | 'join' | 'leave'
  payload: unknown
}

interface RoomClient {
  clientId: string
  user: AuthenticatedUser
  ws: ServerWebSocket<WSData>
  lastSeen: number
}

interface Room {
  id: string
  clients: Map<string, RoomClient>
  createdAt: number
  /** Set only for edit-share rooms. */
  share?: ShareRoomState
}

interface ShareRoomState {
  /** Epoch ms; null = never expires. */
  expiresAt: number | null
  timer: ReturnType<typeof setTimeout> | null
}

export interface WSData {
  roomId: string
  clientId: string
  user: AuthenticatedUser
  /** Set when the server shut this socket out of its room; it must never relay again. */
  revoked?: boolean
}

type ServerWebSocket<T> = {
  send(data: string | ArrayBuffer | Uint8Array): void
  close(code?: number, reason?: string): void
  data: T
  readyState: number
}

// ── Edit-share room access ──

/** Room ids with this prefix belong to edit shares (`share-<slug>`, set in POST /api/shares). */
export const SHARE_ROOM_PREFIX = 'share-'

/** WebSocket close codes (application range) used for share rooms. */
export const SHARE_CLOSE = {
  /** Share vanished between upgrade and open. */
  unavailable: 4404,
  /** Share deleted / no longer grants edit access. */
  revoked: 4403,
  /** Share passed its expiresAt. */
  expired: 4410,
  /** Same clientId reconnected; the older socket is dropped. */
  replaced: 4409,
} as const

/** The share fields the room gate needs (a subset of main.ts ShareMetadata). */
export interface ShareRoomRecord {
  slug: string
  passwordHash: string | null
  expiresAt: string | null
  permission?: string
  roomId?: string
}

/** A validated, currently usable edit-share room. */
export interface ShareRoomAccess {
  /** Epoch ms; null = never expires. */
  expiresAt: number | null
  requiresPassword: boolean
  verifyPassword(password: string): Promise<boolean>
}

/** Looks up the current share for a share room id; null = no usable share (fail closed). */
export type ShareRoomResolver = (roomId: string) => ShareRoomAccess | null

/** setTimeout clamps larger delays to ~1 ms; long expiries are re-armed in steps. */
const MAX_TIMER_DELAY_MS = 2_147_483_647

let shareRoomResolver: ShareRoomResolver | null = null

/** Install (or clear) the share lookup. Without one, every share room is refused. */
export function registerShareRoomResolver(resolver: ShareRoomResolver | null): void {
  shareRoomResolver = resolver
}

export function isShareRoomId(roomId: string): boolean {
  return roomId.startsWith(SHARE_ROOM_PREFIX)
}

function resolveShareRoom(roomId: string): ShareRoomAccess | null {
  const access = shareRoomResolver ? shareRoomResolver(roomId) : null
  if (!access) return null
  if (access.expiresAt !== null && Date.now() >= access.expiresAt) return null
  return access
}

/**
 * Decide whether `record` grants an edit-share room for `roomId` right now. Pure apart from
 * the injected password verifier; main.ts supplies the record from the share index.
 */
export function evaluateShareRoom(
  record: ShareRoomRecord | undefined,
  roomId: string,
  verify: (password: string, hash: string) => Promise<boolean>,
  now: number = Date.now(),
): ShareRoomAccess | null {
  if (!record || !isShareRoomId(roomId)) return null
  if (record.permission !== 'edit') return null
  if (record.roomId !== roomId || roomId !== SHARE_ROOM_PREFIX + record.slug) return null

  let expiresAt: number | null = null
  if (record.expiresAt) {
    expiresAt = new Date(record.expiresAt).getTime()
    // An unparseable expiry must not turn into "never expires".
    if (!Number.isFinite(expiresAt) || expiresAt <= now) return null
  }

  const hash: unknown = record.passwordHash
  if (hash !== null && hash !== undefined && typeof hash !== 'string') return null
  const requiresPassword = typeof hash === 'string' && hash !== ''

  return {
    expiresAt,
    requiresPassword,
    async verifyPassword(password: string): Promise<boolean> {
      if (!requiresPassword) return true
      try {
        return await verify(password, hash as string)
      } catch {
        return false
      }
    },
  }
}

/**
 * Close every socket in a share room and drop the room. No join/leave or other broadcast is
 * sent: sockets are detached before they are closed. Returns how many sockets were closed.
 */
export function closeShareRoom(roomId: string, reason: 'revoked' | 'expired' = 'revoked'): number {
  const room = rooms.get(roomId)
  if (!room) return 0
  disposeRoom(room)
  const clients = Array.from(room.clients.values())
  room.clients.clear()
  // Flag everything first: close() may run the close handler synchronously.
  for (const c of clients) c.ws.data.revoked = true
  const code = reason === 'expired' ? SHARE_CLOSE.expired : SHARE_CLOSE.revoked
  const text = reason === 'expired' ? 'Share expired' : 'Share revoked'
  for (const c of clients) {
    c.ws.close(code, text)
  }
  return clients.length
}

function armShareExpiry(room: Room, expiresAt: number | null): void {
  const share = (room.share ??= { expiresAt, timer: null })
  share.expiresAt = expiresAt
  if (share.timer) clearTimeout(share.timer)
  share.timer = null
  if (expiresAt === null) return
  const delay = Math.min(Math.max(expiresAt - Date.now(), 0), MAX_TIMER_DELAY_MS)
  share.timer = setTimeout(() => revalidateShareRoom(room), delay)
}

/** Timer path: re-read the share; close the room if it expired or was revoked, else re-arm. */
function revalidateShareRoom(room: Room): void {
  if (rooms.get(room.id) !== room || !room.share) return
  room.share.timer = null
  const access = resolveShareRoom(room.id)
  if (!access) {
    const expired = room.share.expiresAt !== null && Date.now() >= room.share.expiresAt
    closeShareRoom(room.id, expired ? 'expired' : 'revoked')
    return
  }
  armShareExpiry(room, access.expiresAt)
}

function disposeRoom(room: Room): void {
  if (room.share?.timer) clearTimeout(room.share.timer)
  if (room.share) room.share.timer = null
  if (rooms.get(room.id) === room) rooms.delete(room.id)
}

/** Upgrade-time gate for share rooms; returns the refusal, or null to proceed. */
async function checkShareRoomUpgrade(roomId: string, password: string | null): Promise<Response | null> {
  const access = resolveShareRoom(roomId)
  if (!access) return new Response('Share room unavailable', { status: 404 })
  if (access.requiresPassword) {
    if (!password) return new Response('Share password required', { status: 403 })
    if (!(await access.verifyPassword(password))) return new Response('Invalid share password', { status: 403 })
    // The share may have been revoked while the hash was being checked.
    if (!resolveShareRoom(roomId)) return new Response('Share room unavailable', { status: 404 })
  }
  return null
}

// ── Room management ──

const rooms = new Map<string, Room>()

/** Interval for cleaning up stale rooms (every 5 minutes). */
const ROOM_CLEANUP_INTERVAL = 300_000
/** Rooms with no clients are removed after this duration. */
const ROOM_TTL = 600_000 // 10 minutes

function getOrCreateRoom(roomId: string): Room {
  let room = rooms.get(roomId)
  if (!room) {
    room = {
      id: roomId,
      clients: new Map(),
      createdAt: Date.now(),
    }
    rooms.set(roomId, room)
  }
  return room
}

function removeClientFromRoom(roomId: string, clientId: string): void {
  const room = rooms.get(roomId)
  if (!room) return

  const client = room.clients.get(clientId)
  room.clients.delete(clientId)

  // Notify remaining clients that this user left
  if (client) {
    broadcastToRoom(room, clientId, {
      type: 'leave',
      payload: {
        clientId,
        userId: client.user.id,
        name: client.user.name,
      },
    })
  }

  // Share rooms hold an expiry timer and nothing worth keeping: drop them as soon as empty.
  if (room.share && room.clients.size === 0) {
    disposeRoom(room)
    return
  }

  // Clean up empty rooms after a delay
  if (room.clients.size === 0) {
    setTimeout(() => {
      const r = rooms.get(roomId)
      if (r && r.clients.size === 0) {
        rooms.delete(roomId)
      }
    }, ROOM_TTL)
  }
}

function broadcastToRoom(room: Room, senderClientId: string, message: CollabMessage): void {
  const data = JSON.stringify(message)
  for (const [id, client] of room.clients) {
    if (id === senderClientId) continue
    try {
      if (client.ws.readyState === 1) {
        client.ws.send(data)
      }
    } catch {
      // Client disconnected — will be cleaned up on close
    }
  }
}

// ── Periodic cleanup ──

setInterval(() => {
  const now = Date.now()
  for (const [id, room] of rooms) {
    if (room.clients.size === 0 && now - room.createdAt > ROOM_TTL) {
      rooms.delete(id)
    }
  }
}, ROOM_CLEANUP_INTERVAL)

// ── WebSocket upgrade handler ──

/**
 * Handle WebSocket upgrade requests.
 * Call this from Bun.serve's fetch handler when the request is a WS upgrade.
 */
export async function handleWSUpgrade(
  req: Request,
  server: { upgrade: (req: Request, opts: { data: WSData }) => boolean },
): Promise<Response | null> {
  const url = new URL(req.url)
  const roomId = url.searchParams.get('room')
  const clientId = url.searchParams.get('client')

  if (!roomId || !clientId) {
    return new Response('Missing room or client parameter', { status: 400 })
  }

  // Authenticate
  const authResult = await authenticateWebSocket(url)
  if (!authResult.authenticated) {
    return new Response(`Unauthorized: ${authResult.error}`, { status: 401 })
  }

  // Edit-share rooms additionally require the specific share to grant access right now.
  // The password is only checked here and is not kept in the socket data.
  if (isShareRoomId(roomId)) {
    const refusal = await checkShareRoomUpgrade(roomId, url.searchParams.get('password'))
    if (refusal) return refusal
  }

  // Upgrade to WebSocket
  const upgraded = server.upgrade(req, {
    data: {
      roomId,
      clientId,
      user: authResult.user,
    },
  })

  if (!upgraded) {
    return new Response('WebSocket upgrade failed', { status: 500 })
  }

  // Return null to indicate the upgrade was handled
  return null
}

// ── WebSocket event handlers (for Bun.serve websocket option) ──

export const websocketHandlers = {
  open(ws: ServerWebSocket<WSData>) {
    const { roomId, clientId, user } = ws.data

    // Share rooms: re-check, since the share may have expired or been revoked after the upgrade.
    let shareAccess: ShareRoomAccess | null = null
    if (isShareRoomId(roomId)) {
      shareAccess = resolveShareRoom(roomId)
      if (!shareAccess) {
        ws.data.revoked = true
        ws.close(SHARE_CLOSE.unavailable, 'Share room unavailable')
        return
      }
    }

    const room = getOrCreateRoom(roomId)
    if (shareAccess) armShareExpiry(room, shareAccess.expiresAt)
    // Mark the old socket before close so its callback cannot evict the reconnect.
    const previous = room.clients.get(clientId)
    if (previous && previous.ws !== ws) {
      previous.ws.data.revoked = true
      previous.ws.close(SHARE_CLOSE.replaced, 'Replaced by a newer connection')
    }

    // Register client
    room.clients.set(clientId, {
      clientId,
      user,
      ws,
      lastSeen: Date.now(),
    })

    // Notify others that this user joined
    broadcastToRoom(room, clientId, {
      type: 'join',
      payload: {
        clientId,
        userId: user.id,
        name: user.name,
      },
    })

    // Send current presence list to the new client
    const presences = Array.from(room.clients.values())
      .filter((c) => c.clientId !== clientId)
      .map((c) => ({
        clientId: c.clientId,
        userId: c.user.id,
        name: c.user.name,
      }))

    try {
      ws.send(
        JSON.stringify({
          type: 'sync',
          payload: { clients: presences },
        }),
      )
    } catch {
      // Ignore send errors on open
    }
  },

  message(ws: ServerWebSocket<WSData>, message: string | ArrayBuffer) {
    if (ws.data.revoked) return
    const { roomId, clientId } = ws.data
    const room = rooms.get(roomId)
    if (!room) return

    // Share rooms: O(1) checks only — no share lookups or I/O on the cursor/pen hot path.
    if (room.share) {
      if (room.share.expiresAt !== null && Date.now() >= room.share.expiresAt) {
        closeShareRoom(roomId, 'expired')
        return
      }
      if (room.clients.get(clientId)?.ws !== ws) return
    }

    // Update last seen
    const client = room.clients.get(clientId)
    if (client) client.lastSeen = Date.now()

    try {
      const msg = JSON.parse(typeof message === 'string' ? message : new TextDecoder().decode(message)) as CollabMessage

      switch (msg.type) {
        case 'op': {
          broadcastToRoom(room, clientId, msg)
          const op = msg.payload
          if (op && typeof op === 'object' && 'id' in op && typeof op.id === 'string') {
            ws.send(JSON.stringify({ type: 'ack', payload: { type: 'op', opId: op.id } }))
          }
          break
        }

        case 'ack':
          // Only the server may acknowledge an operation. Never relay a peer's acknowledgment.
          break

        case 'presence':
          // Relay presence to all others
          broadcastToRoom(room, clientId, msg)
          break

        case 'sync':
          // Sync request: broadcast to all others (they'll respond with their state)
          broadcastToRoom(room, clientId, msg)
          break

        default:
          // Forward unknown message types
          broadcastToRoom(room, clientId, msg)
          break
      }
    } catch {
      // Ignore malformed messages
    }
  },

  close(ws: ServerWebSocket<WSData>) {
    // Revoked sockets were already detached; a replaced one must not evict its successor.
    if (ws.data.revoked) return
    const { roomId, clientId } = ws.data
    removeClientFromRoom(roomId, clientId)
  },
}

// ── Stats ──

export function getWSStats(): { rooms: number; clients: number } {
  let clients = 0
  for (const room of rooms.values()) {
    clients += room.clients.size
  }
  return { rooms: rooms.size, clients }
}
