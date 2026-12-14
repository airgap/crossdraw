/**
 * Client-side library API for Crossdraw shared team libraries.
 *
 * Communicates with the Crossdraw server's /api/libraries endpoints
 * to publish, list, fetch, update, and delete shared libraries.
 * Any authenticated caller can read libraries; only the publisher can update or delete one.
 */

import { getCloudConfig, buildUrl, type CloudConfig } from '@/cloud/cloud-client'
import { buildAuthHeaders } from '@/cloud/share-client'
import type { SymbolDefinition, TextStyle, ColorStyle, EffectStyle } from '@/types'
import type { VariableCollection } from '@/variables/variable-types'

// ── Types ───────────────────────────────────────────────────────

/** Summary entry returned by list endpoint. */
export interface LibraryEntry {
  id: string
  name: string
  version: number
  symbolCount: number
  styleCount: number
  updatedAt: string
}

/** Full library data with all symbols, styles, and variables. */
export interface LibraryData {
  id: string
  name: string
  version: number
  symbols: SymbolDefinition[]
  textStyles: TextStyle[]
  colorStyles: ColorStyle[]
  effectStyles: EffectStyle[]
  variables: VariableCollection[]
}

/** Payload sent when publishing or updating a library. */
export interface LibraryPublishPayload {
  name: string
  symbols: SymbolDefinition[]
  textStyles: TextStyle[]
  colorStyles: ColorStyle[]
  effectStyles: EffectStyle[]
  variables: VariableCollection[]
}

// ── Request helpers ─────────────────────────────────────────────

/** Resolved config plus headers (API key, and the session token only for the configured server). */
function prepare(config: CloudConfig | undefined): { serverUrl: string; headers: Record<string, string> } {
  const cfg = config ?? getCloudConfig()
  return { serverUrl: cfg.serverUrl, headers: buildAuthHeaders(cfg, { 'Content-Type': 'application/json' }) }
}

function libraryPath(id: string): string {
  return `/api/libraries/${encodeURIComponent(id)}`
}

// ── API methods ─────────────────────────────────────────────────

/** List all available libraries (summary only). */
export async function listLibraries(config?: CloudConfig): Promise<LibraryEntry[]> {
  const { serverUrl, headers } = prepare(config)
  const res = await fetch(buildUrl(serverUrl, '/api/libraries'), { method: 'GET', headers })
  if (!res.ok) {
    throw new Error(`Failed to list libraries: ${res.status} ${res.statusText}`)
  }
  return (await res.json()) as LibraryEntry[]
}

/** Get the full library data by ID. */
export async function getLibrary(id: string, config?: CloudConfig): Promise<LibraryData> {
  const { serverUrl, headers } = prepare(config)
  const res = await fetch(buildUrl(serverUrl, libraryPath(id)), { method: 'GET', headers })
  if (!res.ok) {
    throw new Error(`Failed to get library: ${res.status} ${res.statusText}`)
  }
  return (await res.json()) as LibraryData
}

/** Publish a new library from the given payload. */
export async function publishLibrary(data: LibraryPublishPayload, config?: CloudConfig): Promise<LibraryEntry> {
  const { serverUrl, headers } = prepare(config)
  const res = await fetch(buildUrl(serverUrl, '/api/libraries'), {
    method: 'POST',
    headers,
    body: JSON.stringify(data),
  })
  if (!res.ok) {
    throw new Error(`Failed to publish library: ${res.status} ${res.statusText}`)
  }
  return (await res.json()) as LibraryEntry
}

/** Update an existing library (bumps its version). Only its publisher may do this (403 otherwise). */
export async function updateLibrary(
  id: string,
  data: LibraryPublishPayload,
  config?: CloudConfig,
): Promise<LibraryEntry> {
  const { serverUrl, headers } = prepare(config)
  const res = await fetch(buildUrl(serverUrl, libraryPath(id)), {
    method: 'PUT',
    headers,
    body: JSON.stringify(data),
  })
  if (!res.ok) {
    throw new Error(`Failed to update library: ${res.status} ${res.statusText}`)
  }
  return (await res.json()) as LibraryEntry
}

/** Delete a library by ID. Only its publisher may do this (403 otherwise). */
export async function deleteLibrary(id: string, config?: CloudConfig): Promise<void> {
  const { serverUrl, headers } = prepare(config)
  const res = await fetch(buildUrl(serverUrl, libraryPath(id)), { method: 'DELETE', headers })
  if (!res.ok) {
    throw new Error(`Failed to delete library: ${res.status} ${res.statusText}`)
  }
}
