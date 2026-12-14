import { afterEach, describe, expect, test } from 'bun:test'
import {
  decodeShareDocument,
  editShareRequestConfig,
  editShareUsesCredentials,
  fetchEditShareData,
  getShareUrl,
  isSharePasswordError,
  parseEditSharePath,
  resolveCollabInviteUrl,
  sameOriginCollabUrl,
  ShareRequestError,
} from '@/cloud/share-client'

const ORIGIN = 'https://draw.example.com'
const realFetch = globalThis.fetch
const g = globalThis as unknown as { localStorage?: unknown }
const hadStorage = 'localStorage' in g
const realStorage = g.localStorage

function useCloudConfig(serverUrl: string, apiKey: string) {
  const items = new Map<string, string>([['crossdraw:cloud-config', JSON.stringify({ serverUrl, apiKey })]])
  g.localStorage = {
    getItem: (k: string) => items.get(k) ?? null,
    setItem: (k: string, v: string) => void items.set(k, v),
    removeItem: (k: string) => void items.delete(k),
  }
}

interface Captured {
  url: string
  init: RequestInit
}

function mockFetch(status: number, body: unknown): Captured[] {
  const calls: Captured[] = []
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    calls.push({ url, init })
    return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
  }) as unknown as typeof fetch
  return calls
}

afterEach(() => {
  globalThis.fetch = realFetch
  if (hadStorage) g.localStorage = realStorage
  else delete g.localStorage
})

describe('getShareUrl', () => {
  test('view shares keep /share/<slug>', () => {
    expect(getShareUrl('abc123', ORIGIN)).toBe(`${ORIGIN}/share/abc123`)
    expect(getShareUrl('abc123', ORIGIN, 'view')).toBe(`${ORIGIN}/share/abc123`)
  })

  test('edit shares use /edit/<slug>', () => {
    expect(getShareUrl('abc123', ORIGIN, 'edit')).toBe(`${ORIGIN}/edit/abc123`)
    expect(getShareUrl('abc123', `${ORIGIN}/`, 'edit')).toBe(`${ORIGIN}/edit/abc123`)
  })
})

describe('parseEditSharePath', () => {
  test('accepts server slugs', () => {
    expect(parseEditSharePath('/edit/abc123')).toBe('abc123')
    expect(parseEditSharePath('/edit/abc123/')).toBe('abc123')
  })

  test('rejects other paths and malformed slugs', () => {
    const paths = ['/share/abc123', '/edit/', '/edit', '/edit/ABC', '/edit/a/b', '/edit/..%2Fx', '/x/edit/abc', '/']
    for (const path of paths) expect(parseEditSharePath(path)).toBeNull()
  })
})

describe('editShareRequestConfig', () => {
  test('keeps the API key only for the configured server', () => {
    const expected = { serverUrl: ORIGIN, apiKey: 'k' }
    expect(editShareRequestConfig(ORIGIN, { serverUrl: ORIGIN, apiKey: 'k' })).toEqual(expected)
    expect(editShareRequestConfig(ORIGIN, { serverUrl: `${ORIGIN}/`, apiKey: 'k' })).toEqual(expected)
    expect(editShareUsesCredentials(ORIGIN, { serverUrl: ORIGIN, apiKey: 'k' })).toBe(true)
  })

  test('sends no API key to a page origin that is not the configured server', () => {
    const anonymous = { serverUrl: ORIGIN, apiKey: '' }
    expect(editShareRequestConfig(ORIGIN, { serverUrl: 'https://cloud.example.org', apiKey: 'k' })).toEqual(anonymous)
    expect(editShareRequestConfig(ORIGIN, { serverUrl: '', apiKey: 'k' })).toEqual(anonymous)
    const lookalike = { serverUrl: 'https://draw.example.com.evil.test', apiKey: 'k' }
    expect(editShareUsesCredentials(ORIGIN, lookalike)).toBe(false)
  })
})

describe('collab endpoints', () => {
  test('same-origin /ws', () => {
    expect(sameOriginCollabUrl(ORIGIN)).toBe('wss://draw.example.com/ws')
    expect(sameOriginCollabUrl('http://localhost:3000')).toBe('ws://localhost:3000/ws')
  })

  test('invites without a server use this origin', () => {
    expect(resolveCollabInviteUrl(null, ORIGIN)).toBe('wss://draw.example.com/ws')
    expect(resolveCollabInviteUrl('', ORIGIN)).toBe('wss://draw.example.com/ws')
  })

  test('invites naming this origin still use its /ws', () => {
    expect(resolveCollabInviteUrl('wss://draw.example.com', ORIGIN)).toBe('wss://draw.example.com/ws')
    expect(resolveCollabInviteUrl('wss://draw.example.com/anything', ORIGIN)).toBe('wss://draw.example.com/ws')
  })

  test('invites naming another server are refused', () => {
    for (const server of [
      'wss://evil.example/ws',
      'ws://draw.example.com/ws', // different scheme = different origin
      'wss://draw.example.com:444/ws',
      'wss://draw.example.com.evil.test/ws',
      'not a url',
      'javascript:alert(1)',
    ]) {
      expect(resolveCollabInviteUrl(server, ORIGIN)).toBeNull()
    }
  })
})

