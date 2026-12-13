import { useLabel } from '@/i18n'
import { useState, useEffect, useCallback } from 'react'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import { exportArtboardToBlob, downloadBlob } from '@/io/raster-export'
import { downloadSVG } from '@/io/svg-export'
import {
  type ExportSettings,
  type ExportFormatType,
  type ExportRegion,
  loadExportSettings,
  saveExportSettings,
  performExport,
  printerBytes,
  formatFileSize,
  estimateExportDimensions,
} from '@/ui/quick-export'
import { addToast } from '@/ui/toast'
import { writeFileCopy } from '@/io/write-artwork'
import { FocusTrap } from '@/ui/focus-trap'

const FORMAT_TABS: ExportFormatType[] = ['png', 'jpeg', 'svg', 'pdf', 'webp', 'tiff']
const SCALE_OPTIONS = [0.5, 1, 2, 3, 4]
const DPI_OPTIONS = [72, 150, 300]
const SVG_PRECISION_OPTIONS = [1, 2, 3, 4, 5, 6]

export function ExportModal() {
  const tr = useLabel()
  const showExportModal = useEditorStore((s) => s.showExportModal)
  const closeExportModal = useEditorStore((s) => s.closeExportModal)
  const doc = useEditorStore((s) => s.document)
  const selection = useEditorStore((s) => s.selection)

  const [settings, setSettings] = useState<ExportSettings>(() => loadExportSettings())
  const [previewUrl, setPreviewUrl] = useState<string | null>(null)
  const [previewSize, setPreviewSize] = useState<number>(0)
  const [exporting, setExporting] = useState(false)
  const [previewError, setPreviewError] = useState('')
  const printing = settings.printCMYK && (settings.format === 'tiff' || settings.format === 'pdf')

  const artboard = getActiveArtboard()
  const artboardW = artboard?.width ?? 1920
  const artboardH = artboard?.height ?? 1080

  const dims = estimateExportDimensions(settings, artboardW, artboardH)

  // Update settings helper
  const update = useCallback(
    (partial: Partial<ExportSettings>) => {
      setSettings((prev) => {
        const next = { ...prev, ...partial }

        // Handle linked dimensions
        if (next.linkedDimensions && partial.width && prev.width) {
          const ratio = artboardH / artboardW
          next.height = Math.round(partial.width * ratio)
        } else if (next.linkedDimensions && partial.height && prev.height) {
          const ratio = artboardW / artboardH
          next.width = Math.round(partial.height * ratio)
        }

        return next
      })
    },
    [artboardW, artboardH],
  )

  // Generate preview when settings change
  useEffect(() => {
    if (!showExportModal) return
    if (!artboard) return

    let active = true
    let url: string | undefined
    setPreviewUrl(null)
    setPreviewSize(0)
    setPreviewError('')
    const timer = setTimeout(async () => {
      try {
        const printerProfile = await printerBytes(settings)
        if (!active) return
        const previewScale = Math.min(1, 300 / Math.max(artboardW, artboardH))
        const managed = !printerProfile && settings.embedICC && ['png', 'pdf', 'tiff'].includes(settings.format)
        const previewDoc =
          managed && settings.profile && settings.profile !== 'document'
            ? { ...doc, metadata: { ...doc.metadata, colorspace: settings.profile, iccProfile: undefined } }
            : doc
        const previewBlob = await exportArtboardToBlob(
          previewDoc,
          { format: 'png', scale: previewScale, embedICC: managed, printerProfile },
          artboard.id,
        )
        if (!active) return
        url = URL.createObjectURL(previewBlob)
        setPreviewUrl(url)
        // A full print run can render several high-DPI pages just to estimate the file size.
        if (!printerProfile) {
          const actualBlob = await performExport(settings, artboard.id)
          if (active) setPreviewSize(actualBlob.size)
        }
      } catch (err) {
        if (active) setPreviewError(err instanceof Error ? err.message : String(err))
      }
    }, 200)

    return () => {
      active = false
      clearTimeout(timer)
      if (url) URL.revokeObjectURL(url)
    }
  }, [showExportModal, settings, artboard, doc, artboardW, artboardH])

  if (!showExportModal) return null

  const handleExport = async () => {
    if (!artboard) return
    setExporting(true)
    try {
      const blob = await performExport(settings, artboard.id)
      saveExportSettings(settings)
      const title = doc.metadata.title || 'Untitled'
      const scaleSuffix = settings.scale !== 1 ? `@${settings.scale}x` : ''
      const extMap: Record<ExportFormatType, string> = {
        png: 'png',
        tiff: 'tiff',
        jpeg: 'jpg',
        svg: 'svg',
        pdf: 'pdf',
        webp: 'webp',
      }
      const filename = `${title}${scaleSuffix}.${extMap[settings.format]}`

      if (settings.format === 'svg') {
        const text = await blob.text()
        downloadSVG(text, filename)
      } else if (settings.format === 'pdf') {
        await writeFileCopy(await blob.arrayBuffer(), filename, '.pdf')
      } else {
        await downloadBlob(blob, filename)
      }
    } catch (err) {
      if (err instanceof Error && err.name === 'AbortError') return
      addToast(`${tr('Export failed:')} ${err instanceof Error ? err.message : err}`, 'error')
    } finally {
      setExporting(false)
    }
  }

  const handleCopyToClipboard = async () => {
    if (!artboard) return
    if (settings.format === 'svg' || settings.format === 'pdf') {
      console.warn('Copy to clipboard only supports raster formats')
      return
    }
    setExporting(true)
    try {
      saveExportSettings(settings)
      // Always copy as PNG for clipboard
      const blob = await exportArtboardToBlob(doc, { format: 'png', scale: settings.scale }, artboard.id)
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })])
      addToast(tr('Copied to clipboard'), 'success')
    } catch (err) {
      addToast(`${tr('Copy to clipboard failed:')} ${String(err)}`, 'error')
    } finally {
      setExporting(false)
    }
  }

  const canCopyToClipboard = !printing && settings.format !== 'svg' && settings.format !== 'pdf'

  return (
    <div style={overlayStyle} onClick={closeExportModal}>
      <FocusTrap onEscape={closeExportModal}>
        <div
          role="dialog"
          aria-modal="true"
          aria-label={tr('Export')}
          style={modalStyle}
          onClick={(e) => e.stopPropagation()}
        >
          {/* Header */}
          <div style={headerStyle}>
            <span style={{ fontSize: 16, fontWeight: 600 }}>{tr('Export')}</span>
            <button aria-label={tr('Close')} style={closeButtonStyle} onClick={closeExportModal}>
              &#x2715;
            </button>
          </div>

          <div style={bodyStyle}>
            {/* Left panel: options */}
            <div style={leftPanelStyle}>
              {/* Format tabs */}
              <div style={sectionStyle}>
                <label style={labelStyle}>{tr('Format')}</label>
                <div style={tabRowStyle}>
                  {FORMAT_TABS.map((fmt) => (
                    <button
                      key={fmt}
                      style={{
                        ...tabButtonStyle,
                        ...(settings.format === fmt ? tabButtonActiveStyle : {}),
                      }}
                      onClick={() => update({ format: fmt })}
                    >
                      {fmt.toUpperCase()}
                    </button>
                  ))}
                </div>
              </div>

              {/* Format-specific options */}
              {(settings.format === 'png' || settings.format === 'tiff') && (
                <PNGOptions
                  settings={settings}
                  update={update}
                  dims={dims}
                  artboardW={artboardW}
                  artboardH={artboardH}
                />
              )}
              {settings.format === 'jpeg' && <JPEGOptions settings={settings} update={update} />}
              {settings.format === 'svg' && <SVGOptions settings={settings} update={update} />}
              {settings.format === 'pdf' && <PDFOptions settings={settings} update={update} />}
              {(settings.format === 'pdf' || settings.format === 'tiff') && (
                <div style={sectionStyle}>
                  <label style={labelStyle}>
                    <input
                      type="checkbox"
                      checked={!!printing}
                      onChange={(e) => update({ printCMYK: e.target.checked })}
                    />
                    {tr('Convert to CMYK for print')}
                  </label>
                  {printing && (
                    <>
                      <label htmlFor="printer-icc" style={labelStyle}>
                        {tr('CMYK printer ICC profile')}
                      </label>
                      <input
                        id="printer-icc"
                        type="file"
                        accept=".icc,.icm"
                        onChange={(e) => update({ printer: e.target.files?.[0] })}
                      />
                      <small>
                        {settings.printer?.name} ·{' '}
                        {tr(
                          'Converts from document RGB using relative colorimetric intent. Embeds the printer profile and flattens onto white paper.',
                        )}
                      </small>
                      {settings.format === 'pdf' && (
                        <>
                          <label style={labelStyle}>
                            <input
                              type="checkbox"
                              checked={!!settings.pdfX4}
                              onChange={(e) => update({ pdfX4: e.target.checked })}
                            />
                            {tr('Prepare PDF/X-4')}
                          </label>
                          <small>
                            {tr(
                              settings.pdfX4
                                ? 'Flattened CMYK at {dpi} DPI. Trim equals page size. Verify with your print provider.'
                                : 'Raster PDF at {dpi} DPI. No PDF/X certification.',
                            ).replace('{dpi}', String(settings.pdfDPI))}
                          </small>
                        </>
                      )}
                    </>
                  )}
                </div>
              )}
              {!printing && ['png', 'pdf', 'tiff'].includes(settings.format) && (
                <div style={sectionStyle}>
                  <ToggleRow
                    label="Embed ICC profile"
                    checked={settings.embedICC}
                    onChange={(v) => update({ embedICC: v })}
                  />
                  {settings.embedICC && (
                    <>
                      <label style={labelStyle} htmlFor="profile">
                        {tr('Assign profile to exported colors')}
                      </label>
                      <select
                        id="profile"
                        style={selectStyle}
                        value={settings.profile ?? 'document'}
                        onChange={(e) => update({ profile: e.target.value as ExportSettings['profile'] })}
                      >
                        <option value="document">{tr('Document profile')}</option>
                        <option value="srgb">sRGB</option>
                        <option value="p3">Display P3</option>
                        <option value="adobe-rgb">Adobe RGB</option>
                      </select>
                      <small>{tr('Assignment keeps the RGB values. The preview uses the selected profile.')}</small>
                    </>
                  )}
                </div>
              )}
              {settings.format === 'webp' && <WebPOptions settings={settings} update={update} />}

              {/* Export region */}
              <div style={sectionStyle}>
                <label style={labelStyle}>{tr('Export Region')}</label>
                <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                  {(
                    [
                      ['artboard', 'Full Artboard'],
                      ['selection', 'Selection'],
                      ['all-artboards', 'All Artboards'],
                    ] as [ExportRegion, string][]
                  ).map(([value, label]) => (
                    <label key={value} style={radioLabelStyle}>
                      <input
                        type="radio"
                        name="export-region"
                        checked={settings.region === value}
                        onChange={() => update({ region: value })}
                        disabled={value === 'selection' && selection.layerIds.length === 0}
                        style={{ accentColor: 'var(--accent)' }}
                      />
                      <span>{tr(label)}</span>
                    </label>
                  ))}
                </div>
              </div>
            </div>

            {/* Right panel: preview */}
            <div style={rightPanelStyle}>
              <div style={previewContainerStyle}>
                {previewError ? (
                  <div role="alert" style={{ padding: 14 }}>
                    {previewError}
                  </div>
                ) : previewUrl ? (
                  <img
                    src={previewUrl}
                    alt={tr(printing ? 'CMYK soft proof' : 'Export preview')}
                    style={{
                      maxWidth: '100%',
                      maxHeight: '100%',
                      objectFit: 'contain',
                      imageRendering: 'auto',
                    }}
                  />
                ) : (
                  <div style={{ color: 'var(--text-secondary)', fontSize: 13 }}>{tr('Generating preview...')}</div>
                )}
              </div>

              {/* File size estimate */}
              <div style={fileSizeStyle}>
                {printing && previewUrl && (
                  <span>
                    {tr('CMYK soft proof')} · {settings.printer?.name} → {tr('sRGB display')}
                  </span>
                )}
                {previewSize > 0 && (
                  <>
                    <span>
                      {tr('Estimated size:')} {formatFileSize(previewSize)}
                    </span>
                    <span style={{ marginLeft: 12, color: 'var(--text-secondary)' }}>
                      {dims.width} x {dims.height}px
                    </span>
                  </>
                )}
              </div>
            </div>
          </div>

          {/* Footer actions */}
          <div style={footerStyle}>
            <button style={cancelButtonStyle} onClick={closeExportModal}>
              {tr('Cancel')}
            </button>
            <div style={{ display: 'flex', gap: 8 }}>
              {canCopyToClipboard && (
                <button
                  style={secondaryButtonStyle}
                  onClick={exporting ? undefined : handleCopyToClipboard}
                  aria-disabled={exporting}
                >
                  {tr('Copy to Clipboard')}
                </button>
              )}
              <button
                style={primaryButtonStyle}
                onClick={exporting ? undefined : handleExport}
                aria-disabled={exporting}
                disabled={!!(printing && (!previewUrl || previewError))}
              >
                {tr(exporting ? 'Exporting...' : 'Export')}
              </button>
            </div>
          </div>
        </div>
      </FocusTrap>
    </div>
  )
}

