import { describe, test, expect, beforeEach, afterEach } from 'bun:test'
import { useEditorStore } from '@/store/editor.store'
import { useToastStore } from '@/ui/toast'
import { attachTouchHandler, detachTouchHandler } from '@/tools/touch-handler'
import {
  beginPencilStroke,
  updatePencilStroke,
  endPencilStroke,
  cancelPencilStroke,
  isPencilDrawing,
} from '@/tools/pencil'
import type { VectorLayer } from '@/types'

// ── Helpers ──

function resetStore() {
  useEditorStore.getState().newDocument({ title: 'Test', width: 200, height: 200 })
}

function artboardId(): string {
  return useEditorStore.getState().document.artboards[0]!.id
}

// ── Tests ──

describe('Pencil Tool', () => {
  beforeEach(() => {
    // Discard strokes left active by previous tests while their artboard still exists
    cancelPencilStroke()
    resetStore()
  })

  describe('isPencilDrawing', () => {
    test('returns false initially', () => {
      expect(isPencilDrawing()).toBe(false)
    })

    test('returns true after beginPencilStroke', () => {
      beginPencilStroke(10, 20, artboardId())
      expect(isPencilDrawing()).toBe(true)
    })

    test('returns false after endPencilStroke', () => {
      beginPencilStroke(10, 20, artboardId())
      expect(isPencilDrawing()).toBe(true)
      endPencilStroke()
      expect(isPencilDrawing()).toBe(false)
    })
  })

  describe('beginPencilStroke', () => {
    test('initializes stroke state', () => {
      beginPencilStroke(50, 60, artboardId())
      expect(isPencilDrawing()).toBe(true)
    })
  })

  describe('updatePencilStroke', () => {
    test('does nothing when not active', () => {
      const layerCount = useEditorStore.getState().document.artboards[0]!.layers.length
      updatePencilStroke(100, 100)
      expect(useEditorStore.getState().document.artboards[0]!.layers.length).toBe(layerCount)
    })

    test('creates a new layer on first update', () => {
      const initialLayerCount = useEditorStore.getState().document.artboards[0]!.layers.length

      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)

      const artboard = useEditorStore.getState().document.artboards[0]!
      expect(artboard.layers.length).toBe(initialLayerCount + 1)

      const newLayer = artboard.layers[artboard.layers.length - 1]!
      expect(newLayer.type).toBe('vector')
      expect(newLayer.name).toContain('Pencil')
    })

    test('creates layer with stroke and no fill', () => {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)

      const artboard = useEditorStore.getState().document.artboards[0]!
      const layer = artboard.layers[artboard.layers.length - 1]!
      if (layer.type === 'vector') {
        expect(layer.stroke).not.toBeNull()
        expect(layer.stroke!.width).toBe(2)
        expect(layer.fill).toBeNull()
      }
    })

    test('updates the same layer on subsequent points', () => {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)
      const layerCount1 = useEditorStore.getState().document.artboards[0]!.layers.length

      updatePencilStroke(50, 60)
      const layerCount2 = useEditorStore.getState().document.artboards[0]!.layers.length

      // Should not add more layers
      expect(layerCount2).toBe(layerCount1)
    })

    test('builds segments from accumulated points', () => {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)
      updatePencilStroke(50, 60)
      updatePencilStroke(70, 80)

      const artboard = useEditorStore.getState().document.artboards[0]!
      const layer = artboard.layers[artboard.layers.length - 1]!
      if (layer.type === 'vector') {
        const path = layer.paths[0]!
        // Should have move + 3 line segments (4 total: initial point + 3 updates)
        expect(path.segments.length).toBeGreaterThanOrEqual(3)
        expect(path.segments[0]!.type).toBe('move')
      }
    })

    test('selects the created layer', () => {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)

      const selection = useEditorStore.getState().selection
      expect(selection.layerIds.length).toBe(1)
    })
  })

  describe('endPencilStroke', () => {
    test('does nothing when not active', () => {
      endPencilStroke()
      expect(isPencilDrawing()).toBe(false)
    })

    test('simplifies path with curves when enough points', () => {
      beginPencilStroke(10, 20, artboardId())
      // Add enough points for simplification (more than 2)
      updatePencilStroke(15, 25)
      updatePencilStroke(20, 30)
      updatePencilStroke(25, 35)
      updatePencilStroke(30, 45)
      updatePencilStroke(40, 55)
      updatePencilStroke(50, 70)

      endPencilStroke()
      expect(isPencilDrawing()).toBe(false)

      // The path should now contain cubic segments from curve fitting
      const artboard = useEditorStore.getState().document.artboards[0]!
      const layer = artboard.layers[artboard.layers.length - 1]!
      if (layer.type === 'vector') {
        const path = layer.paths[0]!
        // First segment should be move
        expect(path.segments[0]!.type).toBe('move')
        // At least one cubic segment should exist
        const hasCubic = path.segments.some((s) => s.type === 'cubic')
        expect(hasCubic).toBe(true)
      }
    })

    test('resets state after ending', () => {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)
      endPencilStroke()

      expect(isPencilDrawing()).toBe(false)
    })

    test('keeps simple path with 2 or fewer points', () => {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(30, 40)
      // Only 2 points: start + one update. endPencilStroke won't simplify
      endPencilStroke()

      expect(isPencilDrawing()).toBe(false)
    })
  })

  describe('history lifecycle', () => {
    function addRect(name: string): string {
      const layer: VectorLayer = {
        id: `rect-${name}`,
        name,
        type: 'vector',
        visible: true,
        locked: false,
        opacity: 1,
        blendMode: 'normal',
        transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
        effects: [],
        paths: [
          {
            id: `p-${name}`,
            segments: [
              { type: 'move', x: 0, y: 0 },
              { type: 'line', x: 10, y: 0 },
            ],
            closed: true,
          },
        ],
        fill: null,
        stroke: null,
      }
      useEditorStore.getState().addLayer(artboardId(), layer)
      return layer.id
    }

    function drawCurve() {
      beginPencilStroke(10, 20, artboardId())
      updatePencilStroke(15, 25)
      updatePencilStroke(20, 30)
      updatePencilStroke(25, 35)
      updatePencilStroke(30, 45)
      updatePencilStroke(40, 55)
      updatePencilStroke(50, 70)
    }

    function layers() {
      return useEditorStore.getState().document.artboards[0]!.layers
    }

    test('records exactly one history entry for a completed stroke and none while previewing', () => {
      const before = useEditorStore.getState()
      const startLen = before.history.length
      const startIdx = before.historyIndex

      drawCurve()
      expect(useEditorStore.getState().history.length).toBe(startLen)
      expect(useEditorStore.getState().historyIndex).toBe(startIdx)

      endPencilStroke()
      expect(useEditorStore.getState().history.length).toBe(startLen + 1)
      expect(useEditorStore.getState().historyIndex).toBe(startIdx + 1)
    })

    test('redo restores the completed curve, not the initial preview geometry', () => {
      const initialCount = layers().length
      drawCurve()
      endPencilStroke()

      const committed = structuredClone(layers()[layers().length - 1]!) as VectorLayer
      expect(committed.paths[0]!.segments.some((s) => s.type === 'cubic')).toBe(true)

      useEditorStore.getState().undo()
      expect(layers().length).toBe(initialCount)

      useEditorStore.getState().redo()
      expect(layers().length).toBe(initialCount + 1)
      expect(layers()[layers().length - 1]).toEqual(committed)
    })

    test('undo restores the prior selection and redo reselects the stroke', () => {
      const priorId = addRect('prior')
      useEditorStore.getState().selectLayer(priorId)

      drawCurve()
      endPencilStroke()
      const pencilId = layers()[layers().length - 1]!.id
      expect(useEditorStore.getState().selection.layerIds).toEqual([pencilId])

      useEditorStore.getState().undo()
      expect(useEditorStore.getState().selection.layerIds).toEqual([priorId])

      useEditorStore.getState().redo()
      expect(useEditorStore.getState().selection.layerIds).toEqual([pencilId])
    })

    test('undo with empty prior selection leaves no stale selection of the removed stroke', () => {
      useEditorStore.getState().deselectAll()
      drawCurve()
      endPencilStroke()

      useEditorStore.getState().undo()
      expect(useEditorStore.getState().selection.layerIds).toEqual([])
    })

    test('cancel removes the preview, restores selection, and creates no history', () => {
      const priorId = addRect('prior')
      useEditorStore.getState().selectLayer(priorId)
      const initialCount = layers().length
      const startLen = useEditorStore.getState().history.length
      const startIdx = useEditorStore.getState().historyIndex

      drawCurve()
      expect(layers().length).toBe(initialCount + 1)
      cancelPencilStroke()

      expect(isPencilDrawing()).toBe(false)
      expect(layers().length).toBe(initialCount)
      expect(useEditorStore.getState().history.length).toBe(startLen)
      expect(useEditorStore.getState().historyIndex).toBe(startIdx)
      expect(useEditorStore.getState().selection.layerIds).toEqual([priorId])

      // A later end must not resurrect the cancelled stroke
      endPencilStroke()
      expect(layers().length).toBe(initialCount)
      expect(useEditorStore.getState().history.length).toBe(startLen)
    })

    test('cancel keeps the redo stack intact', () => {
      addRect('redoable')
      useEditorStore.getState().undo()
      expect(useEditorStore.getState().canRedo()).toBe(true)

      drawCurve()
      cancelPencilStroke()

      expect(useEditorStore.getState().canRedo()).toBe(true)
      useEditorStore.getState().redo()
      expect(layers().some((l) => l.id === 'rect-redoable')).toBe(true)
    })

    test('completing a stroke after undo discards the redo branch', () => {
      addRect('branch')
      useEditorStore.getState().undo()
      expect(useEditorStore.getState().canRedo()).toBe(true)

      drawCurve()
      endPencilStroke()

      const s = useEditorStore.getState()
      expect(s.canRedo()).toBe(false)
      expect(s.historyIndex).toBe(s.history.length - 1)
      expect(layers().some((l) => l.id === 'rect-branch')).toBe(false)

      s.undo()
      s.redo()
      expect(layers().some((l) => l.id === 'rect-branch')).toBe(false)
      expect(layers()[layers().length - 1]!.name).toContain('Pencil')
    })

    test('subscribers see isPencilDrawing() false when the committed stroke enters history', () => {
      const observed: Array<{ drawing: boolean; historyLength: number }> = []
      const unsubscribe = useEditorStore.subscribe((s) => {
        observed.push({ drawing: isPencilDrawing(), historyLength: s.history.length })
      })
      const startLen = useEditorStore.getState().history.length
      try {
        drawCurve()
        endPencilStroke()
      } finally {
        unsubscribe()
      }

      const commits = observed.filter((o) => o.historyLength === startLen + 1)
      expect(commits.length).toBeGreaterThan(0)
      expect(commits.every((o) => !o.drawing)).toBe(true)
      // Preview-only notifications all happened while the stroke was still active
      expect(observed.filter((o) => o.historyLength === startLen).every((o) => o.drawing)).toBe(true)
    })

    describe('interruptions', () => {
      function pencilLayers() {
        return layers().filter((l) => l.name.startsWith('Pencil'))
      }

      test('undo mid-stroke cancels only the preview', () => {
        const priorId = addRect('prior')
        useEditorStore.getState().selectLayer(priorId)
        const startLen = useEditorStore.getState().history.length
        const startIdx = useEditorStore.getState().historyIndex

        drawCurve()
        useEditorStore.getState().undo()

        expect(isPencilDrawing()).toBe(false)
        expect(pencilLayers()).toEqual([])
        expect(layers().some((l) => l.id === priorId)).toBe(true)
        expect(useEditorStore.getState().history.length).toBe(startLen)
        expect(useEditorStore.getState().historyIndex).toBe(startIdx)
        expect(useEditorStore.getState().selection.layerIds).toEqual([priorId])

        // The next undo targets the rect again
        useEditorStore.getState().undo()
        expect(layers().some((l) => l.id === priorId)).toBe(false)
      })

      test('redo mid-stroke drops the preview and redoes into the pre-stroke document', () => {
        addRect('redoable')
        useEditorStore.getState().undo()
        const before = structuredClone(layers())

        drawCurve()
        useEditorStore.getState().redo()

        expect(isPencilDrawing()).toBe(false)
        expect(pencilLayers()).toEqual([])
        expect(layers()).toEqual([...before, expect.objectContaining({ id: 'rect-redoable' })])
        expect(useEditorStore.getState().canRedo()).toBe(false)
      })

      test('switching tools mid-stroke commits the stroke as one history entry', () => {
        useEditorStore.getState().setActiveTool('pencil')
        const startLen = useEditorStore.getState().history.length

        drawCurve()
        useEditorStore.getState().setActiveTool('pencil')
        expect(isPencilDrawing()).toBe(true)

        useEditorStore.getState().setActiveTool('select')
        expect(isPencilDrawing()).toBe(false)
        expect(useEditorStore.getState().history.length).toBe(startLen + 1)
        const committed = pencilLayers()
        expect(committed.length).toBe(1)
        expect((committed[0] as VectorLayer).paths[0]!.segments.some((s) => s.type === 'cubic')).toBe(true)

        useEditorStore.getState().undo()
        expect(pencilLayers()).toEqual([])
      })
    })
  })

  describe('save', () => {
    const originalWindow = (globalThis as any).window

    function installPicker(picker: () => Promise<unknown>) {
      ;(globalThis as any).window = { showSaveFilePicker: picker }
    }

    function writablePicker(onWrite: () => void) {
      return async () => ({
        createWritable: async () => ({
          write: async () => onWrite(),
          close: async () => {},
        }),
      })
    }

    function drawCurve() {
      beginPencilStroke(10, 20, artboardId())
      for (const [x, y] of [
        [15, 25],
        [20, 30],
        [25, 35],
        [30, 45],
        [40, 55],
      ] as const) {
        updatePencilStroke(x, y)
      }
    }

    beforeEach(() => {
      useToastStore.setState({ toasts: [] })
    })

    afterEach(() => {
      if (originalWindow === undefined) delete (globalThis as any).window
      else (globalThis as any).window = originalWindow
    })

    for (const action of ['save', 'saveAs'] as const) {
      test(`${action} mid-stroke commits the stroke before encoding`, async () => {
        const startLen = useEditorStore.getState().history.length
        let atWrite: { drawing: boolean; historyLength: number; pencilCount: number } | null = null
        installPicker(
          writablePicker(() => {
            const s = useEditorStore.getState()
            atWrite = {
              drawing: isPencilDrawing(),
              historyLength: s.history.length,
              pencilCount: s.document.artboards[0]!.layers.filter((l) => l.name.startsWith('Pencil')).length,
            }
          }),
        )

        drawCurve()
        await useEditorStore.getState()[action]()

        expect(atWrite!).toEqual({ drawing: false, historyLength: startLen + 1, pencilCount: 1 })
        expect(useEditorStore.getState().isDirty).toBe(false)
      })

      test(`${action} failure in the browser shows an error toast`, async () => {
        installPicker(async () => {
          throw new Error('disk full')
        })
        const originalError = console.error
        console.error = () => {}
        try {
          await useEditorStore.getState()[action]()
        } finally {
          console.error = originalError
        }

        const toasts = useToastStore.getState().toasts
        expect(toasts.length).toBe(1)
        expect(toasts[0]!.severity).toBe('error')
        expect(toasts[0]!.message).toContain('disk full')
      })

      test(`${action} picker cancellation shows no toast`, async () => {
        installPicker(async () => {
          throw Object.assign(new Error('cancelled'), { name: 'AbortError' })
        })
        await useEditorStore.getState()[action]()
        expect(useToastStore.getState().toasts).toEqual([])
      })
    }
  })

  describe('touch interruptions', () => {
    function mockCanvas() {
      const listeners = new Map<string, Array<(e: unknown) => void>>()
      return {
        style: { touchAction: '' },
        addEventListener: (type: string, fn: (e: unknown) => void) => {
          listeners.set(type, [...(listeners.get(type) ?? []), fn])
        },
        removeEventListener: (type: string, fn: (e: unknown) => void) => {
          listeners.set(
            type,
            (listeners.get(type) ?? []).filter((f) => f !== fn),
          )
        },
        setPointerCapture: () => {},
        releasePointerCapture: () => {},
        fire(type: string, e: Record<string, unknown>) {
          for (const fn of listeners.get(type) ?? []) {
            fn({ type, pressure: 0.5, pointerType: 'touch', width: 2, height: 2, preventDefault: () => {}, ...e })
          }
        },
      }
    }

    let canvas: ReturnType<typeof mockCanvas>
    let ups: boolean[]

    beforeEach(() => {
      canvas = mockCanvas()
      ups = []
      attachTouchHandler(canvas as unknown as HTMLCanvasElement, {
        onPointerDown: () => {},
        onPointerMove: () => {},
        onPointerUp: (_pressure, _pointerType, cancelled) => ups.push(cancelled),
        onContextMenu: () => {},
        onDoubleTap: () => {},
        getCanvasRect: () => ({ left: 0, top: 0 }) as DOMRect,
      })
    })

    afterEach(() => {
      detachTouchHandler()
    })

    test('pointerup is reported as a normal release', () => {
      canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
      canvas.fire('pointerup', { pointerId: 1, clientX: 10, clientY: 10 })
      expect(ups).toEqual([false])
    })

    test('pointercancel is reported as cancelled', () => {
      canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
      canvas.fire('pointercancel', { pointerId: 1, clientX: 10, clientY: 10 })
      expect(ups).toEqual([true])
    })

    test('a second finger starting a pinch reports the first stroke as cancelled', () => {
      canvas.fire('pointerdown', { pointerId: 1, clientX: 10, clientY: 10 })
      canvas.fire('pointerdown', { pointerId: 2, clientX: 100, clientY: 100 })
      expect(ups).toEqual([true])
    })
  })

  test('releasing a deleted preview cannot resurrect it', () => {
    beginPencilStroke(10, 10, artboardId())
    updatePencilStroke(20, 30)
    const store = useEditorStore.getState()
    store.removeLayerSilent(artboardId(), store.selection.layerIds[0]!)
    endPencilStroke()
    expect(isPencilDrawing()).toBe(false)
    expect(useEditorStore.getState().document.artboards[0]!.layers).toHaveLength(0)
    expect(useEditorStore.getState().history).toHaveLength(0)
  })

  describe('multiple strokes', () => {
    test('can draw multiple independent strokes', () => {
      // First stroke
      beginPencilStroke(10, 10, artboardId())
      updatePencilStroke(20, 20)
      updatePencilStroke(30, 30)
      endPencilStroke()

      const layerCount1 = useEditorStore.getState().document.artboards[0]!.layers.length

      // Second stroke
      beginPencilStroke(50, 50, artboardId())
      updatePencilStroke(60, 60)
      updatePencilStroke(70, 70)
      endPencilStroke()

      const layerCount2 = useEditorStore.getState().document.artboards[0]!.layers.length
      expect(layerCount2).toBe(layerCount1 + 1)
    })
  })
})
