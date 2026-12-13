import { describe, test, expect, beforeAll, afterAll } from 'bun:test'
import * as variableStroke from '@/render/variable-stroke'
import { WIDTH_PRESETS, renderVariableStroke } from '@/render/variable-stroke'
import { exportArtboardToSVG } from '@/io/svg-export'
import { exportArtboardToBlob } from '@/io/raster-export'
import type { DesignDocument, Path, Segment, Stroke, VectorLayer } from '@/types'

// ── Recording canvas (used for both preview and PNG export paths) ──

interface Call {
  method: string
  args: any[]
  globalAlpha: number
  fillStyle: unknown
}

function createRecordingContext() {
  const calls: Call[] = []
  const ctx: any = {
    globalAlpha: 1,
    globalCompositeOperation: 'source-over',
    fillStyle: '#000',
    strokeStyle: '#000',
    lineWidth: 1,
    lineCap: 'butt',
    lineJoin: 'miter',
  }
  for (const method of [
    'save',
    'restore',
    'scale',
    'translate',
    'rotate',
    'fillRect',
    'beginPath',
    'moveTo',
    'lineTo',
    'closePath',
    'fill',
    'stroke',
    'setLineDash',
    'clip',
    'drawImage',
  ]) {
    ctx[method] = (...args: any[]) =>
      calls.push({ method, args, globalAlpha: ctx.globalAlpha, fillStyle: ctx.fillStyle })
  }
  return { ctx, calls }
}

const recordedContexts: ReturnType<typeof createRecordingContext>[] = []

class RecordingOffscreenCanvas {
  width: number
  height: number
  private rec = createRecordingContext()
  constructor(w: number, h: number) {
    this.width = w
    this.height = h
    this.rec.ctx.canvas = this
    recordedContexts.push(this.rec)
  }
  getContext() {
    return this.rec.ctx
  }
  convertToBlob(opts?: { type?: string }) {
    return Promise.resolve(new Blob(['png'], { type: opts?.type ?? 'image/png' }))
  }
}

class StubPath2D {
  moveTo() {}
  lineTo() {}
  bezierCurveTo() {}
  quadraticCurveTo() {}
  closePath() {}
  addPath() {}
}

const origOffscreenCanvas = globalThis.OffscreenCanvas
const origPath2D = (globalThis as any).Path2D

beforeAll(() => {
  ;(globalThis as any).OffscreenCanvas = RecordingOffscreenCanvas
  ;(globalThis as any).Path2D = StubPath2D
})

afterAll(() => {
  ;(globalThis as any).OffscreenCanvas = origOffscreenCanvas
  if (origPath2D !== undefined) (globalThis as any).Path2D = origPath2D
  else delete (globalThis as any).Path2D
})

// ── Fixtures ──

function makeStroke(overrides: Partial<Stroke> = {}): Stroke {
  return {
    width: 10,
    color: '#ff0000',
    opacity: 1,
    position: 'center',
    linecap: 'butt',
    linejoin: 'miter',
    miterLimit: 10,
    widthProfile: WIDTH_PRESETS.taper,
    ...overrides,
  }
}

const straightLine: Segment[] = [
  { type: 'move', x: 0, y: 0 },
  { type: 'line', x: 100, y: 0 },
]

// Symmetric curve: its arc-length midpoint is the parametric midpoint (50, 30).
const symmetricCubic: Segment[] = [
  { type: 'move', x: 0, y: 0 },
  { type: 'cubic', cp1x: 30, cp1y: 40, cp2x: 70, cp2y: 40, x: 100, y: 0 },
]

function makePath(segments: Segment[]): Path {
  return { id: 'p1', segments, closed: false }
}

function makeLayer(overrides: Partial<VectorLayer> = {}): VectorLayer {
  return {
    id: 'v1',
    name: 'Tapered',
    type: 'vector',
    visible: true,
    locked: false,
    opacity: 0.5,
    blendMode: 'normal',
    transform: { x: 10, y: 20, scaleX: 2, scaleY: 2, rotation: 30 },
    effects: [],
    paths: [makePath(straightLine)],
    fill: { type: 'solid', color: '#00ff00', opacity: 1 },
    stroke: makeStroke({ opacity: 0.6 }),
    ...overrides,
  } as VectorLayer
}

