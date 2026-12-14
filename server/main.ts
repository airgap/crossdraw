/**
 * Standalone web server for Crossdraw.
 *
 * Two modes:
 *   1. Standalone binary (bun build --compile) — serves from embedded dist/ assets
 *   2. Development (bun server/main.ts) — serves from filesystem dist/
 *
 * Usage:
 *   crossdraw-server              # serves on 0.0.0.0:3000
 *   crossdraw-server --port 8080  # custom port
 *   crossdraw-server --host 127.0.0.1 --port 9000
 */

import {
  readFileSync,
  existsSync,
  readdirSync,
  mkdirSync,
  writeFileSync,
  unlinkSync,
  renameSync,
  openSync,
  closeSync,
  fsyncSync,
} from 'fs'
import { join, extname, resolve } from 'path'
import { createHash } from 'crypto'
import { authenticateRequest } from './auth'

// ── CLI args ────────────────────────────────────────────────────

const args = process.argv.slice(2)
let port = 3000
let host = ''
let hostExplicit = false

for (let i = 0; i < args.length; i++) {
  if (args[i] === '--port' && args[i + 1]) {
    port = parseInt(args[i + 1]!, 10)
    i++
  } else if (args[i] === '--host' && args[i + 1]) {
    host = args[i + 1]!
    hostExplicit = true
    i++
  } else if (args[i] === '--help' || args[i] === '-h') {
    console.log(`Crossdraw Server v0.1.0

Usage:
  crossdraw-server [options]

Options:
  --port <number>   Port to listen on (default: 3000)
  --host <string>   Host to bind to (default: 127.0.0.1 without API key, 0.0.0.0 with)
  --help, -h        Show this help message

Standalone builds store files in ./data under the working directory.
`)
    process.exit(0)
  }
}

// Default host: localhost when no API key is set (dev mode), 0.0.0.0 otherwise
if (!hostExplicit) {
  host = process.env['CROSSDRAW_API_KEY'] ? '0.0.0.0' : '127.0.0.1'
}

// ── File cache ──────────────────────────────────────────────────

interface CachedFile {
  data: Buffer
  mime: string
  size: number
}

const MIME_TYPES: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.gif': 'image/gif',
  '.svg': 'image/svg+xml',
  '.ico': 'image/x-icon',
  '.webp': 'image/webp',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.ttf': 'font/ttf',
  '.otf': 'font/otf',
  '.wasm': 'application/wasm',
  '.map': 'application/json',
}

const fileCache = new Map<string, CachedFile>()

// Try embedded assets first (compiled binary mode)
let embedded = false
try {
  const { embeddedFiles } = await import('./dist-embed')
  for (const [path, file] of embeddedFiles) {
    fileCache.set(path, file)
  }
  embedded = true
} catch {
  // Fall back to filesystem
  const DIST_DIR = resolve(import.meta.dir, '..', 'dist')

  function scanDir(dir: string, prefix: string = '') {
    if (!existsSync(dir)) return
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const fullPath = join(dir, entry.name)
      const urlPath = prefix + '/' + entry.name
      if (entry.isDirectory()) {
        scanDir(fullPath, urlPath)
      } else {
        const ext = extname(entry.name)
        const mime = MIME_TYPES[ext] ?? 'application/octet-stream'
        const data = readFileSync(fullPath) as unknown as Buffer
        fileCache.set(urlPath, { data, mime, size: data.length })
      }
    }
  }

  scanDir(DIST_DIR)
}

// ── Cloud file storage ──────────────────────────────────────────

export interface CloudFileMetadata {
  id: string
  name: string
  size: number
  createdAt: string
  updatedAt: string
  checksum: string
  /**
   * Blob version, always equal to `checksum`. The bytes live in the immutable `files/<id>.<version>`,
   * so a PUT never touches the bytes the committed index points at. Absent only on entries in the
   * legacy layout (`files/<id>`): those written before versioned blobs, or by copy-legacy-file.
   */
  version?: string
  ownerId?: string
}

export interface FileIndex {
  files: CloudFileMetadata[]
}

// Bun's standalone modules live on a read-only virtual filesystem.
const DATA_DIR = embedded ? resolve('data') : resolve(import.meta.dir, '..', 'data')
const FILES_DIR = join(DATA_DIR, 'files')
const SHARES_DIR = join(DATA_DIR, 'shares')
const INDEX_PATH = join(DATA_DIR, 'index.json')
const SHARES_INDEX_PATH = join(DATA_DIR, 'shares-index.json')
const API_KEY = process.env['CROSSDRAW_API_KEY'] ?? ''

const LIBRARIES_DIR = join(DATA_DIR, 'libraries')
const LIBRARIES_INDEX_PATH = join(DATA_DIR, 'libraries-index.json')
const PREFS_DIR = join(DATA_DIR, 'preferences')

// Ensure data directories exist on startup
mkdirSync(FILES_DIR, { recursive: true })
mkdirSync(SHARES_DIR, { recursive: true })
mkdirSync(LIBRARIES_DIR, { recursive: true })
mkdirSync(PREFS_DIR, { recursive: true })

export function loadIndex(): FileIndex {
  if (!existsSync(INDEX_PATH)) {
    return { files: [] }
  }
  // Fail closed: treating a corrupt index as empty would let the next write wipe every entry.
  const parsed = JSON.parse(readFileSync(INDEX_PATH, 'utf-8')) as Partial<FileIndex> | null
  if (!parsed || !Array.isArray(parsed.files)) throw new Error(`Invalid file index: ${INDEX_PATH}`)
  return { files: parsed.files }
}

export function saveIndex(index: FileIndex): void {
  writeFileAtomic(INDEX_PATH, JSON.stringify(index, null, 2))
}

/** Write via temp file + fsync + rename so readers and crashes never see a half-written file. */
function writeFileAtomic(path: string, data: string | Uint8Array): void {
  const tmp = `${path}.${generateId()}.tmp`
  let created = false
  try {
    const fd = openSync(tmp, 'wx')
    created = true
    try {
      writeFileSync(fd, data)
      fsyncSync(fd)
    } finally {
      closeSync(fd)
    }
    renameSync(tmp, path)
  } catch (err) {
    if (created) discardAfterFailure(tmp, err)
    throw err
  }
}

function fsyncDir(dir: string): void {
  const fd = openSync(dir, 'r')
  try {
    fsyncSync(fd)
  } finally {
    closeSync(fd)
  }
}

/** Removes a file that a failed write created. Never hides `failure`: a cleanup error is thrown alongside it. */
function discardAfterFailure(path: string, failure: unknown): void {
  try {
    unlinkSync(path)
  } catch (cleanupErr) {
    if ((cleanupErr as NodeJS.ErrnoException).code === 'ENOENT') return
    throw new AggregateError([failure, cleanupErr], 'Write failed and its partial output could not be removed')
  }
}

// ── Cloud file blobs ──
//
// Bytes are immutable per version: `files/<id>.<checksum>`. A write makes the new version durable
// first, then atomically replaces index.json; that rename is the only switch. A crash or failed
// index save before it leaves the previous entry and its untouched bytes in place, so the ETag
// (= checksum) always describes the bytes served. Entries without a `version` field keep the
// legacy layout `files/<id>`, which is also what the offline copy-legacy-file tool writes.

/** Same formats the /api/files/:id route accepts and computeChecksum produces; neither contains '.'. */
const FILE_ID_RE = /^[a-z0-9-]+$/
const CHECKSUM_RE = /^[0-9a-f]{16}$/

/** '.' is outside the id charset, so a versioned name never collides with a legacy `files/<id>` blob. */
function versionedBlobPath(id: string, version: string): string {
  return join(FILES_DIR, `${id}.${version}`)
}

/**
 * Where an entry's bytes live, or null when its metadata cannot be trusted. Only an entry with no
 * `version` field at all falls back to the legacy `files/<id>`; a present but malformed version
 * (null, blank, not the checksum, ...) fails closed instead of guessing.
 */
