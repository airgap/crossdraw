/**
 * CROW-282 — offline legacy file COPY tool (server/copy-legacy-file.ts).
 *
 * Every test builds its own synthetic data dir under a fresh OS temp directory and removes it
 * afterwards. The tool is driven in-process (no subprocess, no shell) and always with an explicit
 * --data-dir, so the repo's real data/ directory is never read or written. No credentials exist
 * here: owners are synthetic subject strings.
 */
import { afterEach, describe, expect, test } from 'bun:test'
import { createHash } from 'crypto'
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  rmSync,
  symlinkSync,
  unlinkSync,
  writeFileSync,
} from 'fs'
import { tmpdir } from 'os'
import { join, relative } from 'path'
import { CommittedError, CopyError, copyLegacyFile, listLegacyFiles, main } from '../server/copy-legacy-file'

const STAMP = '2026-01-01T00:00:00.000Z'
const SUBJECT = 'crow282-synthetic-bob'
const LEGACY = {
  id: '00000000-0000-4000-8000-000000000282',
  name: 'Legacy workspace.crow',
  body: 'CROW-282 legacy doc',
}
const OWNED = {
  id: '00000000-0000-4000-8000-0000000000a1',
  name: 'Alice.crow',
  body: 'CROW-282 alice doc',
  ownerId: 'crow282-synthetic-alice',
}

const checksum = (data: string | Uint8Array) => createHash('sha256').update(data).digest('hex').slice(0, 16)
const entryFor = (f: { id: string; name: string; body: string; ownerId?: string }) => ({
  id: f.id,
  name: f.name,
  size: Buffer.byteLength(f.body),
  createdAt: STAMP,
  updatedAt: STAMP,
  checksum: checksum(f.body),
  ...(f.ownerId ? { ownerId: f.ownerId } : {}),
})

// ── Synthetic temp workspace ──

const roots: string[] = []
afterEach(() => {
  for (const root of roots.splice(0)) rmSync(root, { recursive: true, force: true })
})

interface Fixture {
  root: string
  dataDir: string
  filesDir: string
  indexPath: string
  writeIndex: (doc: unknown) => void
}

function seed(): Fixture {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'crow-282-copy-')))
  roots.push(root)
  const dataDir = join(root, 'data')
  const filesDir = join(dataDir, 'files')
  const indexPath = join(dataDir, 'index.json')
  mkdirSync(filesDir, { recursive: true })
  for (const f of [LEGACY, OWNED]) writeFileSync(join(filesDir, f.id), f.body)
  const writeIndex = (doc: unknown) =>
    writeFileSync(indexPath, typeof doc === 'string' ? doc : JSON.stringify(doc, null, 2))
  writeIndex({ files: [entryFor(LEGACY), entryFor(OWNED)], extra: { keep: true } })
  return { root, dataDir, filesDir, indexPath, writeIndex }
}

/** Every path under `dir` → its type and a hash of its contents (symlinks: their target). */
function snapshot(dir: string): Record<string, string> {
  const out: Record<string, string> = {}
  const walk = (d: string) => {
    for (const name of readdirSync(d)) {
      const p = join(d, name)
      const st = lstatSync(p)
      const key = relative(dir, p)
      if (st.isSymbolicLink()) out[key] = `link:${readlinkSync(p)}`
      else if (st.isDirectory()) {
        out[key] = 'dir'
        walk(p)
      } else out[key] = `file:${checksum(readFileSync(p))}:${st.size}`
    }
  }
  walk(dir)
  return out
}

function run(argv: string[]) {
  const out: string[] = []
  const err: string[] = []
  const code = main(argv, { out: (s) => out.push(s), err: (s) => err.push(s) })
  return { code, out: out.join('\n'), err: err.join('\n') }
}

const copyArgs = (fx: Fixture, id = LEGACY.id, owner = SUBJECT, sum = checksum(LEGACY.body)) => [
  '--data-dir',
  fx.dataDir,
  '--copy',
  id,
  '--owner',
  owner,
  '--checksum',
  sum,
]

/** Runs argv and asserts it was refused with nothing on disk changed. */
function expectRefusedUnchanged(fx: Fixture, argv: string[], code = 1): string {
  const before = snapshot(fx.root)
  const r = run(argv)
  expect(r.code).toBe(code)
  expect(r.out).toBe('')
  expect(snapshot(fx.root)).toEqual(before)
  return r.err
}

// ── Tests ──