// ────────────────────── Format Option Sub-Components ──────────────────────

function PNGOptions({
  settings,
  update,
  dims,
}: {
  settings: ExportSettings
  update: (p: Partial<ExportSettings>) => void
  dims: { width: number; height: number }
  artboardW: number
  artboardH: number
}) {
  const tr = useLabel()
  return (
    <>
      <div style={sectionStyle}>
        <label style={labelStyle}>{tr('Scale')}</label>
        <select
          aria-label={tr('Scale')}
          value={settings.scale}
          onChange={(e) => update({ scale: Number(e.target.value), width: null, height: null })}
          style={selectStyle}
        >
          {SCALE_OPTIONS.map((s) => (
            <option key={s} value={s}>
              {s}x
            </option>
          ))}
        </select>
      </div>

      <div style={sectionStyle}>
        <label style={labelStyle}>{tr('Dimensions')}</label>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
          <input
            type="number"
            aria-label={tr('Width')}
            value={settings.width ?? dims.width}
            onChange={(e) => update({ width: Number(e.target.value) || null })}
            style={{ ...inputStyle, width: 80 }}
            min={1}
          />
          <button
            style={{
              ...linkButtonStyle,
              color: settings.linkedDimensions ? 'var(--accent)' : 'var(--text-muted)',
            }}
            onClick={() => update({ linkedDimensions: !settings.linkedDimensions })}
            title={tr(settings.linkedDimensions ? 'Linked' : 'Unlinked')}
          >
            {settings.linkedDimensions ? '\u{1F517}' : '\u2013'}
          </button>
          <input
            type="number"
            aria-label={tr('Height')}
            value={settings.height ?? dims.height}
            onChange={(e) => update({ height: Number(e.target.value) || null })}
            style={{ ...inputStyle, width: 80 }}
            min={1}
          />
        </div>
      </div>

      {!(settings.printCMYK && settings.format === 'tiff') && (
        <div style={sectionStyle}>
          <ToggleRow label="Transparency" checked={settings.transparent} onChange={(v) => update({ transparent: v })} />
        </div>
      )}
    </>
  )
}

