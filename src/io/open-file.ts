import { translateLabel } from '@/i18n'
import { startFileDraft } from '@/io/session-persist'
import { v4 as uuid } from 'uuid'
import { useEditorStore } from '@/store/editor.store'
import { storeRasterData } from '@/store/raster-data'
import { importSVGFile } from '@/io/svg-import'
import { addToast } from '@/ui/toast'
import { importPSD } from '@/io/psd-import'
import { decodeDocument, prepareDocumentReplacement } from '@/io/file-format'
import { isAnimatedGIF, decodeGIF } from '@/io/gif-decoder'
import { loadDocumentFonts } from '@/fonts/loader'
import type { ICCProfile, RasterLayer, AnimationFrame, AnimationTimeline } from '@/types'

const OPEN_ACCEPT = '.crow,.psd,.pdf,.tif,.tiff,.png,.jpg,.jpeg,.gif,.webp,.svg'

/**
 * Open a file picker and load the selected file as a new document.
 * Supports .crow, PNG, JPEG, GIF, WebP, and SVG.
 */
export async function openFile(): Promise<void> {
  const input = document.createElement('input')
  input.type = 'file'
  input.accept = OPEN_ACCEPT
  input.multiple = false

  return new Promise((resolve) => {
    input.oncancel = () => resolve()
    input.onchange = async () => {
      const file = input.files?.[0]
      if (file) {
        await openFileAsDocument(file)
      }
      resolve()
    }
    input.click()
  })
}

/**
 * Open a File object as a new document, replacing the current one.
 */
export async function openFileAsDocument(file: File): Promise<void> {
  const name = file.name.toLowerCase()

  try {
    if (name.endsWith('.crow')) {
      openDesignBuffer(await file.arrayBuffer(), null)
    } else if (name.endsWith('.psd')) {
      await openPSDAsDocument(file)
    } else if (name.endsWith('.pdf') || file.type === 'application/pdf') {
      const { importPDF, selectPDFPages } = await import('@/io/pdf-import')
      const doc = await importPDF(
        await file.arrayBuffer(),
        (count) => {
          if (count === 1) return [1]
          const spec = window.prompt(
            translateLabel('Import pages from 1 to {count}. Enter numbers or ranges, for example 1,3-5.').replace(
              '{count}',
              () => String(count),
            ),
            `1-${count}`,
          )
          if (spec === null) throw new DOMException('Import cancelled', 'AbortError')
          return selectPDFPages(spec, count)
        },
        (warnings) =>
          window.confirm(
            [
              translateLabel('Import “{file}” as a new drawing? Each page becomes an artboard.').replace('{file}', () =>
                String(file.name),
              ),
              ...warnings.map(translateLabel),
              translateLabel('Compare the converted drawing with the original PDF before saving.'),
              ...(useEditorStore.getState().isDirty
                ? [translateLabel('Continuing replaces your unsaved drawing. Cancel to save it first.')]
                : []),
            ].join('\n\n'),
          ),
      )
      doc.metadata.title = file.name.replace(/\.pdf$/i, '')
      prepareDocumentReplacement()
      useEditorStore.setState({
        document: doc,
        history: [],
        historyIndex: -1,
        selection: { layerIds: [] },
        isDirty: true,
        filePath: null,
        cloudFileId: null,
        activeTabId: 'overview',
        tabViewports: {},
      })
      loadDocumentFonts(doc)
    } else if (/\.tiff?$/.test(name) || file.type === 'image/tiff') {
      const { readTIFF } = await import('@/io/tiff-import')
      const { imageData, iccProfile, dpi } = await readTIFF(await file.arrayBuffer())
      openPixels(file, imageData, iccProfile, dpi)
    } else if (name.endsWith('.svg') || file.type === 'image/svg+xml') {
      await openSVGAsDocument(file)
    } else if (name.endsWith('.gif') || file.type === 'image/gif') {
      const buffer = await file.arrayBuffer()
      if (isAnimatedGIF(buffer)) {
        await openAnimatedGIFAsDocument(file.name, buffer)
      } else {
        await openImageAsDocument(file)
      }
    } else if (file.type.startsWith('image/')) {
      await openImageAsDocument(file)
    }
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return
    addToast(
      `${translateLabel('Could not open {file}:').replace('{file}', () => file.name)} ${err instanceof Error ? err.message : err}`,
      'error',
    )
    console.error(`Failed to open ${file.name}:`, err)
  }
}

