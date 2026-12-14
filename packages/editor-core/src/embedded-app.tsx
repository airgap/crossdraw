/**
 * Embedded editor app — a trimmed version of the main App component
 * that respects mode restrictions for library consumers.
 */

import { Viewport } from '@/render/viewport'
import { MenuBar } from '@/ui/menu-bar'
import { Toolbar } from '@/ui/toolbar'
import { CanvasContextMenu } from '@/ui/context-menu'
import { StatusBar } from '@/ui/status-bar'
import { PanelShell } from '@/ui/panels/panel-shell'
import { ToolOptionsBar } from '@/ui/tool-options-bar'
import type { ModeConfig } from './mode-config'

interface EmbeddedAppProps {
  modeConfig: ModeConfig
  /** Saves through the host callback; errors are reported via `error` */
  onSave?: () => void
  onLoad?: () => void
  /** Last failed save/load, shown as an alert */
  error?: string
}

export function EmbeddedApp({ modeConfig, onSave, onLoad, error }: EmbeddedAppProps) {
  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        width: '100%',
        height: '100%',
        overflow: 'hidden',
        background: 'var(--bg-base, #0e0e0e)',
        color: 'var(--text-primary, #e0e0e0)',
        fontFamily: 'var(--font-body, sans-serif)',
        fontSize: 'var(--font-size-base, 12px)',
      }}
    >
      {modeConfig.menuBar && (
        <MenuBar
          fileItems={
            onSave || onLoad || modeConfig.maxFileSize
              ? [
                  { label: 'Open…', shortcut: 'Ctrl+O', action: onLoad, disabled: !onLoad },
                  { label: 'Save', shortcut: 'Ctrl+S', action: onSave, disabled: !onSave },
                ]
              : undefined
          }
        />
      )}
      {modeConfig.toolOptionsBar && <ToolOptionsBar />}
      <div style={{ display: 'flex', flex: 1, overflow: 'hidden' }}>
        <Toolbar modeConfig={modeConfig} />
        <PanelShell modeConfig={modeConfig}>
          <Viewport />
        </PanelShell>
      </div>
      {modeConfig.statusBar && <StatusBar />}
      <CanvasContextMenu />

      {error && (
        <div
          role="alert"
          style={{
            position: 'absolute',
            left: 8,
            right: 8,
            bottom: 8,
            padding: '6px 10px',
            background: 'var(--bg-surface, #2a1a1a)',
            border: '1px solid var(--error, #e5484d)',
            borderRadius: 'var(--radius-md, 4px)',
            zIndex: 1001,
          }}
        >
          {error}
        </div>
      )}

      {/* Embedded save button */}
      {onSave && !modeConfig.menuBar && (
        <button
          onClick={onSave}
          style={{
            position: 'absolute',
            top: 8,
            right: 8,
            padding: '6px 16px',
            background: 'var(--accent, #4a9eff)',
            color: '#fff',
            border: 'none',
            borderRadius: 'var(--radius-md, 4px)',
            cursor: 'pointer',
            fontSize: 'var(--font-size-sm, 11px)',
            fontWeight: 600,
            zIndex: 1000,
          }}
        >
          Save
        </button>
      )}
    </div>
  )
}