function makeDoc(layers: VectorLayer[]): DesignDocument {
  return {
    id: 'doc',
    metadata: {
      title: 'Taper',
      author: '',
      created: '2026-01-01T00:00:00.000Z',
      modified: '2026-01-01T00:00:00.000Z',
      colorspace: 'srgb',
      width: 200,
      height: 200,
    },
    artboards: [{ id: 'ab', name: 'A', x: 0, y: 0, width: 200, height: 200, backgroundColor: '#ffffff', layers }],
    assets: { gradients: [], patterns: [], colors: [] },
  } as DesignDocument
}

type Pt = { x: number; y: number }

/** Pair outline vertices into (left, right) samples: left runs forward, right runs backward. */
function pairs(outline: Pt[]): { left: Pt; right: Pt }[] {
  expect(outline.length % 2).toBe(0)
  const n = outline.length / 2
  return Array.from({ length: n }, (_, i) => ({ left: outline[i]!, right: outline[outline.length - 1 - i]! }))
}

function width(p: { left: Pt; right: Pt }): number {
  return Math.hypot(p.left.x - p.right.x, p.left.y - p.right.y)
}

function hasVertex(outline: Pt[], x: number, y: number): boolean {
  return outline.some((p) => Math.abs(p.x - x) < 1e-6 && Math.abs(p.y - y) < 1e-6)
}

function parseSvgPolygon(d: string): Pt[] {
  expect(d.startsWith('M')).toBe(true)
  expect(d.trim().endsWith('Z')).toBe(true)
  const nums = (d.match(/-?\d+(\.\d+)?(e-?\d+)?/g) ?? []).map(Number)
  const pts: Pt[] = []
  for (let i = 0; i < nums.length; i += 2) pts.push({ x: nums[i]!, y: nums[i + 1]! })
  return pts
}

function recordedPolygon(calls: Call[], fillIndex: number): Pt[] {
  let begin = fillIndex
  while (begin >= 0 && calls[begin]!.method !== 'beginPath') begin--
  return calls
    .slice(begin, fillIndex)
    .filter((c) => c.method === 'moveTo' || c.method === 'lineTo')
    .map((c) => ({ x: c.args[0], y: c.args[1] }))
}

function expectSameGeometry(actual: Pt[], expected: Pt[], tol: number) {
  expect(actual.length).toBe(expected.length)
  for (let i = 0; i < expected.length; i++) {
    expect(Math.abs(actual[i]!.x - expected[i]!.x)).toBeLessThanOrEqual(tol)
    expect(Math.abs(actual[i]!.y - expected[i]!.y)).toBeLessThanOrEqual(tol)
  }
}

// ── Shared geometry ──

