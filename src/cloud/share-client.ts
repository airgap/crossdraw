/**
 * Client-side share API for Crossdraw prototype preview URLs.
 *
 * Communicates with the Crossdraw server's /api/shares endpoints
 * to create, list, and delete shareable prototype preview links.
 */

import { getSession } from '@/auth/auth'
import { getCloudConfig, buildUrl } from '@/cloud/cloud-client'
import type { CloudConfig } from '@/cloud/cloud-client'

// ── Types ───────────────────────────────────────────────────────

export interface ShareEntry {
  slug: string
  name: string
  viewCount: number
  createdAt: string
  expiresAt: string | null
  hasPassword: boolean
  permission: 'view' | 'edit'
  roomId: string | null
}

export interface CreateShareResult {
  slug: string
  url: string
  permission: 'view' | 'edit'
  roomId?: string
}

export interface CreateShareOptions {
  password?: string
  expiresAt?: string
  permission?: 'view' | 'edit'
}

export interface EditShareData {
  documentData: string
  name: string
  roomId: string
  permission: 'edit'
}

// ── Request helpers ─────────────────────────────────────────────

/**
 * Credentials for a share/library request, with cloud-client's priority: the API key is sent
 * when set, plus the signed-in Bearer token, which the server prefers. The token only goes to
 * the cloud server configured in settings; a `config` naming any other server gets the API key
 * alone, so a caller-supplied URL can never receive the session token.
 */
export function buildAuthHeaders(config: CloudConfig, extra: Record<string, string> = {}): Record<string, string> {
  const headers: Record<string, string> = { ...extra }
  if (config.apiKey) {
    headers['X-API-Key'] = config.apiKey
  }
  const token = getSession()?.accessToken
  if (token && buildUrl(config.serverUrl, '') === buildUrl(getCloudConfig().serverUrl, '')) {
    headers['Authorization'] = `Bearer ${token}`
  }
  return headers
}

async function errorMessage(res: Response, fallback: string): Promise<string> {
  const err = (await res.json().catch(() => ({}))) as { error?: unknown }
  return typeof err.error === 'string' ? err.error : fallback
}

// ── API methods ─────────────────────────────────────────────────

/**
 * Create a share link for the given document data.
 * Encodes the document binary as base64 and uploads it.
 */
export async function createShare(
  documentData: ArrayBuffer,
  options: CreateShareOptions = {},
  config?: CloudConfig,
): Promise<CreateShareResult> {
  const cfg = config ?? getCloudConfig()

  // Convert ArrayBuffer to base64
  const bytes = new Uint8Array(documentData)
  let binary = ''
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]!)
  }
  const documentBase64 = btoa(binary)

  const body: Record<string, string> = {
    documentData: documentBase64,
  }
  if (options.password) {
    body['password'] = options.password
  }
  if (options.expiresAt) {
    body['expiresAt'] = options.expiresAt
  }
  if (options.permission) {
    body['permission'] = options.permission
  }

  const url = buildUrl(cfg.serverUrl, '/api/shares')
  const res = await fetch(url, {
    method: 'POST',
    headers: buildAuthHeaders(cfg, { 'Content-Type': 'application/json' }),
    body: JSON.stringify(body),
  })

  if (!res.ok) {
    throw new Error(await errorMessage(res, `Failed to create share: ${res.status}`))
  }

  return (await res.json()) as CreateShareResult
}

/**
 * Create a share link with an explicit document name.
 */
export async function createShareWithName(
  documentData: ArrayBuffer,
  name: string,
  options: CreateShareOptions = {},
  config?: CloudConfig,
): Promise<CreateShareResult> {
  const cfg = config ?? getCloudConfig()

  const bytes = new Uint8Array(documentData)
  let binary = ''
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]!)
  }
  const documentBase64 = btoa(binary)

  const body: Record<string, string> = {
    documentData: documentBase64,
    name,
  }
  if (options.password) {
    body['password'] = options.password
  }
  if (options.expiresAt) {
    body['expiresAt'] = options.expiresAt
  }
  if (options.permission) {
    body['permission'] = options.permission
  }

  const url = buildUrl(cfg.serverUrl, '/api/shares')
  const res = await fetch(url, {
    method: 'POST',
    headers: buildAuthHeaders(cfg, { 'Content-Type': 'application/json' }),
    body: JSON.stringify(body),
  })

  if (!res.ok) {
    throw new Error(await errorMessage(res, `Failed to create share: ${res.status}`))
  }

  return (await res.json()) as CreateShareResult
}

/**
 * Delete a share by slug.
 */
export async function deleteShare(slug: string, config?: CloudConfig): Promise<void> {
  const cfg = config ?? getCloudConfig()
  const url = buildUrl(cfg.serverUrl, `/api/shares/${encodeURIComponent(slug)}`)
  const res = await fetch(url, {
    method: 'DELETE',
    headers: buildAuthHeaders(cfg),
  })
  if (!res.ok) {
    throw new Error(`Failed to delete share: ${res.status} ${res.statusText}`)
  }
}

/**
 * List the caller's own active (non-expired) shares.
 */
export async function listShares(config?: CloudConfig): Promise<ShareEntry[]> {
  const cfg = config ?? getCloudConfig()
  const url = buildUrl(cfg.serverUrl, '/api/shares')
  const res = await fetch(url, {
    method: 'GET',
    headers: buildAuthHeaders(cfg),
  })
  if (!res.ok) {
    throw new Error(`Failed to list shares: ${res.status} ${res.statusText}`)
  }
  return (await res.json()) as ShareEntry[]
}

