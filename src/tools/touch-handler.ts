/**
 * Touch / stylus handler for the Crossdraw canvas.
 *
 * Gesture detection:
 * - Single finger  → routed to current tool (touch ↔ mouse translation),
 *                    or pans the viewport when finger drawing is disabled
 * - Two fingers    → pinch-to-zoom + pan
 * - Long press     → context menu (500 ms)
 * - Pen/stylus     → pressure-sensitive input with priority over touch + palm rejection
 */

import { useEditorStore } from '@/store/editor.store'
import { MIN_ZOOM, MAX_ZOOM } from '@/math/viewport-constants'

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

export interface TouchPoint {
  id: number
  x: number
  y: number
  radiusX: number
  radiusY: number
  pressure: number
  pointerType: string
}

export interface TouchHandlerCallbacks {
  /** Translate a pointer event into a synthetic MouseEvent-like object and
   *  forward it to the viewport mouse-down handler. */
  onPointerDown: (
    x: number,
    y: number,
    button: number,
    shiftKey: boolean,
    pressure: number,
    pointerType: string,
  ) => void
  onPointerMove: (x: number, y: number, shiftKey: boolean, pressure: number, pointerType: string) => void
  /** `cancelled` is true when the system aborted the pointer or a pinch/stylus took over, not a deliberate release. */
  onPointerUp: (pressure: number, pointerType: string, cancelled: boolean) => void
  onContextMenu: (x: number, y: number) => void
  onDoubleTap: (x: number, y: number) => void
  getCanvasRect: () => DOMRect
  /** When this returns false, a single finger pans the viewport instead of drawing. Defaults to true. */
  allowFingerDrawing?: () => boolean
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/** Non-pen pointers (fingers, mouse) currently tracked. */
const activeTouches = new Map<number, TouchPoint>()

let longPressTimer: ReturnType<typeof setTimeout> | null = null
const LONG_PRESS_MS = 500

/** Pointer id of the pen currently in contact, or null. While set, all other pointers are ignored. */
let penId: number | null = null
/** Non-pen pointer whose stroke has been forwarded to the tool via onPointerDown. */
let toolPointerId: number | null = null
let toolPointerType = 'touch'

/** Finger that is panning the viewport (finger drawing disabled). */
let panPointerId: number | null = null
let panStartX = 0
let panStartY = 0
let panStartPanX = 0
let panStartPanY = 0

/** Double-tap detection. */
let lastTapTime = 0
let lastTapX = 0
let lastTapY = 0
const DOUBLE_TAP_MS = 350
const DOUBLE_TAP_RADIUS = 30

/** Initial pinch distance (or 0 when no pinch is happening). */
let pinchStartDist = 0
let pinchStartZoom = 1
let pinchStartPanX = 0
let pinchStartPanY = 0
let pinchStartMidX = 0
let pinchStartMidY = 0
/** Whether we're in a pinch gesture (suppresses single-finger events during transition). */
let isPinching = false

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function dist(a: TouchPoint, b: TouchPoint): number {
  const dx = a.x - b.x
  const dy = a.y - b.y
  return Math.sqrt(dx * dx + dy * dy)
}

function midpoint(a: TouchPoint, b: TouchPoint) {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
}

function clearLongPress() {
  if (longPressTimer !== null) {
    clearTimeout(longPressTimer)
    longPressTimer = null
  }
}

function isPalm(touch: TouchPoint): boolean {
  return touch.radiusX > 20 || touch.radiusY > 20
}

function touchFromPointer(e: PointerEvent): TouchPoint {
  return {
    id: e.pointerId,
    x: e.clientX,
    y: e.clientY,
    radiusX: e.width / 2,
    radiusY: e.height / 2,
    pressure: e.pressure,
    pointerType: e.pointerType,
  }
}

/** Coalesced samples for a pen move, in order. The list already ends with the dispatched event's position. */
export function penSamples(e: PointerEvent): PointerEvent[] {
  if (typeof e.getCoalescedEvents !== 'function') return [e]
  const samples = e.getCoalescedEvents()
  const last = samples.at(-1)
  if (!last) return [e]
  return last.clientX === e.clientX && last.clientY === e.clientY && last.pressure === e.pressure
    ? samples
    : [...samples, e]
}

function capturePointer(id: number) {
  currentCanvas!.setPointerCapture(id)
}

function releasePointer(id: number) {
  if (currentCanvas!.hasPointerCapture?.(id)) currentCanvas!.releasePointerCapture(id)
}

/** Abort a finger/mouse stroke that was forwarded to the tool. */
function cancelToolStroke() {
  if (toolPointerId === null) return
  toolPointerId = null
  currentPressure = 1
  currentCallbacks?.onPointerUp(1, toolPointerType, true)
}

function resetGestureState() {
  for (const id of activeTouches.keys()) releasePointer(id)
  activeTouches.clear()
  clearLongPress()
  pinchStartDist = 0
  isPinching = false
  toolPointerId = null
  panPointerId = null
  lastTapTime = 0
}

// ---------------------------------------------------------------------------
// Public API — attach / detach
// ---------------------------------------------------------------------------

let attached = false
let currentCanvas: HTMLCanvasElement | null = null
let currentCallbacks: TouchHandlerCallbacks | null = null

/** Current stylus pressure (0-1). Exported so other modules (brush) can read it. */
export let currentPressure = 1

export function attachTouchHandler(canvas: HTMLCanvasElement, cbs: TouchHandlerCallbacks) {
  if (attached) detachTouchHandler()

  currentCanvas = canvas
  currentCallbacks = cbs
  attached = true

  canvas.style.touchAction = 'none'

  canvas.addEventListener('pointerdown', onPointerDown)
  canvas.addEventListener('pointermove', onPointerMove)
  canvas.addEventListener('pointerup', onPointerUp)
  canvas.addEventListener('pointercancel', onPointerUp)
  canvas.addEventListener('touchstart', preventDefaultTouch, { passive: false })
  canvas.addEventListener('touchmove', preventDefaultTouch, { passive: false })
  canvas.addEventListener('touchend', preventDefaultTouch, { passive: false })
}

// Window blur can interrupt a captured stroke without delivering pointerup.
export function releaseTouchPointers() {
  if (penId !== null) releasePointer(penId)
  penId = null
  currentPressure = 1
  resetGestureState()
}

export function detachTouchHandler() {
  if (!currentCanvas) return
  const canvas = currentCanvas

  canvas.removeEventListener('pointerdown', onPointerDown)
  canvas.removeEventListener('pointermove', onPointerMove)
  canvas.removeEventListener('pointerup', onPointerUp)
  canvas.removeEventListener('pointercancel', onPointerUp)
  canvas.removeEventListener('touchstart', preventDefaultTouch)
  canvas.removeEventListener('touchmove', preventDefaultTouch)
  canvas.removeEventListener('touchend', preventDefaultTouch)

  canvas.style.touchAction = ''

  if (penId !== null) currentCallbacks!.onPointerUp(0, 'pen', true)
  cancelToolStroke()
  releaseTouchPointers()
  attached = false
  currentCanvas = null
  currentCallbacks = null
}

// ---------------------------------------------------------------------------
// Prevent default on raw touch events to stop browser scroll/zoom
// ---------------------------------------------------------------------------

function preventDefaultTouch(e: TouchEvent) {
  e.preventDefault()
}

// ---------------------------------------------------------------------------
// Pointer event handlers
// ---------------------------------------------------------------------------

function onPenDown(tp: TouchPoint) {
  if (penId !== null) return

  // Stylus takes priority: abort any finger stroke, pinch or pending long press,
  // and ignore fingers already on the canvas (typically a resting palm).
  cancelToolStroke()
  resetGestureState()

  penId = tp.id
  capturePointer(tp.id)
  currentPressure = tp.pressure
  currentCallbacks!.onPointerDown(tp.x, tp.y, 0, false, currentPressure, 'pen')
}

function onPointerDown(e: PointerEvent) {
  if (!currentCallbacks) return
  e.preventDefault()

  const tp = touchFromPointer(e)

  if (tp.pointerType === 'pen') {
    onPenDown(tp)
    return
  }
  if (penId !== null) return
  if (tp.pointerType === 'touch' && isPalm(tp)) return

  activeTouches.set(tp.id, tp)
  capturePointer(e.pointerId)

  const count = activeTouches.size

  if (count === 1) {
    if (tp.pointerType === 'touch' && currentCallbacks.allowFingerDrawing?.() === false) {
      const { panX, panY } = useEditorStore.getState().viewport
      panPointerId = tp.id
      panStartX = tp.x
      panStartY = tp.y
      panStartPanX = panX
      panStartPanY = panY
    } else {
      clearLongPress()
      longPressTimer = setTimeout(() => {
        longPressTimer = null
        if (penId === null && activeTouches.size === 1 && activeTouches.has(tp.id)) {
          currentCallbacks?.onContextMenu(tp.x, tp.y)
        }
      }, LONG_PRESS_MS)

      toolPointerId = tp.id
      toolPointerType = tp.pointerType
      currentPressure = 1
      currentCallbacks.onPointerDown(tp.x, tp.y, 0, false, currentPressure, tp.pointerType)
    }
  } else if (count === 2) {
    // Cancel any single-finger operation and start pinch
    clearLongPress()
    cancelToolStroke()
    panPointerId = null
    isPinching = true

    const pts = Array.from(activeTouches.values())
    const a = pts[0]!
    const b = pts[1]!
    pinchStartDist = dist(a, b)

    const store = useEditorStore.getState()
    pinchStartZoom = store.viewport.zoom
    pinchStartPanX = store.viewport.panX
    pinchStartPanY = store.viewport.panY
    const mid = midpoint(a, b)
    pinchStartMidX = mid.x
    pinchStartMidY = mid.y
  }
}

function onPointerMove(e: PointerEvent) {
  if (!currentCallbacks) return

  if (e.pointerType === 'pen') {
    if (e.pointerId !== penId) return
    for (const sample of penSamples(e)) {
      currentPressure = sample.pressure
      currentCallbacks.onPointerMove(sample.clientX, sample.clientY, false, currentPressure, 'pen')
    }
    return
  }

  const tp = touchFromPointer(e)
  if (!activeTouches.has(tp.id)) return
  activeTouches.set(tp.id, tp)

  const count = activeTouches.size

  if (count === 1 && !isPinching) {
    // Any movement cancels long press
    clearLongPress()

    if (tp.id === panPointerId) {
      useEditorStore.getState().setPan(panStartPanX + tp.x - panStartX, panStartPanY + tp.y - panStartY)
    } else if (tp.id === toolPointerId) {
      currentPressure = 1
      currentCallbacks.onPointerMove(tp.x, tp.y, false, currentPressure, tp.pointerType)
    }
  } else if (count === 2 && pinchStartDist > 0) {
    // Pinch-to-zoom + pan
    const pts = Array.from(activeTouches.values())
    const a = pts[0]!
    const b = pts[1]!
    const newDist = dist(a, b)
    const mid = midpoint(a, b)

    const scale = newDist / pinchStartDist
    const newZoom = Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, pinchStartZoom * scale))