describe('variable stroke outline geometry', () => {
  test('straight line samples taper stops and midpoint instead of collapsing to zero width', () => {
    const outline = variableStroke.buildVariableStrokeOutline(makePath(straightLine), makeStroke())!
    expect(outline).not.toBeNull()
    // Interior profile stops (0.2, 0.8) reach full half-width 5
    expect(hasVertex(outline, 20, 5)).toBe(true)
    expect(hasVertex(outline, 20, -5)).toBe(true)
    expect(hasVertex(outline, 80, 5)).toBe(true)
    // Midpoint keeps full width
    expect(hasVertex(outline, 50, 5)).toBe(true)
    expect(hasVertex(outline, 50, -5)).toBe(true)
    const ps = pairs(outline)
    // Every sample follows the smoothstep-interpolated taper profile
    const expectedWidth = (x: number) => {
      const t = x / 100
      const ramp = (u: number) => u * u * (3 - 2 * u)
      if (t <= 0.2) return 10 * ramp(t / 0.2)
      if (t >= 0.8) return 10 * (1 - ramp((t - 0.8) / 0.2))
      return 10
    }
    for (const p of ps) {
      expect(p.left.x).toBeCloseTo(p.right.x, 9)
      expect(width(p)).toBeCloseTo(expectedWidth(p.left.x), 9)
    }
    // The ramps are sampled densely enough to show the taper shape
    expect(ps.filter((p) => p.left.x > 0 && p.left.x < 20).length).toBeGreaterThanOrEqual(10)
    expect(width(ps[0]!)).toBeCloseTo(0, 9)
    expect(width(ps[ps.length - 1]!)).toBeCloseTo(0, 9)
  })

  test('arbitrary interior stops are sampled exactly on straight segments', () => {
    const outline = variableStroke.buildVariableStrokeOutline(
      makePath(straightLine),
      makeStroke({
        widthProfile: [
          [0, 1],
          [0.37, 3],
          [1, 1],
        ],
      }),
    )!
    expect(hasVertex(outline, 37, 15)).toBe(true)
    expect(hasVertex(outline, 37, -15)).toBe(true)
  })

  test('curves follow the profile along arc length', () => {
    const outline = variableStroke.buildVariableStrokeOutline(makePath(symmetricCubic), makeStroke())!
    const ps = pairs(outline)
    expect(width(ps[0]!)).toBeCloseTo(0, 9)
    expect(width(ps[ps.length - 1]!)).toBeCloseTo(0, 9)
    const mid = ps.reduce((best, p) => {
      const c = { x: (p.left.x + p.right.x) / 2, y: (p.left.y + p.right.y) / 2 }
      const bc = { x: (best.left.x + best.right.x) / 2, y: (best.left.y + best.right.y) / 2 }
      return Math.hypot(c.x - 50, c.y - 30) < Math.hypot(bc.x - 50, bc.y - 30) ? p : best
    })
    expect(Math.hypot((mid.left.x + mid.right.x) / 2 - 50, (mid.left.y + mid.right.y) / 2 - 30)).toBeLessThan(0.5)
    expect(width(mid)).toBeCloseTo(10, 6)
  })

  test('canvas preview fills exactly the shared outline', () => {
    const { ctx, calls } = createRecordingContext()
    const path = makePath(straightLine)
    const stroke = makeStroke()
    renderVariableStroke(ctx, path, stroke, new StubPath2D() as unknown as Path2D)
    const fillIdx = calls.findIndex((c) => c.method === 'fill')
    expect(fillIdx).toBeGreaterThan(-1)
    expect(calls.some((c) => c.method === 'stroke')).toBe(false)
    expectSameGeometry(recordedPolygon(calls, fillIdx), variableStroke.buildVariableStrokeOutline(path, stroke)!, 0)
  })

  test('returns null when the path cannot carry a variable stroke', () => {
    expect(variableStroke.buildVariableStrokeOutline(makePath(straightLine), makeStroke({ widthProfile: [] }))).toBe(
      null,
    )
    expect(
      variableStroke.buildVariableStrokeOutline(
        makePath([
          { type: 'move', x: 5, y: 5 },
          { type: 'line', x: 5, y: 5 },
        ]),
        makeStroke(),
      ),
    ).toBe(null)
  })
})

// ── SVG export ──

describe('SVG export of variable-width strokes', () => {
  function pathElements(svg: string): string[] {
    return svg.match(/<path [^>]*\/>/g) ?? []
  }

  test('emits the shared outline as a filled path inside the layer transform/opacity group', () => {
    const layer = makeLayer()
    const svg = exportArtboardToSVG(makeDoc([layer]))

    expect(svg).toContain('<g transform="translate(10 20) scale(2 2) rotate(30)" opacity="0.5">')
    const paths = pathElements(svg)
    expect(paths.length).toBe(2)

    const [fillEl, outlineEl] = paths as [string, string]
    expect(fillEl).toContain('fill="#00ff00"')
    expect(fillEl).not.toContain('stroke=')

    expect(outlineEl).toContain('fill="#ff0000"')
    expect(outlineEl).toContain('fill-opacity="0.6"')
    expect(outlineEl).not.toContain('stroke-width')
    expect(outlineEl).not.toContain('stroke=')

    const d = outlineEl.match(/ d="([^"]+)"/)![1]!
    const polygon = parseSvgPolygon(d)
    expectSameGeometry(polygon, variableStroke.buildVariableStrokeOutline(layer.paths[0]!, layer.stroke!)!, 1e-3)
    expect(hasVertex(polygon, 50, 5)).toBe(true)
    expect(hasVertex(polygon, 50, -5)).toBe(true)

    const gOpen = svg.indexOf('<g transform=')
    const gClose = svg.indexOf('</g>', gOpen)
    expect(svg.indexOf(outlineEl)).toBeGreaterThan(gOpen)
    expect(svg.indexOf(outlineEl)).toBeLessThan(gClose)
  })

  test('curved tapered stroke matches the shared outline', () => {
    const layer = makeLayer({ paths: [makePath(symmetricCubic)], fill: null })
    const svg = exportArtboardToSVG(makeDoc([layer]))
    const outlineEl = pathElements(svg).find((p) => p.includes('fill="#ff0000"'))!
    expect(outlineEl).toBeDefined()
    const d = outlineEl.match(/ d="([^"]+)"/)![1]!
    expectSameGeometry(
      parseSvgPolygon(d),
      variableStroke.buildVariableStrokeOutline(layer.paths[0]!, layer.stroke!)!,
      1e-3,
    )
  })

  test('uniform strokes keep native SVG stroke attributes', () => {
    const layer = makeLayer({ stroke: makeStroke({ widthProfile: undefined }) })
    const paths = pathElements(exportArtboardToSVG(makeDoc([layer])))
    expect(paths.length).toBe(1)
    expect(paths[0]).toContain('stroke="#ff0000"')
    expect(paths[0]).toContain('stroke-width="10"')
  })
})

