import { useLabel } from '@/i18n'
import { useState } from 'react'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import { writeFileCopy } from '@/io/write-artwork'
import { addToast } from './toast'

const button: React.CSSProperties = {
  padding: '5px 7px',
  fontSize: 11,
  borderRadius: 5,
  border: '1px solid var(--border-subtle)',
  background: 'var(--bg-input)',
  color: 'var(--text-primary)',
  cursor: 'pointer',
}

export function CelTimeline() {
  const tr = useLabel()
  const board = useEditorStore(() => getActiveArtboard())
  const playing = useEditorStore((s) => s.animationPlaying)
  const playback = useEditorStore((s) => s.animationCurrentFrame)
  const readonly = useEditorStore((s) => s.readOnlyMode)
  const [saving, setSaving] = useState(false)
  const editor = useEditorStore.getState()
  if (!board || board.isInfinite || readonly) return null
  const id = board.id,
    tl = board.animation
  if (!tl)
    return (
      <button style={button} type="button" onClick={() => editor.initTimeline(id)}>
        {tr('Start frame animation')}
      </button>
    )
  const index = tl.currentFrame
  const frame = tl.frames[index]!
  const active = playing ? playback : index

  async function save() {
    setSaving(true)
    try {
      const { animatedPng } = await import('@/io/animation-png')
      const bytes = await animatedPng(board!)
      await writeFileCopy(bytes, board!.name + '.png', '.png')
    } catch (error) {
      if (!(error instanceof Error && error.name === 'AbortError'))
        addToast(tr('Animated PNG export failed.') + ' ' + String(error), 'error')
    } finally {
      setSaving(false)
    }
  }

  return (
    <section
      aria-label={tr('Animation cels')}
      style={{ padding: 6, display: 'grid', gap: 5, fontSize: 11, overflow: 'auto', flexShrink: 0, maxHeight: '70%' }}
    >
      <div style={{ display: 'flex', gap: 4, alignItems: 'center' }}>
        <strong style={{ flex: 1 }}>
          {tr('Cel {current} / {total}')
            .replace('{current}', String(active + 1))
            .replace('{total}', String(tl.frames.length))}
        </strong>
        <button
          type="button"
          style={button}
          onClick={() => (playing ? editor.stopAnimationPlayback() : editor.playAnimation(id))}
        >
          {tr(playing ? 'Stop cels' : 'Play cels')}
        </button>
      </div>
      <fieldset
        disabled={playing || saving}
        style={{ display: 'grid', gap: 5, minWidth: 0, padding: 0, margin: 0, border: 'none' }}
      >
        <div style={{ display: 'flex', gap: 4, overflowX: 'auto' }}>
          {tl.frames.map((cel, n) => (
            <button
              key={cel.id}
              type="button"
              aria-label={tr('Frame {number}').replace('{number}', String(n + 1))}
              aria-pressed={n === active}
              style={{
                ...button,
                background: n === active ? 'var(--accent)' : button.background,
                whiteSpace: 'nowrap',
              }}
              onClick={() => editor.goToFrame(id, n)}
            >
              {n + 1}
              {n > 0 && cel.celId && cel.celId === tl.frames[n - 1]!.celId ? ' ↔' : ''}
            </button>
          ))}
        </div>
        <div style={{ display: 'flex', gap: 4, flexWrap: 'wrap' }}>
          <button type="button" style={button} onClick={() => editor.addAnimationFrame(id, index)}>
            {tr('Blank')}
          </button>
          <button
            type="button"
            style={button}
            title={tr('Share this drawing with the next frame')}
            onClick={() => editor.holdAnimationFrame(id, index)}
          >
            {tr('Hold')}
          </button>
          <button
            type="button"
            style={button}
            title={tr('Copy this drawing into an independent cel')}
            onClick={() => editor.duplicateAnimationFrame(id, index)}
          >
            {tr('Duplicate cel')}
          </button>
          <button
            type="button"
            style={button}
            disabled={tl.frames.length === 1}
            onClick={() => editor.deleteAnimationFrame(id, index)}
          >
            {tr('Delete cel')}
          </button>
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 5, flexWrap: 'wrap' }}>
          <label>
            {tr('FPS')}{' '}
            <input
              type="number"
              style={{ ...button, width: 42 }}
              value={tl.fps}
              min={1}
              max={120}
              onChange={(e) =>
                editor.setAnimationFps(id, Math.min(120, Math.max(1, Math.round(Number(e.target.value)))))
              }
            />
          </label>
          <label>
            {tr('Duration (ms)')}{' '}
            <input
              type="number"
              style={{ ...button, width: 60 }}
              min={0}
              max={65535}
              placeholder={String(Math.round(1000 / tl.fps))}
              value={frame.duration || ''}
              onChange={(e) =>
                editor.setAnimationFrameDuration(
                  id,
                  index,
                  Math.min(65535, Math.max(0, Math.round(Number(e.target.value)))),
                )
              }
            />
          </label>
        </div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
          <label>
            <input type="checkbox" checked={tl.loop} onChange={(e) => editor.setAnimationLoop(id, e.target.checked)} />{' '}
            {tr('Loop')}
          </label>
          <label>
            <input type="checkbox" checked={!!tl.onionSkin} onChange={() => editor.toggleOnionSkin(id)} />{' '}
            {tr('Onion skin')}
          </label>
          <button type="button" style={button} onClick={save}>
            {tr(saving ? 'Exporting…' : 'Export animated PNG')}
          </button>
        </div>
      </fieldset>
    </section>
  )
}
