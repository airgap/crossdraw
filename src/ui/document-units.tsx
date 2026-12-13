import { useEditorStore } from '@/store/editor.store'
import { useMessages } from '@/i18n'
import { documentUnits } from '@/math/units'
import type { DocumentUnit } from '@/types'

export function DocumentUnits() {
  const unit = useEditorStore((s) => s.document.metadata.unit ?? 'px')
  const setUnit = useEditorStore((s) => s.setDocumentUnit)
  const readOnly = useEditorStore((s) => s.readOnlyMode)
  const t = useMessages()
  return (
    <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 11 }}>
      {t.units}
      <select
        aria-label={t.units}
        style={{ background: 'var(--bg-input)', color: 'var(--text-primary)', padding: 4, borderRadius: 5 }}
        value={unit}
        disabled={readOnly}
        onChange={(e) => setUnit(e.target.value as DocumentUnit)}
      >
        {documentUnits.map((u) => (
          <option value={u} key={u}>
            {u}
          </option>
        ))}
      </select>
    </label>
  )
}