function blobPathOf(entry: CloudFileMetadata): string | null {
  if (typeof entry.id !== 'string' || !FILE_ID_RE.test(entry.id)) return null
  if (!('version' in entry)) return join(FILES_DIR, entry.id)
  const version: unknown = entry.version
  return typeof version === 'string' && CHECKSUM_RE.test(version) && version === entry.checksum
    ? versionedBlobPath(entry.id, version)
    : null
}

/**
 * Makes `data` durable at `blobPath`, then commits `nextIndex`. Until the index rename lands, every
 * reader still gets the previous entry and its blob. On any failure a blob written here is removed
 * (unless the previous entry points at that same path) and the error is rethrown.
 */
function commitBlobAndIndex(
  blobPath: string,
  data: Uint8Array,
  nextIndex: FileIndex,
  previousBlob: string | null,
): void {
  // Re-saving identical content maps to the same version: if those exact bytes are there, keep them.
  const writes = !(existsSync(blobPath) && readFileSync(blobPath).equals(data))
  try {
    if (writes) {
      writeFileAtomic(blobPath, data)
      fsyncDir(FILES_DIR)
    }
    saveIndex(nextIndex)
  } catch (err) {
    if (writes && blobPath !== previousBlob) discardAfterFailure(blobPath, err)
    throw err
  }
}

/**
 * Post-commit cleanup of a blob the index no longer references. The write already succeeded, so a
 * failure here only leaves an unreachable orphan: it is reported, not turned into an error response.
 */
function removeSupersededBlob(path: string): void {
  try {
    unlinkSync(path)
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== 'ENOENT') {
      console.error(`Could not remove superseded cloud file blob ${path}:`, err)
    }
  }
}

export function addFileEntry(index: FileIndex, entry: CloudFileMetadata): FileIndex {
  return { files: [...index.files, entry] }
}

export function updateFileEntry(index: FileIndex, id: string, updates: Partial<CloudFileMetadata>): FileIndex {
  return {
    files: index.files.map((f) => (f.id === id ? { ...f, ...updates } : f)),
  }
}

export function removeFileEntry(index: FileIndex, id: string): FileIndex {
  return { files: index.files.filter((f) => f.id !== id) }
}

function generateId(): string {
  return crypto.randomUUID()
}

// ── Share link storage ───────────────────────────────────────────

export interface ShareMetadata {
  slug: string
  name: string
  passwordHash: string | null
  expiresAt: string | null
  viewCount: number
  createdAt: string
  /** 'view' (default) or 'edit' — edit shares create a collab room */
  permission?: 'view' | 'edit'
  /** Room ID for multiplayer collaboration (set when permission='edit') */
  roomId?: string
  /** JWT subject that created the share; absent = legacy API-key/dev scope. Never sent to clients. */
  ownerId?: string
}

export interface ShareIndex {
  shares: ShareMetadata[]
}

export function generateSlug(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(12))
  let slug = ''
  for (const b of bytes) {
    slug += b.toString(36)
  }
  return slug.slice(0, 16)
}

export async function hashPassword(password: string): Promise<string> {
  return Bun.password.hash(password)
}

export async function verifyPassword(password: string, hash: string): Promise<boolean> {
  return Bun.password.verify(password, hash)
}

export function loadShareIndex(): ShareIndex {
  if (!existsSync(SHARES_INDEX_PATH)) {
    return { shares: [] }
  }
  // Fail closed: treating a corrupt index as empty would let the next write wipe every share.
  const parsed = JSON.parse(readFileSync(SHARES_INDEX_PATH, 'utf-8')) as Partial<ShareIndex> | null
  if (!parsed || !Array.isArray(parsed.shares)) throw new Error(`Invalid share index: ${SHARES_INDEX_PATH}`)
  return { shares: parsed.shares }
}

export function saveShareIndex(index: ShareIndex): void {
  writeFileAtomic(SHARES_INDEX_PATH, JSON.stringify(index, null, 2))
}

export function isShareExpired(share: ShareMetadata): boolean {
  if (!share.expiresAt) return false
  return new Date(share.expiresAt).getTime() < Date.now()
}

// ── Library storage ─────────────────────────────────────────────

export interface LibraryMetadata {
  id: string
  name: string
  version: number
  symbolCount: number
  styleCount: number
  createdAt: string
  updatedAt: string
  /** JWT subject that published it; absent = legacy API-key/dev scope. Never sent to clients. */
  ownerId?: string
}

export interface LibraryIndex {
  libraries: LibraryMetadata[]
}

export function loadLibraryIndex(): LibraryIndex {
  if (!existsSync(LIBRARIES_INDEX_PATH)) {
    return { libraries: [] }
  }
  // Fail closed, as for the file and share indexes.
  const parsed = JSON.parse(readFileSync(LIBRARIES_INDEX_PATH, 'utf-8')) as Partial<LibraryIndex> | null
  if (!parsed || !Array.isArray(parsed.libraries)) throw new Error(`Invalid library index: ${LIBRARIES_INDEX_PATH}`)
  return { libraries: parsed.libraries }
}

export function saveLibraryIndex(index: LibraryIndex): void {
  writeFileAtomic(LIBRARIES_INDEX_PATH, JSON.stringify(index, null, 2))
}

function computeChecksum(data: Uint8Array): string {
  return createHash('sha256').update(data).digest('hex').slice(0, 16)
}

// ── CORS origin allowlist ─────────────────────────────────────────
const ALLOWED_ORIGINS: string[] = process.env['CROSSDRAW_ALLOWED_ORIGINS']
  ? process.env['CROSSDRAW_ALLOWED_ORIGINS']
      .split(',')
      .map((o) => o.trim())
      .filter(Boolean)
  : []

function getAllowedOrigin(req: Request): string {
  // Dev mode (no API key): allow everything
  if (!API_KEY) return '*'
  // If an explicit allowlist is configured, check the request Origin
  const origin = req.headers.get('Origin') ?? ''
  if (ALLOWED_ORIGINS.length > 0) {
    return ALLOWED_ORIGINS.includes(origin) ? origin : ALLOWED_ORIGINS[0]!
  }
  // API key set but no allowlist: deny cross-origin by default
  return ''
}

/** Legacy API key auth check — still used as fallback. */
function checkAuth(req: Request): boolean {
  if (!API_KEY) return true // No auth required in dev mode
  const header = req.headers.get('X-API-Key')
  if (header === API_KEY) return true
  // Also accept Bearer JWT tokens (validated elsewhere, but allow through if present)
  const auth = req.headers.get('Authorization')
  if (auth?.startsWith('Bearer ')) return true
  return false
}

function jsonResponse(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { 'Content-Type': 'application/json; charset=utf-8' },
  })
}

function errorResponse(message: string, status: number): Response {
  return jsonResponse({ error: message }, status)
}

/** Add CORS headers to any response based on the incoming request. */
function withCors(res: Response, req: Request): Response {
  const origin = getAllowedOrigin(req)
  if (origin) {
    res.headers.set('Access-Control-Allow-Origin', origin)
    res.headers.set('Access-Control-Expose-Headers', 'ETag')
    // Every /api response passes through here exactly once (including preflights).
    if (origin !== '*') res.headers.set('Vary', 'Origin')
  }
  return res
}

function corsHeaders(req: Request): Record<string, string> {
  const headers: Record<string, string> = {
    'Access-Control-Allow-Methods': 'GET, POST, PUT, DELETE, OPTIONS',
    'Access-Control-Allow-Headers': 'Content-Type, X-API-Key, Authorization, X-File-Name, If-Match',
  }
  const origin = getAllowedOrigin(req)
  if (origin) headers['Access-Control-Allow-Origin'] = origin
  return headers
}

// ── Cloud file access control ───────────────────────────────────
//
// A JWT identity owns the files it uploads (ownerId = JWT subject) and sees nothing else.
// The legacy API key and anonymous dev mode keep one shared workspace made of ownerless
// files; JWTs can never reach it. Files of other owners answer 404, never 403, so ids
// do not reveal that a file exists.

/** ownerId null = legacy shared workspace. */
interface FileScope {
  ownerId: string | null
}

