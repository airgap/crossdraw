import type { SmartObjectLayer } from '@/types'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { imageDataToBase64, updateSmartObject } from './smart-object'
import { addToast } from '@/ui/toast'

const handles = new Map<string, { file: FileSystemFileHandle; hash: string }>()

export function clearLinkedImages() {
  handles.clear()
}
const refreshing = new Set<string>()

async function sourceImage(file: File) {
  if (file.name.toLowerCase().endsWith('.psd')) {
    const { importPSD } = await import('@/io/psd-import')
    const { renderArtboardCanvas } = await import('@/io/raster-export')
    const { rasterReferences, deleteRasterData } = await import('@/store/raster-data')
    const converted = await importPSD(await file.arrayBuffer(), (warnings) =>
      window.confirm(['Place a rendered PSD copy?', ...warnings].join('\n')),
    )
    try {
      const canvas = await renderArtboardCanvas(converted.artboards[0]!)
      return canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height)
    } finally {
      for (const id of rasterReferences(converted)) deleteRasterData(id)
    }
  }
  const url = URL.createObjectURL(file)
  try {
    const image = new Image()
    image.src = url
    await image.decode()
    const canvas = new OffscreenCanvas(image.naturalWidth, image.naturalHeight)
    const ctx = canvas.getContext('2d')!
    ctx.drawImage(image, 0, 0)
    return ctx.getImageData(0, 0, canvas.width, canvas.height)
  } finally {
    URL.revokeObjectURL(url)
  }
}

export async function readLinkedImage(layer: SmartObjectLayer, file: File) {
  const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer())
  const hash = Array.from(new Uint8Array(digest), (v) => v.toString(16).padStart(2, '0')).join('')
  if (layer.linkedHash === hash && layer.linkedPath === file.name) return layer
  const pixels = await sourceImage(file)
  return {
    ...updateSmartObject(layer, imageDataToBase64(pixels), pixels.width, pixels.height),
    sourceType: 'linked' as const,
    linkedPath: file.name,
    linkedHash: hash,
  }
}

async function refresh(layer: SmartObjectLayer, file: File, handle?: FileSystemFileHandle) {
  const board = getActiveArtboard()
  if (!board || layer.locked || useEditorStore.getState().readOnlyMode) return
  const next = await readLinkedImage(layer, file)
  const current = getActiveArtboard()
  if (current?.id !== board.id || !current.layers.includes(layer) || useEditorStore.getState().readOnlyMode)
    throw new Error('The selected source changed during refresh.')
  if (layer !== next) useEditorStore.getState().updateLayer(board.id, layer.id, next)
  // A filename alone cannot identify two linked sources after an Undo or relink.
  if (handle && next.linkedHash) handles.set(layer.id, { file: handle, hash: next.linkedHash })
}

export async function chooseLinkedImage(layer: SmartObjectLayer) {
  if (layer.locked || useEditorStore.getState().readOnlyMode) return
  if (refreshing.has(layer.id)) {
    addToast('Source refresh is still running. Wait for it to finish before relinking.', 'info')
    return
  }
  refreshing.add(layer.id)
  try {
    if (window.showOpenFilePicker) {
      const [handle] = await window.showOpenFilePicker({
        multiple: false,
        types: [
          {
            description: 'Images',
            accept: {
              'image/png': ['.png'],
              'image/jpeg': ['.jpg', '.jpeg'],
              'image/svg+xml': ['.svg'],
              'application/octet-stream': ['.psd'],
            },
          },
        ],
      })
      await refresh(layer, await handle!.getFile(), handle!)
      return
    }
    const input = document.createElement('input')
    input.type = 'file'
    input.accept = '.png,.jpg,.jpeg,.webp,.svg,.psd'
    const file = await new Promise<File | undefined>((resolve) => {
      input.onchange = () => resolve(input.files?.[0])
      input.oncancel = () => resolve(undefined)
      input.click()
    })
    if (file) await refresh(layer, file)
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return
    reportBrokenLink(error)
  } finally {
    refreshing.delete(layer.id)
  }
}

function reportBrokenLink(error: unknown) {
  addToast(`Could not refresh linked source. Kept the embedded copy. ${String(error)}`, 'error')
}

export async function refreshLinkedImages() {
  for (const layer of getActiveArtboard()?.layers ?? []) {
    if (layer.type !== 'smart-object' || layer.sourceType !== 'linked') continue
    if (layer.locked || !layer.embeddedData || refreshing.has(layer.id) || useEditorStore.getState().readOnlyMode)
      continue
    const binding = handles.get(layer.id)
    if (!binding || layer.linkedPath !== binding.file.name || layer.linkedHash !== binding.hash) continue
    const handle = binding.file
    refreshing.add(layer.id)
    try {
      await refresh(layer, await handle.getFile(), handle)
    } catch (error) {
      handles.delete(layer.id)
      reportBrokenLink(error)
    } finally {
      refreshing.delete(layer.id)
    }
  }
}
