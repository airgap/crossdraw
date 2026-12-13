import { describe, test, expect, beforeEach, afterEach, afterAll } from 'bun:test'

const origLocalStorage = globalThis.localStorage
const origSetTimeout = globalThis.setTimeout
const origClearTimeout = globalThis.clearTimeout

if (typeof globalThis.localStorage === 'undefined') {
  const store = new Map<string, string>()
  ;(globalThis as any).localStorage = {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => store.set(key, value),
    removeItem: (key: string) => store.delete(key),
    clear: () => store.clear(),
  }
}

afterAll(() => {
  globalThis.setTimeout = origSetTimeout
  globalThis.clearTimeout = origClearTimeout
  if (origLocalStorage !== undefined) {
    globalThis.localStorage = origLocalStorage
  } else {
    delete (globalThis as any).localStorage
  }
})

import {
  attachTouchHandler,
  detachTouchHandler,
  releaseTouchPointers,
  type TouchHandlerCallbacks,
} from '@/tools/touch-handler'
import { useEditorStore } from '@/store/editor.store'

// Manual timer queue so long-press timing is deterministic.
let pendingTimers = new Map<number, () => void>()
let nextTimerId = 1
function installFakeTimers() {
  pendingTimers = new Map()
  ;(globalThis as any).setTimeout = (fn: () => void) => {
    const id = nextTimerId++
    pendingTimers.set(id, fn)
    return id
  }
  ;(globalThis as any).clearTimeout = (id: number) => {
    pendingTimers.delete(id)
  }
}
function runTimers() {
  const fns = Array.from(pendingTimers.values())
  pendingTimers.clear()
  for (const fn of fns) fn()
}

type Call = [string, ...unknown[]]

function createCanvas() {
  const listeners = new Map<string, Function[]>()
  const captured = new Set<number>()
  return {
    style: { touchAction: '' },
    captured,
    addEventListener(type: string, handler: Function) {
      if (!listeners.has(type)) listeners.set(type, [])
      listeners.get(type)!.push(handler)
    },
    removeEventListener(type: string, handler: Function) {
      const list = listeners.get(type)
      if (list) list.splice(list.indexOf(handler), 1)
    },
    setPointerCapture(id: number) {
      captured.add(id)
    },
    hasPointerCapture(id: number) {
      return captured.has(id)
    },
    releasePointerCapture(id: number) {
      captured.delete(id)
    },
    fire(type: string, init: Record<string, unknown>) {
      const event = {
        type,
        pointerId: 1,
        clientX: 0,
        clientY: 0,
        pressure: 0.5,
        pointerType: 'touch',
        width: 10,
        height: 10,
        preventDefault() {},
        ...init,
      }
      for (const handler of [...(listeners.get(type) ?? [])]) handler(event)
    },
  }
}

function createCallbacks(allowFingerDrawing?: () => boolean) {
  const calls: Call[] = []
  const cbs: TouchHandlerCallbacks = {
    onPointerDown: (x, y, button, shiftKey, pressure, pointerType) =>
      calls.push(['down', x, y, button, shiftKey, pressure, pointerType]),
    onPointerMove: (x, y, shiftKey, pressure, pointerType) =>
      calls.push(['move', x, y, shiftKey, pressure, pointerType]),
    onPointerUp: (pressure, pointerType, cancelled) => calls.push(['up', pressure, pointerType, cancelled]),
    onContextMenu: (x, y) => calls.push(['context', x, y]),
    onDoubleTap: (x, y) => calls.push(['doubletap', x, y]),
    getCanvasRect: () => ({ left: 0, top: 0, width: 800, height: 600 }) as DOMRect,
  }
  if (allowFingerDrawing) cbs.allowFingerDrawing = allowFingerDrawing
  return { cbs, calls }
}

const kinds = (calls: Call[]) => calls.map((c) => c[0])

let canvas: ReturnType<typeof createCanvas>

beforeEach(() => {
  installFakeTimers()
  useEditorStore.getState().setZoom(1)
  useEditorStore.getState().setPan(0, 0)
  canvas = createCanvas()
})

afterEach(() => {
  detachTouchHandler()
  globalThis.setTimeout = origSetTimeout
  globalThis.clearTimeout = origClearTimeout
})

function attach(allowFingerDrawing?: () => boolean) {
  const { cbs, calls } = createCallbacks(allowFingerDrawing)
  attachTouchHandler(canvas as unknown as HTMLCanvasElement, cbs)
  return calls
}

