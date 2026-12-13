import { describe, expect, test } from 'bun:test'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { documentUnits, pixelsPerUnit } from '@/math/units'
import { useEditorStore } from '@/store/editor.store'
import { layerPath } from '@/ui/breadcrumb-bar'
import type { GroupLayer } from '@/types'
import en from '@/i18n/en.json'
import es from '@/i18n/es.json'
import labels from '@/i18n/labels.es.json'
import { translateLabel, useLanguage } from '@/i18n'
import { getBuiltInPresets } from '@/tools/brush-presets'
import { inkModes } from '@/tools/ink'
import { PANEL_DEFINITIONS } from '@/ui/panels/panel-registry'
import { toolLabel } from '@/ui/toolbar'

function group(name: string, children: GroupLayer[] = []): GroupLayer {
  return {
    type: 'group',
    id: name,
    name,
    children,
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
  }
}

describe('document UI', () => {
  test('translated menu and dialog keys stay in sync', () => {
    expect(Object.keys(es).sort()).toEqual(Object.keys(en).sort())
    expect(Object.values(es).every((value) => value.trim().length)).toBe(true)
  })

  test('Spanish labels cover registered panels and keep tool names and announcement placeholders intact', () => {
    for (const panel of PANEL_DEFINITIONS) expect(Object.hasOwn(labels, panel.label)).toBe(true)
    expect(toolLabel('pencil')).toBe('Pencil')
    expect(labels.Pencil).toBe('Lápiz')
    expect(labels['New Document…']).toBe('Nuevo documento…')
    expect(labels['New Document']).toBe('Nuevo documento')
    for (const [english, spanish] of Object.entries(labels)) {
      expect(spanish.trim()).not.toBe('')
      expect(spanish.match(/\{[^}]+\}/g)).toEqual(english.match(/\{[^}]+\}/g))
    }
  })

  test('built-in drawing, recovery and export labels follow the current language', () => {
    const initial = useLanguage.getState().locale
    const actions = [
      ...Object.values(inkModes),
      ...getBuiltInPresets().map((brush) => brush.name),
      'Ink action',
      'Pen dynamics',
      'Sample for history brush',
      'Undo (hold for history)',
      'Revert to this version',
      'Save Recovery File',
      'Export preview',
      'Choose a CMYK printer ICC profile in Export.',
      'Could not restore the local draft.',
    ]
    try {
      useLanguage.setState({ locale: 'es' })
      for (const action of actions) expect(translateLabel(action)).not.toBe(action)
      expect(translateLabel('Pen dynamics')).toBe('Dinámica del lápiz')
      useLanguage.setState({ locale: 'en' })
      expect(actions.map(translateLabel)).toEqual(actions)
    } finally {
      useLanguage.setState({ locale: initial })
    }
  })

  test('deep selection follows IDs through sibling subtrees and returns clickable parents', () => {
    const layers = [
      group('first', [group('other')]),
      group('parent', [group('child', [group('inner', [group('target')])])]),
    ]
    expect(layerPath(layers, 'target').map((l) => l.id)).toEqual(['parent', 'child', 'inner', 'target'])
    expect(layerPath(layers, 'other').map((l) => l.id)).toEqual(['first', 'other'])
    expect(layerPath(layers, 'absent')).toEqual([])
  })

  test('the unit mutation preserves geometry across undo, redo and .crow', () => {
    const state = useEditorStore.getState
    state().newDocument({ width: 2550, height: 3300, dpi: 300, unit: 'in' })
    const before = state().document
    expect(before.metadata.width / pixelsPerUnit('in', 300)).toBe(8.5)
    state().setDocumentUnit('mm')
    expect(state().document.artboards).toBe(before.artboards)
    expect(state().history.length).toBe(1)
    state().undo()
    expect(state().document).toEqual(before)
    state().redo()
    const reopened = decodeDocument(encodeDocument(state().document))
    expect(reopened.metadata).toMatchObject({ unit: 'mm', dpi: 300 })
    expect(reopened.artboards).toEqual(before.artboards)
    for (const unit of documentUnits) {
      expect(300 / pixelsPerUnit(unit, 300)).toBeCloseTo({ px: 300, in: 1, cm: 2.54, mm: 25.4, pt: 72 }[unit])
    }
  })
})
