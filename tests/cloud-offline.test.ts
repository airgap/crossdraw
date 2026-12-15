import { expect, test } from 'bun:test'
import { generateKeyPairSync, sign } from 'node:crypto'
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { attemptOtp, getSession, logout, setAuthConfig } from '@/auth/auth'
import {
  CloudRequestError,
  deleteFile,
  downloadFile,
  updateFile,
  listCloudFiles,
  setCloudConfig,
} from '@/cloud/cloud-client'
import {
  createShare,
  decodeShareDocument,
  deleteShare,
  fetchEditShareData,
  listShares,
  sameOriginCollabUrl,
} from '@/cloud/share-client'
import { CollabProvider } from '@/collab/collab-provider'
import { getRasterData } from '@/store/raster-data'
import { encodeDocument } from '@/io/file-format'
import { openDesignBuffer } from '@/io/open-file'
import { getActiveCloudFileId, useEditorStore } from '@/store/editor.store'
import { activeInkLayer, createInkLayer, selectedInkMark, useInkTool } from '@/tools/ink'
import { beginPencilStroke, endPencilStroke, updatePencilStroke } from '@/tools/pencil'
import { setPressureMapping } from '@/tools/pressure'

const host = '127.0.0.1'
const store = useEditorStore.getState
const board = () => store().document.artboards[0]!

// Only the issuer is synthetic. The normal OTP client fetches the profile and the real
// file service independently verifies the signed subject against this temporary JWKS.
function identityProvider() {
  const { publicKey, privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048 })
  const kid = crypto.randomUUID()
  const key = { ...publicKey.export({ format: 'jwk' }), kid, alg: 'RS256', use: 'sig' }
  const users = new Map<string, string>()
  const encode = (value: object) => Buffer.from(JSON.stringify(value)).toString('base64url')
  return Bun.serve({
    hostname: host,
    port: 0,
    async fetch(req) {
      const { origin, pathname } = new URL(req.url)
      if (pathname === '/keys') return Response.json({ keys: [key] })
      if (pathname === '/attempt-otp') {
        const { email } = (await req.json()) as { email: string }
        if (!['alice@example.test', 'bob@example.test'].includes(email)) return new Response(null, { status: 403 })
        const claims = { iss: origin, aud: 'offline', sub: email, exp: Math.floor(Date.now() / 1000) + 300 }
        const data = encode({ alg: 'RS256', kid }) + '.' + encode(claims)
        const sessionId = data + '.' + sign('sha256', Buffer.from(data), privateKey).toString('base64url')
        users.set('sessionId=' + sessionId, email)
        return Response.json({ sessionId })
      }
      const email = users.get(req.headers.get('cookie') ?? '')
      if (pathname === '/get-current-user' && email) return Response.json({ id: email, email })
      return new Response(null, { status: 401 })
    },
  })
}

function draw(y: number) {
  const before = store().historyIndex
  beginPencilStroke(10, y, board().id, 0.25)
  updatePencilStroke(40, y, 0.75)
  endPencilStroke()
  expect(store().historyIndex).toBe(before + 1)
  const layer = activeInkLayer(board(), store().selection)!
  const mark = selectedInkMark(layer, store().selection)!
  expect(mark.paths[0]!.segments).toEqual([
    { type: 'move', x: 10, y },
    { type: 'line', x: 40, y },
  ])
  expect(mark.stroke.widthProfile).toEqual([
    [0, 0.25],
    [1, 0.75],
  ])
  return store().document
}

async function expectHidden(request: Promise<unknown>) {
  try {
    await request
  } catch (error) {
    if (!(error instanceof CloudRequestError)) throw error
    expect(error.status).toBe(404)
    return error.message
  }
  throw new Error('A different account accessed a private drawing')
}

