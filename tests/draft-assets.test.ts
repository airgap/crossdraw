import { IDBFactory, IDBKeyRange } from 'fake-indexeddb'
import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { pack } from 'msgpackr'
import { encodeDocument } from '@/io/file-format'
import {
  exportDraft,
  inventoryDraft,
  linkWarningNeeded,
  listDrafts,
  persistDesktopRecovery,
  prepareDraftExport,
  type DraftInfo,
} from '@/io/session-persist'
import type { DesignDocument } from '@/types'

// CROW-284: recovery export inventory of embedded content versus links and held file access.

const PATH = 'holiday-photo-private.png'
const SECRET = 'grant-credential-7f3a'

const globals = ['indexedDB', 'IDBKeyRange'].map(
  (name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)] as const,
)
beforeEach(() => {
  Object.assign(globalThis, { indexedDB: new IDBFactory(), IDBKeyRange })
})
afterEach(() => {
  for (const [name, descriptor] of globals) {
    if (descriptor) Object.defineProperty(globalThis, name, descriptor)
    else Reflect.deleteProperty(globalThis, name)
  }
})

const base = {
  visible: true,
  locked: false,
  opacity: 1,
  blendMode: 'normal',
  transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
}

function raster(id: string, chunk: string) {
  return { ...base, type: 'raster', id, name: 'Paint', imageChunkId: chunk, width: 1, height: 1 }
}

function smart(id: string, linked: boolean, copy = true) {
  return {
    ...base,
    type: 'smart-object',
    id,
    name: 'Image',
    sourceType: linked ? 'linked' : 'embedded',
    cachedWidth: 1,
    cachedHeight: 1,
    ...(copy ? { embeddedData: { format: 'png', data: 'AAAA', originalWidth: 1, originalHeight: 1 } } : {}),
    ...(linked ? { linkedPath: PATH, linkedHash: `hash-${id}` } : {}),
  }
}

function group(id: string, children: unknown[]) {
  return { ...base, type: 'group', id, name: 'Group', children }
}

function makeDoc(id: string, layers: unknown[], extra: Record<string, unknown> = {}) {
  return {
    id,
    metadata: { title: 'Poster', author: '', created: '', modified: '', colorspace: 'srgb', width: 10, height: 10 },
    artboards: [{ id: `${id}-board`, name: 'A', x: 0, y: 0, width: 10, height: 10, backgroundColor: '#fff', layers }],
    assets: { gradients: [], patterns: [], colors: [] },
    ...extra,
  } as unknown as DesignDocument
}

function encode(doc: DesignDocument) {
  return encodeDocument(doc, () => ({ width: 1, height: 1, data: new Uint8ClampedArray(4) }) as ImageData)
}

// A held grant as the recovery store keeps it: a structured-clone of a file handle plus the file hash.
function grant(id: string, hash = `hash-${id}`) {
  return { file: { kind: 'file', name: PATH, token: SECRET }, hash }
}

function put(key: IDBValidKey, value: unknown) {
  return new Promise<void>((resolve, reject) => {
    const req = indexedDB.open('crossdraw', 1)
    req.onupgradeneeded = () => req.result.createObjectStore('session')
    req.onerror = () => reject(req.error)
    req.onsuccess = () => {
      const db = req.result
      const tx = db.transaction('session', 'readwrite')
      tx.objectStore('session').put(value, key)
      tx.oncomplete = () => {
        db.close()
        resolve()
      }
      tx.onabort = () => {
        db.close()
        reject(tx.error)
      }
    }
  })
}

async function onlyDraft(): Promise<DraftInfo> {
  const drafts = await listDrafts()
  expect(drafts).toHaveLength(1)
  return drafts[0]!
}

async function bytesOf(file: File) {
  return new Uint8Array(await file.arrayBuffer())
}

// Payload for a format version older than the current one, as stored by earlier releases.
function legacyBytes(payload: Record<string, unknown>, version = 2) {
  const body = pack(payload)
  const buffer = new ArrayBuffer(16 + body.byteLength)
  const bytes = new Uint8Array(buffer)
  for (let i = 0; i < 6; i++) bytes[i] = 'DESIGN'.charCodeAt(i)
  const view = new DataView(buffer)
  view.setUint32(6, version, true)
  view.setUint32(12, body.byteLength, true)
  bytes.set(body, 16)
  return buffer
}

