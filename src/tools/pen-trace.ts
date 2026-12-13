import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { getPressureMapping } from '@/tools/pressure'

// Bounded, opt-in and local. Avoid logging artwork coordinates or document IDs.
interface PenSample {
  type: string
  timestamp: number
  arrived: number
  pressure: number
  tiltX: number
  tiltY: number
  button: number
  buttons: number
  frame?: number
}

const samples: PenSample[] = []
const frames: number[] = []
let recording = false
let pendingFrame = 0
let nextSample = 0

export function startPenTrace() {
  stopPenTrace()
  nextSample = samples.length = frames.length = 0
  recording = true
}

export function stopPenTrace() {
  if (pendingFrame) cancelAnimationFrame(pendingFrame)
  pendingFrame = 0
  recording = false
}

export function recordPenSample(e: PointerEvent, hover = false) {
  if (!recording || samples.length >= 10000) return
  samples.push({
    type: hover ? 'hover' : e.type,
    timestamp: e.timeStamp,
    arrived: performance.now(),
    pressure: e.pressure,
    tiltX: e.tiltX,
    tiltY: e.tiltY,
    button: e.button,
    buttons: e.buttons,
  })
  if (pendingFrame) return
  pendingFrame = requestAnimationFrame(() => {
    const now = performance.now()
    frames.push(now)
    while (nextSample < samples.length) samples[nextSample++]!.frame = now
    pendingFrame = 0
    if (samples.length === 10000) recording = false
  })
}

export function readPenTrace() {
  const delays = samples.flatMap((s) => (s.frame === undefined ? [] : [s.frame - s.arrived])).sort((a, b) => a - b)
  const { activeTool, penStabilization, touchMode } = useEditorStore.getState()
  const board = getActiveArtboard()
  return {
    recording,
    penStabilization,
    activeTool,
    touchMode,
    canvas: board && [board.width, board.height],
    dynamics: getPressureMapping(),
    p95ArrivalToAnimationFrameMs: delays[Math.ceil(delays.length * 0.95) - 1],
    frames,
    samples,
  }
}
