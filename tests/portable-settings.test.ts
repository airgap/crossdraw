import { describe, test, expect, beforeEach } from 'bun:test'
import { readFileSync } from 'node:fs'
import {
  BRUSH_PRESETS_KEY,
  BRUSH_SETTING_FIELDS,
  DYNAMICS_KEY_PREFIX,
  DYNAMICS_MAPPING_FIELDS,
  PORTABLE_SETTINGS_LIMITS,
  PortableSettingsError,
  SHORTCUTS_KEY,
  SHORTCUT_ACTION_IDS,
  collectPortableSettings,
  encodePortableSettings,
  type PortablePreset,
  type PortableSettingsDraft,
  type PortableSettingsPayload,
  type SettingsReader,
} from '@/io/portable-settings'
import { getBuiltInPresets, getCustomPresets, savePreset, type BrushPreset } from '@/tools/brush-presets'
import { getBrushSettings, setBrushSettings } from '@/tools/brush'
import { defaultScatterSettings, getScatterSettings, setScatterSettings } from '@/tools/scatter-brush'
import {
  getPressureMapping,
  loadDynamics,
  resetPressureMapping,
  saveDynamics,
  setPressureMapping,
} from '@/tools/pressure'

// ── Environment: an in-memory Web Storage (the app modules use the global) ──

class MemoryStorage {
  private map = new Map<string, string>()
  getItem(key: string) {
    return this.map.has(key) ? this.map.get(key)! : null
  }
  setItem(key: string, value: string) {
    this.map.set(key, String(value))
  }
  removeItem(key: string) {
    this.map.delete(key)
  }
  clear() {
    this.map.clear()
  }
  key(index: number) {
    return [...this.map.keys()][index] ?? null
  }
  get length() {
    return this.map.size
  }
  snapshot() {
    return [...this.map.entries()]
  }
}

let storage: MemoryStorage
const NOW = Date.UTC(2026, 11, 14, 10, 0, 0)

beforeEach(() => {
  storage = new MemoryStorage()
  ;(globalThis as { localStorage?: unknown }).localStorage = storage
  resetPressureMapping()
  setBrushSettings({ size: 10, hardness: 0.8, opacity: 1, flow: 1, color: '#000000', spacing: 0.25 })
  setScatterSettings({ ...defaultScatterSettings })
})

/** A reader that only permits getItem and records every key read. */
function recordingReader(backing: MemoryStorage) {
  const reads: string[] = []
  const reader = new Proxy(
    {},
    {
      get(_, prop) {
        if (prop === 'getItem') {
          return (key: string) => {
            reads.push(key)
            return backing.getItem(key)
          }
        }
        throw new Error('Unexpected storage access: ' + String(prop))
      },
    },
  ) as SettingsReader
  return { reader, reads }
}

/** Fails if anything attempts a network request while `fn` runs. */
function withoutNetwork<T>(fn: () => T): T {
  const g = globalThis as Record<string, unknown>
  const names = ['fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource']
  const saved = names.map((name) => [name, g[name]] as const)
  const attempts: string[] = []
  for (const name of names) {
    g[name] = function blocked() {
      attempts.push(name)
      throw new Error('Network access attempted: ' + name)
    }
  }
  try {
    return fn()
  } finally {
    for (const [name, value] of saved) g[name] = value
    expect(attempts).toEqual([])
  }
}

function exportNow(platform: 'web' | 'android' | 'ios' | 'electron' = 'web') {
  const draft = collectPortableSettings(storage, { platform, now: NOW })
  return { draft, file: encodePortableSettings(draft, { consent: true }) }
}

function parse(text: string) {
  return JSON.parse(text) as PortableSettingsPayload
}

function refusal(fn: () => unknown) {
  try {
    fn()
  } catch (error) {
    expect(error).toBeInstanceOf(PortableSettingsError)
    return (error as PortableSettingsError).code
  }
  throw new Error('Expected a refusal')
}