describe('draft export inventory', () => {
  test('a draft without links needs no warning and exports its stored bytes unchanged', async () => {
    const doc = makeDoc('doc-plain', [raster('paint', 'chunk-1'), smart('embedded-1', false)])
    const bytes = encode(doc)
    await persistDesktopRecovery(doc, bytes)

    const plan = await prepareDraftExport(await onlyDraft())
    expect(plan).toBeDefined()
    expect(plan!.assets).toEqual({
      pixelImages: 1,
      embeddedImages: 1,
      linkedImages: 0,
      linkedWithoutCopy: 0,
      heldAccess: 0,
      colorProfile: false,
    })
    expect(linkWarningNeeded(plan!.assets)).toBe(false)
    expect(plan!.file.name).toBe('Poster.crow')
    expect(await bytesOf(plan!.file)).toEqual(new Uint8Array(bytes))
    // The existing one-step export still returns the same file.
    expect(await bytesOf((await exportDraft(await onlyDraft()))!)).toEqual(new Uint8Array(bytes))
  })

  test('separates linked images and held access from embedded content without exposing private details', async () => {
    const doc = makeDoc(
      'doc-linked',
      [group('g', [smart('layer-secret-1', true)]), smart('layer-secret-2', true, false), smart('embedded-1', false)],
      { symbols: [{ id: 'sym', name: 'Symbol', layers: [smart('layer-secret-3', true)] }] },
    )
    const bytes = encode(doc)
    await persistDesktopRecovery(doc, bytes)
    const sources = new Map<string, unknown>([
      ['layer-secret-1', grant('layer-secret-1')],
      // The file changed after the grant: this access no longer matches the stored copy.
      ['layer-secret-2', grant('layer-secret-2', 'stale-hash')],
      ['layer-secret-3', grant('layer-secret-3')],
      // A grant for a layer that is not in this revision must not be counted.
      ['layer-secret-gone', grant('layer-secret-gone')],
    ])
    await put(['sources', 'doc-linked'], sources)

    const plan = await prepareDraftExport(await onlyDraft())
    expect(plan!.assets).toEqual({
      pixelImages: 0,
      embeddedImages: 1,
      linkedImages: 3,
      linkedWithoutCopy: 1,
      heldAccess: 2,
      colorProfile: false,
    })
    expect(linkWarningNeeded(plan!.assets)).toBe(true)

    const summary = JSON.stringify(plan!.assets)
    for (const secret of [PATH, SECRET, 'layer-secret', 'hash-', 'doc-linked']) expect(summary).not.toContain(secret)
    expect(Object.isFrozen(plan)).toBe(true)
    expect(Object.isFrozen(plan!.assets)).toBe(true)

    // The summary describes the very bytes handed to the save step.
    const exported = await plan!.file.arrayBuffer()
    expect(new Uint8Array(exported)).toEqual(new Uint8Array(bytes))
    expect(inventoryDraft(exported, sources)).toEqual({ ...plan!.assets })
    // Handles live only in the recovery store, never in the exported file.
    expect(new TextDecoder().decode(exported)).not.toContain(SECRET)
  })

  test('the previous revision is summarized with its own grants, not the latest draft', async () => {
    const first = makeDoc('doc-history', [smart('linked-1', true)])
    const firstBytes = encode(first)
    await persistDesktopRecovery(first, firstBytes)
    await put(['sources', 'doc-history'], new Map([['linked-1', grant('linked-1')]]))
    const second = makeDoc('doc-history', [raster('paint', 'chunk-1')])
    await persistDesktopRecovery(second, encode(second))

    const draft = await onlyDraft()
    expect(draft.previousTime).toBeDefined()

    const latest = await prepareDraftExport(draft)
    expect(latest!.assets.linkedImages).toBe(0)
    expect(latest!.assets.heldAccess).toBe(0)
    expect(latest!.assets.pixelImages).toBe(1)
    expect(linkWarningNeeded(latest!.assets)).toBe(false)

    const earlier = await prepareDraftExport(draft, true)
    expect(earlier!.assets.linkedImages).toBe(1)
    expect(earlier!.assets.heldAccess).toBe(1)
    expect(linkWarningNeeded(earlier!.assets)).toBe(true)
    expect(await bytesOf(earlier!.file)).toEqual(new Uint8Array(firstBytes))
  })

  test('a revision that changed after the list opened is neither summarized nor exported', async () => {
    const doc = makeDoc('doc-stale', [smart('linked-1', true)])
    await persistDesktopRecovery(doc, encode(doc))
    const listed = await onlyDraft()

    const changed = makeDoc('doc-stale', [smart('linked-1', true), smart('linked-2', true)])
    await persistDesktopRecovery(changed, encode(changed))

    expect(await prepareDraftExport(listed)).toBeUndefined()
    expect(await exportDraft(listed)).toBeUndefined()
    // A fresh listing reflects the new revision.
    expect((await prepareDraftExport(await onlyDraft()))!.assets.linkedImages).toBe(2)
  })

  test('older drafts without checksum, document ID or stored grants', async () => {
    const payload = (layers: unknown[]) => ({
      id: 'doc-old',
      metadata: {
        title: 'Old sketch',
        author: '',
        created: '',
        modified: '',
        colorspace: 'srgb',
        width: 10,
        height: 10,
      },
      artboards: [{ id: 'b', name: 'A', x: 0, y: 0, width: 10, height: 10, backgroundColor: '#fff', layers }],
      rasterChunks: { 'chunk-old': { width: 1, height: 1, data: new Uint8Array(4) } },
    })
    const current = legacyBytes(payload([raster('paint', 'chunk-old'), smart('linked-old', true)]))
    const earlier = legacyBytes(payload([raster('paint', 'chunk-old')]))
    await put(['draft', 'doc-old'], current)
    await put(['info', 'doc-old'], { id: 'doc-old', title: 'Old sketch', time: 2000, previousTime: 1000 })
    // Earlier releases stored the previous revision without a `sources` field.
    await put(['previous', 'doc-old'], { bytes: earlier, info: { id: 'doc-old', title: 'Old sketch', time: 1000 } })

    const draft = await onlyDraft()
    const plan = await prepareDraftExport(draft)
    expect(plan!.assets).toEqual({
      pixelImages: 1,
      embeddedImages: 0,
      linkedImages: 1,
      linkedWithoutCopy: 0,
      heldAccess: 0,
      colorProfile: false,
    })
    expect(linkWarningNeeded(plan!.assets)).toBe(true)
    expect(await bytesOf(plan!.file)).toEqual(new Uint8Array(current))

    const previous = await prepareDraftExport(draft, true)
    expect(previous!.assets.linkedImages).toBe(0)
    expect(previous!.assets.heldAccess).toBe(0)
    expect(linkWarningNeeded(previous!.assets)).toBe(false)
    expect(await bytesOf(previous!.file)).toEqual(new Uint8Array(earlier))
  })

  test('a damaged grant record never counts as file access', async () => {
    const doc = makeDoc('doc-damaged', [smart('linked-1', true)])
    const bytes = encode(doc)
    await persistDesktopRecovery(doc, bytes)
    await put(['sources', 'doc-damaged'], { 'linked-1': grant('linked-1') })

    const plan = await prepareDraftExport(await onlyDraft())
    expect(plan!.assets.linkedImages).toBe(1)
    expect(plan!.assets.heldAccess).toBe(0)
    expect(linkWarningNeeded(plan!.assets)).toBe(true)
    expect(inventoryDraft(bytes, null).heldAccess).toBe(0)
    expect(inventoryDraft(bytes, new Map([['linked-1', { file: null, hash: 'hash-linked-1' }]])).heldAccess).toBe(0)
  })

  test('finds content in masks, animation cels and the color profile', async () => {
    const masked = { ...raster('paint', 'chunk-1'), mask: smart('mask-image', false) }
    const doc = makeDoc('doc-deep', [masked], {
      metadata: {
        title: 'Deep',
        author: '',
        created: '',
        modified: '',
        colorspace: 'srgb',
        width: 10,
        height: 10,
        iccProfile: { name: 'Profile', data: new Uint8Array([1, 2, 3]) },
      },
    })
    doc.artboards[0]!.animation = { cels: { frame: [smart('cel-link', true)] } } as never
    const assets = inventoryDraft(encode(doc))
    expect(assets).toEqual({
      pixelImages: 1,
      embeddedImages: 1,
      linkedImages: 1,
      linkedWithoutCopy: 0,
      heldAccess: 0,
      colorProfile: true,
    })
  })
})
