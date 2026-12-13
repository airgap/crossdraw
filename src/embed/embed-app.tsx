import { getTextEditState } from '@/tools/text-edit'
import { convertPreview, workingProfile } from '@/io/rgb-profile'
import { decodeSource } from '@/layers/smart-object'
import type { ProjectFrame } from '@/ui/source-editor'
import { loadDocumentFonts } from '@/fonts/loader'
import { translateLabel, useLabel } from '@/i18n'
import { endStroke } from '@/tools/brush'
import { endSmudgeStroke } from '@/tools/smudge'
import { endMixerStroke } from '@/tools/mixer-brush'
import { endEraserStroke } from '@/tools/eraser'
import { endPencilStroke } from '@/tools/pencil'
import { addToast, ToastContainer } from '@/ui/toast'
import { useEffect, useRef, useState } from 'react'
import { v4 as uuid } from 'uuid'
import { Viewport } from '@/render/viewport'
import { Toolbar } from '@/ui/toolbar'
import { CanvasContextMenu } from '@/ui/context-menu'
import { StatusBar } from '@/ui/status-bar'
import { MenuBar } from '@/ui/menu-bar'
import { setupKeyboardShortcuts } from '@/ui/keyboard'
import { PanelShell } from '@/ui/panels/panel-shell'
import { ToolOptionsBar } from '@/ui/tool-options-bar'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import { storeRasterData } from '@/store/raster-data'
import { decodeDocument, encodeDocument } from '@/io/file-format'
import { renderArtboardCanvas, exportArtboardToBlob } from '@/io/raster-export'
import type { RasterLayer } from '@/types'
import {
  EMBED_FLAG_PARAM,
  EMBED_MODE_PARAM,
  type EditorMode,
  type ExportFormat,
  type FrameMessage,
  type HostMessage,
} from './embed-protocol'

// Mirrors packages/editor-core/src/mode-config.ts so the iframe can self-configure
// without pulling in the host-side package. Keep in sync if the source changes.
interface ModeConfig {
  tools: string[]
  panels: string[]
  menuBar: boolean
  statusBar: boolean
  breakpointBar: boolean
  toolOptionsBar: boolean
  maxFileSize: number
}

const FULL_MODE: ModeConfig = {
  tools: [
    'select',
    'direct-select',
    'pen',
    'pencil',
    'rectangle',
    'ellipse',
    'polygon',
    'star',
    'text',
    'artboard',
    'hand',
    'zoom',
    'eyedropper',
    'paint-bucket',
    'eraser',
    'brush',
    'shape-builder',
    'blend',
    'slice',
    'measure',
  ],
  panels: [
    'layers',
    'properties',
    'history',
    'symbols',
    'variables',
    'styles',
    'preferences',
    'dev-mode',
    'cloud',
    'library',
    'pngtuber',
  ],
  menuBar: true,
  statusBar: true,
  breakpointBar: true,
  toolOptionsBar: true,
  maxFileSize: 0,
}

const PNGTUBER_MODE: ModeConfig = {
  tools: [
    'select',
    'direct-select',
    'pen',
    'pencil',
    'rectangle',
    'ellipse',
    'polygon',
    'star',
    'text',
    'hand',
    'zoom',
    'eyedropper',
    'paint-bucket',
    'eraser',
    'brush',
  ],
  panels: ['layers', 'properties', 'pngtuber'],
  menuBar: false,
  statusBar: false,
  breakpointBar: false,
  toolOptionsBar: true,
  maxFileSize: 2_000_000,
}

const ATTACHMENT_MODE: ModeConfig = {
  tools: [
    'select',
    'hand',
    'zoom',
    'crop',
    'eyedropper',
    'brush',
    'pencil',
    'line',
    'eraser',
    'fill',
    'text',
    'rectangle',
    'ellipse',
  ],
  panels: [],
  menuBar: false,
  statusBar: false,
  breakpointBar: false,
  toolOptionsBar: true,
  maxFileSize: 25_000_000,
}

function getModeConfig(mode: EditorMode): ModeConfig {
  if (mode === 'pngtuber') return PNGTUBER_MODE
  if (mode === 'attachment') return ATTACHMENT_MODE
  return FULL_MODE
}

function toUint8(bytes: ArrayBuffer | Uint8Array | number[]): Uint8Array {
  if (bytes instanceof Uint8Array) return bytes
  if (bytes instanceof ArrayBuffer) return new Uint8Array(bytes)
  return new Uint8Array(bytes)
}

function post(msg: FrameMessage, targetOrigin = '*') {
  window.parent.postMessage(msg, targetOrigin)
}

