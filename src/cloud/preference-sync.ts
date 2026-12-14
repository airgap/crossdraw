/**
 * Cloud preference syncing for logged-in users.
 *
 * localStorage is the source of truth. Cloud acts as replication.
 * - On login: fetch server prefs, merge into localStorage (server wins for conflicts)
 * - On local changes: debounced push to server (client wins)
 * - Offline: silently ignored, localStorage continues to work
 *
 * Preferences belong to one signed-in account (CROW-282):
 * - Requests carry only that account's bearer token. There is no fallback to the shared cloud
 *   API key, so a failed token refresh never reads or writes a global preference blob.
 * - Every sync run is bound to the account it started for. A logout, account switch or restart
 *   while a request is in flight discards its result: nothing is applied or pushed afterwards.
 * - Local preferences last synced for a different account are replaced by this account's copy,
 *   never uploaded into it.
 * - The server refuses writes older than its stored copy (409); the client then adopts the
 *   newer server copy instead of retrying blindly.
 *
 * @module cloud/preference-sync
 */

import { getCloudConfig, buildUrl } from '@/cloud/cloud-client'
import { isAuthenticated, ensureValidToken, getSession } from '@/auth/auth'

// ── Keys to sync ───────────────────────────────────────────────

const SYNCED_KEYS = [
  'crossdraw:theme',
  'crossdraw:custom-themes',
  'crossdraw:shortcuts',
  'crossdraw:default-unit',
  'crossdraw:auto-save',
  'crossdraw:pixel-grid-threshold',
  'crossdraw:render-quality',
  'crossdraw:gpu-accel',
  'crossdraw:toolbar-order',
  'crossdraw:workspace-presets',
  'crossdraw:palette',
  'crossdraw:recent-colors',
  'crossdraw:text-styles',
  'crossdraw:touch-mode',
  'crossdraw:ai-enabled',
]

/** Account the synced keys in localStorage were last synced for (not itself synced). */
const PREFS_OWNER_KEY = 'crossdraw:prefs-owner'

// Events that should trigger UI refresh after applying remote prefs
const REFRESH_EVENTS: Record<string, string[]> = {
  'crossdraw:theme': ['crossdraw:theme-changed'],
  'crossdraw:custom-themes': ['crossdraw:themes-changed'],
  'crossdraw:toolbar-order': ['crossdraw:toolbar-changed'],
}

// ── Types ──────────────────────────────────────────────────────

interface PreferenceBlob {
  updatedAt: number
  data: Record<string, string>
}

/** Why a request did not complete. Only `unauthorized` pauses syncing until auth changes. */
export type PreferenceSyncFailure =
  | { status: 'not-configured' } // no cloud server URL
  | { status: 'signed-out' } // no account, no usable token, or the account changed mid-request
  | { status: 'unauthorized'; httpStatus: number } // server rejected this account's token
  | { status: 'offline' } // network failure
  | { status: 'error'; httpStatus: number } // server error or malformed response

export type PreferenceFetchResult =
  | { status: 'ok'; blob: PreferenceBlob }
  | { status: 'empty' } // this account has no stored preferences yet
  | PreferenceSyncFailure

export type PreferencePushResult =
  | { status: 'ok'; updatedAt: number }
  | { status: 'stale' } // server holds a newer copy and refused this one
  | PreferenceSyncFailure

// ── Helpers ────────────────────────────────────────────────────

export function collectPreferences(): Record<string, string> {
  const result: Record<string, string> = {}
  for (const key of SYNCED_KEYS) {
    const val = localStorage.getItem(key)
    if (val !== null) result[key] = val
  }
  return result
}

export function applyPreferences(data: Record<string, string>): void {
  updateLocalPreferences(data, [])
}

function updateLocalPreferences(data: Record<string, string>, removeKeys: string[]): void {
  const eventsToFire = new Set<string>()
  const changed = (key: string) => {
    const events = REFRESH_EVENTS[key]
    if (events) events.forEach((e) => eventsToFire.add(e))
  }
  for (const key of removeKeys) {
    if (!SYNCED_KEYS.includes(key) || localStorage.getItem(key) === null) continue
    localStorage.removeItem(key)
    changed(key)
  }
  for (const [key, value] of Object.entries(data)) {
    if (!SYNCED_KEYS.includes(key)) continue
    const current = localStorage.getItem(key)
    if (current !== value) {
      localStorage.setItem(key, value)
      changed(key)
    }
  }
  for (const event of eventsToFire) {
    window.dispatchEvent(new Event(event))
  }
}

export function computeHash(data: Record<string, string>): string {
  const entries = Object.entries(data).sort(([a], [b]) => a.localeCompare(b))
  let hash = 0
  const str = JSON.stringify(entries)
  for (let i = 0; i < str.length; i++) {
    hash = ((hash << 5) - hash + str.charCodeAt(i)) | 0
  }
  return hash.toString(36)
}

