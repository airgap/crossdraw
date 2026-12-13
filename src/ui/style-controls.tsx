import { useLabel } from '@/i18n'
import type { Effect, FilterParams } from '@/types'
import { useState } from 'react'
import { v4 as uuid } from 'uuid'

const input = { width: 75, height: 22 }
const field = {
  background: 'var(--bg-input)',
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-sm)',
  color: 'var(--text-primary)',
  fontSize: 'var(--font-size-sm)',
  padding: '2px 4px',
  height: 'var(--height-input)',
}
const row = { display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 4 }

export function AdjustmentControls({
  params,
  change,
}: {
  params: FilterParams
  change: (patch: Partial<FilterParams>) => void
}) {
  const tr = useLabel()
  const [stage, setStage] = useState<'inputCurves' | 'outputCurves'>('inputCurves')
  const [channel, setChannel] = useState<'red' | 'green' | 'blue'>('red')
  const ranges = ['reds', 'yellows', 'greens', 'cyans', 'blues', 'magentas', 'whites', 'neutrals', 'blacks'] as const
  const [range, setRange] = useState<(typeof ranges)[number]>('reds')
  if (params.kind === 'color-adjust' && params.adjustType === 'vibrance')
    return (
      <StyleSlider
        label={tr('Saturation')}
        min={-100}
        max={100}
        value={params.vibranceSaturation ?? 0}
        onChange={(vibranceSaturation) => change({ vibranceSaturation })}
      />
    )
  if (params.kind === 'black-white')
    return (
      <>
        {(['reds', 'yellows', 'greens', 'cyans', 'blues', 'magentas'] as const).map((key) => (
          <StyleSlider
            key={key}
            label={tr(key)}
            min={-300}
            max={300}
            value={params[key]}
            onChange={(value) => change({ [key]: value })}
          />
        ))}
        <div style={row}>
          <label>
            <input
              type="checkbox"
              checked={params.tintColor !== undefined}
              onChange={(e) => change({ tintColor: e.currentTarget.checked ? '#c59b69' : undefined })}
            />{' '}
            {tr('Tint')}
          </label>
          {params.tintColor && (
            <input
              aria-label={tr('Tint')}
              style={input}
              type="color"
              value={params.tintColor}
              onChange={(e) => change({ tintColor: e.currentTarget.value })}
            />
          )}
        </div>
      </>
    )
  if (params.kind === 'gradient-map')
    return (
      <>
        <label style={row}>
          {tr('Shadows')}
          <input
            style={input}
            type="color"
            value={params.color}
            onChange={(e) => change({ color: e.currentTarget.value })}
          />
        </label>
        <label style={row}>
          {tr('Highlights')}
          <input
            style={input}
            type="color"
            value={params.endColor}
            onChange={(e) => change({ endColor: e.currentTarget.value })}
          />
        </label>
      </>
    )
  if (params.kind === 'photo-filter')
    return (
      <>
        <label style={row}>
          {tr('Tint')}
          <input
            style={input}
            type="color"
            value={params.color}
            onChange={(e) => change({ color: e.currentTarget.value })}
          />
        </label>
        <label style={row}>
          {tr('Density')}
          <input
            style={input}
            type="range"
            min="0"
            max="100"
            value={params.density}
            onChange={(e) => change({ density: e.currentTarget.valueAsNumber })}
          />
        </label>
        <label>
          <input
            type="checkbox"
            checked={params.preserveLuminosity}
            onChange={(e) => change({ preserveLuminosity: e.currentTarget.checked })}
          />{' '}
          {tr('Preserve luminosity')}
        </label>
      </>
    )
  if (params.kind === 'lut') return <span>{tr('{size}³ color lookup').replace('{size}', String(params.size))}</span>
  if (params.kind === 'selective-color')
    return (
      <>
        <label style={row}>
          {tr('Method')}
          <select
            style={field}
            value={params.method ?? 'relative'}
            onChange={(e) => change({ method: e.currentTarget.value as 'absolute' | 'relative' })}
          >
            <option value="relative">{tr('Relative')}</option>
            <option value="absolute">{tr('Absolute')}</option>
          </select>
        </label>
        <label style={row}>
          {tr('Color range')}
          <select style={field} value={range} onChange={(e) => setRange(e.currentTarget.value as typeof range)}>
            {ranges.map((r) => (
              <option value={r} key={r}>
                {tr(r)}
              </option>
            ))}
          </select>
        </label>
        {(['cyan', 'magenta', 'yellow', 'black'] as const).map((key) => (
          <label key={key} style={row}>
            {tr(key)}
            <input
              style={input}
              type="range"
              min="-100"
              max="100"
              value={params[range][key]}
              onChange={(e) => change({ [range]: { ...params[range], [key]: e.currentTarget.valueAsNumber } })}
            />
            {params[range][key]}
          </label>
        ))}
      </>
    )
  if (params.kind === 'color-adjust' && params.adjustType === 'channel-mixer') {
    const matrix = params.channelMatrix ?? { rr: 1, rg: 0, rb: 0, gr: 0, gg: 1, gb: 0, br: 0, bg: 0, bb: 1 }
    const gray = params.channelGray
    const curves = params[stage]
    const points: [number, number][] = curves?.[channel] ?? [
      [0, 0],
      [64, 64],
      [128, 128],
      [192, 192],
      [255, 255],
    ]
    function updateCurve(values: [number, number][]) {
      const next = { ...curves }
      if (values.every(([x, y]) => x === y)) delete next[channel]
      else next[channel] = values
      change({ [stage]: Object.keys(next).length ? next : undefined })
    }
    return (
      <>
        <label>
          <input
            type="checkbox"
            checked={!!gray}
            onChange={(e) =>
              change(
                e.currentTarget.checked
                  ? { channelGray: [0.3, 0.59, 0.11], channelMatrix: undefined }
                  : { channelGray: undefined },
              )
            }
          />{' '}
          {tr('Monochrome')}
        </label>
        {gray ? (
          (['Red', 'Green', 'Blue'] as const).map((label, i) => (
            <StyleSlider
              key={label}
              label={tr(label)}
              min={-200}
              max={200}
              value={Math.round(gray[i]! * 100)}
              onChange={(v) => {
                const channelGray: typeof gray = [...gray]
                channelGray[i] = v / 100
                change({ channelGray })
              }}
            />
          ))
        ) : (
          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3,minmax(0,1fr))' }}>
            {(Object.keys(matrix) as (keyof typeof matrix)[]).map((key) => (
              <label key={key}>
                {key.toUpperCase()}
                <input
                  style={{ ...field, width: '95%' }}
                  type="number"
                  step=".01"
                  min="-4"
                  max="4"
                  value={matrix[key]}
                  onChange={(e) => {
                    if (Number.isFinite(e.currentTarget.valueAsNumber))
                      change({ channelMatrix: { ...matrix, [key]: e.currentTarget.valueAsNumber } })
                  }}
                />
              </label>
            ))}
          </div>
        )}
        <label style={row}>
          {tr('Curves')}
          <select style={field} value={stage} onChange={(e) => setStage(e.currentTarget.value as typeof stage)}>
            <option value="inputCurves">{tr('Input curve')}</option>
            <option value="outputCurves">{tr('Output curve')}</option>
          </select>
        </label>
        <label style={row}>
          {tr('Curve channel')}
          <select style={field} value={channel} onChange={(e) => setChannel(e.currentTarget.value as typeof channel)}>
            <option value="red">{tr('Red')}</option>
            <option value="green">{tr('Green')}</option>
            <option value="blue">{tr('Blue')}</option>
          </select>
        </label>
        <svg aria-hidden="true" width="100%" height="64" viewBox="0 0 255 255" preserveAspectRatio="none">
          <line
            x1="0"
            y1="255"
            x2="255"
            y2="0"
            stroke="currentColor"
            strokeOpacity=".4"
            vectorEffect="non-scaling-stroke"
          />
          <polyline
            points={points.map(([x, y]) => [x, 255 - y].join(',')).join(' ')}
            stroke="currentColor"
            strokeWidth="2"
            fill="none"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
        {points.map(([x, y], i) => (
          <label key={x} style={{ ...row, minHeight: 'var(--height-input)' }}>
            <span style={{ width: 36 }}>{x} →</span>
            <input
              type="range"
              aria-label={tr(stage === 'inputCurves' ? 'Input curve' : 'Output curve') + ' ' + x}
              style={{ flex: 1, minWidth: 0 }}
              min={0}
              max={255}
              value={y}
              onChange={(e) => {
                const values = [...points]
                values[i] = [x, e.currentTarget.valueAsNumber]
                updateCurve(values)
              }}
            />
            <span style={{ width: 24, textAlign: 'right' }}>{y}</span>
          </label>
        ))}
        <button
          type="button"
          style={{ ...field, opacity: curves?.[channel] ? 1 : 0.6 }}
          disabled={!curves?.[channel]}
          onClick={() => updateCurve([])}
        >
          {tr('Reset curve')}
        </button>
      </>
    )
  }
  return null
}

