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
export function penPressure(pointerType: string, pressure: number): number | undefined {
  if (pointerType !== 'pen') return undefined
  tabletDetected = true
  return pressure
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
  return applyPressure(base, rawPressure)
}
