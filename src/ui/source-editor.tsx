import { workingProfile } from '@/io/rgb-profile'
import { editableSmartObject } from '@/layers/linked-sources'
import { translateLabel, useLabel } from '@/i18n'
import { useEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import {
  beginMeshWarp,
  cancelMeshWarp,
  commitMeshWarp,
  dragGridPoint,
  getMeshWarpGrid,
  meshPreview,
  resetMeshGrid,
} from '@/tools/mesh-warp'
import { encodeSource, imageDataToBase64, smartObjectSource, updateSmartObject } from '@/layers/smart-object'
import type { SmartObjectLayer, RasterLayer } from '@/types'
import { addToast } from '@/ui/toast'

type Editable = SmartObjectLayer | RasterLayer

export type ProjectFrame = HTMLIFrameElement & {
  sourceCommand?: (action: 'undo' | 'redo' | 'save' | 'zoom-in' | 'zoom-out' | 'zoom-fit') => void
  targetProfile: Uint8Array
  sourceProject: string
  sourceLinked: boolean
  applyProject: (buffer: ArrayBuffer, pixels: ImageData) => void
  cancelProject: () => void
  failProject: (reason: string) => void
}

// Keep the child's history, raster IDs and file shortcuts out of the parent drawing.
function editProject(layer: SmartObjectLayer, project: string) {
  const dialog = document.createElement('dialog')
  const title = translateLabel('Edit layered source')
  dialog.setAttribute('aria-label', title)
  dialog.style.cssText =
    'background:var(--bg-surface);border:1px solid var(--border-color);border-radius:12px;padding:0;width:96vw;height:94vh;overflow:hidden'
  const frame = document.createElement('iframe') as ProjectFrame
  frame.style.cssText = 'border:0;width:100%;height:100%;display:block'
  frame.title = title
  const parent = useEditorStore.getState().document.metadata
  frame.targetProfile = workingProfile(parent).data
  frame.sourceProject = project
  frame.sourceLinked = layer.sourceType === 'linked'
  frame.cancelProject = () => dialog.close()
  frame.failProject = (reason) => {
    if (!dialog.open) return
    dialog.close()
    addToast(translateLabel('Could not open the embedded project.') + ' ' + reason, 'error')
  }
  frame.applyProject = (buffer, pixels) => {
    const board = getActiveArtboard()
    const state = useEditorStore.getState()
    if (
      !dialog.open ||
      !board ||
      state.readOnlyMode ||
      state.document.metadata.colorspace !== parent.colorspace ||
      state.document.metadata.iccProfile !== parent.iccProfile ||
      editableSmartObject(board.layers, layer.id) !== layer
    )
      throw new Error(translateLabel('The drawing changed while editing the source.'))
    const next = updateSmartObject(layer, imageDataToBase64(pixels), pixels.width, pixels.height)
    state.updateLayer(board.id, layer.id, {
      ...next,
      embeddedData: { ...next.embeddedData!, project: encodeSource(new Uint8Array(buffer)) },
      sourceType: 'embedded',
      linkedPath: undefined,
      linkedHash: undefined,
    })
    dialog.close()
  }
  const url = new URL(location.href)
  url.search = '?embed=true&mode=source'
  url.hash = ''
  frame.src = url.href
  dialog.onclose = () => dialog.remove()
  dialog.append(frame)
  document.body.append(dialog)
  dialog.showModal()
}

export function editSource(layer: Editable, mesh = layer.type === 'raster') {
  if (layer.locked || useEditorStore.getState().readOnlyMode) return
  try {
    if (!mesh && layer.type === 'smart-object' && layer.embeddedData?.project)
      return editProject(layer, layer.embeddedData.project)
    const source = layer.type === 'smart-object' ? smartObjectSource(layer) : null
    if (layer.type === 'smart-object' && !source)
      throw new Error(translateLabel('The embedded source has no pixels. Relink the image first.'))
    const width = layer.type === 'raster' ? layer.width : layer.cachedWidth
    const height = layer.type === 'raster' ? layer.height : layer.cachedHeight
    if (mesh && !beginMeshWarp({ x: 0, y: 0, width, height }, source ?? undefined))
      throw new Error(translateLabel('Select an unlocked, visible image.'))
    const pixels = mesh ? meshPreview() : source!
    const dialog = document.createElement('dialog')
    dialog.setAttribute('aria-label', mesh ? translateLabel('Edit mesh') : translateLabel('Edit embedded pixels'))
    dialog.style.cssText =
      'background:var(--bg-surface);color:var(--text-primary);border:1px solid var(--border-color);border-radius:12px;max-width:92vw'
    document.body.append(dialog)
    const root = createRoot(dialog)
    dialog.onclose = () => {
      if (mesh) cancelMeshWarp()
      root.unmount()
      dialog.remove()
    }
    dialog.addEventListener('keydown', (e) => e.stopPropagation())
    root.render(<Editor mesh={mesh} layer={layer} initial={pixels} close={() => dialog.close()} />)
    dialog.showModal()
  } catch (error) {
    if (mesh) cancelMeshWarp()
    addToast(String(error), 'error')
  }
}

function Editor({
  mesh,
  layer,
  initial,
  close,
}: {
  mesh: boolean
  layer: Editable
  initial: ImageData
  close: () => void
}) {
  const tr = useLabel()
  const canvas = useRef<HTMLCanvasElement>(null)
  const drag = useRef<{ row: number; col: number } | null>(null)
  const [color, setColor] = useState('#1065d1')
  const [size, setSize] = useState(12)
  const [error, setError] = useState('')
  const pixels = useRef(initial)
  const scale = Math.min((innerWidth * 0.8) / initial.width, (innerHeight * 0.65) / initial.height)
  function draw() {
    const ctx = canvas.current!.getContext('2d')!
    ctx.putImageData(pixels.current, 0, 0)
    if (!mesh) return
    const { points, rows, cols } = getMeshWarpGrid()
    ctx.strokeStyle = '#197dff'
    ctx.lineWidth = 1.5 / scale
    ctx.fillStyle = 'white'
    for (let row = 0; row <= rows; row++) {
      for (let col = 0; col <= cols; col++) {
        const p = points[row]![col]!
        ctx.beginPath()
        if (row) ctx.moveTo(points[row - 1]![col]!.x, points[row - 1]![col]!.y)
        ctx.lineTo(p.x, p.y)
        if (col) ctx.lineTo(points[row]![col - 1]!.x, points[row]![col - 1]!.y)
        ctx.stroke()
        ctx.beginPath()
        ctx.arc(p.x, p.y, 5 / scale, 0, Math.PI * 2)
        ctx.fill()
        ctx.stroke()
      }
    }
  }
  useEffect(() => {
    draw()
  }, [])
  function position(e: React.PointerEvent<HTMLCanvasElement>) {
    const b = e.currentTarget.getBoundingClientRect()
    return { x: ((e.clientX - b.left) * initial.width) / b.width, y: ((e.clientY - b.top) * initial.height) / b.height }
  }
  function down(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!e.isPrimary) return
    const { x, y } = position(e)
    if (mesh) {
      let best = 22 / scale
      getMeshWarpGrid().points.forEach((line, row) =>
        line.forEach((p, col) => {
          const distance = Math.hypot(x - p.x, y - p.y)
          if (distance < best) {
            best = distance
            drag.current = { row, col }
          }
        }),
      )
      if (!drag.current) return
    } else {
      const ctx = e.currentTarget.getContext('2d')!
      ctx.lineWidth = size
      ctx.lineCap = 'round'
      ctx.strokeStyle = color
      ctx.fillStyle = color
      ctx.beginPath()
      ctx.arc(x, y, size / 2, 0, Math.PI * 2)
      ctx.fill()
      ctx.beginPath()
      ctx.moveTo(x, y)
    }
    e.currentTarget.setPointerCapture(e.pointerId)
  }
  function move(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return
    const { x, y } = position(e)
    if (mesh && drag.current) {
      dragGridPoint(drag.current.row, drag.current.col, x, y)
      draw()
    } else if (!mesh) {
      const ctx = e.currentTarget.getContext('2d')!
      ctx.lineTo(x, y)
      ctx.stroke()
    }
  }
  function preview() {
    try {
      pixels.current = meshPreview()
      setError('')
    } catch (error) {
      setError(String(error))
    }
    draw()
  }
  function release() {
    if (!drag.current) return
    drag.current = null
    preview()
  }
  function apply() {
    const board = getActiveArtboard()
    const store = useEditorStore.getState()
    if (
      !board ||
      store.readOnlyMode ||
      (layer.type === 'smart-object' && !mesh
        ? editableSmartObject(board.layers, layer.id) !== layer
        : !board.layers.includes(layer))
    )
      return setError(tr('Source changed. Reopen the editor.'))
    if (mesh) {
      if (!commitMeshWarp()) return setError(tr('Cannot apply this mesh.'))
    } else if (layer.type === 'smart-object') {
      const content = canvas.current!.getContext('2d')!.getImageData(0, 0, initial.width, initial.height)
      const next = updateSmartObject(layer, imageDataToBase64(content), initial.width, initial.height)
      store.updateLayer(board.id, layer.id, {
        ...next,
        sourceType: 'embedded',
        linkedPath: undefined,
        linkedHash: undefined,
      })
    }
    close()
  }
  return (
    <div style={{ display: 'grid', gap: 12 }}>
      <strong>
        {mesh ? tr('Edit mesh') : tr('Edit embedded pixels')} · {initial.width} × {initial.height}
      </strong>
      {mesh ? (
        <div>
          <span>{tr('Drag a handle to warp. Reset handles to')} </span>
          {(['mesh', 'perspective', 'arch'] as const).map((type) => (
            <button
              key={type}
              onClick={() => {
                resetMeshGrid(type)
                preview()
              }}
            >
              {type === 'arch' ? tr('Arch envelope') : type === 'perspective' ? tr('Perspective') : tr('Mesh')}
            </button>
          ))}
        </div>
      ) : (
        <div>
          <input
            aria-label={tr('Source brush color')}
            type="color"
            value={color}
            onChange={(e) => setColor(e.target.value)}
          />
          <input
            aria-label={tr('Source brush size')}
            type="range"
            min="1"
            max="100"
            value={size}
            onChange={(e) => setSize(Number(e.target.value))}
          />
          {size} px
          {layer.type === 'smart-object' &&
            layer.sourceType === 'linked' &&
            ' · ' + tr('Applying embeds an independent copy and removes the link.')}
        </div>
      )}
      <canvas
        ref={canvas}
        width={initial.width}
        height={initial.height}
        style={{
          width: initial.width * scale,
          height: initial.height * scale,
          touchAction: 'none',
          cursor: 'crosshair',
          background: '#999',
        }}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={release}
        onPointerCancel={release}
      />
      {error && <span role="alert">{error}</span>}
      <div style={{ display: 'flex', gap: 12, justifyContent: 'end' }}>
        <button onClick={close}>{tr('Cancel')}</button>
        <button disabled={!!error} onClick={apply}>
          {tr('Apply')}
        </button>
      </div>
    </div>
  )
}
