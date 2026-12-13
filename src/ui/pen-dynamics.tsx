import { Capacitor } from '@capacitor/core'
import { writeFileCopy } from '@/io/write-artwork'
import { addToast } from '@/ui/toast'
import { useLabel } from '@/i18n'
import { useLayoutEffect, useRef, useState } from 'react'
import { useEditorStore } from '@/store/editor.store'
import {
  applyPressure,
  calibratedPressure,
  getPressureMapping,
  loadDynamics,
  resetPressureMapping,
  saveDynamics,
  setPressureMapping,
  type PressureMapping,
} from '@/tools/pressure'
import { readPenTrace, startPenTrace, stopPenTrace, usePenTraceStatus } from '@/tools/pen-trace'
import { dynamicsProfile, usePaintOptions } from './paint-options'

const button: React.CSSProperties = {
  borderRadius: 5,
  border: '1px solid var(--border-color)',
  color: 'var(--text-primary)',
  background: 'var(--bg-input)',
  padding: '5px 9px',
  cursor: 'pointer',
}

function TraceControls() {
  const tr = useLabel()
  const [trace, setTrace] = useState(readPenTrace)

  const status = usePenTraceStatus()
  useLayoutEffect(() => setTrace(readPenTrace()), [status])

  async function download() {
    const blob = new Blob([JSON.stringify(readPenTrace())], { type: 'application/json' })
    if (Capacitor.getPlatform() === 'android') {
      try {
        await writeFileCopy(await blob.arrayBuffer(), 'pen-trace.json', '.json')
      } catch (error) {
        addToast(tr('Could not save the pen trace.') + ' ' + String(error), 'error')
      }
      return
    }
    const link = document.createElement('a')
    link.href = URL.createObjectURL(blob)
    link.download = 'pen-trace.json'
    link.click()
    setTimeout(() => URL.revokeObjectURL(link.href), 1000)
  }

  return (
    <details onToggle={() => setTrace(readPenTrace())}>
      <summary style={{ cursor: 'pointer' }}>{tr('Pen diagnostics')}</summary>
      <p>
        {tr(
          'Record up to 10,000 pen samples locally. Draw on the canvas, then return here to stop. Timing measures arrival to the next animation callback. Measuring screen latency requires a camera.',
        )}
      </p>
      <p>
        {trace.samples.length} {tr('samples')} · {trace.frames.length} {tr('frames')} · p95{' '}
        {trace.p95ArrivalToAnimationFrameMs?.toFixed(2) ?? '—'} ms
      </p>
      {status.android && (
        <p>
          {tr('Android pen samples')} {status.android.penSamples} · {tr('Hover')} {status.android.hoverSamples} ·{' '}
          {tr('Barrel')} {status.android.primaryButtonSamples}/{status.android.secondaryButtonSamples} · {tr('Eraser')}{' '}
          {status.android.eraserSamples}
        </p>
      )}
      <button
        type="button"
        style={button}
        disabled={status.pending}
        onClick={status.recording ? stopPenTrace : startPenTrace}
      >
        {tr(status.recording ? 'Stop recording' : 'Record new trace')}
      </button>{' '}
      <button
        type="button"
        style={button}
        disabled={
          status.pending ||
          status.recording ||
          !(trace.samples.length || status.android?.penSamples || status.android?.touchContacts)
        }
        onClick={download}
      >
        {tr('Save trace')}
      </button>
    </details>
  )
}

