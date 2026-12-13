import { useMessages } from '@/i18n'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import type { Layer } from '@/types'

export function layerPath(layers: Layer[], selected: string, path: Layer[] = []): Layer[] {
  for (const layer of layers) {
    path.push(layer)
    if (layer.id === selected || (layer.type === 'group' && layerPath(layer.children, selected, path).length))
      return path
    path.pop()
  }
  return []
}

const crumb: React.CSSProperties = {
  padding: '3px 6px',
  maxWidth: 160,
  minWidth: 0,
  overflow: 'hidden',
  textOverflow: 'ellipsis',
  whiteSpace: 'nowrap',
  color: 'inherit',
  border: 0,
  cursor: 'pointer',
  borderRadius: 4,
  background: 'transparent',
  fontSize: 11,
}

export function BreadcrumbBar() {
  const t = useMessages()
  const boards = useEditorStore((s) => s.document.artboards)
  const ids = useEditorStore((s) => s.selection.layerIds)
  const select = useEditorStore((s) => s.selectLayer)
  const deselect = useEditorStore((s) => s.deselectAll)
  const active = useEditorStore((s) => s.activeTabId)
  let board = getActiveArtboard()
  let path: Layer[] = []
  if (ids.length === 1) {
    for (const candidate of boards) {
      path = layerPath(candidate.layers, ids[0]!)
      if (path.length) {
        board = candidate
        break
      }
    }
  }
  if (!board) return null
  const boardId = board.id
  const middle = path.length > 4 ? path.slice(1, -2) : []
  const visible = middle.length ? [path[0]!, ...path.slice(-2)] : path

  return (
    <nav
      aria-label={t.layerPath}
      style={{
        height: 26,
        flexShrink: 0,
        paddingInline: 6,
        display: 'flex',
        alignItems: 'center',
        color: 'var(--text-secondary)',
        background: 'var(--bg-surface)',
        borderBottom: '1px solid var(--border-subtle)',
      }}
    >
      <button
        className="cd-hoverable"
        type="button"
        title={board.name}
        style={crumb}
        onClick={() => {
          if (active !== boardId && boardId !== getActiveArtboard()?.id) useEditorStore.getState().switchTab(boardId)
          else deselect()
        }}
      >
        {board.name}
      </button>
      {ids.length > 1 && <span style={crumb}>› {t.multiple}</span>}
      {visible.map((layer, i) => (
        <span key={layer.id} style={{ display: 'contents' }}>
          {i === 1 && middle.length > 0 && (
            <>
              <span aria-hidden="true">›</span>
              <select
                aria-label={t.parents}
                style={{ ...crumb, flexShrink: 0, width: 42, background: 'var(--bg-input)' }}
                value=""
                onChange={(e) => select(e.target.value)}
              >
                <option value="" disabled>
                  …
                </option>
                {middle.map((parent) => (
                  <option value={parent.id} key={parent.id}>
                    {parent.name}
                  </option>
                ))}
              </select>
            </>
          )}
          <span aria-hidden="true">›</span>
          <button
            type="button"
            title={layer.name}
            className="cd-hoverable"
            style={{ ...crumb, color: i === visible.length - 1 ? 'var(--text-primary)' : 'inherit' }}
            aria-current={i === visible.length - 1 ? 'location' : undefined}
            onClick={() => select(layer.id)}
          >
            {layer.name}
          </button>
        </span>
      ))}
    </nav>
  )
}
