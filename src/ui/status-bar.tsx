import { historyLabel } from '@/i18n/history'
import { toolLabel } from './toolbar'
import {
  draftKey,
  linkWarningNeeded,
  listDrafts,
  prepareDraftExport,
  restoreLastDocument,
  type DraftExport,
  type DraftInfo,
  type RecoveryStatus,
} from '@/io/session-persist'
import { downloadBlob } from '@/io/raster-export'
import { writeArtwork, writeFileCopy } from '@/io/write-artwork'
import {
  collectPortableSettings,
  encodePortableSettings,
  PortableSettingsError,
  type PortablePlatform,
  type PortableSettingsDraft,
} from '@/io/portable-settings'
import { Capacitor } from '@capacitor/core'
import { formatLabel, useLanguage, useMessages, useLabel } from '@/i18n'
import { DocumentUnits } from './document-units'
import { addToast } from '@/ui/toast'
import { useEditorStore } from '@/store/editor.store'
import { useCallback, useEffect, useRef, useState } from 'react'

const statusBtnStyle: React.CSSProperties = {
  background: 'none',
  border: 'none',
  cursor: 'pointer',
  fontSize: 'var(--font-size-xs)',
  padding: '0 var(--space-1)',
  borderRadius: 'var(--radius-sm)',
  height: 18,
  display: 'inline-flex',
  alignItems: 'center',
}

const ZOOM_PRESETS = [25, 50, 75, 100, 150, 200, 400, 800, 1600, 3200, 6400]

function settingsPlatform(): PortablePlatform {
  if (window.electronAPI) return 'electron'
  const platform = Capacitor.getPlatform()
  return platform === 'android' || platform === 'ios' ? platform : 'web'
}

function settingsExportError(error: unknown, tr: (label: string) => string) {
  if (error instanceof PortableSettingsError) {
    if (error.code === 'empty') return tr('There are no changed shortcuts or custom brushes to export.')
    if (error.code === 'storage_unavailable') return tr('Could not read settings on this device.')
    if (error.code === 'too_large') return tr('These settings are too large to export.')
    if (error.code === 'consent_required') return tr('Confirm the export before saving the settings file.')
  }
  return `${tr('Could not export settings.')} ${String(error)}`
}

/** CROW-284: review, then save a local copy of shortcuts, custom brushes and pen dynamics. */
function SettingsMigration() {
  const tr = useLabel()
  const [review, setReview] = useState<PortableSettingsDraft | null>(null)
  const [saving, setSaving] = useState(false)

  function start() {
    try {
      setReview(collectPortableSettings(localStorage, { platform: settingsPlatform() }))
    } catch (error) {
      addToast(settingsExportError(error, tr), 'error')
    }
  }

  async function save() {
    if (!review) return
    setSaving(true)
    try {
      // The user confirmed exactly the reviewed content shown above.
      const file = encodePortableSettings(review, { consent: true })
      if (Capacitor.getPlatform() === 'android') {
        if ((await writeFileCopy(file.buffer, file.fileName, '.json')) === 'cancelled') return
      } else {
        await downloadBlob(new Blob([file.buffer], { type: 'application/json' }), file.fileName)
      }
      setReview(null)
      addToast(tr('Settings export started. Your current settings are unchanged.'), 'success')
    } catch (error) {
      addToast(settingsExportError(error, tr), 'error')
    } finally {
      setSaving(false)
    }
  }

  const summary = review?.summary
  return (
    <section style={{ marginTop: 12, paddingTop: 8, borderTop: '1px solid var(--border-subtle)' }}>
      {!summary ? (
        <button type="button" onClick={start}>
          {tr('Export settings for migration…')}
        </button>
      ) : (
        <div role="group" aria-label={tr('Export settings for migration…')}>
          <p>
            {formatLabel(tr('Shortcut changes: {shortcuts} · Custom brushes: {brushes} · Pen dynamics: {dynamics}'), {
              shortcuts: summary.shortcuts,
              brushes: summary.brushPresets,
              dynamics: summary.dynamics,
            })}
          </p>
          {summary.issues > 0 && (
            <p>
              {formatLabel(tr('{n} damaged or unsupported entries will be left out and listed in the file.'), {
                n: summary.issues,
              })}
            </p>
          )}
          <p>{tr('Crossdraw does not upload this file, and your current settings stay unchanged.')}</p>
          {summary.shortcuts + summary.brushPresets === 0 ? (
            <p>{tr('There are no changed shortcuts or custom brushes to export.')}</p>
          ) : (
            <button type="button" disabled={saving} onClick={save}>
              {tr('Save settings file')}
            </button>
          )}
          <button type="button" disabled={saving} onClick={() => setReview(null)}>
            {tr('Cancel')}
          </button>
        </div>
      )}
    </section>
  )
}