/** Writes a shortcut override object in the exact format saveCustomBindings() uses. */
function storeShortcuts(overrides: Record<string, string>) {
  storage.setItem(SHORTCUTS_KEY, JSON.stringify(overrides))
}

function validPreset(id: string, extra: Partial<BrushPreset['settings']> = {}): PortablePreset {
  return {
    id,
    name: 'Brush ' + id,
    category: 'custom',
    settings: { size: 12, hardness: 0.5, opacity: 1, flow: 1, color: '#123456', spacing: 0.2, ...extra },
  }
}

// ═══════════════════════════════════════════════════════════
// Round trip
// ═══════════════════════════════════════════════════════════

describe('round trip with real producers', () => {
  test('storage → UTF-8 JSON → restored storage → identical bytes, readable by the real loaders', () => {
    // A preset saved exactly as the "Save brush" button does.
    setBrushSettings({ size: 33, hardness: 0.35, opacity: 0.6, flow: 0.45, color: '#a1b2c3', spacing: 0.3 })
    setScatterSettings({ scatterX: 120, count: 3, textureEnabled: true, texturePattern: 'burlap', speedCurve: 'ease' })
    const uiId = crypto.randomUUID()
    savePreset({
      id: uiId,
      name: 'Tinta ñ — 筆 🖌️',
      category: 'custom',
      settings: { ...getBrushSettings(), ...getScatterSettings() },
    })
    // A legacy preset from importPresets() era with only base fields.
    storage.setItem(
      BRUSH_PRESETS_KEY,
      JSON.stringify([
        ...getCustomPresets(),
        {
          id: 'legacy-1',
          name: 'Old',
          category: 'custom',
          settings: { size: 5, hardness: 1, opacity: 1, flow: 1, color: '#fff', spacing: 0.1 },
        },
      ]),
    )
    // Dynamics saved by the real pressure module.
    setPressureMapping({ calibration: 'light', tiltBoost: 40, sizeMin: 12, opacityMin: 55 })
    saveDynamics('brush/' + uiId, 37)
    resetPressureMapping()
    // Dynamics that are NOT for a custom preset must not be exported.
    saveDynamics('brush/builtin-ink', 5)
    saveDynamics('pencil', 9)
    storeShortcuts({ 'tool.brush': 'ctrl+b', 'edit.undo': 'ctrl+alt+z', 'tool.pen': 'ñ', 'view.toggleGrid': 'ctrl+ ' })

    const { draft, file } = withoutNetwork(() => exportNow('android'))

    // UTF-8 without BOM, strict decoding, LF and trailing newline.
    expect(Array.from(file.bytes.slice(0, 3))).not.toEqual([0xef, 0xbb, 0xbf])
    expect(new TextDecoder('utf-8', { fatal: true }).decode(file.bytes)).toBe(file.text)
    expect(file.buffer.byteLength).toBe(file.bytes.byteLength)
    expect(file.text.endsWith('}\n')).toBe(true)
    expect(file.text.includes('\r')).toBe(false)
    expect(file.fileName).toBe('crossdraw-settings-2026-12-14.json')

    const json = parse(file.text)
    expect(Object.keys(json)).toEqual([
      'format',
      'version',
      'exportedAt',
      'source',
      'shortcuts',
      'brushPresets',
      'report',
    ])
    expect(json.format).toBe('crossdraw.portable-settings')
    expect(json.version).toBe(1)
    expect(json.exportedAt).toBe('2026-12-14T10:00:00.000Z')
    expect(json.source).toEqual({ platform: 'android' })
    expect(json.report).toEqual({ issues: [], omittedIssues: 0 })
    expect(draft.summary).toEqual({ shortcuts: 4, brushPresets: 2, dynamics: 1, issues: 0 })

    // Originals are copied verbatim: same order, same values, no defaults filled in.
    expect(json.shortcuts.overrides).toEqual(JSON.parse(storage.getItem(SHORTCUTS_KEY)!))
    expect(Object.keys(json.shortcuts.overrides)).toEqual(['tool.brush', 'edit.undo', 'tool.pen', 'view.toggleGrid'])
    const stored = getCustomPresets()
    expect(json.brushPresets.map(({ dynamics: _d, ...preset }) => preset)).toEqual(stored)
    expect(json.brushPresets[0]!.name).toBe('Tinta ñ — 筆 🖌️')
    expect(Object.keys(json.brushPresets[1]!.settings)).toEqual([
      'size',
      'hardness',
      'opacity',
      'flow',
      'color',
      'spacing',
    ])
    expect(json.brushPresets[0]!.dynamics).toEqual(JSON.parse(storage.getItem(DYNAMICS_KEY_PREFIX + uiId)!))
    expect(json.brushPresets[1]!.dynamics).toBeUndefined()

    // Restore into a fresh store exactly as schema.txt §8 describes for the native importer.
    const original = storage
    storage = new MemoryStorage()
    ;(globalThis as { localStorage?: unknown }).localStorage = storage
    storage.setItem(SHORTCUTS_KEY, JSON.stringify(json.shortcuts.overrides))
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify(json.brushPresets.map(({ dynamics: _d, ...preset }) => preset)))
    for (const preset of json.brushPresets) {
      if (preset.dynamics) storage.setItem(DYNAMICS_KEY_PREFIX + preset.id, JSON.stringify(preset.dynamics))
    }

    // The real app loaders accept the restored data.
    expect(getCustomPresets()).toEqual(stored)
    expect(loadDynamics('brush/' + uiId)).toBe(37)
    expect(getPressureMapping()).toEqual(json.brushPresets[0]!.dynamics!.mapping)
    expect(getPressureMapping()).toMatchObject({ calibration: 'light', tiltBoost: 40, sizeMin: 12, opacityMin: 55 })

    // Re-export is byte-identical.
    const again = exportNow('android')
    expect(again.file.text).toBe(file.text)
    expect(Array.from(again.file.bytes)).toEqual(Array.from(file.bytes))
    expect(original.getItem(SHORTCUTS_KEY)).toBe(storage.getItem(SHORTCUTS_KEY))
  })

  test('every built-in preset shape passes the allowlist unchanged', () => {
    const builtIns = getBuiltInPresets()
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify(builtIns))
    const json = parse(exportNow().file.text)
    expect(json.report.issues).toEqual([])
    expect(json.brushPresets).toEqual(JSON.parse(JSON.stringify(builtIns)))
  })
})