async function resolveFileScope(req: Request): Promise<FileScope | null> {
  const result = await authenticateRequest(req)
  if (!result.authenticated) return null
  const userId: unknown = result.user.id
  // authenticateRequest validates a Bearer token whenever one is sent, ahead of the API key,
  // so a Bearer header here means the identity is a verified JWT subject.
  if (req.headers.get('Authorization')?.startsWith('Bearer ')) {
    // A blank subject could never own anything: entryOwner treats a blank ownerId as malformed.
    return typeof userId === 'string' && userId.trim() !== '' ? { ownerId: userId } : null
  }
  if (userId === '__api-key__' || userId === '__anonymous__') return { ownerId: null }
  return null
}

/**
 * null = legacy shared workspace, which ONLY an entry with no ownerId field at all belongs to.
 * undefined = malformed ownerId (null, '', blank, non-string): matches no scope, so it is visible to
 * nobody rather than falling into the legacy workspace.
 */
function entryOwner(entry: { ownerId?: unknown }): string | null | undefined {
  if (!('ownerId' in entry)) return null
  const owner: unknown = entry.ownerId
  return typeof owner === 'string' && owner.trim() !== '' ? owner : undefined
}

function findVisibleEntry(index: FileIndex, id: string, scope: FileScope): CloudFileMetadata | undefined {
  return index.files.find((f) => f.id === id && entryOwner(f) === scope.ownerId)
}

/** Response body for clients: an explicit allowlist, so ownerId stays server-side. */
function toPublicEntry(e: CloudFileMetadata): Omit<CloudFileMetadata, 'ownerId'> {
  return { id: e.id, name: e.name, size: e.size, createdAt: e.createdAt, updatedAt: e.updatedAt, checksum: e.checksum }
}

function quoteETag(checksum: string): string {
  return `"${checksum}"`
}

function withETag(res: Response, entry: CloudFileMetadata): Response {
  res.headers.set('ETag', quoteETag(entry.checksum))
  return res
}

/** If-Match absent = unconditional; otherwise `*` or an exact (strong) match on the current checksum. */
function ifMatchSatisfied(req: Request, entry: CloudFileMetadata): boolean {
  const header = req.headers.get('If-Match')
  if (header === null) return true
  const current = quoteETag(entry.checksum)
  return header.split(',').some((tag) => {
    const t = tag.trim()
    return t === '*' || t === current
  })
}

/** The entry a PUT/DELETE may modify, or the error response that refuses it. */
function writableEntry(index: FileIndex, id: string, scope: FileScope, req: Request): CloudFileMetadata | Response {
  const entry = findVisibleEntry(index, id, scope)
  if (!entry) return errorResponse('File not found', 404)
  if (!ifMatchSatisfied(req, entry)) return errorResponse('File was modified (If-Match failed)', 412)
  return entry
}

/**
 * /api/files routes; returns null for paths/methods it does not handle.
 *
 * Concurrency: every index read-check-write below runs synchronously after the last `await`
 * (auth, request body), so on Bun's single-threaded loop no other request can change the
 * index between the ownership/If-Match check and the save.
 */
async function handleFilesRequest(req: Request, pathname: string): Promise<Response | null> {
  const idMatch = pathname.match(/^\/api\/files\/([a-z0-9-]+)(\/meta)?$/)
  if (pathname !== '/api/files' && !idMatch) return null

  const scope = await resolveFileScope(req)
  if (!scope) return errorResponse('Unauthorized', 401)

  if (!idMatch) {
    // GET /api/files — list the caller's files only
    if (req.method === 'GET') {
      const visible = loadIndex().files.filter((f) => entryOwner(f) === scope.ownerId)
      return jsonResponse(visible.map(toPublicEntry))
    }

    // POST /api/files — upload a file owned by the caller
    if (req.method === 'POST') {
      const contentType = req.headers.get('Content-Type') ?? ''
      let fileData: Uint8Array
      let fileName: string
      if (contentType.includes('multipart/form-data')) {
        const formData = await req.formData()
        const file = formData.get('file')
        if (!file || !(file instanceof File)) {
          return errorResponse('Missing "file" field in form data', 400)
        }
        fileData = new Uint8Array(await file.arrayBuffer())
        fileName = formData.get('name')?.toString() ?? file.name ?? 'Untitled.crow'
      } else {
        fileData = new Uint8Array(await req.arrayBuffer())
        fileName = req.headers.get('X-File-Name') ?? 'Untitled.crow'
      }

      // Load first: a corrupt index must refuse the upload before any bytes are written.
      const index = loadIndex()
      const now = new Date().toISOString()
      const checksum = computeChecksum(fileData)
      const entry: CloudFileMetadata = {
        id: generateId(),
        name: fileName,
        size: fileData.length,
        createdAt: now,
        updatedAt: now,
        checksum,
        version: checksum,
        ...(scope.ownerId === null ? {} : { ownerId: scope.ownerId }),
      }
      commitBlobAndIndex(versionedBlobPath(entry.id, checksum), fileData, addFileEntry(index, entry), null)
      return withETag(jsonResponse(toPublicEntry(entry), 201), entry)
    }
    return null
  }

  const id = idMatch[1]!

  // GET /api/files/:id/meta — metadata only
  if (idMatch[2]) {
    if (req.method !== 'GET') return null
    const entry = findVisibleEntry(loadIndex(), id, scope)
    if (!entry) return errorResponse('File not found', 404)
    return jsonResponse(toPublicEntry(entry))
  }

  // GET /api/files/:id — download; ETag is the checksum of the index entry read with the data
  if (req.method === 'GET') {
    const entry = findVisibleEntry(loadIndex(), id, scope)
    if (!entry) return errorResponse('File not found', 404)
    const filePath = blobPathOf(entry)
    if (filePath === null) return errorResponse('File metadata is corrupt', 500)
    if (!existsSync(filePath)) return errorResponse('File data missing', 404)
    const data = readFileSync(filePath)
    // Never serve bytes under an ETag they do not have (e.g. a legacy blob that was overwritten
    // before its index save failed).
    if (data.length !== entry.size || computeChecksum(data) !== entry.checksum) {
      return errorResponse('File data does not match its checksum', 500)
    }
    return new Response(data, {
      headers: {
        'Content-Type': 'application/octet-stream',
        'Content-Length': String(data.length),
        'Content-Disposition': `attachment; filename*=UTF-8''${encodeURIComponent(entry.name.replace(/["\\r\\n]/g, '_'))}`,
        ETag: quoteETag(entry.checksum),
      },
    })
  }

  // PUT /api/files/:id — replace contents (optionally conditional on If-Match)
  if (req.method === 'PUT') {
    // Early refusal so a foreign/stale write does not get its body buffered.
    const precheck = writableEntry(loadIndex(), id, scope, req)
    if (precheck instanceof Response) return precheck

    const fileData = new Uint8Array(await req.arrayBuffer())

    // Re-read: the file may have been changed or deleted while the body was arriving.
    const index = loadIndex()
    const entry = writableEntry(index, id, scope, req)
    if (entry instanceof Response) return entry

    const checksum = computeChecksum(fileData)
    const updated: CloudFileMetadata = {
      ...entry,
      name: req.headers.get('X-File-Name') ?? entry.name,
      size: fileData.length,
      updatedAt: new Date().toISOString(),
      checksum,
      version: checksum,
    }
    const previousBlob = blobPathOf(entry)
    const blob = versionedBlobPath(id, checksum)
    commitBlobAndIndex(blob, fileData, updateFileEntry(index, id, updated), previousBlob)
    // Committed. A malformed previous entry has no trustworthy blob path, so nothing is removed for it.
    if (previousBlob !== null && previousBlob !== blob) removeSupersededBlob(previousBlob)
    return withETag(jsonResponse(toPublicEntry(updated)), updated)
  }

  // DELETE /api/files/:id (optionally conditional on If-Match)
  if (req.method === 'DELETE') {
    const index = loadIndex()
    const entry = writableEntry(index, id, scope, req)
    if (entry instanceof Response) return entry
    const filePath = blobPathOf(entry)
    // Index first: a crash afterwards leaves an orphaned blob, never an entry without data.
    saveIndex(removeFileEntry(index, id))
    if (filePath !== null && existsSync(filePath)) unlinkSync(filePath)
    return new Response(null, { status: 204, headers: corsHeaders(req) })
  }

  return null
}