function JPEGOptions({ settings, update }: { settings: ExportSettings; update: (p: Partial<ExportSettings>) => void }) {
  const tr = useLabel()
  return (
    <>
      <div style={sectionStyle}>
        <label style={labelStyle}>
          {tr('Quality:')} {settings.quality}
        </label>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <input
            type="range"
            min={0}
            max={100}
            aria-label={tr('Quality')}
            value={settings.quality}
            onChange={(e) => update({ quality: Number(e.target.value) })}
            style={{ flex: 1, accentColor: 'var(--accent)' }}
          />
          <span style={{ fontSize: 12, color: 'var(--text-secondary)', minWidth: 28, textAlign: 'right' }}>
            {settings.quality}
          </span>
        </div>
      </div>

      <div style={sectionStyle}>
        <label style={labelStyle}>{tr('Scale')}</label>
        <select
          aria-label={tr('Scale')}
          value={settings.scale}
          onChange={(e) => update({ scale: Number(e.target.value) })}
          style={selectStyle}
        >
          {SCALE_OPTIONS.map((s) => (
            <option key={s} value={s}>
              {s}x
            </option>
          ))}
        </select>
      </div>

      <div style={sectionStyle}>
        <ToggleRow label="Progressive" checked={settings.progressive} onChange={(v) => update({ progressive: v })} />
      </div>
    </>
  )
}