// ═══════════════════════════════════════════════════════════
// Allowlists stay in step with the live implementation
// ═══════════════════════════════════════════════════════════

describe('allowlist drift', () => {
  test('shortcut action ids match buildDefaultBindings()', () => {
    const source = readFileSync(new URL('../src/ui/shortcut-registry.ts', import.meta.url), 'utf8')
    const ids = new Set([
      ...[...source.matchAll(/toolShortcut\('([^']+)'/g)].map((m) => m[1]!),
      ...[...source.matchAll(/\bid: '([^']+)'/g)].map((m) => m[1]!),
    ])
    expect(ids.size).toBeGreaterThan(50)
    expect([...SHORTCUT_ACTION_IDS].sort()).toEqual([...ids].sort())
  })

  test('brush setting fields match BrushSettings + ScatterBrushSettings', () => {
    const live = new Set([...Object.keys(getBrushSettings()), ...Object.keys(defaultScatterSettings)])
    expect([...BRUSH_SETTING_FIELDS].sort()).toEqual([...live].sort())
  })

  test('dynamics mapping fields match PressureMapping', () => {
    expect([...DYNAMICS_MAPPING_FIELDS].sort()).toEqual(Object.keys(getPressureMapping()).sort())
  })
})

// ═══════════════════════════════════════════════════════════
// Privacy and originals
// ═══════════════════════════════════════════════════════════

describe('privacy', () => {
  test('reads only the fixed keys, never enumerates, never writes, never touches the network', () => {
    storage.setItem('crossdraw:auth-token', 'tok_SECRET_123')
    storage.setItem('crossdraw:cloud-session', '{"refresh":"SECRET_REFRESH"}')
    storage.setItem('crossdraw:recent-files', '["/home/someone/secret-drawing.crow"]')
    storage.setItem('crossdraw:dynamics:pencil', '{"mapping":{},"smoothing":1}')
    storage.setItem(
      BRUSH_PRESETS_KEY,
      JSON.stringify([
        {
          ...validPreset('keep-1'),
          sourcePath: '/Users/someone/private.png',
          linkedHandle: { kind: 'file', name: 'private.png', token: 'HANDLE_SECRET' },
          settings: {
            ...validPreset('keep-1').settings,
            filePath: 'content://com.android/private',
            cloudId: 'cloud-77',
          },
        },
        { id: 'bad id/../escape', name: 'Bad', category: 'custom', settings: validPreset('x').settings },
      ]),
    )
    storage.setItem(DYNAMICS_KEY_PREFIX + 'keep-1', JSON.stringify({ mapping: getPressureMapping(), smoothing: 10 }))
    storeShortcuts({ 'tool.brush': 'b' })
    const before = storage.snapshot()

    const { reader, reads } = recordingReader(storage)
    const draft = withoutNetwork(() => collectPortableSettings(reader, { platform: 'electron', now: NOW }))
    const file = encodePortableSettings(draft, { consent: true })

    expect(reads).toEqual([SHORTCUTS_KEY, BRUSH_PRESETS_KEY, DYNAMICS_KEY_PREFIX + 'keep-1'])
    expect(storage.snapshot()).toEqual(before)
    for (const secret of [
      'SECRET',
      'secret-drawing',
      'private.png',
      'content://',
      'cloud-77',
      'auth-token',
      'recent-files',
      'pencil',
      'escape',
    ]) {
      expect(file.text).not.toContain(secret)
    }
    const json = parse(file.text)
    expect(json.brushPresets.map((p) => p.id)).toEqual(['keep-1'])
    expect(json.report.issues).toEqual([
      { source: 'brushPresets', path: 'brushPresets[0].sourcePath', reason: 'unknown_field' },
      { source: 'brushPresets', path: 'brushPresets[0].linkedHandle', reason: 'unknown_field' },
      { source: 'brushPresets', path: 'brushPresets[0].settings.filePath', reason: 'unknown_field' },
      { source: 'brushPresets', path: 'brushPresets[0].settings.cloudId', reason: 'unknown_field' },
      { source: 'brushPresets', path: 'brushPresets[1].id', reason: 'invalid_value' },
    ])
  })

  test('the module has no network, cloud, auth or storage-write code paths', () => {
    const source = readFileSync(new URL('../src/io/portable-settings.ts', import.meta.url), 'utf8')
    for (const forbidden of [
      'fetch(',
      'XMLHttpRequest',
      'WebSocket',
      'sendBeacon',
      '@/cloud',
      '@/auth',
      '@/collab',
      'setItem',
      'removeItem',
      '.key(',
      'localStorage',
      'import(',
    ]) {
      expect(source).not.toContain(forbidden)
    }
    // Only type-only imports: nothing executable is pulled into this module.
    for (const line of source.split('\n').filter((l) => l.startsWith('import '))) {
      expect(line.startsWith('import type ')).toBe(true)
    }
  })

  test('unsafe field names are not echoed into the report', () => {
    storage.setItem(
      BRUSH_PRESETS_KEY,
      JSON.stringify([{ ...validPreset('p'), 'C:\\Users\\someone\\token=abc': 1, üñí: 2 }]),
    )
    const json = parse(exportNow().file.text)
    expect(json.report.issues).toEqual([
      { source: 'brushPresets', path: 'brushPresets[0].[key]', reason: 'unknown_field' },
      { source: 'brushPresets', path: 'brushPresets[0].[key]', reason: 'unknown_field' },
    ])
    expect(json.brushPresets).toHaveLength(1)
  })

  test('the reviewed draft is frozen so consent covers exactly what was shown', () => {
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([validPreset('a')]))
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    const before = encodePortableSettings(draft, { consent: true }).text
    expect(() => {
      ;(draft.payload.brushPresets as unknown[]).push(validPreset('injected'))
    }).toThrow()
    expect(() => {
      ;(draft.payload.brushPresets[0]!.settings as { color: string }).color = '#ffffff'
    }).toThrow()
    // Later storage changes do not alter an already-reviewed draft.
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([validPreset('a'), validPreset('b')]))
    expect(encodePortableSettings(draft, { consent: true }).text).toBe(before)
  })
})

