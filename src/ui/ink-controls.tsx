import { useLabel } from '@/i18n'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { activeInkLayer, changeInkStroke, createInkLayer, inkModes, selectedInkMark, useInkTool } from '@/tools/ink'
import type { Stroke } from '@/types'

const control = {
  background: 'var(--bg-input)',
  color: 'var(--text-primary)',
  border: '1px solid var(--border-color)',
  borderRadius: 4,
  height: 24,
  padding: '2px 4px',
  fontSize: 11,
}

export function InkControls() {
  const tr = useLabel()
  const board = useEditorStore((s) =>
    s.viewport.artboardId ? s.document.artboards.find((a) => a.id === s.viewport.artboardId) : getActiveArtboard(),
  )
  const selection = useEditorStore((s) => s.selection)
  const readOnly = useEditorStore((s) => s.readOnlyMode)
  const tool = useInkTool()
  if (!board || readOnly) return null
  const group = activeInkLayer(board, selection)
  const mark = group && selectedInkMark(group, selection)
  const groups = board.layers.filter((l) => l.type === 'group' && l.inkLayer)
  const editable = group && group.visible && !group.locked && !group.autoLayout
  return (
    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, whiteSpace: 'nowrap' }}>
      <button type="button" style={control} onClick={() => createInkLayer(board)}>
        {tr('New ink layer')}
      </button>
      {groups.length > 0 && (
        <select
          aria-label={tr('Ink layer')}
          style={{ ...control, maxWidth: 125 }}
          value={group?.id ?? ''}
          onChange={(e) => {
            const id = e.currentTarget.value
            useEditorStore.setState({ selection: { layerIds: id ? [id] : [] } })
            useInkTool.setState({ mode: 'draw' })
          }}
        >
          <option value="">{tr('Separate strokes')}</option>
          {groups.map((g) => (
            <option value={g.id} key={g.id}>
              {g.name}
            </option>
          ))}
        </select>
      )}
      {group && !editable && <span>{tr('Ink layer unavailable')}</span>}
      {editable && (
        <>
          <select
            aria-label={tr('Ink action')}
            style={control}
            value={tool.mode}
            onChange={(e) => useInkTool.setState({ mode: e.currentTarget.value as keyof typeof inkModes })}
          >
            {Object.entries(inkModes).map(([k, label]) => (
              <option value={k} key={k}>
                {tr(label)}
              </option>
            ))}
          </select>
          {tool.mode === 'draw' && (
            <>
              <select
                aria-label={tr('Ink pen')}
                style={control}
                value={tool.pen}
                onChange={(e) => useInkTool.setState({ pen: e.currentTarget.value as typeof tool.pen })}
              >
                <option value="round">{tr('Round')}</option>
                <option value="square">{tr('Square')}</option>
                <option value="taper">{tr('Tapered')}</option>
              </select>
              <label>
                {tr('Opacity')}{' '}
                <input
                  aria-label={tr('Ink opacity')}
                  style={{ ...control, width: 52 }}
                  type="number"
                  min={0}
                  max={100}
                  value={Math.round(tool.opacity * 100)}
                  onChange={(e) => {
                    if (e.currentTarget.validity.valid)
                      useInkTool.setState({ opacity: Number(e.currentTarget.value) / 100 })
                  }}
                />
                %
              </label>
            </>
          )}
          {tool.mode !== 'draw' && mark && <span>{mark.name}</span>}
          {tool.mode === 'pick' && mark && (
            <span key={mark.id} style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
              <input
                type="color"
                aria-label={tr('Selected ink color')}
                style={{ ...control, width: 32 }}
                value={mark.stroke.color}
                onChange={(e) => changeInkStroke(board, group, { color: e.currentTarget.value })}
              />
              <select
                aria-label={tr('Selected ink cap')}
                style={control}
                value={mark.stroke.linecap}
                onChange={(e) => changeInkStroke(board, group, { linecap: e.currentTarget.value as Stroke['linecap'] })}
              >
                <option value="round">{tr('Round')}</option>
                <option value="square">{tr('Square')}</option>
                <option value="butt">{tr('Flat')}</option>
              </select>
              {(['width', 'opacity'] as const).map((property) => {
                const opacity = property === 'opacity'
                const value = opacity ? Math.round(mark.stroke.opacity * 100) : mark.stroke.width
                return (
                  <label key={property}>
                    {tr(opacity ? 'Opacity' : 'Width')}{' '}
                    <input
                      key={value}
                      style={{ ...control, width: 54 }}
                      aria-label={tr(`Selected ink ${property}`)}
                      type="number"
                      min={opacity ? 0 : 0.1}
                      max={opacity ? 100 : 1000}
                      step={opacity ? 1 : 0.1}
                      required
                      defaultValue={value}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') e.currentTarget.blur()
                      }}
                      onBlur={(e) => {
                        if (!e.currentTarget.validity.valid) {
                          e.currentTarget.value = String(value)
                          return
                        }
                        const n = e.currentTarget.valueAsNumber
                        changeInkStroke(board, group, opacity ? { opacity: n / 100 } : { width: n })
                      }}
                    />
                    {opacity ? '%' : 'px'}
                  </label>
                )
              })}
            </span>
          )}
        </>
      )}
    </span>
  )
}