type ExportReview = { draftId: string; previous: boolean; time: number; plan: DraftExport }

/** CROW-284: shown before a draft with linked images is exported, for exactly the revision in `plan`. */
function LinkedExportReview({
  review,
  saving,
  onExport,
  onCancel,
}: {
  review: ExportReview
  saving: boolean
  onExport: () => void
  onCancel: () => void
}) {
  const tr = useLabel()
  const locale = useLanguage((s) => s.locale)
  const { assets, file } = review.plan
  const headingId = `export-review-${review.previous ? 'previous' : 'current'}`
  return (
    <section
      role="group"
      aria-labelledby={headingId}
      style={{ margin: '8px 0', padding: 8, border: '1px solid var(--warning)', borderRadius: 6 }}
    >
      <h3 id={headingId} style={{ margin: '0 0 4px', fontSize: 'var(--font-size-base)' }}>
        {tr('Check linked images before exporting')}
      </h3>
      <p>
        {formatLabel(tr('File: {name} · Saved {time}'), {
          name: file.name,
          time: new Date(review.time).toLocaleString(locale),
        })}
      </p>
      <p style={{ marginBottom: 0 }}>{tr('Saved inside this file')}</p>
      <ul style={{ marginTop: 0 }}>
        <li>{formatLabel(tr('Pixel images: {n}'), { n: assets.pixelImages })}</li>
        <li>{formatLabel(tr('Embedded images: {n}'), { n: assets.embeddedImages })}</li>
        <li>
          {formatLabel(tr('Copies of linked images: {n}'), { n: assets.linkedImages - assets.linkedWithoutCopy })}
        </li>
        {assets.colorProfile && <li>{tr('Color profile: included')}</li>}
      </ul>
      <p style={{ marginBottom: 0 }}>{tr('Not saved in this file')}</p>
      <ul style={{ marginTop: 0 }}>
        <li>{formatLabel(tr('Links to original image files: {n}'), { n: assets.linkedImages })}</li>
        <li>{formatLabel(tr('File access remembered on this device: {n}'), { n: assets.heldAccess })}</li>
      </ul>
      {assets.linkedWithoutCopy > 0 && (
        <p style={{ color: 'var(--warning)' }}>
          {formatLabel(tr('Linked images without a saved copy: {n}. They will look empty until you relink them.'), {
            n: assets.linkedWithoutCopy,
          })}
        </p>
      )}
      <p>
        {tr(
          'Linked images in the exported file will not update from their original files. To update them, relink each image after you open the file. The file keeps the name of each original file, but not access to it.',
        )}
      </p>
      <p>{tr('Crossdraw does not upload this file. This draft and its links stay unchanged on this device.')}</p>
      <button type="button" disabled={saving} onClick={onExport}>
        {tr('Export without links')}
      </button>
      <button type="button" disabled={saving} onClick={onCancel} autoFocus>
        {tr('Cancel')}
      </button>
    </section>
  )
}

