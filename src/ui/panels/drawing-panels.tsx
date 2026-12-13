import { useLabel } from '@/i18n'
import { useEffect, useState } from 'react'
import { create } from 'zustand'
import { getAllPresets, getActivePreset } from '@/tools/brush-presets'
import { chooseBrush, usePaintOptions } from '@/ui/paint-options'

export function Brushes() {
  usePaintOptions()
  const selected = getActivePreset()
  return (
    <div style={{ display: 'grid', gap: 3, padding: 6 }}>
      {getAllPresets().map(({ id, name, settings }) => (
        <button
          key={id}
          type="button"
          aria-pressed={id === selected}
          style={{
            display: 'flex',
            gap: 8,
            padding: 8,
            alignItems: 'center',
            textAlign: 'left',
            borderRadius: 5,
            border: 'none',
            background: id === selected ? 'var(--accent)' : 'var(--bg-input)',
            color: id === selected ? 'white' : 'var(--text-primary)',
          }}
          onClick={() => chooseBrush(id)}
        >
          <span
            style={{
              borderRadius: 999,
              width: 24,
              height: Math.min(15, Math.max(1, settings.size / 3)),
              opacity: settings.opacity,
              background: 'currentColor',
            }}
          />
          <span style={{ flex: 1 }}>{name}</span>
          <small>{settings.size} px</small>
        </button>
      ))}
    </div>
  )
}

// Tabs unmount when hidden. Keep the file only for this app session.
const useReference = create<{ file: File | null }>(() => ({ file: null }))

export function Reference() {
  const tr = useLabel()
  const file = useReference((s) => s.file)
  const [url, setUrl] = useState('')
  useEffect(() => {
    if (!file) {
      setUrl('')
      return
    }
    const next = URL.createObjectURL(file)
    setUrl(next)
    return () => URL.revokeObjectURL(next)
  }, [file])

  return (
    <div style={{ padding: 8, display: 'grid', gap: 8 }}>
      <label>
        {tr('Reference image')}
        <input
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          style={{ display: 'block', width: '100%' }}
          onChange={(e) => {
            const file = e.target.files?.[0]
            if (file) useReference.setState({ file })
            e.target.value = ''
          }}
        />
      </label>
      {url && file && (
        <>
          <img alt={file.name} src={url} style={{ width: '100%', objectFit: 'contain' }} />
          <button type="button" onClick={() => useReference.setState({ file: null })}>
            {tr('Remove reference')}
          </button>
        </>
      )}
      <small>{tr('Visible here for this session. Excluded from artwork and exports.')}</small>
    </div>
  )
}
