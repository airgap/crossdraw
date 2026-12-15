/**
 * CROW-282 — cloud file ownership regression test.
 *
 * Launches an isolated copy of server/{main,auth,ws}.ts from an OS temp directory as a Bun
 * subprocess bound to 127.0.0.1. The copy resolves its data dir relative to itself, so all
 * storage lands in a private temp `app/data` that is seeded with one synthetic legacy file and
 * removed afterwards. The subprocess gets a minimal explicit env (nothing inherited from the
 * caller), so it can only see the synthetic issuer, audience, JWKS URL and API key set here.
 *
 * Identity: an ephemeral RSA key pair is generated in memory; its public half is served by an
 * in-process JWKS server on 127.0.0.1, and synthetic users get valid RS256 tokens signed with
 * it. No forged, expired or otherwise invalid credentials are used.
 *
 * Network: the only HTTP traffic is to those two loopback servers. Every API call goes through
 * `makeClient`, which refuses any URL that is not the isolated server's loopback origin, and
 * redirects are never followed. The repo's server sources are read, never modified.
 *
 * Contract checked (CROW-282):
 *  - signed-in users have separate file lists and cannot read, inspect, modify or delete each
 *    other's files (refusal is 403 or 404; nothing about the file leaks and it stays intact);
 *  - an owner can open, PUT and delete its own files (a plain PUT without If-Match, as the
 *    current client sends, still works);
 *  - the legacy workspace (X-API-Key in key mode, anonymous in dev mode) keeps its
 *    pre-existing unowned files and stays separate from signed-in users;
 *  - GET returns a quoted strong ETag; PUT with a matching If-Match succeeds; PUT with a stale
 *    If-Match returns 412 and the server keeps the newer copy;
 *  - prototype shares (/api/shares, /share/:slug): owners list and revoke their own shares and
 *    nobody else's; a plain link opens the viewer; view links refuse /data; edit links return
 *    the document and room; passwords gate the viewer through the server's own form and
 *    protected edit data; expired links answer 410 and drop out of the owner's list;
 *  - team libraries (/api/libraries): readable by other signed-in users, but only the
 *    publisher may update or delete them.
 */
import { afterAll, beforeAll, describe, expect, test } from 'bun:test'
import type { Subprocess } from 'bun'
import { createHash } from 'crypto'
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'fs'
import { tmpdir } from 'os'
import { join, resolve } from 'path'
import { copyLegacyFile, listLegacyFiles } from '../server/copy-legacy-file'

// ── Constants ──

const SERVER_SRC = resolve(import.meta.dir, '..', 'server')
const SERVER_FILES = ['main.ts', 'auth.ts', 'ws.ts'] as const
const LOOPBACK = '127.0.0.1'
/** Synthetic issuer/audience: compared as strings by the server, never contacted. */
const ISSUER = 'https://issuer.crow-282.invalid'
const AUDIENCE = 'crossdraw-crow-282-test'
const STARTUP_TIMEOUT_MS = 15_000
const REQUEST_TIMEOUT_MS = 5_000
const HOOK_TIMEOUT_MS = 30_000

/** A file that existed before CROW-282: stored without any ownerId. */
const LEGACY_FILE = {
  id: '00000000-0000-4000-8000-000000000282',
  name: 'Legacy workspace.crow',
  body: 'CROW-282 synthetic legacy document (pre-ownership)',
}

interface SyntheticUser {
  sub: string
  email: string
  name: string
}

const ALICE: SyntheticUser = {
  sub: 'crow282-synthetic-alice',
  email: 'alice@crow-282.invalid',
  name: 'Synthetic Alice',
}
const BOB: SyntheticUser = { sub: 'crow282-synthetic-bob', email: 'bob@crow-282.invalid', name: 'Synthetic Bob' }

// ── Small utilities ──

const encoder = new TextEncoder()
const decoder = new TextDecoder()
const bytesOf = (text: string) => encoder.encode(text)
const textOf = (bytes: Uint8Array): string => decoder.decode(bytes)
const b64url = (bytes: Uint8Array): string => Buffer.from(bytes).toString('base64url')
const unique = (label: string): string => `CROW-282 ${label} ${crypto.randomUUID()}`

/** RFC 7232 strong entity tag: quoted, no W/ prefix. */
const STRONG_ETAG = /^"[\x21\x23-\x7E]*"$/

// ── Ephemeral loopback identity provider ──

interface SyntheticIdp {
  jwksUrl: string
  hits: () => number
  sign: (user: SyntheticUser) => Promise<string>
  stop: () => void
}

async function startSyntheticIdp(): Promise<SyntheticIdp> {
  const kid = `crow-282-${crypto.randomUUID()}`
  const { publicKey, privateKey } = (await crypto.subtle.generateKey(
    { name: 'RSASSA-PKCS1-v1_5', modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: 'SHA-256' },
    true,
    ['sign', 'verify'],
  )) as CryptoKeyPair
  const pub = await crypto.subtle.exportKey('jwk', publicKey)
  const jwks = JSON.stringify({ keys: [{ kty: 'RSA', kid, use: 'sig', alg: 'RS256', n: pub.n, e: pub.e }] })

  let hits = 0
  const server = Bun.serve({
    hostname: LOOPBACK,
    port: 0,
    fetch(req) {
      const { pathname } = new URL(req.url)
      if (req.method === 'GET' && pathname === '/.well-known/jwks.json') {
        hits++
        return new Response(jwks, { headers: { 'Content-Type': 'application/json' } })
      }
      return new Response('Not found', { status: 404 })
    },
  })
  const jwksUrl = new URL('/.well-known/jwks.json', server.url).href

  async function sign(user: SyntheticUser): Promise<string> {
    const now = Math.floor(Date.now() / 1000)
    const header = { alg: 'RS256', typ: 'JWT', kid }
    const payload = {
      iss: ISSUER,
      aud: AUDIENCE,
      sub: user.sub,
      email: user.email,
      name: user.name,
      iat: now,
      nbf: now,
      exp: now + 15 * 60,
    }
    const input = `${b64url(bytesOf(JSON.stringify(header)))}.${b64url(bytesOf(JSON.stringify(payload)))}`
    const signature = await crypto.subtle.sign('RSASSA-PKCS1-v1_5', privateKey, bytesOf(input))
    return `${input}.${b64url(new Uint8Array(signature))}`
  }

  return { jwksUrl, hits: () => hits, sign, stop: () => server.stop(true) }
}

// ── Isolated server lifecycle ──

interface IsolatedServer {
  base: string
  root: string
  dataDir: string
  output: () => string
  stop: () => Promise<void>
}

function seedLegacyWorkspace(dataDir: string): void {
  const filesDir = join(dataDir, 'files')
  mkdirSync(filesDir, { recursive: true })
  const body = bytesOf(LEGACY_FILE.body)
  writeFileSync(join(filesDir, LEGACY_FILE.id), body)
  const stamp = '2026-01-01T00:00:00.000Z'
  const entry = {
    id: LEGACY_FILE.id,
    name: LEGACY_FILE.name,
    size: body.length,
    createdAt: stamp,
    updatedAt: stamp,
    checksum: createHash('sha256').update(body).digest('hex').slice(0, 16),
  }
  writeFileSync(join(dataDir, 'index.json'), JSON.stringify({ files: [entry] }, null, 2), 'utf-8')
}

function reserveLoopbackPort(): number {
  const probe = Bun.serve({ hostname: LOOPBACK, port: 0, fetch: () => new Response(null, { status: 404 }) })
  const port = Number(probe.url.port)
  probe.stop(true)
  return port
}

async function collect(stream: ReadableStream<Uint8Array>, into: string[]): Promise<void> {
  const reader = stream.getReader()
  const dec = new TextDecoder()
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    into.push(dec.decode(value, { stream: true }))
  }
}

function isRunning(proc: Subprocess): boolean {
  return proc.exitCode === null && proc.signalCode === null
}

async function terminate(proc: Subprocess): Promise<void> {
  if (isRunning(proc)) proc.kill('SIGTERM')
  const exited = await Promise.race([proc.exited.then(() => true), Bun.sleep(3_000).then(() => false)])
  if (!exited) {
    proc.kill('SIGKILL')
    await proc.exited
  }
}

async function waitForHealth(base: string, proc: Subprocess): Promise<boolean> {
  const deadline = Date.now() + STARTUP_TIMEOUT_MS
  while (Date.now() < deadline) {
    if (!isRunning(proc)) return false
    try {
      const res = await fetch(`${base}/health`, { redirect: 'manual', signal: AbortSignal.timeout(1_000) })
      const body = await res.text()
      if (res.status === 200 && body.includes('crossdraw-server')) return true
    } catch {
      // not listening yet
    }
    await Bun.sleep(50)
  }
  return false
}

async function launchIsolatedServer(opts: { apiKey?: string; jwksUrl: string }): Promise<IsolatedServer> {
  if (new URL(opts.jwksUrl).hostname !== LOOPBACK) throw new Error('JWKS must be loopback-only')

  const root = realpathSync(mkdtempSync(join(tmpdir(), 'crow-282-')))
  try {
    const appDir = join(root, 'app')
    const serverDir = join(appDir, 'server')
    const dataDir = join(appDir, 'data')
    mkdirSync(serverDir, { recursive: true })
    for (const file of SERVER_FILES) copyFileSync(join(SERVER_SRC, file), join(serverDir, file))
    mkdirSync(join(appDir, 'dist'))
    writeFileSync(join(appDir, 'dist', 'index.html'), '<head><script src="./assets/entry.js"></script></head>')
    seedLegacyWorkspace(dataDir)
    mkdirSync(join(root, 'home'))
    mkdirSync(join(root, 'tmp'))

    // Explicit env only: nothing (proxies, real keys, real JWKS URLs) is inherited.
    const env: Record<string, string> = {
      HOME: join(root, 'home'),
      TMPDIR: join(root, 'tmp'),
      BUN_RUNTIME_TRANSPILER_CACHE_PATH: '0',
      NO_COLOR: '1',
      CROSSDRAW_JWKS_URL: opts.jwksUrl,
      CROSSDRAW_JWT_ISSUER: ISSUER,
      CROSSDRAW_JWT_AUDIENCE: AUDIENCE,
    }
    if (opts.apiKey) env['CROSSDRAW_API_KEY'] = opts.apiKey

    let lastOutput = ''
    for (let attempt = 0; attempt < 3; attempt++) {
      const port = reserveLoopbackPort()
      const proc = Bun.spawn(
        [process.execPath, '--no-install', join(serverDir, 'main.ts'), '--host', LOOPBACK, '--port', String(port)],
        { cwd: appDir, env, stdin: 'ignore', stdout: 'pipe', stderr: 'pipe' },
      )
      // Server logs are captured in memory only; surfaced solely if startup fails.
      const chunks: string[] = []
      const drained = Promise.all([collect(proc.stdout, chunks), collect(proc.stderr, chunks)])
      const base = `http://${LOOPBACK}:${port}`

      if (await waitForHealth(base, proc)) {
        return {
          base,
          root,
          dataDir,
          output: () => chunks.join(''),
          stop: async () => {
            await terminate(proc)
            await drained
            rmSync(root, { recursive: true, force: true })
          },
        }
      }
      await terminate(proc)
      await drained
      lastOutput = chunks.join('')
    }
    throw new Error(`Isolated CROW-282 server failed to start:\n${lastOutput}`)
  } catch (err) {
    rmSync(root, { recursive: true, force: true })
    throw err
  }
}

