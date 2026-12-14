import { useLanguage, useLabel, translateLabel } from '@/i18n'
import { useState, useEffect, useCallback, useRef } from 'react'
import {
  CLOUD_CONFLICT_MESSAGE,
  getActiveCloudFileId,
  hasCloudConflict,
  useEditorStore,
  type CloudSaveResult,
} from '@/store/editor.store'
import {
  entryTag,
  getCloudConfig,
  getCloudContextKey,
  isCloudConflict,
  setCloudConfig,
  subscribeCloudContext,
  listCloudFiles,
  deleteFile,
  type CloudConfig,
  type CloudFileEntry,
} from '@/cloud/cloud-client'

type ConnectionStatus = 'disconnected' | 'connecting' | 'connected' | 'error'

const STATUS_LABELS: Record<ConnectionStatus, string> = {
  disconnected: 'Not configured',
  connecting: 'Connecting...',
  connected: 'Connected',
  error: 'Error',
}

const STATUS_COLORS: Record<ConnectionStatus, string> = {
  disconnected: 'var(--text-secondary)',
  connecting: '#f39c12',
  connected: '#2ecc71',
  error: '#e74c3c',
}

function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

function formatDate(iso: string, locale: string): string {
  try {
    const d = new Date(iso)
    return d.toLocaleDateString(locale, {
      month: 'short',
      day: 'numeric',
      year: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    })
  } catch {
    return iso
  }
}

