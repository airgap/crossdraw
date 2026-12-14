/**
 * CROW-284 — consented, local, one-way export of shortcut overrides, custom brush
 * presets and their pen dynamics, for migration to the native apps.
 *
 * Contract: schema.txt (format "crossdraw.portable-settings", version 1).
 *
 * Guarantees enforced here:
 *  - Reads only three fixed storage keys (plus one dynamics key per valid custom
 *    preset id) through `getItem`. Never enumerates storage.
 *  - Never writes or removes storage; there is deliberately no import function.
 *  - No network access and no cloud/auth dependencies.
 *  - Every exported field passes an explicit allowlist; anything else is left out
 *    and listed in `report.issues` without copying its value.
 *  - Bounded raw input, item counts, report size and output size.
 *  - Output bytes are produced only with an explicit `consent: true`.
 */

import type { BrushPresetCategory } from '@/tools/brush-presets'
import type { ScatterBrushSettings } from '@/tools/scatter-brush'

// ── Constants ──

export const PORTABLE_SETTINGS_FORMAT = 'crossdraw.portable-settings'
export const PORTABLE_SETTINGS_VERSION = 1

export const SHORTCUTS_KEY = 'crossdraw:shortcuts'
export const BRUSH_PRESETS_KEY = 'crossdraw:brush-presets'
export const DYNAMICS_KEY_PREFIX = 'crossdraw:dynamics:brush/'

export const PORTABLE_SETTINGS_LIMITS = Object.freeze({
  shortcutsRaw: 65_536,
  shortcutOverrides: 256,
  presetsRaw: 2_097_152,
  presets: 500,
  dynamicsRaw: 16_384,
  issues: 200,
  outputBytes: 4_194_304,
  idLength: 128,
  nameLength: 200,
  comboLength: 64,
  keyLength: 24,
})
const LIMITS = PORTABLE_SETTINGS_LIMITS

/** Explicit allowlist mirroring buildDefaultBindings() in src/ui/shortcut-registry.ts. */
export const SHORTCUT_ACTION_IDS: ReadonlySet<string> = new Set([
  'tool.select',
  'tool.pen',
  'tool.rectangle',
  'tool.ellipse',
  'tool.polygon',
  'tool.star',
  'tool.cloneStamp',
  'tool.text',
  'tool.frameText',
  'tool.node',
  'tool.eyedropper',
  'tool.hand',
  'tool.measure',
  'tool.brush',
  'tool.crop',
  'tool.comment',
  'tool.line',
  'tool.pencil',
  'tool.eraser',
  'tool.pixelDraw',
  'tool.pixelLine',
  'tool.pixelRect',
  'tool.pixelEllipse',
  'tool.pixelErase',
  'tool.gradient',
  'tool.fill',
  'tool.zoom',
  'tool.lasso',
  'tool.marquee',
  'tool.knife',
  'tool.artboard',
  'tool.slice',
  'view.quickMask',
  'view.zoomIn',
  'view.zoomOut',
  'view.zoomFit',
  'view.zoomToSelection',
  'view.toggleGrid',
  'view.toggleSnap',
  'view.toggleRulers',
  'view.pixelPreview',
  'view.3dLayerView',
  'file.newFromClipboard',
  'file.open',
  'file.save',
  'file.saveAs',
  'file.export',
  'file.quickExport',
  'edit.undo',
  'edit.redo',
  'edit.redoAlternate',
  'edit.selectAll',
  'edit.deselect',
  'edit.delete',
  'edit.copy',
  'edit.paste',
  'edit.cut',
  'edit.copyStyle',
  'edit.pasteStyle',
  'edit.flipH',
  'edit.flipV',
  'edit.nudgeLeft',
  'edit.nudgeRight',
  'edit.nudgeUp',
  'edit.nudgeDown',
  'edit.nudgeLeftBig',
  'edit.nudgeRightBig',
  'edit.nudgeUpBig',
  'edit.nudgeDownBig',
  'edit.findReplace',
  'layer.duplicate',
  'layer.group',
  'layer.ungroup',
  'layer.bringToFront',
  'layer.bringForward',
  'layer.sendBackward',
  'layer.sendToBack',
])

// ── Types ──

export type PortablePlatform = 'web' | 'android' | 'ios' | 'electron'
const PLATFORMS: ReadonlySet<string> = new Set<PortablePlatform>(['web', 'android', 'ios', 'electron'])