async function waitForOutput(server: IsolatedServer, needle: string): Promise<string> {
  const deadline = Date.now() + 2_000
  while (!server.output().includes(needle) && Date.now() < deadline) await Bun.sleep(25)
  return server.output()
}

// ── Private API client ──

interface Principal {
  label: string
  headers: Record<string, string>
}

interface ApiResult {
  status: number
  headers: Headers
  bytes: Uint8Array
}

function makeClient(server: IsolatedServer) {
  const origin = new URL(server.base).origin
  return async function api(
    who: Principal,
    method: string,
    path: string,
    init: { body?: Uint8Array<ArrayBuffer>; headers?: Record<string, string> } = {},
  ): Promise<ApiResult> {
    const url = new URL(path, server.base)
    if (url.origin !== origin || url.hostname !== LOOPBACK) {
      throw new Error(`Refusing request outside the isolated server: ${url.origin}`)
    }
    const res = await fetch(url, {
      method,
      headers: { ...who.headers, ...init.headers },
      body: init.body,
      redirect: 'manual',
      signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
    })
    return { status: res.status, headers: res.headers, bytes: new Uint8Array(await res.arrayBuffer()) }
  }
}

type Api = ReturnType<typeof makeClient>

async function upload(api: Api, who: Principal, name: string, content: string): Promise<{ id: string; name: string }> {
  const res = await api(who, 'POST', '/api/files', {
    body: bytesOf(content),
    headers: { 'Content-Type': 'application/octet-stream', 'X-File-Name': name },
  })
  expect(res.status).toBe(201)
  const entry = JSON.parse(textOf(res.bytes)) as { id: string; name: string }
  expect(entry.id).toMatch(/^[a-z0-9-]+$/)
  return entry
}

async function listIds(api: Api, who: Principal): Promise<string[]> {
  const res = await api(who, 'GET', '/api/files')
  expect(res.status).toBe(200)
  return (JSON.parse(textOf(res.bytes)) as { id: string }[]).map((f) => f.id)
}

async function open(api: Api, who: Principal, id: string): Promise<{ text: string; etag: string | null }> {
  const res = await api(who, 'GET', `/api/files/${id}`)
  expect(res.status).toBe(200)
  return { text: textOf(res.bytes), etag: res.headers.get('ETag') }
}

async function put(api: Api, who: Principal, id: string, content: string, headers: Record<string, string> = {}) {
  return api(who, 'PUT', `/api/files/${id}`, {
    body: bytesOf(content),
    headers: { 'Content-Type': 'application/octet-stream', ...headers },
  })
}

/** A refusal must be 404 and must not echo the protected content. */
function expectRefused(res: ApiResult, secret: string): void {
  expect(res.status).toBe(404)
  expect(textOf(res.bytes)).not.toContain(secret)
}

function expectDeleted(res: ApiResult): void {
  expect([200, 204]).toContain(res.status)
}

// ── Shared synthetic identity provider ──

let idp: SyntheticIdp | undefined

beforeAll(async () => {
  idp = await startSyntheticIdp()
}, HOOK_TIMEOUT_MS)

afterAll(() => {
  idp?.stop()
  idp = undefined
})

async function signIn(user: SyntheticUser): Promise<Principal> {
  return { label: user.name, headers: { Authorization: `Bearer ${await idp!.sign(user)}` } }
}

// ── API key mode ──

describe('CROW-282 cloud ownership — API key mode (isolated loopback server)', () => {
  const apiKey = `crow-282-synthetic-key-${crypto.randomUUID()}`
  const legacy: Principal = { label: 'legacy API key', headers: { 'X-API-Key': apiKey } }
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal
  let bob: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ apiKey, jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
    bob = await signIn(BOB)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  test('runs from a private temp copy, bound to loopback, with API auth enabled', async () => {
    expect(new URL(server!.base).hostname).toBe(LOOPBACK)
    expect(server!.root.startsWith(realpathSync(tmpdir()))).toBe(true)
    const log = await waitForOutput(server!, 'API auth:')
    expect(log).toContain(`Cloud storage: ${server!.dataDir}`)
    expect(log).toContain('API auth: enabled')
  })

  test('synthetic users are verified against the loopback JWKS', async () => {
    expect(new URL(idp!.jwksUrl).hostname).toBe(LOOPBACK)
    const res = await api(alice, 'GET', '/api/files')
    expect(res.status).toBe(200)
    expect(idp!.hits()).toBeGreaterThan(0)
  })

  test('two users have separate file lists', async () => {
    const a = await upload(api, alice, 'Alice list.crow', unique('alice list'))
    const b = await upload(api, bob, 'Bob list.crow', unique('bob list'))

    const aliceIds = await listIds(api, alice)
    const bobIds = await listIds(api, bob)
    expect(aliceIds).toContain(a.id)
    expect(aliceIds).not.toContain(b.id)
    expect(bobIds).toContain(b.id)
    expect(bobIds).not.toContain(a.id)
  })

  test("a user cannot read or inspect another user's file", async () => {
    const secret = unique('alice private')
    const a = await upload(api, alice, 'Alice private.crow', secret)

    expectRefused(await api(bob, 'GET', `/api/files/${a.id}`), secret)
    expectRefused(await api(bob, 'GET', `/api/files/${a.id}/meta`), 'Alice private.crow')
  })

  test("a user cannot modify or delete another user's file, which stays intact", async () => {
    const original = unique('alice original')
    const a = await upload(api, alice, 'Alice keep.crow', original)
    const metaBefore = await api(alice, 'GET', `/api/files/${a.id}/meta`)
    expect(metaBefore.status).toBe(200)

    expectRefused(await put(api, bob, a.id, unique('bob overwrite'), { 'X-File-Name': 'Bob took it.crow' }), original)
    expectRefused(await api(bob, 'DELETE', `/api/files/${a.id}`), original)

    expect((await open(api, alice, a.id)).text).toBe(original)
    const metaAfter = await api(alice, 'GET', `/api/files/${a.id}/meta`)
    expect(metaAfter.status).toBe(200)
    expect(JSON.parse(textOf(metaAfter.bytes))).toEqual(JSON.parse(textOf(metaBefore.bytes)))
    expect(await listIds(api, alice)).toContain(a.id)
    expect(await listIds(api, bob)).not.toContain(a.id)
  })

  test('an owner can open, PUT and delete its own file', async () => {
    const v1 = unique('alice own v1')
    const a = await upload(api, alice, 'Alice own.crow', v1)
    expect((await open(api, alice, a.id)).text).toBe(v1)

    // Plain PUT without If-Match, as the current cloud client sends.
    const v2 = unique('alice own v2')
    const updated = await put(api, alice, a.id, v2, { 'X-File-Name': 'Alice own renamed.crow' })
    expect(updated.status).toBe(200)
    expect((JSON.parse(textOf(updated.bytes)) as { name: string }).name).toBe('Alice own renamed.crow')
    expect((await open(api, alice, a.id)).text).toBe(v2)

    expectDeleted(await api(alice, 'DELETE', `/api/files/${a.id}`))
    expect((await api(alice, 'GET', `/api/files/${a.id}`)).status).toBe(404)
    expect(await listIds(api, alice)).not.toContain(a.id)
  })

  test('legacy API-key workspace keeps its pre-existing file and still works', async () => {
    expect(await listIds(api, legacy)).toContain(LEGACY_FILE.id)
    expect((await open(api, legacy, LEGACY_FILE.id)).text).toBe(LEGACY_FILE.body)
    const meta = await api(legacy, 'GET', `/api/files/${LEGACY_FILE.id}/meta`)
    expect(meta.status).toBe(200)
    expect((JSON.parse(textOf(meta.bytes)) as { name: string }).name).toBe(LEGACY_FILE.name)

    // The legacy key keeps full create/update/delete on its own files.
    const v1 = unique('legacy new v1')
    const mine = await upload(api, legacy, 'Legacy new.crow', v1)
    expect(await listIds(api, legacy)).toContain(mine.id)
    const v2 = unique('legacy new v2')
    expect((await put(api, legacy, mine.id, v2)).status).toBe(200)
    expect((await open(api, legacy, mine.id)).text).toBe(v2)
    expectDeleted(await api(legacy, 'DELETE', `/api/files/${mine.id}`))
    expect((await api(legacy, 'GET', `/api/files/${mine.id}`)).status).toBe(404)

    // The seeded legacy file is untouched by all of the above.
    expect((await open(api, legacy, LEGACY_FILE.id)).text).toBe(LEGACY_FILE.body)
  })

  test("legacy workspace and signed-in users do not see or change each other's files", async () => {
    expect(await listIds(api, alice)).not.toContain(LEGACY_FILE.id)
    expectRefused(await api(alice, 'GET', `/api/files/${LEGACY_FILE.id}`), LEGACY_FILE.body)
    expectRefused(await put(api, alice, LEGACY_FILE.id, unique('alice over legacy')), LEGACY_FILE.body)
    expectRefused(await api(alice, 'DELETE', `/api/files/${LEGACY_FILE.id}`), LEGACY_FILE.body)
    expect((await open(api, legacy, LEGACY_FILE.id)).text).toBe(LEGACY_FILE.body)

    const secret = unique('alice not legacy')
    const a = await upload(api, alice, 'Alice not legacy.crow', secret)
    expect(await listIds(api, legacy)).not.toContain(a.id)
    expectRefused(await api(legacy, 'GET', `/api/files/${a.id}`), secret)
  })

  test('GET returns a quoted strong ETag that is stable across reads', async () => {
    const a = await upload(api, alice, 'Alice etag.crow', unique('alice etag'))
    const first = await open(api, alice, a.id)
    const second = await open(api, alice, a.id)
    expect(first.etag).not.toBeNull()
    expect(first.etag!).toMatch(STRONG_ETAG)
    expect(second.etag).toBe(first.etag)
  })

  test('If-Match updates succeed; a stale If-Match gets 412 and the newer copy is kept', async () => {
    const v1 = unique('alice cas v1')
    const a = await upload(api, alice, 'Alice cas.crow', v1)
    const base = await open(api, alice, a.id)
    expect(base.etag!).toMatch(STRONG_ETAG)

    // Two editors both start from v1. The first one wins with a matching If-Match.
    const v2 = unique('alice cas v2')
    const winner = await put(api, alice, a.id, v2, { 'If-Match': base.etag! })
    expect(winner.status).toBe(200)
    const afterWin = await open(api, alice, a.id)
    expect(afterWin.text).toBe(v2)
    expect(afterWin.etag!).toMatch(STRONG_ETAG)
    expect(afterWin.etag).not.toBe(base.etag)
    const winnerEtag = winner.headers.get('ETag')
    expect(winnerEtag).toBe(afterWin.etag!)

    // The second editor still holds v1's ETag: refused, nothing overwritten.
    const v3 = unique('alice cas v3 stale')
    const stale = await put(api, alice, a.id, v3, { 'If-Match': base.etag! })
    expect(stale.status).toBe(412)
    const afterConflict = await open(api, alice, a.id)
    expect(afterConflict.text).toBe(v2)
    expect(afterConflict.etag).toBe(afterWin.etag)

    // After refreshing to the current ETag the same edit goes through.
    const retried = await put(api, alice, a.id, v3, { 'If-Match': afterWin.etag! })
    expect(retried.status).toBe(200)
    expect((await open(api, alice, a.id)).text).toBe(v3)
  })
})