// ═══════════════════════════════════════════════════════════
// Refusal
// ═══════════════════════════════════════════════════════════

describe('refusal', () => {
  test('no bytes without explicit consent === true', () => {
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([validPreset('a')]))
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(refusal(() => encodePortableSettings(draft, { consent: false }))).toBe('consent_required')
    expect(refusal(() => encodePortableSettings(draft, {} as never))).toBe('consent_required')
    expect(refusal(() => encodePortableSettings(draft, { consent: 'yes' } as never))).toBe('consent_required')
    expect(refusal(() => encodePortableSettings(draft, { consent: 1 } as never))).toBe('consent_required')
    expect(refusal(() => encodePortableSettings(draft, undefined as never))).toBe('consent_required')
  })

  test('nothing to export is refused, even when only invalid entries exist', () => {
    const empty = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(empty.summary).toEqual({ shortcuts: 0, brushPresets: 0, dynamics: 0, issues: 0 })
    expect(refusal(() => encodePortableSettings(empty, { consent: true }))).toBe('empty')

    storeShortcuts({ 'not.an.action': 'x' })
    storage.setItem(BRUSH_PRESETS_KEY, '[null]')
    const invalid = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(invalid.summary.issues).toBe(2)
    expect(refusal(() => encodePortableSettings(invalid, { consent: true }))).toBe('empty')
  })

  test('unreadable storage is refused; a partly readable store still exports', () => {
    const throwing: SettingsReader = {
      getItem() {
        throw new DOMException('denied', 'SecurityError')
      },
    }
    expect(refusal(() => collectPortableSettings(throwing, { platform: 'web' }))).toBe('storage_unavailable')
    expect(refusal(() => collectPortableSettings(null as never, { platform: 'web' }))).toBe('storage_unavailable')

    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([validPreset('a')]))
    const partial: SettingsReader = {
      getItem(key) {
        if (key === SHORTCUTS_KEY) throw new Error('denied')
        return storage.getItem(key)
      },
    }
    const draft = collectPortableSettings(partial, { platform: 'web', now: NOW })
    expect(draft.payload.report.issues).toEqual([{ source: 'shortcuts', path: 'shortcuts', reason: 'unreadable' }])
    expect(draft.summary.brushPresets).toBe(1)
  })

  test('invalid options are refused', () => {
    expect(refusal(() => collectPortableSettings(storage, { platform: 'linux' as never }))).toBe('invalid_option')
    expect(refusal(() => collectPortableSettings(storage, undefined as never))).toBe('invalid_option')
    expect(refusal(() => collectPortableSettings(storage, { platform: 'web', now: Number.NaN }))).toBe('invalid_option')
    expect(refusal(() => collectPortableSettings(storage, { platform: 'web', now: 9e15 }))).toBe('invalid_option')
  })

  test('output over the byte bound is refused', () => {
    const base = collectPortableSettings(storage, { platform: 'web', now: NOW }).payload
    const oversized: PortableSettingsDraft = {
      payload: {
        ...base,
        brushPresets: [{ ...validPreset('big'), name: 'x'.repeat(PORTABLE_SETTINGS_LIMITS.outputBytes) }],
      },
      summary: { shortcuts: 0, brushPresets: 1, dynamics: 0, issues: 0 },
    }
    expect(refusal(() => encodePortableSettings(oversized, { consent: true }))).toBe('too_large')
  })
})