export type PortableIssueSource = 'shortcuts' | 'brushPresets' | 'dynamics'
export type PortableIssueReason =
  | 'unreadable'
  | 'too_large'
  | 'invalid_json'
  | 'wrong_type'
  | 'unknown_action'
  | 'invalid_value'
  | 'unknown_field'
  | 'duplicate_id'
  | 'limit_exceeded'

export interface PortableIssue {
  source: PortableIssueSource
  path: string
  reason: PortableIssueReason
}

export type PortableRefusal = 'consent_required' | 'storage_unavailable' | 'empty' | 'too_large' | 'invalid_option'

export class PortableSettingsError extends Error {
  readonly code: PortableRefusal
  constructor(code: PortableRefusal, message?: string) {
    super(message ?? code)
    this.name = 'PortableSettingsError'
    this.code = code
  }
}

export interface PortablePressureMapping {
  sizeMin: number
  sizeMax: number
  opacityMin: number
  opacityMax: number
  flowMin: number
  flowMax: number
  hardnessMin: number
  hardnessMax: number
  tiltBoost: number
  enabled: boolean
  calibration: 'light' | 'linear' | 'heavy'
}

export interface PortableDynamics {
  mapping: PortablePressureMapping
  smoothing: number
}

export type PortableBrushSettings = {
  size: number
  hardness: number
  opacity: number
  flow: number
  spacing: number
  color: string
} & Partial<ScatterBrushSettings>

export interface PortablePreset {
  id: string
  name: string
  category: BrushPresetCategory
  settings: PortableBrushSettings
  dynamics?: PortableDynamics
}

export interface PortableSettingsPayload {
  format: typeof PORTABLE_SETTINGS_FORMAT
  version: typeof PORTABLE_SETTINGS_VERSION
  exportedAt: string
  source: { platform: PortablePlatform }
  shortcuts: { overrides: Record<string, string> }
  brushPresets: PortablePreset[]
  report: { issues: PortableIssue[]; omittedIssues: number }
}

export interface PortableSettingsSummary {
  shortcuts: number
  brushPresets: number
  dynamics: number
  issues: number
}

/** Reviewed, frozen content. Only this exact content can be encoded after consent. */
export interface PortableSettingsDraft {
  readonly payload: Readonly<PortableSettingsPayload>
  readonly summary: Readonly<PortableSettingsSummary>
}

export interface EncodedPortableSettings {
  text: string
  bytes: Uint8Array
  buffer: ArrayBuffer
  fileName: string
}

/** Only `getItem` is used; storage is never enumerated or written. */
export interface SettingsReader {
  getItem(key: string): string | null
}

// ── Field rules (explicit allowlist) ──

type Rule = (value: unknown) => boolean

const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value)
const range =
  (min: number, max: number, minExclusive = false): Rule =>
  (v) =>
    finite(v) && (minExclusive ? v > min : v >= min) && v <= max
const integer =
  (min: number, max: number): Rule =>
  (v) =>
    range(min, max)(v) && Number.isInteger(v)
const oneOf =
  (...values: readonly unknown[]): Rule =>
  (v) =>
    values.includes(v)
const boolean: Rule = (v) => typeof v === 'boolean'
const COLOR_RE = /^#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/

const REQUIRED_SETTINGS: Readonly<Record<string, Rule>> = Object.freeze({
  size: range(0, 5000, true),
  hardness: range(0, 1),
  opacity: range(0, 1),
  flow: range(0, 1),
  spacing: range(0, 2, true),
  color: (v: unknown) => typeof v === 'string' && COLOR_RE.test(v),
})

const OPTIONAL_SETTINGS: Readonly<Record<string, Rule>> = Object.freeze({
  speedCurve: oneOf('constant', 'linear', 'ease'),
  scatterX: range(0, 500),
  scatterY: range(0, 500),
  count: integer(1, 16),
  countJitter: range(0, 100),
  sizeJitter: range(0, 100),
  angleJitter: range(0, 360),
  roundnessJitter: range(0, 100),
  textureEnabled: boolean,
  texturePattern: oneOf('noise', 'canvas', 'burlap', 'brick', 'crosshatch'),
  textureScale: range(10, 1000),
  textureDepth: range(0, 100),
  dualBrushEnabled: boolean,
  dualBrushSize: range(0, 5000, true),
  dualBrushSpacing: range(0, 2, true),
  dualBrushScatter: range(0, 500),
})

