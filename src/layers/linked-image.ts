import { v4 as uuid } from 'uuid'
import { translateLabel as tr } from '@/i18n'
import { handles, smartLayers, editableSmartObject } from './linked-sources'
import { screenToDocument } from '@/math/viewport'
import type { SmartObjectLayer } from '@/types'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { imageDataToBase64, updateSmartObject } from './smart-object'
import { addToast } from '@/ui/toast'

const refreshing = new Set<string>()

async function sourceImage(file: File) {
  if (file.name.toLowerCase().endsWith('.psd')) {
    const { importPSD } = await import('@/io/psd-import')
    const { renderArtboardCanvas } = await import('@/io/raster-export')
    const { rasterReferences, deleteRasterData } = await import('@/store/raster-data')
    const converted = await importPSD(await file.arrayBuffer(), (warnings) =>
      window.confirm([tr('Place a rendered PSD copy?'), ...warnings].join('\n')),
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

async function fileHash(file: File) {
  const digest = await crypto.subtle.digest('SHA-256', await file.arrayBuffer())
  return Array.from(new Uint8Array(digest), (v) => v.toString(16).padStart(2, '0')).join('')
}

export async function readLinkedImage(layer: SmartObjectLayer, file: File) {
  const hash = await fileHash(file)
  if (layer.linkedHash === hash && layer.linkedPath === file.name) return layer
  const pixels = await sourceImage(file)
  return {
    ...updateSmartObject(layer, imageDataToBase64(pixels), pixels.width, pixels.height),
    sourceType: 'linked' as const,
    linkedPath: file.name,
    linkedHash: hash,
  }
}

async function refresh(layer: SmartObjectLayer, file: File, handle?: FileSystemFileHandle, automatic = false) {
  const board = getActiveArtboard()
  if (!board || layer.locked || useEditorStore.getState().readOnlyMode) return
  const next = await readLinkedImage(layer, file)
  if (automatic && useEditorStore.getState().collabProvider) return
  const current = getActiveArtboard()
  if (
    current?.id !== board.id ||
    editableSmartObject(current.layers, layer.id) !== layer ||
    useEditorStore.getState().readOnlyMode
  )
    throw new Error(tr('The selected source changed during refresh.'))
  // A filename alone cannot identify two linked sources after an Undo or relink.
  const prior = handles.get(layer.id)
  if (handle && next.linkedHash) handles.set(layer.id, { file: handle, hash: next.linkedHash })
  else handles.delete(layer.id)
  if (layer !== next) useEditorStore.getState().updateLayer(board.id, layer.id, next)
  else if (prior?.file !== handle) window.dispatchEvent(new Event('crossdraw:source-relinked'))
}

async function pickImage() {
  if (window.showOpenFilePicker) {
    const [handle] = await window.showOpenFilePicker({
      multiple: false,
      types: [
        {
          description: tr('Images'),
          accept: {
            'image/png': ['.png'],
            'image/jpeg': ['.jpg', '.jpeg'],
            'image/webp': ['.webp'],
            'image/svg+xml': ['.svg'],
            'application/octet-stream': ['.psd'],
          },
        },
      ],
    })
    return { file: await handle!.getFile(), handle }
  }
  const input = document.createElement('input')
  input.type = 'file'
  input.accept = '.png,.jpg,.jpeg,.webp,.svg,.psd'
  const file = await new Promise<File | undefined>((resolve) => {
    input.onchange = () => resolve(input.files?.[0])
    input.oncancel = () => resolve(undefined)
    input.click()
  })
  if (file) return { file, handle: undefined }
}

export async function placeImage(linked: boolean) {
  const board = getActiveArtboard()
  if (!board || useEditorStore.getState().readOnlyMode) return
  try {
    const picked = await pickImage()
    if (!picked) return
    const { file, handle } = picked
    const pixels = await sourceImage(file)
    const { width, height } = pixels
    const scale = board.isInfinite ? 1 : Math.min(1, board.width / width, board.height / height)
    let center = { x: board.width / 2, y: board.height / 2 }
    if (board.isInfinite) {
      const rect = document.querySelector('#canvas')!.getBoundingClientRect()
      center = screenToDocument(
        { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 },
        useEditorStore.getState().viewport,
        rect,
      )
    }
    const id = uuid()
    const source: SmartObjectLayer = {
      type: 'smart-object',
      id,
      name: file.name,
      visible: true,
      locked: false,
      opacity: 1,
      blendMode: 'normal',
      transform: {
        x: center.x - (width * scale) / 2,
        y: center.y - (height * scale) / 2,
        scaleX: scale,
        scaleY: scale,
        rotation: 0,
      },
      sourceType: linked ? 'linked' : 'embedded',
      cachedWidth: width,
      cachedHeight: height,
      embeddedData: { format: 'png', data: imageDataToBase64(pixels), originalWidth: width, originalHeight: height },
    }
    if (linked) {
      source.linkedPath = file.name
      source.linkedHash = await fileHash(file)
    }
    const store = useEditorStore.getState()
    if (getActiveArtboard() !== board || store.readOnlyMode)
      throw new Error(tr('The drawing changed while placing the image.'))
    if (handle && source.linkedHash) handles.set(id, { file: handle, hash: source.linkedHash })
    store.addLayer(board.id, source, store.selection)
    if (linked && !handle)
      addToast(tr('Automatic refresh is unavailable. Use Link or refresh image to update the copy.'), 'info')
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return
    addToast(tr('Could not place the image.') + ' ' + String(error), 'error')
  }
}

export async function chooseLinkedImage(layer: SmartObjectLayer) {
  if (layer.locked || useEditorStore.getState().readOnlyMode) return
  if (refreshing.has(layer.id)) {
    addToast(tr('Source refresh is still running. Wait for it to finish before relinking.'), 'info')
    return
  }
  refreshing.add(layer.id)
  try {
    const picked = await pickImage()
    if (picked) await refresh(layer, picked.file, picked.handle)
  } catch (error) {
    if (error instanceof DOMException && error.name === 'AbortError') return
    reportBrokenLink(error)
  } finally {
    refreshing.delete(layer.id)
  }
}

function reportBrokenLink(error: unknown) {
  addToast(tr('Could not refresh linked source. Kept the embedded copy.') + ' ' + String(error), 'error')
}

export async function refreshLinkedImages() {
  for (const layer of smartLayers(getActiveArtboard()?.layers ?? [], true)) {
    if (
      layer.sourceType !== 'linked' ||
      !layer.embeddedData ||
      refreshing.has(layer.id) ||
      useEditorStore.getState().readOnlyMode ||
      useEditorStore.getState().collabProvider
    )
      continue
    const binding = handles.get(layer.id)
    if (!binding || layer.linkedPath !== binding.file.name || layer.linkedHash !== binding.hash) continue
    const handle = binding.file
    refreshing.add(layer.id)
    try {
      await refresh(layer, await handle.getFile(), handle, true)
    } catch (error) {
      if (handles.get(layer.id) !== binding) continue
      if (error instanceof DOMException && error.name === 'AbortError') continue
      reportBrokenLink(error)
    } finally {
      refreshing.delete(layer.id)
    }
  }
}