// ── Share & library access control ──────────────────────────────
//
// Same principals as cloud files (resolveFileScope → authenticateRequest): a verified JWT
// subject owns the shares and libraries it creates; the legacy API key and anonymous dev mode
// act as one ownerless scope, as before. checkAuth alone is not enough here: it lets any
// Bearer header through unvalidated.
//
// Shares: only the owning scope lists or deletes a share (others get 404). Any authenticated
// caller holding a slug may open it, subject to its password and expiry.
// Libraries: any authenticated caller may read; only the owning scope may update or delete.
// Responses use explicit allowlists, so ownerId and passwordHash never leave the server.

const MAX_NAME_LENGTH = 256
const MAX_PASSWORD_LENGTH = 1024
const BASE64_RE = /^[A-Za-z0-9+/]*={0,2}$/
const LIBRARY_LISTS = ['symbols', 'textStyles', 'colorStyles', 'effectStyles', 'variables'] as const
type LibraryLists = Record<(typeof LIBRARY_LISTS)[number], unknown[]>

function ownerField(scope: FileScope): { ownerId?: string } {
  return scope.ownerId === null ? {} : { ownerId: scope.ownerId }
}

async function readJsonObject(req: Request): Promise<Record<string, unknown> | null> {
  try {
    const body: unknown = await req.json()
    return body !== null && typeof body === 'object' && !Array.isArray(body) ? (body as Record<string, unknown>) : null
  } catch {
    return null
  }
}

function toPublicShare(s: ShareMetadata) {
  return {
    slug: s.slug,
    name: s.name,
    viewCount: s.viewCount,
    createdAt: s.createdAt,
    expiresAt: s.expiresAt,
    hasPassword: Boolean(s.passwordHash),
    permission: s.permission ?? 'view',
    roomId: s.roomId ?? null,
  }
}

function toPublicLibrary(l: LibraryMetadata) {
  return {
    id: l.id,
    name: l.name,
    version: l.version,
    symbolCount: l.symbolCount,
    styleCount: l.styleCount,
    createdAt: l.createdAt,
    updatedAt: l.updatedAt,
  }
}

/** The five library lists; a missing list counts as [] only when `allowMissing`. Null = invalid. */
function parseLibraryLists(body: Record<string, unknown>, allowMissing: boolean): LibraryLists | null {
  const lists = {} as LibraryLists
  for (const key of LIBRARY_LISTS) {
    const value = body[key]
    if (Array.isArray(value)) lists[key] = value
    else if (value === undefined && allowMissing) lists[key] = []
    else return null
  }
  return lists
}

function isLibraryName(value: unknown): value is string {
  return typeof value === 'string' && value.trim() !== '' && value.length <= MAX_NAME_LENGTH
}

/** Writes library data, then returns the index metadata it implies. */
function writeLibrary(id: string, name: string, version: number, lists: LibraryLists) {
  writeFileAtomic(join(LIBRARIES_DIR, `${id}.json`), JSON.stringify({ id, name, version, ...lists }, null, 2))
  return {
    name,
    version,
    symbolCount: lists.symbols.length,
    styleCount: lists.textStyles.length + lists.colorStyles.length + lists.effectStyles.length,
    updatedAt: new Date().toISOString(),
  }
}

/** /api/shares and /api/libraries routes; returns null for paths/methods it does not handle. */
async function handleSharingRequest(req: Request, pathname: string): Promise<Response | null> {
  const isLibrary = pathname === '/api/libraries' || pathname.startsWith('/api/libraries/')
  const isShare = pathname === '/api/shares' || pathname.startsWith('/api/shares/')
  if (!isLibrary && !isShare) return null

  const scope = await resolveFileScope(req)
  if (!scope) return errorResponse('Unauthorized', 401)
  return isLibrary ? handleLibraryRoutes(req, pathname, scope) : handleShareRoutes(req, pathname, scope)
}

async function handleLibraryRoutes(req: Request, pathname: string, scope: FileScope): Promise<Response | null> {
  if (pathname === '/api/libraries') {
    // GET /api/libraries — team libraries are readable by every authenticated caller
    if (req.method === 'GET') return jsonResponse(loadLibraryIndex().libraries.map(toPublicLibrary))

    // POST /api/libraries — publish a new library owned by the caller
    if (req.method === 'POST') {
      const body = await readJsonObject(req)
      const name = body?.['name']
      if (!body || !isLibraryName(name)) return errorResponse('Missing or invalid library name', 400)
      const lists = parseLibraryLists(body, true)
      if (!lists) return errorResponse('Library symbols, styles and variables must be arrays', 400)

      const id = generateId()
      const written = writeLibrary(id, name, 1, lists)
      const meta: LibraryMetadata = { id, ...written, createdAt: written.updatedAt, ...ownerField(scope) }
      const index = loadLibraryIndex()
      index.libraries.push(meta)
      saveLibraryIndex(index)
      return jsonResponse(toPublicLibrary(meta), 201)
    }
    return null
  }

  const libMatch = pathname.match(/^\/api\/libraries\/([a-z0-9-]+)$/)
  if (!libMatch) return null
  const id = libMatch[1]!
  const libPath = join(LIBRARIES_DIR, `${id}.json`)

  // GET /api/libraries/:id — full library data (the data file never holds ownerId)
  if (req.method === 'GET') {
    if (!loadLibraryIndex().libraries.some((l) => l.id === id)) return errorResponse('Library not found', 404)
    if (!existsSync(libPath)) return errorResponse('Library data missing', 404)
    return jsonResponse(JSON.parse(readFileSync(libPath, 'utf-8')))
  }

  if (req.method !== 'PUT' && req.method !== 'DELETE') return null

  const ownedEntry = (index: LibraryIndex): LibraryMetadata | Response => {
    const meta = index.libraries.find((l) => l.id === id)
    if (!meta) return errorResponse('Library not found', 404)
    if (entryOwner(meta) !== scope.ownerId) return errorResponse('Only the library owner can change it', 403)
    return meta
  }

  // DELETE /api/libraries/:id — owner only. Index first: a crash leaves an orphan blob, not a dangling entry.
  if (req.method === 'DELETE') {
    const index = loadLibraryIndex()
    const meta = ownedEntry(index)
    if (meta instanceof Response) return meta
    index.libraries = index.libraries.filter((l) => l.id !== id)
    saveLibraryIndex(index)
    if (existsSync(libPath)) unlinkSync(libPath)
    return new Response(null, { status: 204, headers: corsHeaders(req) })
  }

  // PUT /api/libraries/:id — owner only; replaces contents and bumps the version.
  // Refuse before buffering the body, then re-check: it may have changed during the await.
  const precheck = ownedEntry(loadLibraryIndex())
  if (precheck instanceof Response) return precheck
  const body = await readJsonObject(req)
  const name = body?.['name']
  const lists = body && parseLibraryLists(body, false)
  if (!lists || (name !== undefined && !isLibraryName(name))) {
    // Every list is required, so a partial body can never silently empty a library.
    return errorResponse('Invalid library payload: name and all symbol/style/variable arrays are required', 400)
  }
  const index = loadLibraryIndex()
  const meta = ownedEntry(index)
  if (meta instanceof Response) return meta
  Object.assign(meta, writeLibrary(id, typeof name === 'string' ? name : meta.name, meta.version + 1, lists))
  saveLibraryIndex(index)
  return jsonResponse(toPublicLibrary(meta))
}

