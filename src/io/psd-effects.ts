import type { BlendMode, LayerEffectsInfo, UnitsValue, BevelStyle } from 'ag-psd'
import type { Effect } from '@/types'
import { psdColor, rgb } from './psd-native'

const styles = {
  'inner-bevel': 'inner bevel',
  'outer-bevel': 'outer bevel',
  emboss: 'emboss',
  'pillow-emboss': 'pillow emboss',
} as const
const warning = 'Editable layer effects may differ in blending, light angle, spread, contours and order.'

function pixels(value: number): UnitsValue {
  if (!Number.isFinite(value) || value < 0 || value > 4096) throw Error('Invalid PSD effect distance')
  return { value, units: 'Pixels' }
}

function mode(value: string): BlendMode {
  if (
    value === 'normal' ||
    value === 'multiply' ||
    value === 'screen' ||
    value === 'overlay' ||
    value === 'darken' ||
    value === 'lighten'
  )
    return value
  throw Error('Unsupported PSD effect blend mode ' + value)
}

export function exportEffects(effects: Effect[], name: string, warnings: Set<string>) {
  const out: LayerEffectsInfo = {}
  function unsupported() {
    return Error('Flatten effects on “' + name + '” before exporting PSD.')
  }
  for (const { enabled, opacity, params: p } of effects) {
    const base = { enabled, present: true, showInDialog: true }
    if (p.kind === 'shadow' || p.kind === 'inner-shadow' || p.kind === 'glow') {
      // A PSD style separates color and opacity. Crossdraw also accepts alpha in the color itself.
      const withAlpha = /^#[a-f0-9]{8}$/i.test(p.color)
      const alpha = withAlpha ? parseInt(p.color.slice(-2), 16) / 255 : 1
      const color = psdColor(withAlpha ? p.color.slice(0, 7) : p.color)
      const style = { ...base, color, opacity: p.opacity * alpha }
      if (p.kind === 'glow') {
        if (out.outerGlow) throw unsupported()
        out.outerGlow = {
          ...style,
          blendMode: 'screen',
          size: pixels(p.radius),
          choke: pixels(p.spread),
          technique: 'softer',
        }
      } else {
        const shadow = {
          ...style,
          blendMode: 'multiply' as const,
          useGlobalLight: false,
          angle: (Math.atan2(p.offsetY, -p.offsetX) * 180) / Math.PI,
          distance: pixels(Math.hypot(p.offsetX, p.offsetY)),
          size: pixels(p.blurRadius),
          choke: pixels(p.kind === 'shadow' ? p.spread : 0),
        }
        if (p.kind === 'shadow') (out.dropShadow ??= []).push(shadow)
        else (out.innerShadow ??= []).push(shadow)
      }
    } else if (p.kind === 'inner-glow') {
      if (out.innerGlow) throw unsupported()
      out.innerGlow = {
        ...base,
        opacity,
        color: psdColor(p.color),
        blendMode: p.blendMode,
        size: pixels(p.size),
        choke: pixels(p.choke * 100),
        technique: 'softer',
        source: 'edge',
      }
    } else if (p.kind === 'edge-stroke' && !p.endColor) {
      ;(out.stroke ??= []).push({
        ...base,
        opacity,
        color: psdColor(p.color),
        fillType: 'color',
        position: p.position,
        size: pixels(p.size),
        blendMode: 'normal',
      })
    } else if (p.kind === 'gradient-overlay') {
      ;(out.gradientOverlay ??= []).push({
        ...base,
        angle: p.angle,
        type: p.style,
        opacity: p.opacity,
        blendMode: mode(p.blendMode),
        gradient: {
          name: 'Gradient',
          type: 'solid',
          smoothness: 1,
          colorStops: p.stops.map((s) => ({ color: psdColor(s.color), location: s.offset, midpoint: 0.5 })),
          opacityStops: [0, 1].map((location) => ({ opacity: 1, location, midpoint: 0.5 })),
        },
      })
    } else if (p.kind === 'color-overlay') {
      ;(out.solidFill ??= []).push({
        ...base,
        opacity: p.opacity,
        color: psdColor(p.color),
        blendMode: mode(p.blendMode),
      })
    } else if (p.kind === 'bevel-emboss') {
      if (out.bevel) throw unsupported()
      out.bevel = {
        ...base,
        style: styles[p.style],
        angle: p.angle,
        altitude: p.altitude,
        useGlobalLight: false,
        strength: p.depth / 100,
        direction: p.direction,
        technique: 'smooth',
        size: pixels(p.size),
        soften: pixels(p.soften),
        highlightColor: psdColor(p.highlightColor),
        highlightOpacity: p.highlightOpacity * opacity,
        highlightBlendMode: mode(p.highlightMode),
        shadowColor: psdColor(p.shadowColor),
        shadowOpacity: p.shadowOpacity * opacity,
        shadowBlendMode: mode(p.shadowMode),
      }
    } else if (p.kind === 'satin' && p.contour === 'linear') {
      if (out.satin) throw unsupported()
      out.satin = {
        ...base,
        color: psdColor(p.color),
        opacity: p.opacity * opacity,
        blendMode: mode(p.blendMode),
        angle: p.angle,
        distance: pixels(p.distance),
        size: pixels(p.size),
      }
    } else if (enabled) throw unsupported()
    else warnings.add('Disabled effects without a PSD equivalent are omitted.')
  }
  if (!Object.keys(out).length) return
  warnings.add(warning)
  return out
}