async function loadImageIntoDocument(bytes: Uint8Array, current: () => boolean, name?: string) {
  const blob = new Blob([bytes.slice().buffer])
  const bitmap = await createImageBitmap(blob)
  if (!current()) {
    bitmap.close()
    return false
  }
  const w = bitmap.width
  const h = bitmap.height
  const canvas = new OffscreenCanvas(w, h)
  const ctx = canvas.getContext('2d')!
  ctx.drawImage(bitmap, 0, 0)
  const imageData = ctx.getImageData(0, 0, w, h)
  bitmap.close()

  const chunkId = uuid()
  storeRasterData(chunkId, imageData)

  const store = useEditorStore.getState()
  store.newDocument({ title: name ?? 'Attachment', width: w, height: h, backgroundColor: 'transparent' })

  const artboard = getActiveArtboard()
  if (!artboard) throw new Error('Missing image artboard')

  const layer: RasterLayer = {
    id: uuid(),
    name: name ?? 'Image',
    type: 'raster',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    imageChunkId: chunkId,
    width: w,
    height: h,
  }
  store.addLayerSilent(artboard.id, layer)
  store.selectLayer(layer.id)
  useEditorStore.setState({ isDirty: false })
  return true
}

function finishDrawing() {
  endStroke()
  endSmudgeStroke()
  endMixerStroke()
  endEraserStroke()
  endPencilStroke()
}

function sendProject() {
  finishDrawing()
  const buffer = encodeDocument(useEditorStore.getState().document)
  post({ type: 'crossdraw:save', payload: { buffer: Array.from(new Uint8Array(buffer)) } }, parentOrigin)
}

async function exportCurrentArtboard(format: ExportFormat = 'png', quality?: number, scale = 1) {
  finishDrawing()
  const doc = useEditorStore.getState().document
  const blob = await exportArtboardToBlob(doc, { format, quality, scale })
  const buf = await blob.arrayBuffer()
  return { bytes: Array.from(new Uint8Array(buf)), mimeType: blob.type || `image/${format}` }
}

function resolveInitialMode(): EditorMode {
  const params = new URLSearchParams(window.location.search)
  const raw = params.get(EMBED_MODE_PARAM)
  if (raw === 'pngtuber' || raw === 'attachment' || raw === 'full') return raw
  return 'full'
}

/** Parent origin discovered from the first inbound message (kept for replies). */
let parentOrigin = '*'

