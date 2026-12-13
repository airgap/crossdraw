import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { chmod, link, lstat, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { writeArtworkFile } from '../electron/artwork-file'

describe('verified desktop artwork writes', () => {
  let directory: string
  let target: string
  const original = Uint8Array.of(30, 90, 45, 10)
  const revision = Uint8Array.from({ length: 700013 }, (_, i) => i % 251)

  beforeEach(async () => {
    directory = await mkdtemp(join(tmpdir(), 'crossdraw-save-'))
    target = join(directory, 'study.crow')
  })
  afterEach(async () => {
    await rm(directory, { recursive: true, force: true })
  })
  test('new file and replacement preserve bytes, permission bits and clean staging files', async () => {
    await writeArtworkFile(target, original.buffer)
    expect(new Uint8Array(await readFile(target))).toEqual(original)
    await chmod(target, 0o640)
    const prior = await lstat(target)
    await writeArtworkFile(target, revision.buffer)
    const current = await lstat(target)
    expect(current.ino).not.toBe(prior.ino)
    expect(current.mode & 0o777).toBe(prior.mode & 0o777)
    expect(new Uint8Array(await readFile(target))).toEqual(revision)
    expect(await readdir(directory)).toEqual(['study.crow'])
  })
  test('copies protect existing paths, hard links, and symlinks even when their names differ', async () => {
    await writeFile(target, original)
    const alias = join(directory, 'alias.crow')
    const symbolic = join(directory, 'symbolic.crow')
    const copy = join(directory, 'copy.crow')
    await link(target, alias)
    await symlink(target, symbolic)
    await expect(writeArtworkFile(target, revision.buffer, true)).rejects.toThrow('new filename')
    await expect(writeArtworkFile(alias, revision.buffer, true)).rejects.toThrow('new filename')
    await expect(writeArtworkFile(symbolic, revision.buffer, true)).rejects.toThrow('regular file')
    await expect(writeArtworkFile(symbolic, revision.buffer)).rejects.toThrow('regular file')
    expect((await lstat(symbolic)).isSymbolicLink()).toBe(true)
    await writeArtworkFile(copy, revision.buffer, true)
    expect(new Uint8Array(await readFile(copy))).toEqual(revision)
    expect(new Uint8Array(await readFile(target))).toEqual(original)
  })
  test('failed or empty writes leave the previous drawing and no stage files', async () => {
    await writeFile(target, original)
    await expect(writeArtworkFile(target, new ArrayBuffer(0))).rejects.toThrow('empty artwork')
    await chmod(target, 0o400)
    await expect(writeArtworkFile(target, revision.buffer)).rejects.toThrow('read-only')
    expect(new Uint8Array(await readFile(target))).toEqual(original)
    expect(await readdir(directory)).toEqual(['study.crow'])
  })
  test('concurrent Save Copy attempts publish only the first complete file', async () => {
    const results = await Promise.allSettled([
      writeArtworkFile(target, original.buffer, true),
      writeArtworkFile(target, revision.buffer, true),
    ])
    expect(results.filter((r) => r.status === 'fulfilled')).toHaveLength(1)
    const winning = results[0]!.status === 'fulfilled' ? original : revision
    expect(new Uint8Array(await readFile(target))).toEqual(winning)
    expect(await readdir(directory)).toEqual(['study.crow'])
  })
})
