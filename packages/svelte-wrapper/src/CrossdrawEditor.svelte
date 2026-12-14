<script lang="ts">
  import { onMount, onDestroy } from 'svelte'
  import type { CrossdrawEditorConfig, CrossdrawEditorInstance, CrossdrawThemeTokens } from '../../editor-core/src/index'
  import { lykuThemeToCrossdraw, watchLykuTheme } from './theme-bridge'

  // ── Props ──

  /** Editor mode: 'full', 'pngtuber', or 'attachment' */
  export let mode: 'full' | 'pngtuber' | 'attachment' = 'pngtuber'

  /** Override theme tokens directly (takes precedence over auto-detected Lyku theme) */
  export let theme: Partial<CrossdrawThemeTokens> | undefined = undefined

  /** Auto-sync theme from Lyku's CSS variables */
  export let autoTheme: boolean = true

  /** Maximum file size in bytes */
  export let maxFileSize: number = 2_000_000

  /** Callback when the user saves (read once at creation, like initialDocument) */
  export let onSave: CrossdrawEditorConfig['onSave'] = undefined

  /** Callback to load a document */
  export let onLoad: (() => Promise<ArrayBuffer | null>) | undefined = undefined

  /** Initial .crow document buffer */
  export let initialDocument: ArrayBuffer | undefined = undefined

  /** CSS class for the container */
  let className: string = ''
  export { className as class }

  /** CSS height for the container (default: 100%) */
  export let height: string = '100%'

  /** CSS width for the container (default: 100%) */
  export let width: string = '100%'

  // ── Internal state ──

  let container: HTMLDivElement
  let editorInstance: CrossdrawEditorInstance | null = null
  let stopWatching: (() => void) | null = null
  let pendingLoad: ArrayBuffer | undefined
  let settled = false
  let error = ''
  const show = (e: unknown) => (error = e instanceof Error ? e.message : String(e))

  // Aborting rejects a pending mount or destroys the mounted editor (remount race).
  const controller = new AbortController()
  // Captured at creation: later prop changes must not swap the document or the save target.
  const config: CrossdrawEditorConfig = { mode, maxFileSize, onSave, onLoad, initialDocument, signal: controller.signal }

  async function start(element: HTMLDivElement) {
    const { mount } = await import('../../editor-core/src/index')
    // Resolve theme: explicit overrides > auto-detected Lyku theme
    const resolvedTheme = theme ?? (autoTheme ? lykuThemeToCrossdraw() : undefined)
    const editor = await mount(element, { ...config, theme: resolvedTheme })
    if (controller.signal.aborted) return null
    editorInstance = editor
    if (pendingLoad) {
      const buffer = pendingLoad
      pendingLoad = undefined
      try {
        editor.loadDocument(buffer)
      } catch (e) {
        show(e)
      }
    }
    // Watch for Lyku theme changes if autoTheme is enabled
    if (autoTheme && !theme) stopWatching = watchLykuTheme((tokens) => editor.setTheme(tokens))
    return editor
  }

  const ready: Promise<CrossdrawEditorInstance | null> = new Promise<HTMLDivElement>((resolve) =>
    onMount(() => resolve(container)),
  )
    .then(start)
    .catch((e) => {
      show(e)
      return null
    })
    .finally(() => (settled = true))

  onDestroy(() => {
    controller.abort()
    stopWatching?.()
    editorInstance = null
  })

  /** Current document; waits for a pending mount. `null` when the editor failed to mount or was destroyed. */
  export async function getDocument(): Promise<ArrayBuffer | null> {
    const editor = await ready
    return editor && !controller.signal.aborted ? editor.getDocument() : null
  }

  /** Load a document. Before the mount finishes, the latest call is applied once it does. */
  export function loadDocument(buffer: ArrayBuffer) {
    if (editorInstance) editorInstance.loadDocument(buffer)
    else if (!settled && !controller.signal.aborted) pendingLoad = buffer
    else throw new Error('The Crossdraw editor is not mounted.')
  }
</script>

{#if error}<p role="alert" class="crossdraw-editor-error">{error}</p>{/if}
<div
  bind:this={container}
  class="crossdraw-editor {className}"
  style="width: {width}; height: {height}; position: relative; overflow: hidden;"
></div>

<style>
  .crossdraw-editor {
    /* Ensure the editor fills its container */
    display: block;
    min-height: 0;
    min-width: 0;
  }
</style>