// ═══════════════════════════════════════════════════════════
// Malformed input is reported, never repaired
// ═══════════════════════════════════════════════════════════

describe('malformed input', () => {
  test('invalid shortcut JSON is reported and presets still export', () => {
    storage.setItem(SHORTCUTS_KEY, '{"tool.brush": "b"')
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([validPreset('a')]))
    const json = parse(exportNow().file.text)
    expect(json.shortcuts.overrides).toEqual({})
    expect(json.report.issues).toEqual([{ source: 'shortcuts', path: 'shortcuts', reason: 'invalid_json' }])
    expect(json.brushPresets).toHaveLength(1)
  })

  test('wrong top-level types are reported', () => {
    storage.setItem(SHORTCUTS_KEY, '["tool.brush"]')
    storage.setItem(BRUSH_PRESETS_KEY, '{"id":"a"}')
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(draft.payload.report.issues).toEqual([
      { source: 'shortcuts', path: 'shortcuts', reason: 'wrong_type' },
      { source: 'brushPresets', path: 'brushPresets', reason: 'wrong_type' },
    ])
  })

  test('shortcut entries are checked against the action allowlist and combo grammar', () => {
    storage.setItem(
      SHORTCUTS_KEY,
      '{"__proto__":"x","tool.brush":"ctrl+","tool.pen":"ctrl+ctrl+a","tool.line":"hyper+a",' +
        '"tool.zoom":"a\\u0000","tool.hand":"ctrl+shift","tool.knife":"' +
        'k'.repeat(25) +
        '","tool.fill":7,"tool.text":"a b","tool.node":"\\ud800",' +
        '"edit.undo":"ctrl+ ","tool.select":"ñ","view.toggleGrid":"ctrl+\'","layer.sendToBack":"Ctrl+Shift+["}',
    )
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    const overrides = draft.payload.shortcuts.overrides
    expect(overrides).toEqual({
      'edit.undo': 'ctrl+ ',
      'tool.select': 'ñ',
      'view.toggleGrid': "ctrl+'",
      'layer.sendToBack': 'Ctrl+Shift+[',
    })
    expect(Object.getPrototypeOf(overrides)).toBe(Object.prototype)
    expect(draft.payload.report.issues).toEqual([
      { source: 'shortcuts', path: 'shortcuts.__proto__', reason: 'unknown_action' },
      ...['brush', 'pen', 'line', 'zoom', 'hand', 'knife', 'fill', 'text', 'node'].map((tool) => ({
        source: 'shortcuts' as const,
        path: 'shortcuts.tool.' + tool,
        reason: 'invalid_value' as const,
      })),
    ])
  })

  test('preset entries are validated field by field', () => {
    const ok = validPreset('ok').settings
    storage.setItem(
      BRUSH_PRESETS_KEY,
      '[' +
        [
          'null',
          '5',
          JSON.stringify({ id: '', name: 'x', category: 'custom', settings: ok }),
          JSON.stringify({ id: 'n1', name: '   ', category: 'custom', settings: ok }),
          JSON.stringify({ id: 'n2', name: 'line\nbreak', category: 'custom', settings: ok }),
          JSON.stringify({ id: 'c1', name: 'Cat', category: 'evil', settings: ok }),
          JSON.stringify({ id: 's1', name: 'Settings', category: 'custom', settings: [] }),
          JSON.stringify({ id: 'r1', name: 'Missing', category: 'custom', settings: { ...ok, size: undefined } }),
          JSON.stringify({ id: 'r2', name: 'String', category: 'custom', settings: { ...ok, size: '12' } }),
          '{"id":"r3","name":"Inf","category":"custom","settings":' +
            JSON.stringify(ok).replace('"size":12', '"size":1e309') +
            '}',
          JSON.stringify({ id: 'r4', name: 'Color', category: 'custom', settings: { ...ok, color: 'url(x)' } }),
          JSON.stringify({
            id: 'o1',
            name: 'Optional',
            category: 'custom',
            settings: { ...ok, count: 99, texturePattern: 'plaid', sizeJitter: 50 },
          }),
          JSON.stringify(validPreset('ok')),
          JSON.stringify({ ...validPreset('ok'), name: 'Duplicate' }),
        ].join(',') +
        ']',
    )
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    const presets = draft.payload.brushPresets
    expect(presets.map((p) => p.id)).toEqual(['o1', 'ok'])
    // Invalid optional fields are dropped, valid ones kept, nothing defaulted.
    expect(presets[0]!.settings).toEqual({ ...ok, sizeJitter: 50 })
    expect(presets[1]!.name).toBe('Brush ok')
    expect(draft.payload.report.issues).toEqual([
      { source: 'brushPresets', path: 'brushPresets[0]', reason: 'wrong_type' },
      { source: 'brushPresets', path: 'brushPresets[1]', reason: 'wrong_type' },
      { source: 'brushPresets', path: 'brushPresets[2].id', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[3].name', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[4].name', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[5].category', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[6].settings', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[7].settings.size', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[8].settings.size', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[9].settings.size', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[10].settings.color', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[11].settings.count', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[11].settings.texturePattern', reason: 'invalid_value' },
      { source: 'brushPresets', path: 'brushPresets[13].id', reason: 'duplicate_id' },
    ])
  })

  test('dynamics are all-or-nothing, agreeing with the real loadDynamics()', () => {
    const mapping = getPressureMapping()
    const { tiltBoost: _omit, ...withoutTilt } = mapping
    const cases: Record<string, string> = {
      good: JSON.stringify({ mapping: { ...mapping, extra: 1 }, smoothing: 20 }),
      smooth: JSON.stringify({ mapping, smoothing: 120 }),
      missing: JSON.stringify({ mapping: withoutTilt, smoothing: 0 }),
      calib: JSON.stringify({ mapping: { ...mapping, calibration: 'wild' }, smoothing: 0 }),
      broken: '{"mapping":',
      array: '[]',
    }
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify(Object.keys(cases).map((id) => validPreset(id))))
    for (const [id, raw] of Object.entries(cases)) storage.setItem(DYNAMICS_KEY_PREFIX + id, raw)
    const before = storage.snapshot()

    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    const byId = Object.fromEntries(draft.payload.brushPresets.map((p) => [p.id, p]))
    expect(Object.keys(byId)).toEqual(Object.keys(cases))
    expect(byId.good!.dynamics).toEqual({ mapping, smoothing: 20 })
    for (const id of ['smooth', 'missing', 'calib', 'broken', 'array']) expect(byId[id]!.dynamics).toBeUndefined()
    expect(draft.payload.report.issues).toEqual([
      { source: 'dynamics', path: 'brushPresets[0].dynamics.mapping.extra', reason: 'unknown_field' },
      { source: 'dynamics', path: 'brushPresets[1].dynamics.smoothing', reason: 'invalid_value' },
      { source: 'dynamics', path: 'brushPresets[2].dynamics.mapping.tiltBoost', reason: 'invalid_value' },
      { source: 'dynamics', path: 'brushPresets[3].dynamics.mapping.calibration', reason: 'invalid_value' },
      { source: 'dynamics', path: 'brushPresets[4].dynamics', reason: 'invalid_json' },
      { source: 'dynamics', path: 'brushPresets[5].dynamics', reason: 'wrong_type' },
    ])
    expect(storage.snapshot()).toEqual(before)

    // The same entries are accepted / rejected by the app's own loader.
    expect(loadDynamics('brush/good')).toBe(20)
    for (const id of ['smooth', 'missing', 'calib', 'broken']) expect(() => loadDynamics('brush/' + id)).toThrow()
  })
})

