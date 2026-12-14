/**
 * Client-side cloud storage API for Crossdraw.
 *
 * Communicates with the Crossdraw server's /api/files endpoints
 * to upload, download, list, update, and delete design files.
 */

import { AUTH_CHANGED_EVENT, AUTH_SESSION_STORAGE_KEY, getSession } from '@/auth/auth'

const STORAGE_KEY = 'crossdraw:cloud-config'

/** Dispatched on `window` whenever the stored cloud config changes in this tab. */
export const CLOUD_CONFIG_CHANGED_EVENT = 'crossdraw:cloud-config-changed'

// ── Types ───────────────────────────────────────────────────────

export interface CloudConfig {
  serverUrl: string
  apiKey: string
}

export interface CloudFileEntry {
  id: string
  name: string
  size: number
  createdAt: string
  updatedAt: string
  /** Checksum of the stored bytes; omitted by older servers. */
  checksum?: string
}

/** Bytes of a cloud file and the ETag of exactly those bytes (null from older servers). */
export interface CloudFileVersion {
  data: ArrayBuffer
  etag: string | null
}

/** The If-Match value for the version an upload/update response describes, or null if unknown. */
export function entryTag(entry: CloudFileEntry): string | null {
  const sum = entry.checksum
  if (typeof sum !== 'string' || !sum) return null
  return sum.startsWith('"') || sum.startsWith('W/"') ? sum : `"${sum}"`
}

/** A request the server answered with a non-2xx status. */
export class CloudRequestError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message)
    this.name = 'CloudRequestError'
  }
}

/** HTTP 412: the cloud file changed since the version the If-Match tag names. Nothing was written. */
export function isCloudConflict(err: unknown): err is CloudRequestError {
  return err instanceof CloudRequestError && err.status === 412
}

function failRequest(action: string, res: Response): CloudRequestError {
  if (res.status === 412)
    return new CloudRequestError(`Failed to ${action}: the cloud file was changed elsewhere (412)`, 412)
  return new CloudRequestError(`Failed to ${action}: ${res.status} ${res.statusText}`, res.status)
}

// ── Config persistence ──────────────────────────────────────────

const defaultConfig: CloudConfig = {
  serverUrl: '',
  apiKey: '',
}

export function getCloudConfig(): CloudConfig {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return { ...defaultConfig }
    const parsed = JSON.parse(raw) as Partial<CloudConfig>
    return {
      serverUrl: typeof parsed.serverUrl === 'string' ? parsed.serverUrl : defaultConfig.serverUrl,
      apiKey: typeof parsed.apiKey === 'string' ? parsed.apiKey : defaultConfig.apiKey,
    }
  } catch {
    return { ...defaultConfig }
  }
}

export function setCloudConfig(config: CloudConfig): void {
  const previous = getCloudContextKey()
  localStorage.setItem(STORAGE_KEY, JSON.stringify({ serverUrl: config.serverUrl, apiKey: config.apiKey }))
  if (getCloudContextKey() !== previous) notifyWindow(CLOUD_CONFIG_CHANGED_EVENT)
}

// ── Request context ─────────────────────────────────────────────
//
// A cloud file id only means something on the server, credentials and account
// that produced it. Requests capture this key when they start and compare it
// when they finish, so a response can never be applied to a different account.

function notifyWindow(type: string): void {
  if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
    window.dispatchEvent(new Event(type))
  }
}

/** The credentials one request is sent with, and the context key they map to. */
interface RequestIdentity {
  key: string
  apiKey: string
  token: string
}

/**
 * Exact (server base, API key, account) tuples -> opaque ids. Distinct tuples never share
 * an id, and the ids carry no credentials, so they can sit in store state and be compared
 * with ===. The raw values stay in this module's memory only (they are in localStorage anyway).
 */
const contextIds = new Map<string, string>()
let nextContext = 0
let linkedContext: string | null = null

// Editing the server field creates transient identities. The current document must
// still refer to its original file when the user restores the same settings.
export function retainCloudContext(key: string | null) {
  linkedContext = key
}

function resolveRequest(config: CloudConfig): RequestIdentity {
  // Derive the account from the token that will actually be sent: the server prefers a
  // Bearer token over the API key, and with no token the API key's account is used.
  const session = getSession()
  const token = session?.accessToken || ''
  const user = token ? session!.user : null
  const account = !user ? null : user.id ? ['id', user.id] : user.email ? ['email', user.email] : ['token', token]
  const exact = JSON.stringify([buildUrl(config.serverUrl, ''), config.apiKey, account])
  let key = contextIds.get(exact)
  if (key === undefined) {
    // Expired contexts must never be assigned to new credentials.
    if (contextIds.size === 4) {
      for (const [tuple, id] of contextIds) {
        if (id === linkedContext) continue
        contextIds.delete(tuple)
        break
      }
    }
    key = `cloud-context-${++nextContext}`
    contextIds.set(exact, key)
  }
  return { key, apiKey: config.apiKey, token }
}

/** Identifies the server, credentials and signed-in account a cloud request talks to. */
export function getCloudContextKey(config: CloudConfig = getCloudConfig()): string {
  return resolveRequest(config).key
}

/** Resolve credentials once; refuse to send if they no longer match `expectedContextKey`. */
function prepareRequest(config: CloudConfig | undefined, expectedContextKey: string | undefined) {
  const resolved = config ?? getCloudConfig()
  const identity = resolveRequest(resolved)
  if (expectedContextKey !== undefined && identity.key !== expectedContextKey)
    throw new Error('The cloud account or server changed before the request was sent.')
  return { serverUrl: resolved.serverUrl, identity }
}

