import { useLabel, translateLabel } from '@/i18n'
import { useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { checksum } from '@/io/checksum'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { getRasterData } from '@/store/raster-data'
import { getContentAwareScaleSettings, setContentAwareScaleSettings } from '@/tools/content-aware-scale'
import { paintSelection } from '@/tools/paint-region'
import type { RasterLayer } from '@/types'
import { addToast } from '@/ui/toast'

export function openContentAwareScale() {
  const board = getActiveArtboard()
  const store = useEditorStore.getState()
  if (!board || store.readOnlyMode) return
  const layer = board.layers.find((l) => l.id === store.selection.layerIds[0])
  if (
    store.selection.layerIds.length !== 1 ||
    layer?.type !== 'raster' ||
    layer.locked ||
    !layer.visible ||
    layer.mask ||
    layer.cropRegion
  ) {
    addToast(translateLabel('Select one visible, unlocked raster layer without a mask or crop.'), 'info')
    return
  }
  const image = getRasterData(layer.imageChunkId)
  if (!image || image.width !== layer.width || image.height !== layer.height) {
    addToast(translateLabel('Missing or invalid raster pixels.'), 'error')
    return
  }
  const t = layer.transform
  const mask =
    t.x || t.y || t.rotation || t.skewX || t.skewY || t.scaleX !== 1 || t.scaleY !== 1
      ? undefined
      : paintSelection(board.id, image.width, image.height)
  const dialog = document.createElement('dialog')
  dialog.setAttribute('aria-label', translateLabel('Content-aware scale'))
  dialog.style.cssText =
    'background:var(--bg-surface);color:var(--text-primary);border:1px solid var(--border-default);border-radius:10px;max-width: min(370px, 92vw)'
  document.body.append(dialog)
  const root = createRoot(dialog)
  let worker: Worker | undefined
  function close() {
    worker?.terminate()
    dialog.close()
  }
  const resize = (width: number, height: number, protect: boolean, failed: (message: string) => void) => {
    const digest = checksum(image.data)
    const job = new Worker(new URL('../tools/scale-worker.ts', import.meta.url), { type: 'module' })
    worker = job
    job.onerror = (e) => {
      job.terminate()
      failed(e.message)
    }
    job.onmessage = ({ data }) => {
      job.terminate()
      if (!dialog.open) return
      if (data.error) return failed(data.error)
      if (!store.insertScaledCopy(layer, digest, data.pixels))
        return failed(translateLabel('The source changed. Reopen the editor.'))
      close()
    }
    job.postMessage({ image, width, height, mask: protect ? mask : undefined })
  }
  dialog.oncancel = close
  dialog.onclose = () => {
    worker?.terminate()
    root.unmount()
    dialog.remove()
  }
  dialog.addEventListener('keydown', (e) => e.stopPropagation())
  root.render(<ScaleForm layer={layer} selection={!!mask} resize={resize} close={close} />)
  dialog.showModal()
}

function ScaleForm({
  layer,
  selection,
  resize,
  close,
}: {
  layer: RasterLayer
  selection: boolean
  resize: (width: number, height: number, protect: boolean, failed: (message: string) => void) => void
  close: () => void
}) {
  const tr = useLabel()
  const width = useRef<HTMLInputElement>(null)
  const height = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [protect, setProtect] = useState(selection && getContentAwareScaleSettings().protectMask)
  function failed(message: string) {
    setError(message)
    setBusy(false)
  }
  return (
    <form
      style={{ display: 'grid', gap: 12 }}
      onSubmit={(e) => {
        e.preventDefault()
        const w = width.current!.valueAsNumber,
          h = height.current!.valueAsNumber
        if (w === layer.width && h === layer.height) return failed(tr('Change the width or height first.'))
        setError('')
        setBusy(true)
        try {
          resize(w, h, protect, failed)
        } catch (error) {
          failed(String(error))
        }
      }}
    >
      <strong>{tr('Content-aware scale')}</strong>
      <span>
        {tr(
          'The resized copy replaces the visible layer. The original stays hidden in Layers. Canvas size stays the same.',
        )}
      </span>
      <label>
        {tr('Width (px)')}{' '}
        <input type="number" min="1" max="16384" required ref={width} defaultValue={layer.width} disabled={busy} />
      </label>
      <label>
        {tr('Height (px)')}{' '}
        <input type="number" min="1" max="16384" required ref={height} defaultValue={layer.height} disabled={busy} />
      </label>
      <label>
        <input
          type="checkbox"
          checked={protect}
          disabled={busy || !selection}
          onChange={(e) => {
            setProtect(e.target.checked)
            setContentAwareScaleSettings({ protectMask: e.target.checked })
          }}
        />{' '}
        {tr('Protect selection')}
      </label>
      {!selection && <span>{tr('Use the paint lasso on an untransformed layer to protect an area.')}</span>}
      {error && <span role="alert">{error}</span>}
      <div style={{ display: 'flex', gap: 8, justifyContent: 'end' }}>
        <button type="button" onClick={close}>
          {tr('Cancel')}
        </button>
        <button disabled={busy} type="submit">
          {busy ? tr('Resizing…') : tr('Resize copy')}
        </button>
      </div>
    </form>
  )
}