function Drafts({ status }: { status: RecoveryStatus }) {
  const locale = useLanguage((s) => s.locale)
  const t = useMessages()
  const states: Record<RecoveryStatus, string> = {
    '': t.drafts,
    Pending: t.pending,
    'Saving draft': t.saving,
    'Draft saved': t.saved,
    'Draft failed': t.failed,
  }
  const [drafts, setDrafts] = useState<DraftInfo[]>([])
  const [opened, setOpened] = useState(0)
  const [review, setReview] = useState<ExportReview | null>(null)
  const [savingReview, setSavingReview] = useState(false)
  // Each request, cancel or reopen invalidates any summary still being prepared.
  const exportRequest = useRef(0)
  const dialog = useRef<HTMLDialogElement>(null)
  const connected = useEditorStore((s) => !!s.collabProvider || s.readOnlyMode)
  const current = draftKey(useEditorStore.getState().document)

  function dismissReview() {
    exportRequest.current++
    setReview(null)
  }

  async function show() {
    dismissReview()
    try {
      setDrafts(await listDrafts())
      setOpened((n) => n + 1)
      dialog.current!.showModal()
    } catch (error) {
      addToast(`${t.listError} ${String(error)}`, 'error')
    }
  }

  async function open(id: string, previous = false) {
    try {
      await restoreLastDocument(id, previous)
      dialog.current!.close()
    } catch (error) {
      dialog.current!.close()
      addToast(`${t.openError} ${String(error)}`, 'error')
    }
  }

  async function saveExport(file: File) {
    if (Capacitor.getPlatform() !== 'android') return await downloadBlob(file, file.name)
    await writeArtwork(await file.arrayBuffer(), file.name)
  }

  async function exportRevision(draft: DraftInfo, previous = false) {
    const request = ++exportRequest.current
    setReview(null)
    try {
      const plan = await prepareDraftExport(draft, previous)
      if (plan) {
        // Drafts without links export exactly as before.
        if (!linkWarningNeeded(plan.assets)) return await saveExport(plan.file)
        if (request !== exportRequest.current) return
        setReview({ draftId: draft.id, previous, time: previous ? draft.previousTime! : draft.time, plan })
        return
      }
      dialog.current!.close()
      addToast(t.exportStale, 'warning')
    } catch (error) {
      dialog.current!.close()
      addToast(`${t.exportError} ${String(error)}`, 'error')
    }
  }

  async function confirmReviewedExport() {
    const shown = review
    if (!shown) return
    // Save the reviewed file itself; re-reading storage could pick up a newer revision.
    const { file } = shown.plan
    exportRequest.current++
    setSavingReview(true)
    const close = () => setReview((now) => (now === shown ? null : now))
    try {
      await saveExport(file)
      close()
    } catch (error) {
      close()
      dialog.current!.close()
      addToast(`${t.exportError} ${String(error)}`, 'error')
    } finally {
      setSavingReview(false)
    }
  }

  function reviewFor(draft: DraftInfo, previous: boolean) {
    if (review?.draftId !== draft.id || review.previous !== previous) return null
    return (
      <LinkedExportReview
        review={review}
        saving={savingReview}
        onExport={confirmReviewedExport}
        onCancel={dismissReview}
      />
    )
  }

  return (
    <>
      <button
        type="button"
        style={{ ...statusBtnStyle, color: status === 'Draft failed' ? 'var(--warning)' : 'inherit' }}
        title={t.draftTitle}
        onClick={show}
      >
        {states[status]}
      </button>
      <dialog
        ref={dialog}
        aria-label={t.draftTitle}
        style={{
          background: 'var(--bg-surface)',
          color: 'var(--text-primary)',
          border: '1px solid var(--border-subtle)',
          borderRadius: 8,
          maxWidth: '90vw',
        }}
      >
        <h2>{t.draftTitle}</h2>
        <p>{t.draftHint}</p>
        {connected && <p>{t.draftConnected}</p>}
        {drafts.length === 0 && <p>{t.draftEmpty}</p>}
        {drafts.map((draft) => (
          <div key={draft.id}>
            <button
              type="button"
              style={{ display: 'block', width: '100%', padding: 12, textAlign: 'left' }}
              disabled={
                connected || draft.id === current || (!draft.memoryOnly && status !== '' && status !== 'Draft saved')
              }
              onClick={() => open(draft.id)}
            >
              {draft.thumbnail && (
                <img src={draft.thumbnail} alt="" style={{ verticalAlign: 'middle', marginRight: 8 }} />
              )}
              {draft.memoryOnly && t.memoryOnly + ' · '}
              {draft.title} · {new Date(draft.time).toLocaleString(locale)}
              {draft.id === current && ' (' + t.current + ')'}
            </button>
            <button
              type="button"
              disabled={connected}
              aria-label={formatLabel(t.exportLabel, {
                title: draft.title,
                time: new Date(draft.time).toLocaleString(locale),
              })}
              onClick={() => exportRevision(draft)}
            >
              {t.export}
            </button>
            {reviewFor(draft, false)}
            {draft.journal?.length ? (
              <details>
                <summary>{t.recent}</summary>
                <ol>
                  {draft.journal.map((edit, index) => (
                    <li key={index}>{edit}</li>
                  ))}
                </ol>
              </details>
            ) : null}
            {draft.previousTime && (
              <>
                {!draft.memoryOnly && (
                  <button
                    type="button"
                    disabled={connected || (status !== '' && status !== 'Draft saved')}
                    onClick={() => open(draft.id, true)}
                  >
                    {t.previous} · {new Date(draft.previousTime).toLocaleString(locale)}
                  </button>
                )}
                <button
                  type="button"
                  disabled={connected}
                  aria-label={formatLabel(t.exportPreviousLabel, {
                    title: draft.title,
                    time: new Date(draft.previousTime).toLocaleString(locale),
                  })}
                  onClick={() => exportRevision(draft, true)}
                >
                  {t.exportPrevious}
                </button>
                {reviewFor(draft, true)}
              </>
            )}
          </div>
        ))}
        <SettingsMigration key={opened} />
        <form method="dialog">
          <button style={{ marginTop: 12 }}>{t.close}</button>
        </form>
      </dialog>
    </>
  )
}

