import type { SmartObjectLayer } from '@/types'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { imageDataToBase64, updateSmartObject } from './smart-object'
import { addToast } from '@/ui/toast'

const handles = new Map<string, FileSystemFileHandle>()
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

async function refresh(layer: SmartObjectLayer, file: File) {
  const board = getActiveArtboard()
  if (!board || refreshing.has(layer.id)) return
  refreshing.add(layer.id)
  try {
    const next = await readLinkedImage(layer, file)
    if (layer === next) return
    const current = getActiveArtboard()
    if (current?.id !== board.id || !current.layers.includes(layer))
      throw new Error('The selected source changed during refresh.')
    useEditorStore.getState().updateLayer(board.id, layer.id, next)
  } finally {
    refreshing.delete(layer.id)
  }
}

export async function chooseLinkedImage(layer: SmartObjectLayer) {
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
      await refresh(layer, await handle!.getFile())
      handles.set(layer.id, handle!)
      return
    }
    const input = document.createElement('input')
    input.type = 'file'
    input.accept = '.png,.jpg,.jpeg,.webp,.svg,.psd'
    input.onchange = () => {
      const file = input.files?.[0]
      if (file) refresh(layer, file).catch(reportBrokenLink)
    }
    input.click()
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return
    reportBrokenLink(error)
  }
}

function reportBrokenLink(error: unknown) {
  addToast(`Could not refresh linked source. Kept the embedded copy. ${String(error)}`, 'error')
}

export async function refreshLinkedImages() {
  for (const layer of getActiveArtboard()?.layers ?? []) {
    if (layer.type !== 'smart-object' || layer.sourceType !== 'linked') continue
    const handle = handles.get(layer.id)
    if (!handle || layer.linkedPath !== handle.name) continue
    try {
      await refresh(layer, await handle.getFile())
    } catch (error) {
      handles.delete(layer.id)
      reportBrokenLink(error)
    }
  }
}
