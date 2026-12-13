import { describe, test, expect, beforeEach, afterEach } from 'bun:test'
import { buildVariableStrokeOutline } from '@/render/variable-stroke'
import { getPenDefaults, setPenDefaults } from '@/ui/tool-options-state'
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
import { resetPressureMapping, setPressureMapping } from '@/tools/pressure'
import { encodeDocument, decodeDocument } from '@/io/file-format'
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
      let written: ArrayBuffer
      return async () => ({
        getFile: async () => new Blob([written]),
        createWritable: async () => ({
          write: async (bytes: ArrayBuffer) => {
            written = bytes
            onWrite()
          },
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

  describe('pen pressure', () => {
    function pencilLayer(): VectorLayer {
      const ls = useEditorStore.getState().document.artboards[0]!.layers
      return ls[ls.length - 1] as VectorLayer
    }

    beforeEach(() => {
      resetPressureMapping()
      setPressureMapping({ sizeMin: 20, sizeMax: 100, enabled: true })
    })

    afterEach(() => {
      resetPressureMapping()
    })

    test('mouse and touch strokes keep the plain base stroke without a width profile', () => {
      beginPencilStroke(10, 10, artboardId())
      for (let i = 1; i <= 5; i++) updatePencilStroke(10 + i * 10, 10 + i * 3)
      expect(pencilLayer().stroke!.widthProfile).toBeUndefined()
      endPencilStroke()
      const stroke = pencilLayer().stroke!
      expect(stroke.width).toBe(2)
      expect('widthProfile' in stroke).toBe(false)
    })

    test('a mouse-like constant 0.5 from a pen is still treated as real pressure', () => {
      beginPencilStroke(0, 0, artboardId(), 0.5)
      updatePencilStroke(50, 0, 0.5)
      expect(pencilLayer().stroke!.widthProfile).toEqual([
        [0, 0.6],
        [1, 0.6],
      ])
    })

    test('a pen tap commits one pressure-sized dot and cancellation leaves no layer', () => {
      beginPencilStroke(12, 34, artboardId(), 0.5)
      cancelPencilStroke()
      expect(useEditorStore.getState().document.artboards[0]!.layers).toHaveLength(0)
      beginPencilStroke(12, 34, artboardId(), 0.5)
      endPencilStroke()
      const dot = pencilLayer()
      const outline = buildVariableStrokeOutline(dot.paths[0]!, dot.stroke!)!
      expect(dot.stroke!.width).toBe(2)
      expect(dot.stroke!.widthProfile).toEqual([
        [0, 0.6],
        [1, 0.6],
      ])
      for (const p of outline) expect(Math.hypot(p.x - 12, p.y - 34) * 2).toBeCloseTo(1.2)
      expect(Math.max(...outline.map((p) => p.x)) - Math.min(...outline.map((p) => p.x))).toBeCloseTo(1.2)
      expect(pencilLayer().paths[0]!.segments).toEqual([
        { type: 'move', x: 12, y: 34 },
        { type: 'line', x: 12, y: 34 },
      ])
      useEditorStore.getState().undo()
      expect(useEditorStore.getState().document.artboards[0]!.layers).toHaveLength(0)
    })

    test('smoothing softens the preview and finishes at the real tip with the chosen style', () => {
      const old = getPenDefaults()
      try {
        useEditorStore.setState({ penStabilization: 50 })
        setPenDefaults({ strokeWidth: 9, strokeColor: '#2055ee' })
        beginPencilStroke(0, 0, artboardId(), 0.5)
        updatePencilStroke(40, 60, 1)
        expect(pencilLayer().paths[0]!.segments.at(-1)).toMatchObject({ x: 20, y: 30 })
        updatePencilStroke(90, 15, 0.25)
        endPencilStroke()
        const layer = pencilLayer()
        expect(layer.paths[0]!.segments.at(-1)).toMatchObject({ x: 90, y: 15 })
        expect(layer.stroke).toMatchObject({ width: 9, color: '#2055ee' })
        expect(layer.stroke!.widthProfile!.at(-1)).toEqual([1, 0.4])
        useEditorStore.getState().undo()
        useEditorStore.getState().redo()
        expect(pencilLayer()).toEqual(layer)
      } finally {
        useEditorStore.setState({ penStabilization: 0 })
        setPenDefaults(old)
      }
    })

    test('closely spaced pressure samples retain unique ordered width stops', () => {
      beginPencilStroke(0, 0, artboardId(), 0.2)
      updatePencilStroke(0.001, 0, 0.5)
      updatePencilStroke(120, 0, 0.9)
      endPencilStroke()
      const stops = pencilLayer().stroke!.widthProfile!
      expect(stops[0]![0]).toBe(0)
      expect(stops.at(-1)![0]).toBe(1)
      for (let i = 1; i < stops.length; i++) expect(stops[i]![0]).toBeGreaterThan(stops[i - 1]![0])
    })

    test('preview carries a live profile normalized by traveled distance', () => {
      beginPencilStroke(0, 0, artboardId(), 0)
      updatePencilStroke(30, 0, 0.5)
      updatePencilStroke(30, 40, 1)

      const stroke = pencilLayer().stroke!
      expect(stroke.width).toBe(2)
      // Traveled 30 then 40: the middle sample sits at 30/70, not at index 1/2
      expect(stroke.widthProfile).toEqual([
        [0, 0.2],
        [0.4286, 0.6],
        [1, 1],
      ])
    })

    test('the committed layer keeps an editable profile within the mapped size range', () => {
      beginPencilStroke(10, 20, artboardId(), 0.1)
      const pts: Array<[number, number, number]> = [
        [15, 25, 0.3],
        [20, 30, 0.6],
        [25, 35, 0.9],
        [30, 45, 0.7],
        [40, 55, 0.4],
        [50, 70, 0.2],
      ]
      for (const [x, y, p] of pts) updatePencilStroke(x, y, p)
      endPencilStroke()

      const layer = pencilLayer()
      expect(layer.paths[0]!.segments.some((s) => s.type === 'cubic')).toBe(true)
      const profile = layer.stroke!.widthProfile!
      expect(profile[0]).toEqual([0, 0.28])
      expect(profile[profile.length - 1]).toEqual([1, 0.36])
      expect(Math.max(...profile.map(([, w]) => w))).toBeCloseTo(0.92, 5)
      for (let i = 1; i < profile.length; i++) expect(profile[i]![0]).toBeGreaterThan(profile[i - 1]![0])
      for (const [, w] of profile) {
        expect(w).toBeGreaterThanOrEqual(0.2)
        expect(w).toBeLessThanOrEqual(1)
      }
    })

    test('repeated coordinates update pressure in place instead of stacking entries', () => {
      beginPencilStroke(0, 0, artboardId(), 0.1)
      updatePencilStroke(0, 0, 0.4)
      updatePencilStroke(0, 0, 0.8)
      expect(pencilLayer().stroke!.widthProfile).toEqual([
        [0, 0.84],
        [1, 0.84],
      ])

      updatePencilStroke(20, 0, 0.2)
      updatePencilStroke(20, 0, 1)
      updatePencilStroke(40, 0, 1)
      endPencilStroke()
      expect(pencilLayer().stroke!.widthProfile).toEqual([
        [0, 0.84],
        [0.5, 1],
        [1, 1],
      ])
    })

    test('undefined samples mid-stroke reuse surrounding pressure', () => {
      beginPencilStroke(0, 0, artboardId(), 1)
      updatePencilStroke(10, 0)
      updatePencilStroke(20, 0, 0)
      updatePencilStroke(40, 0)
      expect(pencilLayer().stroke!.widthProfile).toEqual([
        [0, 1],
        [0.5, 0.2],
        [1, 0.2],
      ])
    })

    test('disabled mapping ignores pen pressure', () => {
      setPressureMapping({ enabled: false })
      beginPencilStroke(0, 0, artboardId(), 0.1)
      updatePencilStroke(20, 0, 0.9)
      updatePencilStroke(40, 0, 0.3)
      endPencilStroke()
      expect(pencilLayer().stroke!.widthProfile).toBeUndefined()
    })

    test('a flat 100% size range adds no profile', () => {
      setPressureMapping({ sizeMin: 100, sizeMax: 100 })
      beginPencilStroke(0, 0, artboardId(), 0.1)
      updatePencilStroke(20, 0, 0.9)
      endPencilStroke()
      expect(pencilLayer().stroke!.widthProfile).toBeUndefined()
    })

    test('mapping changes mid-stroke do not alter the active stroke', () => {
      beginPencilStroke(0, 0, artboardId(), 0)
      setPressureMapping({ sizeMin: 50 })
      updatePencilStroke(20, 0, 1)
      endPencilStroke()
      expect(pencilLayer().stroke!.widthProfile).toEqual([
        [0, 0.2],
        [1, 1],
      ])
    })

    test('a following mouse stroke does not inherit pen samples', () => {
      beginPencilStroke(0, 0, artboardId(), 0.2)
      updatePencilStroke(20, 0, 0.9)
      endPencilStroke()
      beginPencilStroke(50, 50, artboardId())
      updatePencilStroke(80, 80)
      endPencilStroke()
      expect(pencilLayer().stroke!.widthProfile).toBeUndefined()
    })

    test('long noisy strokes keep a bounded profile', () => {
      beginPencilStroke(0, 0, artboardId(), 0.5)
      for (let i = 1; i <= 1200; i++) updatePencilStroke(i * 0.5, Math.sin(i / 20) * 10, i % 2 ? 0.1 : 0.9)
      const preview = pencilLayer().stroke!.widthProfile!
      expect(preview.length).toBeLessThanOrEqual(66)
      endPencilStroke()
      const profile = pencilLayer().stroke!.widthProfile!
      expect(profile.length).toBeLessThanOrEqual(66)
      expect(profile[0]![0]).toBe(0)
      expect(profile[profile.length - 1]![0]).toBe(1)
      for (let i = 1; i < profile.length; i++) expect(profile[i]![0]).toBeGreaterThan(profile[i - 1]![0])
    })

    test('smooth pressure drift is not sampled on every event', () => {
      beginPencilStroke(0, 0, artboardId(), 0.5)
      for (let i = 1; i <= 200; i++) updatePencilStroke(i, 0, 0.5 + i * 0.0001)
      endPencilStroke()
      expect(pencilLayer().stroke!.widthProfile!.length).toBeLessThanOrEqual(4)
    })

    test('undo/redo restores the exact committed profile and creates one entry', () => {
      const startLen = useEditorStore.getState().history.length
      beginPencilStroke(10, 20, artboardId(), 0.2)
      updatePencilStroke(20, 30, 0.6)
      updatePencilStroke(30, 45, 1)
      updatePencilStroke(50, 70, 0.4)
      endPencilStroke()
      expect(useEditorStore.getState().history.length).toBe(startLen + 1)
      const committed = structuredClone(pencilLayer())
      expect(committed.stroke!.widthProfile!.length).toBeGreaterThan(2)

      useEditorStore.getState().undo()
      expect(useEditorStore.getState().document.artboards[0]!.layers).toHaveLength(0)
      useEditorStore.getState().redo()
      expect(pencilLayer()).toEqual(committed)
    })

    test('cancel discards the pressured preview', () => {
      beginPencilStroke(0, 0, artboardId(), 0.2)
      updatePencilStroke(20, 0, 0.9)
      cancelPencilStroke()
      expect(useEditorStore.getState().document.artboards[0]!.layers).toHaveLength(0)
      expect(useEditorStore.getState().history).toHaveLength(0)
    })

    test('the profile survives save and reopen', () => {
      beginPencilStroke(10, 20, artboardId(), 0.2)
      updatePencilStroke(20, 30, 0.6)
      updatePencilStroke(30, 45, 1)
      updatePencilStroke(50, 70, 0.4)
      endPencilStroke()
      const committed = structuredClone(pencilLayer())

      const reopened = decodeDocument(encodeDocument(useEditorStore.getState().document))
      const layer = reopened.artboards[0]!.layers.find((l) => l.id === committed.id) as VectorLayer
      expect(layer.stroke).toEqual(committed.stroke)
      expect(layer.paths).toEqual(committed.paths)
    })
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
