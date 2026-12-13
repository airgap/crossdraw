import { Capacitor, registerPlugin } from '@capacitor/core'
import { create } from 'zustand'
import { translateLabel } from '@/i18n'
import { addToast } from '@/ui/toast'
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

interface AndroidPenCounts {
  penSamples: number
  historicalSamples: number
  genericMotionSamples: number
  tiltSamples: number
  pressureSamples: number
  hoverSamples: number
  primaryButtonSamples: number
  secondaryButtonSamples: number
  eraserSamples: number
  touchContacts: number
}

const diagnostics = registerPlugin<{ start(): Promise<void>; stop(): Promise<AndroidPenCounts> }>('PenDiagnostics')
export const usePenTraceStatus = create<{ recording: boolean; pending: boolean; android?: AndroidPenCounts }>(() => ({
  recording: false,
  pending: false,
}))
const samples: PenSample[] = []
const frames: number[] = []
let pendingFrame = 0
let nextSample = 0

export async function startPenTrace() {
  if (usePenTraceStatus.getState().pending) return
  if (Capacitor.getPlatform() === 'android') {
    if (usePenTraceStatus.getState().recording) await stopPenTrace()
    usePenTraceStatus.setState({ pending: true })
    try {
      await diagnostics.start()
    } catch (error) {
      usePenTraceStatus.setState({ pending: false })
      addToast(translateLabel('Could not record Android input.') + ' ' + String(error), 'error')
      return
    }
  }
  if (pendingFrame) cancelAnimationFrame(pendingFrame)
  pendingFrame = 0
  nextSample = samples.length = frames.length = 0
  usePenTraceStatus.setState({ recording: true, pending: false, android: undefined })
}

export async function stopPenTrace() {
  if (!usePenTraceStatus.getState().recording) return
  if (pendingFrame) cancelAnimationFrame(pendingFrame)
  pendingFrame = 0
  const native = Capacitor.getPlatform() === 'android'
  usePenTraceStatus.setState({ recording: false, pending: native })
  if (native) {
    try {
      const android = await diagnostics.stop()
      usePenTraceStatus.setState({ android, pending: false })
    } catch (error) {
      usePenTraceStatus.setState({ pending: false })
      addToast(translateLabel('Could not record Android input.') + ' ' + String(error), 'error')
    }
  }
}

export function recordPenSample(e: PointerEvent, hover = false) {
  if (!usePenTraceStatus.getState().recording || samples.length >= 10000) return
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
    if (samples.length === 10000) void stopPenTrace()
  })
}

export function readPenTrace() {
  const { recording, android } = usePenTraceStatus.getState()
  const delays = samples.flatMap((s) => (s.frame === undefined ? [] : [s.frame - s.arrived])).sort((a, b) => a - b)
  const { activeTool, penStabilization, touchMode } = useEditorStore.getState()
  const board = getActiveArtboard()
  return {
    recording,
    ...(android && { android }),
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