    // Keep the pinch midpoint fixed on the same document point.
    // The document point under the initial midpoint was:
    //   docX = (pinchStartMidX - canvasLeft - pinchStartPanX) / pinchStartZoom
    // We want: mid.x - canvasLeft = docX * newZoom + newPanX
    // So:      newPanX = (mid.x - canvasLeft) - docX * newZoom
    // Since canvasLeft cancels out when we substitute docX, we can simplify:
    const rect = currentCallbacks!.getCanvasRect()
    const docX = (pinchStartMidX - rect.left - pinchStartPanX) / pinchStartZoom
    const docY = (pinchStartMidY - rect.top - pinchStartPanY) / pinchStartZoom
    const newPanX = mid.x - rect.left - docX * newZoom
    const newPanY = mid.y - rect.top - docY * newZoom

    const store = useEditorStore.getState()
    store.setZoom(newZoom)
    store.setPan(newPanX, newPanY)
  }
}

function onPointerUp(e: PointerEvent) {
  if (!currentCallbacks) return

  const tp = touchFromPointer(e)
  const cancelled = e.type === 'pointercancel'

  if (tp.id === penId) {
    penId = null
    releasePointer(tp.id)
    currentPressure = 1
    currentCallbacks.onPointerUp(tp.pressure, 'pen', cancelled)
    return
  }

  if (!activeTouches.has(tp.id)) return
  activeTouches.delete(tp.id)

  clearLongPress()
  releasePointer(e.pointerId)

  if (activeTouches.size === 0) {
    pinchStartDist = 0
    currentPressure = 1
    // A pinch already cancelled any tool stroke when it started
    if (!isPinching) {
      if (tp.id === toolPointerId) {
        currentCallbacks.onPointerUp(tp.pressure, tp.pointerType, cancelled)
      }

      if (!cancelled && tp.id !== panPointerId) {
        const now = Date.now()
        const dx = tp.x - lastTapX
        const dy = tp.y - lastTapY
        if (now - lastTapTime < DOUBLE_TAP_MS && dx * dx + dy * dy < DOUBLE_TAP_RADIUS * DOUBLE_TAP_RADIUS) {
          currentCallbacks.onDoubleTap(tp.x, tp.y)
          lastTapTime = 0 // Reset so triple-tap doesn't fire again
        } else {
          lastTapTime = now
          lastTapX = tp.x
          lastTapY = tp.y
        }
      }
    }
    isPinching = false
    toolPointerId = null
    panPointerId = null
  } else if (activeTouches.size === 1 && isPinching) {
    // Transitioning from pinch to single finger — reset pinch state
    // but stay in isPinching mode so we don't start a new tool operation
    // with a stale finger position. The user must lift all fingers first.
    pinchStartDist = 0
  }
}