const styles: Effect['params'][] = [
  { kind: 'edge-stroke', position: 'outside', color: '#263041', size: 4 },
  { kind: 'inner-glow', color: '#ffdf83', size: 12, choke: 0.2, blendMode: 'screen' },
  {
    kind: 'bevel-emboss',
    style: 'inner-bevel',
    depth: 100,
    direction: 'up',
    size: 5,
    soften: 1,
    angle: 120,
    altitude: 30,
    highlightMode: 'screen',
    highlightOpacity: 0.8,
    highlightColor: '#ffffff',
    shadowMode: 'multiply',
    shadowOpacity: 0.65,
    shadowColor: '#000000',
  },
  {
    kind: 'satin',
    size: 8,
    color: '#182042',
    opacity: 0.6,
    angle: 45,
    distance: 10,
    blendMode: 'multiply',
    contour: 'gaussian',
  },
]

export function ExtraStyles({ add }: { add: (effect: Effect) => void }) {
  const tr = useLabel()
  return (
    <select
      aria-label={tr('Add layer style')}
      value=""
      onChange={(e) => {
        const params = styles.find((p) => p.kind === e.currentTarget.value)!
        add({ id: uuid(), type: params.kind, enabled: true, opacity: 1, params })
      }}
    >
      <option value="" disabled>
        {tr('Add layer style')}
      </option>
      <option value="edge-stroke">{tr('Stroke outline')}</option>
      <option value="inner-glow">{tr('Inner glow')}</option>
      <option value="bevel-emboss">{tr('Bevel and emboss')}</option>
      <option value="satin">{tr('Satin')}</option>
    </select>
  )
}