describe('CROW-282 copy-legacy-file — read-only default', () => {
  test('lists only ownerless entries, hides owned ones, and writes nothing', () => {
    const fx = seed()
    const before = snapshot(fx.root)
    const r = run(['--data-dir', fx.dataDir])
    expect(r.code).toBe(0)
    const report = JSON.parse(r.out) as { mode: string; legacyFiles: Array<Record<string, unknown>> }
    expect(report.mode).toBe('read-only')
    expect(report.legacyFiles).toEqual([{ ...entryFor(LEGACY), blob: 'ok' }])
    expect(r.out).not.toContain(OWNED.id)
    expect(r.out).not.toContain(OWNED.ownerId)
    expect(snapshot(fx.root)).toEqual(before)
  })

  test('reports legacy bytes that no longer match the index, still without writing', () => {
    const fx = seed()
    writeFileSync(join(fx.filesDir, LEGACY.id), LEGACY.body.toUpperCase()) // same size, other bytes
    const before = snapshot(fx.root)
    const r = run(['--data-dir', fx.dataDir])
    expect(r.code).toBe(0)
    expect((JSON.parse(r.out) as { legacyFiles: Array<{ blob: string }> }).legacyFiles[0]!.blob).toBe(
      'checksum does not match index',
    )
    expect(snapshot(fx.root)).toEqual(before)
  })
})

describe('CROW-282 copy-legacy-file — explicit --copy', () => {
  test('copies one ownerless entry to a new id for the subject; original untouched; reversible', () => {
    const fx = seed()
    const rawIndexBefore = readFileSync(fx.indexPath)
    const before = snapshot(fx.root)

    const r = run(copyArgs(fx))
    expect(r.err).toBe('')
    expect(r.code).toBe(0)
    const result = JSON.parse(r.out) as { mode: string; newId: string; sourceId: string; indexBackup: string }
    expect(result.mode).toBe('copied')
    expect(result.sourceId).toBe(LEGACY.id)
    expect(result.newId).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/)
    expect(result.newId).not.toBe(LEGACY.id)

    // Index: originals byte-for-byte equal as values, other top-level keys kept, one new owned entry.
    const index = JSON.parse(readFileSync(fx.indexPath, 'utf-8')) as {
      files: Array<Record<string, unknown>>
      extra: unknown
    }
    expect(index.extra).toEqual({ keep: true })
    expect(index.files).toHaveLength(3)
    expect(index.files[0]).toEqual(entryFor(LEGACY))
    expect(index.files[0]).not.toHaveProperty('ownerId')
    expect(index.files[1]).toEqual(entryFor(OWNED))
    expect(index.files[2]).toEqual({
      id: result.newId,
      name: LEGACY.name,
      size: Buffer.byteLength(LEGACY.body),
      createdAt: expect.any(String),
      updatedAt: expect.any(String),
      checksum: checksum(LEGACY.body),
      ownerId: SUBJECT,
      legacyCopyOf: LEGACY.id,
    })

    // Bytes: copy equals original; original blob unchanged; pre-copy index kept verbatim.
    expect(readFileSync(join(fx.filesDir, result.newId), 'utf-8')).toBe(LEGACY.body)
    expect(readFileSync(join(fx.filesDir, LEGACY.id), 'utf-8')).toBe(LEGACY.body)
    expect(result.indexBackup).toBe(`${fx.indexPath}.pre-copy-${result.newId}.bak`)
    expect(readFileSync(result.indexBackup).equals(rawIndexBefore)).toBe(true)

    // Nothing else changed and no temp files were left behind.
    const after = snapshot(fx.root)
    const changed = Object.keys(after).filter((k) => after[k] !== before[k])
    expect(changed.sort()).toEqual(
      ['data/index.json', `data/index.json.pre-copy-${result.newId}.bak`, `data/files/${result.newId}`].sort(),
    )

    // Reverse: restore the backup and drop the copy → identical to the starting state.
    writeFileSync(fx.indexPath, readFileSync(result.indexBackup))
    unlinkSync(join(fx.filesDir, result.newId))
    unlinkSync(result.indexBackup)
    expect(snapshot(fx.root)).toEqual(before)
  })

  test('refuses to copy the same source to the same owner twice', () => {
    const fx = seed()
    expect(run(copyArgs(fx)).code).toBe(0)
    expect(expectRefusedUnchanged(fx, copyArgs(fx))).toContain('already copied')
  })

  test('never clobbers an existing path at the new id', () => {
    const fx = seed()
    const fixedId = '00000000-0000-4000-8000-00000000c10b'
    writeFileSync(join(fx.filesDir, fixedId), 'orphan bytes that must survive')
    const before = snapshot(fx.root)
    expect(() =>
      copyLegacyFile({
        dataDir: fx.dataDir,
        sourceId: LEGACY.id,
        ownerId: SUBJECT,
        checksum: checksum(LEGACY.body),
        generateId: () => fixedId,
      }),
    ).toThrow()
    expect(snapshot(fx.root)).toEqual(before)
    expect(readFileSync(join(fx.filesDir, fixedId), 'utf-8')).toBe('orphan bytes that must survive')
  })

  test('refuses a generated id that already exists in the index', () => {
    const fx = seed()
    const before = snapshot(fx.root)
    expect(() =>
      copyLegacyFile({
        dataDir: fx.dataDir,
        sourceId: LEGACY.id,
        ownerId: SUBJECT,
        checksum: checksum(LEGACY.body),
        generateId: () => OWNED.id,
      }),
    ).toThrow('generated id is unusable')
    expect(snapshot(fx.root)).toEqual(before)
  })
})