async function exerciseShare(url: string) {
  // The child runs without a browser. Give the editor the same origin as the loopback service.
  Object.assign(window.location, { protocol: 'http:', host: new URL(url).host, origin: url, href: url + '/' })
  const bytes = await Bun.file(join(import.meta.dir, '../native/fixtures/paint.crow')).arrayBuffer()
  await attemptOtp('alice@example.test', '000000', 'synthetic')
  const view = await createShare(bytes, { permission: 'view' })
  const password = crypto.randomUUID()
  const edit = await createShare(bytes, { permission: 'edit', password })
  logout()
  const guest = await attemptOtp('bob@example.test', '000000', 'synthetic')
  expect(await listShares()).toEqual([])
  await expect(fetchEditShareData(view.slug)).rejects.toMatchObject({ status: 403 })
  await expect(fetchEditShareData(edit.slug)).rejects.toMatchObject({ status: 403 })
  await expect(deleteShare(edit.slug)).rejects.toThrow('404')
  const data = await fetchEditShareData(edit.slug, undefined, password)
  const shared = decodeShareDocument(data.documentData)
  expect(new Uint8Array(shared)).toEqual(new Uint8Array(bytes))
  expect(edit.roomId).toBe(data.roomId)
  const ws = sameOriginCollabUrl(url)
  const peer = new CollabProvider(data.roomId, ws, 'guest', guest.accessToken, 'Guest', password)
  logout()
  await attemptOtp('alice@example.test', '000000', 'synthetic')
  openDesignBuffer(shared, 'paint.crow')
  const layer = board().layers[0]!
  if (layer.type !== 'raster') throw new Error('Expected a paint layer')
  const id = layer.imageChunkId
  const original = getRasterData(id)!.data.slice()
  const changed = original.slice()
  changed[0] = original[0]! ^ 255
  const connected = (provider: CollabProvider) =>
    new Promise<void>((resolve) => {
      if (provider.state === 'connected') return resolve()
      provider.onStateChange((state) => {
        if (state === 'connected') resolve()
      })
    })
  try {
    store().startCollabSession(data.roomId, ws, password)
    const owner = store().collabProvider!
    peer.connect()
    await Promise.all([connected(owner), connected(peer)])
    expect(store().isDirty).toBe(false)
    const prior = store().document
    const sendPixels = async (pixels: ArrayBuffer) => {
      const received = new Promise<string>((resolve) => {
        const off = owner.onRasterUpdate((chunk) => {
          off()
          resolve(chunk)
        })
      })
      peer.broadcastRasterUpdate(id, pixels)
      expect(await received).toBe(id)
    }
    await sendPixels(changed.buffer.slice(4))
    expect(getRasterData(id)!.data).toEqual(original)
    expect(store().isDirty).toBe(false)
    await sendPixels(changed.buffer)
    expect(getRasterData(id)!.data).toEqual(changed)
    expect(store().isDirty).toBe(true)
    expect(store().document).not.toBe(prior)
    const rename = async (name: string, timestamp: number) => {
      const delivered = new Promise<void>((resolve) => {
        const off = owner.onRemoteOperation(() => {
          off()
          resolve()
        })
      })
      peer.broadcastOperation({
        id: crypto.randomUUID(),
        clientId: peer.clientId,
        timestamp,
        type: 'update-layer',
        path: ['artboards', board().id, 'layers', layer.id],
        value: { name },
      })
      await delivered
      expect(board().layers[0]!.name).toBe(name)
    }
    const other = board().layers[1]!
    const acknowledged = new Promise<void>((resolve) => {
      let count = 0
      const off = owner.onAcknowledged(() => {
        if (++count === 3) {
          off()
          resolve()
        }
      })
    })
    const revisions: string[] = []
    const replayed = new Promise<void>((resolve) => {
      const off = peer.onRemoteOperation((op) => {
        if (op.type !== 'update-layer' || op.path[3] !== other.id) return
        revisions.push((op.value as { name: string }).name)
        if (revisions.length === 3) {
          off()
          resolve()
        }
      })
    })
    store().updateLayer(board().id, other.id, { name: 'Local ink' })
    store().undo()
    expect(board().layers[1]!.name).toBe(other.name)
    const now = Date.now()
    await rename('First pass', now)
    expect(board().layers[1]!.name).toBe(other.name)
    store().redo()
    expect(board().layers[1]!.name).toBe('Local ink')
    const first = store().document
    await rename('Second pass', now + 1)
    expect(board().layers[1]!.name).toBe('Local ink')
    await Promise.all([replayed, acknowledged])
    expect(store().crdtDocument!.pendingCount).toBe(0)
    expect(revisions).toEqual(['Local ink', other.name, 'Local ink'])
    expect(first.artboards[0]!.layers[0]!.name).toBe('First pass')
    const closed = [owner, peer].map((provider) => new Promise((resolve) => provider.onTerminated(resolve)))
    await deleteShare(edit.slug)
    expect(await Promise.all(closed)).toEqual(['revoked', 'revoked'])
    expect(store().collabProvider).toBeNull()
    await expect(fetchEditShareData(edit.slug, undefined, password)).rejects.toMatchObject({ status: 404 })
    expect(store().isDirty).toBe(true)
    const local = encodeDocument(store().document, getRasterData)
    openDesignBuffer(bytes, 'original.crow')
    expect(getRasterData(id)!.data).toEqual(original)
    openDesignBuffer(local, 'local.crow')
    expect(board().layers[0]!.name).toBe('Second pass')
    expect(board().layers[1]!.name).toBe('Local ink')
    expect(getRasterData(id)!.data).toEqual(changed)
    await deleteShare(view.slug)
    expect(await listShares()).toEqual([])
  } finally {
    peer.disconnect()
    if (store().collabProvider) store().leaveCollabSession()
    logout()
  }
}