export function EmbedApp() {
  const [mode, setMode] = useState<EditorMode>(resolveInitialMode)
  const tr = useLabel()
  const source =
    new URLSearchParams(location.search).get(EMBED_MODE_PARAM) === 'source' &&
    window.frameElement &&
    'sourceProject' in window.frameElement
      ? (window.frameElement as ProjectFrame | null)
      : null
  const modeConfig = getModeConfig(mode)
  const [ready, setReady] = useState(false)
  const imageName = useRef<string>()
  const announcedReady = useRef(false)
  const loadVersion = useRef(0)
  const activeLoad = useRef<Promise<boolean>>(Promise.resolve(true))
  const saving = useRef(false)
  const [canSave, setCanSave] = useState(true)

  useEffect(() => {
    if (ready) return
    if (source) {
      try {
        const buffer = decodeSource(source.sourceProject).buffer
        const doc = decodeDocument(buffer)
        if (doc.artboards.length !== 1 || doc.artboards[0]!.isInfinite)
          throw new Error(translateLabel('The source must contain one finite artboard.'))
        useEditorStore.setState({
          document: doc,
          history: [],
          historyIndex: -1,
          selection: { layerIds: [] },
          isDirty: false,
          activeTabId: 'overview',
          tabViewports: {},
        })
        loadDocumentFonts(doc)
        setupKeyboardShortcuts()
        setReady(true)
      } catch (error) {
        source.failProject(String(error))
      }
      return
    }
    // Start with a transparent 512x512 canvas so the editor is interactive
    // before the host ships an initial image.
    const store = useEditorStore.getState()
    store.newDocument({
      title: 'Embed',
      width: 512,
      height: 512,
      colorspace: 'srgb',
      backgroundColor: 'transparent',
      dpi: 72,
    })
    setupKeyboardShortcuts()
    setReady(true)
  }, [ready, source])

  // Broadcast ready once the React tree has mounted and the store is primed.
  useEffect(() => {
    if (source || !ready || announcedReady.current) return
    announcedReady.current = true
    post({ type: 'crossdraw:ready' })
  }, [ready, source])

  // Forward dirty-state changes to the host so it can enable a Save CTA.
  useEffect(() => {
    if (source) return
    let last = useEditorStore.getState().isDirty
    return useEditorStore.subscribe((state) => {
      if (state.isDirty !== last) {
        last = state.isDirty
        post({ type: 'crossdraw:dirty-changed', payload: { dirty: last } }, parentOrigin)
      }
    })
  }, [])

  async function load(
    data: Extract<HostMessage, { type: 'crossdraw:load-image' | 'crossdraw:load' }>,
    version: number,
  ) {
    const current = () => version === loadVersion.current
    try {
      if (data.type === 'crossdraw:load-image') {
        if (!(await loadImageIntoDocument(toUint8(data.payload.bytes), current, data.payload.name))) return false
        imageName.current = data.payload.name
      } else {
        const doc = decodeDocument(toUint8(data.payload.buffer).slice().buffer)
        useEditorStore.setState({
          document: doc,
          history: [],
          historyIndex: -1,
          selection: { layerIds: [] },
          isDirty: false,
          filePath: null,
          cloudFileId: null,
          activeTabId: 'overview',
          tabViewports: {},
        })
        imageName.current = undefined
      }
      setCanSave(true)
      return true
    } catch (error) {
      if (current()) addToast(`${translateLabel('Could not load drawing.')} ${String(error)}`, 'error')
      return false
    }
  }

  // Handle inbound messages from the host.
  useEffect(() => {
    if (source) return
    const handler = async (event: MessageEvent<HostMessage>) => {
      if (
        event.source !== window.parent ||
        event.origin === 'null' ||
        (parentOrigin !== '*' && parentOrigin !== event.origin)
      )
        return
      const data = event.data
      if (!data || typeof data !== 'object' || typeof data.type !== 'string') return
      if (!data.type.startsWith('crossdraw:')) return

      // Remember origin of the first parent message for targeted replies.
      if (parentOrigin === '*') {
        parentOrigin = event.origin
      }

      switch (data.type) {
        case 'crossdraw:config': {
          if (data.payload?.mode) setMode(data.payload.mode)
          if (data.payload?.theme) {
            for (const [k, v] of Object.entries(data.payload.theme)) {
              document.documentElement.style.setProperty(k, v)
            }
          }
          break
        }
        case 'crossdraw:load-image':
        case 'crossdraw:load': {
          saving.current = false
          setCanSave(false)
          activeLoad.current = load(data, ++loadVersion.current)
          break
        }
        case 'crossdraw:export':
        case 'crossdraw:export-image': {
          // Hosts can request an export before the image decoder has completed.
          const version = loadVersion.current
          if (!(await activeLoad.current) || version !== loadVersion.current) return
          if (data.type === 'crossdraw:export') return sendProject()
          const { bytes, mimeType } = await exportCurrentArtboard(
            data.payload?.format ?? 'png',
            data.payload?.quality,
            data.payload?.scale ?? 1,
          )
          if (version === loadVersion.current)
            post({ type: 'crossdraw:exported', payload: { bytes, mimeType } }, parentOrigin)
          break
        }
      }
    }
    const receive = (event: MessageEvent<HostMessage>) => {
      handler(event).catch((error) =>
        addToast(`${translateLabel('Could not process drawing.')} ${String(error)}`, 'error'),
      )
    }
    window.addEventListener('message', receive)
    return () => window.removeEventListener('message', receive)
  }, [])

  function onCancel() {
    if (source) return source.cancelProject()
    loadVersion.current++
    activeLoad.current = Promise.resolve(true)
    saving.current = false
    setCanSave(true)
    post({ type: 'crossdraw:cancel' }, parentOrigin)
  }

  async function onDone() {
    if (!canSave || saving.current || (!source && parentOrigin === '*')) return
    const version = loadVersion.current
    saving.current = true
    setCanSave(false)
    try {
      if (!(await activeLoad.current) || version !== loadVersion.current) return
      if (source) {
        finishDrawing()
        const doc = useEditorStore.getState().document
        const board = doc.artboards[0]!
        if (doc.artboards.length !== 1 || board.isInfinite)
          throw new Error(tr('The source must contain one finite artboard.'))
        const canvas = await renderArtboardCanvas(board)
        const pixels = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height)
        await convertPreview(pixels, workingProfile(doc.metadata).data, source.targetProfile)
        if (useEditorStore.getState().document !== doc)
          throw new Error(tr('The drawing changed while editing the source.'))
        source.applyProject(encodeDocument(doc), pixels)
        return
      }
      if (mode !== 'attachment') return sendProject()
      const { bytes, mimeType } = await exportCurrentArtboard('png')
      if (version === loadVersion.current)
        post({ type: 'crossdraw:save-image', payload: { bytes, mimeType, name: imageName.current } }, parentOrigin)
    } catch (error) {
      if (version === loadVersion.current)
        addToast(`${translateLabel('Could not send drawing.')} ${String(error)}`, 'error')
    } finally {
      if (version === loadVersion.current) {
        saving.current = false
        setCanSave(true)
      }
    }
  }

  useEffect(() => {
    function handleSave(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault()
        event.stopImmediatePropagation()
        void onDone()
      }
    }
    window.addEventListener('keydown', handleSave, true)
    if (source && ready) {
      source.sourceCommand = (action) => {
        if (document.querySelector('dialog[open], [aria-modal="true"]')) return
        const state = useEditorStore.getState()
        if (action === 'save') return void onDone()
        if (action === 'undo' || action === 'redo') {
          if (getTextEditState().active || document.activeElement?.matches('input,textarea,[contenteditable=true]'))
            return
          return state[action]()
        }
        if (action === 'zoom-fit') {
          const rect = document.querySelector('#canvas')!.getBoundingClientRect()
          state.zoomToFit(rect.width, rect.height)
        } else state.setZoom(state.viewport.zoom * (action === 'zoom-in' ? 1.25 : 0.8))
      }
    }
    return () => {
      if (source) delete source.sourceCommand
      window.removeEventListener('keydown', handleSave, true)
    }
  })

  if (!ready) {
    return <div style={loadingStyle}>Loading editor…</div>
  }

  return (
    <div style={rootStyle}>
      {!source && modeConfig.menuBar && <MenuBar />}
      {modeConfig.toolOptionsBar && <ToolOptionsBar />}
      <div style={{ display: 'flex', flex: 1, overflow: 'hidden' }}>
        <Toolbar modeConfig={modeConfig} />
        <PanelShell modeConfig={modeConfig}>
          <Viewport />
        </PanelShell>
      </div>
      {modeConfig.statusBar && <StatusBar />}
      <CanvasContextMenu />

      <ToastContainer />
      {(source || mode !== 'full') && (
        <div style={ctaBarStyle}>
          {source?.sourceLinked && <span>{tr('Editing a linked source embeds an independent copy.')}</span>}
          <button style={cancelBtnStyle} onClick={onCancel}>
            {tr('Cancel')}
          </button>
          <button style={doneBtnStyle} disabled={!canSave} onClick={onDone}>
            {source ? tr('Apply source changes') : mode === 'attachment' ? tr('Done') : tr('Save project')}
          </button>
        </div>
      )}
    </div>
  )
}