describe('CROW-282 copy-legacy-file — refusals leave everything unchanged', () => {
  const usage: Array<[string, (fx: Fixture) => string[]]> = [
    [
      '--copy without --owner',
      (fx) => ['--data-dir', fx.dataDir, '--copy', LEGACY.id, '--checksum', checksum(LEGACY.body)],
    ],
    ['--copy without --checksum', (fx) => ['--data-dir', fx.dataDir, '--copy', LEGACY.id, '--owner', SUBJECT]],
    ['--owner without --copy', (fx) => ['--data-dir', fx.dataDir, '--owner', SUBJECT]],
    ['unknown flag', (fx) => ['--data-dir', fx.dataDir, '--force', 'yes']],
    ['repeated flag', (fx) => [...copyArgs(fx), '--owner', 'someone-else']],
    ['flag without value', (fx) => ['--data-dir', fx.dataDir, '--copy']],
    ['empty --data-dir (would mean the current directory)', () => ['--data-dir', '']],
    ['empty --data-dir with --copy', (fx) => ['--data-dir', '', ...copyArgs(fx).slice(2)]],
  ]
  for (const [label, argv] of usage) {
    test(`usage error: ${label}`, () => {
      const fx = seed()
      expectRefusedUnchanged(fx, argv(fx), 2)
    })
  }

  const refused: Array<[string, (fx: Fixture) => string[]]> = [
    ['wrong checksum', (fx) => copyArgs(fx, LEGACY.id, SUBJECT, checksum('something else'))],
    ['malformed checksum', (fx) => copyArgs(fx, LEGACY.id, SUBJECT, 'ABCDEF0123456789')],
    ['source already owned', (fx) => copyArgs(fx, OWNED.id, SUBJECT, checksum(OWNED.body))],
    ['unknown source id', (fx) => copyArgs(fx, '00000000-0000-4000-8000-00000000dead')],
    ['path-escaping source id', (fx) => copyArgs(fx, '../index.json')],
    ['dot source id', (fx) => copyArgs(fx, '.')],
    ['reserved owner __api-key__', (fx) => copyArgs(fx, LEGACY.id, '__api-key__')],
    ['reserved owner __anonymous__', (fx) => copyArgs(fx, LEGACY.id, '__anonymous__')],
    ['padded owner', (fx) => copyArgs(fx, LEGACY.id, ` ${SUBJECT}`)],
    ['owner with control char', (fx) => copyArgs(fx, LEGACY.id, `${SUBJECT}\n`)],
  ]
  for (const [label, argv] of refused) {
    test(`refused: ${label}`, () => {
      const fx = seed()
      expectRefusedUnchanged(fx, argv(fx))
    })
  }
})