describe('decodeShareDocument', () => {
  test('decodes the base64 payload to bytes', () => {
    const bytes = new Uint8Array([0x44, 0x45, 0x53, 0x49, 0x47, 0x4e, 0, 255, 128])
    const b64 = btoa(String.fromCharCode(...bytes))
    expect(new Uint8Array(decodeShareDocument(b64))).toEqual(bytes)
    expect(decodeShareDocument('').byteLength).toBe(0)
  })

  test('rejects data that is not base64', () => {
    expect(() => decodeShareDocument('not base64!')).toThrow()
    expect(() => decodeShareDocument('abc')).toThrow()
  })
})

describe('fetchEditShareData', () => {
  const ok = { documentData: 'REVTSUdO', name: 'Poster', roomId: 'share-abc123', permission: 'edit' }

  test('requests the page origin with no credentials when it is not the configured server', async () => {
    useCloudConfig('https://cloud.example.org', 'secret-key')
    const calls = mockFetch(200, ok)
    const signal = new AbortController().signal
    const data = await fetchEditShareData('abc123', editShareRequestConfig(ORIGIN), undefined, signal)
    expect(data).toEqual(ok as typeof data)
    expect(calls).toHaveLength(1)
    expect(calls[0]!.url).toBe(`${ORIGIN}/api/shares/abc123/data`)
    const headers = calls[0]!.init.headers as Record<string, string>
    expect(headers['X-API-Key']).toBeUndefined()
    expect(headers['Authorization']).toBeUndefined()
    expect(calls[0]!.init.redirect).toBe('error')
    expect(calls[0]!.init.signal).toBe(signal)
  })

  test('sends the API key to the configured server and the password as a query parameter', async () => {
    useCloudConfig(ORIGIN, 'secret-key')
    const calls = mockFetch(200, ok)
    await fetchEditShareData('abc123', editShareRequestConfig(ORIGIN), 'p&ss word')
    expect(calls[0]!.url).toBe(`${ORIGIN}/api/shares/abc123/data?password=p%26ss%20word`)
    expect((calls[0]!.init.headers as Record<string, string>)['X-API-Key']).toBe('secret-key')
  })

  test('password failures are recognisable', async () => {
    for (const error of ['Password required', 'Incorrect password']) {
      mockFetch(403, { error })
      const err = await fetchEditShareData('abc123', { serverUrl: ORIGIN, apiKey: '' }).catch((e) => e)
      expect(err).toBeInstanceOf(ShareRequestError)
      expect(isSharePasswordError(err)).toBe(true)
      expect((err as ShareRequestError).message).toBe(error)
    }
  })

  test('other failures are not password prompts', async () => {
    mockFetch(403, { error: 'This share does not allow editing' })
    const forbidden = await fetchEditShareData('abc123', { serverUrl: ORIGIN, apiKey: '' }).catch((e) => e)
    expect(isSharePasswordError(forbidden)).toBe(false)

    mockFetch(401, { error: 'Unauthorized' })
    const unauthorized = await fetchEditShareData('abc123', { serverUrl: ORIGIN, apiKey: '' }).catch((e) => e)
    expect(unauthorized).toBeInstanceOf(ShareRequestError)
    expect((unauthorized as ShareRequestError).status).toBe(401)
    expect(isSharePasswordError(unauthorized)).toBe(false)
    expect(isSharePasswordError(new Error('Password required'))).toBe(false)
  })

  test('rejects responses that are not edit-share data', async () => {
    for (const body of [
      { ...ok, permission: 'view' },
      { ...ok, roomId: '' },
      { ...ok, roomId: undefined },
      { ...ok, documentData: 42 },
      null,
    ]) {
      mockFetch(200, body)
      await expect(fetchEditShareData('abc123', { serverUrl: ORIGIN, apiKey: '' })).rejects.toThrow(
        'Invalid edit share response',
      )
    }
  })

  test('never requests a malformed slug', async () => {
    const calls = mockFetch(200, ok)
    await expect(fetchEditShareData('../files', { serverUrl: ORIGIN, apiKey: '' })).rejects.toThrow()
    expect(calls).toHaveLength(0)
  })

  test('cancellation rejects the request', async () => {
    globalThis.fetch = ((_url: string, init: RequestInit) =>
      new Promise((_resolve, reject) => {
        init.signal?.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError')))
      })) as unknown as typeof fetch
    const controller = new AbortController()
    const pending = fetchEditShareData('abc123', { serverUrl: ORIGIN, apiKey: '' }, undefined, controller.signal)
    controller.abort()
    await expect(pending).rejects.toThrow('Aborted')
  })
})