const percent = range(0, 100)
const MAPPING_RULES: Readonly<Record<string, Rule>> = Object.freeze({
  sizeMin: percent,
  sizeMax: percent,
  opacityMin: percent,
  opacityMax: percent,
  flowMin: percent,
  flowMax: percent,
  hardnessMin: percent,
  hardnessMax: percent,
  tiltBoost: percent,
  enabled: boolean,
  calibration: oneOf('light', 'linear', 'heavy'),
})
const SMOOTHING_RULE = range(0, 90)

const PRESET_KEYS: ReadonlySet<string> = new Set(['id', 'name', 'category', 'settings'])
const CATEGORY_RULE = oneOf('basic', 'artistic', 'texture', 'custom')

/** Allowlisted names, exported for drift tests against the live implementation. */
export const BRUSH_SETTING_FIELDS: readonly string[] = Object.freeze([
  ...Object.keys(REQUIRED_SETTINGS),
  ...Object.keys(OPTIONAL_SETTINGS),
])
export const DYNAMICS_MAPPING_FIELDS: readonly string[] = Object.freeze(Object.keys(MAPPING_RULES))

const ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/
const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/
const CONTROL = /\p{Cc}/u
const WHITESPACE = /\s/u
const SAFE_FIELD = /^[A-Za-z0-9_.]{1,64}$/
const MODIFIERS: ReadonlySet<string> = new Set(['ctrl', 'shift', 'alt', 'meta'])

const hasOwn = (object: object, key: string) => Object.prototype.hasOwnProperty.call(object, key)
const isPlainObject = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === 'object' && !Array.isArray(value)
const fieldName = (key: string) => (SAFE_FIELD.test(key) ? key : '[key]')

function isValidName(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    value.length >= 1 &&
    value.length <= LIMITS.nameLength &&
    value.trim().length > 0 &&
    !LONE_SURROGATE.test(value) &&
    !CONTROL.test(value)
  )
}

/** Structural check of a stored combo string (see schema.txt §4). */
export function isValidCombo(combo: unknown): combo is string {
  if (typeof combo !== 'string' || combo.length < 1 || combo.length > LIMITS.comboLength) return false
  if (LONE_SURROGATE.test(combo) || CONTROL.test(combo)) return false
  const parts = combo.toLowerCase().split('+')
  const key = parts.pop()!
  const seen = new Set<string>()
  for (const part of parts) {
    if (!MODIFIERS.has(part) || seen.has(part)) return false
    seen.add(part)
  }
  if (key.length < 1 || key.length > LIMITS.keyLength || MODIFIERS.has(key)) return false
  if (key !== ' ' && WHITESPACE.test(key)) return false
  return true
}

// ── Reading ──

class IssueLog {
  readonly issues: PortableIssue[] = []
  omitted = 0
  add(source: PortableIssueSource, path: string, reason: PortableIssueReason) {
    if (this.issues.length < LIMITS.issues) this.issues.push({ source, path, reason })
    else this.omitted++
  }
}

type ReadResult = { kind: 'missing' } | { kind: 'failed'; unreadable: boolean } | { kind: 'ok'; value: unknown }

function readJson(
  storage: SettingsReader,
  key: string,
  maxLength: number,
  source: PortableIssueSource,
  path: string,
  log: IssueLog,
): ReadResult {
  let raw: unknown
  try {
    raw = storage.getItem(key)
  } catch {
    log.add(source, path, 'unreadable')
    return { kind: 'failed', unreadable: true }
  }
  if (raw === null || raw === undefined) return { kind: 'missing' }
  if (typeof raw !== 'string') {
    log.add(source, path, 'wrong_type')
    return { kind: 'failed', unreadable: false }
  }
  if (raw.length > maxLength) {
    log.add(source, path, 'too_large')
    return { kind: 'failed', unreadable: false }
  }
  try {
    return { kind: 'ok', value: JSON.parse(raw) }
  } catch {
    log.add(source, path, 'invalid_json')
    return { kind: 'failed', unreadable: false }
  }
}

