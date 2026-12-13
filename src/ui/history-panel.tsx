import { historyLabel } from '@/i18n/history'
import { useLabel } from '@/i18n'
import { useEffect, useReducer, useState } from 'react'
import { sampleHistory, useHistoryBrush } from '@/tools/history-brush'
import { viewportThumbnail } from '@/io/session-persist'
import { addToast } from '@/ui/toast'
import { getActiveArtboard, useEditorStore, type HistoryEntry as Entry } from '@/store/editor.store'
import { EmptyState } from '@/ui/empty-state'

const previews = new WeakMap<Entry, string>()

export function HistoryPanel() {
  const tr = useLabel()
  const history = useEditorStore((s) => s.history)
  const historyIndex = useEditorStore((s) => s.historyIndex)
  const undo = useEditorStore((s) => s.undo)
  const redo = useEditorStore((s) => s.redo)

  const source = useHistoryBrush((s) => s.source)
  const [preview, setPreview] = useState(false)
  const [, refreshPreviews] = useReducer((v: number) => v + 1, 0)
  const selected = useEditorStore((s) => s.selection.layerIds[0])
  const layer = getActiveArtboard()?.layers.find((l) => l.id === selected)
  const entry = history[historyIndex]

  useEffect(() => {
    if (!preview || !entry || previews.has(entry)) return
    // The viewport paints this revision in its own animation callback.
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        try {
          const image = viewportThumbnail()
          if (image) {
            previews.set(entry, image)
            refreshPreviews()
          }
        } catch (error) {
          addToast(`${tr('Preview failed.')} ${String(error)}`, 'warning')
        }
      })
    })
    return () => cancelAnimationFrame(frame)
  }, [entry, preview, tr])

  function capture() {
    if (layer?.type !== 'raster') return
    const store = useEditorStore.getState()
    try {
      sampleHistory(store.document.id, layer.imageChunkId, entry?.description ?? 'Initial state')
      store.setActiveTool('brush')
    } catch (error) {
      addToast(error instanceof Error ? tr(error.message) : String(error), 'error')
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
        <input type="checkbox" checked={preview} onChange={(e) => setPreview(e.target.checked)} />{' '}
        {tr('Capture previews')}
      </label>
      {source ? (
        <button onClick={() => useHistoryBrush.setState({ source: null })}>
          {tr('Stop history brush')} · {historyLabel(source.label, tr)}
        </button>
      ) : (
        <button
          disabled={layer?.type !== 'raster'}
          onClick={capture}
          title={tr(
            'Select a paint layer at the revision to sample. Return to a newer revision and brush on the same layer.',
          )}
        >
          {tr('Sample for history brush')}
        </button>
      )}
      {source && (
        <small>
          {layer?.type === 'raster' && source.chunkId === layer.imageChunkId
            ? tr('Jump to another revision, then paint to restore sampled pixels.')
            : tr('Reselect the sampled paint layer to continue.')}
        </small>
      )}

      <div style={{ flex: 1, overflowY: 'auto', padding: 'var(--space-1)' }}>
        {/* Initial state entry */}
        <HistoryEntry
          label={tr('Initial State')}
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
            message={tr('No history')}
            hint={tr('Actions you perform will appear here. Use Ctrl+Z / Ctrl+Shift+Z to undo/redo.')}
            style={{ padding: '12px 16px' }}
          />
        )}
        {history.map((entry, i) => (
          <HistoryEntry
            key={i}
            label={historyLabel(entry.description, tr)}
            preview={preview ? previews.get(entry) : undefined}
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