// ── PNG export ──

describe('PNG export of variable-width strokes', () => {
  async function exportAndGetMainContext(layer: VectorLayer) {
    recordedContexts.length = 0
    const blob = await exportArtboardToBlob(makeDoc([layer]), { format: 'png' })
    expect(blob.type).toBe('image/png')
    return recordedContexts[0]!
  }

  test('fills the shared outline with stroke color, stroke opacity and layer transform', async () => {
    const layer = makeLayer()
    const { calls } = await exportAndGetMainContext(layer)

    expect(calls.some((c) => c.method === 'stroke')).toBe(false)

    const fills = calls.map((c, i) => ({ c, i })).filter(({ c }) => c.method === 'fill')
    expect(fills.length).toBe(2)

    const shapeFill = fills[0]!.c
    expect(shapeFill.fillStyle).toBe('#00ff00')
    expect(shapeFill.globalAlpha).toBeCloseTo(0.5, 9)

    const outlineFill = fills[1]!
    expect(outlineFill.c.fillStyle).toBe('#ff0000')
    expect(outlineFill.c.globalAlpha).toBeCloseTo(0.3, 9)
    expect(outlineFill.c.args.length).toBe(0)

    const polygon = recordedPolygon(calls, outlineFill.i)
    expectSameGeometry(polygon, variableStroke.buildVariableStrokeOutline(layer.paths[0]!, layer.stroke!)!, 0)
    expect(hasVertex(polygon, 50, 5)).toBe(true)

    const before = calls.slice(0, outlineFill.i)
    expect(before.some((c) => c.method === 'translate' && c.args[0] === 10 && c.args[1] === 20)).toBe(true)
    expect(before.some((c) => c.method === 'scale' && c.args[0] === 2 && c.args[1] === 2)).toBe(true)
    expect(before.some((c) => c.method === 'rotate' && Math.abs(c.args[0] - Math.PI / 6) < 1e-12)).toBe(true)
  })

  test('curved tapered stroke uses the shared outline', async () => {
    const layer = makeLayer({ paths: [makePath(symmetricCubic)], fill: null })
    const { calls } = await exportAndGetMainContext(layer)
    const fillIdx = calls.findIndex((c) => c.method === 'fill')
    expect(fillIdx).toBeGreaterThan(-1)
    expectSameGeometry(
      recordedPolygon(calls, fillIdx),
      variableStroke.buildVariableStrokeOutline(layer.paths[0]!, layer.stroke!)!,
      0,
    )
  })

  test('uniform strokes still use ctx.stroke', async () => {
    const layer = makeLayer({ stroke: makeStroke({ widthProfile: undefined }), fill: null })
    const { calls } = await exportAndGetMainContext(layer)
    expect(calls.filter((c) => c.method === 'stroke').length).toBe(1)
    expect(calls.some((c) => c.method === 'fill')).toBe(false)
  })
})