// ── Dev mode (no API key) ──

describe('CROW-282 cloud ownership — dev mode without API key (isolated loopback server)', () => {
  const anonymous: Principal = { label: 'anonymous dev', headers: {} }
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  test('runs from a private temp copy, bound to loopback, in dev mode', async () => {
    expect(new URL(server!.base).hostname).toBe(LOOPBACK)
    const log = await waitForOutput(server!, 'API auth:')
    expect(log).toContain(`Cloud storage: ${server!.dataDir}`)
    expect(log).toContain('API auth: disabled (dev mode)')
  })

  test('anonymous legacy dev workspace keeps its file and stays separate from signed-in users', async () => {
    expect(await listIds(api, anonymous)).toContain(LEGACY_FILE.id)
    expect((await open(api, anonymous, LEGACY_FILE.id)).text).toBe(LEGACY_FILE.body)

    const v1 = unique('anon new v1')
    const mine = await upload(api, anonymous, 'Anon new.crow', v1)
    const v2 = unique('anon new v2')
    expect((await put(api, anonymous, mine.id, v2)).status).toBe(200)
    expect((await open(api, anonymous, mine.id)).text).toBe(v2)
    expectDeleted(await api(anonymous, 'DELETE', `/api/files/${mine.id}`))

    expect(await listIds(api, alice)).not.toContain(LEGACY_FILE.id)
    expectRefused(await api(alice, 'GET', `/api/files/${LEGACY_FILE.id}`), LEGACY_FILE.body)

    const secret = unique('alice dev private')
    const a = await upload(api, alice, 'Alice dev.crow', secret)
    expect(await listIds(api, anonymous)).not.toContain(a.id)
    expectRefused(await api(anonymous, 'GET', `/api/files/${a.id}`), secret)
    expect((await open(api, anonymous, LEGACY_FILE.id)).text).toBe(LEGACY_FILE.body)
  })
})

// ── Prototype shares and team libraries ──

interface CreatedShare {
  slug: string
  url: string
  permission: 'view' | 'edit'
  roomId?: string
}

const parseJson = <T = unknown>(res: ApiResult): T => JSON.parse(textOf(res.bytes)) as T
const base64Of = (text: string): string => Buffer.from(text).toString('base64')

function sendJson(api: Api, who: Principal, method: string, path: string, body: unknown): Promise<ApiResult> {
  return api(who, method, path, {
    body: bytesOf(JSON.stringify(body)),
    headers: { 'Content-Type': 'application/json' },
  })
}

/** POST /api/shares with the JSON body the share client sends. */
async function createShare(api: Api, who: Principal, body: Record<string, string>): Promise<CreatedShare> {
  const res = await sendJson(api, who, 'POST', '/api/shares', body)
  expect(res.status).toBe(201)
  const share = parseJson<CreatedShare>(res)
  expect(share.slug).toMatch(/^[a-z0-9]+$/)
  expect(share.url).toBe(`/share/${share.slug}`)
  return share
}

async function listShareSlugs(api: Api, who: Principal): Promise<string[]> {
  const res = await api(who, 'GET', '/api/shares')
  expect(res.status).toBe(200)
  return parseJson<{ slug: string }[]>(res).map((s) => s.slug)
}

/** Opens a /share/:slug link as a browser would: one same-origin 302 to the viewer route. */
async function openShareLink(api: Api, who: Principal, share: CreatedShare, query = ''): Promise<ApiResult> {
  const hop = await api(who, 'GET', `${share.url}${query}`)
  expect(hop.status).toBe(302)
  expect(hop.headers.get('Location')).not.toBeNull()
  const location = new URL(hop.headers.get('Location')!)
  expect(location.pathname).toBe(`/api/shares/${share.slug}/view`)
  expect(location.search).toBe(query)
  return api(who, 'GET', location.href) // api() refuses anything but the isolated origin
}

/** The viewer page embeds the shared document as a JSON string literal. */
function expectViewer(res: ApiResult, documentData: string): void {
  expect(res.status).toBe(200)
  expect(res.headers.get('Content-Type')).toContain('text/html')
  expect(textOf(res.bytes)).toContain(JSON.stringify(documentData))
}

/** Share/library refusal: 403 or 404, without echoing the protected content. */
function expectForbidden(res: ApiResult, secret: string): void {
  expect([403, 404]).toContain(res.status)
  expect(textOf(res.bytes)).not.toContain(secret)
}

/** Reads the server's password page form as rendered. */
function passwordForm(html: string): { method: string; action: string; field: string } {
  const form = html.match(/<form\s+method="([^"]+)"\s+action="([^"]+)"/)
  const input = html.match(/<input\s+type="password"\s+name="([^"]+)"/)
  expect(form).not.toBeNull()
  expect(input).not.toBeNull()
  return { method: form![1]!, action: form![2]!, field: input![1]! }
}

function libraryPayload(name: string, symbolName: string) {
  return {
    name,
    symbols: [{ id: `sym-${crypto.randomUUID()}`, name: symbolName }],
    textStyles: [],
    colorStyles: [{ id: `color-${crypto.randomUUID()}`, name: 'Synthetic brand', value: '#282828' }],
    effectStyles: [],
    variables: [],
  }
}

async function publishLibrary(api: Api, who: Principal, payload: ReturnType<typeof libraryPayload>) {
  const res = await sendJson(api, who, 'POST', '/api/libraries', payload)
  expect(res.status).toBe(201)
  return parseJson<{ id: string; name: string; version: number; symbolCount: number; styleCount: number }>(res)
}

async function readLibrary(api: Api, who: Principal, id: string): Promise<unknown> {
  const res = await api(who, 'GET', `/api/libraries/${id}`)
  expect(res.status).toBe(200)
  return parseJson(res)
}