async function exerciseEditor(root: string, proc: Bun.Subprocess) {
  const signIn = async (email: string) => {
    const session = await attemptOtp(email, '000000', 'synthetic')
    expect(session.user.id).toBe(email)
  }

  await signIn('alice@example.test')
  store().newDocument({ title: 'Offline', width: 64, height: 64 })
  useEditorStore.setState({ penStabilization: 0 })
  useInkTool.setState({ pen: 'round' })
  setPressureMapping({ sizeMin: 0, sizeMax: 100, enabled: true })
  createInkLayer(board())
  const original = draw(10)
  const saved = await store().saveToCloud()
  if (saved.status !== 'saved') throw new Error('Initial upload ' + saved.status)
  const id = saved.entry.id
  expect(store().isDirty).toBe(false)
  const edited = draw(20)
  const index = store().historyIndex
  logout()
  expect(getActiveCloudFileId(store())).toBeNull()
  await signIn('bob@example.test')
  expect(await listCloudFiles()).toEqual([])
  const denied = await expectHidden(downloadFile(id))
  await expectHidden(updateFile(id, encodeDocument(edited)))
  await expectHidden(deleteFile(id))
  expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
  expect(await store().openFromCloud(id, { discardChanges: true })).toEqual({ status: 'error', error: denied })
  expect(store().document).toEqual(edited)
  expect(store().historyIndex).toBe(index)
  expect(store().isDirty).toBe(true)
  logout()
  await signIn('alice@example.test')
  expect(getActiveCloudFileId(store())).toBe(id)
  expect(new Uint8Array(await downloadFile(id))).toEqual(new Uint8Array(encodeDocument(original)))

  expect(proc.exitCode).toBeNull()
  expect(proc.signalCode).toBeNull()
  proc.kill()
  await proc.exited
  expect((await store().saveToCloud()).status).toBe('error')
  expect(store().isDirty).toBe(true)
  expect(store().document).toEqual(edited)
  logout()
  expect(getSession()).toBeNull()
  expect((await store().saveToCloud({ auto: true })).status).toBe('skipped')
  const offline = draw(30)
  store().undo()
  expect(store().document).toEqual(edited)
  store().undo()
  expect(store().document).toEqual(original)
  store().redo()
  expect(store().document).toEqual(edited)
  store().redo()
  expect(store().document).toEqual(offline)

  const path = join(root, 'local.crow')
  await Bun.write(path, encodeDocument(offline))
  store().newDocument()
  openDesignBuffer(await Bun.file(path).arrayBuffer(), path)
  expect(store().document).toEqual(offline)
  expect(store().cloudFileId).toBeNull()
  expect(store().canUndo()).toBe(false)
  store().selectLayer(board().layers[0]!.id)
  const continued = draw(40)
  expect(store().isDirty).toBe(true)
  store().undo()
  expect(store().document).toEqual(offline)
  store().redo()
  expect(store().document).toEqual(continued)
  expect(new Uint8Array(await Bun.file(path).arrayBuffer())).toEqual(new Uint8Array(encodeDocument(offline)))
}