function SVGOptions({ settings, update }: { settings: ExportSettings; update: (p: Partial<ExportSettings>) => void }) {
  const tr = useLabel()
  return (
    <>
      <div style={sectionStyle}>
        <label style={labelStyle}>{tr('Decimal Precision')}</label>
        <select
          aria-label={tr('Decimal Precision')}
          value={settings.svgPrecision}
          onChange={(e) => update({ svgPrecision: Number(e.target.value) })}
          style={selectStyle}
        >
          {SVG_PRECISION_OPTIONS.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
      </div>

      <div style={sectionStyle}>
        <ToggleRow label="Minify" checked={settings.svgMinify} onChange={(v) => update({ svgMinify: v })} />
      </div>

      <div style={sectionStyle}>
        <ToggleRow
          label="Embed Fonts"
          checked={settings.svgEmbedFonts}
          onChange={(v) => update({ svgEmbedFonts: v, svgOutlineFonts: false })}
        />
        <ToggleRow
          label="Convert text to outlines"
          checked={!!settings.svgOutlineFonts}
          onChange={(v) => update({ svgOutlineFonts: v, svgEmbedFonts: false })}
        />
      </div>
    </>
  )
}

function PDFOptions({ settings, update }: { settings: ExportSettings; update: (p: Partial<ExportSettings>) => void }) {
  const tr = useLabel()
  return (
    <div style={sectionStyle}>
      <label style={labelStyle}>{tr('DPI for rasterized pages')}</label>
      {!settings.printCMYK && (
        <small>
          {tr('Pages with masks, clipping, effects or advanced blends may be flattened. Text uses subset fonts.')}
        </small>
      )}
      <select
        aria-label={tr('DPI for rasterized pages')}
        value={settings.pdfDPI}
        onChange={(e) => update({ pdfDPI: Number(e.target.value) })}
        style={selectStyle}
      >
        {DPI_OPTIONS.map((d) => (
          <option key={d} value={d}>
            {d}
          </option>
        ))}
      </select>
    </div>
  )
}

function WebPOptions({ settings, update }: { settings: ExportSettings; update: (p: Partial<ExportSettings>) => void }) {
  const tr = useLabel()
  return (
    <>
      <div style={sectionStyle}>
        <label style={labelStyle}>
          {tr('Quality:')} {settings.quality}
        </label>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <input
            type="range"
            min={0}
            max={100}
            aria-label={tr('Quality')}
            value={settings.quality}
            onChange={(e) => update({ quality: Number(e.target.value) })}
            style={{ flex: 1, accentColor: 'var(--accent)' }}
            disabled={settings.webpLossless}
          />
          <span style={{ fontSize: 12, color: 'var(--text-secondary)', minWidth: 28, textAlign: 'right' }}>
            {settings.webpLossless ? '--' : settings.quality}
          </span>
        </div>
      </div>

      <div style={sectionStyle}>
        <ToggleRow label="Lossless" checked={settings.webpLossless} onChange={(v) => update({ webpLossless: v })} />
      </div>

      <div style={sectionStyle}>
        <label style={labelStyle}>{tr('Scale')}</label>
        <select
          aria-label={tr('Scale')}
          value={settings.scale}
          onChange={(e) => update({ scale: Number(e.target.value) })}
          style={selectStyle}
        >
          {SCALE_OPTIONS.map((s) => (
            <option key={s} value={s}>
              {s}x
            </option>
          ))}
        </select>
      </div>
    </>
  )
}

// ────────────────────── Toggle Row Component ──────────────────────

function ToggleRow({ label, checked, onChange }: { label: string; checked: boolean; onChange: (v: boolean) => void }) {
  const tr = useLabel()
  return (
    <label style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', cursor: 'pointer' }}>
      <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>{tr(label)}</span>
      <div
        onClick={(e) => {
          e.preventDefault()
          onChange(!checked)
        }}
        style={{
          width: 34,
          height: 18,
          borderRadius: 9,
          background: checked ? 'var(--accent)' : 'var(--bg-hover)',
          position: 'relative',
          cursor: 'pointer',
          transition: 'background 0.15s',
        }}
      >
        <div
          style={{
            width: 14,
            height: 14,
            borderRadius: 7,
            background: '#fff',
            position: 'absolute',
            top: 2,
            left: checked ? 18 : 2,
            transition: 'left 0.15s',
          }}
        />
      </div>
    </label>
  )
}

// ────────────────────── Styles ──────────────────────

const overlayStyle: React.CSSProperties = {
  position: 'fixed',
  inset: 0,
  background: 'rgba(0, 0, 0, 0.5)',
  backdropFilter: 'blur(4px)',
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  zIndex: 9999,
}

const modalStyle: React.CSSProperties = {
  width: 700,
  height: 500,
  background: 'var(--bg-elevated)',
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-lg)',
  display: 'flex',
  flexDirection: 'column',
  boxShadow: '0 16px 48px rgba(0, 0, 0, 0.4), 0 4px 16px rgba(0, 0, 0, 0.2)',
  overflow: 'hidden',
}