describe('CROW-282 prototype shares and team libraries — API key mode (isolated loopback server)', () => {
  const apiKey = `crow-282-synthetic-key-${crypto.randomUUID()}`
  const legacy: Principal = { label: 'legacy API key', headers: { 'X-API-Key': apiKey } }
  const newDocument = (label: string): string => base64Of(unique(label))
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal
  let bob: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ apiKey, jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
    bob = await signIn(BOB)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  test('owners list and revoke their own prototype shares', async () => {
    const doc = newDocument('alice revocable')
    const share = await createShare(api, alice, { documentData: doc, name: 'Alice revocable' })
    expect(await listShareSlugs(api, alice)).toContain(share.slug)
    expectViewer(await openShareLink(api, alice, share), doc)

    expectDeleted(await api(alice, 'DELETE', `/api/shares/${share.slug}`))
    expect(await listShareSlugs(api, alice)).not.toContain(share.slug)
    const revoked = await openShareLink(api, bob, share)
    expect(revoked.status).toBe(404)
    expect(textOf(revoked.bytes)).not.toContain(doc)
  })

  test("signed-in users cannot list or manage another user's shares", async () => {
    const aliceDoc = newDocument('alice shared')
    const a = await createShare(api, alice, { documentData: aliceDoc, name: 'Alice only' })
    const b = await createShare(api, bob, { documentData: newDocument('bob shared'), name: 'Bob only' })

    const aliceSlugs = await listShareSlugs(api, alice)
    const bobSlugs = await listShareSlugs(api, bob)
    expect(aliceSlugs).toContain(a.slug)
    expect(aliceSlugs).not.toContain(b.slug)
    expect(bobSlugs).toContain(b.slug)
    expect(bobSlugs).not.toContain(a.slug)
    expect(await listShareSlugs(api, legacy)).not.toContain(a.slug)

    expectForbidden(await api(bob, 'DELETE', `/api/shares/${a.slug}`), aliceDoc)
    expect(await listShareSlugs(api, alice)).toContain(a.slug)
    expectViewer(await openShareLink(api, bob, a), aliceDoc)
  })

  test('an ordinary direct link opens the prototype for a signed-in recipient', async () => {
    const doc = newDocument('alice direct')
    const share = await createShare(api, alice, { documentData: doc, name: 'Alice direct link' })
    const res = await openShareLink(api, bob, share)
    expectViewer(res, doc)
    expect(textOf(res.bytes)).toContain('Alice direct link')
  })

  test('view links cannot be used to edit', async () => {
    const doc = newDocument('alice view only')
    // The share client omits `permission` for plain links; the server must default to view.
    const share = await createShare(api, alice, { documentData: doc, name: 'Alice view only' })
    expect(share.permission).toBe('view')
    expect(share.roomId).toBeUndefined()

    const meta = await api(bob, 'GET', `/api/shares/${share.slug}`)
    expect(meta.status).toBe(200)
    expect(parseJson(meta)).toMatchObject({ permission: 'view', roomId: null })

    const edit = await api(bob, 'GET', `/api/shares/${share.slug}/data`)
    expect(edit.status).toBe(403)
    expect(textOf(edit.bytes)).not.toContain(doc)
    expectViewer(await openShareLink(api, bob, share), doc)
  })

  test('edit links return the document and its collaboration room', async () => {
    const link = await api(bob, 'GET', '/edit/abc123')
    expect(link.status).toBe(200)
    expect(new TextDecoder().decode(link.bytes)).toContain('<base href="/"><script src="./assets/entry.js">')

    const doc = newDocument('alice editable')
    const share = await createShare(api, alice, { documentData: doc, name: 'Alice editable', permission: 'edit' })
    expect(share.permission).toBe('edit')
    expect(share.roomId).toBe(`share-${share.slug}`)

    const res = await api(bob, 'GET', `/api/shares/${share.slug}/data`)
    expect(res.status).toBe(200)
    expect(parseJson<{ documentData: string; name: string; roomId: string; permission: string }>(res)).toEqual({
      documentData: doc,
      name: 'Alice editable',
      roomId: `share-${share.slug}`,
      permission: 'edit',
    })
  })

  test('password-protected links open only through the server password form', async () => {
    const doc = newDocument('alice protected')
    const password = `crow-282-synthetic-${crypto.randomUUID()}`
    const share = await createShare(api, alice, { documentData: doc, name: 'Alice protected', password })

    const meta = await api(bob, 'GET', `/api/shares/${share.slug}`)
    expect(meta.status).toBe(200)
    expect(parseJson(meta)).toMatchObject({ hasPassword: true })
    expect(parseJson(meta)).not.toHaveProperty('passwordHash')
    expect(textOf(meta.bytes)).not.toContain(password)

    const gate = await openShareLink(api, bob, share)
    expect(gate.status).toBe(200)
    expect(textOf(gate.bytes)).not.toContain(doc)
    const form = passwordForm(textOf(gate.bytes))
    expect(form).toEqual({ method: 'GET', action: `/api/shares/${share.slug}/view`, field: 'password' })

    const submit = (value: string) =>
      api(bob, form.method, `${form.action}?${new URLSearchParams({ [form.field]: value })}`)
    const wrong = await submit(`wrong-${password}`)
    expect(wrong.status).toBe(403)
    expect(textOf(wrong.bytes)).not.toContain(doc)
    expect(passwordForm(textOf(wrong.bytes)).action).toBe(form.action)
    expectViewer(await submit(password), doc)

    // The direct link carries the form's query through its redirect.
    expectViewer(await openShareLink(api, bob, share, `?${new URLSearchParams({ password })}`), doc)
  })

  test('password-protected edit links do not release the document without the password', async () => {
    const doc = newDocument('alice protected edit')
    const password = `crow-282-synthetic-${crypto.randomUUID()}`
    const share = await createShare(api, alice, {
      documentData: doc,
      name: 'Alice protected edit',
      password,
      permission: 'edit',
    })
    const res = await api(bob, 'GET', `/api/shares/${share.slug}/data`)
    expect([401, 403]).toContain(res.status)
    expect(textOf(res.bytes)).not.toContain(doc)
  })

  test('expired links stop working', async () => {
    const past = await sendJson(api, alice, 'POST', '/api/shares', {
      documentData: newDocument('alice past'),
      expiresAt: new Date(Date.now() - 60_000).toISOString(),
    })
    expect(past.status).toBe(400)

    const doc = newDocument('alice expiring')
    const expiresAt = new Date(Date.now() + 2_000).toISOString()
    const share = await createShare(api, alice, {
      documentData: doc,
      name: 'Alice expiring',
      permission: 'edit',
      expiresAt,
    })
    expectViewer(await openShareLink(api, bob, share), doc)
    expect((await api(bob, 'GET', `/api/shares/${share.slug}/data`)).status).toBe(200)
    expect(await listShareSlugs(api, alice)).toContain(share.slug)

    await Bun.sleep(Math.max(0, Date.parse(expiresAt) - Date.now()) + 100)

    for (const res of [await openShareLink(api, bob, share), await api(bob, 'GET', `/api/shares/${share.slug}/data`)]) {
      expect(res.status).toBe(410)
      expect(textOf(res.bytes)).not.toContain(doc)
    }
    expect(await listShareSlugs(api, alice)).not.toContain(share.slug)
  }, 10_000)

  test('a team library published by one user is readable by another', async () => {
    const payload = libraryPayload('Alice team kit', unique('alice symbol'))
    const lib = await publishLibrary(api, alice, payload)
    expect(lib).toMatchObject({ name: 'Alice team kit', version: 1, symbolCount: 1, styleCount: 1 })

    const list = await api(bob, 'GET', '/api/libraries')
    expect(list.status).toBe(200)
    expect(parseJson<{ id: string }[]>(list).map((l) => l.id)).toContain(lib.id)
    expect(await readLibrary(api, bob, lib.id)).toEqual({ id: lib.id, version: 1, ...payload })
  })

  test('only the owner can update or delete a team library', async () => {
    const payload = libraryPayload('Alice owned kit', unique('alice owned symbol'))
    const lib = await publishLibrary(api, alice, payload)
    const secret = payload.symbols[0]!.name

    const takeover = libraryPayload('Bob took it', unique('bob symbol'))
    expectForbidden(await sendJson(api, bob, 'PUT', `/api/libraries/${lib.id}`, takeover), secret)
    expectForbidden(await api(bob, 'DELETE', `/api/libraries/${lib.id}`), secret)
    expect(await readLibrary(api, alice, lib.id)).toEqual({ id: lib.id, version: 1, ...payload })

    const v2 = libraryPayload('Alice owned kit v2', unique('alice owned symbol v2'))
    const updated = await sendJson(api, alice, 'PUT', `/api/libraries/${lib.id}`, v2)
    expect(updated.status).toBe(200)
    expect(parseJson(updated)).toMatchObject({ id: lib.id, name: v2.name, version: 2 })
    expect(await readLibrary(api, bob, lib.id)).toEqual({ id: lib.id, version: 2, ...v2 })

    expectDeleted(await api(alice, 'DELETE', `/api/libraries/${lib.id}`))
    expect((await api(bob, 'GET', `/api/libraries/${lib.id}`)).status).toBe(404)
  })
})

// ── Edit-share collaboration rooms over real WebSockets ──
//
// Contract checked (CROW-282; server/ws.ts plus the share resolver registered in server/main.ts):
//  - a `share-<slug>` room admits a verified JWT holder only while that edit share exists and is
//    unexpired; token-less clients, view shares and unknown slugs are refused at upgrade;
//  - presence identity comes from the verified token, not from anything the client sends;
//  - ops, presence and sync requests relay to the other members of the same room only (never
//    echoed, never across rooms); ops are acked to the sender; malformed frames are dropped;
//  - only the owner can delete the share, and doing so closes every socket in its room with 4403
//    and sends nothing else first; the room cannot be re-entered;
//  - an expiring share's room is closed by the server itself (4410) no earlier than expiresAt;
//  - password-protected rooms need the password on top of a token, never instead of one;
//  - a leaving member is announced, an emptied share room is torn down at once, and reconnecting
//    with the same client id replaces the old socket (4409) without a spurious leave.
//
// Sockets only ever target the isolated server's loopback origin, every wait is bounded, and every
// socket a test opens is closed before that test finishes.

const WS_WAIT_MS = 5_000
const ROOM_TEST_TIMEOUT_MS = 15_000

/** Mirrors SHARE_CLOSE in server/ws.ts (not imported: that module carries live room state). */
const SHARE_CLOSE = {
  revoked: { code: 4403, reason: 'Share revoked' },
  expired: { code: 4410, reason: 'Share expired' },
  replaced: { code: 4409, reason: 'Replaced by a newer connection' },
} as const

const CAROL: SyntheticUser = {
  sub: 'crow282-synthetic-carol',
  email: 'carol@crow-282.invalid',
  name: 'Synthetic Carol',
}

/** WebSocket auth travels in the query string, so upgrade probes send no headers. */
const NO_HEADERS: Principal = { label: 'websocket upgrade probe', headers: {} }

interface CollabFrame {
  type: string
  payload?: unknown
}

interface PeerInfo {
  clientId: string
  userId: string
  name?: string
}

interface SocketClose {
  code: number
  reason: string
  /** Local receipt time (epoch ms). */
  at: number
}

const clientIdFor = (label: string): string => `crow282-${label}-${crypto.randomUUID()}`
const peerOf = (user: SyntheticUser, clientId: string): PeerInfo => ({ clientId, userId: user.sub, name: user.name })
const joinFrame = (user: SyntheticUser, clientId: string): CollabFrame => ({
  type: 'join',
  payload: peerOf(user, clientId),
})
const leaveFrame = (user: SyntheticUser, clientId: string): CollabFrame => ({
  type: 'leave',
  payload: peerOf(user, clientId),
})
const opFrame = (label: string) => ({
  type: 'op',
  payload: { id: crypto.randomUUID(), label: unique(label) },
})
const presenceFrame = (label: string): CollabFrame => ({
  type: 'presence',
  payload: { cursor: { x: 28, y: 2 }, tool: 'pen', label: unique(label) },
})
const opAck = (op: ReturnType<typeof opFrame>): CollabFrame => ({
  type: 'ack',
  payload: { type: 'op', opId: op.payload.id },
})