/** Calls `listener` when cloud config or auth identity may have changed (this tab or another). */
export function subscribeCloudContext(listener: () => void): () => void {
  if (typeof window === 'undefined' || typeof window.addEventListener !== 'function') return () => {}
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === STORAGE_KEY || event.key === AUTH_SESSION_STORAGE_KEY) listener()
  }
  window.addEventListener(CLOUD_CONFIG_CHANGED_EVENT, listener)
  window.addEventListener(AUTH_CHANGED_EVENT, listener)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CLOUD_CONFIG_CHANGED_EVENT, listener)
    window.removeEventListener(AUTH_CHANGED_EVENT, listener)
    window.removeEventListener('storage', onStorage)
  }
}

// ── Request helpers ─────────────────────────────────────────────

export function buildUrl(serverUrl: string, path: string): string {
  const base = serverUrl.endsWith('/') ? serverUrl.slice(0, -1) : serverUrl
  return `${base}${path}`
}

/** Headers carry exactly the credentials the request's context key was derived from. */
function buildHeaders(identity: RequestIdentity, extra: Record<string, string> = {}): Record<string, string> {
  const headers: Record<string, string> = { ...extra }
  if (identity.apiKey) {
    headers['X-API-Key'] = identity.apiKey
  }
  // Also attach Bearer token if available (takes priority on server)
  if (identity.token) {
    headers['Authorization'] = `Bearer ${identity.token}`
  }
  return headers
}

// ── API methods ─────────────────────────────────────────────────
//
// `expectedContextKey` (optional): refuse to send unless the credentials about to be used
// still map to that key, so a response can always be attributed to the right account.

export async function listCloudFiles(config?: CloudConfig, expectedContextKey?: string): Promise<CloudFileEntry[]> {
  const { serverUrl, identity } = prepareRequest(config, expectedContextKey)
  const url = buildUrl(serverUrl, '/api/files')
  const res = await fetch(url, {
    method: 'GET',
    headers: buildHeaders(identity),
  })
  if (!res.ok) {
    throw new CloudRequestError(`Failed to list files: ${res.status} ${res.statusText}`, res.status)
  }
  return (await res.json()) as CloudFileEntry[]
}

export async function uploadFile(
  name: string,
  data: ArrayBuffer,
  config?: CloudConfig,
  expectedContextKey?: string,
): Promise<CloudFileEntry> {
  const { serverUrl, identity } = prepareRequest(config, expectedContextKey)
  const url = buildUrl(serverUrl, '/api/files')
  const res = await fetch(url, {
    method: 'POST',
    headers: buildHeaders(identity, {
      'Content-Type': 'application/octet-stream',
      'X-File-Name': name,
    }),
    body: data,
  })
  if (!res.ok) {
    throw new CloudRequestError(`Failed to upload file: ${res.status} ${res.statusText}`, res.status)
  }
  return (await res.json()) as CloudFileEntry
}

export async function downloadFile(
  id: string,
  config?: CloudConfig,
  expectedContextKey?: string,
): Promise<ArrayBuffer> {
  const { serverUrl, identity } = prepareRequest(config, expectedContextKey)
  const url = buildUrl(serverUrl, `/api/files/${id}`)
  const res = await fetch(url, {
    method: 'GET',
    headers: buildHeaders(identity),
  })
  if (!res.ok) {
    throw new CloudRequestError(`Failed to download file: ${res.status} ${res.statusText}`, res.status)
  }
  return res.arrayBuffer()
}

/** Like downloadFile, but also returns the ETag sent with these same bytes. */
export async function downloadFileVersion(
  id: string,
  config?: CloudConfig,
  expectedContextKey?: string,
): Promise<CloudFileVersion> {
  const { serverUrl, identity } = prepareRequest(config, expectedContextKey)
  const url = buildUrl(serverUrl, `/api/files/${id}`)
  const res = await fetch(url, {
    method: 'GET',
    headers: buildHeaders(identity),
  })
  if (!res.ok) {
    throw new CloudRequestError(`Failed to download file: ${res.status} ${res.statusText}`, res.status)
  }
  const etag = res.headers.get('ETag') || null
  return { data: await res.arrayBuffer(), etag }
}

/**
 * `ifMatch`: the ETag of the version this write is based on. When given, the server refuses
 * (412, nothing written) if the file changed since. Omit it only when no tag is known (older server).
 */
export async function updateFile(
  id: string,
  data: ArrayBuffer,
  config?: CloudConfig,
  expectedContextKey?: string,
  ifMatch?: string | null,
): Promise<CloudFileEntry> {
  const { serverUrl, identity } = prepareRequest(config, expectedContextKey)
  const url = buildUrl(serverUrl, `/api/files/${id}`)
  const res = await fetch(url, {
    method: 'PUT',
    headers: buildHeaders(identity, {
      'Content-Type': 'application/octet-stream',
      ...(ifMatch ? { 'If-Match': ifMatch } : {}),
    }),
    body: data,
  })
  if (!res.ok) throw failRequest('update file', res)
  return (await res.json()) as CloudFileEntry
}

export async function deleteFile(
  id: string,
  config?: CloudConfig,
  expectedContextKey?: string,
  ifMatch?: string | null,
): Promise<void> {
  const { serverUrl, identity } = prepareRequest(config, expectedContextKey)
  const url = buildUrl(serverUrl, `/api/files/${id}`)
  const res = await fetch(url, {
    method: 'DELETE',
    headers: buildHeaders(identity, ifMatch ? { 'If-Match': ifMatch } : {}),
  })
  if (!res.ok) throw failRequest('delete file', res)
}