describe('stylus priority', () => {
  test('a large contact before any pen cannot start a stroke or long press', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10, width: 80, height: 60 })
    runTimers()
    canvas.fire('pointerup', { pointerId: 1 })
    expect(calls).toEqual([])
  })

  test('a contact reclassified as a palm cancels provisional paint, timers and capture', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 10 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 85, width: 46 })
    runTimers()
    canvas.fire('pointermove', { pointerId: 1, clientX: 120 })
    canvas.fire('pointerup', { pointerId: 1 })
    expect(calls).toEqual([
      ['down', 10, 0, 0, false, 1, 'touch'],
      ['up', 1, 'touch', true],
    ])
    expect(canvas.captured.size).toBe(0)
    canvas.fire('pointerdown', { pointerId: 2, pointerType: 'pen' })
    canvas.fire('pointerup', { pointerId: 2, pointerType: 'pen' })
    expect(kinds(calls)).toEqual(['down', 'up', 'down', 'up'])
  })

  test('lost capture aborts an active stylus only once and leaves the next pan available', () => {
    const calls = attach(() => false)
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen' })
    canvas.fire('lostpointercapture', { pointerId: 17 })
    canvas.fire('lostpointercapture', { pointerId: 10, pointerType: 'pen', pressure: 0 })
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen' })
    expect(calls).toEqual([
      ['down', 0, 0, 0, false, 0.5, 'pen'],
      ['up', 0, 'pen', true],
    ])
    canvas.fire('pointerdown', { pointerId: 1 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 55 })
    expect(useEditorStore.getState().viewport.panX).toBe(55)
  })

  test('a new pen can draw after focus loss without a prior pointerup', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 20, clientY: 10 })
    releaseTouchPointers()
    expect(canvas.captured.size).toBe(0)
    canvas.fire('pointerdown', { pointerId: 11, pointerType: 'pen', clientX: 30, clientY: 15 })
    canvas.fire('pointerup', { pointerId: 11, pointerType: 'pen', clientX: 30, clientY: 15 })
    expect(kinds(calls)).toEqual(['down', 'down', 'up'])
  })

  test('pen first: finger and palm during pen contact never pinch or reach the tool', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 5, clientY: 5, pressure: 0.4 })
    canvas.fire('pointerdown', { pointerId: 1, clientX: 100, clientY: 100 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 300, clientY: 300, width: 60, height: 60 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 400, clientY: 400 })
    canvas.fire('pointermove', { pointerId: 10, pointerType: 'pen', clientX: 6, clientY: 7, pressure: 0.6 })
    runTimers()
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', clientX: 6, clientY: 7, pressure: 0 })
    canvas.fire('pointerup', { pointerId: 1, clientX: 400, clientY: 400 })
    canvas.fire('pointerup', { pointerId: 2, clientX: 300, clientY: 300 })

    expect(calls).toEqual([
      ['down', 5, 5, 0, false, 0.4, 'pen'],
      ['move', 6, 7, false, 0.6, 'pen'],
      ['up', 0, 'pen', false],
    ])
    expect(useEditorStore.getState().viewport.zoom).toBe(1)
  })

  test('palm first: pen cancels the palm stroke and long press, lingering palm is ignored', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 50, clientY: 50 })
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 200, clientY: 200, pressure: 0.3 })
    runTimers()
    canvas.fire('pointermove', { pointerId: 1, clientX: 60, clientY: 60 })
    canvas.fire('pointermove', { pointerId: 10, pointerType: 'pen', clientX: 210, clientY: 210, pressure: 0.5 })
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', clientX: 210, clientY: 210, pressure: 0 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 70, clientY: 70 })
    canvas.fire('pointerup', { pointerId: 1, clientX: 70, clientY: 70 })
    runTimers()

    expect(calls).toEqual([
      ['down', 50, 50, 0, false, 1, 'touch'],
      ['up', 1, 'touch', true],
      ['down', 200, 200, 0, false, 0.3, 'pen'],
      ['move', 210, 210, false, 0.5, 'pen'],
      ['up', 0, 'pen', false],
    ])
  })

  test('pen interrupts an active two-finger pinch', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 100, clientY: 100 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 200, clientY: 100 })
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 0, clientY: 0, pressure: 0.5 })
    const zoomBefore = useEditorStore.getState().viewport.zoom
    canvas.fire('pointermove', { pointerId: 2, clientX: 400, clientY: 100 })
    expect(useEditorStore.getState().viewport.zoom).toBe(zoomBefore)
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', pressure: 0 })

    expect(kinds(calls)).toEqual(['down', 'up', 'down', 'up'])
    expect(calls[1]).toEqual(['up', 1, 'touch', true])
    expect(calls[3]).toEqual(['up', 0, 'pen', false])
  })

  test('pen taps never produce double tap or context menu', () => {
    const calls = attach()
    for (let i = 0; i < 2; i++) {
      canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 50, clientY: 50, pressure: 0.5 })
      runTimers()
      canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', clientX: 50, clientY: 50, pressure: 0 })
    }
    expect(kinds(calls)).toEqual(['down', 'up', 'down', 'up'])
  })

  test('finger tap before and after a pen stroke is not a double tap', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 50, clientY: 50 })
    canvas.fire('pointerup', { pointerId: 1, clientX: 50, clientY: 50 })
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 50, clientY: 50 })
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', clientX: 50, clientY: 50 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 50, clientY: 50 })
    canvas.fire('pointerup', { pointerId: 2, clientX: 50, clientY: 50 })
    expect(kinds(calls)).not.toContain('doubletap')
  })

  test('cancelled pen stroke reports cancelled and leaves no stray gesture', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 10, clientY: 10, pressure: 0.5 })
    canvas.fire('pointercancel', { pointerId: 10, pointerType: 'pen', clientX: 10, clientY: 10, pressure: 0 })
    canvas.fire('pointermove', { pointerId: 10, pointerType: 'pen', clientX: 20, clientY: 20, pressure: 0.5 })
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', clientX: 20, clientY: 20, pressure: 0 })
    runTimers()
    expect(calls).toEqual([
      ['down', 10, 10, 0, false, 0.5, 'pen'],
      ['up', 0, 'pen', true],
    ])
    expect(canvas.captured.size).toBe(0)
  })

  test('after pen release, palm-sized touches stay rejected while normal fingers work', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 0, clientY: 0 })
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', clientX: 0, clientY: 0 })
    calls.length = 0
    canvas.fire('pointerdown', { pointerId: 2, clientX: 30, clientY: 30, width: 60, height: 60 })
    canvas.fire('pointerdown', { pointerId: 3, clientX: 40, clientY: 40 })
    canvas.fire('pointermove', { pointerId: 3, clientX: 45, clientY: 45 })
    canvas.fire('pointerup', { pointerId: 3, clientX: 45, clientY: 45 })
    canvas.fire('pointerup', { pointerId: 2, clientX: 30, clientY: 30 })
    expect(calls).toEqual([
      ['down', 40, 40, 0, false, 1, 'touch'],
      ['move', 45, 45, false, 1, 'touch'],
      ['up', 0.5, 'touch', false],
    ])
  })

  test('hovering pen does not draw but enables palm rejection', () => {
    const calls = attach()
    canvas.fire('pointermove', { pointerId: 10, pointerType: 'pen', clientX: 5, clientY: 5, pressure: 0 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 30, clientY: 30, width: 60, height: 60 })
    expect(calls).toEqual([])
  })

  test('detach mid-touch drops pointer state, timers and pen history', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 5, clientY: 5 })
    detachTouchHandler()
    expect(pendingTimers.size).toBe(0)
    canvas = createCanvas()
    const calls2 = attach()
    canvas.fire('pointermove', { pointerId: 1, clientX: 9, clientY: 9 })
    canvas.fire('pointerup', { pointerId: 1, clientX: 9, clientY: 9 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 30, clientY: 30, width: 60, height: 60 })
    expect(calls).toEqual([
      ['down', 5, 5, 0, false, 1, 'touch'],
      ['up', 1, 'touch', true],
    ])
    expect(calls2).toEqual([])
    canvas.fire('pointerdown', { pointerId: 3, clientX: 30, clientY: 30 })
    expect(calls2).toEqual([['down', 30, 30, 0, false, 1, 'touch']])
  })
})