export function StatusBar({ recovery }: { recovery?: RecoveryStatus }) {
  const tr = useLabel()
  const t = useMessages()
  const locale = useLanguage((s) => s.locale)
  useEffect(() => {
    window.document.documentElement.lang = locale
  }, [locale])
  const viewport = useEditorStore((s) => s.viewport)
  const selection = useEditorStore((s) => s.selection)
  const document = useEditorStore((s) => s.document)
  const activeTool = useEditorStore((s) => s.activeTool)
  const setZoom = useEditorStore((s) => s.setZoom)
  const setPan = useEditorStore((s) => s.setPan)
  const zoomToFit = useEditorStore((s) => s.zoomToFit)
  const isDirty = useEditorStore((s) => s.isDirty)
  const touchMode = useEditorStore((s) => s.touchMode)
  const fingerDrawing = useEditorStore((s) => s.fingerDrawing)
  useEffect(() => {
    try {
      useEditorStore.setState({ fingerDrawing: localStorage.getItem('crossdraw:finger-drawing') === 'true' })
    } catch (error) {
      addToast(`${t.readFingerError} ${String(error)}`, 'error')
    }
  }, [])
  const toggleTouchMode = useEditorStore((s) => s.toggleTouchMode)
  const [cursorPos, setCursorPos] = useState({ x: 0, y: 0 })
  const [editingZoom, setEditingZoom] = useState(false)
  const [zoomInput, setZoomInput] = useState('')
  const [zoomDropdownOpen, setZoomDropdownOpen] = useState(false)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [portrait, setPortrait] = useState(() => window.innerHeight > window.innerWidth)
  const settingsRef = useRef<HTMLDivElement>(null)
  const zoomDropdownRef = useRef<HTMLDivElement>(null)
  const rafRef = useRef(0)

  // Track portrait orientation
  useEffect(() => {
    const mql = window.matchMedia('(orientation: portrait)')
    const handler = (e: MediaQueryListEvent) => setPortrait(e.matches)
    mql.addEventListener('change', handler)
    return () => mql.removeEventListener('change', handler)
  }, [])

  useEffect(() => {
    const handler = (e: MouseEvent) => {
      cancelAnimationFrame(rafRef.current)
      rafRef.current = requestAnimationFrame(() => {
        const docX = (e.clientX - viewport.panX) / viewport.zoom
        const docY = (e.clientY - viewport.panY) / viewport.zoom
        setCursorPos({ x: Math.round(docX), y: Math.round(docY) })
      })
    }
    window.addEventListener('mousemove', handler)
    return () => {
      window.removeEventListener('mousemove', handler)
      cancelAnimationFrame(rafRef.current)
    }
  }, [viewport.panX, viewport.panY, viewport.zoom])

  // Close settings dropdown when clicking outside
  useEffect(() => {
    if (!settingsOpen) return
    const handler = (e: MouseEvent) => {
      if (settingsRef.current && !settingsRef.current.contains(e.target as Node)) {
        setSettingsOpen(false)
      }
    }
    window.addEventListener('mousedown', handler)
    return () => window.removeEventListener('mousedown', handler)
  }, [settingsOpen])

  // Close zoom dropdown when clicking outside or pressing Escape
  useEffect(() => {
    if (!zoomDropdownOpen) return
    const handleClick = (e: MouseEvent) => {
      if (zoomDropdownRef.current && !zoomDropdownRef.current.contains(e.target as Node)) {
        setZoomDropdownOpen(false)
      }
    }
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setZoomDropdownOpen(false)
    }
    window.addEventListener('mousedown', handleClick)
    window.addEventListener('keydown', handleKey)
    return () => {
      window.removeEventListener('mousedown', handleClick)
      window.removeEventListener('keydown', handleKey)
    }
  }, [zoomDropdownOpen])

  const layerCount = document.artboards.reduce((sum, a) => sum + a.layers.length, 0)
  const selCount = selection.layerIds.length

  return (
    <div
      style={{
        height: touchMode ? 40 : 24,
        background: 'var(--bg-surface)',
        borderTop: '1px solid var(--border-subtle)',
        display: 'flex',
        alignItems: 'center',
        padding: '0 var(--space-2)',
        fontSize: 'var(--font-size-xs)',
        color: 'var(--text-secondary)',
        gap: touchMode ? 'var(--space-2)' : 'var(--space-4)',
        flexShrink: 0,
      }}
    >
      {touchMode && <TouchUndoRedo />}
      {recovery !== undefined && <Drafts status={recovery} />}
      {!portrait && (
        <span
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: 4,
            color: isDirty ? 'var(--warning)' : 'var(--success)',
          }}
          title={tr(isDirty ? 'Document has unsaved changes' : 'All changes saved')}
        >
          <span style={{ fontSize: 8, lineHeight: 1 }}>●</span>
          {tr(isDirty ? 'Unsaved' : 'Saved')}
        </span>
      )}
      {!portrait && (
        <span style={{ fontFamily: 'var(--font-mono)', letterSpacing: '-0.2px' }}>
          X: {cursorPos.x} Y: {cursorPos.y}
        </span>
      )}
      <button
        aria-label={tr('Zoom Out')}
        onClick={() => setZoom(viewport.zoom / 1.25)}
        className="cd-hoverable"
        style={{ ...statusBtnStyle, color: 'var(--text-secondary)', fontSize: 'var(--font-size-base)' }}
      >
        -
      </button>
      <div ref={zoomDropdownRef} style={{ position: 'relative' }}>
        {editingZoom ? (
          <input
            autoFocus
            style={{
              width: 42,
              fontSize: 'var(--font-size-xs)',
              background: 'var(--bg-input)',
              border: '1px solid var(--border-default)',
              color: 'var(--text-primary)',
              borderRadius: 'var(--radius-sm)',
              padding: '0 var(--space-1)',
              textAlign: 'center',
              height: 18,
            }}
            value={zoomInput}
            onChange={(e) => setZoomInput(e.target.value)}
            onBlur={() => {
              const val = parseInt(zoomInput, 10)
              if (!isNaN(val) && val > 0) setZoom(val / 100)
              setEditingZoom(false)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                const val = parseInt(zoomInput, 10)
                if (!isNaN(val) && val > 0) setZoom(val / 100)
                setEditingZoom(false)
              } else if (e.key === 'Escape') {
                setEditingZoom(false)
              }
            }}
          />
        ) : (
          <span
            style={{
              cursor: 'pointer',
              minWidth: 36,
              textAlign: 'center',
              fontFamily: 'var(--font-mono)',
              borderRadius: 'var(--radius-sm)',
              padding: '0 2px',
            }}
            onClick={() => setZoomDropdownOpen(!zoomDropdownOpen)}
            onDoubleClick={(e) => {
              e.stopPropagation()
              setZoomDropdownOpen(false)
              setEditingZoom(true)
              setZoomInput(String(Math.round(viewport.zoom * 100)))
            }}
            className="cd-hoverable"
          >
            {Math.round(viewport.zoom * 100)}%
          </span>
        )}
        {zoomDropdownOpen && (
          <div
            style={{
              position: 'absolute',
              bottom: '100%',
              left: '50%',
              transform: 'translateX(-50%)',
              marginBottom: 4,
              background: 'var(--bg-overlay)',
              border: '1px solid var(--border-default)',
              borderRadius: 'var(--radius-lg)',
              padding: '4px 0',
              minWidth: 140,
              boxShadow: '0 8px 32px rgba(0,0,0,0.3)',
              zIndex: 1000,
            }}
          >
            {ZOOM_PRESETS.map((preset) => {
              const currentZoomPct = Math.round(viewport.zoom * 100)
              const isActive = currentZoomPct === preset
              return (
                <button
                  key={preset}
                  onClick={() => {
                    setZoom(preset / 100)
                    setZoomDropdownOpen(false)
                  }}
                  className="cd-hoverable"
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    width: '100%',
                    padding: '5px 12px',
                    border: 'none',
                    background: isActive ? 'var(--accent)' : 'transparent',
                    color: isActive ? '#fff' : 'var(--text-primary)',
                    cursor: 'pointer',
                    fontSize: 11,
                    textAlign: 'left',
                    gap: 8,
                  }}
                >
                  <span style={{ width: 14, textAlign: 'center', fontSize: 10 }}>{isActive ? '\u2713' : ''}</span>
                  {preset}%
                </button>
              )
            })}
            <div style={{ height: 1, background: 'var(--border-subtle)', margin: '4px 0' }} />
            <button
              onClick={() => {
                const canvas = window.document.querySelector<HTMLElement>('#canvas, [data-viewport]')
                if (canvas) {
                  const rect = canvas.getBoundingClientRect()
                  zoomToFit(rect.width, rect.height)
                }
                setZoomDropdownOpen(false)
              }}
              className="cd-hoverable"
              style={{
                display: 'flex',
                alignItems: 'center',
                width: '100%',
                padding: '5px 12px',
                border: 'none',
                background: 'transparent',
                color: 'var(--text-primary)',
                cursor: 'pointer',
                fontSize: 11,
                textAlign: 'left',
                gap: 8,
              }}
            >
              <span style={{ width: 14 }} />
              {tr('Fit to Window')}
            </button>
            <button
              onClick={() => {
                setZoomDropdownOpen(false)
                setEditingZoom(true)
                setZoomInput(String(Math.round(viewport.zoom * 100)))
              }}
              className="cd-hoverable"
              style={{
                display: 'flex',
                alignItems: 'center',
                width: '100%',
                padding: '5px 12px',
                border: 'none',
                background: 'transparent',
                color: 'var(--text-primary)',
                cursor: 'pointer',
                fontSize: 11,
                textAlign: 'left',
                gap: 8,
              }}
            >
              <span style={{ width: 14 }} />
              {tr('Custom...')}
            </button>
          </div>
        )}
      </div>
      <button
        aria-label={tr('Zoom In')}
        onClick={() => setZoom(viewport.zoom * 1.25)}
        className="cd-hoverable"
        style={{ ...statusBtnStyle, color: 'var(--text-secondary)', fontSize: 'var(--font-size-base)' }}
      >
        +
      </button>
      {!portrait && (
        <button
          onClick={() => {
            setZoom(1)
            setPan(0, 0)
          }}
          title={tr('Reset zoom')}
          className="cd-hoverable"
          style={{ ...statusBtnStyle, color: 'var(--text-secondary)', fontSize: 9 }}
        >
          1:1
        </button>
      )}
      {!portrait && (
        <span style={{ fontWeight: 'var(--font-weight-medium)', textTransform: 'uppercase', letterSpacing: '0.5px' }}>
          {locale === 'en' ? activeTool : tr(toolLabel(activeTool))}
        </span>
      )}
      <span style={{ flex: 1 }} />
      {!portrait && (
        <span>
          {selCount > 0
            ? tr('{n} selected').replace('{n}', String(selCount))
            : tr(layerCount === 1 ? '{n} layer' : '{n} layers').replace('{n}', String(layerCount))}
        </span>
      )}
      {!portrait && (
        <span>
          {document.artboards.length} {tr(document.artboards.length === 1 ? 'artboard' : 'artboards')}
        </span>
      )}

      {/* Settings gear button with dropdown */}
      <div ref={settingsRef} style={{ position: 'relative' }}>
        <button
          onClick={() => setSettingsOpen(!settingsOpen)}
          title={t.settings}
          className="cd-hoverable"
          style={{
            ...statusBtnStyle,
            color: settingsOpen ? 'var(--accent)' : 'var(--text-secondary)',
          }}
        >
          <svg
            width="12"
            height="12"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
          </svg>
        </button>
        {settingsOpen && (
          <div
            style={{
              position: 'absolute',
              bottom: '100%',
              right: 0,
              marginBottom: 4,
              background: 'var(--bg-overlay)',
              border: '1px solid var(--border-default)',
              borderRadius: 'var(--radius-lg)',
              padding: '6px 0',
              minWidth: 180,
              boxShadow: '0 8px 32px rgba(0,0,0,0.3)',
              zIndex: 1000,
            }}
          >
            <div style={{ padding: '6px 12px' }}>
              <DocumentUnits />
            </div>
            <label
              className="cd-hoverable"
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                padding: '6px 12px',
                cursor: 'pointer',
                fontSize: 11,
                color: 'var(--text-primary)',
              }}
            >
              <input
                type="checkbox"
                checked={touchMode}
                onChange={toggleTouchMode}
                style={{ accentColor: 'var(--accent)', width: 14, height: 14, cursor: 'pointer' }}
              />
              <span>{t.touchMode}</span>
              {touchMode && (
                <svg
                  width="10"
                  height="10"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="3"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  style={{ marginLeft: 'auto', color: 'var(--accent)' }}
                >
                  <polyline points="20 6 9 17 4 12" />
                </svg>
              )}
            </label>
            {touchMode && (
              <label
                className="cd-hoverable"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  padding: '8px 12px',
                  fontSize: 11,
                  cursor: 'pointer',
                }}
              >
                <input
                  type="checkbox"
                  checked={fingerDrawing}
                  onChange={(event) => {
                    const enabled = event.target.checked
                    useEditorStore.setState({ fingerDrawing: enabled })
                    try {
                      localStorage.setItem('crossdraw:finger-drawing', String(enabled))
                    } catch (error) {
                      addToast(`${t.writeFingerError} ${String(error)}`, 'error')
                    }
                  }}
                />
                {t.finger}
              </label>
            )}
            <div style={{ height: 1, background: 'var(--border-subtle)', margin: '4px 0' }} />
            <div style={{ padding: '4px 12px', fontSize: 9, color: 'var(--text-secondary)' }}>
              {touchMode && !fingerDrawing ? t.penHint : t.touchHint}
            </div>
          </div>
        )}
      </div>
    </div>
  )
}

