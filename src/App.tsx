import { formatLabel, translateLabel, useLabel } from '@/i18n'
import { useEffect, useState, useCallback, lazy, Suspense } from 'react'
import { Viewport } from '@/render/viewport'
import { Toolbar } from '@/ui/toolbar'
import { CanvasContextMenu } from '@/ui/context-menu'
import { StatusBar } from '@/ui/status-bar'
import { MenuBar } from '@/ui/menu-bar'
import { setupKeyboardShortcuts } from '@/ui/keyboard'
import { PanelShell } from '@/ui/panels/panel-shell'
import { ToolOptionsBar } from '@/ui/tool-options-bar'
import { DownloadPage } from '@/ui/download-page'
import { SplashScreen } from '@/ui/splash-screen'
import { LoginPage } from '@/ui/login-page'
import { isAuthenticated } from '@/auth/auth'
import { NewDocumentModal } from '@/ui/new-document-modal'
import { restoreLastDocument, setupSessionPersist, startFileDraft, type RecoveryStatus } from '@/io/session-persist'
import { handleCallback as handleAuthCallback } from '@/auth/auth'
import { useEditorStore } from '@/store/editor.store'
import { usePanelLayoutStore } from '@/ui/panels/panel-layout-store'
import { EditSharePasswordDialog, ShareDialog } from '@/ui/share-dialog'
import { decodeDocument } from '@/io/file-format'
import { loadDocumentFonts } from '@/fonts/loader'
import { getCloudContextKey, subscribeCloudContext } from '@/cloud/cloud-client'
import {
  decodeShareDocument,
  editShareRequestConfig,
  editShareUsesCredentials,
  fetchEditShareData,
  isSharePasswordError,
  parseEditSharePath,
  resolveCollabInviteUrl,
  sameOriginCollabUrl,
  ShareRequestError,
  type EditShareData,
} from '@/cloud/share-client'
import { isFilling } from '@/tools/paint-fill'
import { isBrushDrawing } from '@/tools/brush'
import { isPencilDrawing } from '@/tools/pencil'
import { isMixerDrawing } from '@/tools/mixer-brush'
import { isSmudgeDrawing } from '@/tools/smudge'
import { isEraserDrawing } from '@/tools/eraser'
import { ToastContainer, addToast } from '@/ui/toast'
import { Onboarding } from '@/ui/onboarding'
import { AboutModal } from '@/ui/about-modal'
import { CanvasTabBar } from '@/ui/canvas-tab-bar'
import { newDocumentFromClipboard } from '@/tools/import-image'

// Lazy-loaded heavy components (export/print pull in raster-export, pdf, gif, tiff encoders)
const ExportModal = lazy(() => import('@/ui/export-modal').then((m) => ({ default: m.ExportModal })))
const PrintDialog = lazy(() => import('@/ui/print-dialog').then((m) => ({ default: m.PrintDialog })))
const PrototypePlayer = lazy(() => import('@/prototype/prototype-player').then((m) => ({ default: m.PrototypePlayer })))

function useHashRoute() {
  const [hash, setHash] = useState(window.location.hash)
  useEffect(() => {
    const onHashChange = () => setHash(window.location.hash)
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])
  return hash
}

type BootState = 'loading' | 'login' | 'splash' | 'editor'

interface PasswordPrompt {
  incorrect: boolean
  answer: (password: string | null) => void
}

function isEditingInProgress() {
  return (
    isFilling() || isBrushDrawing() || isPencilDrawing() || isMixerDrawing() || isSmudgeDrawing() || isEraserDrawing()
  )
}

