import { useLabel } from '@/i18n'
import { useState } from 'react'
import { findLayerDeep, getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { getBrushSettings, setBrushSettings } from '@/tools/brush'
import { getEraserSettings, setEraserSettings } from '@/tools/eraser'
import { useInkTool } from '@/tools/ink'
import { getPenDefaults, setPenDefaults, setPrimaryColor } from '@/ui/tool-options-state'
import { usePaintOptions, refreshPaintOptions } from '@/ui/paint-options'
import { usePanelLayoutStore } from './panel-layout-store'

const button: React.CSSProperties = {
  background: 'var(--bg-input)',
  border: '1px solid var(--border-subtle)',
  borderRadius: 6,
  padding: 4,
  fontSize: 11,
  color: 'inherit',
  cursor: 'pointer',
}

export function DrawingRail({ touch, hidden, toggle }: { touch: boolean; hidden: boolean; toggle: () => void }) {
  const tr = useLabel()
  const [right, setRight] = useState(() => localStorage.getItem('crossdraw:rail-side') === 'right')
  const [lastTool, setLastTool] = useState<'brush' | 'pencil'>('brush')
  const [editing, setEditing] = useState<'Size' | 'Opacity' | null>(null)
  const tool = useEditorStore((s) => s.activeTool)
  const canUndo = useEditorStore((s) => s.canUndo() && !s.readOnlyMode)
  const canRedo = useEditorStore((s) => s.canRedo() && !s.readOnlyMode)
  const type = useEditorStore((s) => {
    const board = getActiveArtboard()
    const ids = s.selection.layerIds
    if (ids.length > 1) return 'Multiple'
    if (!board || !ids.length) return 'No layer'
    const layer = findLayerDeep(board.layers, ids[0]!)
    if (!layer) return 'No layer'
    return layer.type === 'group' && layer.inkLayer ? 'Ink' : layer.type
  })
  const ink = useInkTool()
  usePaintOptions()
  const erasing = tool === 'eraser' || (type === 'Ink' && tool === 'pencil' && ink.mode === 'erase')
  const brush = tool === 'eraser' ? getEraserSettings() : getBrushSettings()
  const pen = getPenDefaults()
  const pencil = tool === 'pencil'
  const size = pencil ? pen.strokeWidth : brush.size
  const opacity = Math.round((pencil ? ink.opacity : brush.opacity) * 100)
  const setTool = useEditorStore.getState().setActiveTool
  const style = { ...button, minHeight: touch ? 39 : 26 }
  const panels = (
    <button type="button" style={style} onClick={toggle} aria-label={tr(hidden ? 'Show panels' : 'Hide panels')}>
      {touch ? tr(hidden ? 'Show' : 'Hide') : tr(hidden ? 'Show panels' : 'Hide panels')}
    </button>
  )
  const layer = (
    <span
      title={tr('Active layer')}
      style={{ textTransform: 'capitalize', fontSize: 11, overflowWrap: 'anywhere', textAlign: 'center' }}
    >
      {tr(type)}
    </span>
  )
  const dock = usePanelLayoutStore((s) => s.dockDrawingPanels)
  if (!touch)
    return (
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 6,
          position: 'absolute',
          right: 8,
          bottom: 8,
          padding: 3,
          background: 'var(--bg-surface)',
          color: 'var(--text-secondary)',
          borderRadius: 6,
        }}
      >
        {layer}
        <button
          type="button"
          style={style}
          onClick={() => {
            dock()
            if (hidden) toggle()
          }}
        >
          {tr('Dock drawing panels')}
        </button>
        {panels}
      </div>
    )

  function toggleErase() {
    setEditing(null)
    if (type === 'Ink') {
      useInkTool.setState({ mode: erasing ? 'draw' : 'erase' })
      setTool('pencil')
    } else if (tool === 'eraser') setTool(lastTool)
    else {
      setLastTool(pencil ? 'pencil' : 'brush')
      setTool('eraser')
    }
  }

  function change(value: number) {
    if (pencil) {
      if (editing === 'Size') setPenDefaults({ strokeWidth: value })
      else useInkTool.setState({ opacity: value / 100 })
    } else {
      const patch = editing === 'Size' ? { size: value } : { opacity: value / 100 }
      if (tool === 'eraser') setEraserSettings(patch)
      else setBrushSettings(patch)
    }
    refreshPaintOptions()
  }

  const painting = tool === 'brush' || tool === 'eraser' || pencil
  const opacityAvailable = painting && (!pencil || type === 'Ink')
  return (
    <div
      role="group"
      aria-label={tr('Drawing controls')}
      style={{
        position: 'absolute',
        top: '50%',
        transform: 'translateY(-50%)',
        [right ? 'right' : 'left']: 6,
        maxHeight: '96%',
        width: 62,
        background: 'var(--bg-surface)',
        border: '1px solid var(--border-subtle)',
        boxShadow: '0 2px 8px #0002',
        borderRadius: 10,
        color: 'var(--text-primary)',
      }}
    >
      <div style={{ display: 'grid', gap: 4, padding: 4, overflowY: 'auto', maxHeight: '88dvh' }}>
        {layer}
        {painting && (
          <>
            <button
              type="button"
              style={style}
              aria-expanded={editing === 'Size'}
              onClick={() => setEditing(editing === 'Size' ? null : 'Size')}
            >
              {tr('Size')}
              <br />
              {size} px
            </button>
            {opacityAvailable && (
              <button
                type="button"
                style={style}
                aria-expanded={editing === 'Opacity'}
                onClick={() => setEditing(editing === 'Opacity' ? null : 'Opacity')}
              >
                {tr('Opacity')}
                <br />
                {opacity}%
              </button>
            )}
            {!erasing && (
              <input
                type="color"
                aria-label={tr('Drawing color')}
                value={pencil ? pen.strokeColor : brush.color}
                style={{ ...style, width: '100%' }}
                onChange={(e) => {
                  setPrimaryColor(e.target.value, getBrushSettings().opacity)
                  refreshPaintOptions()
                }}
              />
            )}
          </>
        )}
        {(type === 'Ink' || type === 'raster' || erasing) && (
          <button
            type="button"
            style={{ ...style, background: erasing ? 'var(--accent)' : style.background }}
            onClick={toggleErase}
            aria-pressed={erasing}
          >
            {tr(erasing ? 'Draw' : 'Erase')}
          </button>
        )}
        <button type="button" style={style} disabled={!canUndo} onClick={useEditorStore.getState().undo}>
          {tr('Undo')}
        </button>
        <button type="button" style={style} disabled={!canRedo} onClick={useEditorStore.getState().redo}>
          {tr('Redo')}
        </button>
        {panels}
        <button
          type="button"
          style={style}
          aria-label={tr('Switch rail side')}
          onClick={() => {
            localStorage.setItem('crossdraw:rail-side', right ? 'left' : 'right')
            setRight(!right)
          }}
        >
          {tr(right ? '← Left' : 'Right →')}
        </button>
      </div>
      {painting && editing && (editing === 'Size' || opacityAvailable) && (
        <div
          style={{
            position: 'absolute',
            [right ? 'right' : 'left']: 64,
            top: 28,
            background: 'var(--bg-surface)',
            padding: 6,
            borderRadius: 8,
            display: 'grid',
            gap: 4,
          }}
        >
          <input
            type="range"
            aria-label={tr('Rail ' + editing)}
            style={{ width: 38, height: 170, writingMode: 'vertical-lr', direction: 'rtl', touchAction: 'none' }}
            min={editing === 'Size' && pencil ? 0.5 : 1}
            max={editing === 'Size' ? (pencil ? 50 : 200) : 100}
            step={editing === 'Size' && pencil ? 0.5 : 1}
            value={editing === 'Size' ? size : opacity}
            onChange={(e) => change(e.target.valueAsNumber)}
          />
          <button type="button" style={style} onClick={() => setEditing(null)}>
            {tr('Done')}
          </button>
        </div>
      )}
    </div>
  )
}
