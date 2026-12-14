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
 */
export function getShareUrl(slug: string, serverUrl?: string): string {
  const base = serverUrl ?? getCloudConfig().serverUrl
  return buildUrl(base, `/share/${slug}`)
}

/**
 * Fetch document data for an edit-permission share.
 * Returns the base64-encoded document and room ID for multiplayer.
 * Password-protected shares need `password` (sent as `?password=`, like the /view page).
 */
export async function fetchEditShareData(
  slug: string,
  config?: CloudConfig,
  password?: string,
): Promise<EditShareData> {
  const cfg = config ?? getCloudConfig()
  const query = password ? `?password=${encodeURIComponent(password)}` : ''
  const url = buildUrl(cfg.serverUrl, `/api/shares/${encodeURIComponent(slug)}/data${query}`)
  const res = await fetch(url, {
    method: 'GET',
    headers: buildAuthHeaders(cfg),
  })
  if (!res.ok) {
    throw new Error(await errorMessage(res, `Failed to fetch share data: ${res.status}`))
  }
  return (await res.json()) as EditShareData
}