async function handleShareRoutes(req: Request, pathname: string, scope: FileScope): Promise<Response | null> {
  if (pathname === '/api/shares') {
    // GET /api/shares — the caller's own live shares only
    if (req.method === 'GET') {
      const own = loadShareIndex().shares.filter((s) => entryOwner(s) === scope.ownerId && !isShareExpired(s))
      return jsonResponse(own.map(toPublicShare))
    }
    if (req.method === 'POST') return createShare(req, scope)
    return null
  }

  const shareDataMatch = pathname.match(/^\/api\/shares\/([a-z0-9]+)\/data$/)
  const shareViewMatch = pathname.match(/^\/api\/shares\/([a-z0-9]+)\/view$/)
  const shareMatch = pathname.match(/^\/api\/shares\/([a-z0-9]+)$/)

  // GET /api/shares/:slug/data — raw document data for edit shares (same password rule as /view)
  if (shareDataMatch && req.method === 'GET') {
    const slug = shareDataMatch[1]!
    const share = loadShareIndex().shares.find((s) => s.slug === slug)
    if (!share) return errorResponse('Share not found', 404)
    if (isShareExpired(share)) return errorResponse('Share has expired', 410)
    if ((share.permission ?? 'view') !== 'edit') {
      return errorResponse('This share does not allow editing', 403)
    }
    if (share.passwordHash) {
      const provided = new URL(req.url).searchParams.get('password')
      if (!provided) return errorResponse('Password required', 403)
      if (!(await verifyPassword(provided, share.passwordHash))) return errorResponse('Incorrect password', 403)
    }

    const shareFilePath = join(SHARES_DIR, slug)
    if (!existsSync(shareFilePath)) return errorResponse('Share data missing', 404)
    return jsonResponse({
      documentData: readFileSync(shareFilePath, 'utf-8'),
      name: share.name,
      roomId: share.roomId,
      permission: share.permission,
    })
  }

  // GET /api/shares/:slug/view — returns HTML page with embedded prototype player
  if (shareViewMatch && req.method === 'GET') {
    const slug = shareViewMatch[1]!
    const share = loadShareIndex().shares.find((s) => s.slug === slug)
    if (!share) return errorResponse('Share not found', 404)
    if (isShareExpired(share)) return errorResponse('Share has expired', 410)

    if (share.passwordHash) {
      const providedPassword = new URL(req.url).searchParams.get('password')
      if (!providedPassword) {
        return new Response(generatePasswordPage(slug, share.name), {
          headers: { 'Content-Type': 'text/html; charset=utf-8' },
        })
      }
      if (!(await verifyPassword(providedPassword, share.passwordHash))) {
        return new Response(generatePasswordPage(slug, share.name, true), {
          status: 403,
          headers: { 'Content-Type': 'text/html; charset=utf-8' },
        })
      }
    }

    const shareFilePath = join(SHARES_DIR, slug)
    if (!existsSync(shareFilePath)) return errorResponse('Share data missing', 404)
    const documentBase64 = readFileSync(shareFilePath, 'utf-8')

    // Count the view on a fresh index: saving the one read before the await could drop
    // shares created or deleted in the meantime.
    const index = loadShareIndex()
    const current = index.shares.find((s) => s.slug === slug)
    if (current) {
      current.viewCount = (current.viewCount ?? 0) + 1
      saveShareIndex(index)
    }

    return new Response(generateShareViewerPage(share.name, documentBase64), {
      headers: { 'Content-Type': 'text/html; charset=utf-8' },
    })
  }

  if (!shareMatch) return null
  const slug = shareMatch[1]!

  // GET /api/shares/:slug — share metadata for link holders
  if (req.method === 'GET') {
    const share = loadShareIndex().shares.find((s) => s.slug === slug)
    if (!share) return errorResponse('Share not found', 404)
    return jsonResponse(toPublicShare(share))
  }

  // DELETE /api/shares/:slug — owner only; other owners' shares answer 404
  if (req.method === 'DELETE') {
    const index = loadShareIndex()
    const share = index.shares.find((s) => s.slug === slug && entryOwner(s) === scope.ownerId)
    if (!share) {
      return errorResponse('Share not found', 404)
    }
    index.shares = index.shares.filter((s) => s.slug !== slug)
    saveShareIndex(index)
    if (share.roomId) closeShareRoom(share.roomId, 'revoked')
    const shareFilePath = join(SHARES_DIR, slug)
    if (existsSync(shareFilePath)) unlinkSync(shareFilePath)
    return new Response(null, { status: 204, headers: corsHeaders(req) })
  }

  return null
}

/** POST /api/shares — validate everything before writing; the new share is owned by the caller. */
async function createShare(req: Request, scope: FileScope): Promise<Response> {
  const body = await readJsonObject(req)
  if (!body) return errorResponse('Invalid JSON body', 400)
  const { documentData, password, expiresAt, name, permission } = body

  if (
    typeof documentData !== 'string' ||
    documentData === '' ||
    documentData.length % 4 !== 0 ||
    !BASE64_RE.test(documentData)
  ) {
    return errorResponse('Missing or invalid documentData (base64)', 400)
  }
  if (name !== undefined && (typeof name !== 'string' || name.length > MAX_NAME_LENGTH)) {
    return errorResponse('Invalid name', 400)
  }
  if (password !== undefined && (typeof password !== 'string' || password.length > MAX_PASSWORD_LENGTH)) {
    return errorResponse('Invalid password', 400)
  }
  if (permission !== undefined && permission !== 'view' && permission !== 'edit') {
    return errorResponse('permission must be "view" or "edit"', 400)
  }
  let expiry: string | null = null
  if (expiresAt !== undefined && expiresAt !== null && expiresAt !== '') {
    const time = typeof expiresAt === 'string' ? new Date(expiresAt).getTime() : NaN
    if (isNaN(time)) return errorResponse('Invalid expiresAt date', 400)
    if (time <= Date.now()) return errorResponse('expiresAt must be in the future', 400)
    expiry = new Date(time).toISOString()
  }

  const passwordHash = typeof password === 'string' && password !== '' ? await hashPassword(password) : null
  const slug = generateSlug()
  const perm = permission === 'edit' ? 'edit' : 'view'
  const roomId = perm === 'edit' ? `share-${slug}` : undefined
  const meta: ShareMetadata = {
    slug,
    name: typeof name === 'string' && name.trim() !== '' ? name : 'Untitled',
    passwordHash,
    expiresAt: expiry,
    viewCount: 0,
    createdAt: new Date().toISOString(),
    permission: perm,
    roomId,
    ...ownerField(scope),
  }

  writeFileAtomic(join(SHARES_DIR, slug), documentData)
  const index = loadShareIndex()
  index.shares.push(meta)
  saveShareIndex(index)
  return jsonResponse({ slug, url: `/share/${slug}`, permission: perm, roomId }, 201)
}

async function handleApiRequest(req: Request, pathname: string): Promise<Response> {
  // CORS preflight
  if (req.method === 'OPTIONS') {
    return new Response(null, { status: 204, headers: corsHeaders(req) })
  }

  // Auth check
  if (!checkAuth(req)) {
    return errorResponse('Unauthorized', 401)
  }

  // ── Cloud file endpoints (owner-scoped) ──────────────────────
  const fileRes = await handleFilesRequest(req, pathname)
  if (fileRes) {
    // Responses are per-identity; never let a shared cache serve them to someone else.
    fileRes.headers.set('Cache-Control', 'no-store')
    return fileRes
  }

  // ── Share & library endpoints (authenticated, owner-scoped writes) ──
  const sharingRes = await handleSharingRequest(req, pathname)
  if (sharingRes) {
    sharingRes.headers.set('Cache-Control', 'no-store')
    return sharingRes
  }

  // ── Preferences (cloud sync, one blob per signed-in account) ──

  if (pathname === '/api/preferences') {
    const prefsRes = await handlePreferencesRequest(req)
    prefsRes.headers.set('Cache-Control', 'no-store')
    return prefsRes
  }

  return errorResponse('Not found', 404)
}

interface StoredPreferences {
  updatedAt: number
  data: Record<string, string>
}

/**
 * Per-account preferences file. Plain ids keep their existing `<id>.json` name; anything that
 * is not a simple file name (path separators, dots, reserved `__…__` ids, odd characters) is
 * hashed, with a `~` prefix no plain id can produce, so no id can escape or collide in PREFS_DIR.
 */
function preferencesPath(ownerId: string): string {
  const name = /^[A-Za-z0-9][A-Za-z0-9._@-]{0,127}$/.test(ownerId)
    ? ownerId
    : `~${createHash('sha256').update(ownerId).digest('hex')}`
  return join(PREFS_DIR, `${name}.json`)
}

/**
 * Validates a preferences blob. Strict mode (client PUTs) rejects any non-string value;
 * lenient mode (files already on disk) drops them instead.
 */