describe('coalesced pen samples', () => {
  test('forwards every coalesced sample in order without repeating the last', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 0, clientY: 0, pressure: 0.1 })
    const samples = [
      { clientX: 1, clientY: 1, pressure: 0.2 },
      { clientX: 2, clientY: 2, pressure: 0.3 },
      { clientX: 3, clientY: 3, pressure: 0.4 },
    ]
    canvas.fire('pointermove', {
      pointerId: 10,
      pointerType: 'pen',
      clientX: 3,
      clientY: 3,
      pressure: 0.4,
      getCoalescedEvents: () => samples,
    })
    expect(calls.slice(1)).toEqual([
      ['move', 1, 1, false, 0.2, 'pen'],
      ['move', 2, 2, false, 0.3, 'pen'],
      ['move', 3, 3, false, 0.4, 'pen'],
    ])
  })

  test('falls back to the event when coalesced list is empty or unsupported', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 0, clientY: 0 })
    canvas.fire('pointermove', {
      pointerId: 10,
      pointerType: 'pen',
      clientX: 4,
      clientY: 4,
      getCoalescedEvents: () => [],
    })
    canvas.fire('pointermove', { pointerId: 10, pointerType: 'pen', clientX: 5, clientY: 5 })
    expect(calls.slice(1).map((c) => [c[1], c[2]])).toEqual([
      [4, 4],
      [5, 5],
    ])
  })
})