function collectShortcuts(storage: SettingsReader, log: IssueLog) {
  const read = readJson(storage, SHORTCUTS_KEY, LIMITS.shortcutsRaw, 'shortcuts', 'shortcuts', log)
  const readable = !(read.kind === 'failed' && read.unreadable)
  if (read.kind !== 'ok') return { overrides: {} as Record<string, string>, readable }
  if (!isPlainObject(read.value)) {
    log.add('shortcuts', 'shortcuts', 'wrong_type')
    return { overrides: {} as Record<string, string>, readable }
  }
  const entries: [string, string][] = []
  for (const [actionId, combo] of Object.entries(read.value)) {
    const path = 'shortcuts.' + fieldName(actionId)
    if (!SHORTCUT_ACTION_IDS.has(actionId)) {
      log.add('shortcuts', path, 'unknown_action')
      continue
    }
    if (!isValidCombo(combo)) {
      log.add('shortcuts', path, 'invalid_value')
      continue
    }
    if (entries.length >= LIMITS.shortcutOverrides) {
      log.add('shortcuts', path, 'limit_exceeded')
      break
    }
    entries.push([actionId, combo])
  }
  // fromEntries defines own data properties, so no key can reach a prototype.
  return { overrides: Object.fromEntries(entries) as Record<string, string>, readable }
}

function validatePreset(item: unknown, path: string, log: IssueLog): Omit<PortablePreset, 'dynamics'> | null {
  if (!isPlainObject(item)) {
    log.add('brushPresets', path, 'wrong_type')
    return null
  }
  for (const key of Object.keys(item)) {
    if (!PRESET_KEYS.has(key)) log.add('brushPresets', path + '.' + fieldName(key), 'unknown_field')
  }
  if (typeof item.id !== 'string' || item.id.length > LIMITS.idLength || !ID_RE.test(item.id)) {
    log.add('brushPresets', path + '.id', 'invalid_value')
    return null
  }
  if (!isValidName(item.name)) {
    log.add('brushPresets', path + '.name', 'invalid_value')
    return null
  }
  if (!CATEGORY_RULE(item.category)) {
    log.add('brushPresets', path + '.category', 'invalid_value')
    return null
  }
  const source = item.settings
  if (!isPlainObject(source)) {
    log.add('brushPresets', path + '.settings', 'invalid_value')
    return null
  }
  // Preserve the stored key order and values; never fill defaults.
  const settings: Record<string, unknown> = {}
  let valid = true
  for (const [key, value] of Object.entries(source)) {
    const at = path + '.settings.' + fieldName(key)
    if (hasOwn(REQUIRED_SETTINGS, key)) {
      if (REQUIRED_SETTINGS[key]!(value)) settings[key] = value
      else {
        log.add('brushPresets', at, 'invalid_value')
        valid = false
      }
    } else if (hasOwn(OPTIONAL_SETTINGS, key)) {
      if (OPTIONAL_SETTINGS[key]!(value)) settings[key] = value
      else log.add('brushPresets', at, 'invalid_value')
    } else {
      log.add('brushPresets', at, 'unknown_field')
    }
  }
  for (const key of Object.keys(REQUIRED_SETTINGS)) {
    if (!hasOwn(source, key)) {
      log.add('brushPresets', path + '.settings.' + key, 'invalid_value')
      valid = false
    }
  }
  if (!valid) return null
  return {
    id: item.id,
    name: item.name,
    category: item.category as BrushPresetCategory,
    settings: settings as PortableBrushSettings,
  }
}

function collectDynamics(storage: SettingsReader, id: string, path: string, log: IssueLog) {
  const read = readJson(storage, DYNAMICS_KEY_PREFIX + id, LIMITS.dynamicsRaw, 'dynamics', path, log)
  if (read.kind !== 'ok') return undefined
  const stored = read.value
  if (!isPlainObject(stored)) {
    log.add('dynamics', path, 'wrong_type')
    return undefined
  }
  for (const key of Object.keys(stored)) {
    if (key !== 'mapping' && key !== 'smoothing') log.add('dynamics', path + '.' + fieldName(key), 'unknown_field')
  }
  let valid = true
  if (!SMOOTHING_RULE(stored.smoothing)) {
    log.add('dynamics', path + '.smoothing', 'invalid_value')
    valid = false
  }
  const source = stored.mapping
  if (!isPlainObject(source)) {
    log.add('dynamics', path + '.mapping', 'invalid_value')
    return undefined
  }
  const mapping: Record<string, unknown> = {}
  for (const [key, value] of Object.entries(source)) {
    const at = path + '.mapping.' + fieldName(key)
    if (!hasOwn(MAPPING_RULES, key)) log.add('dynamics', at, 'unknown_field')
    else if (MAPPING_RULES[key]!(value)) mapping[key] = value
    else {
      log.add('dynamics', at, 'invalid_value')
      valid = false
    }
  }
  for (const key of Object.keys(MAPPING_RULES)) {
    if (!hasOwn(source, key)) {
      log.add('dynamics', path + '.mapping.' + key, 'invalid_value')
      valid = false
    }
  }
  // All-or-nothing, matching loadDynamics(): partial dynamics would throw there.
  if (!valid) return undefined
  return { mapping: mapping as unknown as PortablePressureMapping, smoothing: stored.smoothing as number }
}