async function runOffline(root: string) {
  using idp = identityProvider()
  const issuer = idp.url.origin
  setAuthConfig({ apiBaseUrl: issuer })
  // The server resolves its data directory relative to main.ts. Never use the checkout.
  const dir = join(root, 'server')
  mkdirSync(dir)
  for (const file of ['main.ts', 'auth.ts', 'ws.ts'])
    copyFileSync(join(import.meta.dir, '../server', file), join(dir, file))

  // A competing process can take a reserved port before the file service binds it.
  for (let attempt = 1; ; attempt++) {
    const probe = Bun.serve({ hostname: host, port: 0, fetch: () => new Response(null, { status: 404 }) })
    const port = String(probe.port)
    probe.stop(true)
    await using proc = Bun.spawn([process.execPath, '--no-install', 'server/main.ts', '--host', host, '--port', port], {
      cwd: root,
      stdin: 'ignore',
      stdout: 'pipe',
      stderr: 'pipe',
      timeout: 6000,
      killSignal: 'SIGKILL',
      env: {
        HOME: root,
        TMPDIR: root,
        BUN_RUNTIME_TRANSPILER_CACHE_PATH: '0',
        CROSSDRAW_JWT_ISSUER: issuer,
        CROSSDRAW_JWT_AUDIENCE: 'offline',
        CROSSDRAW_JWKS_URL: issuer + '/keys',
        CROSSDRAW_API_KEY: crypto.randomUUID(),
      },
    })

    const url = 'http://' + host + ':' + port
    const errorLog = new Response(proc.stderr).text()
    const reader = proc.stdout.getReader()
    let startup = ''
    while (!startup.includes(url)) {
      const { value, done } = await reader.read()
      if (done) break
      startup += new TextDecoder().decode(value)
    }
    reader.releaseLock()
    if (!startup.includes(url)) {
      const status = await proc.exited
      const errors = await errorLog
      if (attempt < 3 && errors.includes('EADDRINUSE')) continue
      throw new Error('Cloud test server failed to start (' + (proc.signalCode ?? status) + '): ' + errors)
    }
    setCloudConfig({ serverUrl: url, apiKey: '' })
    await exerciseShare(url)
    await exerciseEditor(root, proc)
    return
  }
}

test('CROW-282 preserves shared paint and local ink through revocation, denied access, outage and logout', async () => {
  // Auth and editor state are process-wide. The child uses the normal browser test preload
  // while keeping every session, localStorage key and document in the parent untouched.
  if (process.env['CROSSDRAW_OFFLINE_CHILD'] === '1') {
    const root = mkdtempSync(join(tmpdir(), 'crow-editor-'))
    try {
      await runOffline(root)
    } finally {
      rmSync(root, { recursive: true })
    }
    return
  }
  const root = mkdtempSync(join(tmpdir(), 'crow-offline-'))
  try {
    const child = Bun.spawnSync([process.execPath, '--no-install', 'test', import.meta.path], {
      cwd: join(import.meta.dir, '..'),
      stdin: 'ignore',
      stdout: 'pipe',
      stderr: 'pipe',
      timeout: 20000,
      killSignal: 'SIGKILL',
      env: { HOME: root, TMPDIR: root, BUN_RUNTIME_TRANSPILER_CACHE_PATH: '0', CROSSDRAW_OFFLINE_CHILD: '1' },
    })
    expect(child.exitCode, child.stderr.toString() + child.stdout.toString()).toBe(0)
  } finally {
    rmSync(root, { recursive: true })
  }
}, 25000)