const rootStyle: React.CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  width: '100%',
  height: '100%',
  overflow: 'hidden',
  background: 'var(--bg-base, #0e0e0e)',
  color: 'var(--text-primary, #e0e0e0)',
  fontFamily: 'var(--font-body, sans-serif)',
  fontSize: 'var(--font-size-base, 12px)',
}

const loadingStyle: React.CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  width: '100%',
  height: '100%',
  background: 'var(--bg-base, #0e0e0e)',
  color: 'var(--text-secondary, #999)',
  fontFamily: 'var(--font-body, sans-serif)',
  fontSize: 12,
}

const ctaBarStyle: React.CSSProperties = {
  position: 'absolute',
  top: 12,
  right: 12,
  display: 'flex',
  gap: 8,
  zIndex: 1000,
}

const doneBtnStyle: React.CSSProperties = {
  padding: '8px 20px',
  background: 'var(--accent, #4a9eff)',
  color: '#fff',
  border: 'none',
  borderRadius: 'var(--radius-md, 6px)',
  cursor: 'pointer',
  fontSize: 13,
  fontWeight: 600,
  boxShadow: '0 2px 8px rgba(0, 0, 0, 0.25)',
}

const cancelBtnStyle: React.CSSProperties = {
  padding: '8px 16px',
  background: 'var(--bg-secondary, rgba(0,0,0,0.35))',
  color: 'var(--text-primary, #e0e0e0)',
  border: '1px solid var(--border-color, rgba(255,255,255,0.12))',
  borderRadius: 'var(--radius-md, 6px)',
  cursor: 'pointer',
  fontSize: 13,
  fontWeight: 500,
}

export function isEmbedMode(): boolean {
  const params = new URLSearchParams(window.location.search)
  return params.get(EMBED_FLAG_PARAM) === 'true' || params.get(EMBED_FLAG_PARAM) === '1'
}