// ---------------------------------------------------------------------------
// Touch undo/redo buttons with long-press history dropdown
// ---------------------------------------------------------------------------

const LONG_PRESS_MS = 400

const touchUndoBtnStyle: React.CSSProperties = {
  display: 'inline-flex',
  alignItems: 'center',
  justifyContent: 'center',
  width: 36,
  height: 32,
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-sm)',
  background: 'var(--bg-input)',
  cursor: 'pointer',
  touchAction: 'manipulation',
  WebkitTapHighlightColor: 'transparent',
}

function TouchUndoRedo() {
  const tr = useLabel()
  const undo = useEditorStore((s) => s.undo)
  const redo = useEditorStore((s) => s.redo)
  const canUndo = useEditorStore((s) => s.canUndo())
  const canRedo = useEditorStore((s) => s.canRedo())
  const history = useEditorStore((s) => s.history)
  const historyIndex = useEditorStore((s) => s.historyIndex)
  const [showHistory, setShowHistory] = useState(false)
  const longPressRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const didLongPressRef = useRef(false)
  const containerRef = useRef<HTMLDivElement>(null)

  // Close dropdown on outside tap
  useEffect(() => {
    if (!showHistory) return
    const handler = (e: PointerEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        setShowHistory(false)
      }
    }
    window.addEventListener('pointerdown', handler)
    return () => window.removeEventListener('pointerdown', handler)
  }, [showHistory])

  const clearLongPress = useCallback(() => {
    if (longPressRef.current !== null) {
      clearTimeout(longPressRef.current)
      longPressRef.current = null
    }
  }, [])

  const handleUndoDown = useCallback((e: React.PointerEvent) => {
    e.preventDefault()
    didLongPressRef.current = false
    longPressRef.current = setTimeout(() => {
      longPressRef.current = null
      didLongPressRef.current = true
      setShowHistory(true)
    }, LONG_PRESS_MS)
  }, [])

  const handleUndoUp = useCallback(() => {
    clearLongPress()
    if (!didLongPressRef.current && canUndo) {
      undo()
    }
  }, [clearLongPress, canUndo, undo])

  const handleUndoCancel = useCallback(() => {
    clearLongPress()
  }, [clearLongPress])

  const jumpTo = useCallback((targetIndex: number) => {
    const current = useEditorStore.getState().historyIndex
    const u = useEditorStore.getState().undo
    const r = useEditorStore.getState().redo
    if (targetIndex < current) {
      for (let i = current; i > targetIndex; i--) u()
    } else if (targetIndex > current) {
      for (let i = current; i < targetIndex; i++) r()
    }
    setShowHistory(false)
  }, [])

  return (
    <div ref={containerRef} style={{ display: 'flex', gap: 2, position: 'relative' }}>
      {/* Undo button — long press opens history */}
      <button
        onPointerDown={handleUndoDown}
        onPointerUp={handleUndoUp}
        onPointerCancel={handleUndoCancel}
        onPointerLeave={handleUndoCancel}
        disabled={!canUndo && !history.length}
        style={{
          ...touchUndoBtnStyle,
          color: canUndo ? 'var(--text-primary)' : 'var(--text-disabled)',
          opacity: canUndo ? 1 : 0.4,
          borderTopRightRadius: 0,
          borderBottomRightRadius: 0,
        }}
        title={tr('Undo (hold for history)')}
      >
        <svg
          width="16"
          height="16"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <polyline points="1 4 1 10 7 10" />
          <path d="M3.51 15a9 9 0 1 0 2.13-9.36L1 10" />
        </svg>
      </button>

      {/* Redo button */}
      <button
        onPointerUp={() => canRedo && redo()}
        disabled={!canRedo}
        style={{
          ...touchUndoBtnStyle,
          color: canRedo ? 'var(--text-primary)' : 'var(--text-disabled)',
          opacity: canRedo ? 1 : 0.4,
          borderTopLeftRadius: 0,
          borderBottomLeftRadius: 0,
          borderLeft: 'none',
        }}
        title={tr('Redo')}
      >
        <svg
          width="16"
          height="16"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <polyline points="23 4 23 10 17 10" />
          <path d="M20.49 15a9 9 0 1 1-2.13-9.36L23 10" />
        </svg>
      </button>

      {/* History dropdown */}
      {showHistory && (
        <div
          style={{
            position: 'absolute',
            bottom: '100%',
            left: 0,
            marginBottom: 4,
            background: 'var(--bg-overlay)',
            border: '1px solid var(--border-default)',
            borderRadius: 'var(--radius-lg)',
            padding: '4px 0',
            minWidth: 200,
            maxWidth: 280,
            maxHeight: 320,
            overflowY: 'auto',
            boxShadow: '0 8px 32px rgba(0,0,0,0.3)',
            zIndex: 1000,
            WebkitOverflowScrolling: 'touch',
          }}
        >
          {/* Initial state */}
          <HistoryDropdownItem
            label={tr('Initial State')}
            isActive={historyIndex === -1}
            isFuture={false}
            onTap={() => jumpTo(-1)}
          />
          {history.map((entry, i) => (
            <HistoryDropdownItem
              key={i}
              label={historyLabel(entry.description, tr)}
              isActive={i === historyIndex}
              isFuture={i > historyIndex}
              onTap={() => jumpTo(i)}
            />
          ))}
          {history.length === 0 && (
            <div style={{ padding: '12px 16px', fontSize: 11, color: 'var(--text-secondary)', textAlign: 'center' }}>
              {tr('No history yet')}
            </div>
          )}
        </div>
      )}
    </div>
  )
}

function HistoryDropdownItem({
  label,
  isActive,
  isFuture,
  onTap,
}: {
  label: string
  isActive: boolean
  isFuture: boolean
  onTap: () => void
}) {
  return (
    <button
      onPointerUp={onTap}
      style={{
        display: 'block',
        width: '100%',
        textAlign: 'left',
        padding: '8px 12px',
        border: 'none',
        background: isActive ? 'var(--accent)' : 'transparent',
        color: isActive ? '#fff' : isFuture ? 'var(--text-disabled)' : 'var(--text-primary)',
        opacity: isFuture ? 0.5 : 1,
        fontSize: 12,
        cursor: 'pointer',
        overflow: 'hidden',
        textOverflow: 'ellipsis',
        whiteSpace: 'nowrap',
        touchAction: 'manipulation',
      }}
    >
      {label}
    </button>
  )
}