function parsePreferences(value: unknown, strict: boolean): StoredPreferences | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const { updatedAt, data } = value as Record<string, unknown>
  if (typeof updatedAt !== 'number' || !Number.isFinite(updatedAt) || updatedAt < 0) return null
  if (!data || typeof data !== 'object' || Array.isArray(data)) return null
  const entries: [string, string][] = []
  for (const [key, val] of Object.entries(data)) {
    if (typeof val === 'string') entries.push([key, val])
    else if (strict) return null
  }
  return { updatedAt, data: Object.fromEntries(entries) }
}

/** Returns null when the account has no preferences yet; throws when the stored copy is unreadable. */
function readStoredPreferences(path: string): StoredPreferences | null {
  if (!existsSync(path)) return null
  const parsed = parsePreferences(JSON.parse(readFileSync(path, 'utf-8')), false)
  if (!parsed) throw new Error(`Invalid preferences file: ${path}`)
  return parsed
}

async function handlePreferencesRequest(req: Request): Promise<Response> {
  const scope = await resolveFileScope(req)
  if (!scope) return errorResponse('Authentication required', 401)
  // Preferences belong to a signed-in account. The shared API key and the anonymous dev
  // workspace have none, so they get no (global) preference blob to read or overwrite.
  if (scope.ownerId === null) return errorResponse('Sign in required for preference sync', 401)
  const prefsPath = preferencesPath(scope.ownerId)

  if (req.method === 'GET') {
    let stored: StoredPreferences | null
    try {
      stored = readStoredPreferences(prefsPath)
    } catch {
      return errorResponse('Failed to read preferences', 500)
    }
    if (!stored) return errorResponse('No preferences', 404)
    return jsonResponse(stored)
  }

  if (req.method === 'PUT') {
    let body: unknown
    try {
      body = await req.json()
    } catch {
      return errorResponse('Invalid preferences format', 400)
    }
    const incoming = parsePreferences(body, true)
    if (!incoming) return errorResponse('Invalid preferences format', 400)

    // Read-compare-write is synchronous (no await), so concurrent PUTs cannot interleave here.
    let current: StoredPreferences | null
    try {
      current = readStoredPreferences(prefsPath)
    } catch {
      // Fail closed: never replace a copy we could not check the timestamp of.
      return errorResponse('Failed to read preferences', 500)
    }
    if (current && incoming.updatedAt < current.updatedAt) {
      return jsonResponse({ error: 'Stale preferences', updatedAt: current.updatedAt }, 409)
    }
    // Never store a timestamp ahead of the server clock, so one device with a fast clock
    // cannot make every later write from other devices look stale.
    const saved: StoredPreferences = {
      updatedAt: Math.max(current?.updatedAt ?? 0, Math.min(incoming.updatedAt, Date.now())),
      data: incoming.data,
    }
    try {
      writeFileAtomic(prefsPath, JSON.stringify(saved, null, 2))
    } catch {
      return errorResponse('Failed to save preferences', 500)
    }
    return jsonResponse({ ok: true, updatedAt: saved.updatedAt })
  }

  return errorResponse('Method not allowed', 405)
}

// ── Share viewer HTML generators ─────────────────────────────────