export function importEffects(
  info: LayerEffectsInfo,
  warnings: Set<string>,
  width: number,
  height: number,
  maxBytes: number,
): Effect[] {
  const effects: Effect[] = []
  const scale = info.scale ?? 1
  let padding = 0
  function size(value: UnitsValue | undefined) {
    if (!value) return 0
    if (value.units !== 'Pixels') throw Error('Unsupported PSD layer effect units')
    return pixels(value.value * scale).value
  }
  function add(params: Effect['params'], enabled: boolean | undefined, opacity = 1) {
    if (!Number.isFinite(opacity) || opacity < 0 || opacity > 1) throw Error('Invalid PSD effect opacity')
    // Every outer effect expands the previous surface, including styles that may be enabled after import.
    if (params.kind === 'shadow')
      padding += Math.ceil(
        params.blurRadius * 3 + Math.max(Math.abs(params.offsetX), Math.abs(params.offsetY)) + params.spread,
      )
    if (params.kind === 'glow') padding += Math.ceil((params.radius + params.spread) * 3)
    if (!Number.isFinite(padding) || (width + 2 * padding) * (height + 2 * padding) * 4 > maxBytes)
      throw Error('Oversized PSD layer effect canvas')
    const type = params.kind === 'shadow' ? 'drop-shadow' : params.kind === 'glow' ? 'outer-glow' : params.kind
    effects.push({ type, id: crypto.randomUUID(), enabled: !info.disabled && enabled !== false, opacity, params })
  }
  function omitted() {
    warnings.add('Unsupported layer effects are omitted. Compare with the original preview.')
  }
  for (const p of info.dropShadow ?? []) {
    if (!p.color) {
      omitted()
      continue
    }
    const angle = ((p.angle ?? 120) * Math.PI) / 180,
      distance = size(p.distance)
    add(
      {
        kind: 'shadow',
        color: rgb(p.color),
        blurRadius: size(p.size),
        spread: size(p.choke),
        offsetX: -Math.cos(angle) * distance,
        offsetY: Math.sin(angle) * distance,
        opacity: p.opacity ?? 1,
      },
      p.enabled,
    )
  }
  for (const p of info.innerShadow ?? []) {
    if (!p.color) {
      omitted()
      continue
    }
    const angle = ((p.angle ?? 120) * Math.PI) / 180,
      distance = size(p.distance)
    add(
      {
        kind: 'inner-shadow',
        color: rgb(p.color),
        blurRadius: size(p.size),
        offsetX: -Math.cos(angle) * distance,
        offsetY: Math.sin(angle) * distance,
        opacity: p.opacity ?? 1,
      },
      p.enabled,
    )
  }
  const outer = info.outerGlow,
    inner = info.innerGlow
  if (outer) {
    if (!outer.color || outer.gradient) omitted()
    else
      add(
        {
          kind: 'glow',
          color: rgb(outer.color),
          radius: size(outer.size),
          spread: size(outer.choke),
          opacity: outer.opacity ?? 1,
        },
        outer.enabled,
      )
  }
  if (inner) {
    const blendMode = inner.blendMode ?? 'screen'
    if (!inner.color || inner.gradient || !['normal', 'multiply', 'screen'].includes(blendMode)) omitted()
    else
      add(
        {
          kind: 'inner-glow',
          color: rgb(inner.color),
          size: size(inner.size),
          choke: (inner.choke?.value ?? 0) / 100,
          blendMode: blendMode as 'normal' | 'multiply' | 'screen',
        },
        inner.enabled,
        inner.opacity,
      )
  }
  for (const p of info.stroke ?? []) {
    if (!p.color || p.gradient || p.pattern) {
      omitted()
      continue
    }
    add(
      { kind: 'edge-stroke', color: rgb(p.color), size: size(p.size), position: p.position ?? 'outside' },
      p.enabled,
      p.opacity,
    )
  }
  for (const p of info.solidFill ?? []) {
    if (!p.color) {
      omitted()
      continue
    }
    add(
      { kind: 'color-overlay', color: rgb(p.color), blendMode: p.blendMode ?? 'normal', opacity: p.opacity ?? 1 },
      p.enabled,
    )
  }
  const bevel = info.bevel
  if (bevel) {
    const style = (Object.keys(styles) as (keyof typeof styles)[]).find(
      (k) => styles[k] === (bevel.style as BevelStyle),
    )
    if (!style || !bevel.shadowColor || !bevel.highlightColor) omitted()
    else
      add(
        {
          kind: 'bevel-emboss',
          style,
          size: size(bevel.size),
          soften: size(bevel.soften),
          depth: (bevel.strength ?? 1) * 100,
          direction: bevel.direction ?? 'up',
          angle: bevel.angle ?? 120,
          altitude: bevel.altitude ?? 30,
          highlightMode: bevel.highlightBlendMode ?? 'screen',
          highlightOpacity: bevel.highlightOpacity ?? 1,
          highlightColor: rgb(bevel.highlightColor),
          shadowMode: bevel.shadowBlendMode ?? 'multiply',
          shadowOpacity: bevel.shadowOpacity ?? 1,
          shadowColor: rgb(bevel.shadowColor),
        },
        bevel.enabled,
      )
  }
  const satin = info.satin
  if (satin) {
    if (!satin.color || satin.invert) omitted()
    else
      add(
        {
          kind: 'satin',
          color: rgb(satin.color),
          opacity: satin.opacity ?? 1,
          angle: satin.angle ?? 0,
          distance: size(satin.distance),
          size: size(satin.size),
          blendMode: satin.blendMode ?? 'multiply',
          contour: 'linear',
        },
        satin.enabled,
      )
  }
  for (const p of info.gradientOverlay ?? []) {
    const g = p.gradient
    if (
      g?.type !== 'solid' ||
      g.opacityStops.some((s) => s.opacity !== 1) ||
      !g.colorStops.length ||
      p.reverse ||
      (p.type !== 'linear' && p.type !== 'radial' && p.type !== 'angle')
    ) {
      omitted()
      continue
    }
    add(
      {
        kind: 'gradient-overlay',
        stops: g.colorStops.map((s) => ({ offset: s.location, color: rgb(s.color) })),
        angle: p.angle ?? 0,
        style: p.type,
        opacity: p.opacity ?? 1,
        blendMode: p.blendMode ?? 'normal',
      },
      p.enabled,
    )
  }
  if (info.patternOverlay) omitted()
  if (effects.length) warnings.add(warning)
  return effects
}
