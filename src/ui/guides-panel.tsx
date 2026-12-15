import { useLabel } from '@/i18n'
import { useState } from 'react'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'

export function GuidesPanel() {
  const tr = useLabel()
  const document = useEditorStore((s) => s.document)
  const activeArtboardId = useEditorStore((s) => s.viewport.artboardId ?? getActiveArtboard()?.id)
  const addGuide = useEditorStore((s) => s.addGuide)
  const removeGuide = useEditorStore((s) => s.removeGuide)
  const updateGuide = useEditorStore((s) => s.updateGuide)
  const clearGuides = useEditorStore((s) => s.clearGuides)

  const [hInput, setHInput] = useState('')
  const [vInput, setVInput] = useState('')
  const [editingGuide, setEditingGuide] = useState<{
    axis: 'horizontal' | 'vertical'
    index: number
    values: number[]
    artboardId: string
  } | null>(null)

  const artboard = document.artboards.find((a) => a.id === activeArtboardId)

  // An index can identify a different guide after undo, deletion or a tab switch.
  if (
    editingGuide &&
    (editingGuide.artboardId !== activeArtboardId || artboard?.guides?.[editingGuide.axis] !== editingGuide.values)
  ) {
    setEditingGuide(null)
  }
  if (!artboard) {
    return (
      <div
        style={{
          padding: '16px 8px',
          textAlign: 'center',
          fontSize: 'var(--font-size-sm, 12px)',
          color: 'var(--text-tertiary)',
        }}
      >
        {tr('No artboard selected')}
      </div>
    )
  }

  const artboardId = artboard.id
  const guides = artboard.guides ?? { horizontal: [], vertical: [] }
  const totalGuides = guides.horizontal.length + guides.vertical.length

  function handleAddGuide(axis: 'horizontal' | 'vertical') {
    const input = axis === 'horizontal' ? hInput : vInput
    const value = parseFloat(input)
    if (!Number.isFinite(value) || !activeArtboardId) return
    addGuide(activeArtboardId, axis, value)
    if (axis === 'horizontal') setHInput('')
    else setVInput('')
  }

  function handleAddCenterGuide(axis: 'horizontal' | 'vertical') {
    if (!activeArtboardId || !artboard) return
    const center = axis === 'horizontal' ? artboard.height / 2 : artboard.width / 2
    addGuide(activeArtboardId, axis, center)
  }

  function handleFinishEdit(e: React.FocusEvent<HTMLInputElement>) {
    setEditingGuide(null)
    const value = e.currentTarget.valueAsNumber
    if (!editingGuide || !Number.isFinite(value)) return
    const { artboardId, axis, index, values } = editingGuide
    const state = useEditorStore.getState()
    if ((state.viewport.artboardId ?? getActiveArtboard()?.id) !== artboardId) return
    const current = state.document.artboards.find((a) => a.id === artboardId)
    if (current?.guides?.[axis] === values) updateGuide(artboardId, axis, index, value)
  }

  function handleEditKeyDown(e: React.KeyboardEvent<HTMLInputElement>) {
    if (e.key !== 'Enter' && e.key !== 'Escape') return
    e.preventDefault()
    e.stopPropagation()
    if (e.key === 'Escape') e.currentTarget.value = ''
    e.currentTarget.blur()
  }

  const sectionHeaderStyle: React.CSSProperties = {
    fontSize: 10,
    color: 'var(--text-tertiary)',
    marginBottom: 4,
    textTransform: 'uppercase',
    letterSpacing: '0.5px',
  }

  const inputStyle: React.CSSProperties = {
    flex: 1,
    minWidth: 0,
    padding: '4px 6px',
    border: '1px solid var(--border-subtle)',
    borderRadius: 'var(--radius-sm, 4px)',
    background: 'var(--bg-surface)',
    color: 'var(--text-primary)',
    fontSize: 'var(--font-size-sm, 12px)',
    outline: 'none',
  }

  const smallBtnStyle: React.CSSProperties = {
    padding: '4px 8px',
    border: '1px solid var(--border-subtle)',
    borderRadius: 'var(--radius-sm, 4px)',
    background: 'transparent',
    color: 'var(--text-secondary)',
    cursor: 'pointer',
    fontSize: 11,
    flexShrink: 0,
  }

  const accentBtnStyle: React.CSSProperties = {
    ...smallBtnStyle,
    background: 'var(--accent)',
    color: '#fff',
    border: 'none',
  }

  const deleteBtnStyle: React.CSSProperties = {
    padding: '2px 6px',
    border: '1px solid var(--border-subtle)',
    borderRadius: 'var(--radius-sm, 4px)',
    background: 'transparent',
    color: 'var(--text-secondary)',
    cursor: 'pointer',
    fontSize: 11,
    flexShrink: 0,
  }

  function renderGuideList(axis: 'horizontal' | 'vertical', values: number[]) {
    if (values.length === 0) {
      return (
        <div
          style={{
            fontSize: 'var(--font-size-sm, 12px)',
            color: 'var(--text-tertiary)',
            padding: '4px 0',
            fontStyle: 'italic',
          }}
        >
          {tr(axis === 'horizontal' ? 'No horizontal guides' : 'No vertical guides')}
        </div>
      )
    }

    return values.map((val, index) => {
      const isEditing = editingGuide !== null && editingGuide.axis === axis && editingGuide.index === index

      return (
        <div
          key={`${axis}-${index}`}
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 4,
            padding: '3px 4px',
            borderRadius: 'var(--radius-sm, 4px)',
          }}
          onMouseEnter={(e) => {
            ;(e.currentTarget as HTMLElement).style.background = 'var(--bg-hover)'
          }}
          onMouseLeave={(e) => {
            ;(e.currentTarget as HTMLElement).style.background = 'transparent'
          }}
        >
          {isEditing ? (
            <input
              autoFocus
              type="number"
              defaultValue={val}
              onBlur={handleFinishEdit}
              onKeyDown={handleEditKeyDown}
              style={{
                ...inputStyle,
                width: 80,
                flex: 'none',
              }}
            />
          ) : (
            <span
              onClick={() => setEditingGuide({ axis, index, values, artboardId })}
              title={tr('Click to edit position')}
              style={{
                flex: 1,
                fontSize: 'var(--font-size-sm, 12px)',
                color: 'var(--text-primary)',
                cursor: 'text',
                fontFamily: 'monospace',
              }}
            >
              {val}px
            </span>
          )}

          <button
            onClick={() => {
              if (activeArtboardId) removeGuide(activeArtboardId, axis, index)
            }}
            title={tr('Remove guide')}
            style={deleteBtnStyle}
          >
            &times;
          </button>
        </div>
      )
    })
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
      <div style={{ flex: 1, overflowY: 'auto', padding: 'var(--space-2, 8px)' }}>
        {/* Artboard info */}
        <div
          style={{
            fontSize: 10,
            color: 'var(--text-tertiary)',
            marginBottom: 8,
            textAlign: 'center',
          }}
        >
          {artboard.name} ({artboard.width} &times; {artboard.height})
        </div>

        {/* Horizontal Guides */}
        <div style={{ marginBottom: 12 }}>
          <div style={sectionHeaderStyle}>{tr('Horizontal Guides')}</div>

          {renderGuideList('horizontal', guides.horizontal)}

          <div style={{ display: 'flex', gap: 4, marginTop: 6 }}>
            <input
              type="number"
              placeholder={tr('Y position')}
              value={hInput}
              onChange={(e) => setHInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') handleAddGuide('horizontal')
              }}
              style={inputStyle}
            />
            <button
              onClick={() => handleAddGuide('horizontal')}
              style={accentBtnStyle}
              title={tr('Add horizontal guide')}
            >
              {tr('Add')}
            </button>
          </div>

          <button
            onClick={() => handleAddCenterGuide('horizontal')}
            style={{ ...smallBtnStyle, width: '100%', marginTop: 4, textAlign: 'center' }}
            title={`${tr('Add guide at')} Y=${artboard.height / 2}`}
          >
            {tr('Add at Center (Y=')}
            {artboard.height / 2})
          </button>
        </div>

        {/* Vertical Guides */}
        <div style={{ marginBottom: 12 }}>
          <div style={sectionHeaderStyle}>{tr('Vertical Guides')}</div>

          {renderGuideList('vertical', guides.vertical)}

          <div style={{ display: 'flex', gap: 4, marginTop: 6 }}>
            <input
              type="number"
              placeholder={tr('X position')}
              value={vInput}
              onChange={(e) => setVInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') handleAddGuide('vertical')
              }}
              style={inputStyle}
            />
            <button onClick={() => handleAddGuide('vertical')} style={accentBtnStyle} title={tr('Add vertical guide')}>
              {tr('Add')}
            </button>
          </div>

          <button
            onClick={() => handleAddCenterGuide('vertical')}
            style={{ ...smallBtnStyle, width: '100%', marginTop: 4, textAlign: 'center' }}
            title={`${tr('Add guide at')} X=${artboard.width / 2}`}
          >
            {tr('Add at Center (X=')}
            {artboard.width / 2})
          </button>
        </div>

        {/* Clear All */}
        {totalGuides > 0 && (
          <button
            onClick={() => {
              if (activeArtboardId) clearGuides(activeArtboardId)
            }}
            style={{
              width: '100%',
              padding: '6px 12px',
              border: '1px solid var(--border-subtle)',
              borderRadius: 'var(--radius-sm, 4px)',
              background: 'transparent',
              color: 'var(--text-secondary)',
              cursor: 'pointer',
              fontSize: 'var(--font-size-sm, 12px)',
            }}
            title={tr('Remove all guides from this artboard')}
          >
            {tr('Clear All Guides (')}
            {totalGuides})
          </button>
        )}
      </div>
    </div>
  )
}
