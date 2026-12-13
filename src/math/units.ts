import type { DocumentUnit } from '@/types'

export const documentUnits = ['px', 'in', 'cm', 'mm', 'pt'] as const

export function pixelsPerUnit(unit: DocumentUnit, dpi: number) {
  if (!Number.isFinite(dpi) || dpi <= 0) throw new Error('Document resolution must be positive')
  switch (unit) {
    case 'px':
      return 1
    case 'in':
      return dpi
    case 'cm':
      return dpi / 2.54
    case 'mm':
      return dpi / 25.4
    case 'pt':
      return dpi / 72
    default:
      throw new Error(`Unknown document unit "${unit}"`)
  }
}

export function defaultUnit(): DocumentUnit {
  const raw = typeof localStorage === 'undefined' ? null : localStorage.getItem('crossdraw:default-unit')
  if (raw === null) return 'px'
  const unit = JSON.parse(raw)
  if (!documentUnits.includes(unit)) throw new Error('Unknown default unit')
  return unit
}