// ═══════════════════════════════════════════════════════════
// Bounds
// ═══════════════════════════════════════════════════════════

describe('bounds', () => {
  test('oversized raw sources are skipped and reported without parsing', () => {
    storage.setItem(SHORTCUTS_KEY, '"' + 'a'.repeat(PORTABLE_SETTINGS_LIMITS.shortcutsRaw) + '"')
    storage.setItem(BRUSH_PRESETS_KEY, '["' + 'a'.repeat(PORTABLE_SETTINGS_LIMITS.presetsRaw) + '"]')
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(draft.payload.report.issues).toEqual([
      { source: 'shortcuts', path: 'shortcuts', reason: 'too_large' },
      { source: 'brushPresets', path: 'brushPresets', reason: 'too_large' },
    ])
  })

  test('oversized dynamics are reported; the preset is kept without them', () => {
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([validPreset('a')]))
    storage.setItem(DYNAMICS_KEY_PREFIX + 'a', ' '.repeat(PORTABLE_SETTINGS_LIMITS.dynamicsRaw + 1))
    const json = parse(exportNow().file.text)
    expect(json.brushPresets).toHaveLength(1)
    expect(json.brushPresets[0]!.dynamics).toBeUndefined()
    expect(json.report.issues).toEqual([{ source: 'dynamics', path: 'brushPresets[0].dynamics', reason: 'too_large' }])
  })

  test('preset count is capped and the overflow reported once', () => {
    const many = Array.from({ length: PORTABLE_SETTINGS_LIMITS.presets + 5 }, (_, i) => validPreset('p' + i))
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify(many))
    const { reader, reads } = recordingReader(storage)
    const draft = collectPortableSettings(reader, { platform: 'web', now: NOW })
    expect(draft.payload.brushPresets).toHaveLength(PORTABLE_SETTINGS_LIMITS.presets)
    expect(draft.payload.report.issues).toEqual([
      { source: 'brushPresets', path: `brushPresets[${PORTABLE_SETTINGS_LIMITS.presets}]`, reason: 'limit_exceeded' },
    ])
    // No dynamics are read for presets beyond the cap.
    expect(reads.length).toBe(2 + PORTABLE_SETTINGS_LIMITS.presets)
  })

  test('the report is capped and the remainder counted', () => {
    const settings: Record<string, unknown> = { ...validPreset('a').settings }
    for (let i = 0; i < 350; i++) settings['junk' + i] = i
    storage.setItem(BRUSH_PRESETS_KEY, JSON.stringify([{ ...validPreset('a'), settings }]))
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(draft.payload.report.issues).toHaveLength(PORTABLE_SETTINGS_LIMITS.issues)
    expect(draft.payload.report.omittedIssues).toBe(350 - PORTABLE_SETTINGS_LIMITS.issues)
    expect(draft.summary.issues).toBe(350)
    expect(draft.payload.brushPresets[0]!.settings).toEqual(validPreset('a').settings)
  })

  test('names over the length bound are rejected', () => {
    storage.setItem(
      BRUSH_PRESETS_KEY,
      JSON.stringify([
        { ...validPreset('long'), name: 'n'.repeat(PORTABLE_SETTINGS_LIMITS.nameLength + 1) },
        { ...validPreset('edge'), name: 'n'.repeat(PORTABLE_SETTINGS_LIMITS.nameLength) },
      ]),
    )
    const draft = collectPortableSettings(storage, { platform: 'web', now: NOW })
    expect(draft.payload.brushPresets.map((p) => p.id)).toEqual(['edge'])
  })
})