/** Polls `probe` until it yields a value; throws after `timeoutMs`. */
async function waitFor<T>(
  what: string,
  probe: () => T | undefined | Promise<T | undefined>,
  timeoutMs = WS_WAIT_MS,
): Promise<T> {
  const deadline = Date.now() + timeoutMs
  for (;;) {
    const value = await probe()
    if (value !== undefined) return value
    if (Date.now() >= deadline) throw new Error(`Timed out after ${timeoutMs} ms waiting for ${what}`)
    await Bun.sleep(10)
  }
}

interface RoomSocket {
  readonly label: string
  /** Frames received and not yet consumed by next(). */
  readonly inbox: CollabFrame[]
  /** 'open' once the upgrade succeeded; 'refused' if it failed before opening. */
  outcome(): Promise<'open' | 'refused'>
  /** The next unread frame, in arrival order. */
  next(what: string): Promise<CollabFrame>
  closed(timeoutMs?: number): Promise<SocketClose>
  send(frame: CollabFrame | string): void
  close(): void
}

function openRoomSocket(url: string, label: string): RoomSocket {
  const ws = new WebSocket(url)
  const inbox: CollabFrame[] = []
  let opened = false
  let failed = false
  let closeInfo: SocketClose | undefined

  ws.addEventListener('open', () => {
    opened = true
  })
  ws.addEventListener('error', () => {
    if (!opened) failed = true
  })
  ws.addEventListener('message', (event) => {
    const text = String(event.data)
    try {
      inbox.push(JSON.parse(text) as CollabFrame)
    } catch {
      inbox.push({ type: '__unparseable__', payload: text })
    }
  })
  ws.addEventListener('close', (event) => {
    closeInfo = { code: event.code, reason: event.reason, at: Date.now() }
  })

  return {
    label,
    inbox,
    outcome: () =>
      waitFor<'open' | 'refused'>(`${label} to open or be refused`, () =>
        opened ? 'open' : failed || closeInfo ? 'refused' : undefined,
      ),
    next: (what) =>
      waitFor(`${label} to receive ${what}`, () => {
        const frame = inbox.shift()
        if (frame) return frame
        if (closeInfo) throw new Error(`${label} closed (${closeInfo.code} ${closeInfo.reason}) before ${what}`)
        return undefined
      }),
    closed: (timeoutMs = WS_WAIT_MS) => waitFor(`${label} to close`, () => closeInfo, timeoutMs),
    send: (frame) => ws.send(typeof frame === 'string' ? frame : JSON.stringify(frame)),
    close: () => {
      if (ws.readyState === WebSocket.CONNECTING || ws.readyState === WebSocket.OPEN) {
        try {
          ws.close(1000, 'CROW-282 test done')
        } catch {
          // already closing
        }
      }
    },
  }
}

interface RoomJoin {
  room: string
  client: string
  /** Signs a fresh token for this user into the URL; omitted = no token. */
  user?: SyntheticUser
  password?: string
}

interface RoomSession {
  open(join: RoomJoin): Promise<RoomSocket>
  /** Opens, requires the upgrade to succeed, and consumes the server's initial sync. */
  enter(join: RoomJoin): Promise<{ socket: RoomSocket; peers: PeerInfo[] }>
  /** The upgrade route answers `status` over HTTP, and a real WebSocket never opens. */
  expectRefused(join: RoomJoin, status: number): Promise<void>
}

/** Runs `body` with a socket factory bound to the isolated server; closes every socket afterwards. */
async function withRoomSession(
  server: IsolatedServer,
  api: Api,
  body: (rooms: RoomSession) => Promise<void>,
): Promise<void> {
  const base = new URL(server.base)
  if (base.hostname !== LOOPBACK) throw new Error(`Refusing WebSockets outside loopback: ${base.host}`)
  const sockets: RoomSocket[] = []

  async function upgradePath(join: RoomJoin): Promise<string> {
    const query = new URLSearchParams({ room: join.room, client: join.client })
    if (join.user) query.set('token', await idp!.sign(join.user))
    if (join.password !== undefined) query.set('password', join.password)
    return `/ws?${query}`
  }

  async function open(join: RoomJoin): Promise<RoomSocket> {
    const url = `ws://${LOOPBACK}:${base.port}${await upgradePath(join)}`
    const socket = openRoomSocket(url, `${join.user?.name ?? 'no token'} [${join.client}]`)
    sockets.push(socket)
    return socket
  }

  async function enter(join: RoomJoin): Promise<{ socket: RoomSocket; peers: PeerInfo[] }> {
    const socket = await open(join)
    expect(await socket.outcome()).toBe('open')
    const sync = await socket.next('the initial sync')
    expect(sync.type).toBe('sync')
    return { socket, peers: (sync.payload as { clients: PeerInfo[] }).clients }
  }

  async function expectRefused(join: RoomJoin, status: number): Promise<void> {
    const probe = await api(NO_HEADERS, 'GET', await upgradePath(join))
    expect(probe.status).toBe(status)
    const socket = await open(join)
    expect(await socket.outcome()).toBe('refused')
    expect(socket.inbox).toEqual([])
  }

  try {
    await body({ open, enter, expectRefused })
  } finally {
    for (const socket of sockets) socket.close()
    await Promise.all(sockets.map((socket) => socket.closed(2_000).catch(() => undefined)))
  }
}

/** Polls /health until the server's room/client counts match (bounded), then asserts them. */
async function expectWsStats(api: Api, want: { rooms: number; clients: number }): Promise<void> {
  const deadline = Date.now() + WS_WAIT_MS
  let seen: unknown
  for (;;) {
    const res = await api(NO_HEADERS, 'GET', '/health')
    expect(res.status).toBe(200)
    seen = parseJson<{ websocket: unknown }>(res).websocket
    if (Bun.deepEquals(seen, want) || Date.now() >= deadline) break
    await Bun.sleep(20)
  }
  expect(seen).toEqual(want)
}