/** Only approved keys with string values ever leave or enter localStorage. */
function pickSynced(data: Record<string, unknown>): Record<string, string> {
  const result: Record<string, string> = {}
  for (const key of SYNCED_KEYS) {
    const val = data[key]
    if (typeof val === 'string') result[key] = val
  }
  return result
}

function toBlob(value: unknown): PreferenceBlob | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const { updatedAt, data } = value as Record<string, unknown>
  if (typeof updatedAt !== 'number' || !Number.isFinite(updatedAt)) return null
  if (!data || typeof data !== 'object' || Array.isArray(data)) return null
  return { updatedAt, data: pickSynced(data as Record<string, unknown>) }
}

/** Stable key for the signed-in account, or null when nobody (identifiable) is signed in. */
function currentOwner(): string | null {
  const user = getSession()?.user
  if (!user) return null
  if (user.id) return `id:${user.id}`
  if (user.email) return `email:${user.email}`
  return null
}

/**
 * Bearer headers for `owner` only. Returns null when that account is not signed in or has no
 * usable token (e.g. refresh failed); the shared cloud API key is never used for preferences.
 */
async function buildAuthHeaders(owner: string | null): Promise<Record<string, string> | null> {
  if (owner === null || currentOwner() !== owner) return null
  const token = await ensureValidToken()
  // The refresh may have logged out or switched accounts while we waited.
  if (!token || currentOwner() !== owner || getSession()?.accessToken !== token) return null
  return { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` }
}

function httpFailure(status: number): PreferenceSyncFailure {
  return status === 401 || status === 403
    ? { status: 'unauthorized', httpStatus: status }
    : { status: 'error', httpStatus: status }
}

// ── API calls ──────────────────────────────────────────────────

export async function fetchServerPreferences(owner = currentOwner()): Promise<PreferenceFetchResult> {
  const { serverUrl } = getCloudConfig()
  if (!serverUrl) return { status: 'not-configured' }
  const headers = await buildAuthHeaders(owner)
  if (!headers) return { status: 'signed-out' }
  let res: Response
  try {
    res = await fetch(buildUrl(serverUrl, '/api/preferences'), { method: 'GET', headers, cache: 'no-store' })
  } catch {
    return { status: 'offline' }
  }
  if (currentOwner() !== owner) return { status: 'signed-out' }
  if (res.status === 404) return { status: 'empty' }
  if (!res.ok) return httpFailure(res.status)
  let body: unknown
  try {
    body = await res.json()
  } catch {
    return { status: 'error', httpStatus: res.status }
  }
  const blob = toBlob(body)
  if (!blob) return { status: 'error', httpStatus: res.status }
  if (currentOwner() !== owner) return { status: 'signed-out' }
  return { status: 'ok', blob }
}

export async function pushPreferences(blob: PreferenceBlob, owner = currentOwner()): Promise<PreferencePushResult> {
  const { serverUrl } = getCloudConfig()
  if (!serverUrl) return { status: 'not-configured' }
  const headers = await buildAuthHeaders(owner)
  if (!headers) return { status: 'signed-out' }
  let res: Response
  try {
    res = await fetch(buildUrl(serverUrl, '/api/preferences'), {
      method: 'PUT',
      headers,
      body: JSON.stringify({ updatedAt: blob.updatedAt, data: pickSynced(blob.data) }),
    })
  } catch {
    return { status: 'offline' }
  }
  if (res.status === 409) return { status: 'stale' }
  if (!res.ok) return httpFailure(res.status)
  let updatedAt = blob.updatedAt
  try {
    const body = (await res.json()) as { updatedAt?: unknown }
    if (typeof body.updatedAt === 'number' && Number.isFinite(body.updatedAt)) updatedAt = body.updatedAt
  } catch {
    // Older servers answer { ok: true } only; the sent timestamp stands.
  }
  return { status: 'ok', updatedAt }
}

// ── Sync lifecycle ─────────────────────────────────────────────

/** State for one account's sync run. Replaced (never reused) on logout or account switch. */
interface SyncRun {
  owner: string
  initialSyncDone: boolean
  /** Server rejected the account's token; wait for an auth change before trying again. */
  paused: boolean
  /** A read or write is in flight. */
  busy: boolean
  lastPushedHash: string
  /** updatedAt of the newest server copy this run has seen or written. */
  serverUpdatedAt: number
}

let active: SyncRun | null = null
let pushTimer: ReturnType<typeof setTimeout> | null = null
let pollInterval: ReturnType<typeof setInterval> | null = null

const DEBOUNCE_MS = 2000
const POLL_MS = 5000

/** A run's results may only be used while it is the active run and its account is signed in. */
function isCurrent(run: SyncRun): boolean {
  return active === run && currentOwner() === run.owner
}

function schedulePush(run: SyncRun) {
  if (pushTimer) clearTimeout(pushTimer)
  pushTimer = setTimeout(() => {
    pushTimer = null
    void pushNow(run)
  }, DEBOUNCE_MS)
}

async function pushNow(run: SyncRun): Promise<void> {
  if (!isCurrent(run) || run.paused || !run.initialSyncDone) return
  if (run.busy) {
    schedulePush(run)
    return
  }
  const data = collectPreferences()
  const hash = computeHash(data)
  if (hash === run.lastPushedHash) return

  run.busy = true
  // Never send a timestamp older than the server copy this run is based on.
  const result = await pushPreferences({ updatedAt: Math.max(Date.now(), run.serverUpdatedAt + 1), data }, run.owner)
  run.busy = false
  if (!isCurrent(run)) return

  switch (result.status) {
    case 'ok':
      run.lastPushedHash = hash
      run.serverUpdatedAt = Math.max(run.serverUpdatedAt, result.updatedAt)
      break
    case 'stale':
      // Another device wrote a newer copy: adopt it before pushing anything else.
      run.initialSyncDone = false
      await initialSync(run)
      break
    case 'unauthorized':
      run.paused = true
      break
    default:
      // offline / server error / transient token trouble: the poll retries later.
      break
  }
}

function onStorageEvent(e: StorageEvent) {
  if (active && e.key && SYNCED_KEYS.includes(e.key)) {
    schedulePush(active)
  }
}

async function initialSync(run: SyncRun): Promise<void> {
  if (!isCurrent(run) || run.paused || run.busy) return
  run.busy = true
  const before = collectPreferences()
  const remote = await fetchServerPreferences(run.owner)
  run.busy = false
  // Logged out, switched account or restarted while the read was in flight: drop it.
  if (!isCurrent(run)) return

  if (remote.status === 'unauthorized') {
    run.paused = true
    return
  }
  // Without a confirmed server state nothing is pushed; the poll retries the read.
  if (remote.status !== 'ok' && remote.status !== 'empty') return

  const remoteData = remote.status === 'ok' ? remote.blob.data : {}
  const now = collectPreferences()
  // Keys edited locally while the read was in flight are newer than the server copy.
  const editedMeanwhile = new Set(SYNCED_KEYS.filter((key) => now[key] !== before[key]))
  const incoming: Record<string, string> = {}
  for (const [key, value] of Object.entries(remoteData)) {
    if (!editedMeanwhile.has(key)) incoming[key] = value
  }

  const previousOwner = localStorage.getItem(PREFS_OWNER_KEY)
  // Local preferences last synced for another account belong to that account: replace them
  // with this account's copy instead of merging (and later uploading) them here.
  const removeKeys =
    previousOwner !== null && previousOwner !== run.owner
      ? SYNCED_KEYS.filter((key) => !(key in remoteData) && !editedMeanwhile.has(key))
      : []
  // Server wins on first load: merge remote into local
  updateLocalPreferences(incoming, removeKeys)
  localStorage.setItem(PREFS_OWNER_KEY, run.owner)

  run.serverUpdatedAt =
    remote.status === 'ok' ? Math.max(run.serverUpdatedAt, remote.blob.updatedAt) : run.serverUpdatedAt
  run.lastPushedHash = computeHash(remoteData)
  run.initialSyncDone = true
  // Push current (merged) state to server if it differs from what the server holds
  await pushNow(run)
}

function tick(run: SyncRun) {
  if (!isCurrent(run) || run.paused || run.busy) return
  if (!run.initialSyncDone) {
    void initialSync(run)
    return
  }
  // Poll for local changes
  if (computeHash(collectPreferences()) !== run.lastPushedHash) {
    schedulePush(run)
  }
}

export function startSync() {
  stopSync()
  const owner = currentOwner()
  if (!isAuthenticated() || owner === null) return

  const run: SyncRun = {
    owner,
    initialSyncDone: false,
    paused: false,
    busy: false,
    lastPushedHash: '',
    serverUpdatedAt: 0,
  }
  active = run

  void initialSync(run)

  pollInterval = setInterval(() => tick(run), POLL_MS)

  // Cross-tab changes
  window.addEventListener('storage', onStorageEvent)
}

export function stopSync() {
  // Any request still in flight for the old run sees it is no longer active and is discarded.
  active = null
  if (pushTimer) {
    clearTimeout(pushTimer)
    pushTimer = null
  }
  if (pollInterval) {
    clearInterval(pollInterval)
    pollInterval = null
  }
  window.removeEventListener('storage', onStorageEvent)
}

// ── Auto-init ──────────────────────────────────────────────────

function onAuthChanged() {
  const owner = currentOwner()
  if (!isAuthenticated() || owner === null) {
    stopSync()
    return
  }
  // Same account (e.g. a token refresh): keep the run, but retry if the server had refused us.
  if (active && active.owner === owner) {
    if (active.paused) {
      active.paused = false
      if (active.initialSyncDone) schedulePush(active)
      else void initialSync(active)
    }
    return
  }
  startSync()
}

window.addEventListener('crossdraw:auth-changed', onAuthChanged)

// Start sync if already logged in when the module loads
if (isAuthenticated()) {
  startSync()
}
