import { create } from 'zustand'
import { applyPreset, getActivePreset } from '@/tools/brush-presets'
import { useEditorStore } from '@/store/editor.store'

// The same mutable tool settings are edited in the dock, thumb rail and toolbar.
export const usePaintOptions = create(() => ({ revision: 0 }))

export function refreshPaintOptions() {
  usePaintOptions.setState(({ revision }) => ({ revision: revision + 1 }))
}

export function chooseBrush(id: string) {
  if (!applyPreset(id)) throw new Error(`Brush preset "${id}" no longer exists`)
  useEditorStore.getState().setActiveTool('brush')
  refreshPaintOptions()
}

export function dynamicsProfile(tool: string) {
  return tool === 'brush' ? 'brush/' + getActivePreset() : tool
}