describe('CROW-282 edit-share collaboration rooms — real WebSockets (isolated loopback server)', () => {
  const apiKey = `crow-282-synthetic-key-${crypto.randomUUID()}`
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal
  let bob: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ apiKey, jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
    bob = await signIn(BOB)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  async function editShare(owner: Principal, extra: Record<string, string> = {}) {
    const share = await createShare(api, owner, {
      documentData: base64Of(unique('room document')),
      name: 'CROW-282 room',
      permission: 'edit',
      ...extra,
    })
    expect(share.roomId).toBe(`share-${share.slug}`)
    return { ...share, roomId: share.roomId! }
  }

  const session = (body: (rooms: RoomSession) => Promise<void>) => withRoomSession(server!, api, body)

  test(
    'only verified token holders join a live edit-share room, under their verified identity',
    () =>
      session(async (rooms) => {
        const share = await editShare(alice)
        const view = await createShare(api, alice, { documentData: base64Of(unique('view only')), name: 'View only' })
        expect(view.roomId).toBeUndefined()

        // Refused at upgrade: no token, a view share's would-be room, unknown and empty slugs.
        await rooms.expectRefused({ room: share.roomId, client: clientIdFor('anon') }, 401)
        await rooms.expectRefused({ room: `share-${view.slug}`, client: clientIdFor('bob'), user: BOB }, 404)
        await rooms.expectRefused({ room: `share-${share.slug}x`, client: clientIdFor('bob'), user: BOB }, 404)
        await rooms.expectRefused({ room: 'share-', client: clientIdFor('bob'), user: BOB }, 404)

        // Any signed-in link holder may join; peers see the token's subject and name.
        const bobClient = clientIdFor('bob')
        const aliceClient = clientIdFor('alice')
        const b = await rooms.enter({ room: share.roomId, client: bobClient, user: BOB })
        expect(b.peers).toEqual([])
        const a = await rooms.enter({ room: share.roomId, client: aliceClient, user: ALICE })
        expect(a.peers).toEqual([peerOf(BOB, bobClient)])
        expect(await b.socket.next('Alice joining')).toEqual(joinFrame(ALICE, aliceClient))
        await expectWsStats(api, { rooms: 1, clients: 2 })
      }),
    ROOM_TEST_TIMEOUT_MS,
  )

  test(
    'ops, presence and sync requests relay to the other members of the same room only',
    () =>
      session(async (rooms) => {
        const share = await editShare(alice)
        const other = await editShare(bob)
        const b = (await rooms.enter({ room: share.roomId, client: clientIdFor('bob'), user: BOB })).socket
        const a = (await rooms.enter({ room: share.roomId, client: clientIdFor('alice'), user: ALICE })).socket
        expect((await b.next('Alice joining')).type).toBe('join')
        const c1 = (await rooms.enter({ room: other.roomId, client: clientIdFor('carol'), user: CAROL })).socket
        const c2 = (await rooms.enter({ room: other.roomId, client: clientIdFor('carol-2'), user: CAROL })).socket
        expect((await c1.next('second Carol joining')).type).toBe('join')

        // An op reaches the peer verbatim; the sender's next frame is the ack (an echo would precede it).
        const op = opFrame('alice op')
        a.send(op)
        expect(await b.next('Alice op')).toEqual(op)
        expect(await a.next('op ack')).toEqual(opAck(op))

        // Presence and sync requests relay in order; a malformed frame is dropped, not relayed or fatal.
        const presence = presenceFrame('bob cursor')
        const syncRequest: CollabFrame = { type: 'sync', payload: { request: unique('bob wants state') } }
        const op2 = opFrame('bob op')
        // A peer must not be able to confirm another client's pending operation.
        b.send(opAck(op))
        b.send(presence)
        b.send(syncRequest)
        b.send('{ not json')
        b.send(op2)
        expect(await a.next('Bob presence')).toEqual(presence)
        expect(await a.next('Bob sync request')).toEqual(syncRequest)
        expect(await a.next('Bob op after the malformed frame')).toEqual(op2)
        expect(await b.next('op ack, with no echo before it')).toEqual(opAck(op2))

        // The other room received none of it: each Carol's first frame since joining is the other's.
        const carolPresence = presenceFrame('carol cursor')
        c2.send(carolPresence)
        expect(await c1.next('Carol presence')).toEqual(carolPresence)
        const carolOp = opFrame('carol op')
        c1.send(carolOp)
        expect(await c2.next('Carol op')).toEqual(carolOp)
        expect(await c1.next('op ack')).toEqual(opAck(carolOp))

        // ...and nothing from that room reached this one.
        const op3 = opFrame('alice op 3')
        a.send(op3)
        expect(await b.next('Alice op 3')).toEqual(op3)
        expect(await a.next('op ack')).toEqual(opAck(op3))
      }),
    ROOM_TEST_TIMEOUT_MS,
  )

  test(
    "only the owner's delete revokes the room: its sockets close with 4403 and it cannot be re-entered",
    () =>
      session(async (rooms) => {
        const share = await editShare(alice)
        const survivor = await editShare(alice)
        const bobJoin: RoomJoin = { room: share.roomId, client: clientIdFor('bob'), user: BOB }
        const a = (await rooms.enter({ room: share.roomId, client: clientIdFor('alice'), user: ALICE })).socket
        const b = (await rooms.enter(bobJoin)).socket
        expect((await a.next('Bob joining')).type).toBe('join')
        const c = (await rooms.enter({ room: survivor.roomId, client: clientIdFor('carol'), user: CAROL })).socket
        await expectWsStats(api, { rooms: 2, clients: 3 })

        // A non-owner cannot revoke; the room keeps relaying.
        expect((await api(bob, 'DELETE', `/api/shares/${share.slug}`)).status).toBe(404)
        const op = opFrame('alice before revoke')
        a.send(op)
        expect(await b.next('Alice op')).toEqual(op)
        expect(await a.next('op ack')).toEqual(opAck(op))

        // The owner's delete closes every socket in that room with 4403 and nothing (no leave) first.
        expectDeleted(await api(alice, 'DELETE', `/api/shares/${share.slug}`))
        for (const socket of [a, b]) {
          expect(await socket.closed()).toMatchObject(SHARE_CLOSE.revoked)
          expect(socket.inbox).toEqual([])
        }
        await expectWsStats(api, { rooms: 1, clients: 1 })

        // Another share's room is untouched; the revoked room refuses even a previous member.
        const carolOp = opFrame('carol after revoke')
        c.send(carolOp)
        expect(await c.next('op ack')).toEqual(opAck(carolOp))
        await rooms.expectRefused(bobJoin, 404)
      }),
    ROOM_TEST_TIMEOUT_MS,
  )

  test(
    'an expiring edit share has its room closed by the server at expiresAt, then refuses joins',
    () =>
      session(async (rooms) => {
        const expiresAt = new Date(Date.now() + 2_500).toISOString()
        const share = await editShare(alice, { expiresAt })
        const expiry = Date.parse(expiresAt)
        const bobJoin: RoomJoin = { room: share.roomId, client: clientIdFor('bob'), user: BOB }
        const a = (await rooms.enter({ room: share.roomId, client: clientIdFor('alice'), user: ALICE })).socket
        const b = (await rooms.enter(bobJoin)).socket
        expect((await a.next('Bob joining')).type).toBe('join')
        const op = opFrame('before expiry')
        a.send(op)
        expect(await b.next('Alice op')).toEqual(op)
        expect(await a.next('op ack')).toEqual(opAck(op))
        expect(Date.now()).toBeLessThan(expiry) // the room really was live before expiry

        // Nobody sends anything: the server's own expiry timer must close the room, not early.
        for (const socket of [a, b]) {
          const closed = await socket.closed(Math.max(0, expiry - Date.now()) + WS_WAIT_MS)
          expect(closed).toMatchObject(SHARE_CLOSE.expired)
          expect(closed.at).toBeGreaterThanOrEqual(expiry)
          expect(socket.inbox).toEqual([])
        }
        await expectWsStats(api, { rooms: 0, clients: 0 })

        await rooms.expectRefused(bobJoin, 404)
        expect((await api(bob, 'GET', `/api/shares/${share.slug}/data`)).status).toBe(410)
      }),
    ROOM_TEST_TIMEOUT_MS,
  )

  test(
    'password-protected edit rooms need the password in addition to a verified token',
    () =>
      session(async (rooms) => {
        const password = `crow-282-synthetic-${crypto.randomUUID()}`
        const share = await editShare(alice, { password })
        const bobClient = clientIdFor('bob')
        const bobJoin: RoomJoin = { room: share.roomId, client: bobClient, user: BOB }

        await rooms.expectRefused(bobJoin, 403)
        await rooms.expectRefused({ ...bobJoin, password: '' }, 403)
        await rooms.expectRefused({ ...bobJoin, password: `wrong-${password}` }, 403)
        // The password never stands in for authentication.
        await rooms.expectRefused({ room: share.roomId, client: bobClient, password }, 401)

        const b = await rooms.enter({ ...bobJoin, password })
        const aliceClient = clientIdFor('alice')
        const a = await rooms.enter({ room: share.roomId, client: aliceClient, user: ALICE, password })
        expect(a.peers).toEqual([peerOf(BOB, bobClient)])
        const joined = await b.socket.next('Alice joining')
        expect(joined).toEqual(joinFrame(ALICE, aliceClient))
        expect(JSON.stringify([a.peers, joined])).not.toContain(password)

        const op = opFrame('protected op')
        a.socket.send(op)
        expect(await b.socket.next('Alice op')).toEqual(op)
        expect(await a.socket.next('op ack')).toEqual(opAck(op))
      }),
    ROOM_TEST_TIMEOUT_MS,
  )

  test(
    'a disconnecting member is announced, can rejoin, and an emptied share room is torn down at once',
    () =>
      session(async (rooms) => {
        await expectWsStats(api, { rooms: 0, clients: 0 })
        const share = await editShare(alice)
        const aliceClient = clientIdFor('alice')
        const bobClient = clientIdFor('bob')
        const bobJoin: RoomJoin = { room: share.roomId, client: bobClient, user: BOB }
        const a = (await rooms.enter({ room: share.roomId, client: aliceClient, user: ALICE })).socket
        const b = (await rooms.enter(bobJoin)).socket
        expect(await a.next('Bob joining')).toEqual(joinFrame(BOB, bobClient))
        await expectWsStats(api, { rooms: 1, clients: 2 })

        b.close()
        await b.closed()
        expect(await a.next('Bob leaving')).toEqual(leaveFrame(BOB, bobClient))
        await expectWsStats(api, { rooms: 1, clients: 1 })

        // The link still works after a disconnect.
        const back = await rooms.enter(bobJoin)
        expect(back.peers).toEqual([peerOf(ALICE, aliceClient)])
        expect(await a.next('Bob rejoining')).toEqual(joinFrame(BOB, bobClient))
        const op = opFrame('after rejoin')
        back.socket.send(op)
        expect(await a.next('Bob op')).toEqual(op)
        expect(await back.socket.next('op ack')).toEqual(opAck(op))

        a.close()
        await a.closed()
        expect(await back.socket.next('Alice leaving')).toEqual(leaveFrame(ALICE, aliceClient))
        back.socket.close()
        await back.socket.closed()
        // Share rooms are dropped as soon as they empty (plain rooms linger for their TTL).
        await expectWsStats(api, { rooms: 0, clients: 0 })
      }),
    ROOM_TEST_TIMEOUT_MS,
  )

  test(
    'reconnecting with the same client id replaces the old socket (4409) without a leave',
    () =>
      session(async (rooms) => {
        const share = await editShare(alice)
        const aliceClient = clientIdFor('alice')
        const bobClient = clientIdFor('bob')
        const bobJoin: RoomJoin = { room: share.roomId, client: bobClient, user: BOB }
        const a = (await rooms.enter({ room: share.roomId, client: aliceClient, user: ALICE })).socket
        const first = (await rooms.enter(bobJoin)).socket
        expect(await a.next('Bob joining')).toEqual(joinFrame(BOB, bobClient))

        const second = await rooms.enter(bobJoin)
        expect(second.peers).toEqual([peerOf(ALICE, aliceClient)])
        expect(await first.closed()).toMatchObject(SHARE_CLOSE.replaced)
        expect(first.inbox).toEqual([])
        expect(await a.next('Bob reconnecting')).toEqual(joinFrame(BOB, bobClient))

        // The replacement is the live member; closing the old socket did not evict it.
        const op = opFrame('to the new socket')
        a.send(op)
        expect(await second.socket.next('Alice op')).toEqual(op)
        expect(await a.next('op ack')).toEqual(opAck(op))
        const presence = presenceFrame('new socket cursor')
        second.socket.send(presence)
        expect(await a.next('Bob presence, with no leave before it')).toEqual(presence)
        await expectWsStats(api, { rooms: 1, clients: 2 })
      }),
    ROOM_TEST_TIMEOUT_MS,
  )
})

// ── Write recovery: versioned blobs and fail-closed metadata ──
//
// Same isolated loopback servers as above. The server re-reads data/index.json on every request,
// so these tests inspect and seed the private temp data dir directly between requests. The offline
// copy tool is imported from the repo but only ever pointed at that temp data dir.
//
// Contract checked (CROW-282 write recovery):
//  - POST/PUT store bytes as immutable `files/<id>.<checksum>` and switch versions only through the
//    atomic index replace; the superseded blob is removed after the switch;
//  - a failed index save leaves the previous bytes, index and ETag in place and removes the new blob;
//  - GET never serves bytes whose checksum differs from the index (no stale bytes under an ETag);
//  - only entries WITHOUT a version field use the legacy `files/<id>` layout, which the offline copy
//    tool still reads and writes;
//  - only a MISSING ownerId is legacy; null/blank/non-string owners are visible to nobody.

/** chmod cannot make a directory unwritable for root, so the failed-save test needs a non-root run. */
const RUNS_AS_ROOT = process.getuid?.() === 0

interface StoredEntry {
  id: string
  name: string
  size: number
  createdAt: string
  updatedAt: string
  checksum: string
  [key: string]: unknown
}

