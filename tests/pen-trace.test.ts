import { expect, test } from 'bun:test'
import { readPenTrace, startPenTrace, stopPenTrace, usePenTraceStatus } from '@/tools/pen-trace'

test('web diagnostics start disabled and do not attach an Android summary or document identifiers', async () => {
  expect(readPenTrace().recording).toBe(false)
  const transitions: boolean[] = []
  const unsubscribe = usePenTraceStatus.subscribe((state) => transitions.push(state.recording))
  try {
    await startPenTrace()
    expect(readPenTrace().recording).toBe(true)
    await stopPenTrace()
    await stopPenTrace()
    const trace = JSON.parse(JSON.stringify(readPenTrace()))
    expect(transitions).toEqual([true, false])
    expect(trace.recording).toBe(false)
    expect(trace.samples).toEqual([])
    expect(trace.frames).toEqual([])
    expect(trace).not.toHaveProperty('android')
    expect(trace).not.toHaveProperty('documentId')
    expect(trace).not.toHaveProperty('artboardId')
    expect(usePenTraceStatus.getState().pending).toBe(false)
  } finally {
    unsubscribe()
    await stopPenTrace()
  }
})