const headerStyle: React.CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'space-between',
  padding: 'var(--space-3) var(--space-4)',
  borderBottom: '1px solid var(--border-subtle)',
}

const closeButtonStyle: React.CSSProperties = {
  background: 'none',
  border: 'none',
  color: 'var(--text-secondary)',
  fontSize: 16,
  cursor: 'pointer',
  padding: '4px 8px',
  borderRadius: 'var(--radius-sm)',
}

const bodyStyle: React.CSSProperties = {
  display: 'flex',
  flex: 1,
  overflow: 'hidden',
}

const leftPanelStyle: React.CSSProperties = {
  width: 280,
  borderRight: '1px solid var(--border-subtle)',
  padding: 'var(--space-3) var(--space-4)',
  overflowY: 'auto',
  display: 'flex',
  flexDirection: 'column',
  gap: 'var(--space-1)',
}

const rightPanelStyle: React.CSSProperties = {
  flex: 1,
  display: 'flex',
  flexDirection: 'column',
  padding: 16,
}

const previewContainerStyle: React.CSSProperties = {
  flex: 1,
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  background: 'var(--bg-base)',
  borderRadius: 'var(--radius-lg)',
  overflow: 'hidden',
  // Checkerboard pattern for transparency
  backgroundImage: `
    linear-gradient(45deg, var(--border-subtle) 25%, transparent 25%),
    linear-gradient(-45deg, var(--border-subtle) 25%, transparent 25%),
    linear-gradient(45deg, transparent 75%, var(--border-subtle) 75%),
    linear-gradient(-45deg, transparent 75%, var(--border-subtle) 75%)
  `,
  backgroundSize: '16px 16px',
  backgroundPosition: '0 0, 0 8px, 8px -8px, -8px 0px',
}