function generatePasswordPage(slug: string, name: string, wrongPassword = false): string {
  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(name)} — Crossdraw Share</title>
  <style>
    * { margin: 0; padding: 0; box-sizing: border-box; }
    body {
      font-family: system-ui, -apple-system, sans-serif;
      background: #0a0a0a;
      color: #e0e0e0;
      display: flex;
      align-items: center;
      justify-content: center;
      min-height: 100vh;
    }
    .card {
      background: #161616;
      border: 1px solid #2a2a2a;
      border-radius: 12px;
      padding: 40px;
      max-width: 400px;
      width: 100%;
      text-align: center;
    }
    h1 { font-size: 20px; font-weight: 700; margin-bottom: 8px; color: #fff; }
    .subtitle { color: #888; font-size: 14px; margin-bottom: 24px; }
    .error { color: #ef4444; font-size: 13px; margin-bottom: 12px; }
    input[type="password"] {
      width: 100%;
      padding: 10px 14px;
      border: 1px solid #333;
      border-radius: 6px;
      background: #111;
      color: #fff;
      font-size: 14px;
      margin-bottom: 16px;
      outline: none;
    }
    input[type="password"]:focus { border-color: #2563eb; }
    button {
      width: 100%;
      padding: 10px 14px;
      background: #2563eb;
      color: #fff;
      border: none;
      border-radius: 6px;
      font-size: 14px;
      font-weight: 600;
      cursor: pointer;
    }
    button:hover { background: #1d4ed8; }
  </style>
</head>
<body>
  <div class="card">
    <h1>Password Protected</h1>
    <p class="subtitle">${escapeHtml(name)}</p>
    ${wrongPassword ? '<p class="error">Incorrect password. Please try again.</p>' : ''}
    <form method="GET" action="/api/shares/${slug}/view">
      <input type="password" name="password" placeholder="Enter password" autofocus required>
      <button type="submit">View Prototype</button>
    </form>
  </div>
</body>
</html>`
}

function generateShareViewerPage(name: string, documentBase64: string): string {
  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(name)} — Crossdraw Prototype</title>
  <style>
    * { margin: 0; padding: 0; box-sizing: border-box; }
    body {
      font-family: system-ui, -apple-system, sans-serif;
      background: #1a1a1a;
      color: #e0e0e0;
      overflow: hidden;
      height: 100vh;
    }
    #loading {
      display: flex;
      align-items: center;
      justify-content: center;
      height: 100vh;
      flex-direction: column;
      gap: 12px;
    }
    .spinner {
      width: 32px; height: 32px;
      border: 3px solid #333;
      border-top-color: #2563eb;
      border-radius: 50%;
      animation: spin 0.8s linear infinite;
    }
    @keyframes spin { to { transform: rotate(360deg); } }
    #top-bar {
      height: 40px;
      background: #222;
      border-bottom: 1px solid #333;
      display: flex;
      align-items: center;
      justify-content: space-between;
      padding: 0 16px;
      flex-shrink: 0;
    }
    #top-bar .title { color: #888; font-size: 13px; }
    #top-bar .brand { color: #555; font-size: 12px; }
    #viewport {
      flex: 1;
      display: flex;
      align-items: center;
      justify-content: center;
      overflow: hidden;
      position: relative;
      cursor: default;
    }
    #artboard-container {
      box-shadow: 0 4px 40px rgba(0,0,0,0.5);
      border-radius: 2px;
      overflow: hidden;
      position: relative;
    }
    #artboard-canvas { display: block; }
    #app {
      display: flex;
      flex-direction: column;
      height: 100vh;
    }
    #bottom-bar {
      height: 32px;
      background: #222;
      border-top: 1px solid #333;
      display: flex;
      align-items: center;
      justify-content: center;
      gap: 4px;
      flex-shrink: 0;
    }
    .dot {
      width: 8px; height: 8px;
      border-radius: 50%;
      background: #555;
      cursor: pointer;
      transition: background 150ms;
    }
    .dot.active { background: #4a7dff; }
    #error-msg {
      display: flex;
      align-items: center;
      justify-content: center;
      height: 100vh;
      color: #888;
      font-size: 16px;
    }
  </style>
</head>
<body>
  <div id="loading">
    <div class="spinner"></div>
    <span style="color: #888; font-size: 14px;">Loading prototype...</span>
  </div>
  <div id="app" style="display:none">
    <div id="top-bar">
      <span class="title" id="artboard-name">${escapeHtml(name)}</span>
      <span class="brand">Crossdraw</span>
    </div>
    <div id="viewport">
      <div id="artboard-container">
        <canvas id="artboard-canvas"></canvas>
      </div>
    </div>
    <div id="bottom-bar"></div>
  </div>
  <script>
  (function() {
    var docBase64 = ${JSON.stringify(documentBase64)};
    var docBytes = Uint8Array.from(atob(docBase64), function(c) { return c.charCodeAt(0); });

    // Minimal msgpack decoder for the embedded document
    ${MSGPACK_DECODER_JS}

    // Minimal .design file decoder
    function decodeDesignFile(buf) {
      var view = new DataView(buf.buffer.slice(buf.byteOffset, buf.byteOffset + buf.byteLength));
      var magic = '';
      for (var i = 0; i < 6; i++) magic += String.fromCharCode(buf[i]);
      if (magic !== 'DESIGN') throw new Error('Invalid file');
      var payloadLen = view.getUint32(12, true);
      var payload = buf.slice(16, 16 + payloadLen);
      return msgpackDecode(payload);
    }

    try {
      var doc = decodeDesignFile(docBytes);
      document.getElementById('loading').style.display = 'none';
      document.getElementById('app').style.display = 'flex';

      var artboards = doc.artboards || [];
      if (artboards.length === 0) {
        document.getElementById('app').style.display = 'none';
        var errDiv = document.createElement('div');
        errDiv.id = 'error-msg';
        errDiv.textContent = 'No artboards in this document.';
        document.body.appendChild(errDiv);
        return;
      }

      var currentIndex = 0;
      var canvas = document.getElementById('artboard-canvas');
      var ctx = canvas.getContext('2d');
      var container = document.getElementById('artboard-container');
      var viewport = document.getElementById('viewport');
      var nameEl = document.getElementById('artboard-name');
      var dotsBar = document.getElementById('bottom-bar');

      function getScale(ab) {
        var vr = viewport.getBoundingClientRect();
        var pad = 40;
        var sx = (vr.width - pad * 2) / ab.width;
        var sy = (vr.height - pad * 2) / ab.height;
        return Math.min(sx, sy, 1);
      }

      function renderLayer(ctx, layer) {
        if (!layer.visible) return;
        ctx.save();
        ctx.globalAlpha = layer.opacity;
        var t = layer.transform;
        ctx.translate(t.x, t.y);
        ctx.scale(t.scaleX, t.scaleY);
        if (t.rotation) ctx.rotate(t.rotation * Math.PI / 180);

        if (layer.type === 'vector') {
          if (layer.fill && layer.fill.type === 'solid' && layer.fill.color) {
            ctx.fillStyle = layer.fill.color;
            ctx.globalAlpha = layer.opacity * layer.fill.opacity;
            (layer.paths || []).forEach(function(path) {
              var p = new Path2D();
              (path.segments || []).forEach(function(s) {
                if (s.type === 'move') p.moveTo(s.x, s.y);
                else if (s.type === 'line') p.lineTo(s.x, s.y);
                else if (s.type === 'cubic') p.bezierCurveTo(s.cp1x, s.cp1y, s.cp2x, s.cp2y, s.x, s.y);
                else if (s.type === 'quadratic') p.quadraticCurveTo(s.cpx, s.cpy, s.x, s.y);
                else if (s.type === 'close') p.closePath();
              });
              ctx.fill(p, path.fillRule || 'nonzero');
            });
          }
          if (layer.stroke) {
            ctx.strokeStyle = layer.stroke.color;
            ctx.lineWidth = layer.stroke.width;
            ctx.globalAlpha = layer.opacity * layer.stroke.opacity;
            ctx.lineCap = layer.stroke.linecap;
            ctx.lineJoin = layer.stroke.linejoin;
            (layer.paths || []).forEach(function(path) {
              var p = new Path2D();
              (path.segments || []).forEach(function(s) {
                if (s.type === 'move') p.moveTo(s.x, s.y);
                else if (s.type === 'line') p.lineTo(s.x, s.y);
                else if (s.type === 'cubic') p.bezierCurveTo(s.cp1x, s.cp1y, s.cp2x, s.cp2y, s.x, s.y);
                else if (s.type === 'quadratic') p.quadraticCurveTo(s.cpx, s.cpy, s.x, s.y);
                else if (s.type === 'close') p.closePath();
              });
              ctx.stroke(p);
            });
          }
        } else if (layer.type === 'text') {
          ctx.font = (layer.fontStyle === 'italic' ? 'italic ' : '') + layer.fontWeight + ' ' + layer.fontSize + 'px ' + layer.fontFamily;
          ctx.fillStyle = layer.color;
          ctx.textAlign = layer.textAlign;
          ctx.textBaseline = 'top';
          var lines = layer.text.split('\\n');
          var lineH = layer.fontSize * layer.lineHeight;
          for (var li = 0; li < lines.length; li++) {
            ctx.fillText(lines[li], 0, li * lineH);
          }
        } else if (layer.type === 'group') {
          (layer.children || []).forEach(function(child) { renderLayer(ctx, child); });
        }
        ctx.restore();
      }

      function renderArtboard(index) {
        var ab = artboards[index];
        var scale = getScale(ab);
        canvas.width = ab.width;
        canvas.height = ab.height;
        canvas.style.width = (ab.width * scale) + 'px';
        canvas.style.height = (ab.height * scale) + 'px';
        container.style.width = (ab.width * scale) + 'px';
        container.style.height = (ab.height * scale) + 'px';
        ctx.fillStyle = ab.backgroundColor;
        ctx.fillRect(0, 0, ab.width, ab.height);
        (ab.layers || []).forEach(function(layer) { renderLayer(ctx, layer); });
        nameEl.textContent = ab.name;
        var dots = dotsBar.querySelectorAll('.dot');
        dots.forEach(function(d, di) {
          d.classList.toggle('active', di === index);
        });
      }

      // Build dots
      artboards.forEach(function(ab, i) {
        var dot = document.createElement('div');
        dot.className = 'dot' + (i === 0 ? ' active' : '');
        dot.title = ab.name;
        dot.addEventListener('click', function() {
          currentIndex = i;
          renderArtboard(i);
        });
        dotsBar.appendChild(dot);
      });

      // Handle clicks for interactions
      viewport.addEventListener('click', function(e) {
        var ab = artboards[currentIndex];
        var scale = getScale(ab);
        var cr = container.getBoundingClientRect();
        var clickX = (e.clientX - cr.left) / scale;
        var clickY = (e.clientY - cr.top) / scale;
        if (clickX < 0 || clickX > ab.width || clickY < 0 || clickY > ab.height) return;

        function findInteraction(layers) {
          for (var fi = layers.length - 1; fi >= 0; fi--) {
            var l = layers[fi];
            if (l.interactions && l.interactions.length > 0) {
              var lt = l.transform;
              var hit = clickX >= lt.x && clickY >= lt.y;
              if (hit) {
                var ix = l.interactions.find(function(x) { return x.trigger === 'click'; });
                if (ix && ix.action && ix.action.type === 'navigate') {
                  var targetId = ix.action.targetArtboardId;
                  var idx = artboards.findIndex(function(a) { return a.id === targetId; });
                  if (idx >= 0) {
                    currentIndex = idx;
                    renderArtboard(idx);
                    return true;
                  }
                }
                if (ix && ix.action && ix.action.type === 'url') {
                  try {
                    var parsed = new URL(ix.action.url, window.location.href);
                    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
                      window.open(ix.action.url, '_blank');
                    }
                  } catch(e) {}
                  return true;
                }
              }
            }
            if (l.type === 'group' && l.children) {
              if (findInteraction(l.children)) return true;
            }
          }
          return false;
        }
        findInteraction(ab.layers || []);
      });

      renderArtboard(0);
      window.addEventListener('resize', function() { renderArtboard(currentIndex); });

    } catch(err) {
      document.getElementById('loading').style.display = 'none';
      var errDiv = document.createElement('div');
      errDiv.id = 'error-msg';
      errDiv.textContent = 'Failed to load prototype: ' + err.message;
      document.body.appendChild(errDiv);
    }
  })();
  </script>
</body>
</html>`
}

function escapeHtml(str: string): string {
  return str
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

// Inline minimal msgpack decoder in JavaScript for the share viewer page.
// This avoids requiring the client to load any external dependencies.
const MSGPACK_DECODER_JS = `
function msgpackDecode(data) {
  var offset = 0;
  function u8() { return data[offset++]; }
  function u16() { return (u8() << 8) | u8(); }
  function u32() { return (u8() << 24 | u8() << 16 | u8() << 8 | u8()) >>> 0; }
  function i8() { var v = u8(); return v > 127 ? v - 256 : v; }
  function i16() { var v = u16(); return v > 32767 ? v - 65536 : v; }
  function i32() { var v = u32(); return v > 2147483647 ? v - 4294967296 : v; }
  function readFloat32() {
    var buf = new ArrayBuffer(4);
    var view = new DataView(buf);
    for (var i = 0; i < 4; i++) view.setUint8(i, u8());
    return view.getFloat32(0);
  }
  function readFloat64() {
    var buf = new ArrayBuffer(8);
    var view = new DataView(buf);
    for (var i = 0; i < 8; i++) view.setUint8(i, u8());
    return view.getFloat64(0);
  }
  function readStr(len) {
    var s = '';
    for (var i = 0; i < len; i++) {
      var c = u8();
      if (c < 128) { s += String.fromCharCode(c); }
      else if (c < 224) { s += String.fromCharCode(((c & 31) << 6) | (u8() & 63)); i++; }
      else if (c < 240) { s += String.fromCharCode(((c & 15) << 12) | ((u8() & 63) << 6) | (u8() & 63)); i += 2; }
      else { var cp = ((c & 7) << 18) | ((u8() & 63) << 12) | ((u8() & 63) << 6) | (u8() & 63); i += 3; if (cp > 0xFFFF) { cp -= 0x10000; s += String.fromCharCode(0xD800 + (cp >> 10), 0xDC00 + (cp & 0x3FF)); } else { s += String.fromCharCode(cp); } }
    }
    return s;
  }
  function readBin(len) {
    var arr = data.slice(offset, offset + len);
    offset += len;
    return arr;
  }
  function readArray(len) {
    var arr = [];
    for (var i = 0; i < len; i++) arr.push(decode());
    return arr;
  }
  function readMap(len) {
    var obj = {};
    for (var i = 0; i < len; i++) {
      var key = decode();
      obj[key] = decode();
    }
    return obj;
  }
  function decode() {
    var b = u8();
    if (b <= 0x7f) return b;
    if (b >= 0xe0) return b - 256;
    if ((b & 0xf0) === 0x80) return readMap(b & 0x0f);
    if ((b & 0xf0) === 0x90) return readArray(b & 0x0f);
    if ((b & 0xe0) === 0xa0) return readStr(b & 0x1f);
    switch (b) {
      case 0xc0: return null;
      case 0xc2: return false;
      case 0xc3: return true;
      case 0xc4: return readBin(u8());
      case 0xc5: return readBin(u16());
      case 0xc6: return readBin(u32());
      case 0xca: return readFloat32();
      case 0xcb: return readFloat64();
      case 0xcc: return u8();
      case 0xcd: return u16();
      case 0xce: return u32();
      case 0xcf: { var hi = u32(), lo = u32(); return hi * 4294967296 + lo; }
      case 0xd0: return i8();
      case 0xd1: return i16();
      case 0xd2: return i32();
      case 0xd9: return readStr(u8());
      case 0xda: return readStr(u16());
      case 0xdb: return readStr(u32());
      case 0xdc: return readArray(u16());
      case 0xdd: return readArray(u32());
      case 0xde: return readMap(u16());
      case 0xdf: return readMap(u32());
      case 0xd4: u8(); u8(); return undefined;
      case 0xd5: u8(); u8(); u8(); return undefined;
      case 0xd6: offset += 5; return undefined;
      case 0xd7: offset += 9; return undefined;
      case 0xd8: offset += 17; return undefined;
      case 0xc7: { var extLen1 = u8(); offset += extLen1 + 1; return undefined; }
      case 0xc8: { var extLen2 = u16(); offset += extLen2 + 1; return undefined; }
      case 0xc9: { var extLen3 = u32(); offset += extLen3 + 1; return undefined; }
      default: return undefined;
    }
  }
  return decode();
}
`

// ── WebSocket collaboration ────────────────────────────────────

import {
  handleWSUpgrade,
  websocketHandlers,
  getWSStats,
  type WSData,
  closeShareRoom,
  evaluateShareRoom,
  isShareRoomId,
  registerShareRoomResolver,
  SHARE_ROOM_PREFIX,
} from './ws'

// Edit-share rooms: the specific share must exist, be an edit share for this room, be
// unexpired and still in the index (deleted = revoked). Called per connection/expiry check,
// never per message.
registerShareRoomResolver((roomId) => {
  if (!isShareRoomId(roomId)) return null
  const slug = roomId.slice(SHARE_ROOM_PREFIX.length)
  const share = loadShareIndex().shares.find((s) => s.slug === slug)
  return evaluateShareRoom(share, roomId, verifyPassword)
})

// ── HTTP server ─────────────────────────────────────────────────

const server = Bun.serve<WSData>({
  port,
  hostname: host,
  async fetch(req, server) {
    const url = new URL(req.url)
    let pathname = url.pathname

    // WebSocket upgrade for collaboration
    if (pathname === '/ws' || pathname === '/ws/') {
      const upgradeResult = await handleWSUpgrade(req, server)
      if (upgradeResult) return upgradeResult
      // null means upgrade succeeded
      return new Response(null, { status: 101 })
    }

    // Health check — unauthenticated
    if (pathname === '/health') {
      const wsStats = getWSStats()
      return jsonResponse({
        status: 'ok',
        service: 'crossdraw-server',
        timestamp: new Date().toISOString(),
        uptime: process.uptime(),
        websocket: wsStats,
        files: fileCache.size,
      })
    }

    // API routes — wrap response with CORS headers
    if (pathname.startsWith('/api/')) {
      const res = await handleApiRequest(req, pathname)
      return withCors(res, req)
    }

    // Share preview shortcut: /share/:slug → redirect to /api/shares/:slug/view
    const sharePageMatch = pathname.match(/^\/share\/([a-z0-9]+)$/)
    if (sharePageMatch) {
      const shareSlug = sharePageMatch[1]!
      const query = url.search || ''
      return Response.redirect(`${url.origin}/api/shares/${shareSlug}/view${query}`, 302)
    }

    // Desktop builds use relative asset URLs. Deep links must resolve those against the app root.
    if (/^\/edit\/[a-z0-9]+$/.test(pathname)) {
      const index = fileCache.get('/index.html')
      if (index) {
        return new Response(index.data.toString('utf8').replace('<head>', '<head><base href="/">'), {
          headers: { 'Content-Type': index.mime, 'Cache-Control': 'no-store' },
        })
      }
    }

    // Try exact match
    let file = fileCache.get(pathname)

    // Directory → index.html
    if (!file && (pathname === '/' || pathname.endsWith('/'))) {
      file = fileCache.get(pathname + 'index.html')
    }

    // SPA fallback for non-asset routes
    if (!file) {
      const ext = extname(pathname)
      if (!ext || !MIME_TYPES[ext]) {
        file = fileCache.get('/index.html')
      }
    }

    if (file) {
      const headers: Record<string, string> = {
        'Content-Type': file.mime,
        'Content-Length': String(file.size),
      }

      if (pathname.startsWith('/assets/')) {
        headers['Cache-Control'] = 'public, max-age=31536000, immutable'
      } else {
        headers['Cache-Control'] = 'public, max-age=0, must-revalidate'
      }

      return new Response(file.data, { headers })
    }

    return new Response('Not Found', { status: 404 })
  },
  websocket: websocketHandlers as any,
})

const totalKB = Math.round([...fileCache.values()].reduce((s, f) => s + f.size, 0) / 1024)

console.log(`
  Crossdraw Server v0.1.0 ${embedded ? '(standalone)' : '(filesystem)'}

  http://${host}:${port}
  ws://${host}:${port}/ws
  ${fileCache.size} files, ${totalKB}KB
  Cloud storage: ${DATA_DIR}
  API auth: ${API_KEY ? 'enabled' : 'disabled (dev mode)'}
  WebSocket: enabled
`)

if (!API_KEY) {
  console.warn(`
  ╔══════════════════════════════════════════════════════════════╗
  ║  WARNING: No CROSSDRAW_API_KEY set — API is unauthenticated ║
  ║  Set CROSSDRAW_API_KEY env var before exposing to a network  ║
  ╚══════════════════════════════════════════════════════════════╝
`)
}
