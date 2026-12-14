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
 *    If-Match returns 412 and the server keeps the newer copy.
 */
import { afterAll, beforeAll, describe, expect, test } from 'bun:test'
import type { Subprocess } from 'bun'
import { createHash } from 'crypto'
import { copyFileSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from 'fs'
import { tmpdir } from 'os'
import { join, resolve } from 'path'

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
