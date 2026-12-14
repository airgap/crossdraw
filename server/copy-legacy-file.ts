/**
 * CROW-282 — offline, operator-only COPY of one legacy (ownerless) cloud file to a signed-in owner.
 *
 * Files saved by builds before CROW-282 have no ownerId and are only reachable from the legacy
 * API-key / anonymous workspace. This tool lets an operator give a signed-in user their own COPY
 * of one such file. It never relabels, edits or deletes the original, never guesses an owner, and
 * is not reachable over HTTP.
 *
 * STOP THE SERVER FIRST. The server re-reads and rewrites data/index.json on every request; running
 * this tool while it is up can lose updates. (The tool aborts if index.json changes under it, but
 * that check is a backstop against the server; index.json.lock only serialises runs of this tool.)
 * On Unix it refuses to run as any user other than the owner of index.json.
 */
import {
  closeSync,
  constants,
  fchmodSync,
  fstatSync,
  fsyncSync,
  lstatSync,
  openSync,
  readFileSync,
  realpathSync,
  renameSync,
  unlinkSync,
  writeFileSync,
} from 'fs'
import { join, resolve } from 'path'
import { createHash } from 'crypto'

export const USAGE = `copy-legacy-file — CROW-282 offline legacy file copy (operator only)

STOP THE CROSSDRAW SERVER BEFORE RUNNING THIS. Run as the OS user that owns data/index.json.

Usage:
  bun server/copy-legacy-file.ts [--data-dir <dir>]
      Read-only (default). Lists ownerless (legacy) index entries and whether their bytes
      still match the index. Writes nothing.

  bun server/copy-legacy-file.ts [--data-dir <dir>] --copy <source-id> --owner <subject> --checksum <checksum>
      Copies ONE ownerless entry to a NEW id owned by <subject>. The original entry and its
      bytes are left exactly as they are.
        <source-id>  id of an ownerless entry, as listed in read-only mode
        <subject>    the user's JWT "sub", verified by you out of band (never guessed)
        <checksum>   the 16-hex-char checksum listed for <source-id>; must match the index
                     and the bytes on disk

  --data-dir defaults to the server's data directory (<repo>/data); it may not be empty.

Safety: refuses owned sources, sources with fields it does not know, already-copied (source,
owner) pairs, malformed or symlinked index/blobs, size/checksum mismatches, existing target
paths, an index.json it cannot rewrite without altering unrelated data (anything not exactly as
the server writes it), a different OS user than the owner of index.json, and a concurrent run
(index.json.lock). Bytes are verified before and after the copy; index.json is replaced
atomically only after that. Every file it creates is private (mode 0600).

Undo: the original is never modified. To reverse a copy, either the owner deletes the copy in the
app, or (server stopped) remove the index entry with the printed newId and files/<newId>.
index.json.pre-copy-<newId>.bak holds index.json exactly as it was before the copy.
`

export const DEFAULT_DATA_DIR = resolve(import.meta.dir, '..', 'data')

/** Same charset the server's /api/files/:id route accepts; no '.' or '/', so it cannot leave files/. */
const ID_RE = /^[a-z0-9-]+$/
/** Same format server/main.ts computeChecksum produces. */
const CHECKSUM_RE = /^[0-9a-f]{16}$/
/** Workspace pseudo-identities from server/auth.ts; never a file owner. */
const RESERVED_SUBJECTS = new Set(['__api-key__', '__anonymous__'])
/** The only fields a copyable legacy entry may have; others (format, deletedAt, …) could change its meaning. */
const SOURCE_KEYS = new Set(['id', 'name', 'size', 'createdAt', 'updatedAt', 'checksum', 'version'])
/** Not defined on Windows. */
const NOFOLLOW = constants.O_NOFOLLOW ?? 0
const NONBLOCK = constants.O_NONBLOCK ?? 0

export class CopyError extends Error {}

/** index.json WAS replaced (the copy exists), but a step after that failed. */
export class CommittedError extends CopyError {
  constructor(
    readonly result: CopyResult,
    message: string,
  ) {
    super(message)
  }
}

interface Entry {
  id: string
  name: string
  size: number
  createdAt: string
  updatedAt: string
  checksum: string
  ownerId?: string
  legacyCopyOf?: string
  [key: string]: unknown
}

export interface LegacyListing {
  id: string
  name: string
  size: number
  createdAt: string
  updatedAt: string
  checksum: string
  /** 'ok', or why the bytes on disk cannot be copied. */
  blob: string
}

export interface CopyResult {
  newId: string
  entry: Entry
  indexBackup: string
}

interface Layout {
  dataDir: string
  filesDir: string
  indexPath: string
}

type Step = [what: string, run: () => void]

