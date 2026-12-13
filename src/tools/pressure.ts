/**
 * Pressure sensitivity / brush dynamics module.
 *
 * Maps tablet/stylus pressure (0-1) to brush parameter ranges (size, opacity,
 * flow, hardness). Sits between pointer events and painting tools so that
 * brush.ts / eraser.ts themselves don't need to know about pressure hardware.
 */

import type { BrushSettings } from '@/types'

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

export interface PressureMapping {
  /** Minimum size at zero pressure (0-100 % of base size) */
  sizeMin: number
  /** Maximum size at full pressure (0-100 % of base size) */
  sizeMax: number
  /** Minimum opacity at zero pressure (0-100 %) */
  opacityMin: number
  /** Maximum opacity at full pressure (0-100 %) */
  opacityMax: number
  /** Minimum flow at zero pressure (0-100 %) */
  flowMin: number
  /** Maximum flow at full pressure (0-100 %) */
  flowMax: number
  /** Minimum hardness at zero pressure (0-100 %) */
  hardnessMin: number
  /** Maximum hardness at full pressure (0-100 %) */
  hardnessMax: number
  /** Whether pressure mapping is enabled at all */
  enabled: boolean
  calibration: 'light' | 'linear' | 'heavy'
  tiltBoost: number
}

// ---------------------------------------------------------------------------
// Defaults & state
// ---------------------------------------------------------------------------

const defaultMapping: PressureMapping = {
  sizeMin: 30,
  sizeMax: 100,
  opacityMin: 100,
  opacityMax: 100,
  flowMin: 100,
  flowMax: 100,
  hardnessMin: 100,
  hardnessMax: 100,
  enabled: true,
  calibration: 'linear',
  tiltBoost: 0,
}

let currentMapping: PressureMapping = { ...defaultMapping }

/**
 * Whether a real pressure-capable device has been detected this session.
 * Explicit pen samples take priority over pressure-only device detection.
 */
let tabletDetected = false

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/** Return a copy of the active pressure mapping. */
export function getPressureMapping(): PressureMapping {
  return { ...currentMapping }
}

/** Merge partial settings into the active pressure mapping. */
export function setPressureMapping(patch: Partial<PressureMapping>) {
  Object.assign(currentMapping, patch)
}

/** Reset pressure mapping to defaults. */
export function resetPressureMapping() {
  currentMapping = { ...defaultMapping }
}

/**
 * Report whether pressure input has been detected this session.
 */
export function isPressureAvailable(): boolean {
  return tabletDetected
}

/**
 * Notify the module that a new raw pressure value was observed from a pointer
 * event. Call this from the viewport whenever you read `event.pressure`.
 */
export function notifyPressure(rawPressure: number) {
  if (!tabletDetected && rawPressure !== 0.5 && rawPressure !== 0) {
    tabletDetected = true
  }
}

// A real pen can report exactly 0.5. Mouse and finger samples carry no pen pressure.
export function penPressure(pointerType: string, pressure: number, tiltX = 0, tiltY = 0): number | undefined {
  if (pointerType !== 'pen') return undefined
  tabletDetected = true
  return calibratedPressure(pressure, tiltX, tiltY)
}

export function calibratedPressure(pressure: number, tiltX = 0, tiltY = 0) {
  const { calibration, tiltBoost } = currentMapping
  const exponent = calibration === 'light' ? 0.6 : calibration === 'heavy' ? 1.7 : 1
  const tilt = Math.min(1, Math.hypot(tiltX, tiltY) / 90)
  return Math.min(1, Math.max(0, pressure) ** exponent * (1 + (tilt * tiltBoost) / 100))
}

export function saveDynamics(profile: string, smoothing: number) {
  localStorage.setItem('crossdraw:dynamics:' + profile, JSON.stringify({ mapping: currentMapping, smoothing }))
}

export function loadDynamics(profile: string): number {
  const raw = localStorage.getItem('crossdraw:dynamics:' + profile)
  resetPressureMapping()
  if (raw === null) return 0
  const { mapping, smoothing } = JSON.parse(raw)
  if (
    !Number.isFinite(smoothing) ||
    smoothing < 0 ||
    smoothing > 90 ||
    !['light', 'linear', 'heavy'].includes(mapping.calibration) ||
    typeof mapping.enabled !== 'boolean'
  ) {
    throw new Error(`Invalid pen dynamics for ${profile}`)
  }
  for (const key of Object.keys(defaultMapping) as (keyof PressureMapping)[]) {
    if (typeof defaultMapping[key] !== 'number') continue
    const value = mapping[key]
    if (!Number.isFinite(value) || value < 0 || value > 100) throw new Error(`Invalid ${key} for ${profile}`)
  }
  setPressureMapping(mapping)
  return smoothing
}

export function applyPressure(base: BrushSettings, pressure?: number): BrushSettings {
  if (!currentMapping.enabled || pressure === undefined) return base
  const p = Math.max(0, Math.min(1, pressure))

  const lerp = (min: number, max: number) => min + (max - min) * p

  // min/max values are percentages (0-100), so divide by 100 to get a multiplier
  const sizeMul = lerp(currentMapping.sizeMin, currentMapping.sizeMax) / 100
  const opacityMul = lerp(currentMapping.opacityMin, currentMapping.opacityMax) / 100
  const flowMul = lerp(currentMapping.flowMin, currentMapping.flowMax) / 100
  const hardnessMul = lerp(currentMapping.hardnessMin, currentMapping.hardnessMax) / 100

  return {
    ...base,
    size: Math.max(1, base.size * sizeMul),
    opacity: Math.max(0, Math.min(1, base.opacity * opacityMul)),
    flow: Math.max(0, Math.min(1, base.flow * flowMul)),
    hardness: Math.max(0, Math.min(1, base.hardness * hardnessMul)),
  }
}

/**
 * Convenience: combine `notifyPressure` + `applyPressure` in one call.
 * Typically called from the viewport right before painting.
 */
export function applyPressureFromEvent(base: BrushSettings, rawPressure: number): BrushSettings {
  notifyPressure(rawPressure)
  return applyPressure(base, calibratedPressure(rawPressure))
}
