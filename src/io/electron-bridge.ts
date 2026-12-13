import { translateLabel } from '@/i18n'
import { persistDesktopRecovery } from '@/io/session-persist'
import { endSmudgeStroke, isSmudgeDrawing } from '@/tools/smudge'
import { endMixerStroke, isMixerDrawing } from '@/tools/mixer-brush'
import { endEraserStroke, isEraserDrawing } from '@/tools/eraser'
import { useEditorStore } from '@/store/editor.store'
import { encodeDocument } from '@/io/file-format'
import { exportArtboardToSVG, downloadSVG } from '@/io/svg-export'
import { exportArtboardToBlob, downloadBlob } from '@/io/raster-export'
import { isBrushDrawing, endStroke } from '@/tools/brush'
import { isPencilDrawing, endPencilStroke } from '@/tools/pencil'
import { addToast } from '@/ui/toast'
import { openDesignBuffer, openFileAsDocument } from '@/io/open-file'

/**
 * Returns true if running inside Electron (preload script loaded).
 */
export function isElectron(): boolean {
  return !!window.electronAPI
}

/**
 * Set up IPC event listeners between the Electron main process and the renderer.
 * Call once on app startup.
 */
export function setupElectronBridge() {
  const api = window.electronAPI
  if (!api) return

  const store = useEditorStore.getState

  // Menu → New
  api.onMenuNew(() => {
    store().newDocument()
  })

  // Menu → Undo / Redo
  api.onMenuUndo(() => store().undo())
  api.onMenuRedo(() => store().redo())

  // Menu → Zoom
  api.onMenuZoomIn(() => {
    const s = store()
    s.setZoom(s.viewport.zoom * 1.25)
  })
  api.onMenuZoomOut(() => {
    const s = store()
    s.setZoom(s.viewport.zoom / 1.25)
  })
  api.onMenuZoomFit(() => {
    store().setZoom(1)
    store().setPan(0, 0)
  })

  // Menu → Export
  api.onMenuExportSVG(() => {
    const doc = store().document
    const svg = exportArtboardToSVG(doc)
    downloadSVG(svg, `${doc.metadata.title}.svg`)
  })

  api.onMenuExportPNG(async () => {
    const doc = store().document
    const blob = await exportArtboardToBlob(doc, { format: 'png', scale: 2 })
    downloadBlob(blob, `${doc.metadata.title}.png`)
  })

  // File opened from main process (File > Open)
  api.onFileOpened(async (data: ArrayBuffer, filePath: string) => {
    try {
      const ext = filePath.split('.').pop()?.toLowerCase()

      if (ext === 'crow') {
        openDesignBuffer(data, filePath || null)
      } else {
        const name = filePath.split(/[/\\]/).pop() || 'file'
        const mimeMap: Record<string, string> = {
          png: 'image/png',
          jpg: 'image/jpeg',
          jpeg: 'image/jpeg',
          gif: 'image/gif',
          webp: 'image/webp',
          svg: 'image/svg+xml',
        }
        const file = new File([data], name, { type: mimeMap[ext || ''] || '' })
        await openFileAsDocument(file)
      }
    } catch (err) {
      console.error('Failed to open file:', err)
      alert(
        `${translateLabel('Failed to open file:')} ${err instanceof Error ? err.message : translateLabel('Unknown error')}`,
      )
    }
  })

  // Save request from main process (Ctrl+S)
  api.onRequestSave(async (filePath?: string) => {
    if (!filePath) return store().save()
    try {
      endEraserStroke()
      endStroke()
      endSmudgeStroke()
      endMixerStroke()
      endPencilStroke()
      const { document: doc, history, historyIndex } = store()
      const buffer = encodeDocument(doc)
      await api.fileSave(filePath, buffer)
      if (doc === store().document && history === store().history && historyIndex === store().historyIndex)
        useEditorStore.setState({ isDirty: false, filePath: filePath || null })
    } catch (err) {
      console.error('Failed to save:', err)
      alert(
        `${translateLabel('Failed to save:')} ${err instanceof Error ? err.message : translateLabel('Unknown error')}`,
      )
    }
  })

  // Auto-save tick (every 60s)
  api.onAutosaveTick(async () => {
    if (
      !store().isDirty ||
      isPencilDrawing() ||
      isSmudgeDrawing() ||
      isMixerDrawing() ||
      isBrushDrawing() ||
      isEraserDrawing()
    )
      return
    try {
      const doc = store().document
      const buffer = encodeDocument(doc)
      await api.autosaveWrite(buffer)
    } catch (error) {
      addToast(`${translateLabel('Could not write desktop recovery file.')} ${String(error)}`, 'error')
    }
  })

  // Check for recovery file on startup
  return checkRecovery()
}

async function checkRecovery() {
  const api = window.electronAPI
  if (!api) return

  try {
    const result = await api.autosaveCheck()
    if (result.exists && result.data) {
      const recover = confirm(
        translateLabel('A recovery file was found from a previous session. Would you like to restore it?'),
      )
      if (recover) {
        const doc = openDesignBuffer(result.data, null, true)
        try {
          await persistDesktopRecovery(doc, result.data)
          await api.autosaveClear()
        } catch (error) {
          addToast(
            `${translateLabel('The desktop recovery file is still needed. Save a separate copy.')} ${String(error)}`,
            'error',
          )
        }
        return true
      }
      await api.autosaveClear()
    }
  } catch (error) {
    addToast(`${translateLabel('Desktop recovery failed.')} ${String(error)}`, 'error')
  }
}

/**
 * Open a file via Electron's native dialog.
 */
export async function electronOpen() {
  const api = window.electronAPI
  if (!api) return

  const result = await api.fileOpenDialog()
  if (!result) return

  try {
    const filePath = result.filePath || ''
    const ext = filePath.split('.').pop()?.toLowerCase()

    if (ext === 'crow') {
      openDesignBuffer(result.data, filePath || null)
    } else {
      // PNG, JPEG, SVG, etc. — route through openFileAsDocument
      const name = filePath.split(/[/\\]/).pop() || 'file'
      const mimeMap: Record<string, string> = {
        png: 'image/png',
        jpg: 'image/jpeg',
        jpeg: 'image/jpeg',
        gif: 'image/gif',
        webp: 'image/webp',
        svg: 'image/svg+xml',
      }
      const file = new File([result.data], name, { type: mimeMap[ext || ''] || '' })
      await openFileAsDocument(file)
    }
  } catch (err) {
    alert(
      `${translateLabel('Failed to open file:')} ${err instanceof Error ? err.message : translateLabel('Unknown error')}`,
    )
  }
}

/**
 * Save via Electron's native dialog.
 */
export async function electronSaveAs() {
  const api = window.electronAPI
  if (!api) return

  await useEditorStore.getState().saveAs()
}
