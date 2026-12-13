import { useEffect, useState } from 'react'
import { sampleHistory, useHistoryBrush } from '@/tools/history-brush'
import { viewportThumbnail } from '@/io/session-persist'
import { addToast } from '@/ui/toast'
import { getActiveArtboard, useEditorStore, type HistoryEntry as Entry } from '@/store/editor.store'
import { EmptyState } from '@/ui/empty-state'

const previews = new WeakMap<Entry, string>()

export function HistoryPanel() {
  const history = useEditorStore((s) => s.history)
  const historyIndex = useEditorStore((s) => s.historyIndex)
  const undo = useEditorStore((s) => s.undo)
  const redo = useEditorStore((s) => s.redo)

  const source = useHistoryBrush((s) => s.source)
  const [preview, setPreview] = useState(false)
  const [currentPreview, setCurrentPreview] = useState<string>()
  const selected = useEditorStore((s) => s.selection.layerIds[0])
  const layer = getActiveArtboard()?.layers.find((l) => l.id === selected)
  const entry = history[historyIndex]

  useEffect(() => {
    setCurrentPreview(undefined)
    if (!preview || !entry || previews.has(entry)) return
    const frame = requestAnimationFrame(() => {
      try {
        const image = viewportThumbnail()
        if (image) {
          previews.set(entry, image)
          setCurrentPreview(image)
        }
      } catch (error) {
        addToast(`Preview failed. ${String(error)}`, 'warning')
      }
    })
    return () => cancelAnimationFrame(frame)
  }, [entry, preview])

  function capture() {
    if (layer?.type !== 'raster') return
    const store = useEditorStore.getState()
    try {
      sampleHistory(store.document.id, layer.imageChunkId, entry?.description ?? 'Initial state')
      store.setActiveTool('brush')
    } catch (error) {
      addToast(String(error), 'error')
    }
  }

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        overflow: 'hidden',
        flex: 1,
      }}
    >
      <label>
        <input type="checkbox" checked={preview} onChange={(e) => setPreview(e.target.checked)} /> Capture previews
      </label>
      {source ? (
        <button onClick={() => useHistoryBrush.setState({ source: null })}>Stop history brush · {source.label}</button>
      ) : (
        <button
          disabled={layer?.type !== 'raster'}
          onClick={capture}
          title="Select a paint layer at the revision to sample. Return to a newer revision and brush on the same layer."
        >
          Sample for history brush
        </button>
      )}
      {source && (
        <small>
          {layer?.type === 'raster' && source.chunkId === layer.imageChunkId
            ? 'Jump to another revision, then paint to restore sampled pixels.'
            : 'Reselect the sampled paint layer to continue.'}
        </small>
      )}

      <div style={{ flex: 1, overflowY: 'auto', padding: 'var(--space-1)' }}>
        {/* Initial state entry */}
        <HistoryEntry
          label="Initial State"
          isActive={historyIndex === -1}
          isFuture={false}
          onClick={() => {
            // Undo all the way back
            while (useEditorStore.getState().historyIndex >= 0) {
              undo()
            }
          }}
        />

        {history.length === 0 && (
          <EmptyState
            message="No history"
            hint="Actions you perform will appear here. Use Ctrl+Z / Ctrl+Shift+Z to undo/redo."
            style={{ padding: '12px 16px' }}
          />
        )}
        {history.map((entry, i) => (
          <HistoryEntry
            key={i}
            label={entry.description}
            preview={preview ? (previews.get(entry) ?? (i === historyIndex ? currentPreview : undefined)) : undefined}
            isActive={i === historyIndex}
            isFuture={i > historyIndex}
            onClick={() => {
              const current = useEditorStore.getState().historyIndex
              if (i < current) {
                // Undo to reach this state
                for (let j = current; j > i; j--) undo()
              } else if (i > current) {
                // Redo to reach this state
                for (let j = current; j < i; j++) redo()
              }
            }}
          />
        ))}
      </div>
    </div>
  )
}

function HistoryEntry({
  label,
  preview,
  isActive,
  isFuture,
  onClick,
}: {
  label: string
  preview?: string
  isActive: boolean
  isFuture: boolean
  onClick: () => void
}) {
  return (
    <button
      onClick={onClick}
      onMouseEnter={(e) => {
        if (!isActive) (e.currentTarget as HTMLElement).style.background = 'var(--bg-hover)'
      }}
      onMouseLeave={(e) => {
        if (!isActive) (e.currentTarget as HTMLElement).style.background = 'transparent'
      }}
      style={{
        display: 'block',
        width: '100%',
        textAlign: 'left',
        background: isActive ? 'var(--accent)' : 'transparent',
        border: 'none',
        padding: '4px 8px',
        fontSize: 'var(--font-size-sm)',
        color: isActive ? '#fff' : isFuture ? 'var(--text-disabled)' : 'var(--text-primary)',
        cursor: 'pointer',
        opacity: isFuture ? 0.5 : 1,
        borderRadius: 'var(--radius-sm)',
        overflow: 'hidden',
        textOverflow: 'ellipsis',
        whiteSpace: 'nowrap',
      }}
    >
      {preview && <img alt="" src={preview} width={48} style={{ verticalAlign: 'middle', marginRight: 6 }} />}
      {label}
    </button>
  )
}