function collectPresets(storage: SettingsReader, log: IssueLog) {
  const read = readJson(storage, BRUSH_PRESETS_KEY, LIMITS.presetsRaw, 'brushPresets', 'brushPresets', log)
  const readable = !(read.kind === 'failed' && read.unreadable)
  if (read.kind !== 'ok') return { presets: [] as PortablePreset[], readable }
  if (!Array.isArray(read.value)) {
    log.add('brushPresets', 'brushPresets', 'wrong_type')
    return { presets: [] as PortablePreset[], readable }
  }
  const presets: PortablePreset[] = []
  const seen = new Set<string>()
  for (let i = 0; i < read.value.length; i++) {
    const path = `brushPresets[${i}]`
    if (presets.length >= LIMITS.presets) {
      log.add('brushPresets', path, 'limit_exceeded')
      break
    }
    const preset = validatePreset(read.value[i], path, log)
    if (!preset) continue
    if (seen.has(preset.id)) {
      log.add('brushPresets', path + '.id', 'duplicate_id')
      continue
    }
    seen.add(preset.id)
    const dynamics = collectDynamics(storage, preset.id, path + '.dynamics', log)
    presets.push(dynamics ? { ...preset, dynamics } : preset)
  }
  return { presets, readable }
}

function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === 'object') {
    for (const child of Object.values(value)) deepFreeze(child)
    Object.freeze(value)
  }
  return value
}

// ── Public API ──

/**
 * Read and validate the exportable settings. Produces no file and changes nothing.
 * Show `summary` to the user, then call encodePortableSettings() with their consent.
 */
export function collectPortableSettings(
  storage: SettingsReader,
  options: { platform: PortablePlatform; now?: number | Date },
): PortableSettingsDraft {
  if (!options || !PLATFORMS.has(options.platform)) {
    throw new PortableSettingsError('invalid_option', 'Unknown platform.')
  }
  const time = options.now === undefined ? Date.now() : Number(options.now)
  if (!Number.isFinite(time) || Math.abs(time) > 8.64e15) {
    throw new PortableSettingsError('invalid_option', 'Invalid export time.')
  }

  const log = new IssueLog()
  const shortcuts = collectShortcuts(storage, log)
  const presets = collectPresets(storage, log)
  if (!shortcuts.readable && !presets.readable) throw new PortableSettingsError('storage_unavailable')

  const payload: PortableSettingsPayload = {
    format: PORTABLE_SETTINGS_FORMAT,
    version: PORTABLE_SETTINGS_VERSION,
    exportedAt: new Date(time).toISOString(),
    source: { platform: options.platform },
    shortcuts: { overrides: shortcuts.overrides },
    brushPresets: presets.presets,
    report: { issues: log.issues, omittedIssues: log.omitted },
  }
  const summary: PortableSettingsSummary = {
    shortcuts: Object.keys(shortcuts.overrides).length,
    brushPresets: presets.presets.length,
    dynamics: presets.presets.filter((preset) => preset.dynamics).length,
    issues: log.issues.length + log.omitted,
  }
  return deepFreeze({ payload, summary })
}

/**
 * Serialise a reviewed draft to UTF-8 JSON. Refuses unless `consent` is exactly `true`.
 */
export function encodePortableSettings(
  draft: PortableSettingsDraft,
  options: { consent: boolean },
): EncodedPortableSettings {
  if (options?.consent !== true) throw new PortableSettingsError('consent_required')
  const { payload } = draft
  if (Object.keys(payload.shortcuts.overrides).length === 0 && payload.brushPresets.length === 0) {
    throw new PortableSettingsError('empty')
  }
  const text = JSON.stringify(payload, null, 2) + '\n'
  const encoded = new TextEncoder().encode(text)
  if (encoded.byteLength > LIMITS.outputBytes) throw new PortableSettingsError('too_large')
  const buffer = new ArrayBuffer(encoded.byteLength)
  const bytes = new Uint8Array(buffer)
  bytes.set(encoded)
  return { text, bytes, buffer, fileName: `crossdraw-settings-${payload.exportedAt.slice(0, 10)}.json` }
}
