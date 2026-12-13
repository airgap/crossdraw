import { useLabel } from '@/i18n'
import { useState } from 'react'
import type { Layer, SymbolInstanceLayer, SymbolDefinition } from '@/types'
import { findLayerDeep, useEditorStore } from '@/store/editor.store'
import { addToast } from '@/ui/toast'

function contents(layers: Layer[]): Layer[] {
  return layers.flatMap((layer) => (layer.type === 'group' ? [layer, ...contents(layer.children)] : [layer]))
}

export function SymbolContent({
  master,
  instance,
  artboardId,
}: {
  master: SymbolDefinition
  instance?: SymbolInstanceLayer
  artboardId?: string
}) {
  const tr = useLabel()
  const [id, setId] = useState('')
  const layers = contents(master.layers)
  const selected = layers.find((l) => l.id === id) ?? layers[0]
  if (!selected) return null
  const override = instance?.overrides?.[selected.id]
  const visible = override?.visible ?? selected.visible
  const fill = override?.fill ?? (selected.type === 'vector' ? selected.fill : null)
  function apply(patch: NonNullable<SymbolInstanceLayer['overrides']>[string]) {
    const store = useEditorStore.getState()
    if (instance) {
      store.updateLayer(artboardId!, instance.id, {
        overrides: { ...instance.overrides, [selected!.id]: { ...override, ...patch } },
      })
    } else {
      const updated = structuredClone(master)
      Object.assign(findLayerDeep(updated.layers, selected!.id)!, patch)
      store.importSymbolFromLibrary(updated)
    }
  }

  return (
    <div style={{ display: 'grid', gap: 5, fontSize: 11, marginBlock: 8 }}>
      <label>
        {instance ? tr('Override') : tr('Master content')}
        <select style={{ display: 'block', width: '100%' }} value={selected.id} onChange={(e) => setId(e.target.value)}>
          {layers.map((layer) => (
            <option key={layer.id} value={layer.id}>
              {layer.name}
            </option>
          ))}
        </select>
      </label>
      <label>
        <input type="checkbox" checked={visible} onChange={(e) => apply({ visible: e.target.checked })} />{' '}
        {tr('Visible')}
      </label>
      {selected.type === 'text' && (
        <input
          aria-label={tr('Symbol text')}
          value={override?.text ?? selected.text}
          onChange={(e) => apply({ text: e.target.value })}
        />
      )}
      {fill?.type === 'solid' && fill.color && (
        <label>
          {tr('Fill')}{' '}
          <input
            aria-label={tr('Symbol fill')}
            type="color"
            value={fill.color.slice(0, 7)}
            onChange={(e) => apply({ fill: { ...fill, color: e.target.value } })}
          />
        </label>
      )}
      {instance && (
        <>
          {override && (
            <button
              type="button"
              onClick={() => {
                const overrides = { ...instance.overrides }
                delete overrides[selected.id]
                useEditorStore.getState().updateLayer(artboardId!, instance.id, { overrides })
              }}
            >
              {tr('Reset override')}
            </button>
          )}
          <button
            type="button"
            disabled={instance.locked}
            onClick={() => {
              try {
                useEditorStore.getState().detachInstance(artboardId!, instance.id)
              } catch (error) {
                addToast(String(error), 'error')
              }
            }}
          >
            {tr('Detach instance')}
          </button>
        </>
      )}
    </div>
  )
}