describe('CROW-282 copy-legacy-file — fails closed on malformed sources', () => {
  const malformed: Array<[string, (fx: Fixture) => void]> = [
    [
      'legacy bytes tampered (same size)',
      (fx) => writeFileSync(join(fx.filesDir, LEGACY.id), LEGACY.body.toUpperCase()),
    ],
    ['legacy bytes truncated', (fx) => writeFileSync(join(fx.filesDir, LEGACY.id), LEGACY.body.slice(1))],
    ['legacy bytes missing', (fx) => unlinkSync(join(fx.filesDir, LEGACY.id))],
    [
      'legacy blob is a symlink outside the data dir',
      (fx) => {
        const outside = join(fx.root, 'outside')
        writeFileSync(outside, LEGACY.body) // identical bytes: only the symlink makes it invalid
        unlinkSync(join(fx.filesDir, LEGACY.id))
        symlinkSync(outside, join(fx.filesDir, LEGACY.id))
      },
    ],
    [
      'files/ is a symlink',
      (fx) => {
        const elsewhere = join(fx.root, 'elsewhere')
        mkdirSync(elsewhere)
        for (const f of [LEGACY, OWNED]) writeFileSync(join(elsewhere, f.id), f.body)
        rmSync(fx.filesDir, { recursive: true })
        symlinkSync(elsewhere, fx.filesDir)
      },
    ],
    [
      'index.json is a symlink',
      (fx) => {
        const real = join(fx.root, 'real-index.json')
        writeFileSync(real, readFileSync(fx.indexPath))
        unlinkSync(fx.indexPath)
        symlinkSync(real, fx.indexPath)
      },
    ],
    ['index.json missing', (fx) => unlinkSync(fx.indexPath)],
    ['index.json not JSON', (fx) => fx.writeIndex('{"files": [')],
    ['index.json not UTF-8', (fx) => writeFileSync(fx.indexPath, Buffer.from([0x7b, 0xff, 0x7d]))],
    ['files is not an array', (fx) => fx.writeIndex({ files: {} })],
    [
      'entry id escapes files/',
      (fx) => fx.writeIndex({ files: [entryFor(LEGACY), { ...entryFor(OWNED), id: '../x' }] }),
    ],
    ['duplicate ids', (fx) => fx.writeIndex({ files: [entryFor(LEGACY), entryFor(LEGACY)] })],
    ['ownerId null', (fx) => fx.writeIndex({ files: [entryFor(LEGACY), { ...entryFor(OWNED), ownerId: null }] })],
    ['negative size', (fx) => fx.writeIndex({ files: [{ ...entryFor(LEGACY), size: -1 }] })],
    ['bad checksum format', (fx) => fx.writeIndex({ files: [{ ...entryFor(LEGACY), checksum: 'nope' }] })],
    [
      'legacyCopyOf not an id',
      (fx) => fx.writeIndex({ files: [entryFor(LEGACY), { ...entryFor(OWNED), legacyCopyOf: 7 }] }),
    ],
  ]
  for (const [label, corrupt] of malformed) {
    test(`copy refused: ${label}`, () => {
      const fx = seed()
      corrupt(fx)
      expectRefusedUnchanged(fx, copyArgs(fx))
    })
  }

  test('read-only listing also refuses a malformed index, writing nothing', () => {
    const fx = seed()
    fx.writeIndex({ files: [entryFor(LEGACY), { ...entryFor(OWNED), id: '../x' }] })
    expectRefusedUnchanged(fx, ['--data-dir', fx.dataDir])
  })

  test('the API also refuses an empty data dir instead of using the current directory', () => {
    expect(() => listLegacyFiles('')).toThrow('must not be empty')
  })

  for (const field of [{ format: 2 }, { deletedAt: STAMP }]) {
    test(`copy refused: source entry has unknown field ${Object.keys(field)[0]}`, () => {
      const fx = seed()
      fx.writeIndex({ files: [{ ...entryFor(LEGACY), ...field }, entryFor(OWNED)] })
      expect(expectRefusedUnchanged(fx, copyArgs(fx))).toContain(Object.keys(field)[0]!)
    })
  }
})

const direct = (fx: Fixture) => ({
  dataDir: fx.dataDir,
  sourceId: LEGACY.id,
  ownerId: SUBJECT,
  checksum: checksum(LEGACY.body),
})
const lockPath = (fx: Fixture) => `${fx.indexPath}.lock`
const indexIds = (fx: Fixture) =>
  (JSON.parse(readFileSync(fx.indexPath, 'utf-8')) as { files: Array<{ id: string }> }).files.map((f) => f.id)
const caught = (fn: () => unknown): Error => {
  try {
    fn()
  } catch (err) {
    return err as Error
  }
  throw new Error('expected a throw')
}

