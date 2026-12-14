import { describe, test, expect, afterEach, mock } from 'bun:test'
import { JSDOM } from 'jsdom'

// react-dom decides DOM support at import time, so the DOM must exist before the dynamic imports below.
const dom = new JSDOM('<!doctype html><html><body></body></html>', { url: 'http://localhost/' })
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  navigator: dom.window.navigator,
  localStorage: dom.window.localStorage,
  HTMLElement: dom.window.HTMLElement,
  Element: dom.window.Element,
  Node: dom.window.Node,
  IS_REACT_ACT_ENVIRONMENT: true,
})

const { render, fireEvent, cleanup } = await import('@testing-library/react')
const { BrushNameDialog } = await import('@/ui/brush-name-dialog')
const { setLanguage } = await import('@/i18n')
const { savePreset, getCustomPresets } = await import('@/tools/brush-presets')
const { defaultScatterSettings } = await import('@/tools/scatter-brush')

function saveNamed(name: string) {
  savePreset({
    id: 'dialog-' + name,
    name,
    category: 'custom',
    settings: { size: 10, hardness: 1, opacity: 1, flow: 1, color: '#000', spacing: 0.25, ...defaultScatterSettings },
  })
}

afterEach(() => {
  cleanup()
  setLanguage('en')
  localStorage.clear()
})

describe('BrushNameDialog', () => {
  test('Enter commits the trimmed name and creates a preset', () => {
    const onSave = mock(saveNamed)
    const onCancel = mock(() => {})
    const ui = render(<BrushNameDialog onSave={onSave} onCancel={onCancel} />)

    const input = ui.getByRole('textbox', { name: 'Brush name' })
    expect(document.activeElement).toBe(input)
    expect(ui.getByRole('dialog', { name: 'Name this brush' }).getAttribute('aria-modal')).toBe('true')

    fireEvent.change(input, { target: { value: '  Ink wash ' } })
    expect((ui.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(false)
    fireEvent.keyDown(input, { key: 'Enter' })

    expect(onSave).toHaveBeenCalledTimes(1)
    expect(onSave).toHaveBeenCalledWith('Ink wash')
    expect(onCancel).not.toHaveBeenCalled()
    expect(getCustomPresets().map((p) => p.name)).toEqual(['Ink wash'])
  })

  test('Escape cancels without creating a preset', () => {
    const onSave = mock(saveNamed)
    const onCancel = mock(() => {})
    const ui = render(<BrushNameDialog onSave={onSave} onCancel={onCancel} />)

    const input = ui.getByRole('textbox', { name: 'Brush name' })
    fireEvent.change(input, { target: { value: 'Discarded' } })
    fireEvent.keyDown(input, { key: 'Escape' })

    expect(onCancel).toHaveBeenCalledTimes(1)
    expect(onSave).not.toHaveBeenCalled()
    expect(getCustomPresets()).toEqual([])
  })

  test('blank names stay disabled and invalid, with translated messages', () => {
    setLanguage('es')
    const onSave = mock(saveNamed)
    const ui = render(<BrushNameDialog onSave={onSave} onCancel={() => {}} />)

    const input = ui.getByRole('textbox', { name: 'Nombre del pincel' })
    const save = ui.getByRole('button', { name: 'Guardar' }) as HTMLButtonElement
    expect(save.disabled).toBe(true)
    expect(input.getAttribute('aria-invalid')).toBe('false')

    fireEvent.change(input, { target: { value: '   ' } })
    fireEvent.keyDown(input, { key: 'Enter' })

    expect(onSave).not.toHaveBeenCalled()
    expect(save.disabled).toBe(true)
    expect(input.getAttribute('aria-invalid')).toBe('true')
    const alert = ui.getByRole('alert')
    expect(alert.textContent).toBe('Introduce un nombre para el pincel')
    expect(input.getAttribute('aria-describedby')).toBe(alert.id)
    expect(getCustomPresets()).toEqual([])
  })
})