const blendModes = ['normal', 'multiply', 'screen'] as const

function StyleSlider({
  label,
  value,
  min = 0,
  max,
  step = 1,
  onChange,
}: {
  label: string
  value: number
  min?: number
  max: number
  step?: number
  onChange: (value: number) => void
}) {
  return (
    <label style={row}>
      {label}
      <input
        aria-label={label}
        style={{ ...input, flex: 1, minWidth: 40 }}
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        onChange={(e) => onChange(e.currentTarget.valueAsNumber)}
      />
      <span style={{ minWidth: 25, textAlign: 'right' }}>{max === 1 ? Math.round(value * 100) + '%' : value}</span>
    </label>
  )
}

export function StyleControls({ effect, change }: { effect: Effect; change: (update: Partial<Effect>) => void }) {
  const tr = useLabel()
  const p = effect.params
  if (p.kind !== 'edge-stroke' && p.kind !== 'inner-glow' && p.kind !== 'bevel-emboss' && p.kind !== 'satin')
    return null
  return (
    <>
      <StyleSlider
        label={tr('Size')}
        value={p.size}
        min={p.kind === 'satin' || p.kind === 'bevel-emboss' ? 0 : 1}
        max={p.kind === 'bevel-emboss' ? 250 : 80}
        onChange={(size) => change({ params: { ...p, size } })}
      />
      {p.kind !== 'bevel-emboss' && (
        <label style={row}>
          {tr('Color')}
          <input
            style={input}
            type="color"
            value={p.color}
            onChange={(e) => change({ params: { ...p, color: e.currentTarget.value } })}
          />
        </label>
      )}
      {p.kind === 'satin' ? (
        <StyleSlider
          label={tr('Opacity')}
          value={p.opacity}
          max={1}
          step={0.01}
          onChange={(opacity) => change({ params: { ...p, opacity } })}
        />
      ) : (
        <StyleSlider
          label={tr('Opacity')}
          value={effect.opacity}
          max={1}
          step={0.01}
          onChange={(opacity) => change({ opacity })}
        />
      )}
      {p.kind === 'edge-stroke' && (
        <>
          <label style={row}>
            {tr('Position')}
            <select
              aria-label={tr('Position')}
              value={p.position}
              onChange={(e) => change({ params: { ...p, position: e.currentTarget.value as typeof p.position } })}
            >
              {['inside', 'center', 'outside'].map((option) => (
                <option key={option} value={option}>
                  {tr(option)}
                </option>
              ))}
            </select>
          </label>
          <label>
            <input
              type="checkbox"
              checked={!!p.endColor}
              onChange={(e) => change({ params: { ...p, endColor: e.currentTarget.checked ? '#ffdb85' : undefined } })}
            />{' '}
            {tr('Gradient')}
          </label>
          {p.endColor && (
            <input
              aria-label={tr('Gradient end')}
              type="color"
              value={p.endColor}
              onChange={(e) => change({ params: { ...p, endColor: e.currentTarget.value } })}
            />
          )}
        </>
      )}
      {p.kind === 'inner-glow' && (
        <StyleSlider
          label={tr('Choke')}
          value={p.choke}
          max={1}
          step={0.01}
          onChange={(choke) => change({ params: { ...p, choke } })}
        />
      )}
      {(p.kind === 'inner-glow' || p.kind === 'satin') && (
        <label style={row}>
          {tr('Blend')}
          <select
            aria-label={tr('Blend')}
            value={p.blendMode}
            onChange={(e) =>
              change({ params: { ...p, blendMode: e.currentTarget.value as (typeof blendModes)[number] } })
            }
          >
            {blendModes.map((mode) => (
              <option key={mode} value={mode}>
                {tr(mode)}
              </option>
            ))}
          </select>
        </label>
      )}
      {p.kind === 'bevel-emboss' && (
        <>
          <label style={row}>
            {tr('Style')}
            <select
              aria-label={tr('Style')}
              value={p.style}
              onChange={(e) => change({ params: { ...p, style: e.currentTarget.value as typeof p.style } })}
            >
              {['inner-bevel', 'outer-bevel', 'emboss', 'pillow-emboss'].map((option) => (
                <option key={option} value={option}>
                  {tr(option.replace('-', ' '))}
                </option>
              ))}
            </select>
          </label>
          <label style={row}>
            {tr('Direction')}
            <select
              aria-label={tr('Direction')}
              value={p.direction}
              onChange={(e) => change({ params: { ...p, direction: e.currentTarget.value as typeof p.direction } })}
            >
              <option value="up">{tr('Up')}</option>
              <option value="down">{tr('Down')}</option>
            </select>
          </label>
          <StyleSlider
            label={tr('Depth')}
            value={p.depth}
            min={1}
            max={1000}
            onChange={(depth) => change({ params: { ...p, depth } })}
          />
          <StyleSlider
            label={tr('Soften')}
            value={p.soften}
            max={16}
            onChange={(soften) => change({ params: { ...p, soften } })}
          />
          <StyleSlider
            label={tr('Altitude')}
            value={p.altitude}
            max={90}
            onChange={(altitude) => change({ params: { ...p, altitude } })}
          />
          {(['highlight', 'shadow'] as const).map((side) => {
            const name = side === 'highlight' ? 'Highlight' : 'Shadow'
            const color = side === 'highlight' ? 'highlightColor' : 'shadowColor'
            const mode = side === 'highlight' ? 'highlightMode' : 'shadowMode'
            const opacity = side === 'highlight' ? 'highlightOpacity' : 'shadowOpacity'
            return (
              <div key={side}>
                <div style={row}>
                  {tr(name)}
                  <input
                    type="color"
                    style={{ width: 36, height: 22 }}
                    aria-label={tr(name + ' color')}
                    value={p[color]}
                    onChange={(e) => change({ params: { ...p, [color]: e.currentTarget.value } })}
                  />
                  <select
                    aria-label={tr(name + ' blend')}
                    value={p[mode]}
                    onChange={(e) => change({ params: { ...p, [mode]: e.currentTarget.value } })}
                  >
                    {blendModes.map((item) => (
                      <option key={item} value={item}>
                        {tr(item)}
                      </option>
                    ))}
                  </select>
                </div>
                <StyleSlider
                  label={tr(name + ' opacity')}
                  value={p[opacity]}
                  max={1}
                  step={0.01}
                  onChange={(v) => change({ params: { ...p, [opacity]: v } })}
                />
              </div>
            )
          })}
        </>
      )}
      {p.kind === 'satin' && (
        <>
          <label style={row}>
            {tr('Contour')}
            <select
              aria-label={tr('Contour')}
              value={p.contour}
              onChange={(e) => change({ params: { ...p, contour: e.currentTarget.value as typeof p.contour } })}
            >
              {['linear', 'rounded', 'gaussian'].map((contour) => (
                <option key={contour} value={contour}>
                  {tr(contour)}
                </option>
              ))}
            </select>
          </label>
          <StyleSlider
            label={tr('Distance')}
            value={p.distance}
            max={100}
            onChange={(distance) => change({ params: { ...p, distance } })}
          />
        </>
      )}
      {(p.kind === 'satin' || p.kind === 'bevel-emboss') && (
        <StyleSlider
          label={tr('Angle')}
          value={p.angle}
          max={360}
          onChange={(angle) => change({ params: { ...p, angle } })}
        />
      )}
    </>
  )
}