describe('allowFingerDrawing', () => {
  test('defaults to drawing when the callback is missing', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
    expect(kinds(calls)).toEqual(['down'])
  })

  test('false: single finger pans without reaching the tool', () => {
    const calls = attach(() => false)
    useEditorStore.getState().setPan(100, 50)
    canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 40, clientY: 25 })
    canvas.fire('pointerup', { pointerId: 1, clientX: 40, clientY: 25 })
    const { panX, panY } = useEditorStore.getState().viewport
    expect([panX, panY]).toEqual([130, 65])
    expect(calls).toEqual([])
  })

  test('false: two fingers still pinch, with no cancelled stroke emitted', () => {
    const calls = attach(() => false)
    canvas.fire('pointerdown', { pointerId: 1, clientX: 100, clientY: 100 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 200, clientY: 100 })
    canvas.fire('pointermove', { pointerId: 2, clientX: 300, clientY: 100 })
    expect(useEditorStore.getState().viewport.zoom).toBeCloseTo(2)
    canvas.fire('pointerup', { pointerId: 1 })
    canvas.fire('pointerup', { pointerId: 2 })
    expect(calls).toEqual([])
  })

  test('false: pen still draws and a finger cannot pan during pen contact', () => {
    const calls = attach(() => false)
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 1, clientY: 1, pressure: 0.5 })
    canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 90, clientY: 90 })
    canvas.fire('pointerup', { pointerId: 10, pointerType: 'pen', pressure: 0 })
    const { panX, panY } = useEditorStore.getState().viewport
    expect([panX, panY]).toEqual([0, 0])
    expect(kinds(calls)).toEqual(['down', 'up'])
  })

  test('false: pen landing on a panning finger stops the pan', () => {
    attach(() => false)
    canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 20, clientY: 10 })
    canvas.fire('pointerdown', { pointerId: 10, pointerType: 'pen', clientX: 1, clientY: 1 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 90, clientY: 10 })
    expect(useEditorStore.getState().viewport.panX).toBe(10)
  })

  test('does not affect mouse input', () => {
    const calls = attach(() => false)
    canvas.fire('pointerdown', { pointerId: 1, pointerType: 'mouse', clientX: 10, clientY: 10 })
    canvas.fire('pointermove', { pointerId: 1, pointerType: 'mouse', clientX: 20, clientY: 20 })
    canvas.fire('pointerup', { pointerId: 1, pointerType: 'mouse', clientX: 20, clientY: 20 })
    expect(kinds(calls)).toEqual(['down', 'move', 'up'])
  })
})

describe('touch-only gestures preserved', () => {
  test('long press opens context menu; double tap fires', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 30, clientY: 30 })
    runTimers()
    canvas.fire('pointerup', { pointerId: 1, clientX: 30, clientY: 30 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 32, clientY: 32 })
    canvas.fire('pointerup', { pointerId: 2, clientX: 32, clientY: 32 })
    expect(kinds(calls)).toEqual(['down', 'context', 'up', 'down', 'up', 'doubletap'])
  })

  test('cancelled finger stroke does not count toward double tap', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 30, clientY: 30 })
    canvas.fire('pointercancel', { pointerId: 1, clientX: 30, clientY: 30 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 30, clientY: 30 })
    canvas.fire('pointerup', { pointerId: 2, clientX: 30, clientY: 30 })
    expect(calls.filter((c) => c[0] === 'up')).toEqual([
      ['up', 0.5, 'touch', true],
      ['up', 0.5, 'touch', false],
    ])
    expect(kinds(calls)).not.toContain('doubletap')
  })

  test('pinch cancels a finger stroke once and suppresses its release', () => {
    const calls = attach()
    canvas.fire('pointerdown', { pointerId: 1, clientX: 100, clientY: 100 })
    canvas.fire('pointerdown', { pointerId: 2, clientX: 200, clientY: 100 })
    canvas.fire('pointerup', { pointerId: 2 })
    canvas.fire('pointermove', { pointerId: 1, clientX: 120, clientY: 100 })
    canvas.fire('pointerup', { pointerId: 1 })
    runTimers()
    expect(calls).toEqual([
      ['down', 100, 100, 0, false, 1, 'touch'],
      ['up', 1, 'touch', true],
    ])
  })
})

