import type { Effect, FilterParams } from '@/types'
import { useState } from 'react'
import { v4 as uuid } from 'uuid'

const input = { width: 75, height: 22 }
const row = { display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 4 }

export function AdjustmentControls({
  params,
  change,
}: {
  params: FilterParams
  change: (patch: Partial<FilterParams>) => void
}) {
  const ranges = ['reds', 'yellows', 'greens', 'cyans', 'blues', 'magentas', 'whites', 'neutrals', 'blacks'] as const
  const [range, setRange] = useState<(typeof ranges)[number]>('reds')
  if (params.kind === 'gradient-map')
    return (
      <>
        <label style={row}>
          Shadows
          <input
            style={input}
            type="color"
            value={params.color}
            onChange={(e) => change({ color: e.currentTarget.value })}
          />
        </label>
        <label style={row}>
          Highlights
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
          Tint
          <input
            style={input}
            type="color"
            value={params.color}
            onChange={(e) => change({ color: e.currentTarget.value })}
          />
        </label>
        <label style={row}>
          Density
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
          Preserve luminosity
        </label>
      </>
    )
  if (params.kind === 'lut') return <span>{params.size}³ color lookup</span>
  if (params.kind === 'selective-color')
    return (
      <>
        <label style={row}>
          Color range
          <select value={range} onChange={(e) => setRange(e.currentTarget.value as typeof range)}>
            {ranges.map((r) => (
              <option value={r} key={r}>
                {r}
              </option>
            ))}
          </select>
        </label>
        {(['cyan', 'magenta', 'yellow', 'black'] as const).map((key) => (
          <label key={key} style={row}>
            {key}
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
    return (
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3,minmax(0,1fr))' }}>
        {(Object.keys(matrix) as (keyof typeof matrix)[]).map((key) => (
          <label key={key}>
            {key.toUpperCase()}
            <input
              style={{ width: '95%' }}
              type="number"
              step=".1"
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
  return (
    <select
      aria-label="Add layer style"
      value=""
      onChange={(e) => {
        const params = styles.find((p) => p.kind === e.currentTarget.value)!
        add({ id: uuid(), type: params.kind, enabled: true, opacity: 1, params })
      }}
    >
      <option value="" disabled>
        Add layer style
      </option>
      <option value="edge-stroke">Stroke outline</option>
      <option value="inner-glow">Inner glow</option>
      <option value="bevel-emboss">Bevel and emboss</option>
      <option value="satin">Satin</option>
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
  const p = effect.params
  if (p.kind !== 'edge-stroke' && p.kind !== 'inner-glow' && p.kind !== 'bevel-emboss' && p.kind !== 'satin')
    return null
  return (
    <>
      <StyleSlider
        label="Size"
        value={p.size}
        min={p.kind === 'satin' || p.kind === 'bevel-emboss' ? 0 : 1}
        max={p.kind === 'bevel-emboss' ? 250 : 80}
        onChange={(size) => change({ params: { ...p, size } })}
      />
      {p.kind !== 'bevel-emboss' && (
        <label style={row}>
          Color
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
          label="Opacity"
          value={p.opacity}
          max={1}
          step={0.01}
          onChange={(opacity) => change({ params: { ...p, opacity } })}
        />
      ) : (
        <StyleSlider
          label="Opacity"
          value={effect.opacity}
          max={1}
          step={0.01}
          onChange={(opacity) => change({ opacity })}
        />
      )}
      {p.kind === 'edge-stroke' && (
        <>
          <label style={row}>
            Position
            <select
              aria-label="Position"
              value={p.position}
              onChange={(e) => change({ params: { ...p, position: e.currentTarget.value as typeof p.position } })}
            >
              {['inside', 'center', 'outside'].map((option) => (
                <option key={option}>{option}</option>
              ))}
            </select>
          </label>
          <label>
            <input
              type="checkbox"
              checked={!!p.endColor}
              onChange={(e) => change({ params: { ...p, endColor: e.currentTarget.checked ? '#ffdb85' : undefined } })}
            />{' '}
            Gradient
          </label>
          {p.endColor && (
            <input
              aria-label="Gradient end"
              type="color"
              value={p.endColor}
              onChange={(e) => change({ params: { ...p, endColor: e.currentTarget.value } })}
            />
          )}
        </>
      )}
      {p.kind === 'inner-glow' && (
        <StyleSlider
          label="Choke"
          value={p.choke}
          max={1}
          step={0.01}
          onChange={(choke) => change({ params: { ...p, choke } })}
        />
      )}
      {(p.kind === 'inner-glow' || p.kind === 'satin') && (
        <label style={row}>
          Blend
          <select
            aria-label="Blend"
            value={p.blendMode}
            onChange={(e) =>
              change({ params: { ...p, blendMode: e.currentTarget.value as (typeof blendModes)[number] } })
            }
          >
            {blendModes.map((mode) => (
              <option key={mode}>{mode}</option>
            ))}
          </select>
        </label>
      )}
      {p.kind === 'bevel-emboss' && (
        <>
          <label style={row}>
            Style
            <select
              aria-label="Style"
              value={p.style}
              onChange={(e) => change({ params: { ...p, style: e.currentTarget.value as typeof p.style } })}
            >
              {['inner-bevel', 'outer-bevel', 'emboss', 'pillow-emboss'].map((option) => (
                <option key={option} value={option}>
                  {option.replace('-', ' ')}
                </option>
              ))}
            </select>
          </label>
          <label style={row}>
            Direction
            <select
              aria-label="Direction"
              value={p.direction}
              onChange={(e) => change({ params: { ...p, direction: e.currentTarget.value as typeof p.direction } })}
            >
              <option value="up">Up</option>
              <option value="down">Down</option>
            </select>
          </label>
          <StyleSlider
            label="Depth"
            value={p.depth}
            min={1}
            max={1000}
            onChange={(depth) => change({ params: { ...p, depth } })}
          />
          <StyleSlider
            label="Soften"
            value={p.soften}
            max={16}
            onChange={(soften) => change({ params: { ...p, soften } })}
          />
          <StyleSlider
            label="Altitude"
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
                  {name}
                  <input
                    type="color"
                    style={{ width: 36, height: 22 }}
                    aria-label={name + ' color'}
                    value={p[color]}
                    onChange={(e) => change({ params: { ...p, [color]: e.currentTarget.value } })}
                  />
                  <select
                    aria-label={name + ' blend'}
                    value={p[mode]}
                    onChange={(e) => change({ params: { ...p, [mode]: e.currentTarget.value } })}
                  >
                    {blendModes.map((item) => (
                      <option key={item}>{item}</option>
                    ))}
                  </select>
                </div>
                <StyleSlider
                  label={name + ' opacity'}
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
            Contour
            <select
              aria-label="Contour"
              value={p.contour}
              onChange={(e) => change({ params: { ...p, contour: e.currentTarget.value as typeof p.contour } })}
            >
              {['linear', 'rounded', 'gaussian'].map((contour) => (
                <option key={contour}>{contour}</option>
              ))}
            </select>
          </label>
          <StyleSlider
            label="Distance"
            value={p.distance}
            max={100}
            onChange={(distance) => change({ params: { ...p, distance } })}
          />
        </>
      )}
      {(p.kind === 'satin' || p.kind === 'bevel-emboss') && (
        <StyleSlider
          label="Angle"
          value={p.angle}
          max={360}
          onChange={(angle) => change({ params: { ...p, angle } })}
        />
      )}
    </>
  )
}