describe('CROW-282 copy-legacy-file — permissions, ownership, locking', () => {
  for (const mask of [0o000, 0o277]) {
    test.skipIf(process.platform === 'win32')(`every file it writes is 0600 (umask ${mask.toString(8)})`, () => {
      const fx = seed()
      const previous = process.umask(mask)
      let r: ReturnType<typeof run>
      try {
        r = run(copyArgs(fx))
      } finally {
        process.umask(previous)
      }
      expect(r.code).toBe(0)
      const { newId, indexBackup } = JSON.parse(r.out) as { newId: string; indexBackup: string }
      for (const p of [fx.indexPath, indexBackup, join(fx.filesDir, newId)]) {
        expect(lstatSync(p).mode & 0o777).toBe(0o600)
      }
    })
  }

  test.skipIf(process.platform === 'win32')('refuses to run as an OS user other than the owner of index.json', () => {
    const fx = seed()
    const before = snapshot(fx.root)
    expect(() => copyLegacyFile({ ...direct(fx), euid: process.geteuid!() + 1 })).toThrow("run as the server's OS user")
    expect(snapshot(fx.root)).toEqual(before)
  })

  test('refuses while index.json.lock exists, leaving the lock alone', () => {
    const fx = seed()
    writeFileSync(lockPath(fx), '')
    expect(expectRefusedUnchanged(fx, copyArgs(fx))).toContain('index.json.lock exists')
    expect(existsSync(lockPath(fx))).toBe(true)
  })

  test('a second run during the first is refused; the first completes and releases the lock', () => {
    const fx = seed()
    let second: Error | undefined
    const first = copyLegacyFile({
      ...direct(fx),
      generateId: () => {
        second = caught(() => copyLegacyFile({ ...direct(fx), ownerId: 'crow282-synthetic-carol' }))
        return crypto.randomUUID()
      },
    })
    expect(second).toBeInstanceOf(CopyError)
    expect(second!.message).toContain('index.json.lock exists')
    expect(indexIds(fx)).toEqual([LEGACY.id, OWNED.id, first.newId])
    expect(existsSync(lockPath(fx))).toBe(false)
  })

  test('a failed cleanup is reported with the original error, and the rest is still cleaned up', () => {
    const fx = seed()
    const before = snapshot(fx.root)
    const fixedId = '00000000-0000-4000-8000-00000000c1ea'
    const tmpIndex = `${fx.indexPath}.${fixedId}.tmp`
    const err = caught(() =>
      copyLegacyFile({
        ...direct(fx),
        generateId: () => {
          unlinkSync(lockPath(fx)) // the lock vanishes, so removing it will fail
          mkdirSync(tmpIndex) // and the temp index cannot be created
          return fixedId
        },
      }),
    )
    expect(err.message).toContain('cleanup also failed')
    expect(err.message).toContain(`remove ${lockPath(fx)}`)
    expect((err.cause as NodeJS.ErrnoException).code).toBe('EEXIST')
    rmSync(tmpIndex, { recursive: true })
    expect(snapshot(fx.root)).toEqual(before) // blob and backup were removed despite the lock failure
  })

  test('a failure after index.json was replaced reports that the copy was made, with its newId', () => {
    const fx = seed()
    const fixedId = '00000000-0000-4000-8000-00000000c0de'
    const err = caught(() =>
      copyLegacyFile({
        ...direct(fx),
        generateId: () => {
          unlinkSync(lockPath(fx))
          return fixedId
        },
      }),
    )
    expect(err).toBeInstanceOf(CommittedError)
    expect((err as CommittedError).result.newId).toBe(fixedId)
    expect(err.message).toContain(`copied as ${fixedId}`)
    expect(indexIds(fx)).toEqual([LEGACY.id, OWNED.id, fixedId])
  })
})

describe('CROW-282 copy-legacy-file — unrelated index data', () => {
  test('keeps unrelated fields, entries and the trailing newline byte-for-byte', () => {
    const fx = seed()
    const doc = {
      version: 3,
      files: [entryFor(LEGACY), { ...entryFor(OWNED), future: { tags: ['é', ' '], ratio: 0.1, none: null } }],
      extra: { keep: true },
    }
    const original = `${JSON.stringify(doc, null, 2)}\n`
    fx.writeIndex(original)
    const r = run(copyArgs(fx))
    expect(r.code).toBe(0)
    const after = readFileSync(fx.indexPath, 'utf-8')
    const parsed = JSON.parse(after) as { files: Array<{ id: string }> }
    expect(parsed.files.at(-1)!.id).toBe((JSON.parse(r.out) as { newId: string }).newId)
    expect(`${JSON.stringify({ ...parsed, files: parsed.files.slice(0, -1) }, null, 2)}\n`).toBe(original)
  })

  const canonical = JSON.stringify({ files: [entryFor(LEGACY), entryFor(OWNED)], big: 0 }, null, 2)
  const lossy: Array<[string, string]> = [
    ['integer beyond 2^53', canonical.replace('"big": 0', '"big": 9007199254740993')],
    ['duplicate key', canonical.replace('"big": 0', '"big": 0,\n  "big": 1')],
    ['number formatting', canonical.replace('"big": 0', '"big": 1.0')],
    ['not in the server format', JSON.stringify(JSON.parse(canonical))],
  ]
  for (const [label, text] of lossy) {
    test(`copy refused when index.json cannot round-trip: ${label}`, () => {
      const fx = seed()
      fx.writeIndex(text)
      expect(expectRefusedUnchanged(fx, copyArgs(fx))).toContain('round-trip')
    })
  }
})