const checksumOf = (bytes: Uint8Array): string => createHash('sha256').update(bytes).digest('hex').slice(0, 16)
const checksumOfText = (text: string): string => checksumOf(bytesOf(text))
const indexPathOf = (server: IsolatedServer): string => join(server.dataDir, 'index.json')
const filesDirOf = (server: IsolatedServer): string => join(server.dataDir, 'files')

function readStoredIndex(server: IsolatedServer): { files: StoredEntry[] } {
  return JSON.parse(readFileSync(indexPathOf(server), 'utf-8')) as { files: StoredEntry[] }
}

function storedEntry(server: IsolatedServer, id: string): StoredEntry {
  const entry = readStoredIndex(server).files.find((f) => f.id === id)
  if (!entry) throw new Error(`no index entry for ${id}`)
  return entry
}

/** Every file on disk belonging to `id`: the legacy `files/<id>` and any `files/<id>.*`. */
function blobsOf(server: IsolatedServer, id: string): string[] {
  return readdirSync(filesDirOf(server))
    .filter((name) => name === id || name.startsWith(`${id}.`))
    .sort()
}

function tempFiles(server: IsolatedServer): string[] {
  return [...readdirSync(server.dataDir), ...readdirSync(filesDirOf(server))].filter((n) => n.endsWith('.tmp'))
}

/** Adds an entry in the legacy layout (`files/<id>` holding matching bytes); `extra` adds/overrides fields. */
function seedEntry(server: IsolatedServer, body: string, extra: Record<string, unknown> = {}): StoredEntry {
  const id = crypto.randomUUID()
  const bytes = bytesOf(body)
  writeFileSync(join(filesDirOf(server), id), bytes)
  const stamp = '2026-01-01T00:00:00.000Z'
  const entry: StoredEntry = {
    id,
    name: `Seeded ${id}.crow`,
    size: bytes.length,
    createdAt: stamp,
    updatedAt: stamp,
    checksum: checksumOf(bytes),
    ...extra,
  }
  const index = readStoredIndex(server)
  writeFileSync(indexPathOf(server), JSON.stringify({ ...index, files: [...index.files, entry] }, null, 2), 'utf-8')
  return entry
}

/** Runs `fn` while index.json cannot be replaced: the data dir is read-only, files/ stays writable. */
async function withReadOnlyDataDir<T>(server: IsolatedServer, fn: () => Promise<T>): Promise<T> {
  const mode = statSync(server.dataDir).mode & 0o777
  chmodSync(server.dataDir, 0o555)
  try {
    return await fn()
  } finally {
    chmodSync(server.dataDir, mode)
  }
}

describe('CROW-282 write recovery — versioned blobs (isolated loopback server)', () => {
  const apiKey = `crow-282-synthetic-key-${crypto.randomUUID()}`
  const legacy: Principal = { label: 'legacy API key', headers: { 'X-API-Key': apiKey } }
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ apiKey, jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  test('POST and PUT store immutable versioned blobs; re-saving identical bytes keeps the version', async () => {
    const v1 = unique('versioned v1')
    const a = await upload(api, alice, 'Versioned.crow', v1)
    const e1 = storedEntry(server!, a.id)
    expect(e1.checksum).toBe(checksumOfText(v1))
    expect(e1.version).toBe(e1.checksum)
    expect(blobsOf(server!, a.id)).toEqual([`${a.id}.${e1.checksum}`])

    const v2 = unique('versioned v2')
    const updated = await put(api, alice, a.id, v2, { 'If-Match': `"${e1.checksum}"` })
    expect(updated.status).toBe(200)
    // The version is a storage detail: the public entry allowlist does not expose it.
    expect(Object.keys(JSON.parse(textOf(updated.bytes)) as object).sort()).toEqual([
      'checksum',
      'createdAt',
      'id',
      'name',
      'size',
      'updatedAt',
    ])
    const e2 = storedEntry(server!, a.id)
    expect(e2.checksum).toBe(checksumOfText(v2))
    expect(e2.version).toBe(e2.checksum)
    // The superseded version is gone once the index has switched.
    expect(blobsOf(server!, a.id)).toEqual([`${a.id}.${e2.checksum}`])
    const opened = await open(api, alice, a.id)
    expect(opened.text).toBe(v2)
    expect(opened.etag).toBe(`"${e2.checksum}"`)

    // Same bytes again map to the same version, whose blob is the current one and must survive.
    expect((await put(api, alice, a.id, v2)).status).toBe(200)
    expect(storedEntry(server!, a.id).version).toBe(e2.checksum)
    expect(blobsOf(server!, a.id)).toEqual([`${a.id}.${e2.checksum}`])
    expect((await open(api, alice, a.id)).text).toBe(v2)

    expectDeleted(await api(alice, 'DELETE', `/api/files/${a.id}`))
    expect(blobsOf(server!, a.id)).toEqual([])
    expect(tempFiles(server!)).toEqual([])
  })

  test('PUT moves a legacy file to a versioned blob and removes the superseded legacy bytes', async () => {
    const original = unique('legacy layout original')
    const seeded = seedEntry(server!, original)
    expect(blobsOf(server!, seeded.id)).toEqual([seeded.id])
    const before = await open(api, legacy, seeded.id)
    expect(before.text).toBe(original)
    expect(before.etag).toBe(`"${seeded.checksum}"`)

    const next = unique('legacy layout next')
    expect((await put(api, legacy, seeded.id, next, { 'If-Match': before.etag! })).status).toBe(200)
    const entry = storedEntry(server!, seeded.id)
    expect(entry.version).toBe(checksumOfText(next))
    expect('ownerId' in entry).toBe(false)
    expect(blobsOf(server!, seeded.id)).toEqual([`${seeded.id}.${checksumOfText(next)}`])
    expect((await open(api, legacy, seeded.id)).text).toBe(next)
  })

  test.skipIf(RUNS_AS_ROOT)(
    'a failed index save keeps the previous bytes, index and ETag, and removes the new blob',
    async () => {
      const ownedText = unique('failed save owned v1')
      const owned = await upload(api, alice, 'Failed save.crow', ownedText)
      const legacyText = unique('failed save legacy v1')
      const seeded = seedEntry(server!, legacyText)

      const cases = [
        { who: alice, id: owned.id, text: ownedText },
        { who: legacy, id: seeded.id, text: legacyText },
      ]
      for (const c of cases) {
        const before = await open(api, c.who, c.id)
        const blobsBefore = blobsOf(server!, c.id)
        const indexBefore = readFileSync(indexPathOf(server!))
        const attempted = unique('failed save attempted')

        const failed = await withReadOnlyDataDir(server!, () =>
          put(api, c.who, c.id, attempted, { 'If-Match': before.etag! }),
        )
        expect(failed.status).toBe(500)

        // Nothing switched: identical index, the previous blob only (new one removed), no temp files.
        expect(readFileSync(indexPathOf(server!)).equals(indexBefore)).toBe(true)
        expect(blobsOf(server!, c.id)).toEqual(blobsBefore)
        expect(tempFiles(server!)).toEqual([])
        const after = await open(api, c.who, c.id)
        expect(after.text).toBe(c.text)
        expect(after.etag).toBe(before.etag)

        // The client's ETag is still the current one, so its retry goes through.
        expect((await put(api, c.who, c.id, attempted, { 'If-Match': before.etag! })).status).toBe(200)
        expect((await open(api, c.who, c.id)).text).toBe(attempted)
        expect(blobsOf(server!, c.id)).toEqual([`${c.id}.${checksumOfText(attempted)}`])
      }
    },
  )

  test('GET never serves bytes that differ from the index checksum; a PUT recovers the file', async () => {
    // A versioned blob altered on disk.
    const a = await upload(api, alice, 'Tampered.crow', unique('tamper v1'))
    const e = storedEntry(server!, a.id)
    const tampered = unique('tampered bytes')
    writeFileSync(join(filesDirOf(server!), `${a.id}.${e.checksum}`), bytesOf(tampered))
    const refused = await api(alice, 'GET', `/api/files/${a.id}`)
    expect(refused.status).toBe(500)
    expect(textOf(refused.bytes)).not.toContain(tampered)
    expect(refused.headers.get('ETag')).toBeNull()

    // A legacy blob overwritten before its index save failed (the pre-fix crash window).
    const committed = unique('stale committed')
    const seeded = seedEntry(server!, committed)
    const uncommitted = unique('stale uncommitted')
    writeFileSync(join(filesDirOf(server!), seeded.id), bytesOf(uncommitted))
    const stale = await api(legacy, 'GET', `/api/files/${seeded.id}`)
    expect(stale.status).toBe(500)
    expect(textOf(stale.bytes)).not.toContain(uncommitted)
    expect(stale.headers.get('ETag')).toBeNull()

    // A write against the committed ETag replaces the bad bytes with a fresh version.
    const fixed = unique('stale fixed')
    expect((await put(api, legacy, seeded.id, fixed, { 'If-Match': `"${seeded.checksum}"` })).status).toBe(200)
    expect((await open(api, legacy, seeded.id)).text).toBe(fixed)
    expect(blobsOf(server!, seeded.id)).toEqual([`${seeded.id}.${checksumOfText(fixed)}`])
  })

  test('the offline copy tool still lists and copies legacy files, including ones updated since', async () => {
    const untouchedText = unique('tool untouched')
    const untouched = seedEntry(server!, untouchedText)
    const updatedSource = seedEntry(server!, unique('tool before update'))
    const updatedText = unique('tool after update')
    expect((await put(api, legacy, updatedSource.id, updatedText)).status).toBe(200)

    const listing = listLegacyFiles(server!.dataDir)
    expect(listing.find((l) => l.id === LEGACY_FILE.id)?.blob).toBe('ok')
    expect(listing.find((l) => l.id === untouched.id)).toMatchObject({ checksum: untouched.checksum, blob: 'ok' })
    expect(listing.find((l) => l.id === updatedSource.id)).toMatchObject({
      checksum: checksumOfText(updatedText),
      blob: 'ok',
    })

    const sources = [
      { id: untouched.id, text: untouchedText },
      { id: updatedSource.id, text: updatedText },
    ]
    for (const source of sources) {
      const copy = copyLegacyFile({
        dataDir: server!.dataDir,
        sourceId: source.id,
        ownerId: ALICE.sub,
        checksum: checksumOfText(source.text),
      })
      // The tool writes the legacy layout; the server serves it through the unversioned fallback.
      expect('version' in copy.entry).toBe(false)
      expect(blobsOf(server!, copy.newId)).toEqual([copy.newId])
      expect((await open(api, alice, copy.newId)).text).toBe(source.text)
      expect((await open(api, legacy, source.id)).text).toBe(source.text)
    }
  })
})