export function App({ desktopRecovery }: { desktopRecovery?: Promise<boolean | undefined> }) {
  const tr = useLabel()
  const hash = useHashRoute()
  const [boot, setBoot] = useState<BootState>(hash === '#/download' ? 'editor' : 'loading')
  const [recovery, setRecovery] = useState<RecoveryStatus>('')
  const [showNewDoc, setShowNewDoc] = useState(false)
  const [showShareDialog, setShowShareDialog] = useState(false)
  // Edit link (/edit/<slug>) still to be opened; cleared once it is opened, refused or cancelled.
  const [editSlug, setEditSlug] = useState(() => parseEditSharePath(window.location.pathname))
  const [openedWithEditLink] = useState(() => editSlug !== null)
  const [passwordPrompt, setPasswordPrompt] = useState<PasswordPrompt | null>(null)

  // All hooks must be called unconditionally (before any early returns)
  const showPrototypePlayer = useEditorStore((s) => s.showPrototypePlayer)
  const prototypeStartArtboardId = useEditorStore((s) => s.prototypeStartArtboardId)
  const closePrototypePlayer = useEditorStore((s) => s.closePrototypePlayer)
  const editorDocument = useEditorStore((s) => s.document)

  // On mount: try to restore last document, then show login/splash/editor
  useEffect(() => {
    if (hash === '#/download') return
    let cancelled = false
    // A recovery accepted on desktop takes precedence over the last browser draft.
    Promise.resolve(desktopRecovery)
      .then((accepted) => accepted || (!cancelled && restoreLastDocument()))
      .then((restored) => {
        if (cancelled) return
        if (restored) {
          setBoot('editor')
        } else if (isAuthenticated()) {
          setBoot('splash')
        } else {
          setBoot('login')
        }
      })
      .catch((error) => {
        if (cancelled) return
        setBoot('editor')
        addToast(`${translateLabel('Could not restore the local draft.')} ${String(error)}`, 'error')
      })
    return () => {
      cancelled = true
    }
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  // Start auto-persisting once we're in the editor
  useEffect(() => {
    if (boot === 'editor' && hash !== '#/download') return setupSessionPersist(setRecovery)
  }, [boot, hash])

  // Transition from splash to editor when a document gets loaded (e.g. via Open/drop)
  useEffect(() => {
    if (boot !== 'splash') return
    return useEditorStore.subscribe((state, prev) => {
      if (state.document !== prev.document) setBoot('editor')
    })
  }, [boot])

  // Transition from login to splash when user authenticates
  useEffect(() => {
    if (boot !== 'login') return
    const handler = () => {
      if (isAuthenticated()) setBoot('splash')
    }
    window.addEventListener('crossdraw:auth-changed', handler)
    return () => window.removeEventListener('crossdraw:auth-changed', handler)
  }, [boot])

  // Listen for menu bar "New Document" event
  useEffect(() => {
    const onNewDoc = () => setShowNewDoc(true)
    window.addEventListener('crossdraw:new-document', onNewDoc)
    return () => window.removeEventListener('crossdraw:new-document', onNewDoc)
  }, [])

  // Listen for menu bar "Preferences" event — focus the preferences panel tab
  useEffect(() => {
    const onShowPrefs = () => usePanelLayoutStore.getState().focusTab('preferences')
    window.addEventListener('crossdraw:show-preferences', onShowPrefs)
    return () => window.removeEventListener('crossdraw:show-preferences', onShowPrefs)
  }, [])

  // Listen for menu bar "Share Prototype" event
  useEffect(() => {
    const onSharePrototype = () => setShowShareDialog(true)
    window.addEventListener('crossdraw:share-prototype', onSharePrototype)
    return () => window.removeEventListener('crossdraw:share-prototype', onSharePrototype)
  }, [])

  // Global: Ctrl+Shift+Alt+N → new document from clipboard image
  const newDocFromClipboard = useCallback(async () => {
    const created = await newDocumentFromClipboard()
    if (created) setBoot('editor')
  }, [])

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const ctrl = e.ctrlKey || e.metaKey
      if (ctrl && e.shiftKey && e.altKey && e.key.toLowerCase() === 'n') {
        e.preventDefault()
        newDocFromClipboard()
      }
    }
    window.addEventListener('keydown', handler)
    return () => window.removeEventListener('keydown', handler)
  }, [newDocFromClipboard])

  // Update document title to reflect unsaved state
  useEffect(() => {
    if (boot !== 'editor') return
    // Set initial title
    const { document: doc, isDirty } = useEditorStore.getState()
    const name = doc.metadata.title || 'Untitled'
    window.document.title = isDirty ? `● ${name} — Crossdraw` : `${name} — Crossdraw`
    // Subscribe to changes
    return useEditorStore.subscribe((state) => {
      const n = state.document.metadata.title || 'Untitled'
      window.document.title = state.isDirty ? `● ${n} — Crossdraw` : `${n} — Crossdraw`
    })
  }, [boot])

  // Handle OAuth callback
  useEffect(() => {
    const params = new URLSearchParams(window.location.search)
    const code = params.get('code')
    if (code && window.location.pathname === '/auth/callback') {
      handleAuthCallback(code)
        .then(() => {
          // Clear the URL params and go to editor
          window.history.replaceState({}, '', '/')
          setBoot('editor')
        })
        .catch((err) => {
          console.error('OAuth callback failed:', err)
          window.history.replaceState({}, '', '/')
        })
    }
  }, [])

  // Handle edit links: /edit/<slug> (served through the server's SPA fallback; view links
  // /share/<slug> are redirected to the prototype viewer by the server and never reach here).
  // Runs once startup restore has settled and the user is signed in or chose to continue
  // signed out; requests go to this page's own origin only.
  const editReady = boot === 'splash' || boot === 'editor'
  useEffect(() => {
    if (!editSlug || !editReady || hash === '#/download') return
    const slug = editSlug
    const origin = window.location.origin
    // Credentials only go to this origin, and only if it is the configured cloud server.
    const requestConfig = editShareRequestConfig(origin)
    const contextKey = () => getCloudContextKey(editShareRequestConfig(origin))
    const startKey = contextKey()
    // Everything that would mean the user moved on while the link was loading.
    const start = useEditorStore.getState()
    const changedSinceStart = () => {
      const s = useEditorStore.getState()
      return (
        s.document !== start.document ||
        s.history !== start.history ||
        s.historyIndex !== start.historyIndex ||
        (s.isDirty && !start.isDirty) ||
        s.readOnlyMode !== start.readOnlyMode ||
        s.collabProvider !== start.collabProvider ||
        s.cloudFileId !== start.cloudFileId ||
        s.cloudLink !== start.cloudLink ||
        s.filePath !== start.filePath ||
        s.cloudSyncStatus === 'loading' ||
        isEditingInProgress()
      )
    }

    const controller = new AbortController()
    const { signal } = controller
    /** Terminal outcome: stop this attempt for good, drop the link from the address bar. */
    const finish = (message?: string, kind: 'error' | 'info' = 'error') => {
      if (signal.aborted) return
      controller.abort()
      setEditSlug(null)
      if (parseEditSharePath(window.location.pathname) === slug) window.history.replaceState({}, '', '/')
      if (message) addToast(message, kind)
    }
    const accountChanged = () =>
      finish(translateLabel('The cloud account or server changed while the file was loading.'))
    const unsubscribe = subscribeCloudContext(() => {
      if (contextKey() !== startKey) accountChanged()
    })
    const askPassword = (incorrect: boolean) =>
      new Promise<string | null>((resolve) => {
        const answer = (password: string | null) => {
          signal.removeEventListener('abort', onAbort)
          setPasswordPrompt(null)
          resolve(password)
        }
        const onAbort = () => answer(null)
        signal.addEventListener('abort', onAbort)
        setPasswordPrompt({ incorrect, answer })
      })

    void (async () => {
      let password: string | undefined
      let data: EditShareData | null = null
      while (data === null) {
        if (contextKey() !== startKey) return accountChanged()
        try {
          data = await fetchEditShareData(slug, requestConfig, password, signal)
        } catch (err) {
          if (signal.aborted) return
          if (isSharePasswordError(err)) {
            const next = await askPassword(password !== undefined)
            if (signal.aborted) return
            if (next === null) return finish()
            password = next
            continue
          }
          if (err instanceof ShareRequestError && err.status === 401 && !editShareUsesCredentials(origin)) {
            return finish(
              translateLabel('Sign in and connect to this server in Cloud settings to open this edit link.'),
            )
          }
          const reason = err instanceof Error ? err.message : String(err)
          return finish(`${translateLabel('Could not open the shared drawing:')} ${reason}`)
        }
      }
      if (signal.aborted) return
      if (contextKey() !== startKey) return accountChanged()

      let bytes: ArrayBuffer
      try {
        bytes = decodeShareDocument(data.documentData)
      } catch (err) {
        return finish(`${translateLabel('Could not open the shared drawing:')} ${String(err)}`)
      }
      const keptChanges = translateLabel(
        'The drawing changed while the shared drawing was loading. Your changes were kept.',
      )
      if (changedSinceStart()) return finish(keptChanges, 'info')
      if (useEditorStore.getState().isDirty) {
        const name = data.name || slug
        const ok = window.confirm(
          [
            formatLabel(translateLabel('Open “{name}” to edit it with others?'), { name }),
            translateLabel('Continuing replaces your unsaved drawing. Cancel to save it first.'),
          ].join('\n\n'),
        )
        if (signal.aborted) return
        if (!ok) return finish()
        if (changedSinceStart()) return finish(keptChanges, 'info')
      }

      // Nothing async from here until the store holds the new drawing. decodeDocument validates
      // the whole file before it touches any pixels, then captures the outgoing drawing's
      // recovery draft (throwing if it cannot) and only then installs the new raster chunks.
      try {
        const doc = decodeDocument(bytes)
        startFileDraft(doc)
        const current = useEditorStore.getState()
        if (current.collabProvider) current.leaveCollabSession()
        useEditorStore.setState({
          document: doc,
          history: [],
          historyIndex: -1,
          selection: { layerIds: [] },
          isDirty: false,
          filePath: null,
          cloudFileId: null,
          cloudLink: null,
          readOnlyMode: false,
          activeTabId: 'overview',
          tabViewports: {},
        })
        loadDocumentFonts(doc)
      } catch (err) {
        return finish(`${translateLabel('Could not open the shared drawing:')} ${String(err)}`)
      }
      finish()
      setBoot('editor')
      try {
        useEditorStore.getState().startCollabSession(data.roomId, sameOriginCollabUrl(origin), password)
      } catch (err) {
        addToast(`${translateLabel('Could not join the shared editing session.')} ${String(err)}`, 'error')
      }
    })()

    return () => {
      unsubscribe()
      // Unmount (or a StrictMode re-run) cancels this attempt without consuming the link.
      controller.abort()
    }
  }, [editSlug, editReady, hash])

  // Handle collab invite URLs: ?collab=<roomId>. The invite cannot choose the server: the
  // session token is attached to the socket, so only this origin's /ws endpoint is used.
  useEffect(() => {
    const params = new URLSearchParams(window.location.search)
    const collabRoom = params.get('collab')
    if (collabRoom && boot === 'editor') {
      const wsUrl = resolveCollabInviteUrl(params.get('server'), window.location.origin)
      if (wsUrl) useEditorStore.getState().startCollabSession(collabRoom, wsUrl)
      else addToast(translateLabel('This invite points to another server and was not opened.'), 'error')
      // Clean up URL
      window.history.replaceState({}, '', window.location.pathname)
    }
  }, [boot])

  useEffect(() => {
    if (boot === 'editor' && hash !== '#/download') setupKeyboardShortcuts()
  }, [boot, hash])

  const handleCreate = (settings: {
    title: string
    width: number
    height: number
    colorspace: 'srgb' | 'p3' | 'adobe-rgb'
    backgroundColor: string
    dpi: number
  }) => {
    useEditorStore.getState().newDocument(settings)
    setShowNewDoc(false)
    setBoot('editor')
  }

  if (hash === '#/download') return <DownloadPage />

  if (boot === 'loading') {
    return (
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          width: '100%',
          height: '100%',
          background: 'var(--bg-base)',
          color: 'var(--text-secondary)',
          fontFamily: 'var(--font-body)',
        }}
      />
    )
  }

  const passwordDialog = passwordPrompt && (
    <EditSharePasswordDialog
      incorrect={passwordPrompt.incorrect}
      onSubmit={(password) => passwordPrompt.answer(password)}
      onCancel={() => passwordPrompt.answer(null)}
    />
  )

  if (boot === 'splash') {
    // An edit link can be opened from the splash screen, so its prompt and errors show here too.
    return (
      <>
        <SplashScreen onReady={() => setBoot('editor')} />
        {passwordDialog}
        {openedWithEditLink && <ToastContainer />}
      </>
    )
  }

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        width: '100%',
        height: '100%',
        overflow: 'hidden',
        background: 'var(--bg-base)',
        color: 'var(--text-primary)',
        fontFamily: 'var(--font-body)',
        fontSize: 'var(--font-size-base)',
      }}
    >
      {/* Skip navigation link for keyboard/screen reader users */}
      <a
        href="#canvas"
        className="sr-only focus:not-sr-only"
        onClick={(e) => {
          e.preventDefault()
          const canvas = document.querySelector<HTMLCanvasElement>('#canvas')
          if (canvas) canvas.focus()
        }}
      >
        {tr('Skip to canvas')}
      </a>
      <MenuBar />
      <ToolOptionsBar />
      <CanvasTabBar />
      <div style={{ display: 'flex', flex: 1, overflow: 'hidden' }}>
        <Toolbar />
        <PanelShell>
          <Viewport />
        </PanelShell>
      </div>
      <StatusBar recovery={recovery} />
      <CanvasContextMenu />
      <Suspense fallback={null}>
        <ExportModal />
        <PrintDialog />
      </Suspense>
      {showShareDialog && <ShareDialog onClose={() => setShowShareDialog(false)} />}
      {passwordDialog}
      {showNewDoc && <NewDocumentModal onClose={() => setShowNewDoc(false)} onCreate={handleCreate} />}
      {showPrototypePlayer && prototypeStartArtboardId && (
        <Suspense fallback={null}>
          <PrototypePlayer
            document={editorDocument}
            startArtboardId={prototypeStartArtboardId}
            onClose={closePrototypePlayer}
          />
        </Suspense>
      )}
      <Onboarding />
      <AboutModal />
      <ToastContainer />
      {boot === 'login' && (
        <LoginPage
          onSkip={() => {
            setBoot('editor')
            window.dispatchEvent(new Event('crossdraw:login-skipped'))
          }}
        />
      )}
    </div>
  )
}