const fileSizeStyle: React.CSSProperties = {
  padding: '8px 0 0',
  fontSize: 12,
  color: 'var(--text-secondary)',
  textAlign: 'center',
}

const footerStyle: React.CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'space-between',
  padding: 'var(--space-3) var(--space-4)',
  borderTop: '1px solid var(--border-subtle)',
}

const sectionStyle: React.CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 'var(--space-1)',
  paddingBottom: 'var(--space-2)',
}

const labelStyle: React.CSSProperties = {
  fontSize: 'var(--font-size-sm)',
  fontWeight: 500,
  color: 'var(--text-secondary)',
  textTransform: 'uppercase',
  letterSpacing: '0.5px',
}

const tabRowStyle: React.CSSProperties = {
  display: 'flex',
  gap: 2,
}

const tabButtonStyle: React.CSSProperties = {
  flex: 1,
  padding: '6px 4px',
  fontSize: 'var(--font-size-sm)',
  fontWeight: 600,
  border: 'none',
  borderRadius: 'var(--radius-md)',
  cursor: 'pointer',
  background: 'var(--bg-input)',
  color: 'var(--text-secondary)',
  transition: 'all 0.15s',
}

const tabButtonActiveStyle: React.CSSProperties = {
  background: 'var(--accent)',
  color: '#fff',
}