export function PressureOptions({ sizeOnly = false }: { sizeOnly?: boolean }) {
  const tr = useLabel()
  usePaintOptions()
  const tool = useEditorStore((s) => s.activeTool)
  const profile = dynamicsProfile(tool)
  const dialog = useRef<HTMLDialogElement>(null)
  const [mapping, setMapping] = useState(getPressureMapping)
  const [sample, setSample] = useState({ pressure: 0.5, tiltX: 0, tiltY: 0 })
  const [open, setOpen] = useState(false)

  useLayoutEffect(() => {
    useEditorStore.setState({ penStabilization: loadDynamics(profile) })
    setMapping(getPressureMapping())
  }, [profile])

  function update(patch: Partial<PressureMapping>) {
    setPressureMapping(patch)
    setMapping(getPressureMapping())
    saveDynamics(profile, useEditorStore.getState().penStabilization)
  }

  function live(e: React.PointerEvent) {
    if (e.pointerType === 'pen') setSample({ pressure: e.pressure, tiltX: e.tiltX, tiltY: e.tiltY })
  }

  const p = calibratedPressure(sample.pressure, sample.tiltX, sample.tiltY)
  const preview = applyPressure({ size: 58, hardness: 1, opacity: 1, flow: 1, color: '#000000', spacing: 1 }, p)
  const fields = ['size', 'opacity', 'flow', 'hardness'] as const
  return (
    <>
      <label style={{ display: 'flex', gap: 5, alignItems: 'center' }}>
        <input type="checkbox" checked={mapping.enabled} onChange={(e) => update({ enabled: e.target.checked })} />
        {tr('Pressure')}
      </label>
      <button
        type="button"
        style={button}
        onClick={() => {
          setOpen(true)
          dialog.current!.showModal()
        }}
      >
        {tr('Dynamics')}
      </button>
      <dialog
        aria-label={tr('Pen dynamics')}
        ref={dialog}
        onClose={() => setOpen(false)}
        style={{
          width: 380,
          maxWidth: '94vw',
          maxHeight: '86vh',
          overflow: 'auto',
          background: 'var(--bg-surface)',
          color: 'var(--text-primary)',
          border: '1px solid var(--border-color)',
          borderRadius: 12,
          padding: 16,
          fontSize: 13,
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
          <strong style={{ flex: 1 }}>{tr('Pen dynamics')}</strong>
          <button
            style={button}
            type="button"
            onClick={() => {
              resetPressureMapping()
              useEditorStore.setState({ penStabilization: 0 })
              update({})
            }}
          >
            {tr('Reset')}
          </button>
          <button type="button" style={button} onClick={() => dialog.current!.close()}>
            {tr('Done')}
          </button>
        </div>
        <div
          onPointerDown={live}
          onPointerMove={live}
          style={{
            display: 'flex',
            touchAction: 'none',
            background: 'var(--bg-input)',
            height: 78,
            marginBlock: 12,
            borderRadius: 7,
            alignItems: 'center',
          }}
        >
          <svg viewBox="0 0 160 74" width="46%" height="74" aria-label={tr('Pressure response')}>
            <path d="M 10 65 L 150 9" fill="none" stroke="var(--border-color)" strokeDasharray="3 3" />
            <polyline
              fill="none"
              stroke="var(--accent)"
              strokeWidth="2"
              points={Array.from({ length: 51 }, (_, i) =>
                [10 + i * 2.8, 65 - 56 * calibratedPressure(i / 50, sample.tiltX, sample.tiltY)].join(','),
              ).join(' ')}
            />
            <circle cx={10 + 140 * sample.pressure} cy={65 - 56 * p} r="4" fill="currentColor" />
          </svg>
          <div style={{ width: 64, display: 'grid', placeItems: 'center' }}>
            <div
              style={{
                width: preview.size,
                height: preview.size,
                borderRadius: '50%',
                opacity: sizeOnly ? 1 : preview.opacity * preview.flow,
                background: sizeOnly
                  ? 'currentColor'
                  : `radial-gradient(circle closest-side, currentColor ${preview.hardness * 100}%, transparent 100%)`,
              }}
            />
          </div>
          <div style={{ fontVariantNumeric: 'tabular-nums', fontSize: 11 }}>
            {tr('Test pen here')}
            <br />
            {Math.round(sample.pressure * 100)}% → {Math.round(p * 100)}%<br />
            {sample.tiltX}° / {sample.tiltY}°
          </div>
        </div>
        <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
          {tr('Calibration')}
          {(['light', 'linear', 'heavy'] as const).map((calibration) => (
            <button
              key={calibration}
              style={{
                ...button,
                textTransform: 'capitalize',
                borderColor: mapping.calibration === calibration ? 'var(--accent)' : 'var(--border-color)',
              }}
              aria-pressed={mapping.calibration === calibration}
              type="button"
              onClick={() => update({ calibration })}
            >
              {tr(calibration)}
            </button>
          ))}
        </div>
        {!mapping.enabled && <p>{tr('Enable pressure in the toolbar to apply these settings.')}</p>}
        <label style={{ display: 'flex', alignItems: 'center', gap: 8, marginBlock: 10 }}>
          {tr('Tilt boost')}
          <input
            type="range"
            min="0"
            max="100"
            value={mapping.tiltBoost}
            onChange={(e) => update({ tiltBoost: e.target.valueAsNumber })}
          />
          {mapping.tiltBoost}%
        </label>
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'auto 1fr 1fr',
            gap: 8,
            alignItems: 'center',
            marginBlock: 12,
          }}
        >
          <span /> <span>{tr('At lightest')}</span>
          <span>{tr('At firmest')}</span>
          {fields.slice(0, sizeOnly ? 1 : 4).map((field) => (
            <div key={field} style={{ display: 'contents' }}>
              <span style={{ textTransform: 'capitalize' }}>{tr(field)}</span>
              {(['Min', 'Max'] as const).map((end) => {
                const key = `${field}${end}` as const
                return (
                  <label key={key} style={{ display: 'flex', alignItems: 'center', gap: 2, fontSize: 11 }}>
                    <input
                      type="range"
                      aria-label={tr(field) + ' ' + tr(end)}
                      min="0"
                      max="100"
                      style={{ minWidth: 0, width: '70%' }}
                      value={mapping[key]}
                      onChange={(e) => update({ [key]: e.target.valueAsNumber })}
                    />
                    {mapping[key]}%
                  </label>
                )
              })}
            </div>
          ))}
        </div>
        {open && <TraceControls />}
      </dialog>
    </>
  )
}
