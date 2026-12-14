/**
 * @crossdraw/editor-core
 *
 * Mountable Crossdraw editor that can be embedded in any host application.
 * Renders the full React editor into a provided DOM element with theme
 * bridging and mode restrictions.
 */

import type { CrossdrawThemeTokens } from './theme-contract'
import type { EditorMode, ModeConfig } from './mode-config'

export type { CrossdrawThemeTokens } from './theme-contract'
export type { EditorMode, ModeConfig } from './mode-config'
export { TOKEN_TO_CSS_VAR, applyThemeTokens } from './theme-contract'
export { getModeConfig } from './mode-config'

export interface CrossdrawEditorConfig {
  /** Editor mode: 'full' for complete editor, 'pngtuber' for avatar-focused */
  mode?: EditorMode
  /** Theme token overrides — applied as CSS custom properties on the mount element */
  theme?: Partial<CrossdrawThemeTokens>
  /** Maximum file size in bytes (overrides mode default, 0 = unlimited) */
  maxFileSize?: number
  /** Callback when the user saves — receives the .crow file as ArrayBuffer. A rejected promise is shown to the user. */
  onSave?: (buffer: ArrayBuffer) => void
  /** Callback to load a file — should return an ArrayBuffer of a .crow file */
  onLoad?: () => Promise<ArrayBuffer | null>
  /** Mode config overrides for fine-grained control */
  modeOverrides?: Partial<ModeConfig>
  /** Initial document to load (ArrayBuffer of .crow file) */
  initialDocument?: ArrayBuffer
  /** Aborting rejects a pending mount, or destroys the editor once mounted */
  signal?: AbortSignal
}

export interface CrossdrawEditorInstance {
  /** Destroy the editor and clean up */
  destroy: () => void
  /** Update theme tokens without remounting */
  setTheme: (tokens: Partial<CrossdrawThemeTokens>) => void
  /** Get the current document as ArrayBuffer */
  getDocument: () => Promise<ArrayBuffer>
  /** Load a document from ArrayBuffer */
  loadDocument: (buffer: ArrayBuffer) => void
  /** Get the mode config */
  getModeConfig: () => ModeConfig
}

let activeEditor: HTMLElement | null = null

/**
 * Mount a Crossdraw editor instance into a DOM element.
 *
 * @example
 * ```ts
 * import { mount } from '@crossdraw/editor-core'
 *
 * const editor = await mount(document.getElementById('editor')!, {
 *   mode: 'pngtuber',
 *   theme: { accent: '#ff6b6b', bgBase: '#1a1a2e' },
 *   maxFileSize: 2_000_000,
 *   onSave: (buf) => uploadToServer(buf),
 * })
 *
 * // Later:
 * editor.destroy()
 * ```
 */