const selectStyle: React.CSSProperties = {
  padding: '5px 8px',
  fontSize: 'var(--font-size-base)',
  background: 'var(--bg-input)',
  color: 'var(--text-primary)',
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-md)',
  outline: 'none',
  height: 'var(--height-input)',
}

const inputStyle: React.CSSProperties = {
  padding: '5px 8px',
  fontSize: 'var(--font-size-base)',
  background: 'var(--bg-input)',
  color: 'var(--text-primary)',
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-md)',
  outline: 'none',
  height: 'var(--height-input)',
}

const linkButtonStyle: React.CSSProperties = {
  background: 'none',
  border: 'none',
  fontSize: 14,
  cursor: 'pointer',
  padding: '2px 4px',
}

const radioLabelStyle: React.CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 6,
  fontSize: 12,
  color: 'var(--text-primary)',
  cursor: 'pointer',
}

const cancelButtonStyle: React.CSSProperties = {
  padding: '7px 16px',
  fontSize: 'var(--font-size-base)',
  fontWeight: 500,
  background: 'none',
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-md)',
  color: 'var(--text-secondary)',
  cursor: 'pointer',
  height: 'var(--height-button)',
}

const secondaryButtonStyle: React.CSSProperties = {
  padding: '7px 16px',
  fontSize: 'var(--font-size-base)',
  fontWeight: 500,
  background: 'var(--bg-elevated)',
  border: '1px solid var(--border-default)',
  borderRadius: 'var(--radius-md)',
  color: 'var(--text-primary)',
  cursor: 'pointer',
  height: 'var(--height-button)',
}

const primaryButtonStyle: React.CSSProperties = {
  padding: '7px 20px',
  fontSize: 'var(--font-size-base)',
  fontWeight: 600,
  background: 'var(--accent)',
  border: 'none',
  borderRadius: 'var(--radius-md)',
  color: '#fff',
  cursor: 'pointer',
  height: 'var(--height-button)',
}
