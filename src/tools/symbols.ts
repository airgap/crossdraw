import type { Layer, SymbolDefinition, SymbolInstanceLayer, GroupLayer } from '@/types'
import { v4 as uuid } from 'uuid'
import { getRasterData, storeRasterData } from '@/store/raster-data'

/**
 * Resolve the effective layers for a symbol instance, applying component
 * property values, active variant overrides, and per-layer overrides at
 * render time (never mutates stored data).
 */
export function resolveInstance(
  instance: SymbolInstanceLayer,
  symbolDef: SymbolDefinition,
  definitions: SymbolDefinition[],
  ancestors: string[] = [],
): GroupLayer {
  if (ancestors.includes(symbolDef.id)) throw new Error('Circular symbol reference: ' + symbolDef.name)
  const layers = structuredClone(symbolDef.layers)

  // 1. Collect effective property values: defaults -> variant -> instance overrides
  const effectiveProps: Record<string, string | boolean> = {}
  for (const prop of symbolDef.componentProperties ?? []) {
    effectiveProps[prop.id] = prop.defaultValue
  }
  // Apply variant property values
  if (instance.activeVariant && symbolDef.variants) {
    const variant = symbolDef.variants.find((v) => v.name === instance.activeVariant)
    if (variant) {
      for (const [k, v] of Object.entries(variant.propertyValues)) {
        effectiveProps[k] = v
      }
    }
  }
  // Apply instance-level property overrides (highest priority)
  if (instance.propertyValues) {
    for (const [k, v] of Object.entries(instance.propertyValues)) {
      effectiveProps[k] = v
    }
  }

  // 2. Apply component property effects to target layers
  const layerMap = new Map<string, Layer>()
  function indexLayers(ls: Layer[]) {
    for (const l of ls) {
      layerMap.set(l.id, l)
      if (l.type === 'group') indexLayers(l.children)
    }
  }
  indexLayers(layers)

  for (const prop of symbolDef.componentProperties ?? []) {
    const val = effectiveProps[prop.id]
    if (prop.targetLayerId) {
      const target = layerMap.get(prop.targetLayerId)
      if (!target) continue
      if (prop.type === 'boolean') {
        target.visible = val === true || val === 'true'
      } else if (prop.type === 'text' && target.type === 'text') {
        target.text = String(val)
      }
    }
  }

  // 3. Apply variant layer overrides
  if (instance.activeVariant && symbolDef.variants) {
    const variant = symbolDef.variants.find((v) => v.name === instance.activeVariant)
    if (variant) {
      for (const [layerId, overrides] of Object.entries(variant.layerOverrides)) {
        const target = layerMap.get(layerId)
        if (!target) continue
        if (overrides.visible !== undefined) target.visible = overrides.visible
        if (overrides.opacity !== undefined) target.opacity = overrides.opacity
        if (overrides.fill !== undefined && target.type === 'vector') {
          target.fill = structuredClone(overrides.fill)
        }
        if (overrides.text !== undefined && target.type === 'text') {
          target.text = overrides.text
        }
      }
    }
  }

  // 4. Resolve slot content — replace slot group children with injected content
  function resolveSlots(ls: Layer[]) {
    for (let i = 0; i < ls.length; i++) {
      const l = ls[i]!
      if (l.type === 'group') {
        const group = l
        if (group.isSlot && group.slotName) {
          const injected = instance.slotContent?.[group.slotName]
          if (injected && injected.length > 0) {
            // Replace group children with injected content (deep clone)
            group.children = JSON.parse(JSON.stringify(injected))
          }
          // else: keep original children as default content
        }
        // Recurse into children (whether replaced or default)
        resolveSlots(group.children)
      }
    }
  }
  resolveSlots(layers)
  layerMap.clear()
  indexLayers(layers)

  // 5. Apply instance-level per-layer overrides (existing overrides field)
  if (instance.overrides) {
    for (const [layerId, overrides] of Object.entries(instance.overrides)) {
      const target = layerMap.get(layerId)
      if (!target) continue
      if (overrides.text !== undefined && target.type === 'text') target.text = overrides.text
      if (overrides.visible !== undefined) target.visible = overrides.visible
      if (overrides.opacity !== undefined) target.opacity = overrides.opacity
      if (overrides.fill !== undefined && target.type === 'vector') {
        target.fill = structuredClone(overrides.fill)
      }
    }
  }

  function expand(layer: Layer): Layer {
    if (layer.type === 'group') layer.children = layer.children.map(expand)
    if (layer.type !== 'symbol-instance') return layer
    const nested = definitions.find((s) => s.id === layer.symbolId)
    if (!nested) throw new Error('Missing nested symbol: ' + layer.name)
    return resolveInstance(layer, nested, definitions, [...ancestors, symbolDef.id])
  }
  const { symbolId, propertyValues, activeVariant, overrides, slotContent, ...base } = instance
  return { ...base, type: 'group', children: layers.map(expand) }
}

export function detachedInstance(instance: SymbolInstanceLayer, definitions: SymbolDefinition[]) {
  const master = definitions.find((s) => s.id === instance.symbolId)
  if (!master) throw new Error('Missing symbol: ' + instance.name)
  const group = resolveInstance(instance, master, definitions)
  function independent(layer: Layer) {
    layer.id = uuid()
    if (layer.type === 'group') layer.children.forEach(independent)
    if (layer.type === 'vector') for (const path of layer.paths) path.id = uuid()
    if (layer.type === 'raster') {
      const source = getRasterData(layer.imageChunkId)
      if (!source) throw new Error('Missing symbol pixels: ' + layer.imageChunkId)
      layer.imageChunkId = uuid()
      storeRasterData(
        layer.imageChunkId,
        new ImageData(new Uint8ClampedArray(source.data), source.width, source.height),
      )
    }
  }
  group.children.forEach(independent)
  return group
}