export async function mount(
  element: HTMLElement,
  config: CrossdrawEditorConfig = {},
): Promise<CrossdrawEditorInstance> {
  const { applyThemeTokens } = await import('./theme-contract')
  const { getModeConfig: getModeCfg } = await import('./mode-config')

  // Compute mode config
  const mode = config.mode ?? 'full'
  const modeConfig = getModeCfg(mode, {
    ...config.modeOverrides,
    ...(config.maxFileSize !== undefined ? { maxFileSize: config.maxFileSize } : {}),
  })

  const React = await import('react')
  const ReactDOM = await import('react-dom/client')
  const { EmbeddedApp } = await import('./embedded-app')
  const { useEditorStore } = await import('@/store/editor.store')
  const { decodeDocument, encodeDocument } = await import('@/io/file-format')
  const { getBindings, initShortcuts } = await import('@/ui/shortcut-registry')
  const { loadDocumentFonts } = await import('@/fonts/loader')
  const { isFilling } = await import('@/tools/paint-fill')
  const { isBrushDrawing } = await import('@/tools/brush')
  const { isSmudgeDrawing } = await import('@/tools/smudge')
  const { isMixerDrawing } = await import('@/tools/mixer-brush')
  const { isEraserDrawing } = await import('@/tools/eraser')
  const { isPencilDrawing } = await import('@/tools/pencil')

  // Last await is above: past this check the mount completes synchronously.
  config.signal?.throwIfAborted()
  // The store and raster buffers are shared within this window.
  if (activeEditor) throw new Error('Destroy the current Crossdraw editor before mounting another.')
  let disposed = false
  let request = 0
  const drawing = () =>
    isFilling() || isBrushDrawing() || isSmudgeDrawing() || isMixerDrawing() || isEraserDrawing() || isPencilDrawing()
  function checkSize(bytes: ArrayBuffer) {
    if (modeConfig.maxFileSize && bytes.byteLength > modeConfig.maxFileSize)
      throw new Error('Document exceeds the configured file size limit.')
  }
  function snapshot() {
    if (disposed) throw new Error('This editor was closed.')
    if (drawing()) throw new Error('Finish drawing before saving.')
    const buffer = encodeDocument(useEditorStore.getState().document)
    checkSize(buffer)
    return buffer
  }
  function replace(buffer: ArrayBuffer) {
    if (disposed) throw new Error('This editor was closed.')
    if (drawing()) throw new Error('Finish drawing before loading another project.')
    checkSize(buffer)
    const document = decodeDocument(buffer)
    request++
    useEditorStore.setState({
      document,
      history: [],
      historyIndex: -1,
      selection: { layerIds: [] },
      isDirty: false,
      filePath: null,
      cloudFileId: null,
      activeTabId: 'overview',
      tabViewports: {},
    })
    loadDocumentFonts(document)
  }

  if (config.initialDocument) replace(config.initialDocument)
  else
    useEditorStore.getState().newDocument({
      title: 'Untitled',
      width: 512,
      height: 512,
      colorspace: 'srgb',
      backgroundColor: '#ffffff',
      dpi: 72,
    })
  if (modeConfig.panels.includes('pngtuber') && !modeConfig.panels.includes('dev-mode'))
    useEditorStore.getState().setPNGTuberEnabled(true)

  // Set up the container
  element.style.position = element.style.position || 'relative'
  element.style.overflow = 'hidden'
  element.setAttribute('data-crossdraw-editor', '')
  element.setAttribute('data-crossdraw-mode', mode)

  // Apply theme tokens (scoped to this element)
  if (config.theme) {
    applyThemeTokens(element, config.theme)
  }

  // Store config on the element for the React app to read
  const configKey = '__crossdraw_config__' as const
  ;(element as any)[configKey] = { config, modeConfig }

  // Expose callbacks globally so the embedded React app can call them
  const callbackKey = '__crossdraw_callbacks__' as const
  ;(window as any)[callbackKey] = {
    onSave: config.onSave,
    onLoad: config.onLoad,
  }

  // Expose mode config globally for the React app
  const modeKey = '__crossdraw_mode__' as const
  ;(window as any)[modeKey] = modeConfig

  const root = ReactDOM.createRoot(element)
  activeEditor = element
  const cleanup = initShortcuts(element)
  // Callbacks stay bound to this mount's config so saves never switch target mid-session.
  const { onSave, onLoad } = config
  function render(error?: unknown) {
    if (disposed) {
      if (error !== undefined) throw error
      return
    }
    const message = error === undefined ? '' : error instanceof Error ? error.message : String(error)
    root.render(
      React.createElement(EmbeddedApp, { modeConfig, onSave: onSave && save, onLoad: onLoad && load, error: message }),
    )
  }
  let saving = false
  async function save() {
    if (saving) return
    saving = true
    try {
      const document = useEditorStore.getState().document
      await onSave!(snapshot())
      if (!disposed && !drawing() && useEditorStore.getState().document === document)
        useEditorStore.setState({ isDirty: false })
      render()
    } catch (error) {
      render(error)
    } finally {
      saving = false
    }
  }
  async function load() {
    try {
      const current = ++request
      const before = useEditorStore.getState()
      if (before.isDirty && !window.confirm('Discard unsaved changes and open another document?')) return
      const bytes = await onLoad!()
      if (!bytes || disposed) return
      const after = useEditorStore.getState()
      if (
        current !== request ||
        before.document !== after.document ||
        before.history !== after.history ||
        before.historyIndex !== after.historyIndex
      )
        throw new Error('The document changed while the file was loading, so the file was not opened.')
      replace(bytes)
      render()
    } catch (error) {
      render(error)
    }
  }
  const unavailable = (label: string) => () => render(new Error(`${label} is not available in this editor.`))
  const toolId = (id: string) => id.slice(5).replace(/[A-Z]/g, (c) => '-' + c.toLowerCase())

  if (onSave) window.addEventListener('crossdraw:embedded-save', save)
  if (onLoad) window.addEventListener('crossdraw:embedded-load', load)
  for (const binding of getBindings()) {
    if (mode === 'full' && !onLoad && !onSave && !modeConfig.maxFileSize) continue
    if (binding.id === 'file.save') binding.action = onSave ? save : unavailable(binding.label)
    else if (binding.id === 'file.open') binding.action = onLoad ? load : unavailable(binding.label)
    // Other file actions (clipboard document, save as, export) bypass the host callbacks.
    else if (binding.id.startsWith('file.')) binding.action = unavailable(binding.label)
    else if (binding.category === 'tool' && !modeConfig.tools.includes(toolId(binding.id)))
      binding.action = unavailable(binding.label)
  }
  render()
  const instance: CrossdrawEditorInstance = {
    destroy() {
      if (disposed) return
      disposed = true
      activeEditor = null
      config.signal?.removeEventListener('abort', instance.destroy)
      cleanup()
      window.removeEventListener('crossdraw:embedded-save', save)
      window.removeEventListener('crossdraw:embedded-load', load)
      root.unmount()
      element.removeAttribute('data-crossdraw-editor')
      element.removeAttribute('data-crossdraw-mode')
      delete (element as any)[configKey]
      delete (window as any)[callbackKey]
      delete (window as any)[modeKey]
    },
    setTheme(tokens) {
      applyThemeTokens(element, tokens)
    },
    async getDocument() {
      return snapshot()
    },
    loadDocument: replace,
    getModeConfig() {
      return modeConfig
    },
  }
  config.signal?.addEventListener('abort', instance.destroy, { once: true })
  return instance
}