export function CloudBrowserPanel() {
  const tr = useLabel()
  const locale = useLanguage((s) => s.locale)
  const [config, setConfig] = useState<CloudConfig>(() => getCloudConfig())
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [files, setFiles] = useState<CloudFileEntry[]>([])
  const [status, setStatus] = useState<ConnectionStatus>('disconnected')
  const [errorMsg, setErrorMsg] = useState('')
  const [busyCount, setBusyCount] = useState(0)
  const loading = busyCount > 0
  const [autoSave, setAutoSave] = useState(false)
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null)
  const autoSaveRef = useRef<ReturnType<typeof setInterval> | null>(null)
  const listSeqRef = useRef(0)

  // Server, API key and signed-in account; every list entry and file id belongs to one.
  // Bumped on auth/config events so the render below recomputes the key from the current identity
  const [, setContextVersion] = useState(0)
  useEffect(
    () =>
      subscribeCloudContext(() => {
        setConfig((prev) => {
          const next = getCloudConfig()
          return next.serverUrl === prev.serverUrl && next.apiKey === prev.apiKey ? prev : next
        })
        setContextVersion((v) => v + 1)
      }),
    [],
  )
  const contextKey = getCloudContextKey(config)
  const contextKeyRef = useRef(contextKey)
  contextKeyRef.current = contextKey

  const activeCloudFileId = useEditorStore((s) => getActiveCloudFileId(s, contextKey))
  const conflict = useEditorStore((s) => hasCloudConflict(s, contextKey))
  const readOnly = useEditorStore((s) => s.readOnlyMode)

  const track = useCallback(async <T,>(work: Promise<T>): Promise<T> => {
    setBusyCount((n) => n + 1)
    try {
      return await work
    } finally {
      setBusyCount((n) => n - 1)
    }
  }, [])

  // Persist config changes
  const handleConfigChange = useCallback(
    (field: keyof CloudConfig, value: string) => {
      const updated = { ...config, [field]: value }
      setConfig(updated)
      setCloudConfig(updated)
    },
    [config],
  )

  // Refresh file list; only the latest request for the current context may update it
  const refresh = useCallback(async () => {
    const seq = ++listSeqRef.current
    if (!config.serverUrl) {
      setStatus('disconnected')
      setFiles([])
      return
    }
    const key = contextKey
    const isCurrent = () => seq === listSeqRef.current && contextKeyRef.current === key && getCloudContextKey() === key
    setStatus('connecting')
    setErrorMsg('')
    await track(
      listCloudFiles(config, key).then(
        (result) => {
          if (!isCurrent()) return
          setFiles(result)
          setStatus('connected')
        },
        (err: unknown) => {
          if (!isCurrent()) return
          setStatus('error')
          setErrorMsg(err instanceof Error ? err.message : String(err))
          setFiles([])
        },
      ),
    )
  }, [config, contextKey, track])

  // A new server, key or account: drop entries from the old one and stop background uploads
  useEffect(() => {
    setFiles([])
    setConfirmDeleteId(null)
    setAutoSave(false)
    void refresh()
  }, [contextKey, refresh])

  // Show an uploaded entry only if it belongs to the account/server currently listed
  const showSaveResult = useCallback((result: CloudSaveResult) => {
    if (result.status !== 'saved' && result.status !== 'stale') return
    if (result.contextKey !== contextKeyRef.current) return
    const { entry } = result
    setFiles((prev) =>
      prev.some((f) => f.id === entry.id) ? prev.map((f) => (f.id === entry.id ? entry : f)) : [...prev, entry],
    )
  }, [])

  // Open a cloud file (the store refuses stale or overwriting loads)
  const handleOpen = useCallback(
    async (entry: CloudFileEntry) => {
      const { isDirty, openFromCloud } = useEditorStore.getState()
      if (isDirty && !confirm(translateLabel('Discard unsaved changes and open this cloud file?'))) return
      await track(openFromCloud(entry.id, { discardChanges: isDirty, expectedContextKey: contextKey }))
    },
    [contextKey, track],
  )

  // Save current document to cloud
  const handleSaveToCloud = useCallback(async () => {
    showSaveResult(await track(useEditorStore.getState().saveToCloud()))
  }, [showSaveResult, track])

  // Conflict: keep local work as a new cloud file (the drawing is then linked to the copy)
  const handleSaveCopy = useCallback(async () => {
    const result = await track(useEditorStore.getState().saveToCloud({ asCopy: true }))
    if (result.status === 'saved') setErrorMsg('')
    showSaveResult(result)
  }, [showSaveResult, track])

  // Conflict: explicitly replace local work with the newer cloud version
  const handleReopen = useCallback(async () => {
    const state = useEditorStore.getState()
    const id = getActiveCloudFileId(state, contextKey)
    if (!id) return
    const discard = translateLabel(
      'Discard your local changes and re-open the newer cloud version? Use Save as Copy to keep them.',
    )
    if (state.isDirty && !confirm(discard)) return
    const result = await track(
      state.openFromCloud(id, { discardChanges: state.isDirty, expectedContextKey: contextKey }),
    )
    if (result.status === 'loaded') setErrorMsg('')
    void refresh()
  }, [contextKey, refresh, track])

  // Delete a file. Conditional on the version listed (or, if the list has no tag, the one this
  // drawing last saw), so a file changed elsewhere since is not deleted unseen.
  const handleDelete = useCallback(
    async (entry: CloudFileEntry) => {
      const { id } = entry
      const key = contextKey
      const state = useEditorStore.getState()
      const ifMatch =
        entryTag(entry) ?? (getActiveCloudFileId(state, key) === id ? (state.cloudLink?.etag ?? null) : null)
      try {
        await track(deleteFile(id, config, key, ifMatch))
        if (getCloudContextKey() !== key) return
        setFiles((prev) => prev.filter((f) => f.id !== id))
        const latest = useEditorStore.getState()
        if (getActiveCloudFileId(latest, key) === id) latest.setCloudFileId(null)
      } catch (err) {
        if (isCloudConflict(err)) {
          alert(
            translateLabel(
              'This cloud file was changed elsewhere and was not deleted. Refresh to see the latest version.',
            ),
          )
          void refresh()
          return
        }
        alert(`${translateLabel('Failed to delete file:')} ${err instanceof Error ? err.message : err}`)
      } finally {
        setConfirmDeleteId(null)
      }
    },
    [config, contextKey, refresh, track],
  )

  // Auto-save only updates the drawing's active link. When there is none (another drawing was
  // opened, the account changed, or the file was deleted/revoked), stop and say so.
  useEffect(() => {
    if (autoSave && !activeCloudFileId) {
      setAutoSave(false)
      setErrorMsg(
        translateLabel('Auto-save stopped: this drawing is not linked to a cloud file here. Use Save to Cloud first.'),
      )
    }
  }, [autoSave, activeCloudFileId])

  // A version conflict stops auto-save; the conflict banner below offers the ways out.
  useEffect(() => {
    if (autoSave && conflict) setAutoSave(false)
  }, [autoSave, conflict])

  // Auto-save toggle (the store skips read-only drawings, stale links and strokes in progress)
  useEffect(() => {
    if (autoSave && status === 'connected') {
      autoSaveRef.current = setInterval(() => {
        void useEditorStore
          .getState()
          .saveToCloud({ auto: true })
          .then((result) => {
            if (result.status === 'error') setErrorMsg(`${translateLabel('Auto-save failed:')} ${result.error}`)
            else if (result.status === 'conflict')
              setErrorMsg(`${translateLabel('Auto-save stopped:')} ${translateLabel(result.reason)}`)
            else if (result.status === 'saved') setErrorMsg('')
            showSaveResult(result)
          })
          .catch((err: unknown) => {
            setErrorMsg(`${translateLabel('Auto-save failed:')} ${err instanceof Error ? err.message : String(err)}`)
          })
      }, 30_000)
    }
    return () => {
      if (autoSaveRef.current) {
        clearInterval(autoSaveRef.current)
        autoSaveRef.current = null
      }
    }
  }, [autoSave, status, showSaveResult])

  const inputStyle: React.CSSProperties = {
    width: '100%',
    padding: '4px 8px',
    background: 'var(--bg-input, #2a2a2a)',
    border: '1px solid var(--border-color, #444)',
    borderRadius: '4px',
    color: 'var(--text-primary, #eee)',
    fontSize: 'var(--font-size-sm, 12px)',
    boxSizing: 'border-box',
  }

  const btnStyle: React.CSSProperties = {
    padding: '4px 10px',
    background: 'var(--bg-button, #3a3a3a)',
    border: '1px solid var(--border-color, #555)',
    borderRadius: '4px',
    color: 'var(--text-primary, #eee)',
    cursor: 'pointer',
    fontSize: 'var(--font-size-sm, 12px)',
  }

  const btnPrimaryStyle: React.CSSProperties = {
    ...btnStyle,
    background: 'var(--accent-color, #3b82f6)',
    border: '1px solid var(--accent-color, #3b82f6)',
    color: '#fff',
  }

  const btnDangerStyle: React.CSSProperties = {
    ...btnStyle,
    background: '#e74c3c',
    border: '1px solid #c0392b',
    color: '#fff',
  }

  return (
    <div style={{ padding: 'var(--space-3, 12px)', fontSize: 'var(--font-size-base, 13px)' }}>
      {/* Connection Status */}
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: '8px',
          marginBottom: '12px',
          padding: '6px 10px',
          background: 'var(--bg-surface, #1e1e1e)',
          borderRadius: '6px',
          border: '1px solid var(--border-color, #333)',
        }}
      >
        <div
          style={{
            width: 8,
            height: 8,
            borderRadius: '50%',
            background: STATUS_COLORS[status],
            flexShrink: 0,
          }}
        />
        <span style={{ flex: 1, color: 'var(--text-secondary, #aaa)' }}>{tr(STATUS_LABELS[status])}</span>
        <button style={btnStyle} onClick={refresh} disabled={loading || !config.serverUrl}>
          {tr('Refresh')}
        </button>
      </div>

      {/* Error message */}
      {errorMsg && (
        <div
          style={{
            marginBottom: '8px',
            padding: '6px 10px',
            background: 'rgba(231, 76, 60, 0.15)',
            borderRadius: '4px',
            color: '#e74c3c',
            fontSize: 'var(--font-size-sm, 12px)',
          }}
        >
          {errorMsg}
        </div>
      )}

      {/* Version conflict: local work is kept; the user picks how to resolve it */}
      {conflict && (
        <div
          role="alert"
          style={{
            marginBottom: '8px',
            padding: '8px 10px',
            background: 'rgba(243, 156, 18, 0.15)',
            border: '1px solid #f39c12',
            borderRadius: '4px',
            fontSize: 'var(--font-size-sm, 12px)',
          }}
        >
          <div style={{ marginBottom: '6px' }}>{tr(CLOUD_CONFLICT_MESSAGE)}</div>
          <div style={{ display: 'flex', gap: '6px' }}>
            <button style={btnPrimaryStyle} onClick={handleSaveCopy} disabled={loading || readOnly}>
              {tr('Save as Copy')}
            </button>
            <button style={btnStyle} onClick={handleReopen} disabled={loading}>
              {tr('Re-open Cloud Version')}
            </button>
          </div>
        </div>
      )}

      {/* Settings (collapsible) */}
      <div style={{ marginBottom: '12px' }}>
        <button
          style={{
            ...btnStyle,
            width: '100%',
            textAlign: 'left',
            display: 'flex',
            justifyContent: 'space-between',
          }}
          onClick={() => setSettingsOpen(!settingsOpen)}
        >
          <span>{tr('Settings')}</span>
          <span>{settingsOpen ? '\u25B2' : '\u25BC'}</span>
        </button>
        {settingsOpen && (
          <div
            style={{
              marginTop: '8px',
              padding: '10px',
              background: 'var(--bg-surface, #1e1e1e)',
              borderRadius: '6px',
              border: '1px solid var(--border-color, #333)',
            }}
          >
            <label style={{ display: 'block', marginBottom: '8px' }}>
              <span style={{ display: 'block', marginBottom: '4px', color: 'var(--text-secondary, #aaa)' }}>
                {tr('Server URL')}
              </span>
              <input
                type="text"
                style={inputStyle}
                value={config.serverUrl}
                onChange={(e) => handleConfigChange('serverUrl', e.target.value)}
                placeholder="http://localhost:3000"
              />
            </label>
            <label style={{ display: 'block' }}>
              <span style={{ display: 'block', marginBottom: '4px', color: 'var(--text-secondary, #aaa)' }}>
                {tr('API Key')}
              </span>
              <input
                type="password"
                style={inputStyle}
                value={config.apiKey}
                onChange={(e) => handleConfigChange('apiKey', e.target.value)}
                placeholder={tr('Leave blank for dev mode')}
              />
            </label>
          </div>
        )}
      </div>

      {/* Actions */}
      <div style={{ display: 'flex', gap: '8px', marginBottom: '12px' }}>
        <button
          style={{ ...btnPrimaryStyle, flex: 1 }}
          onClick={handleSaveToCloud}
          disabled={loading || readOnly || status !== 'connected' || conflict}
        >
          {activeCloudFileId ? tr('Update in Cloud') : tr('Save to Cloud')}
        </button>
        <label
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: '4px',
            cursor: 'pointer',
            color: 'var(--text-secondary, #aaa)',
            fontSize: 'var(--font-size-sm, 12px)',
            whiteSpace: 'nowrap',
          }}
        >
          <input
            type="checkbox"
            checked={autoSave}
            onChange={(e) => setAutoSave(e.target.checked)}
            disabled={readOnly || status !== 'connected' || !activeCloudFileId || conflict}
          />
          {tr('Auto-save')}
        </label>
      </div>

      {/* File list */}
      <div>
        {files.length === 0 && status === 'connected' && (
          <div
            style={{
              textAlign: 'center',
              padding: '20px',
              color: 'var(--text-secondary, #888)',
            }}
          >
            {tr('No files in cloud storage')}
          </div>
        )}
        {files.map((entry) => (
          <div
            key={entry.id}
            style={{
              padding: '8px 10px',
              marginBottom: '4px',
              background:
                activeCloudFileId === entry.id
                  ? 'var(--bg-selected, rgba(59, 130, 246, 0.15))'
                  : 'var(--bg-surface, #1e1e1e)',
              borderRadius: '6px',
              border: `1px solid ${activeCloudFileId === entry.id ? 'var(--accent-color, #3b82f6)' : 'var(--border-color, #333)'}`,
            }}
          >
            <div style={{ fontWeight: 500, marginBottom: '4px', wordBreak: 'break-word' }}>{entry.name}</div>
            <div
              style={{
                display: 'flex',
                justifyContent: 'space-between',
                color: 'var(--text-secondary, #888)',
                fontSize: 'var(--font-size-sm, 11px)',
                marginBottom: '6px',
              }}
            >
              <span>{formatFileSize(entry.size)}</span>
              <span>{formatDate(entry.updatedAt, locale)}</span>
            </div>
            <div style={{ display: 'flex', gap: '6px' }}>
              <button style={btnStyle} onClick={() => handleOpen(entry)} disabled={loading}>
                {tr('Open')}
              </button>
              {confirmDeleteId === entry.id ? (
                <>
                  <button style={btnDangerStyle} onClick={() => handleDelete(entry)} disabled={loading}>
                    {tr('Confirm')}
                  </button>
                  <button style={btnStyle} onClick={() => setConfirmDeleteId(null)}>
                    {tr('Cancel')}
                  </button>
                </>
              ) : (
                <button style={btnStyle} onClick={() => setConfirmDeleteId(entry.id)} disabled={loading}>
                  {tr('Delete')}
                </button>
              )}
            </div>
          </div>
        ))}
      </div>
    </div>
  )
}
