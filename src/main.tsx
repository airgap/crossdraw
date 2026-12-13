import { hasUnsavedDrafts } from '@/io/session-persist'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { App } from './App'
import { ErrorBoundary } from '@/ui/error-boundary'
import { setupElectronBridge } from '@/io/electron-bridge'
import { useEditorStore } from '@/store/editor.store'
import { EmbedApp, isEmbedMode } from '@/embed/embed-app'

// Initialize Electron IPC if running inside Electron
const desktopRecovery = isEmbedMode() ? undefined : setupElectronBridge()

// Start cloud preference syncing (auto-activates when logged in)
import '@/cloud/preference-sync'

// Warn before unloading if document has unsaved changes. In embed mode the
// host owns iframe lifecycle so the unload prompt would be noise.
if (!isEmbedMode()) {
  window.addEventListener('beforeunload', (e) => {
    if (useEditorStore.getState().isDirty || hasUnsavedDrafts()) {
      e.preventDefault()
      e.returnValue = ''
    }
  })
}

// ── Native-feel touch behavior ──────────────────────────────────
// Prevent browser context menu on long-press (app has its own)
document.addEventListener(
  'contextmenu',
  (e) => {
    const target = e.target as HTMLElement
    // Allow context menu on text inputs for copy/paste
    if (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) return
    e.preventDefault()
  },
  { passive: false },
)

// A hybrid display can keep :hover on the last tapped control until the mouse moves.
document.addEventListener(
  'pointerover',
  (event) => {
    document.documentElement.classList.toggle('cd-touch-input', event.pointerType === 'touch')
  },
  true,
)

// Prevent double-tap-to-zoom on the entire app
let lastTouchEnd = 0
document.addEventListener(
  'touchend',
  (e) => {
    const now = Date.now()
    if (now - lastTouchEnd < 300) {
      e.preventDefault()
    }
    lastTouchEnd = now
  },
  { passive: false },
)

// Prevent pinch-zoom on non-canvas elements (browser chrome zoom)
document.addEventListener(
  'touchmove',
  (e) => {
    if (e.touches.length > 1) {
      const target = e.target as HTMLElement
      if (target.tagName !== 'CANVAS') {
        e.preventDefault()
      }
    }
  },
  { passive: false },
)

const embedMode = isEmbedMode()

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ErrorBoundary>{embedMode ? <EmbedApp /> : <App desktopRecovery={desktopRecovery} />}</ErrorBoundary>
  </StrictMode>,
)