export function checksumOf(data: Uint8Array): string {
  return createHash('sha256').update(data).digest('hex').slice(0, 16)
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)
const messageOf = (err: unknown): string => (err instanceof Error ? err.message : String(err))

/** Runs every step, even after one fails; returns one message per failure. */
function runAll(steps: Step[]): string[] {
  const failures: string[] = []
  for (const [what, run] of steps) {
    try {
      run()
    } catch (err) {
      failures.push(`${what}: ${messageOf(err)}`)
    }
  }
  return failures
}

/** Runs cleanup after `err`; returns `err`, or an error reporting both if cleanup failed too. */
function withCleanup(err: unknown, steps: Step[]): unknown {
  const failures = runAll(steps)
  if (failures.length === 0) return err
  return new CopyError(`${messageOf(err)}; cleanup also failed: ${failures.join('; ')}`, { cause: err })
}

function openLayout(dataDirArg: string): Layout {
  if (dataDirArg === '') throw new CopyError('data dir must not be empty')
  const dataDir = realpathSync(resolve(dataDirArg))
  if (!lstatSync(dataDir).isDirectory()) throw new CopyError(`not a directory: ${dataDir}`)
  const filesDir = join(dataDir, 'files')
  const st = lstatSync(filesDir)
  if (!st.isDirectory() || st.isSymbolicLink()) throw new CopyError(`files/ is not a plain directory: ${filesDir}`)
  return { dataDir, filesDir, indexPath: join(dataDir, 'index.json') }
}

/** Reads a regular file without following a symlink at the final path component or blocking on a FIFO. */
function readRegular(path: string): Buffer {
  const fd = openSync(path, constants.O_RDONLY | NOFOLLOW | NONBLOCK)
  let data: Buffer
  try {
    if (!fstatSync(fd).isFile()) throw new CopyError(`not a regular file: ${path}`)
    data = readFileSync(fd)
  } catch (err) {
    throw withCleanup(err, [[`close ${path}`, () => closeSync(fd)]])
  }
  closeSync(fd)
  return data
}

/** Exclusively creates `path` as a private 0600 file holding `data`, durably; leaves nothing behind on failure. */
function createPrivate(path: string, data: Uint8Array): void {
  // O_EXCL: never clobbers, never follows a symlink. fchmod: exactly 0600 whatever the umask.
  const fd = openSync(path, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | NOFOLLOW, 0o600)
  const remove: Step = [`remove ${path}`, () => unlinkSync(path)]
  try {
    fchmodSync(fd, 0o600)
    writeFileSync(fd, data)
    fsyncSync(fd)
  } catch (err) {
    throw withCleanup(err, [[`close ${path}`, () => closeSync(fd)], remove])
  }
  try {
    closeSync(fd)
  } catch (err) {
    throw withCleanup(err, [remove])
  }
}

/** Makes creates/renames in `dir` durable. Windows cannot fsync a directory, so it is skipped there. */
function fsyncDir(dir: string): void {
  if (process.platform === 'win32') return
  const fd = openSync(dir, constants.O_RDONLY)
  try {
    fsyncSync(fd)
  } catch (err) {
    throw withCleanup(err, [[`close ${dir}`, () => closeSync(fd)]])
  }
  closeSync(fd)
}

/** Strict parse of the fields the tool relies on; other fields are left alone (and preserved on copy). */
function parseIndex(raw: Buffer): { doc: Record<string, unknown>; files: Entry[] } {
  let doc: unknown
  try {
    doc = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(raw))
  } catch {
    throw new CopyError('index.json is not valid UTF-8 JSON')
  }
  if (!isObject(doc) || !Array.isArray(doc['files'])) throw new CopyError('index.json has no files array')
  const files = doc['files'] as unknown[]
  const seen = new Set<string>()
  files.forEach((e, i) => {
    const ok =
      isObject(e) &&
      typeof e['id'] === 'string' &&
      ID_RE.test(e['id']) &&
      typeof e['name'] === 'string' &&
      Number.isSafeInteger(e['size']) &&
      (e['size'] as number) >= 0 &&
      typeof e['createdAt'] === 'string' &&
      typeof e['updatedAt'] === 'string' &&
      typeof e['checksum'] === 'string' &&
      CHECKSUM_RE.test(e['checksum']) &&
      (!('version' in e) || e['version'] === e['checksum']) &&
      (!('ownerId' in e) || (typeof e['ownerId'] === 'string' && e['ownerId'].trim() !== '')) &&
      (!('legacyCopyOf' in e) || (typeof e['legacyCopyOf'] === 'string' && ID_RE.test(e['legacyCopyOf'])))
    if (!ok) throw new CopyError(`index.json entry #${i} is malformed`)
    const id = (e as Entry).id
    if (seen.has(id)) throw new CopyError(`index.json has duplicate id at entry #${i}`)
    seen.add(id)
  })
  return { doc, files: files as Entry[] }
}

