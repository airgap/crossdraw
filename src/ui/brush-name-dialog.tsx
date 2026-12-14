import { useId, useState } from 'react'
import { createPortal } from 'react-dom'
import { useLabel } from '@/i18n'
import { FocusTrap } from '@/ui/focus-trap'

// In-app replacement for window.prompt, which Electron renderers do not implement.
export function BrushNameDialog({ onSave, onCancel }: { onSave: (name: string) => void; onCancel: () => void }) {
  const tr = useLabel()
  const id = useId()
  const [name, setName] = useState('')
  const [touched, setTouched] = useState(false)
  const trimmed = name.trim()
  const invalid = touched && !trimmed

  const commit = () => {
    if (!trimmed) {
      setTouched(true)
      return
    }
    onSave(trimmed)
  }

  return createPortal(
    <div
      style={overlayStyle}
      onClick={(e) => {
        if (e.target === e.currentTarget) onCancel()
      }}
    >
      <FocusTrap onEscape={onCancel}>
        <div role="dialog" aria-modal="true" aria-labelledby={`${id}-title`} style={dialogStyle}>
          <h2 id={`${id}-title`} style={titleStyle}>
            {tr('Name this brush')}
          </h2>
          <label htmlFor={`${id}-name`} style={labelStyle}>
            {tr('Brush name')}
          </label>
          <input
            id={`${id}-name`}
            type="text"
            value={name}
            required
            aria-invalid={invalid}
            aria-describedby={invalid ? `${id}-error` : undefined}
            onChange={(e) => {
              setName(e.target.value)
              setTouched(true)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                e.preventDefault()
                commit()
              }
            }}
            style={{ ...inputStyle, borderColor: invalid ? 'var(--error)' : 'var(--border-subtle)' }}
          />
          {invalid && (
            <div id={`${id}-error`} role="alert" style={errorStyle}>
              {tr('Enter a brush name')}
            </div>
          )}
          <div style={actionsStyle}>
            <button type="button" onClick={onCancel} style={secondaryBtnStyle}>
              {tr('Cancel')}
            </button>
            <button
              type="button"
              onClick={commit}
              disabled={!trimmed}
              style={{ ...primaryBtnStyle, opacity: trimmed ? 1 : 0.5, cursor: trimmed ? 'pointer' : 'default' }}
            >
              {tr('Save')}
            </button>
          </div>
        </div>
      </FocusTrap>
    </div>,
    document.body,
  )
}

const overlayStyle: React.CSSProperties = {
  position: 'fixed',
  inset: 0,
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  background: 'rgba(0,0,0,0.5)',
  zIndex: 10000,
  fontFamily: 'var(--font-body)',
}

const dialogStyle: React.CSSProperties = {
  background: 'var(--bg-surface)',
  border: '1px solid var(--border-subtle)',
  borderRadius: 'var(--radius-lg, 12px)',
  width: 'min(320px, calc(100vw - 32px))',
  boxSizing: 'border-box',
  padding: '20px 24px',
  boxShadow: '0 16px 48px rgba(0,0,0,0.4)',
  color: 'var(--text-primary)',
}

const titleStyle: React.CSSProperties = { margin: '0 0 16px', fontSize: 16, fontWeight: 600 }

const labelStyle: React.CSSProperties = {
  display: 'block',
  fontSize: 12,
  fontWeight: 500,
  color: 'var(--text-secondary)',
  marginBottom: 4,
}

const inputStyle: React.CSSProperties = {
  width: '100%',
  padding: '6px 10px',
  fontSize: 13,
  border: '1px solid var(--border-subtle)',
  borderRadius: 'var(--radius-md)',
  background: 'var(--bg-base)',
  color: 'var(--text-primary)',
  fontFamily: 'var(--font-body)',
  boxSizing: 'border-box',
}

const errorStyle: React.CSSProperties = { marginTop: 4, fontSize: 11, color: 'var(--error)' }

const actionsStyle: React.CSSProperties = { display: 'flex', justifyContent: 'flex-end', gap: 8, marginTop: 16 }

const primaryBtnStyle: React.CSSProperties = {
  padding: '6px 18px',
  fontSize: 13,
  fontWeight: 600,
  border: 'none',
  borderRadius: 'var(--radius-md)',
  background: 'var(--accent)',
  color: '#fff',
  fontFamily: 'var(--font-body)',
}

const secondaryBtnStyle: React.CSSProperties = {
  padding: '6px 18px',
  fontSize: 13,
  fontWeight: 500,
  border: '1px solid var(--border-subtle)',
  borderRadius: 'var(--radius-md)',
  cursor: 'pointer',
  background: 'var(--bg-surface)',
  color: 'var(--text-primary)',
  fontFamily: 'var(--font-body)',
}
