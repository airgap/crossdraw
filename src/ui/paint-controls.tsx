import { useLabel } from '@/i18n'
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { maskPaintArea, usePaintFill } from '@/tools/paint-fill'
import { selectPaintArea, transformPaintArea, usePaintSelection } from '@/tools/paint-region'

const control = {
  background: 'var(--bg-input)',
  color: 'var(--text-primary)',
  border: '1px solid var(--border-color)',
  borderRadius: 4,
  padding: '2px 4px',
  height: 24,
  fontSize: 11,
}

const useReference = create<{ documentId: string; file: File | null }>(() => ({ documentId: '', file: null }))

export function PaintReference() {
  const tr = useLabel()
  const { documentId, file } = useReference()
  const current = useEditorStore((s) => s.document.id)
  const [url, setUrl] = useState('')
  const [left, setLeft] = useState(false)
  useEffect(() => {
    if (!file) return
    const src = URL.createObjectURL(file)
    setUrl(src)
    return () => URL.revokeObjectURL(src)
  }, [file])
  if (!file || documentId !== current || !url) return null
  return (
    <aside
      style={{
        position: 'absolute',
        top: 20,
        left: left ? 20 : undefined,
        right: left ? undefined : 20,
        padding: 4,
        background: 'var(--bg-surface)',
        borderRadius: 6,
        maxWidth: '30%',
      }}
    >
      <button type="button" style={control} onClick={() => setLeft(!left)}>
        {tr('Switch side')}
      </button>
      <button type="button" style={control} onClick={() => useReference.setState({ file: null })}>
        {tr('Close reference')}
      </button>
      <img alt={tr('Painting reference')} src={url} style={{ display: 'block', maxWidth: '100%', maxHeight: '35vh' }} />
    </aside>
  )
}

export function PaintControls({ fill = false }: { fill?: boolean }) {
  const tr = useLabel()
  const board = useEditorStore(() => getActiveArtboard())
  const selected = useEditorStore((s) => s.selection.layerIds[0])
  const readOnly = useEditorStore((s) => s.readOnlyMode)
  const settings = usePaintFill()
  const area = usePaintSelection()
  if (!board || readOnly) return null
  const layer = board.layers.find((l) => l.id === selected)
  const hasArea = area.boardId === board.id && area.mask
  return (
    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5, whiteSpace: 'nowrap' }}>
      {fill && (
        <>
          <select
            aria-label={tr('Fill mode')}
            value={settings.mode}
            style={control}
            onChange={(e) => usePaintFill.setState({ mode: e.currentTarget.value as typeof settings.mode })}
          >
            <option value="object">{tr('Vector fill')}</option>
            <option value="bucket">{tr('Fill flats')}</option>
            <option value="lasso">{tr('Lasso fill')}</option>
            <option value="select">{tr('Lasso selection')}</option>
          </select>
          {settings.mode === 'bucket' && (
            <>
              <select
                style={{ ...control, maxWidth: 125 }}
                aria-label={tr('Fill reference')}
                value={settings.reference}
                onChange={(e) => usePaintFill.setState({ reference: e.currentTarget.value })}
              >
                <option value="">{tr('Visible layers')}</option>
                {board.layers
                  .filter((l) => l.visible)
                  .map((l) => (
                    <option key={l.id} value={l.id}>
                      {l.name}
                    </option>
                  ))}
              </select>
              {(['tolerance', 'gap', 'expand'] as const).map((k) => (
                <label key={k}>
                  {tr(k === 'gap' ? 'Close gap' : k === 'expand' ? 'Expand' : 'Tolerance')}{' '}
                  <input
                    type="number"
                    style={{ ...control, width: 48 }}
                    min={0}
                    max={k === 'tolerance' ? 255 : 12}
                    value={settings[k]}
                    onChange={(e) => {
                      if (e.currentTarget.validity.valid) usePaintFill.setState({ [k]: Number(e.currentTarget.value) })
                    }}
                  />
                </label>
              ))}
            </>
          )}
          {(settings.mode === 'bucket' || settings.mode === 'lasso') && (
            <label>
              <input
                type="checkbox"
                checked={settings.separate}
                onChange={(e) => usePaintFill.setState({ separate: e.currentTarget.checked })}
              />
              {tr('New layer')}
            </label>
          )}
        </>
      )}
      {layer?.type === 'raster' && !layer.locked && (
        <>
          <label>
            <input
              type="checkbox"
              checked={!!layer.alphaLock}
              onChange={(e) =>
                useEditorStore.getState().updateLayer(board.id, layer.id, { alphaLock: e.currentTarget.checked })
              }
            />
            {tr('Lock alpha')}
          </label>
          <label>
            <input
              type="checkbox"
              checked={!!layer.clipToBelow}
              disabled={board.layers[0] === layer && !layer.clipToBelow}
              onChange={(e) =>
                useEditorStore.getState().updateLayer(board.id, layer.id, { clipToBelow: e.currentTarget.checked })
              }
            />
            {tr('Clip below')}
          </label>
          {layer.mask ? (
            <button
              style={control}
              onClick={() =>
                useEditorStore
                  .getState()
                  .updateLayer(board.id, layer.id, { mask: undefined, maskDefault: undefined, maskType: undefined })
              }
            >
              {tr('Remove mask')}
            </button>
          ) : (
            hasArea && (
              <button style={control} onClick={() => maskPaintArea(board, layer)}>
                {tr('Mask selection')}
              </button>
            )
          )}
        </>
      )}
      {hasArea && (
        <>
          {(
            [
              ['←', -1, 0, 1],
              ['↑', 0, -1, 1],
              ['↓', 0, 1, 1],
              ['→', 1, 0, 1],
              ['−', 0, 0, 1 / 1.1],
              ['+', 0, 0, 1.1],
            ] as const
          ).map(([label, x, y, s]) => (
            <button
              key={label}
              style={control}
              aria-label={`${tr('Transform selection')} ${label}`}
              onClick={() => transformPaintArea(x, y, s)}
            >
              {label}
            </button>
          ))}
          <button style={control} onClick={() => selectPaintArea(board.id, board.width, board.height, [])}>
            {tr('Deselect pixels')}
          </button>
        </>
      )}
      <label
        style={{ ...control, cursor: 'pointer' }}
        title={tr('Show a local image while painting. Excluded from saved artwork.')}
      >
        {tr('Reference image')}
        <input
          hidden
          type="file"
          accept="image/png,image/jpeg,image/webp"
          onChange={(e) => {
            const file = e.currentTarget.files?.[0]
            if (file) useReference.setState({ documentId: useEditorStore.getState().document.id, file })
            e.currentTarget.value = ''
          }}
        />
      </label>
    </span>
  )
}