function readBlob(layout: Layout, entry: Entry): { bytes: Buffer } | { problem: string } {
  let bytes: Buffer
  try {
    bytes = readRegular(join(layout.filesDir, 'version' in entry ? `${entry.id}.${entry.checksum}` : entry.id))
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') return { problem: 'missing' }
    return { problem: `not a readable regular file (${messageOf(err)})` }
  }
  if (bytes.length !== entry.size) return { problem: 'size does not match index' }
  if (checksumOf(bytes) !== entry.checksum) return { problem: 'checksum does not match index' }
  return { bytes }
}

function validateSubject(subject: string): void {
  if (
    subject === '' ||
    subject.length > 255 ||
    subject !== subject.trim() ||
    /\p{Cc}/u.test(subject) ||
    RESERVED_SUBJECTS.has(subject)
  ) {
    throw new CopyError(
      'owner must be a real, verified JWT subject (non-empty, no whitespace padding or control chars)',
    )
  }
}

/** Read-only: never opens anything for writing. */
export function listLegacyFiles(dataDir: string): LegacyListing[] {
  const layout = openLayout(dataDir)
  const { files } = parseIndex(readRegular(layout.indexPath))
  return files
    .filter((e) => e.ownerId === undefined)
    .map((e) => {
      const blob = readBlob(layout, e)
      return {
        id: e.id,
        name: e.name,
        size: e.size,
        createdAt: e.createdAt,
        updatedAt: e.updatedAt,
        checksum: e.checksum,
        blob: 'problem' in blob ? blob.problem : 'ok',
      }
    })
}

interface CopyOptions {
  dataDir: string
  sourceId: string
  ownerId: string
  checksum: string
  /** Test hook; defaults to crypto.randomUUID. */
  generateId?: () => string
  /** Test hook; defaults to process.geteuid() (undefined on Windows, where the owner check is skipped). */
  euid?: number
}

export function copyLegacyFile(opts: CopyOptions): CopyResult {
  if (!ID_RE.test(opts.sourceId)) throw new CopyError('source id has an invalid format')
  validateSubject(opts.ownerId)
  if (!CHECKSUM_RE.test(opts.checksum)) throw new CopyError('checksum must be 16 lowercase hex characters')

  const layout = openLayout(opts.dataDir)
  // Checked before creating anything, so e.g. a sudo run leaves no root-owned files behind.
  const euid = opts.euid ?? process.geteuid?.()
  if (euid !== undefined) {
    const owner = lstatSync(layout.indexPath).uid
    if (owner !== euid) {
      throw new CopyError(
        `index.json is owned by uid ${owner} but this runs as uid ${euid}; run as the server's OS user`,
      )
    }
  }

  const lockPath = `${layout.indexPath}.lock`
  try {
    createPrivate(lockPath, new Uint8Array())
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== 'EEXIST') throw err
    throw new CopyError(
      `${lockPath} exists: another copy is running, or one crashed (delete it only if none is running)`,
    )
  }

  // Only paths this run created (exclusive create) are ever removed, newest first, the lock last.
  const created: string[] = []
  let result: CopyResult
  try {
    result = copyUnderLock(layout, opts, created)
  } catch (err) {
    const undo = created.reverse().map((p): Step => [`remove ${p}`, () => unlinkSync(p)])
    throw withCleanup(err, [...undo, [`remove ${lockPath}`, () => unlinkSync(lockPath)]])
  }

  const failures = runAll([
    [`fsync ${layout.dataDir}`, () => fsyncDir(layout.dataDir)],
    [`remove ${lockPath}`, () => unlinkSync(lockPath)],
  ])
  if (failures.length > 0) throw new CommittedError(result, `copied as ${result.newId}, but ${failures.join('; ')}`)
  return result
}