export function openDesignBuffer(buffer: ArrayBuffer, filePath: string | null, recovered = false) {
  const doc = decodeDocument(buffer)
  startFileDraft(doc)
  useEditorStore.setState({
    document: doc,
    history: [],
    historyIndex: -1,
    selection: { layerIds: [] },
    isDirty: recovered,
    filePath,
    cloudFileId: null,
    activeTabId: 'overview',
    tabViewports: {},
  })
  loadDocumentFonts(doc)
  return doc
}

async function openPSDAsDocument(file: File): Promise<void> {
  const buffer = await file.arrayBuffer()
  const title = file.name.replace(/\.[^.]+$/, '') || 'PSD Import'
  const doc = await importPSD(buffer, (warnings) => {
    const dirty = useEditorStore.getState().isDirty
    return window.confirm(
      [
        translateLabel('Open “{file}” as a converted copy?').replace('{file}', () => String(file.name)),
        ...warnings.map(translateLabel),
        translateLabel('ibisPaint vectors may be rasterized. Brush settings and replay history are unavailable.'),
        translateLabel(
          'Compare with your reference PNG before saving “{title}.crow”. The PSD stays unchanged.',
        ).replace('{title}', () => String(title)),
        ...(dirty ? [translateLabel('Continuing replaces your unsaved drawing. Cancel to save it first.')] : []),
      ].join('\n\n'),
    )
  })
  doc.metadata.title = title

  prepareDocumentReplacement()
  useEditorStore.setState({
    document: doc,
    history: [],
    historyIndex: -1,
    selection: { layerIds: [] },
    isDirty: true,
    filePath: null,
    cloudFileId: null,
    activeTabId: 'overview',
    tabViewports: {},
  })
  loadDocumentFonts(doc)
}

async function openSVGAsDocument(file: File): Promise<void> {
  const doc = await importSVGFile(file)
  const title = file.name.replace(/\.[^.]+$/, '') || 'SVG Import'
  doc.metadata.title = title

  prepareDocumentReplacement()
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
}