describe('touch history gestures', () => {
  function history() {
    const { cbs, calls } = createCallbacks(() => false)
    cbs.onHistoryGesture = (action) => calls.push([action])
    attachTouchHandler(canvas as unknown as HTMLCanvasElement, cbs)
    return calls
  }

  test('a short two or three finger tap fires once after the last finger lifts, with no viewport drift', () => {
    const calls = history()
    for (const n of [2, 3, 4]) {
      for (let i = 1; i <= n; i++) canvas.fire('pointerdown', { pointerId: i, clientX: i * 40, timeStamp: i * 25 })
      canvas.fire('pointermove', { pointerId: 1, clientX: 44, timeStamp: 120 })
      for (let i = n; i > 1; i--) canvas.fire('pointerup', { pointerId: i, clientX: i * 40, timeStamp: 150 })
      canvas.fire('pointerup', { pointerId: 1, clientX: 41, timeStamp: 200 })
    }
    expect(calls).toEqual([['undo'], ['redo']])
    expect(useEditorStore.getState().viewport).toMatchObject({ zoom: 1, panX: 0, panY: 0 })
  })

  test('a growing palm cannot trigger history, pan or zoom even when detected at release', () => {
    const calls = history()
    for (const when of ['pointermove', 'pointerup', 'lostpointercapture']) {
      canvas.fire('pointerdown', { pointerId: 1, timeStamp: 0 })
      canvas.fire('pointerdown', { pointerId: 2, clientX: 100, timeStamp: 1 })
      canvas.fire(when, { pointerId: 1, height: 60, timeStamp: 2 })
      canvas.fire('pointerup', { pointerId: 1, timeStamp: 3 })
      canvas.fire('pointerup', { pointerId: 2, clientX: 100, timeStamp: 4 })
    }
    expect(calls).toEqual([])
    expect(canvas.captured.size).toBe(0)
    expect(useEditorStore.getState().viewport).toMatchObject({ zoom: 1, panX: 0, panY: 0 })
  })

  test('a pinch, long hold, cancelled contact or pen takeover never changes history', () => {
    const calls = history()
    for (const event of ['pinch', 'hold', 'cancel', 'pen']) {
      canvas.fire('pointerdown', { pointerId: 1, timeStamp: 0 })
      canvas.fire('pointerdown', { pointerId: 2, clientX: 100, timeStamp: 20 })
      if (event === 'pinch') canvas.fire('pointermove', { pointerId: 2, clientX: 130, timeStamp: 60 })
      if (event === 'pen') {
        canvas.fire('pointerdown', { pointerId: 3, pointerType: 'pen', timeStamp: 80 })
        canvas.fire('pointerup', { pointerId: 3, pointerType: 'pen', timeStamp: 90 })
      }
      canvas.fire(event === 'cancel' ? 'pointercancel' : 'pointerup', { pointerId: 2, clientX: 100, timeStamp: 110 })
      canvas.fire('pointerup', { pointerId: 1, timeStamp: event === 'hold' ? 500 : 140 })
    }
    expect(kinds(calls)).toEqual(['down', 'up'])
    expect(useEditorStore.getState().viewport.zoom).toBeCloseTo(1.3)
  })

  test('hover and barrel metadata reach consumers without a hover stroke', () => {
    const { cbs, calls } = createCallbacks()
    cbs.onPenHover = (e) => calls.push(['hover', e.tiltX, e.tiltY])
    cbs.onPointerDown = (_x, _y, _button, _shift, _pressure, _type, pen) => calls.push(['down', pen!.buttons])
    attachTouchHandler(canvas as unknown as HTMLCanvasElement, cbs)
    canvas.fire('pointermove', { pointerType: 'pen', pressure: 0, tiltX: 26, tiltY: -11 })
    canvas.fire('pointerdown', { pointerType: 'pen', pressure: 0.2, buttons: 32 })
    canvas.fire('pointercancel', { pointerType: 'pen', pressure: 0 })
    expect(calls).toEqual([
      ['hover', 26, -11],
      ['down', 32],
      ['up', 0, 'pen', true],
    ])
  })
})