/** Everything up to and including the atomic index replacement; records each path it creates in `created`. */
function copyUnderLock(layout: Layout, opts: CopyOptions, created: string[]): CopyResult {
  const raw = readRegular(layout.indexPath)
  const { doc, files } = parseIndex(raw)
  // JSON.parse + JSON.stringify must reproduce index.json exactly, or rewriting it would alter
  // unrelated data (integers beyond 2^53, duplicate keys, number/escape formatting). The server
  // writes JSON.stringify(index, null, 2), so its own files always pass.
  const text = raw.toString('utf-8')
  const canonical = JSON.stringify(doc, null, 2)
  const eol = text === canonical ? '' : text === `${canonical}\n` ? '\n' : undefined
  if (eol === undefined) {
    throw new CopyError(
      'index.json does not round-trip exactly through JSON.parse/JSON.stringify(…, null, 2), so rewriting it could alter unrelated data',
    )
  }

  const source = files.find((f) => f.id === opts.sourceId)
  if (!source) throw new CopyError('no index entry with that source id')
  if (source.ownerId !== undefined) {
    throw new CopyError('source entry already has an owner; only ownerless entries can be copied')
  }
  const unknown = Object.keys(source).filter((k) => !SOURCE_KEYS.has(k))
  if (unknown.length > 0)
    throw new CopyError(`source entry has fields this tool does not understand: ${unknown.join(', ')}`)
  if (source.checksum !== opts.checksum) throw new CopyError('checksum does not match the source index entry')
  if (files.some((f) => f.ownerId === opts.ownerId && f.legacyCopyOf === source.id)) {
    throw new CopyError('this source was already copied to this owner')
  }
  const blob = readBlob(layout, source)
  if ('problem' in blob) throw new CopyError(`source bytes: ${blob.problem}`)

  const newId = (opts.generateId ?? (() => crypto.randomUUID()))()
  if (!ID_RE.test(newId) || files.some((f) => f.id === newId)) throw new CopyError('generated id is unusable')
  const stamp = new Date().toISOString()
  const entry: Entry = {
    id: newId,
    name: source.name,
    size: source.size,
    createdAt: stamp,
    updatedAt: stamp,
    checksum: source.checksum,
    ownerId: opts.ownerId,
    legacyCopyOf: source.id,
  }
  const nextIndex = Buffer.from(JSON.stringify({ ...doc, files: [...files, entry] }, null, 2) + eol)
  const blobPath = join(layout.filesDir, newId)
  const backupPath = `${layout.indexPath}.pre-copy-${newId}.bak`
  const tmpIndexPath = `${layout.indexPath}.${newId}.tmp`
  const create = (path: string, data: Uint8Array): void => {
    createPrivate(path, data)
    created.push(path)
  }

  create(blobPath, blob.bytes)
  const written = readBlob(layout, entry)
  if ('problem' in written || !written.bytes.equals(blob.bytes)) throw new CopyError('copied bytes failed verification')
  fsyncDir(layout.filesDir)

  create(backupPath, raw)
  create(tmpIndexPath, nextIndex)
  if (!readRegular(tmpIndexPath).equals(nextIndex)) throw new CopyError('new index failed verification')
  if (!readRegular(layout.indexPath).equals(raw)) {
    throw new CopyError('index.json changed during the copy — is the server still running?')
  }
  renameSync(tmpIndexPath, layout.indexPath)
  return { newId, entry, indexBackup: backupPath }
}

export interface Io {
  out: (s: string) => void
  err: (s: string) => void
}

const FLAGS = new Set(['--data-dir', '--copy', '--owner', '--checksum'])

const copiedReport = (result: CopyResult): string =>
  JSON.stringify(
    {
      mode: 'copied',
      sourceId: result.entry.legacyCopyOf,
      newId: result.newId,
      ownerId: result.entry.ownerId,
      checksum: result.entry.checksum,
      indexBackup: result.indexBackup,
    },
    null,
    2,
  )

/** Returns the process exit code: 0 ok, 1 refused/failed, 2 usage error. */
export function main(argv: string[], io: Io = { out: (s) => console.log(s), err: (s) => console.error(s) }): number {
  const opts = new Map<string, string>()
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i]!
    if (flag === '--help' || flag === '-h') {
      io.out(USAGE)
      return 0
    }
    const value = argv[i + 1]
    if (!FLAGS.has(flag) || value === undefined || value === '' || value.startsWith('--') || opts.has(flag)) {
      io.err(`Invalid arguments.\n\n${USAGE}`)
      return 2
    }
    opts.set(flag, value)
    i++
  }
  const copying = opts.has('--copy')
  if (copying ? !opts.get('--owner') || !opts.get('--checksum') : opts.has('--owner') || opts.has('--checksum')) {
    io.err(`--copy requires --owner and --checksum (and they are only valid with --copy).\n\n${USAGE}`)
    return 2
  }
  const dataDir = opts.get('--data-dir') ?? DEFAULT_DATA_DIR

  try {
    if (!copying) {
      io.out(JSON.stringify({ mode: 'read-only', dataDir, legacyFiles: listLegacyFiles(dataDir) }, null, 2))
      return 0
    }
    const result = copyLegacyFile({
      dataDir,
      sourceId: opts.get('--copy')!,
      ownerId: opts.get('--owner')!,
      checksum: opts.get('--checksum')!,
    })
    io.out(copiedReport(result))
    return 0
  } catch (err) {
    if (err instanceof CommittedError) {
      io.out(copiedReport(err.result))
      io.err(`copy-legacy-file: the copy WAS made, but a later step failed: ${err.message}`)
      return 1
    }
    io.err(`copy-legacy-file: refused: ${messageOf(err)}`)
    return 1
  }
}

if (import.meta.main) process.exit(main(process.argv.slice(2)))
