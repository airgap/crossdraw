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
} from '@/tools/mesh-warp'
import { imageDataToBase64, rasterizeSmartObject, updateSmartObject } from '@/layers/smart-object'
import type { SmartObjectLayer, RasterLayer } from '@/types'
import { addToast } from '@/ui/toast'

type Editable = SmartObjectLayer | RasterLayer

export function editSource(layer: Editable) {
  if (layer.locked || useEditorStore.getState().readOnlyMode) return
  const mesh = layer.type === 'raster'
  try {
    if (mesh && !beginMeshWarp({ x: 0, y: 0, width: layer.width, height: layer.height }))
      throw new Error('Select an unlocked paint layer.')
    const pixels = mesh ? meshPreview() : rasterizeSmartObject(layer)
    if (!pixels) throw new Error('The embedded source has no pixels. Relink the image first.')
    const dialog = document.createElement('dialog')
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
    root.render(<Editor layer={layer} initial={pixels} close={() => dialog.close()} />)
    dialog.showModal()
  } catch (error) {
    if (mesh) cancelMeshWarp()
    addToast(String(error), 'error')
  }
}

function Editor({ layer, initial, close }: { layer: Editable; initial: ImageData; close: () => void }) {
  const mesh = layer.type === 'raster'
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
  function release() {
    if (!drag.current) return
    drag.current = null
    pixels.current = meshPreview()
    draw()
  }
  function apply() {
    const board = getActiveArtboard()
    const store = useEditorStore.getState()
    if (!board?.layers.includes(layer) || store.readOnlyMode) return setError('Source changed. Reopen the editor.')
    if (mesh) {
      if (!commitMeshWarp()) return setError('Cannot apply this mesh.')
    } else {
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
        {mesh ? 'Edit mesh' : 'Edit embedded pixels'} · {initial.width} × {initial.height}
      </strong>
      {mesh ? (
        <span>Drag a handle. Release to preview the warp.</span>
      ) : (
        <div>
          <input
            aria-label="Source brush color"
            type="color"
            value={color}
            onChange={(e) => setColor(e.target.value)}
          />
          <input
            aria-label="Source brush size"
            type="range"
            min="1"
            max="100"
            value={size}
            onChange={(e) => setSize(Number(e.target.value))}
          />
          {size} px
          {layer.sourceType === 'linked' && ' · Applying embeds an independent copy and removes the link.'}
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
        <button onClick={close}>Cancel</button>
        <button onClick={apply}>Apply</button>
      </div>
    </div>
  )
}