/**
 * Build the full shareable URL for a given slug and server URL.
 * View shares use `/share/<slug>` (the server redirects to the prototype viewer); edit shares
 * use `/edit/<slug>`, which the server's SPA fallback hands to the editor.
 */
export function getShareUrl(slug: string, serverUrl?: string, permission: 'view' | 'edit' = 'view'): string {
  const base = serverUrl ?? getCloudConfig().serverUrl
  if (permission === 'edit') return buildUrl(base, `/edit/${encodeURIComponent(slug)}`)
  return buildUrl(base, `/share/${slug}`)
}

/** Server share slugs (see the /api/shares routes). */
const SLUG_RE = /^[a-z0-9]+$/

/** The slug of an editor `/edit/<slug>` path, or null for any other path. */
export function parseEditSharePath(pathname: string): string | null {
  const match = /^\/edit\/([^/]+)\/?$/.exec(pathname)
  return match && SLUG_RE.test(match[1]!) ? match[1]! : null
}

function originOf(url: string): string | null {
  try {
    const parsed = new URL(url)
    return parsed.origin === 'null' ? null : parsed.origin
  } catch {
    return null
  }
}

/**
 * Request config for an edit link opened on `origin` (the page's own origin). The configured
 * API key, and through buildAuthHeaders the session token, are only attached when the configured
 * cloud server is exactly that origin; otherwise the request carries no credentials at all.
 */
export function editShareRequestConfig(origin: string, configured: CloudConfig = getCloudConfig()): CloudConfig {
  return { serverUrl: origin, apiKey: editShareUsesCredentials(origin, configured) ? configured.apiKey : '' }
}

/** True when the configured cloud server is `origin`, i.e. edit-link requests there may carry credentials. */
export function editShareUsesCredentials(origin: string, configured: CloudConfig = getCloudConfig()): boolean {
  return configured.serverUrl !== '' && buildUrl(configured.serverUrl, '') === origin
}

/** The collaboration WebSocket endpoint of the page's own origin (`ws(s)://<host>/ws`). */
export function sameOriginCollabUrl(origin: string): string {
  return `${origin.replace(/^http/, 'ws')}/ws`
}

/**
 * The WebSocket URL a `?collab=` invite may connect to, or null if it names another server.
 * Invites never pick the server: the session token is attached to the socket, so only the
 * page's own `/ws` endpoint is ever used.
 */
export function resolveCollabInviteUrl(serverParam: string | null, origin: string): string | null {
  const own = sameOriginCollabUrl(origin)
  if (serverParam === null || serverParam === '') return own
  const ownOrigin = originOf(own.replace(/^ws/, 'http'))
  const requested = originOf(serverParam.replace(/^ws/i, 'http'))
  return requested !== null && requested === ownOrigin ? own : null
}

/** A share request the server answered with a non-2xx status. */
export class ShareRequestError extends Error {
  constructor(
    message: string,
    readonly status: number,
    /** The server's `error` text, if it sent one. */
    readonly serverError: string | null,
  ) {
    super(message)
    this.name = 'ShareRequestError'
  }
}

/** The share needs a password (none or a wrong one was sent). */
export function isSharePasswordError(err: unknown): err is ShareRequestError {
  return (
    err instanceof ShareRequestError &&
    err.status === 403 &&
    (err.serverError === 'Password required' || err.serverError === 'Incorrect password')
  )
}

/** Decode the base64 `.crow` payload of an edit share. */
export function decodeShareDocument(documentData: string): ArrayBuffer {
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(documentData) || documentData.length % 4 !== 0) {
    throw new Error('Invalid shared document data')
  }
  const binary = atob(documentData)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes.buffer
}

/**
 * Fetch document data for an edit-permission share.
 * Returns the base64-encoded document and room ID for multiplayer.
 * Password-protected shares need `password` (sent as `?password=`, like the /view page).
 * Redirects are refused so the request's headers can never be replayed to another origin.
 */
export async function fetchEditShareData(
  slug: string,
  config?: CloudConfig,
  password?: string,
  signal?: AbortSignal,
): Promise<EditShareData> {
  if (!SLUG_RE.test(slug)) throw new Error('Invalid share link')
  const cfg = config ?? getCloudConfig()
  const query = password ? `?password=${encodeURIComponent(password)}` : ''
  const url = buildUrl(cfg.serverUrl, `/api/shares/${encodeURIComponent(slug)}/data${query}`)
  const res = await fetch(url, {
    method: 'GET',
    headers: buildAuthHeaders(cfg),
    redirect: 'error',
    signal,
  })
  if (!res.ok) {
    const body = (await res.json().catch(() => ({}))) as { error?: unknown }
    const serverError = typeof body.error === 'string' ? body.error : null
    throw new ShareRequestError(serverError ?? `Failed to fetch share data: ${res.status}`, res.status, serverError)
  }
  const data = (await res.json()) as Partial<EditShareData> | null
  if (
    !data ||
    typeof data.documentData !== 'string' ||
    typeof data.roomId !== 'string' ||
    data.roomId === '' ||
    data.permission !== 'edit'
  ) {
    throw new Error('Invalid edit share response')
  }
  return {
    documentData: data.documentData,
    name: typeof data.name === 'string' ? data.name : '',
    roomId: data.roomId,
    permission: 'edit',
  }
}