describe('CROW-282 write recovery — malformed metadata fails closed (isolated loopback server)', () => {
  const apiKey = `crow-282-synthetic-key-${crypto.randomUUID()}`
  const legacy: Principal = { label: 'legacy API key', headers: { 'X-API-Key': apiKey } }
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ apiKey, jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  test('only a missing ownerId is legacy: null, blank and non-string owners are visible to nobody', async () => {
    const malformedOwners: unknown[] = [null, '', '   ', 42, false, {}, []]
    const seeded = malformedOwners.map((ownerId) => {
      const body = unique('malformed owner')
      return { body, entry: seedEntry(server!, body, { ownerId }) }
    })

    const legacyIds = await listIds(api, legacy)
    const aliceIds = await listIds(api, alice)
    expect(legacyIds).toContain(LEGACY_FILE.id)
    for (const { body, entry } of seeded) {
      expect(legacyIds).not.toContain(entry.id)
      expect(aliceIds).not.toContain(entry.id)
      for (const who of [legacy, alice]) {
        expectRefused(await api(who, 'GET', `/api/files/${entry.id}`), body)
        expectRefused(await api(who, 'GET', `/api/files/${entry.id}/meta`), entry.name)
        expectRefused(await put(api, who, entry.id, unique('overwrite malformed')), body)
        expectRefused(await api(who, 'DELETE', `/api/files/${entry.id}`), body)
      }
      // Untouched on disk.
      expect(storedEntry(server!, entry.id)).toEqual(entry)
      expect(readFileSync(join(filesDirOf(server!), entry.id), 'utf-8')).toBe(body)
    }
  })

  test('a signed-in token with a blank subject gets no workspace', async () => {
    const blank = await signIn({ sub: '   ', email: 'blank@crow-282.invalid', name: 'Synthetic Blank' })
    expect((await api(blank, 'GET', '/api/files')).status).toBe(401)
    const created = await api(blank, 'POST', '/api/files', {
      body: bytesOf(unique('blank subject upload')),
      headers: { 'Content-Type': 'application/octet-stream', 'X-File-Name': 'Blank.crow' },
    })
    expect(created.status).toBe(401)
  })

  test('an entry with a version field never falls back to the legacy files/<id> blob', async () => {
    // Every seeded files/<id> holds bytes that DO match the checksum: only a forbidden fallback serves them.
    const malformedVersions: unknown[] = [null, '', 'not-a-checksum', '../index.json', '0000000000000000', 42]
    for (const version of malformedVersions) {
      const body = unique('malformed version')
      const entry = seedEntry(server!, body, { version })
      const res = await api(legacy, 'GET', `/api/files/${entry.id}`)
      expect(res.status).toBe(500)
      expect(textOf(res.bytes)).not.toContain(body)
      expect(res.headers.get('ETag')).toBeNull()
    }

    // A well-formed version whose versioned blob is absent is missing data, not a legacy file.
    const body = unique('versioned without blob')
    const entry = seedEntry(server!, body, { version: checksumOfText(body) })
    expect(existsSync(join(filesDirOf(server!), entry.id))).toBe(true)
    const res = await api(legacy, 'GET', `/api/files/${entry.id}`)
    expect(res.status).toBe(404)
    expect(textOf(res.bytes)).not.toContain(body)
  })
})

// ── Preference sync (one blob per signed-in account) ──

interface PreferenceBody {
  updatedAt: number
  data: Record<string, string>
}

const preferenceBody = (theme: string, updatedAt = Date.now()): PreferenceBody => ({
  updatedAt,
  data: { 'crossdraw:theme': theme, 'crossdraw:default-unit': 'mm' },
})

describe('CROW-282 preference sync — API key mode (isolated loopback server)', () => {
  const apiKey = `crow-282-synthetic-key-${crypto.randomUUID()}`
  const legacy: Principal = { label: 'legacy API key', headers: { 'X-API-Key': apiKey } }
  const nobody: Principal = { label: 'no credentials', headers: {} }
  let server: IsolatedServer | undefined
  let api: Api
  let alice: Principal
  let bob: Principal

  beforeAll(async () => {
    server = await launchIsolatedServer({ apiKey, jwksUrl: idp!.jwksUrl })
    api = makeClient(server)
    alice = await signIn(ALICE)
    bob = await signIn(BOB)
  }, HOOK_TIMEOUT_MS)

  afterAll(async () => {
    await server?.stop()
    server = undefined
  }, HOOK_TIMEOUT_MS)

  const getPrefs = (who: Principal) => api(who, 'GET', '/api/preferences')
  const putPrefs = (who: Principal, body: unknown) => sendJson(api, who, 'PUT', '/api/preferences', body)
  async function readPrefs(who: Principal): Promise<PreferenceBody> {
    const res = await getPrefs(who)
    expect(res.status).toBe(200)
    return parseJson<PreferenceBody>(res)
  }

  test('each signed-in user has a separate preference blob', async () => {
    expect((await getPrefs(alice)).status).toBe(404)
    const aliceTheme = unique('alice theme')
    const saved = await putPrefs(alice, preferenceBody(aliceTheme))
    expect(saved.status).toBe(200)
    expect(parseJson(saved)).toMatchObject({ ok: true })

    const bobBefore = await getPrefs(bob)
    expect(bobBefore.status).toBe(404)
    expect(textOf(bobBefore.bytes)).not.toContain(aliceTheme)

    const bobTheme = unique('bob theme')
    expect((await putPrefs(bob, preferenceBody(bobTheme))).status).toBe(200)
    expect((await readPrefs(alice)).data['crossdraw:theme']).toBe(aliceTheme)
    expect((await readPrefs(bob)).data['crossdraw:theme']).toBe(bobTheme)
    expect((await getPrefs(alice)).headers.get('Cache-Control')).toBe('no-store')
  })

  test('the shared API key and missing credentials get no preference blob', async () => {
    const aliceTheme = unique('alice key check')
    expect((await putPrefs(alice, preferenceBody(aliceTheme))).status).toBe(200)
    const before = await readPrefs(alice)

    for (const who of [legacy, nobody]) {
      for (const res of [await getPrefs(who), await putPrefs(who, preferenceBody(unique(`${who.label} theme`)))]) {
        expect(res.status).toBe(401)
        expect(textOf(res.bytes)).not.toContain(aliceTheme)
      }
    }
    expect(await readPrefs(alice)).toEqual(before)
  })

  test('older timestamps are refused with 409 and the newer copy is kept', async () => {
    const newer = unique('alice newer')
    const ok = await putPrefs(alice, preferenceBody(newer))
    expect(ok.status).toBe(200)
    const savedAt = parseJson<{ updatedAt: number }>(ok).updatedAt
    expect(typeof savedAt).toBe('number')

    const stale = await putPrefs(alice, preferenceBody(unique('alice older'), savedAt - 1))
    expect(stale.status).toBe(409)
    expect(parseJson(stale)).toMatchObject({ error: 'Stale preferences', updatedAt: savedAt })
    expect(await readPrefs(alice)).toEqual({ updatedAt: savedAt, data: preferenceBody(newer).data })

    const later = unique('alice later')
    expect((await putPrefs(alice, preferenceBody(later, savedAt + 1))).status).toBe(200)
    expect((await readPrefs(alice)).data['crossdraw:theme']).toBe(later)
  })

  test('a timestamp ahead of the server clock is stored at server time and does not lock out later writes', async () => {
    const future = Date.now() + 24 * 60 * 60 * 1000
    const res = await putPrefs(bob, preferenceBody(unique('bob future'), future))
    expect(res.status).toBe(200)
    const savedAt = parseJson<{ updatedAt: number }>(res).updatedAt
    expect(savedAt).toBeLessThan(future)
    expect(savedAt).toBeLessThanOrEqual(Date.now())

    await Bun.sleep(5)
    const now = unique('bob now')
    expect((await putPrefs(bob, preferenceBody(now, Date.now()))).status).toBe(200)
    expect((await readPrefs(bob)).data['crossdraw:theme']).toBe(now)
  })

  test('malformed preferences are rejected and the stored copy is kept', async () => {
    expect((await putPrefs(alice, preferenceBody(unique('alice keep')))).status).toBe(200)
    const before = await readPrefs(alice)

    const invalid: unknown[] = [
      { data: { 'crossdraw:theme': 'dark' } },
      { updatedAt: 'now', data: {} },
      { updatedAt: -1, data: {} },
      { updatedAt: Date.now(), data: null },
      { updatedAt: Date.now(), data: ['dark'] },
      { updatedAt: Date.now(), data: { 'crossdraw:theme': 42 } },
      ['not', 'an', 'object'],
    ]
    for (const body of invalid) expect((await putPrefs(alice, body)).status).toBe(400)
    const notJson = await api(alice, 'PUT', '/api/preferences', {
      body: bytesOf('not json'),
      headers: { 'Content-Type': 'application/json' },
    })
    expect(notJson.status).toBe(400)

    expect(await readPrefs(alice)).toEqual(before)
  })

  test('saves are atomic per-account files with no temp files or shared-key blob left behind', async () => {
    const { readdirSync, readFileSync } = await import('fs')
    const dir = join(server!.dataDir, 'preferences')
    const names = readdirSync(dir).sort()
    expect(names).toEqual([`${ALICE.sub}.json`, `${BOB.sub}.json`].sort())
    for (const name of names) {
      const stored = JSON.parse(readFileSync(join(dir, name), 'utf-8')) as PreferenceBody
      expect(typeof stored.updatedAt).toBe('number')
      expect(typeof stored.data['crossdraw:theme']).toBe('string')
    }
  })
})