async function openAnimatedGIFAsDocument(fileName: string, buffer: ArrayBuffer): Promise<void> {
  const gif = decodeGIF(buffer)
  const title = fileName.replace(/\.[^.]+$/, '') || 'GIF'
  const artboardId = uuid()

  // Create one raster layer per frame
  const layers: RasterLayer[] = []
  const animFrames: AnimationFrame[] = []

  for (let i = 0; i < gif.frames.length; i++) {
    const frame = gif.frames[i]!
    const layerId = uuid()
    const chunkId = uuid()
    storeRasterData(chunkId, frame.imageData)

    layers.push({
      id: layerId,
      name: `Frame ${i + 1}`,
      type: 'raster',
      visible: i === 0, // only first frame visible initially
      locked: false,
      opacity: 1,
      blendMode: 'normal',
      transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
      effects: [],
      imageChunkId: chunkId,
      width: frame.imageData.width,
      height: frame.imageData.height,
    })

    // Each animation frame shows only its corresponding layer
    const layerVisibility: Record<string, boolean> = {}
    for (let j = 0; j < gif.frames.length; j++) {
      layerVisibility[layers[j]?.id ?? `pending-${j}`] = false
    }
    // Fix: we'll fill in IDs after all layers are created
    animFrames.push({
      id: uuid(),
      name: `Frame ${i + 1}`,
      duration: frame.delayMs,
      layerVisibility: {}, // filled below
    })
  }

  // Now fill in layerVisibility with actual layer IDs
  for (let i = 0; i < animFrames.length; i++) {
    const vis: Record<string, boolean> = {}
    for (let j = 0; j < layers.length; j++) {
      vis[layers[j]!.id] = j === i
    }
    animFrames[i]!.layerVisibility = vis
  }

  // Compute average FPS from frame delays
  const totalMs = gif.frames.reduce((sum, f) => sum + f.delayMs, 0)
  const avgDelayMs = totalMs / gif.frames.length
  const fps = Math.round(Math.min(60, Math.max(1, 1000 / avgDelayMs)))

  const timeline: AnimationTimeline = {
    frames: animFrames,
    fps,
    loop: gif.loopCount === 0 || gif.loopCount > 1,
    currentFrame: 0,
  }

  prepareDocumentReplacement()
  useEditorStore.setState({
    document: {
      id: uuid(),
      metadata: {
        title,
        author: '',
        created: new Date().toISOString(),
        modified: new Date().toISOString(),
        colorspace: 'srgb',
        width: gif.width,
        height: gif.height,
      },
      artboards: [
        {
          id: artboardId,
          name: 'Artboard 1',
          x: 0,
          y: 0,
          width: gif.width,
          height: gif.height,
          backgroundColor: '#ffffff',
          layers,
          animation: timeline,
        },
      ],
      assets: {
        gradients: [],
        patterns: [],
        colors: [],
      },
    },
    history: [],
    historyIndex: -1,
    selection: { layerIds: [] },
    isDirty: false,
    filePath: null,
    cloudFileId: null,
    activeTabId: 'overview',
    tabViewports: {},
  })
}

async function openImageAsDocument(file: File): Promise<void> {
  let profile: ICCProfile | undefined
  if (file.type === 'image/png' || /\.png$/i.test(file.name)) {
    const { extractICCFromPNG } = await import('@/io/icc-profile')
    profile = extractICCFromPNG(new Uint8Array(await file.arrayBuffer())) ?? undefined
  }
  const bitmap = await createImageBitmap(file, profile ? { colorSpaceConversion: 'none' } : undefined)
  const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
  const ctx = canvas.getContext('2d')!
  ctx.drawImage(bitmap, 0, 0)
  const imageData = ctx.getImageData(0, 0, bitmap.width, bitmap.height)
  bitmap.close()

  openPixels(file, imageData, profile)
}

function openPixels(file: File, imageData: ImageData, iccProfile?: ICCProfile, dpi?: number) {
  const chunkId = uuid()
  storeRasterData(chunkId, imageData)

  const title = file.name.replace(/\.[^.]+$/, '') || 'Image'
  const artboardId = uuid()

  const layer: RasterLayer = {
    id: uuid(),
    name: title,
    type: 'raster',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    imageChunkId: chunkId,
    width: imageData.width,
    height: imageData.height,
  }

  prepareDocumentReplacement()
  useEditorStore.setState({
    document: {
      id: uuid(),
      metadata: {
        title,
        author: '',
        created: new Date().toISOString(),
        modified: new Date().toISOString(),
        colorspace: 'srgb',
        iccProfile,
        dpi,
        width: imageData.width,
        height: imageData.height,
      },
      artboards: [
        {
          id: artboardId,
          name: 'Artboard 1',
          x: 0,
          y: 0,
          width: imageData.width,
          height: imageData.height,
          backgroundColor: '#ffffff',
          layers: [layer],
        },
      ],
      assets: {
        gradients: [],
        patterns: [],
        colors: [],
      },
    },
    history: [],
    historyIndex: -1,
    selection: { layerIds: [] },
    isDirty: false,
    filePath: null,
    cloudFileId: null,
    activeTabId: 'overview',
    tabViewports: {},
  })
}
