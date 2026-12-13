import { useLabel } from '@/i18n'
import { useEditorStore } from '@/store/editor.store'
import { updateFrame } from '@/tools/comic-frame'
import type { Artboard, GroupLayer } from '@/types'

export function ComicControls({ board, group }: { board: Artboard; group: GroupLayer }) {
  const tr = useLabel()
  const dpi = useEditorStore((s) => s.document.metadata.dpi ?? 96)
  const frame = group.comicFrame!
  const panel = frame.kind === 'panel'
  const text = group.children.find((c) => c.comicRole === 'lettering')
  const tone = group.children.find((c) => c.comicRole === 'tone')
  const store = useEditorStore.getState()
  const row = { display: 'flex', gap: 6, justifyContent: 'space-between', alignItems: 'center', fontSize: 11 }
  return (
    <section style={{ display: 'grid', gap: 8, marginBottom: 12 }}>
      <strong>{panel ? tr('Comic panel') : tr('Speech balloon')}</strong>
      {(['width', 'height', 'gutter'] as const).map(
        (key) =>
          (panel || key !== 'gutter') && (
            <label style={row} key={key}>
              {key[0]!.toUpperCase() + key.slice(1)} (px)
              <input
                type="number"
                style={{ width: 84 }}
                value={frame[key]}
                min={key === 'gutter' ? 0 : 32}
                onChange={(e) => {
                  if (e.target.value)
                    store.updateLayer(board.id, group.id, updateFrame(group, { [key]: e.target.valueAsNumber }))
                }}
              />
            </label>
          ),
      )}
      <span style={{ fontSize: 11 }}>
        {((frame.width * 25.4) / dpi).toFixed(1)} × {((frame.height * 25.4) / dpi).toFixed(1)} {tr('mm at')} {dpi}{' '}
        {tr('dpi')}
      </span>
      {text?.type === 'text' && (
        <label style={{ fontSize: 11 }}>
          {tr('Lettering')}
          <textarea
            rows={3}
            value={text.text}
            style={{ display: 'block', width: '100%', resize: 'vertical' }}
            onChange={(e) => store.updateLayer(board.id, group.id, updateFrame(group, {}, e.target.value))}
          />
        </label>
      )}
      {tone?.type === 'fill' && (
        <>
          <label style={row}>
            {tr('Dot spacing (px)')}
            <input
              type="number"
              style={{ width: 84 }}
              min={2}
              max={128}
              value={(tone.patternScale ?? 1) * 16}
              onChange={(e) => {
                if (e.target.value)
                  store.updateLayer(board.id, tone.id, {
                    patternScale: Math.max(2, Math.min(128, e.target.valueAsNumber)) / 16,
                  })
              }}
            />
          </label>
          <label style={row}>
            {tr('Tone opacity')}
            <input
              type="range"
              min={0}
              max={1}
              step={0.05}
              value={tone.opacity}
              onChange={(e) => store.updateLayer(board.id, tone.id, { opacity: e.target.valueAsNumber })}
            />
          </label>
        </>
      )}
      {panel && board.layers.includes(group) && (
        <label style={{ fontSize: 11 }}>
          {tr('Clip artwork inside panel')}
          <select
            style={{ display: 'block', width: '100%' }}
            value=""
            onChange={(e) => store.moveLayerToGroup(board.id, e.target.value, group.id)}
          >
            <option value="" disabled>
              {tr('Move a layer inside…')}
            </option>
            {board.layers
              .filter((l) => l.id !== group.id)
              .map((l) => (
                <option value={l.id} key={l.id}>
                  {l.name}
                </option>
              ))}
          </select>
        </label>
      )}
    </section>
  )
}
