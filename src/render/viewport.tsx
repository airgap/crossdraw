import { draftKey, restoredViews } from '@/io/session-persist'
import { displayTransform, workingProfile } from '@/io/rgb-profile'
import { translateLabel, useLabel } from '@/i18n'
import { addToast } from '@/ui/toast'
import { editSource } from '@/ui/source-editor'
import { smartCanvas } from '@/layers/smart-object'
import { renderPattern } from '@/render/pattern-fill'
import { PaintReference } from '@/ui/paint-controls'
import { usePaintSelection } from '@/tools/paint-region'
import {
  beginPaintFill,
  cancelPaintFill,
  drawPaintOverlay,
  endPaintFill,
  isFilling,
  updatePaintFill,
  usePaintFill,
} from '@/tools/paint-fill'
import { useRef, useEffect, useCallback } from 'react'
import { v4 as uuid } from 'uuid'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'
import { applyFrame } from '@/animation/timeline'
import { computeOnionOverlayFrames, getOnionSkinSettings } from '@/animation/onion-skin'
import { getAnimationOverrides } from '@/animation/animator'
import { zoomAtPoint, screenToDocument } from '@/math/viewport'
import { segmentsToPath2D } from '@/math/path'
import { spatialIndex } from '@/math/hit-test'
import { getLayerBBox, type BBox } from '@/math/bbox'
import { resolveInstance } from '@/tools/symbols'
import { getRasterCanvas, getRasterData } from '@/store/raster-data'
import { applyEffects, hasActiveEffects } from '@/effects/render-effects'
import { applyFilterLayerToCanvas } from '@/effects/filter-layer'
import { applyAdjustment, applyAdjustmentToCanvas } from '@/effects/adjustments'
import { drawHorizontalText } from '@/render/text-layout'
import { compositeLayers } from '@/render/layer-stack'
import { acquireCanvas, releaseCanvas } from '@/render/canvas-pool'
import { createCanvasGradient, renderBoxGradient } from '@/render/gradient'
import { renderMeshGradient } from '@/render/mesh-gradient'
import { createNoisePattern } from '@/render/noise-fill'
import { renderVariableStroke } from '@/render/variable-stroke'
import { renderWiggleStroke } from '@/render/wiggle-stroke'
import { warpPaths } from '@/render/envelope-distort'
import { render3DLayer } from '@/render/extrude-3d'
import { getPathText, needsPathRendering, setPathTextRenderCallback } from '@/fonts/glyph-paths'
import { isCustomBlendMode, compositeImageData } from '@/render/blend-modes'
import { renderCollabCursors, renderCollabViewports } from '@/collab/collab-cursors'
import {
  penMouseDown,
  penMouseDrag,
  penMouseMove,
  penMouseUp,
  penKeyDown,
  getPenState,
  getPenPreviewState,
} from '@/tools/pen'
import {
  isTransformDragging,
  hitTestHandles,
  getHandlePositions,
  beginTransform,
  updateTransform,
  endTransform,
  getHandleCursor,
} from '@/tools/transform'
import { importImageFile, importImageFromBlob } from '@/tools/import-image'
import { openFileAsDocument } from '@/io/open-file'
import { getCanvasBg } from '@/ui/theme'
import { beginShapeDrag, updateShapeDrag, endShapeDrag, isShapeDragging } from '@/tools/shapes'
import {
  getNodeState,
  getNodeCursorPos,
  setNodeCursorPos,
  nodeMouseDown,
  nodeMouseDrag,
  nodeMouseUp,
  deleteSelectedNodes,
  hitTestSegmentEdge,
  insertPointOnSegment,
  toggleNodeSmooth,
  hitTestNode,
} from '@/tools/node'
import { sampleColor, applyColorToSelection, renderLoupe } from '@/tools/eyedropper'
import {
  getTextEditState,
  beginTextEdit,
  endTextEdit,
  createAndEditText,
  createAreaText,
  textEditKeyDown,
  renderTextEditOverlay,
  setTextEditRenderCallback,
} from '@/tools/text-edit'
import { renderRulers, renderGuides, renderGrid, RULER_SIZE } from '@/render/rulers'
import {
  renderPerspectiveGrid,
  hitTestVanishingPoint,
  moveVanishingPoint,
  type PerspectiveConfig,
} from '@/render/perspective-grid'
import { renderSnapLines } from '@/tools/snap'
import { openCanvasContextMenu } from '@/ui/context-menu'
import { attachTouchHandler, detachTouchHandler, releaseTouchPointers, penSamples } from '@/tools/touch-handler'
import {
  isBrushDrawing,
  cancelBrushStroke,
  paintStroke,
  beginStroke,
  endStroke,
  getBrushSettings,
  getSecondaryColor,
} from '@/tools/brush'
import { penPressure } from '@/tools/pressure'
import { eraseInkAt } from '@/tools/ink'
import { recordPenSample } from '@/tools/pen-trace'
import { DocumentUnits } from '@/ui/document-units'
import { getPenDefaults } from '@/ui/tool-options-state'
import { beginLineDrag, updateLineDrag, endLineDrag, isLineDragging } from '@/tools/line'
import {
  beginPencilStroke,
  updatePencilStroke,
  endPencilStroke,
  cancelPencilStroke,
  isPencilDrawing,
} from '@/tools/pencil'
import {
  beginEraserStroke,
  paintEraser,
  endEraserStroke,
  getEraserSettings,
  cancelEraserStroke,
  isEraserDrawing,
} from '@/tools/eraser'
import { beginPixelStroke, paintPixelStroke, endPixelStroke, getPixelDrawSettings } from '@/tools/pixel-draw'
import { beginPixelLine, commitPixelLine, getPixelLineStart } from '@/tools/pixel-line'
import { beginPixelRect, commitPixelRect, getPixelRectStart } from '@/tools/pixel-rect'
import { beginPixelEllipse, commitPixelEllipse, getPixelEllipseStart } from '@/tools/pixel-ellipse'
import { beginPixelErase, paintPixelErase, endPixelErase } from '@/tools/pixel-erase'
import { beginGradientDrag, updateGradientDrag, endGradientDrag, isGradientDragging } from '@/tools/gradient-tool'
import { applyFillBucket } from '@/tools/fill-bucket'
import { zoomToolClick, beginZoomDrag, updateZoomDrag, endZoomDrag, isZoomDragging } from '@/tools/zoom-tool'
import { beginLasso, updateLasso, endLasso, getLassoPoints, isLassoActive } from '@/tools/lasso'
import {
  beginPolygonalLasso,
  addPolygonalLassoPoint,
  closePolygonalLasso,
  cancelPolygonalLasso,
  isPolygonalLassoActive,
  getPolygonalLassoPoints,
} from '@/tools/polygonal-lasso'
import { beginMarquee, updateMarquee, endMarquee, getMarqueeRect, isMarqueeActive } from '@/tools/marquee-tool'
import { beginKnifeCut, updateKnifeCut, endKnifeCut, getKnifePoints, isKnifeCutting } from '@/tools/knife'
import {
  beginArtboardDrag,
  updateArtboardDrag,
  endArtboardDrag,
  isArtboardDragging,
  getArtboardDragRect,
} from '@/tools/artboard-tool'
import { beginSliceDrag, updateSliceDrag, endSliceDrag, getSliceDragRect, isSliceDragging } from '@/tools/slice-tool'
import {
  beginCropDrag,
  updateCropDrag,
  endCropDrawing,
  beginCropAdjust,
  endCropAdjust,
  commitCrop,
  cancelCrop,
  getCropRect,
  isCropActive,
  isCropDragging,
  isCropAdjusting,
  hitTestCropHandle,
  getCropHandleCursor,
} from '@/tools/crop'
import {
  initShapeBuilder,
  isShapeBuilderActive,
  shapeBuilderHover,
  shapeBuilderMouseDown,
  shapeBuilderMouseDrag,
  shapeBuilderMouseUp,
  finalizeShapeBuilder,
  cancelShapeBuilder,
  renderShapeBuilderOverlay,
} from '@/tools/shape-builder'
import {
  enterQuickMask,
  exitQuickMask,
  getEditMask,
  getQuickMaskOverlay,
  beginQuickMaskStroke,
  paintQuickMaskStroke,
  endQuickMaskStroke,
} from '@/tools/quick-mask'
import {
  setCloneSource,
  beginCloneStamp,
  paintCloneStamp,
  endCloneStamp,
  isCloneStamping,
  hasCloneSource,
  getCloneSource,
  getCloneStampSettings,
} from '@/tools/clone-stamp'
import { beginSmudgeStroke, endSmudgeStroke, isSmudgeDrawing, paintSmudge } from '@/tools/smudge'
import { beginMixerStroke, paintMixerStroke, endMixerStroke, isMixerDrawing } from '@/tools/mixer-brush'
import { curvaturePenMouseDown, curvaturePenMouseMove, curvaturePenKeyDown } from '@/tools/curvature-pen'
import { spiralMouseDown, spiralMouseDrag, spiralMouseUp, isSpiralDragging } from '@/tools/spiral'
import { widthToolMouseDown, widthToolMouseDrag, widthToolMouseUp, isWidthToolDragging } from '@/tools/width-tool'
import { beginColorRangeSample, commitColorRange } from '@/tools/color-range-tool'
import {
  beginMagneticLasso,
  updateMagneticLasso,
  addMagneticLassoAnchor,
  closeMagneticLasso,
  cancelMagneticLasso,
  isMagneticLassoActive,
  getMagneticLassoPoints,
  getMagneticLassoAnchors,
} from '@/tools/magnetic-lasso'
import {
  beginQuickSelection,
  paintQuickSelection,
  endQuickSelection,
  isQuickSelectionActive,
} from '@/tools/quick-selection'
import type {
  VectorLayer,
  RasterLayer,
  GroupLayer,
  AdjustmentLayer,
  FilterLayer,
  TextLayer,
  Layer,
  Artboard,
  SymbolInstanceLayer,
  SymbolDefinition,
  DesignDocument,
  Interaction,
  BlendMode,
  FillLayer,
  CloneLayer,
  SmartObjectLayer,
} from '@/types'

/** Resolve `currentColor` keyword to a concrete color. Default fallback is black. */
let _currentColor = '#000000'
export function setCurrentColor(color: string) {
  _currentColor = color
}
function resolveColor(color: string): string {
  return color === 'currentColor' ? _currentColor : color
}

// ─── Breakpoint helpers ────────────────────────────────────────

/** Get the effective rendering width for an artboard, considering active breakpoint. */
function getEffectiveWidth(artboard: Artboard): number {
  if (!artboard.activeBreakpointId || !artboard.breakpoints) return artboard.width
  const bp = artboard.breakpoints.find((b) => b.id === artboard.activeBreakpointId)
  return bp ? bp.width : artboard.width
}

/** Apply breakpoint overrides to a layer, returning a shallow-patched copy. */
function applyBreakpointOverrides(layer: Layer, breakpointId: string | undefined): Layer {
  if (!breakpointId || !layer.breakpointOverrides) return layer
  const overrides = layer.breakpointOverrides[breakpointId]
  if (!overrides) return layer

  // Start with a shallow copy
  let patched = { ...layer } as Layer

  if (overrides.visible !== undefined) {
    patched = { ...patched, visible: overrides.visible }
  }

  if (overrides.transform) {
    patched = { ...patched, transform: { ...patched.transform, ...overrides.transform } }
  }

  if (patched.type === 'text') {
    if (overrides.fontSize !== undefined) {
      patched = { ...patched, fontSize: overrides.fontSize } as TextLayer
    }
    if (overrides.textAlign !== undefined) {
      patched = { ...patched, textAlign: overrides.textAlign } as TextLayer
    }
  }

  // Recurse into group children
  if (patched.type === 'group') {
    const group = patched as GroupLayer
    patched = {
      ...group,
      children: group.children.map((child) => applyBreakpointOverrides(child, breakpointId)),
    } as GroupLayer
  }

  return patched
}

/** Get layers with breakpoint overrides applied. */
function getEffectiveLayers(artboard: Artboard): Layer[] {
  const bpId = artboard.activeBreakpointId
  if (!bpId) return artboard.layers
  return artboard.layers.map((layer) => applyBreakpointOverrides(layer, bpId))
}

/** Map Canvas 2D globalCompositeOperation from our BlendMode type.
 *  Custom blend modes (vivid-light, linear-light, etc.) fall back to 'source-over'
 *  because they are composited manually via pixel blending. */
function blendModeToComposite(mode: string): GlobalCompositeOperation {
  if (mode === 'normal' || mode === 'pass-through') return 'source-over'
  if (isCustomBlendMode(mode as BlendMode)) return 'source-over'
  return mode as GlobalCompositeOperation
}

export function Viewport() {
  const tr = useLabel()
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const viewport = useEditorStore((s) => s.viewport)
  const document = useEditorStore((s) => s.document)
  const activeTool = useEditorStore((s) => s.activeTool)
  const selection = useEditorStore((s) => s.selection)
  const setPan = useEditorStore((s) => s.setPan)
  const selectLayer = useEditorStore((s) => s.selectLayer)
  const deselectAll = useEditorStore((s) => s.deselectAll)
  const unitMenu = useRef<HTMLDialogElement>(null)
  const playbackBoard = useEditorStore((s) => s.playbackArtboardId)
  const playbackFrame = useEditorStore((s) => s.animationCurrentFrame)
  const showRulers = useEditorStore((s) => s.showRulers)
  const showGrid = useEditorStore((s) => s.showGrid)
  const gridSize = useEditorStore((s) => s.gridSize)
  const activeSnapLines = useEditorStore((s) => s.activeSnapLines)
  const addGuide = useEditorStore((s) => s.addGuide)
  const touchMode = useEditorStore((s) => s.touchMode)
  const showInspectOverlay = useEditorStore((s) => s.showInspectOverlay)
  const selectedCommentId = useEditorStore((s) => s.selectedCommentId)
  const prototypeMode = useEditorStore((s) => s.prototypeMode)
  const quickMaskActive = useEditorStore((s) => s.quickMaskActive)
  const collabPresences = useEditorStore((s) => s.collabPresences)

  const viewKey = draftKey(document)

  // Zoom-to-fit on initial mount and when the document changes (new/open)
  useEffect(() => {
    if (restoredViews.has(useEditorStore.getState().document)) return
    const frame = requestAnimationFrame(() => {
      const canvas = canvasRef.current
      if (canvas) {
        const rect = canvas.getBoundingClientRect()
        useEditorStore.getState().zoomToFit(rect.width, rect.height)
      }
    })
    return () => cancelAnimationFrame(frame)
  }, [viewKey])

  const isPanning = useRef(false)
  const isOrbiting3D = useRef(false)
  const isDragging = useRef(false)
  const lastMouse = useRef({ x: 0, y: 0 })
  const eyedropperHover = useRef<{ x: number; y: number } | null>(null)
  const mouseDocPos = useRef({ x: 0, y: 0 })
  const marquee = useRef<{ startX: number; startY: number; endX: number; endY: number } | null>(null)
  const spaceHeld = useRef(false)
  const measureLine = useRef<{ startX: number; startY: number; endX: number; endY: number } | null>(null)
  const brushPressure = useRef<number | undefined>(undefined)
  const brushRafId = useRef(0)
  const penContact = useRef<number | null>(null)
  const penTip = useRef<{ x: number; y: number }>({ x: 0, y: 0 })
  const penHover = useRef<'tip' | 'eraser' | null>(null)
  const penErase = useRef<{ started: boolean; ink?: { x: number; y: number; board: string } } | null>(null)
  const drawRef = useRef<() => void>(() => {})
  const pixelDrawPoints = useRef<Array<{ x: number; y: number }>>([])
  const pixelDrawRafId = useRef(0)
  const pixelErasePoints = useRef<Array<{ x: number; y: number }>>([])
  const pixelEraseRafId = useRef(0)
  const pixelShapeEnd = useRef<{ x: number; y: number } | null>(null)
  const pixelRightClick = useRef(false) // true when right-click drawing with secondary color
  const gradientEnd = useRef<{ x: number; y: number } | null>(null)
  const cloneStampRafId = useRef(0)
  const quickMaskRafId = useRef(0)
  const quickMaskLastPoint = useRef<{ x: number; y: number } | null>(null)

  // Stable refs for touch handler — avoids stale closures in the touch useEffect
  const handleMouseDownRef = useRef<(e: React.MouseEvent) => void>(() => {})
  const handleMouseMoveRef = useRef<(e: React.MouseEvent | PointerEvent) => void>(() => {})
  const handleMouseUpRef = useRef<(_e?: React.MouseEvent) => void>(() => {})
  const textDragStart = useRef<{ x: number; y: number; artboardId: string } | null>(null)
  const textDragEnd = useRef<{ x: number; y: number } | null>(null)
  const vpDragState = useRef<{
    artboardId: string
    vpIndex: number
    original: PerspectiveConfig
    preview: PerspectiveConfig
  } | null>(null)

  // Rebuild spatial index when document changes
  useEffect(() => {
    spatialIndex.rebuild(document)
  }, [document])

  const display = useRef<Awaited<ReturnType<typeof displayTransform>> | null>(null)
  const workingPixels = useRef<{ x: number; y: number; image: ImageData } | undefined>(undefined)
  const render = useCallback(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const dpr = window.devicePixelRatio || 1
    const rect = canvas.getBoundingClientRect()
    canvas.width = rect.width * dpr
    canvas.height = rect.height * dpr
    ctx.scale(dpr, dpr)

    // Clear
    ctx.fillStyle = getCanvasBg()
    ctx.fillRect(0, 0, rect.width, rect.height)

    ctx.save()
    ctx.translate(viewport.panX, viewport.panY)
    ctx.scale(viewport.zoom, viewport.zoom)

    // Disable image smoothing at high zoom so pixels stay crisp
    if (viewport.zoom >= 2) {
      ctx.imageSmoothingEnabled = false
    }

    // Filter artboards by active tab
    const activeTabId = useEditorStore.getState().activeTabId
    const artboardsToRender =
      activeTabId === 'overview'
        ? document.artboards.filter((a) => !a.isInfinite)
        : document.artboards.filter((a) => a.id === activeTabId)

    // Render each artboard
    for (const artboard of artboardsToRender) {
      const timeline = artboard.animation
      const playing = artboard.id === playbackBoard
      const index = playing ? playbackFrame : timeline?.currentFrame
      const view = timeline && index !== undefined ? applyFrame(timeline, index, artboard) : artboard
      renderArtboard(ctx, view, playing ? [] : selection.layerIds, viewport.zoom)
      if (timeline?.onionSkin && !playing) {
        const seen = new Set([timeline.frames[timeline.currentFrame]?.celId])
        const ghosts = computeOnionOverlayFrames(timeline, timeline.currentFrame, artboard, {
          ...getOnionSkinSettings(),
          enabled: true,
        })
        for (const ghost of ghosts) {
          const id = timeline.frames[ghost.frameIndex]!.celId
          if (id && seen.has(id)) continue
          seen.add(id)
          const buffer = acquireCanvas(artboard.width, artboard.height)
          const target = buffer.getContext('2d')!
          target.clearRect(0, 0, artboard.width, artboard.height)
          compositeLayers(target, ghost.artboard.layers, paintStackLayer)
          target.save()
          target.globalCompositeOperation = 'source-in'
          target.fillStyle = ghost.tintColor
          target.fillRect(0, 0, artboard.width, artboard.height)
          target.restore()
          ctx.save()
          ctx.globalAlpha = ghost.opacity
          ctx.drawImage(buffer, artboard.x, artboard.y)
          ctx.restore()
          releaseCanvas(buffer)
        }
      }
      drawPaintOverlay(ctx, artboard, viewport.zoom)
    }

    workingPixels.current = undefined
    if (display.current && canvas.width && canvas.height) {
      // Transform only the visible artwork, once even where artboards overlap.
      let x = canvas.width,
        y = canvas.height,
        right = 0,
        bottom = 0
      const m = ctx.getTransform()
      for (const board of artboardsToRender) {
        if (board.isInfinite) {
          x = y = 0
          right = canvas.width
          bottom = canvas.height
          break
        }
        const left = m.e + m.a * board.x,
          top = m.f + m.d * board.y
        x = Math.min(x, Math.max(0, Math.floor(left)))
        y = Math.min(y, Math.max(0, Math.floor(top)))
        right = Math.max(right, Math.min(canvas.width, Math.ceil(left + m.a * getEffectiveWidth(board))))
        bottom = Math.max(bottom, Math.min(canvas.height, Math.ceil(top + m.d * board.height)))
      }
      if (right > x && bottom > y) {
        const pixels = ctx.getImageData(x, y, right - x, bottom - y)
        if (activeTool === 'eyedropper')
          workingPixels.current = { x, y, image: new ImageData(pixels.data.slice(), pixels.width, pixels.height) }
        display.current.apply(pixels.data)
        ctx.putImageData(pixels, x, y)
      }
    }

    // Dot grid for infinite artboards
    if (activeTabId !== 'overview') {
      const infAb = artboardsToRender.find((a) => a.isInfinite)
      if (infAb) {
        renderDotGrid(ctx, viewport, rect.width, rect.height)
      }
    }

    // Pixel grid at high zoom (skip for infinite artboards)
    if (viewport.zoom >= 8) {
      for (const artboard of artboardsToRender) {
        if (artboard.isInfinite) continue
        const ax = artboard.x
        const ay = artboard.y
        const aw = getEffectiveWidth(artboard)
        const ah = artboard.height

        // Calculate visible pixel range in artboard space
        const visLeft = Math.max(0, Math.floor(-viewport.panX / viewport.zoom - ax))
        const visTop = Math.max(0, Math.floor(-viewport.panY / viewport.zoom - ay))
        const visRight = Math.min(aw, Math.ceil((rect.width - viewport.panX) / viewport.zoom - ax))
        const visBottom = Math.min(ah, Math.ceil((rect.height - viewport.panY) / viewport.zoom - ay))

        const hLines = visBottom - visTop
        const vLines = visRight - visLeft
        if (hLines > 0 && vLines > 0 && hLines * vLines < 4000000) {
          ctx.save()
          // Scale opacity with zoom so grid is visible against both light and dark content
          const screenPx = viewport.zoom
          const gridAlpha = Math.min(0.25, 0.1 + (screenPx - 8) * 0.0025)
          ctx.strokeStyle = `rgba(128,128,128,${gridAlpha})`
          ctx.lineWidth = 1 / viewport.zoom
          ctx.beginPath()
          for (let x = visLeft; x <= visRight; x++) {
            ctx.moveTo(ax + x, ay + visTop)
            ctx.lineTo(ax + x, ay + visBottom)
          }
          for (let y = visTop; y <= visBottom; y++) {
            ctx.moveTo(ax + visLeft, ay + y)
            ctx.lineTo(ax + visRight, ay + y)
          }
          ctx.stroke()
          ctx.restore()
        }
      }
    }

    // Perspective grid overlay
    for (const artboard of artboardsToRender) {
      if (artboard.perspectiveGrid) {
        const drag = vpDragState.current
        renderPerspectiveGrid(
          ctx,
          drag?.artboardId === artboard.id && drag.original === artboard.perspectiveGrid
            ? drag.preview
            : artboard.perspectiveGrid,
          { x: artboard.x, y: artboard.y, width: getEffectiveWidth(artboard), height: artboard.height },
          viewport.zoom,
        )
      }
    }

    // Auto-layout group overlays (in document space)
    if (selection.layerIds.length > 0) {
      for (const artboard of artboardsToRender) {
        renderAutoLayoutOverlay(ctx, artboard, selection.layerIds, viewport.zoom)
      }
    }

    // Transform handles (in document space, outside artboard clip)
    if (activeTool === 'select' && selection.layerIds.length > 0) {
      renderTransformHandles(
        ctx,
        document,
        selection.layerIds,
        viewport.zoom,
        touchMode,
        mouseDocPos.current.x,
        mouseDocPos.current.y,
      )
    }

    // Snap lines
    if (activeSnapLines) {
      renderSnapLines(ctx, activeSnapLines, viewport.zoom)
    }

    // Node tool rendering
    if (activeTool === 'node' && selection.layerIds.length === 1) {
      renderNodeToolOverlay(ctx, document, selection.layerIds[0]!, viewport.zoom)
    }

    // Marquee selection rectangle
    if (marquee.current) {
      const m = marquee.current
      const mx = Math.min(m.startX, m.endX)
      const my = Math.min(m.startY, m.endY)
      const mw = Math.abs(m.endX - m.startX)
      const mh = Math.abs(m.endY - m.startY)
      ctx.fillStyle = 'rgba(74, 125, 255, 0.1)'
      ctx.fillRect(mx, my, mw, mh)
      ctx.strokeStyle = '#4a7dff'
      ctx.lineWidth = 1 / viewport.zoom
      ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
      ctx.strokeRect(mx, my, mw, mh)
      ctx.setLineDash([])
    }

    // Artistic Text tool drag preview (height line showing font size)
    if (textDragStart.current && textDragEnd.current && isDragging.current && activeTool === 'text') {
      const ts = textDragStart.current
      const te = textDragEnd.current
      const dy = Math.abs(te.y - ts.y)
      if (dy > 2) {
        const topY = Math.min(ts.y, te.y)
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1.5 / viewport.zoom
        ctx.setLineDash([])
        // Vertical height line
        ctx.beginPath()
        ctx.moveTo(ts.x, topY)
        ctx.lineTo(ts.x, topY + dy)
        ctx.stroke()
        // Horizontal cap lines
        const capW = 6 / viewport.zoom
        ctx.beginPath()
        ctx.moveTo(ts.x - capW, topY)
        ctx.lineTo(ts.x + capW, topY)
        ctx.moveTo(ts.x - capW, topY + dy)
        ctx.lineTo(ts.x + capW, topY + dy)
        ctx.stroke()
        // Font size label
        const fontSize = Math.max(8, Math.min(dy, 800))
        const labelSize = 11 / viewport.zoom
        ctx.font = `${labelSize}px sans-serif`
        ctx.fillStyle = '#4a7dff'
        ctx.textAlign = 'left'
        ctx.textBaseline = 'middle'
        ctx.fillText(`${Math.round(fontSize)}px`, ts.x + capW + 4 / viewport.zoom, topY + dy / 2)
      }
    }

    // Frame Text tool drag preview (area text box)
    if (textDragStart.current && textDragEnd.current && isDragging.current && activeTool === 'frame-text') {
      const ts = textDragStart.current
      const te = textDragEnd.current
      const tx = Math.min(ts.x, te.x)
      const ty = Math.min(ts.y, te.y)
      const tw = Math.abs(te.x - ts.x)
      const th = Math.abs(te.y - ts.y)
      if (tw > 2 || th > 2) {
        ctx.fillStyle = 'rgba(74, 125, 255, 0.05)'
        ctx.fillRect(tx, ty, tw, th)
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1 / viewport.zoom
        ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
        ctx.strokeRect(tx, ty, tw, th)
        ctx.setLineDash([])
      }
    }

    // Measure tool line
    if (measureLine.current) {
      const ml = measureLine.current
      ctx.strokeStyle = '#ff4444'
      ctx.lineWidth = 1.5 / viewport.zoom
      ctx.setLineDash([6 / viewport.zoom, 4 / viewport.zoom])
      ctx.beginPath()
      ctx.moveTo(ml.startX, ml.startY)
      ctx.lineTo(ml.endX, ml.endY)
      ctx.stroke()
      ctx.setLineDash([])

      // Distance label
      const dx = ml.endX - ml.startX
      const dy = ml.endY - ml.startY
      const dist = Math.sqrt(dx * dx + dy * dy)
      const angle = (Math.atan2(dy, dx) * 180) / Math.PI
      const midX = (ml.startX + ml.endX) / 2
      const midY = (ml.startY + ml.endY) / 2
      ctx.save()
      ctx.translate(midX, midY)
      ctx.scale(1 / viewport.zoom, 1 / viewport.zoom)
      ctx.fillStyle = '#ff4444'
      ctx.font = '11px monospace'
      ctx.textAlign = 'center'
      ctx.fillText(`${dist.toFixed(1)}px  ${angle.toFixed(1)}°`, 0, -8)
      ctx.fillText(`dx:${dx.toFixed(0)} dy:${dy.toFixed(0)}`, 0, 6)
      ctx.restore()
    }

    // Pen tool preview
    if (activeTool === 'pen') {
      renderPenPreview(ctx)
    }

    // Brush cursor (circle outline at mouse position)
    const erasing = penHover.current === 'eraser' || !!penErase.current
    if (!erasing && (activeTool === 'brush' || (activeTool === 'pencil' && penHover.current))) {
      const mx = mouseDocPos.current.x
      const my = mouseDocPos.current.y
      const r = (activeTool === 'pencil' ? getPenDefaults().strokeWidth : getBrushSettings().size) / 2
      ctx.save()
      ctx.lineWidth = 1.5 / viewport.zoom
      // Outer ring (dark) + inner ring (light) for visibility on any background
      ctx.strokeStyle = 'rgba(0,0,0,0.6)'
      ctx.beginPath()
      ctx.arc(mx, my, r, 0, Math.PI * 2)
      ctx.stroke()
      ctx.strokeStyle = 'rgba(255,255,255,0.8)'
      ctx.lineWidth = 0.75 / viewport.zoom
      ctx.beginPath()
      ctx.arc(mx, my, r, 0, Math.PI * 2)
      ctx.stroke()
      // Crosshair dot at center
      ctx.fillStyle = 'rgba(255,255,255,0.9)'
      ctx.beginPath()
      ctx.arc(mx, my, 1.5 / viewport.zoom, 0, Math.PI * 2)
      ctx.fill()
      ctx.restore()
    }

    // Eraser cursor
    if (activeTool === 'eraser' || erasing) {
      const es = getEraserSettings()
      const mx = mouseDocPos.current.x
      const my = mouseDocPos.current.y
      const r = es.size / 2
      ctx.save()
      ctx.lineWidth = 1.5 / viewport.zoom
      ctx.strokeStyle = 'rgba(255,100,100,0.6)'
      ctx.beginPath()
      ctx.arc(mx, my, r, 0, Math.PI * 2)
      ctx.stroke()
      ctx.strokeStyle = 'rgba(255,255,255,0.8)'
      ctx.lineWidth = 0.75 / viewport.zoom
      ctx.beginPath()
      ctx.arc(mx, my, r, 0, Math.PI * 2)
      ctx.stroke()
      ctx.restore()
    }

    // Pixel tool cursor (shared for all pixel tools)
    if (
      activeTool === 'pixel-draw' ||
      activeTool === 'pixel-line' ||
      activeTool === 'pixel-rect' ||
      activeTool === 'pixel-ellipse' ||
      activeTool === 'pixel-erase'
    ) {
      const ps = getPixelDrawSettings()
      const artboard = getActiveArtboard()!
      if (artboard) {
        ctx.save()
        // Pixel cursor is rendered on the overlay canvas (cursorCanvasRef) for efficient pulse animation

        // Preview overlay for pixel shape tools during drag
        if (isDragging.current && pixelShapeEnd.current) {
          const endLocalX = pixelShapeEnd.current.x
          const endLocalY = pixelShapeEnd.current.y
          ctx.setLineDash([2 / viewport.zoom, 2 / viewport.zoom])
          ctx.strokeStyle = 'rgba(100,200,255,0.5)'

          if (activeTool === 'pixel-line') {
            // Draw line from start to current
            const lineStart = getPixelLineStart()
            const lsx = lineStart.gx * ps.pixelSize + artboard.x + ps.pixelSize / 2
            const lsy = lineStart.gy * ps.pixelSize + artboard.y + ps.pixelSize / 2
            const lex = Math.floor(endLocalX / ps.pixelSize) * ps.pixelSize + artboard.x + ps.pixelSize / 2
            const ley = Math.floor(endLocalY / ps.pixelSize) * ps.pixelSize + artboard.y + ps.pixelSize / 2
            ctx.beginPath()
            ctx.moveTo(lsx, lsy)
            ctx.lineTo(lex, ley)
            ctx.stroke()
          } else if (activeTool === 'pixel-rect') {
            const startPt = getPixelRectStart()
            const sx = startPt.gx * ps.pixelSize + artboard.x
            const sy = startPt.gy * ps.pixelSize + artboard.y
            const w = (Math.floor(endLocalX / ps.pixelSize) - startPt.gx + 1) * ps.pixelSize
            const h = (Math.floor(endLocalY / ps.pixelSize) - startPt.gy + 1) * ps.pixelSize
            ctx.strokeRect(Math.min(sx, sx + w), Math.min(sy, sy + h), Math.abs(w), Math.abs(h))
          } else if (activeTool === 'pixel-ellipse') {
            const startPt = getPixelEllipseStart()
            const ex = Math.floor(endLocalX / ps.pixelSize)
            const ey = Math.floor(endLocalY / ps.pixelSize)
            const cxE = ((startPt.gx + ex) / 2) * ps.pixelSize + artboard.x + ps.pixelSize / 2
            const cyE = ((startPt.gy + ey) / 2) * ps.pixelSize + artboard.y + ps.pixelSize / 2
            const rxE = (Math.abs(ex - startPt.gx) / 2) * ps.pixelSize
            const ryE = (Math.abs(ey - startPt.gy) / 2) * ps.pixelSize
            if (rxE > 0 && ryE > 0) {
              ctx.beginPath()
              ctx.ellipse(cxE, cyE, rxE, ryE, 0, 0, Math.PI * 2)
              ctx.stroke()
            }
          }
        }

        ctx.restore()
      }
    }

    // Clone Stamp cursor
    if (activeTool === 'clone-stamp') {
      const cs = getCloneStampSettings()
      const mx = mouseDocPos.current.x
      const my = mouseDocPos.current.y
      const r = cs.size / 2
      ctx.save()
      // Brush circle outline
      ctx.lineWidth = 1.5 / viewport.zoom
      ctx.strokeStyle = 'rgba(0,200,200,0.6)'
      ctx.beginPath()
      ctx.arc(mx, my, r, 0, Math.PI * 2)
      ctx.stroke()
      ctx.strokeStyle = 'rgba(255,255,255,0.8)'
      ctx.lineWidth = 0.75 / viewport.zoom
      ctx.beginPath()
      ctx.arc(mx, my, r, 0, Math.PI * 2)
      ctx.stroke()
      // Crosshair dot at center
      ctx.fillStyle = 'rgba(255,255,255,0.9)'
      ctx.beginPath()
      ctx.arc(mx, my, 1.5 / viewport.zoom, 0, Math.PI * 2)
      ctx.fill()
      // Draw source crosshair if set
      const source = getCloneSource()
      if (source) {
        const artboard = getActiveArtboard()!
        if (artboard) {
          const srcDocX = source.x + artboard.x
          const srcDocY = source.y + artboard.y
          const crossSize = 8 / viewport.zoom
          ctx.strokeStyle = 'rgba(0,255,200,0.8)'
          ctx.lineWidth = 1.5 / viewport.zoom
          ctx.beginPath()
          ctx.moveTo(srcDocX - crossSize, srcDocY)
          ctx.lineTo(srcDocX + crossSize, srcDocY)
          ctx.moveTo(srcDocX, srcDocY - crossSize)
          ctx.lineTo(srcDocX, srcDocY + crossSize)
          ctx.stroke()
          // Circle around source crosshair
          ctx.beginPath()
          ctx.arc(srcDocX, srcDocY, crossSize, 0, Math.PI * 2)
          ctx.stroke()
        }
      }
      ctx.restore()
    }

    // Gradient drag line
    if (activeTool === 'gradient' && gradientEnd.current && isGradientDragging()) {
      ctx.save()
      ctx.strokeStyle = '#ff8800'
      ctx.lineWidth = 1.5 / viewport.zoom
      ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
      ctx.beginPath()
      const ge = gradientEnd.current
      // dragState start is stored internally; use mouseDocPos for the line start estimate
      ctx.moveTo(ge.x, ge.y) // This is approximate
      ctx.stroke()
      ctx.setLineDash([])
      ctx.restore()
    }

    // Lasso selection path
    if (activeTool === 'lasso' && isLassoActive()) {
      const pts = getLassoPoints()
      if (pts.length > 1) {
        ctx.save()
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1 / viewport.zoom
        ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
        ctx.beginPath()
        ctx.moveTo(pts[0]!.x, pts[0]!.y)
        for (let i = 1; i < pts.length; i++) {
          ctx.lineTo(pts[i]!.x, pts[i]!.y)
        }
        ctx.closePath()
        ctx.fillStyle = 'rgba(74, 125, 255, 0.1)'
        ctx.fill()
        ctx.stroke()
        ctx.setLineDash([])
        ctx.restore()
      }
    }

    // Polygonal lasso selection path
    if (activeTool === 'polygonal-lasso' && isPolygonalLassoActive()) {
      const pts = getPolygonalLassoPoints()
      if (pts.length >= 1) {
        ctx.save()
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1 / viewport.zoom
        ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
        ctx.beginPath()
        ctx.moveTo(pts[0]!.x, pts[0]!.y)
        for (let i = 1; i < pts.length; i++) {
          ctx.lineTo(pts[i]!.x, pts[i]!.y)
        }
        // Preview line to current mouse position
        ctx.lineTo(mouseDocPos.current.x, mouseDocPos.current.y)
        ctx.closePath()
        ctx.fillStyle = 'rgba(74, 125, 255, 0.1)'
        ctx.fill()
        ctx.stroke()
        // Draw vertex dots
        ctx.setLineDash([])
        ctx.fillStyle = '#4a7dff'
        for (const pt of pts) {
          ctx.beginPath()
          ctx.arc(pt.x, pt.y, 3 / viewport.zoom, 0, Math.PI * 2)
          ctx.fill()
        }
        // Highlight first point if mouse is near it (closing indicator)
        if (pts.length >= 3) {
          const first = pts[0]!
          const dx = mouseDocPos.current.x - first.x
          const dy = mouseDocPos.current.y - first.y
          if (Math.sqrt(dx * dx + dy * dy) <= 8) {
            ctx.beginPath()
            ctx.arc(first.x, first.y, 5 / viewport.zoom, 0, Math.PI * 2)
            ctx.strokeStyle = '#ffffff'
            ctx.lineWidth = 2 / viewport.zoom
            ctx.stroke()
          }
        }
        ctx.restore()
      }
    }

    // Magnetic lasso selection path
    if (activeTool === 'magnetic-lasso' && isMagneticLassoActive()) {
      const mlPts = getMagneticLassoPoints()
      const mlAnchors = getMagneticLassoAnchors()
      if (mlPts.length >= 1) {
        ctx.save()
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1 / viewport.zoom
        ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
        ctx.beginPath()
        ctx.moveTo(mlPts[0]!.x, mlPts[0]!.y)
        for (let i = 1; i < mlPts.length; i++) {
          ctx.lineTo(mlPts[i]!.x, mlPts[i]!.y)
        }
        ctx.lineTo(mouseDocPos.current.x, mouseDocPos.current.y)
        ctx.closePath()
        ctx.fillStyle = 'rgba(74, 125, 255, 0.1)'
        ctx.fill()
        ctx.stroke()
        ctx.setLineDash([])
        ctx.fillStyle = '#4a7dff'
        for (const mlPt of mlAnchors) {
          ctx.beginPath()
          ctx.arc(mlPt.x, mlPt.y, 3 / viewport.zoom, 0, Math.PI * 2)
          ctx.fill()
        }
        if (mlAnchors.length >= 3) {
          const mlFirst = mlAnchors[0]!
          const mlDx = mouseDocPos.current.x - mlFirst.x
          const mlDy = mouseDocPos.current.y - mlFirst.y
          if (Math.sqrt(mlDx * mlDx + mlDy * mlDy) <= 8) {
            ctx.beginPath()
            ctx.arc(mlFirst.x, mlFirst.y, 5 / viewport.zoom, 0, Math.PI * 2)
            ctx.strokeStyle = '#ffffff'
            ctx.lineWidth = 2 / viewport.zoom
            ctx.stroke()
          }
        }
        ctx.restore()
      }
    }

    // Marquee selection rectangle
    if (activeTool === 'marquee' && isMarqueeActive()) {
      const mr = getMarqueeRect()
      if (mr) {
        ctx.save()
        ctx.fillStyle = 'rgba(74, 125, 255, 0.1)'
        ctx.fillRect(mr.x, mr.y, mr.w, mr.h)
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1 / viewport.zoom
        ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
        ctx.strokeRect(mr.x, mr.y, mr.w, mr.h)
        ctx.setLineDash([])
        ctx.restore()
      }
    }

    // Knife cut path
    if (activeTool === 'knife' && isKnifeCutting()) {
      const kp = getKnifePoints()
      if (kp.length > 1) {
        ctx.save()
        ctx.strokeStyle = '#ff4444'
        ctx.lineWidth = 1.5 / viewport.zoom
        ctx.setLineDash([2 / viewport.zoom, 2 / viewport.zoom])
        ctx.beginPath()
        ctx.moveTo(kp[0]!.x, kp[0]!.y)
        for (let i = 1; i < kp.length; i++) {
          ctx.lineTo(kp[i]!.x, kp[i]!.y)
        }
        ctx.stroke()
        ctx.setLineDash([])
        ctx.restore()
      }
    }

    // Shape Builder regions overlay
    if (activeTool === 'shape-builder' && isShapeBuilderActive()) {
      ctx.save()
      renderShapeBuilderOverlay(ctx, viewport.zoom)
      ctx.restore()
    }

    // Artboard creation rect
    if (activeTool === 'artboard' && isArtboardDragging()) {
      const ar = getArtboardDragRect(mouseDocPos.current.x, mouseDocPos.current.y)
      if (ar) {
        ctx.save()
        ctx.strokeStyle = '#00cc88'
        ctx.lineWidth = 1.5 / viewport.zoom
        ctx.setLineDash([6 / viewport.zoom, 4 / viewport.zoom])
        ctx.strokeRect(ar.x, ar.y, ar.w, ar.h)
        ctx.setLineDash([])
        // Label
        ctx.translate(ar.x, ar.y - 4 / viewport.zoom)
        ctx.scale(1 / viewport.zoom, 1 / viewport.zoom)
        ctx.fillStyle = '#00cc88'
        ctx.font = '11px monospace'
        ctx.fillText(`${Math.round(ar.w)} × ${Math.round(ar.h)}`, 0, 0)
        ctx.restore()
      }
    }

    // Slice creation rect
    if (activeTool === 'slice' && isSliceDragging()) {
      const sr = getSliceDragRect(mouseDocPos.current.x, mouseDocPos.current.y)
      if (sr) {
        ctx.save()
        ctx.fillStyle = 'rgba(255, 165, 0, 0.1)'
        ctx.fillRect(sr.x, sr.y, sr.w, sr.h)
        ctx.strokeStyle = '#ff8800'
        ctx.lineWidth = 1 / viewport.zoom
        ctx.setLineDash([4 / viewport.zoom, 3 / viewport.zoom])
        ctx.strokeRect(sr.x, sr.y, sr.w, sr.h)
        ctx.setLineDash([])
        ctx.restore()
      }
    }

    // Crop overlay (drawing + adjusting phases)
    if (activeTool === 'crop' && isCropActive()) {
      const cr = getCropRect()
      if (cr) {
        ctx.save()
        // Dim area outside crop
        ctx.fillStyle = 'rgba(0, 0, 0, 0.5)'
        const vl = -viewport.panX / viewport.zoom
        const vt = -viewport.panY / viewport.zoom
        const vr = vl + ctx.canvas.width / viewport.zoom
        const vb = vt + ctx.canvas.height / viewport.zoom
        ctx.fillRect(vl, vt, vr - vl, cr.y - vt)
        ctx.fillRect(vl, cr.y, cr.x - vl, cr.h)
        ctx.fillRect(cr.x + cr.w, cr.y, vr - cr.x - cr.w, cr.h)
        ctx.fillRect(vl, cr.y + cr.h, vr - vl, vb - cr.y - cr.h)
        // Crop border
        ctx.strokeStyle = '#ffffff'
        ctx.lineWidth = 1.5 / viewport.zoom
        ctx.strokeRect(cr.x, cr.y, cr.w, cr.h)
        // Rule of thirds
        ctx.strokeStyle = 'rgba(255, 255, 255, 0.3)'
        ctx.lineWidth = 0.5 / viewport.zoom
        const thirdW = cr.w / 3
        const thirdH = cr.h / 3
        ctx.beginPath()
        ctx.moveTo(cr.x + thirdW, cr.y)
        ctx.lineTo(cr.x + thirdW, cr.y + cr.h)
        ctx.moveTo(cr.x + thirdW * 2, cr.y)
        ctx.lineTo(cr.x + thirdW * 2, cr.y + cr.h)
        ctx.moveTo(cr.x, cr.y + thirdH)
        ctx.lineTo(cr.x + cr.w, cr.y + thirdH)
        ctx.moveTo(cr.x, cr.y + thirdH * 2)
        ctx.lineTo(cr.x + cr.w, cr.y + thirdH * 2)
        ctx.stroke()
        // Corner and edge handles (adjusting phase only)
        if (isCropAdjusting()) {
          ctx.fillStyle = '#ffffff'
          ctx.strokeStyle = '#000000'
          ctx.lineWidth = 1 / viewport.zoom
          const corners = [
            [cr.x, cr.y],
            [cr.x + cr.w, cr.y],
            [cr.x, cr.y + cr.h],
            [cr.x + cr.w, cr.y + cr.h],
          ]
          const edges = [
            [cr.x + cr.w / 2, cr.y],
            [cr.x + cr.w / 2, cr.y + cr.h],
            [cr.x, cr.y + cr.h / 2],
            [cr.x + cr.w, cr.y + cr.h / 2],
          ]
          const allHandles = [...corners, ...edges]
          const mx = mouseDocPos.current.x
          const my = mouseDocPos.current.y
          for (let i = 0; i < allHandles.length; i++) {
            const pt = allHandles[i]!
            const isEdge = i >= corners.length
            const baseSize = (touchMode ? 14 : 6) / viewport.zoom
            const hs = touchMode ? baseSize : baseSize * proximityScale(mx, my, pt[0]!, pt[1]!, viewport.zoom)
            const s = isEdge ? hs * 0.7 : hs
            ctx.fillRect(pt[0]! - s / 2, pt[1]! - s / 2, s, s)
            ctx.strokeRect(pt[0]! - s / 2, pt[1]! - s / 2, s, s)
          }
        }
        ctx.restore()
      }
    }

    // Existing slice overlays
    for (const artboard of document.artboards) {
      if (artboard.slices && artboard.slices.length > 0) {
        ctx.save()
        for (const slice of artboard.slices) {
          const sx = artboard.x + slice.x
          const sy = artboard.y + slice.y
          ctx.strokeStyle = 'rgba(255, 165, 0, 0.5)'
          ctx.lineWidth = 0.5 / viewport.zoom
          ctx.strokeRect(sx, sy, slice.width, slice.height)
          // Slice name label
          ctx.save()
          ctx.translate(sx, sy - 2 / viewport.zoom)
          ctx.scale(1 / viewport.zoom, 1 / viewport.zoom)
          ctx.fillStyle = 'rgba(255, 165, 0, 0.7)'
          ctx.font = '9px sans-serif'
          ctx.fillText(slice.name, 0, 0)
          ctx.restore()
        }
        ctx.restore()
      }
    }

    // Comment pins
    const comments = document.comments ?? []
    if (comments.length > 0) {
      for (let i = 0; i < comments.length; i++) {
        const comment = comments[i]!
        const pinR = 8 / viewport.zoom
        const isSelected = selectedCommentId === comment.id

        ctx.save()
        ctx.translate(comment.x, comment.y)

        // Pin circle
        ctx.beginPath()
        ctx.arc(0, 0, pinR, 0, Math.PI * 2)
        ctx.fillStyle = comment.resolved ? '#4caf50' : '#ffc107'
        ctx.fill()
        if (isSelected) {
          ctx.strokeStyle = '#fff'
          ctx.lineWidth = 2 / viewport.zoom
          ctx.stroke()
        } else {
          ctx.strokeStyle = 'rgba(0,0,0,0.4)'
          ctx.lineWidth = 1 / viewport.zoom
          ctx.stroke()
        }

        // Pin number
        ctx.scale(1 / viewport.zoom, 1 / viewport.zoom)
        ctx.fillStyle = comment.resolved ? '#fff' : '#333'
        ctx.font = 'bold 10px sans-serif'
        ctx.textAlign = 'center'
        ctx.textBaseline = 'middle'
        ctx.fillText(`${i + 1}`, 0, 0)

        ctx.restore()
      }
    }

    // Prototype flow overlay — show interaction arrows between layers and target artboards
    if (prototypeMode) {
      renderPrototypeFlowOverlay(ctx, document, viewport.zoom)
    }

    // Text editing overlay (cursor, selection)
    if (getTextEditState().active) {
      const textState = getTextEditState()
      const artboard = document.artboards.find((a) => a.id === textState.artboardId)
      if (artboard) {
        renderTextEditOverlay(ctx, artboard.x, artboard.y, viewport.zoom)
      }
    }

    // CSS Inspect measurement overlay — show distances to parent (artboard) edges
    if (showInspectOverlay && selection.layerIds.length > 0) {
      const inspArtboard = getActiveArtboard()!
      if (inspArtboard) {
        for (const layerId of selection.layerIds) {
          // Find layer recursively
          const findRec = (layers: Layer[]): Layer | null => {
            for (const l of layers) {
              if (l.id === layerId) return l
              if (l.type === 'group') {
                const found = findRec((l as GroupLayer).children)
                if (found) return found
              }
            }
            return null
          }
          const layer = findRec(inspArtboard.layers)
          if (!layer) continue

          const bbox = getLayerBBox(layer, inspArtboard)
          if (bbox.minX === Infinity) continue

          const abX = inspArtboard.x
          const abY = inspArtboard.y
          const abR = inspArtboard.x + inspArtboard.width
          const abB = inspArtboard.y + inspArtboard.height

          const distTop = bbox.minY - abY
          const distBottom = abB - bbox.maxY
          const distLeft = bbox.minX - abX
          const distRight = abR - bbox.maxX

          const lineW = 1 / viewport.zoom
          const dashLen = 4 / viewport.zoom
          const gapLen = 3 / viewport.zoom
          const labelFont = `${11 / viewport.zoom}px monospace`
          const measureColor = '#ff4444'

          ctx.save()
          ctx.strokeStyle = measureColor
          ctx.fillStyle = measureColor
          ctx.lineWidth = lineW
          ctx.setLineDash([dashLen, gapLen])
          ctx.font = labelFont
          ctx.textAlign = 'center'
          ctx.textBaseline = 'middle'

          const centerX = (bbox.minX + bbox.maxX) / 2
          const centerY = (bbox.minY + bbox.maxY) / 2

          // Top measurement line
          if (distTop > 0) {
            ctx.beginPath()
            ctx.moveTo(centerX, abY)
            ctx.lineTo(centerX, bbox.minY)
            ctx.stroke()
            // Small caps at ends
            const capW = 4 / viewport.zoom
            ctx.beginPath()
            ctx.moveTo(centerX - capW, abY)
            ctx.lineTo(centerX + capW, abY)
            ctx.stroke()
            ctx.beginPath()
            ctx.moveTo(centerX - capW, bbox.minY)
            ctx.lineTo(centerX + capW, bbox.minY)
            ctx.stroke()
            // Label
            const labelY = (abY + bbox.minY) / 2
            const pad = 3 / viewport.zoom
            const text = `${Math.round(distTop)}`
            ctx.setLineDash([])
            ctx.save()
            ctx.fillStyle = 'rgba(255,68,68,0.85)'
            const tw = ctx.measureText(text).width + pad * 2
            ctx.fillRect(centerX - tw / 2, labelY - 6 / viewport.zoom, tw, 12 / viewport.zoom)
            ctx.fillStyle = '#fff'
            ctx.fillText(text, centerX, labelY)
            ctx.restore()
            ctx.setLineDash([dashLen, gapLen])
          }

          // Bottom measurement line
          if (distBottom > 0) {
            ctx.beginPath()
            ctx.moveTo(centerX, bbox.maxY)
            ctx.lineTo(centerX, abB)
            ctx.stroke()
            const capW = 4 / viewport.zoom
            ctx.beginPath()
            ctx.moveTo(centerX - capW, bbox.maxY)
            ctx.lineTo(centerX + capW, bbox.maxY)
            ctx.stroke()
            ctx.beginPath()
            ctx.moveTo(centerX - capW, abB)
            ctx.lineTo(centerX + capW, abB)
            ctx.stroke()
            const labelY = (bbox.maxY + abB) / 2
            const pad = 3 / viewport.zoom
            const text = `${Math.round(distBottom)}`
            ctx.setLineDash([])
            ctx.save()
            ctx.fillStyle = 'rgba(255,68,68,0.85)'
            const tw = ctx.measureText(text).width + pad * 2
            ctx.fillRect(centerX - tw / 2, labelY - 6 / viewport.zoom, tw, 12 / viewport.zoom)
            ctx.fillStyle = '#fff'
            ctx.fillText(text, centerX, labelY)
            ctx.restore()
            ctx.setLineDash([dashLen, gapLen])
          }

          // Left measurement line
          if (distLeft > 0) {
            ctx.beginPath()
            ctx.moveTo(abX, centerY)
            ctx.lineTo(bbox.minX, centerY)
            ctx.stroke()
            const capH = 4 / viewport.zoom
            ctx.beginPath()
            ctx.moveTo(abX, centerY - capH)
            ctx.lineTo(abX, centerY + capH)
            ctx.stroke()
            ctx.beginPath()
            ctx.moveTo(bbox.minX, centerY - capH)
            ctx.lineTo(bbox.minX, centerY + capH)
            ctx.stroke()
            const labelX = (abX + bbox.minX) / 2
            const pad = 3 / viewport.zoom
            const text = `${Math.round(distLeft)}`
            ctx.setLineDash([])
            ctx.save()
            ctx.fillStyle = 'rgba(255,68,68,0.85)'
            const tw = ctx.measureText(text).width + pad * 2
            ctx.fillRect(labelX - tw / 2, centerY - 6 / viewport.zoom, tw, 12 / viewport.zoom)
            ctx.fillStyle = '#fff'
            ctx.fillText(text, labelX, centerY)
            ctx.restore()
            ctx.setLineDash([dashLen, gapLen])
          }

          // Right measurement line
          if (distRight > 0) {
            ctx.beginPath()
            ctx.moveTo(bbox.maxX, centerY)
            ctx.lineTo(abR, centerY)
            ctx.stroke()
            const capH = 4 / viewport.zoom
            ctx.beginPath()
            ctx.moveTo(bbox.maxX, centerY - capH)
            ctx.lineTo(bbox.maxX, centerY + capH)
            ctx.stroke()
            ctx.beginPath()
            ctx.moveTo(abR, centerY - capH)
            ctx.lineTo(abR, centerY + capH)
            ctx.stroke()
            const labelX = (bbox.maxX + abR) / 2
            const pad = 3 / viewport.zoom
            const text = `${Math.round(distRight)}`
            ctx.setLineDash([])
            ctx.save()
            ctx.fillStyle = 'rgba(255,68,68,0.85)'
            const tw = ctx.measureText(text).width + pad * 2
            ctx.fillRect(labelX - tw / 2, centerY - 6 / viewport.zoom, tw, 12 / viewport.zoom)
            ctx.fillStyle = '#fff'
            ctx.fillText(text, labelX, centerY)
            ctx.restore()
            ctx.setLineDash([dashLen, gapLen])
          }

          ctx.setLineDash([])
          ctx.restore()
        }
      }
    }

    // ── Quick Mask overlay (document space) ──
    if (quickMaskActive) {
      const qmArtboard = getActiveArtboard()!
      if (qmArtboard) {
        const overlay = getQuickMaskOverlay(qmArtboard.width, qmArtboard.height)
        if (overlay && typeof OffscreenCanvas !== 'undefined') {
          const tmpCanvas = new OffscreenCanvas(overlay.width, overlay.height)
          const tmpCtx = tmpCanvas.getContext('2d')!
          tmpCtx.putImageData(overlay, 0, 0)
          ctx.save()
          ctx.translate(qmArtboard.x, qmArtboard.y)
          ctx.drawImage(tmpCanvas, 0, 0)
          ctx.restore()
        }
      }
    }

    ctx.restore()

    // Quick Mask border indicator (screen space)
    if (quickMaskActive) {
      ctx.save()
      ctx.strokeStyle = 'rgba(255, 0, 0, 0.8)'
      ctx.lineWidth = 3
      ctx.setLineDash([8, 4])
      ctx.strokeRect(0, 0, rect.width, rect.height)
      ctx.setLineDash([])
      ctx.restore()
    }

    // ── Guides, grid, rulers (screen space) ──
    const artboard0 = getActiveArtboard()!
    if (artboard0) {
      const rulerParams = {
        unit: document.metadata.unit,
        dpi: document.metadata.dpi,
        ctx,
        canvasWidth: rect.width,
        canvasHeight: rect.height,
        panX: viewport.panX,
        panY: viewport.panY,
        zoom: viewport.zoom,
        mouseDocX: mouseDocPos.current.x,
        mouseDocY: mouseDocPos.current.y,
        artboardX: artboard0.x,
        artboardY: artboard0.y,
        artboardW: artboard0.width,
        artboardH: artboard0.height,
        guides: artboard0.guides,
        showGrid,
        gridSize,
      }

      renderGuides(rulerParams)
      renderGrid(rulerParams)
      if (showRulers) renderRulers(rulerParams)
    }

    // HUD
    ctx.fillStyle = '#888'
    ctx.font = '12px monospace'
    ctx.fillText(`${Math.round(viewport.zoom * 100)}%`, showRulers ? RULER_SIZE + 4 : 8, rect.height - 8)

    // Collaboration: remote user viewport rectangles and cursors
    if (collabPresences.length > 0) {
      const collabVP = { zoom: viewport.zoom, panX: viewport.panX, panY: viewport.panY }
      renderCollabViewports(ctx, collabPresences, collabVP)
      renderCollabCursors(ctx, collabPresences, collabVP)
    }

    // Eyedropper loupe
    if (activeTool === 'eyedropper' && eyedropperHover.current && canvasRef.current) {
      renderLoupe(ctx, canvasRef.current, eyedropperHover.current.x, eyedropperHover.current.y)
    }

    updatePixelCursor()
  }, [
    viewport,
    document,
    activeTool,
    selection,
    showRulers,
    playbackBoard,
    playbackFrame,
    showGrid,
    gridSize,
    activeSnapLines,
    showInspectOverlay,
    selectedCommentId,
    prototypeMode,
    quickMaskActive,
    collabPresences,
  ])

  // Gate renders through rAF so at most one runs per display frame.
  // This prevents slider drags (which fire 60+ input events/sec) from
  // queueing redundant synchronous canvas redraws.
  const rafId = useRef(0)
  const scheduleRender = useCallback(() => {
    cancelAnimationFrame(rafId.current)
    rafId.current = requestAnimationFrame(render)
  }, [render])

  useEffect(() => {
    const fill = usePaintFill.subscribe(scheduleRender)
    const selection = usePaintSelection.subscribe(scheduleRender)
    return () => {
      fill()
      selection()
    }
  }, [scheduleRender])

  useEffect(() => {
    if (activeTool !== 'fill' && isFilling()) cancelPaintFill()
  }, [activeTool])

  useEffect(() => {
    scheduleRender()
    return () => cancelAnimationFrame(rafId.current)
  }, [scheduleRender])

  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const observer = new ResizeObserver(() => scheduleRender())
    observer.observe(canvas)
    return () => observer.disconnect()
  }, [scheduleRender])

  // Set up text edit render callback
  useEffect(() => {
    setTextEditRenderCallback(scheduleRender)
    return () => setTextEditRenderCallback(() => {})
  }, [render])

  const latestSchedule = useRef(scheduleRender)
  latestSchedule.current = scheduleRender
  const { colorspace, iccProfile } = document.metadata
  useEffect(() => {
    if (!iccProfile?.data && colorspace === 'srgb') return
    let cancelled = false
    displayTransform(workingProfile({ colorspace, iccProfile }).data).then(
      (transform) => {
        if (cancelled) return transform.close()
        display.current = transform
        latestSchedule.current()
      },
      (error) => {
        if (!cancelled)
          addToast(
            translateLabel('Cannot preview the assigned profile. Showing unconverted RGB.') + ' ' + String(error),
            'error',
          )
      },
    )
    return () => {
      cancelled = true
      display.current?.close()
      display.current = null
    }
  }, [colorspace, iccProfile])

  // Re-render once path-based text (variable axes / OT features) finishes loading
  useEffect(() => {
    setPathTextRenderCallback(scheduleRender)
    return () => setPathTextRenderCallback(null)
  }, [scheduleRender])

  // Pixel cursor overlay div — positioned over the hovered grid cell, CSS-animated pulse
  const pixelCursorRef = useRef<HTMLDivElement>(null)
  const updatePixelCursor = useCallback(() => {
    const el = pixelCursorRef.current
    const canvas = canvasRef.current
    if (!el || !canvas) return
    const isPixelTool =
      activeTool === 'pixel-draw' ||
      activeTool === 'pixel-line' ||
      activeTool === 'pixel-rect' ||
      activeTool === 'pixel-ellipse' ||
      activeTool === 'pixel-erase'
    if (!isPixelTool) {
      el.style.display = 'none'
      return
    }
    const ab = getActiveArtboard()
    if (!ab) {
      el.style.display = 'none'
      return
    }
    const ps = getPixelDrawSettings()
    const vp = useEditorStore.getState().viewport
    const mx = mouseDocPos.current.x
    const my = mouseDocPos.current.y
    const localX = mx - ab.x
    const localY = my - ab.y
    const gx = Math.floor(localX / ps.pixelSize) * ps.pixelSize + ab.x
    const gy = Math.floor(localY / ps.pixelSize) * ps.pixelSize + ab.y
    const screenX = gx * vp.zoom + vp.panX
    const screenY = gy * vp.zoom + vp.panY
    const screenSize = ps.pixelSize * vp.zoom
    el.style.display = 'block'
    el.style.left = `${screenX}px`
    el.style.top = `${screenY}px`
    el.style.width = `${screenSize}px`
    el.style.height = `${screenSize}px`
    // Sample canvas pixels under cursor center to pick contrasting border
    const ctx = canvas.getContext('2d')
    const dpr = window.devicePixelRatio || 1
    const cx = (screenX + screenSize / 2) * dpr
    const cy = (screenY + screenSize / 2) * dpr
    let luma = 128
    if (ctx) {
      try {
        const px = ctx.getImageData(Math.round(cx), Math.round(cy), 1, 1).data
        luma = 0.299 * (px[0] ?? 0) + 0.587 * (px[1] ?? 0) + 0.114 * (px[2] ?? 0)
      } catch (_) {
        /* canvas tainted or out of bounds */
      }
    }
    el.style.borderColor = luma < 128 ? '#ffffff' : '#000000'
    el.style.backgroundColor = 'transparent'
  }, [activeTool])

  // Quick Mask enter/exit
  useEffect(() => {
    if (quickMaskActive) {
      const artboard = getActiveArtboard()!
      if (artboard) {
        enterQuickMask(artboard.width, artboard.height)
      }
    } else {
      // Only exit if there's an active edit mask
      if (getEditMask()) {
        exitQuickMask()
      }
    }
  }, [quickMaskActive])

  // Global keyboard listener for pen/node/text tools
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.isComposing || window.document.querySelector('dialog[open], [aria-modal="true"]')) return
      const target = e.target as HTMLElement
      if (
        target.tagName === 'INPUT' ||
        target.tagName === 'TEXTAREA' ||
        target.tagName === 'SELECT' ||
        target.isContentEditable
      )
        return
      // Text editing takes priority
      if (getTextEditState().active) {
        if (textEditKeyDown(e)) return
      }
      if (activeTool === 'pen') {
        penKeyDown(e)
      }
      if (activeTool === 'curvature-pen') {
        curvaturePenKeyDown(e.key)
      }
      if (activeTool === 'node' && (e.key === 'Delete' || e.key === 'Backspace')) {
        e.preventDefault()
        deleteSelectedNodes()
      }
      // Polygonal Lasso: Escape to cancel
      if (activeTool === 'polygonal-lasso' && isPolygonalLassoActive()) {
        if (e.key === 'Escape') {
          e.preventDefault()
          cancelPolygonalLasso()
          render()
        }
      }
      // Magnetic Lasso: Escape to cancel
      if (activeTool === 'magnetic-lasso' && isMagneticLassoActive()) {
        if (e.key === 'Escape') {
          e.preventDefault()
          cancelMagneticLasso()
          render()
        }
      }
      if (
        e.key === 'Escape' &&
        (vpDragState.current ||
          isFilling() ||
          isMixerDrawing() ||
          isSmudgeDrawing() ||
          isPencilDrawing() ||
          isBrushDrawing() ||
          isEraserDrawing() ||
          penErase.current)
      ) {
        e.preventDefault()
        cancelDrawing()
      }
      // Crop: Enter to commit, Escape to cancel
      if (activeTool === 'crop' && isCropAdjusting()) {
        if (e.key === 'Enter') {
          e.preventDefault()
          commitCrop()
          render()
        } else if (e.key === 'Escape') {
          e.preventDefault()
          cancelCrop()
          render()
        }
      }
      // Shape Builder: Enter to finalize, Escape to cancel
      if (activeTool === 'shape-builder' && isShapeBuilderActive()) {
        if (e.key === 'Enter') {
          e.preventDefault()
          finalizeShapeBuilder()
          render()
        } else if (e.key === 'Escape') {
          e.preventDefault()
          cancelShapeBuilder()
          render()
        }
      }
    }
    window.addEventListener('keydown', handler)
    return () => window.removeEventListener('keydown', handler)
  }, [activeTool])

  // Space key for temporary hand tool panning
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === ' ' && !spaceHeld.current) {
        const target = e.target as HTMLElement
        if (
          target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable
        )
          return
        e.preventDefault()
        spaceHeld.current = true
        if (canvasRef.current) canvasRef.current.style.cursor = 'grab'
      }
    }
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === ' ') {
        spaceHeld.current = false
        if (isPanning.current) {
          isPanning.current = false
        }
        if (canvasRef.current) canvasRef.current.style.cursor = ''
      }
    }
    window.addEventListener('keydown', onKeyDown)
    window.addEventListener('keyup', onKeyUp)
    return () => {
      window.removeEventListener('keydown', onKeyDown)
      window.removeEventListener('keyup', onKeyUp)
    }
  }, [])

  // Drag-and-drop image import
  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) return

    const handleDragOver = (e: DragEvent) => {
      e.preventDefault()
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
    }

    const handleDrop = async (e: DragEvent) => {
      e.preventDefault()
      const files = e.dataTransfer?.files
      if (!files || files.length === 0) return

      const file = files[0]!
      const name = file.name.toLowerCase()

      // SVG and .crow files open as new documents
      if (name.endsWith('.crow') || name.endsWith('.svg') || file.type === 'image/svg+xml') {
        await openFileAsDocument(file)
      } else if (file.type.startsWith('image/')) {
        // Raster images import into the current canvas
        await importImageFile(file)
      }
    }

    canvas.addEventListener('dragover', handleDragOver)
    canvas.addEventListener('drop', handleDrop)
    return () => {
      canvas.removeEventListener('dragover', handleDragOver)
      canvas.removeEventListener('drop', handleDrop)
    }
  }, [])

  // Clipboard paste for images
  useEffect(() => {
    const handlePaste = async (e: ClipboardEvent) => {
      const items = e.clipboardData?.items
      if (!items) return
      for (const item of Array.from(items)) {
        if (item.type.startsWith('image/')) {
          e.preventDefault()
          const blob = item.getAsFile()
          if (blob) await importImageFromBlob(blob)
          return
        }
      }
    }
    window.addEventListener('paste', handlePaste)
    return () => window.removeEventListener('paste', handlePaste)
  }, [])

  useEffect(() => {
    let hovered: Element | null = null
    function clearHover() {
      hovered?.classList.remove('cd-pen-hover')
      hovered = null
    }
    function nativeHover(event: Event) {
      if (penContact.current !== null) return
      const { x, y, exit, erase } = event as Event & { x: number; y: number; exit: boolean; erase: boolean }
      const clientX = x * window.innerWidth
      const clientY = y * window.innerHeight
      const target = exit ? null : window.document.elementFromPoint(clientX, clientY)
      const overCanvas = target !== null && target === canvasRef.current
      if (target !== hovered) {
        clearHover()
        if (!overCanvas && target) {
          hovered = target
          hovered.classList.add('cd-pen-hover')
        }
      }
      hoverPen(
        new PointerEvent(overCanvas ? 'pointermove' : 'pointerleave', {
          pointerType: 'pen',
          clientX,
          clientY,
          button: erase ? 5 : -1,
        }),
      )
    }
    window.addEventListener('crossdrawPenHover', nativeHover)
    window.addEventListener('pointerdown', clearHover, true)
    window.addEventListener('blur', clearHover)
    return () => {
      clearHover()
      window.removeEventListener('crossdrawPenHover', nativeHover)
      window.removeEventListener('pointerdown', clearHover, true)
      window.removeEventListener('blur', clearHover)
    }
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  // Touch handler attachment — wire pointer events into existing mouse logic
  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas || !touchMode) {
      detachTouchHandler()
      return
    }

    attachTouchHandler(canvas, {
      getCanvasRect: () => canvas.getBoundingClientRect(),
      allowFingerDrawing() {
        const { activeTool, fingerDrawing } = useEditorStore.getState()
        return fingerDrawing || (activeTool !== 'brush' && activeTool !== 'pencil' && activeTool !== 'eraser')
      },
      onHistoryGesture(action) {
        const state = useEditorStore.getState()
        if (
          !state.readOnlyMode &&
          !getTextEditState().active &&
          !window.document.querySelector('dialog[open], [aria-modal="true"]')
        )
          state[action]()
      },
      onPenHover: hoverPen,
      onPointerDown(x, y, button, shiftKey, _pressure, _pointerType, pen) {
        if (startInput(pen)) return
        const synth = {
          clientX: x,
          clientY: y,
          button,
          shiftKey,
          timeStamp: pen?.timeStamp,
          nativeEvent: { clientX: x, clientY: y, button, shiftKey, altKey: false },
          preventDefault() {},
        } as unknown as React.MouseEvent
        handleMouseDownRef.current(synth)
      },
      onPointerMove(x, y, shiftKey, _pressure, _pointerType, pen) {
        if (moveInput(pen)) return
        const synth = {
          clientX: x,
          clientY: y,
          shiftKey,
          altKey: false,
          timeStamp: pen?.timeStamp,
          nativeEvent: { clientX: x, clientY: y, shiftKey, altKey: false },
        } as unknown as React.MouseEvent
        handleMouseMoveRef.current(synth)
      },
      onPointerUp(_pressure, _pointerType, cancelled, pen) {
        if (finishInput(pen, cancelled)) return
        if (
          cancelled &&
          (isFilling() ||
            isMixerDrawing() ||
            isSmudgeDrawing() ||
            isPencilDrawing() ||
            isBrushDrawing() ||
            isEraserDrawing())
        ) {
          cancelDrawing()
          return
        }
        handleMouseUpRef.current()
      },
      onContextMenu(x, y) {
        openCanvasContextMenu(x, y)
      },
      onDoubleTap(_x, _y) {
        const tool = useEditorStore.getState().activeTool
        if (tool === 'crop' && isCropAdjusting()) {
          commitCrop()
          return
        }
        if (tool === 'select' || tool === 'text' || tool === 'frame-text') {
          const currentSelection = useEditorStore.getState().selection
          const doc = useEditorStore.getState().document
          for (const artboard of doc.artboards) {
            for (const layer of artboard.layers) {
              if (!currentSelection.layerIds.includes(layer.id)) continue
              if (layer.type === 'text') {
                beginTextEdit(layer.id, artboard.id)
                return
              }
              if (layer.type === 'vector' && tool === 'select') {
                useEditorStore.getState().setActiveTool('node')
                return
              }
            }
          }
        }
      },
    })

    // Apply touch-action CSS
    canvas.style.touchAction = 'none'

    return () => {
      detachTouchHandler()
      if (canvas) canvas.style.touchAction = ''
    }
  }, [touchMode]) // eslint-disable-line react-hooks/exhaustive-deps

  // Apply touch-mode class on mount and when touchMode changes
  useEffect(() => {
    if (typeof window !== 'undefined') {
      window.document.documentElement.classList.toggle('touch-mode', touchMode)
    }
  }, [touchMode])

  function getCanvasRect(): DOMRect {
    return canvasRef.current!.getBoundingClientRect()
  }

  function getSelectedLayerBBox() {
    if (selection.layerIds.length === 0) return null
    let minX = Infinity
    let minY = Infinity
    let maxX = -Infinity
    let maxY = -Infinity
    function visit(
      layers: (typeof document.artboards)[number]['layers'],
      artboard: (typeof document.artboards)[number],
    ) {
      for (const layer of layers) {
        if (selection.layerIds.includes(layer.id)) {
          const bbox = getLayerBBox(layer, artboard)
          if (bbox.minX !== Infinity) {
            if (bbox.minX < minX) minX = bbox.minX
            if (bbox.minY < minY) minY = bbox.minY
            if (bbox.maxX > maxX) maxX = bbox.maxX
            if (bbox.maxY > maxY) maxY = bbox.maxY
          }
        }
        if (layer.type === 'group') visit(layer.children, artboard)
      }
    }
    for (const artboard of document.artboards) visit(artboard.layers, artboard)
    if (minX === Infinity) return null
    return { minX, minY, maxX, maxY }
  }

  function getSelectedLayerInfo() {
    function visit(
      layers: (typeof document.artboards)[number]['layers'],
      artboardId: string,
    ): { layerId: string; artboardId: string } | null {
      for (const layer of layers) {
        if (selection.layerIds.includes(layer.id)) {
          return { layerId: layer.id, artboardId }
        }
        if (layer.type === 'group') {
          const found = visit(layer.children, artboardId)
          if (found) return found
        }
      }
      return null
    }
    for (const artboard of document.artboards) {
      const found = visit(artboard.layers, artboard.id)
      if (found) return found
    }
    return null
  }

  // Wheel handler is attached natively with { passive: false } so preventDefault works
  // (React registers wheel listeners as passive by default)
  useEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const handler = (e: WheelEvent) => {
      e.preventDefault()
      // In touch mode, the touch handler manages pinch-to-zoom and pan directly.
      // Ignore browser-synthesized wheel events from touch gestures.
      if (useEditorStore.getState().touchMode) return
      const rect = canvas.getBoundingClientRect()

      // Normalize deltaY across deltaMode (pixel vs line vs page)
      let dy = e.deltaY
      let dx = e.deltaX
      if (e.deltaMode === 1) {
        dy *= 16
        dx *= 16
      } else if (e.deltaMode === 2) {
        dy *= 100
        dx *= 100
      }

      const { view3d } = useEditorStore.getState().viewport

      // In 3D mode: scroll adjusts layer spacing, ctrl+scroll zooms
      if (view3d.enabled) {
        if (e.ctrlKey || e.metaKey) {
          const delta = -dy * 0.002
          const vp = useEditorStore.getState().viewport
          const newViewport = zoomAtPoint(vp, { x: e.clientX, y: e.clientY }, rect, delta)
          useEditorStore.getState().setZoom(newViewport.zoom)
          useEditorStore.getState().setPan(newViewport.panX, newViewport.panY)
        } else {
          const newSpacing = Math.max(5, Math.min(200, view3d.spacing - dy * 0.3))
          useEditorStore.getState().setView3DSpacing(newSpacing)
        }
        return
      }

      if (e.ctrlKey || e.metaKey) {
        // Ctrl+scroll = pan
        if (e.shiftKey) {
          const vp = useEditorStore.getState().viewport
          useEditorStore.getState().setPan(vp.panX - dy, vp.panY)
        } else {
          const vp = useEditorStore.getState().viewport
          useEditorStore.getState().setPan(vp.panX - dx, vp.panY - dy)
        }
      } else {
        // Scroll = zoom at cursor
        const delta = -dy * 0.002
        const vp = useEditorStore.getState().viewport
        const newViewport = zoomAtPoint(vp, { x: e.clientX, y: e.clientY }, rect, delta)
        useEditorStore.getState().setZoom(newViewport.zoom)
        useEditorStore.getState().setPan(newViewport.panX, newViewport.panY)
      }
    }
    canvas.addEventListener('wheel', handler, { passive: false })
    return () => canvas.removeEventListener('wheel', handler)
  }, []) // reads from store directly, no deps needed

  function overRuler(e: React.MouseEvent) {
    const rect = getCanvasRect()
    return showRulers && (e.clientX - rect.left < RULER_SIZE || e.clientY - rect.top < RULER_SIZE)
  }

  function handleMouseDown(e: React.MouseEvent) {
    if (useEditorStore.getState().animationPlaying) return
    if (e.button === 1) {
      isPanning.current = true
      lastMouse.current = { x: e.clientX, y: e.clientY }
      e.preventDefault()
      return
    }

    if (e.button === 2 && overRuler(e)) return

    // Allow right-click for pixel tools (secondary color drawing)
    const isPixelToolActive =
      activeTool === 'pixel-draw' ||
      activeTool === 'pixel-line' ||
      activeTool === 'pixel-rect' ||
      activeTool === 'pixel-ellipse' ||
      activeTool === 'pixel-erase'
    if (e.button === 2 && isPixelToolActive) {
      pixelRightClick.current = true
      e.preventDefault()
      // fall through to pixel tool handling below
    } else if (e.button !== 0) return

    // 3D orbit: in 3D mode, left-drag orbits the view
    if (viewport.view3d.enabled) {
      isOrbiting3D.current = true
      lastMouse.current = { x: e.clientX, y: e.clientY }
      if (canvasRef.current) canvasRef.current.style.cursor = 'grabbing'
      return
    }

    // Hand tool or space+drag → start panning
    if (activeTool === 'hand' || spaceHeld.current) {
      isPanning.current = true
      lastMouse.current = { x: e.clientX, y: e.clientY }
      if (canvasRef.current) canvasRef.current.style.cursor = 'grabbing'
      return
    }

    const rect = getCanvasRect()

    // Drag from rulers to create guides
    if (showRulers) {
      const localX = e.clientX - rect.left
      const localY = e.clientY - rect.top
      const artboard0 = getActiveArtboard()!
      if (artboard0) {
        if (localY < RULER_SIZE && localX > RULER_SIZE) {
          // Dragging from horizontal ruler → create horizontal guide
          const docY = (localY - viewport.panY) / viewport.zoom - artboard0.y
          addGuide(artboard0.id, 'horizontal', Math.round(docY))
          return
        }
        if (localX < RULER_SIZE && localY > RULER_SIZE) {
          // Dragging from vertical ruler → create vertical guide
          const docX = (localX - viewport.panX) / viewport.zoom - artboard0.x
          addGuide(artboard0.id, 'vertical', Math.round(docX))
          return
        }
      }
    }

    // Perspective grid VP dragging — hit-test VP circles before other interactions
    {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      for (const ab of document.artboards) {
        if (!ab.perspectiveGrid) continue
        const vpIdx = hitTestVanishingPoint(
          docPoint.x,
          docPoint.y,
          ab.perspectiveGrid,
          { x: ab.x, y: ab.y },
          viewport.zoom,
        )
        if (vpIdx >= 0) {
          vpDragState.current = {
            artboardId: ab.id,
            vpIndex: vpIdx,
            original: ab.perspectiveGrid,
            preview: ab.perspectiveGrid,
          }
          isDragging.current = true
          e.preventDefault()
          return
        }
      }
    }

    // Comment tool — click to place or select a comment pin
    if (activeTool === 'comment') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const store = useEditorStore.getState()
      const allComments = store.document.comments ?? []

      // Hit-test existing comment pins first (8px radius in screen space)
      const hitRadius = 8 / viewport.zoom
      for (let i = allComments.length - 1; i >= 0; i--) {
        const c = allComments[i]!
        const dx = docPoint.x - c.x
        const dy = docPoint.y - c.y
        if (dx * dx + dy * dy <= hitRadius * hitRadius) {
          store.selectComment(c.id)
          render()
          return
        }
      }

      // Find which artboard was clicked
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        const text = window.prompt(translateLabel('Add comment:'))
        if (text && text.trim()) {
          store.addComment({
            id: uuid(),
            x: docPoint.x,
            y: docPoint.y,
            artboardId: artboard.id,
            author: 'You',
            text: text.trim(),
            createdAt: new Date().toISOString(),
            resolved: false,
            replies: [],
          })
          render()
        }
      }
      return
    }

    if (activeTool === 'pen') {
      penMouseDown(e.nativeEvent, rect)
      isDragging.current = true
      lastMouse.current = { x: e.clientX, y: e.clientY }
      render()
      return
    }

    // Shape tools
    if (activeTool === 'rectangle' || activeTool === 'ellipse' || activeTool === 'polygon' || activeTool === 'star') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      // Find which artboard was clicked
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        beginShapeDrag(docPoint.x, docPoint.y, artboard.id)
        isDragging.current = true
      }
      return
    }

    // Artistic Text tool — drag to define font size, or click for default
    if (activeTool === 'text') {
      const textState = getTextEditState()
      if (textState.active) {
        endTextEdit()
      }
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        textDragStart.current = { x: docPoint.x, y: docPoint.y, artboardId: artboard.id }
        textDragEnd.current = { x: docPoint.x, y: docPoint.y }
        isDragging.current = true
      }
      return
    }

    // Frame Text tool — drag to create area text box
    if (activeTool === 'frame-text') {
      const textState = getTextEditState()
      if (textState.active) {
        endTextEdit()
      }
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        textDragStart.current = { x: docPoint.x, y: docPoint.y, artboardId: artboard.id }
        textDragEnd.current = { x: docPoint.x, y: docPoint.y }
        isDragging.current = true
      }
      return
    }

    // Measure tool
    if (activeTool === 'measure') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      measureLine.current = {
        startX: docPoint.x,
        startY: docPoint.y,
        endX: docPoint.x,
        endY: docPoint.y,
      }
      isDragging.current = true
      return
    }

    // Quick Mask painting (intercepts brush/eraser when quick mask is active)
    if (quickMaskActive && (activeTool === 'brush' || activeTool === 'eraser')) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        const bs = activeTool === 'brush' ? getBrushSettings() : getEraserSettings()
        const maskValue = activeTool === 'brush' ? 255 : 0
        beginQuickMaskStroke(localX, localY, bs.size / 2, maskValue, bs.hardness)
        quickMaskLastPoint.current = { x: localX, y: localY }
        isDragging.current = true
        render()
      }
      return
    }

    // Brush tool
    if (activeTool === 'brush') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard && beginStroke()) {
        paintStroke(
          [{ x: docPoint.x - artboard.x, y: docPoint.y - artboard.y }],
          undefined,
          brushPressure.current,
          e.timeStamp,
        )
        render()
        isDragging.current = true
      }
      return
    }

    if (activeTool === 'mixer-brush' || activeTool === 'smudge') {
      const point = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const board = getActiveArtboard()
      const mixer = activeTool === 'mixer-brush'
      if (board && (mixer ? beginMixerStroke() : beginSmudgeStroke())) {
        const points = [{ x: point.x - board.x, y: point.y - board.y }]
        if (mixer) paintMixerStroke(points)
        else paintSmudge(points)
        isDragging.current = true
        redrawInput()
      }
      return
    }

    // Line tool
    if (activeTool === 'line') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        beginLineDrag(docPoint.x, docPoint.y, artboard.id)
        isDragging.current = true
      }
      return
    }

    // Pencil tool
    if (activeTool === 'pencil') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        beginPencilStroke(docPoint.x, docPoint.y, artboard.id, brushPressure.current)
        isDragging.current = true
      }
      return
    }

    // Eraser tool
    if (activeTool === 'eraser') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard && beginEraserStroke()) {
        erasePoint(docPoint, artboard)
        isDragging.current = true
      }
      return
    }

    // Pixel Draw tool
    if (activeTool === 'pixel-draw') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard && beginPixelStroke()) {
        const pt = { x: docPoint.x - artboard.x, y: docPoint.y - artboard.y }
        const strokeColor = pixelRightClick.current ? getSecondaryColor().color : undefined
        pixelDrawPoints.current = [pt]
        paintPixelStroke([pt], strokeColor)
        isDragging.current = true
        render()
      }
      return
    }

    // Pixel Line / Rect / Ellipse tools (click-drag-release)
    if (activeTool === 'pixel-line' || activeTool === 'pixel-rect' || activeTool === 'pixel-ellipse') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        let started = false
        if (activeTool === 'pixel-line') started = beginPixelLine(localX, localY)
        else if (activeTool === 'pixel-rect') started = beginPixelRect(localX, localY)
        else started = beginPixelEllipse(localX, localY)
        if (started) {
          pixelShapeEnd.current = { x: localX, y: localY }
          isDragging.current = true
          render()
        }
      }
      return
    }

    // Pixel Erase tool (freehand)
    if (activeTool === 'pixel-erase') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard && beginPixelErase()) {
        const pt = { x: docPoint.x - artboard.x, y: docPoint.y - artboard.y }
        pixelErasePoints.current = [pt]
        paintPixelErase([pt])
        isDragging.current = true
        render()
      }
      return
    }

    // Clone Stamp tool
    if (activeTool === 'clone-stamp') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        if (e.altKey) {
          // Alt+Click → set clone source
          setCloneSource(localX, localY)
          render()
        } else if (hasCloneSource()) {
          // Regular click → begin clone stamp stroke
          if (beginCloneStamp(localX, localY, artboard.id)) {
            isDragging.current = true
            render()
          }
        }
      }
      return
    }

    // Gradient tool
    if (activeTool === 'gradient') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        beginGradientDrag(docPoint.x, docPoint.y, artboard.id)
        gradientEnd.current = { x: docPoint.x, y: docPoint.y }
        isDragging.current = true
      }
      return
    }

    // Color Range tool
    if (activeTool === 'color-range') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        // Find the first visible raster layer
        const rasterLayer = artboard.layers.find((l): l is RasterLayer => l.type === 'raster' && l.visible && !l.locked)
        if (rasterLayer) {
          const imageData = getRasterData(rasterLayer.imageChunkId)
          if (imageData) {
            const color = beginColorRangeSample(localX, localY, imageData)
            if (color) {
              const mode = e.shiftKey ? 'add' : e.altKey ? 'subtract' : 'replace'
              commitColorRange(imageData, mode)
              render()
            }
          }
        }
      }
      return
    }

    // Quick Selection tool
    if (activeTool === 'quick-selection') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        const rasterLayer = artboard.layers.find((l): l is RasterLayer => l.type === 'raster' && l.visible && !l.locked)
        if (rasterLayer) {
          const imageData = getRasterData(rasterLayer.imageChunkId)
          if (imageData) {
            const mode = e.altKey ? 'subtract' : 'add'
            beginQuickSelection(localX, localY, imageData, mode)
            isDragging.current = true
            render()
          }
        }
      }
      return
    }

    // Fill bucket tool
    if (activeTool === 'fill') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      if (usePaintFill.getState().mode === 'object') applyFillBucket(docPoint.x, docPoint.y)
      else beginPaintFill(docPoint.x, docPoint.y)
      return
    }

    // Zoom tool
    if (activeTool === 'zoom') {
      if (e.altKey) {
        zoomToolClick(e.clientX, e.clientY, rect, true)
      } else {
        beginZoomDrag(e.clientX, e.clientY)
        isDragging.current = true
      }
      return
    }

    // Lasso tool
    if (activeTool === 'lasso') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      beginLasso(docPoint.x, docPoint.y)
      isDragging.current = true
      return
    }

    // Polygonal lasso tool — click to place vertices
    if (activeTool === 'polygonal-lasso') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      if (!isPolygonalLassoActive()) {
        beginPolygonalLasso(docPoint.x, docPoint.y)
      } else {
        const shouldClose = addPolygonalLassoPoint(docPoint.x, docPoint.y)
        if (shouldClose) {
          // Clicked near first point — close the polygon
          const artboard = getActiveArtboard()!
          if (artboard) {
            closePolygonalLasso('replace', artboard.width, artboard.height)
          } else {
            cancelPolygonalLasso()
          }
        }
      }
      render()
      return
    }

    // Magnetic lasso tool — click to place anchors
    if (activeTool === 'magnetic-lasso') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      if (!isMagneticLassoActive()) {
        // Find the first visible raster layer to compute edge map
        const artboard = getActiveArtboard()!
        if (artboard) {
          const rasterLayer = artboard.layers.find(
            (l): l is RasterLayer => l.type === 'raster' && l.visible && !l.locked,
          )
          if (rasterLayer) {
            const imageData = getRasterData(rasterLayer.imageChunkId)
            if (imageData) {
              const localX = docPoint.x - artboard.x
              const localY = docPoint.y - artboard.y
              beginMagneticLasso(localX, localY, imageData)
            }
          }
        }
      } else {
        const artboard = getActiveArtboard()!
        const localX = artboard ? docPoint.x - artboard.x : docPoint.x
        const localY = artboard ? docPoint.y - artboard.y : docPoint.y
        const shouldClose = addMagneticLassoAnchor(localX, localY)
        if (shouldClose) {
          if (artboard) {
            closeMagneticLasso('replace', artboard.width, artboard.height)
          } else {
            cancelMagneticLasso()
          }
        }
      }
      render()
      return
    }

    // Marquee tool
    if (activeTool === 'marquee') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      beginMarquee(docPoint.x, docPoint.y)
      isDragging.current = true
      return
    }

    // Knife tool
    if (activeTool === 'knife') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      beginKnifeCut(docPoint.x, docPoint.y)
      isDragging.current = true
      return
    }

    // Shape Builder tool
    if (activeTool === 'shape-builder') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      // Initialize shape builder on first click if not already active
      if (!isShapeBuilderActive()) {
        const selectedIds = useEditorStore.getState().selection.layerIds
        if (selectedIds.length < 2) return
        if (!initShapeBuilder(selectedIds)) return
      }
      shapeBuilderMouseDown(docPoint.x, docPoint.y, e.nativeEvent.altKey)
      isDragging.current = true
      render()
      return
    }

    // Curvature Pen tool
    if (activeTool === 'curvature-pen') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        curvaturePenMouseDown(docPoint.x, docPoint.y, artboard.id, artboard.x, artboard.y, e.shiftKey, false)
        render()
      }
      return
    }

    // Spiral tool
    if (activeTool === 'spiral') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        spiralMouseDown(docPoint.x, docPoint.y, artboard.id, artboard.x, artboard.y)
        isDragging.current = true
      }
      return
    }

    // Width tool
    if (activeTool === 'width') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        widthToolMouseDown(docPoint.x, docPoint.y, viewport.zoom, artboard.id, artboard.x, artboard.y)
        isDragging.current = true
      }
      return
    }

    // Artboard tool
    if (activeTool === 'artboard') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      beginArtboardDrag(docPoint.x, docPoint.y)
      isDragging.current = true
      return
    }

    // Crop tool
    if (activeTool === 'crop') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      if (isCropAdjusting()) {
        // In adjustment phase: hit-test handles
        const handle = hitTestCropHandle(docPoint.x, docPoint.y, viewport.zoom)
        if (handle) {
          beginCropAdjust(docPoint.x, docPoint.y, handle)
          isDragging.current = true
          return
        }
        // Click outside crop rect → commit current crop and start fresh
        commitCrop()
        render()
      }
      // Start drawing a new crop rect
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        beginCropDrag(docPoint.x, docPoint.y, artboard.id)
        isDragging.current = true
      }
      return
    }

    // Slice tool
    if (activeTool === 'slice') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        beginSliceDrag(docPoint.x, docPoint.y, artboard.id)
        isDragging.current = true
      }
      return
    }

    // Eyedropper tool
    if (activeTool === 'eyedropper') {
      const canvas = canvasRef.current!
      const { hex, opacity } = sampleColor(canvas, e.clientX, e.clientY, workingPixels.current)
      applyColorToSelection(hex, opacity, e.shiftKey)
      return
    }

    // Node tool
    if (activeTool === 'node') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      nodeMouseDown(docPoint.x, docPoint.y, viewport.zoom, e.shiftKey)
      isDragging.current = true
      lastMouse.current = { x: e.clientX, y: e.clientY }
      return
    }

    if (activeTool === 'select') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)

      // Check resize/rotate handles first (NOT body — body needs to lose to layer hit-testing
      // so clicking an unselected layer drawn inside the combined bbox still switches selection).
      if (selection.layerIds.length > 0) {
        const bbox = getSelectedLayerBBox()
        if (bbox) {
          const handle = hitTestHandles(docPoint, bbox, viewport.zoom, useEditorStore.getState().touchMode)
          if (handle && handle !== 'body') {
            const info = getSelectedLayerInfo()
            if (info) {
              // For multi-select, pass all other selected layers so the transform applies to all.
              const extra =
                selection.layerIds.length > 1 ? selection.layerIds.filter((id) => id !== info.layerId) : undefined
              beginTransform(handle, docPoint, info.layerId, info.artboardId, extra)
              isDragging.current = true
              return
            }
          }
        }
      }

      // Hit test for layer selection / drag.
      const hits = spatialIndex.hitTest(docPoint.x, docPoint.y, document)
      if (hits.length > 0) {
        const hitLayerId = hits[0]!.layer.id
        const hitArtboardId = hits[0]!.artboard.id
        const alreadySelected = selection.layerIds.includes(hitLayerId)
        if (e.shiftKey) {
          selectLayer(hitLayerId, true)
        } else if (!alreadySelected) {
          // Replace selection with the clicked layer and begin its drag.
          selectLayer(hitLayerId, false)
          beginTransform('body', docPoint, hitLayerId, hitArtboardId)
          isDragging.current = true
        } else {
          // Clicked layer is part of the current selection — drag all selected layers together.
          const extra = selection.layerIds.filter((id) => id !== hitLayerId)
          beginTransform('body', docPoint, hitLayerId, hitArtboardId, extra.length > 0 ? extra : undefined)
          isDragging.current = true
        }
      } else {
        // No layer was hit. If the click is inside the combined selection bbox
        // (eg. empty area between selected shapes), treat it as a body drag of the
        // existing selection. Otherwise, start a marquee.
        const selBBox = !e.shiftKey && selection.layerIds.length > 0 ? getSelectedLayerBBox() : null
        if (
          selBBox &&
          docPoint.x >= selBBox.minX &&
          docPoint.x <= selBBox.maxX &&
          docPoint.y >= selBBox.minY &&
          docPoint.y <= selBBox.maxY
        ) {
          const info = getSelectedLayerInfo()
          if (info) {
            const extra = selection.layerIds.filter((id) => id !== info.layerId)
            beginTransform('body', docPoint, info.layerId, info.artboardId, extra.length > 0 ? extra : undefined)
            isDragging.current = true
            return
          }
        }
        if (!e.shiftKey) deselectAll()
        // Start marquee selection
        marquee.current = {
          startX: docPoint.x,
          startY: docPoint.y,
          endX: docPoint.x,
          endY: docPoint.y,
        }
        isDragging.current = true
      }
    }
  }

  function handleMouseMove(e: React.MouseEvent | PointerEvent) {
    // 3D orbit drag
    if (isOrbiting3D.current) {
      const dx = e.clientX - lastMouse.current.x
      const dy = e.clientY - lastMouse.current.y
      const v3d = viewport.view3d
      useEditorStore.getState().setView3DRotation(Math.max(-90, Math.min(90, v3d.rotX - dy * 0.5)), v3d.rotY + dx * 0.5)
      lastMouse.current = { x: e.clientX, y: e.clientY }
      render()
      return
    }

    if (isPanning.current) {
      const dx = e.clientX - lastMouse.current.x
      const dy = e.clientY - lastMouse.current.y
      setPan(viewport.panX + dx, viewport.panY + dy)
      lastMouse.current = { x: e.clientX, y: e.clientY }
      return
    }

    const rect = getCanvasRect()

    // Track cursor position for ruler markers
    const docPt = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
    mouseDocPos.current = { x: docPt.x, y: docPt.y }
    if (activeTool === 'fill' && isFilling()) {
      updatePaintFill(docPt.x, docPt.y)
      return
    }
    updatePixelCursor()

    // Broadcast cursor position to collaborators
    const collabStore = useEditorStore.getState()
    if (collabStore.collabProvider) {
      collabStore.updateCollabPresence(docPt.x, docPt.y)
    }

    // VP dragging for perspective grid
    if (vpDragState.current && isDragging.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const drag = vpDragState.current
      const ab = useEditorStore.getState().document.artboards.find((a) => a.id === drag.artboardId)
      if (ab?.perspectiveGrid === drag.original) {
        // A transient position must stay out of recovery snapshots and undo history.
        drag.preview = moveVanishingPoint(drag.original, drag.vpIndex, { x: docPoint.x - ab.x, y: docPoint.y - ab.y })
        render()
      }
      return
    }

    if (
      (activeTool === 'brush' ||
        activeTool === 'eraser' ||
        activeTool === 'clone-stamp' ||
        activeTool === 'pixel-draw' ||
        activeTool === 'pixel-line' ||
        activeTool === 'pixel-rect' ||
        activeTool === 'pixel-ellipse' ||
        activeTool === 'pixel-erase') &&
      !isDragging.current
    ) {
      // Throttle cursor-only redraws to animation frame
      redrawInput()
    } else if (showRulers) {
      render()
    }

    if (activeTool === 'node') {
      setNodeCursorPos(docPt.x, docPt.y)
      if (isDragging.current && getNodeState().dragging) {
        const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
        nodeMouseDrag(docPoint.x, docPoint.y, e.shiftKey)
        return
      }
      render()
    }

    // Measure drag
    if (activeTool === 'measure' && isDragging.current && measureLine.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      measureLine.current.endX = docPoint.x
      measureLine.current.endY = docPoint.y
      render()
      return
    }

    // Marquee drag
    if (activeTool === 'select' && isDragging.current && marquee.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      marquee.current.endX = docPoint.x
      marquee.current.endY = docPoint.y
      render()
      return
    }

    if (activeTool === 'select' && isDragging.current && isTransformDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      // Ctrl/Cmd+drag on an edge handle skews instead of scaling
      updateTransform(docPoint, e.shiftKey, e.ctrlKey || e.metaKey)
      return
    }

    // Artistic Text tool drag (font size from height)
    if (activeTool === 'text' && isDragging.current && textDragStart.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      textDragEnd.current = { x: docPoint.x, y: docPoint.y }
      render()
      return
    }

    // Frame Text tool drag (area text creation)
    if (activeTool === 'frame-text' && isDragging.current && textDragStart.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      textDragEnd.current = { x: docPoint.x, y: docPoint.y }
      render()
      return
    }

    // Shape tool drag
    if (isDragging.current && isShapeDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateShapeDrag(docPoint.x, docPoint.y, e.shiftKey, e.altKey)
      return
    }

    // Quick Mask drag — paint on the mask
    if (quickMaskActive && (activeTool === 'brush' || activeTool === 'eraser') && isDragging.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        if (!quickMaskRafId.current) {
          quickMaskRafId.current = requestAnimationFrame(() => {
            quickMaskRafId.current = 0
            paintQuickMaskStroke(localX, localY)
            render()
          })
        }
        quickMaskLastPoint.current = { x: localX, y: localY }
      }
      return
    }

    if (activeTool === 'brush' && isDragging.current && isBrushDrawing()) {
      const point = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      // Throttle redraws only. Pointer-up can arrive before the next frame.
      paintStroke([{ x: point.x - artboard.x, y: point.y - artboard.y }], undefined, brushPressure.current, e.timeStamp)
      redrawInput()
      return
    }

    // Line tool drag
    if (isDragging.current && isLineDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateLineDrag(docPoint.x, docPoint.y, e.shiftKey)
      return
    }

    // Pencil tool drag
    if (activeTool === 'pencil' && isDragging.current && isPencilDrawing()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updatePencilStroke(docPoint.x, docPoint.y, brushPressure.current)
      return
    }

    if (activeTool === 'eraser' && isDragging.current && isEraserDrawing()) {
      erasePoint(docPt, getActiveArtboard()!)
      return
    }

    // Pixel Draw tool drag
    if (activeTool === 'pixel-draw' && isDragging.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const pt = { x: docPoint.x - artboard.x, y: docPoint.y - artboard.y }
        pixelDrawPoints.current.push(pt)
        if (!pixelDrawRafId.current) {
          pixelDrawRafId.current = requestAnimationFrame(() => {
            pixelDrawRafId.current = 0
            const len = pixelDrawPoints.current.length
            if (len >= 2) {
              const strokeColor = pixelRightClick.current ? getSecondaryColor().color : undefined
              paintPixelStroke(pixelDrawPoints.current.slice(-2), strokeColor)
              render()
            }
          })
        }
      }
      return
    }

    // Pixel Line / Rect / Ellipse tool drag (update preview endpoint)
    if (
      (activeTool === 'pixel-line' || activeTool === 'pixel-rect' || activeTool === 'pixel-ellipse') &&
      isDragging.current
    ) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        pixelShapeEnd.current = { x: docPoint.x - artboard.x, y: docPoint.y - artboard.y }
        render()
      }
      return
    }

    // Pixel Erase tool drag
    if (activeTool === 'pixel-erase' && isDragging.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const pt = { x: docPoint.x - artboard.x, y: docPoint.y - artboard.y }
        pixelErasePoints.current.push(pt)
        if (!pixelEraseRafId.current) {
          pixelEraseRafId.current = requestAnimationFrame(() => {
            pixelEraseRafId.current = 0
            const len = pixelErasePoints.current.length
            if (len >= 2) {
              paintPixelErase(pixelErasePoints.current.slice(-2))
              render()
            }
          })
        }
      }
      return
    }

    if (isDragging.current && (isMixerDrawing() || isSmudgeDrawing())) {
      const board = getActiveArtboard()!
      const points = [{ x: docPt.x - board.x, y: docPt.y - board.y }]
      if (isMixerDrawing()) paintMixerStroke(points)
      else paintSmudge(points)
      redrawInput()
      return
    }

    // Clone Stamp tool drag
    if (activeTool === 'clone-stamp' && isDragging.current && isCloneStamping()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        if (!cloneStampRafId.current) {
          cloneStampRafId.current = requestAnimationFrame(() => {
            cloneStampRafId.current = 0
            paintCloneStamp(localX, localY)
            render()
          })
        }
      }
      return
    }

    // Gradient tool drag
    if (activeTool === 'gradient' && isDragging.current && isGradientDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      gradientEnd.current = { x: docPoint.x, y: docPoint.y }
      updateGradientDrag(docPoint.x, docPoint.y, e.shiftKey)
      render()
      return
    }

    // Zoom tool drag
    if (activeTool === 'zoom' && isDragging.current && isZoomDragging()) {
      updateZoomDrag(e.clientY, rect)
      return
    }

    // Quick Selection tool drag
    if (activeTool === 'quick-selection' && isDragging.current && isQuickSelectionActive()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      if (artboard) {
        const localX = docPoint.x - artboard.x
        const localY = docPoint.y - artboard.y
        const rasterLayer = artboard.layers.find((l): l is RasterLayer => l.type === 'raster' && l.visible && !l.locked)
        if (rasterLayer) {
          const imageData = getRasterData(rasterLayer.imageChunkId)
          if (imageData) {
            paintQuickSelection(localX, localY, imageData)
            render()
          }
        }
      }
      return
    }

    // Lasso tool drag
    if (activeTool === 'lasso' && isDragging.current && isLassoActive()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateLasso(docPoint.x, docPoint.y)
      render()
      return
    }

    // Polygonal lasso — re-render to update the preview line to cursor
    if (activeTool === 'polygonal-lasso' && isPolygonalLassoActive()) {
      render()
      return
    }

    // Magnetic lasso — update edge snapping on mouse move
    if (activeTool === 'magnetic-lasso' && isMagneticLassoActive()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const artboard = getActiveArtboard()!
      const localX = artboard ? docPoint.x - artboard.x : docPoint.x
      const localY = artboard ? docPoint.y - artboard.y : docPoint.y
      updateMagneticLasso(localX, localY)
      render()
      return
    }

    // Marquee tool drag
    if (activeTool === 'marquee' && isDragging.current && isMarqueeActive()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateMarquee(docPoint.x, docPoint.y, e.shiftKey)
      render()
      return
    }

    // Knife tool drag
    if (activeTool === 'knife' && isDragging.current && isKnifeCutting()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateKnifeCut(docPoint.x, docPoint.y)
      render()
      return
    }

    // Shape Builder tool drag / hover
    if (activeTool === 'shape-builder' && isShapeBuilderActive()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      if (isDragging.current) {
        shapeBuilderMouseDrag(docPoint.x, docPoint.y)
      } else {
        shapeBuilderHover(docPoint.x, docPoint.y)
      }
      render()
      return
    }

    // Spiral tool drag
    if (activeTool === 'spiral' && isDragging.current && isSpiralDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      spiralMouseDrag(docPoint.x, docPoint.y)
      render()
      return
    }

    // Width tool drag
    if (activeTool === 'width' && isDragging.current && isWidthToolDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      widthToolMouseDrag(docPoint.x, docPoint.y)
      render()
      return
    }

    // Artboard tool drag
    if (activeTool === 'artboard' && isDragging.current && isArtboardDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateArtboardDrag(docPoint.x, docPoint.y, e.shiftKey)
      render()
      return
    }

    // Crop tool drag (drawing or adjusting)
    if (activeTool === 'crop' && isDragging.current && isCropDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateCropDrag(docPoint.x, docPoint.y)
      render()
      return
    }

    // Crop tool hover cursor
    if (activeTool === 'crop' && !isDragging.current && isCropAdjusting() && canvasRef.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const handle = hitTestCropHandle(docPoint.x, docPoint.y, viewport.zoom)
      canvasRef.current.style.cursor = getCropHandleCursor(handle)
    }

    if (activeTool === 'slice' && isDragging.current && isSliceDragging()) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      updateSliceDrag(docPoint.x, docPoint.y)
      render()
      return
    }

    // Update cursor for select tool handle hover
    if (activeTool === 'select' && !isDragging.current && canvasRef.current) {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      const bbox = getSelectedLayerBBox()
      if (bbox) {
        const handle = hitTestHandles(docPoint, bbox, viewport.zoom, useEditorStore.getState().touchMode)
        canvasRef.current.style.cursor = getHandleCursor(handle)
      } else {
        canvasRef.current.style.cursor = 'default'
      }
    }

    if (activeTool === 'pen') {
      if (isDragging.current) {
        const dx = e.clientX - lastMouse.current.x
        const dy = e.clientY - lastMouse.current.y
        if (Math.abs(dx) > 5 || Math.abs(dy) > 5) {
          penMouseDrag('nativeEvent' in e ? e.nativeEvent : e, rect)
          render() // live bezier preview during drag
        }
      } else {
        penMouseMove('nativeEvent' in e ? e.nativeEvent : e, rect)
        render() // live preview line/curve during hover
      }
    }

    // Curvature Pen tool hover preview
    if (activeTool === 'curvature-pen') {
      const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)
      curvaturePenMouseMove(docPoint.x, docPoint.y)
      render()
    }

    // Eyedropper hover tracking for loupe
    if (activeTool === 'eyedropper') {
      eyedropperHover.current = { x: e.clientX, y: e.clientY }
      scheduleRender()
    }
  }

  function handleMouseUp(_e?: React.MouseEvent) {
    if (activeTool === 'fill' && isFilling()) {
      endPaintFill()
      return
    }
    if (isOrbiting3D.current) {
      isOrbiting3D.current = false
      if (canvasRef.current) canvasRef.current.style.cursor = viewport.view3d.enabled ? 'grab' : ''
      return
    }

    if (isPanning.current) {
      isPanning.current = false
      if (canvasRef.current) {
        canvasRef.current.style.cursor = activeTool === 'hand' || spaceHeld.current ? 'grab' : ''
      }
      return
    }

    // Finish VP dragging — commit to undo history
    if (vpDragState.current) {
      const drag = vpDragState.current
      vpDragState.current = null
      const store = useEditorStore.getState()
      const ab = store.document.artboards.find((a) => a.id === drag.artboardId)
      if (ab?.perspectiveGrid === drag.original && drag.preview !== drag.original) {
        store.setPerspectiveGrid(ab.id, drag.preview)
      }
      isDragging.current = false
      render()
      return
    }

    if (activeTool === 'node' && getNodeState().dragging) {
      if (_e && canvasRef.current) {
        const rect = canvasRef.current.getBoundingClientRect()
        const doc = screenToDocument({ x: _e.clientX, y: _e.clientY }, viewport, rect)
        nodeMouseUp(doc.x, doc.y)
      } else {
        nodeMouseUp(0, 0)
      }
      isDragging.current = false
      return
    }

    // Artistic Text tool — finish drag
    if (activeTool === 'text' && isDragging.current && textDragStart.current) {
      const start = textDragStart.current
      const end = textDragEnd.current ?? start
      const dy = Math.abs(end.y - start.y)

      if (dy > 5) {
        // Font size = drag height (clamped to reasonable range)
        const fontSize = Math.max(8, Math.min(dy, 800))
        createAndEditText(start.x, start.y, start.artboardId, fontSize)
      } else {
        // Click with no drag — default font size
        createAndEditText(start.x, start.y, start.artboardId)
      }

      textDragStart.current = null
      textDragEnd.current = null
      isDragging.current = false
      render()
      return
    }

    // Frame Text tool — finish drag
    if (activeTool === 'frame-text' && isDragging.current && textDragStart.current) {
      const start = textDragStart.current
      const end = textDragEnd.current ?? start
      const dx = Math.abs(end.x - start.x)
      const dy = Math.abs(end.y - start.y)

      if (dx > 10 || dy > 10) {
        const rectX = Math.min(start.x, end.x)
        const rectY = Math.min(start.y, end.y)
        createAreaText(rectX, rectY, dx, dy, start.artboardId)
      } else {
        // Click with no drag — create a default-sized text frame
        createAreaText(start.x, start.y, 200, 100, start.artboardId)
      }

      textDragStart.current = null
      textDragEnd.current = null
      isDragging.current = false
      render()
      return
    }

    // Finish quick mask stroke
    if (quickMaskActive && (activeTool === 'brush' || activeTool === 'eraser') && isDragging.current) {
      endQuickMaskStroke()
      quickMaskLastPoint.current = null
      isDragging.current = false
      render()
      return
    }

    // Finish brush stroke — sync canvas to ImageData for serialization
    if (activeTool === 'brush' && isDragging.current) {
      endStroke()
      isDragging.current = false
      render()
      return
    }

    if (activeTool === 'measure' && measureLine.current) {
      isDragging.current = false
      // Keep the measurement line visible until next click
      return
    }

    // Finish marquee selection
    if (activeTool === 'select' && marquee.current) {
      const m = marquee.current
      const mx = Math.min(m.startX, m.endX)
      const my = Math.min(m.startY, m.endY)
      const mw = Math.abs(m.endX - m.startX)
      const mh = Math.abs(m.endY - m.startY)

      // Only select if dragged a meaningful distance
      if (mw > 2 || mh > 2) {
        for (const artboard of document.artboards) {
          for (const layer of artboard.layers) {
            if (!layer.visible || layer.locked) continue
            const bbox = getLayerBBox(layer, artboard)
            if (bbox.minX === Infinity) continue
            // Check bbox intersection with marquee
            if (bbox.maxX >= mx && bbox.minX <= mx + mw && bbox.maxY >= my && bbox.minY <= my + mh) {
              selectLayer(layer.id, true)
            }
          }
        }
      }
      marquee.current = null
      isDragging.current = false
      render()
      return
    }

    if (activeTool === 'select' && isTransformDragging()) {
      endTransform()
      isDragging.current = false
      return
    }

    if (isShapeDragging()) {
      endShapeDrag()
      isDragging.current = false
      return
    }

    // Line tool
    if (isLineDragging()) {
      endLineDrag()
      isDragging.current = false
      return
    }

    // Pencil tool
    if (activeTool === 'pencil' && isPencilDrawing()) {
      endPencilStroke()
      isDragging.current = false
      return
    }

    // Eraser tool
    if (activeTool === 'eraser' && isDragging.current) {
      endEraserStroke()
      isDragging.current = false
      render()
      return
    }

    // Pixel Draw tool
    if (activeTool === 'pixel-draw' && isDragging.current) {
      endPixelStroke()
      pixelDrawPoints.current = []
      isDragging.current = false
      pixelRightClick.current = false
      render()
      return
    }

    // Pixel Line / Rect / Ellipse tool release — commit shape
    if (
      (activeTool === 'pixel-line' || activeTool === 'pixel-rect' || activeTool === 'pixel-ellipse') &&
      isDragging.current
    ) {
      const end = pixelShapeEnd.current
      const strokeColor = pixelRightClick.current ? getSecondaryColor().color : undefined
      if (end) {
        if (activeTool === 'pixel-line') commitPixelLine(end.x, end.y, strokeColor)
        else if (activeTool === 'pixel-rect') commitPixelRect(end.x, end.y, _e?.shiftKey ?? false, strokeColor)
        else commitPixelEllipse(end.x, end.y, _e?.shiftKey ?? false, strokeColor)
      }
      pixelShapeEnd.current = null
      isDragging.current = false
      pixelRightClick.current = false
      render()
      return
    }

    // Pixel Erase tool
    if (activeTool === 'pixel-erase' && isDragging.current) {
      endPixelErase()
      pixelErasePoints.current = []
      isDragging.current = false
      render()
      return
    }

    // Mixer Brush tool
    if (isMixerDrawing() || isSmudgeDrawing()) {
      endMixerStroke()
      endSmudgeStroke()
      isDragging.current = false
      render()
      return
    }

    // Clone Stamp tool
    if (activeTool === 'clone-stamp' && isDragging.current) {
      endCloneStamp()
      isDragging.current = false
      render()
      return
    }

    // Gradient tool
    if (isGradientDragging()) {
      endGradientDrag()
      gradientEnd.current = null
      isDragging.current = false
      render()
      return
    }

    // Zoom tool
    if (isZoomDragging()) {
      endZoomDrag()
      isDragging.current = false
      return
    }

    // Quick Selection tool
    if (isQuickSelectionActive()) {
      endQuickSelection()
      isDragging.current = false
      render()
      return
    }

    // Lasso tool
    if (isLassoActive()) {
      endLasso(false)
      isDragging.current = false
      render()
      return
    }

    // Marquee tool
    if (isMarqueeActive()) {
      endMarquee(false)
      isDragging.current = false
      render()
      return
    }

    // Knife tool
    if (isKnifeCutting()) {
      endKnifeCut()
      isDragging.current = false
      render()
      return
    }

    // Shape Builder tool
    if (activeTool === 'shape-builder' && isShapeBuilderActive()) {
      shapeBuilderMouseUp()
      isDragging.current = false
      render()
      return
    }

    // Spiral tool
    if (isSpiralDragging()) {
      spiralMouseUp()
      isDragging.current = false
      render()
      return
    }

    // Width tool
    if (isWidthToolDragging()) {
      widthToolMouseUp()
      isDragging.current = false
      render()
      return
    }

    // Artboard tool
    if (isArtboardDragging()) {
      endArtboardDrag(mouseDocPos.current.x, mouseDocPos.current.y)
      isDragging.current = false
      render()
      return
    }

    // Crop tool: end drawing → adjusting, or end handle adjustment
    if (isCropDragging()) {
      if (isCropAdjusting()) {
        endCropAdjust()
      } else {
        endCropDrawing()
      }
      isDragging.current = false
      render()
      return
    }

    // Slice tool
    if (isSliceDragging()) {
      endSliceDrag(mouseDocPos.current.x, mouseDocPos.current.y)
      isDragging.current = false
      render()
      return
    }

    if (activeTool === 'pen') {
      penMouseUp()
      isDragging.current = false
      render()
    }
  }

  function handleMouseLeave() {
    // For pen tool, don't end the interaction on mouse leave — use window-level
    // mouseup instead so dragging handles off-canvas still works correctly.
    if (activeTool === 'pen' && isDragging.current) return
    handleMouseUp()
  }

  // Window-level mouseup ensures pen tool drag completes even if mouse leaves canvas
  useEffect(() => {
    const onWindowMouseUp = () => {
      if (activeTool === 'pen' && isDragging.current) {
        penMouseUp()
        isDragging.current = false
        render()
      }
    }
    window.addEventListener('mouseup', onWindowMouseUp)
    return () => window.removeEventListener('mouseup', onWindowMouseUp)
  }, [activeTool, render])

  function handleDoubleClick(e: React.MouseEvent) {
    const rect = getCanvasRect()
    const docPoint = screenToDocument({ x: e.clientX, y: e.clientY }, viewport, rect)

    // Crop: double-click to commit
    if (activeTool === 'crop' && isCropAdjusting()) {
      commitCrop()
      render()
      return
    }

    // Polygonal lasso: double-click to close polygon
    if (activeTool === 'polygonal-lasso' && isPolygonalLassoActive()) {
      const artboard = getActiveArtboard()!
      if (artboard) {
        closePolygonalLasso('replace', artboard.width, artboard.height)
      } else {
        cancelPolygonalLasso()
      }
      render()
      return
    }

    // Magnetic lasso: double-click to close
    if (activeTool === 'magnetic-lasso' && isMagneticLassoActive()) {
      const artboard = getActiveArtboard()!
      if (artboard) {
        closeMagneticLasso('replace', artboard.width, artboard.height)
      } else {
        cancelMagneticLasso()
      }
      render()
      return
    }

    // Double-click on a TextLayer → enter editing mode
    // Double-click on a VectorLayer → enter node editing mode
    // Read selection fresh from store — the first click of the double-click
    // may have just selected the layer, so the closure's `selection` is stale
    if (activeTool === 'select' || activeTool === 'text' || activeTool === 'frame-text') {
      const currentSelection = useEditorStore.getState().selection
      for (const artboard of document.artboards) {
        for (const layer of artboard.layers) {
          if (!currentSelection.layerIds.includes(layer.id)) continue
          if (layer.type === 'smart-object' && activeTool === 'select') {
            editSource(layer)
            return
          }
          if (layer.type === 'text') {
            beginTextEdit(layer.id, artboard.id)
            return
          }
          if (layer.type === 'vector' && activeTool === 'select') {
            useEditorStore.getState().setActiveTool('node')
            render()
            return
          }
        }
      }
    }

    // Curvature Pen double-click → place corner point
    if (activeTool === 'curvature-pen') {
      const artboard =
        document.artboards.find(
          (a) => docPoint.x >= a.x && docPoint.x <= a.x + a.width && docPoint.y >= a.y && docPoint.y <= a.y + a.height,
        ) ?? getActiveArtboard()!
      if (artboard) {
        curvaturePenMouseDown(docPoint.x, docPoint.y, artboard.id, artboard.x, artboard.y, e.shiftKey, true)
        render()
      }
      return
    }

    // Node tool double-click
    if (activeTool !== 'node') return

    for (const artboard of document.artboards) {
      for (const layer of artboard.layers) {
        if (!selection.layerIds.includes(layer.id) || layer.type !== 'vector') continue

        // Check if double-clicking an existing node → toggle smooth/corner
        const nodeHit = hitTestNode(docPoint.x, docPoint.y, layer, artboard.x, artboard.y, viewport.zoom)
        if (nodeHit) {
          toggleNodeSmooth(nodeHit.pathId, nodeHit.segIndex)
          return
        }

        // Check if double-clicking a segment edge → insert point
        const edgeHit = hitTestSegmentEdge(docPoint.x, docPoint.y, layer, artboard.x, artboard.y, viewport.zoom)
        if (edgeHit) {
          insertPointOnSegment(edgeHit.pathId, edgeHit.segIndex)
          return
        }
      }
    }
  }

  // Keep touch handler refs in sync with latest closures
  drawRef.current = render
  handleMouseDownRef.current = handleMouseDown
  handleMouseMoveRef.current = handleMouseMove
  handleMouseUpRef.current = handleMouseUp

  const cursor = isPanning.current
    ? 'grabbing'
    : activeTool === 'hand'
      ? 'grab'
      : activeTool === 'brush' ||
          activeTool === 'clone-stamp' ||
          activeTool === 'pixel-draw' ||
          activeTool === 'pixel-line' ||
          activeTool === 'pixel-rect' ||
          activeTool === 'pixel-ellipse' ||
          activeTool === 'pixel-erase'
        ? 'none'
        : activeTool === 'pen' || activeTool === 'curvature-pen' || activeTool === 'node' || activeTool === 'measure'
          ? 'crosshair'
          : activeTool === 'eyedropper' ||
              activeTool === 'width' ||
              activeTool === 'color-range' ||
              activeTool === 'quick-selection'
            ? 'crosshair'
            : activeTool === 'select'
              ? undefined
              : activeTool === 'text'
                ? 'text'
                : activeTool === 'frame-text'
                  ? 'crosshair'
                  : activeTool === 'comment'
                    ? 'crosshair'
                    : 'default'

  function redrawInput() {
    if (!brushRafId.current) {
      brushRafId.current = requestAnimationFrame(() => {
        brushRafId.current = 0
        drawRef.current()
      })
    }
  }

  function erasePoint(point: { x: number; y: number }, board: { x: number; y: number }) {
    paintEraser([{ x: point.x - board.x, y: point.y - board.y }], undefined, brushPressure.current)
    redrawInput()
  }

  function eraserButton(e: PointerEvent) {
    return e.button === 2 || e.button === 5 || !!(e.buttons & 34)
  }

  function hoverPen(e: PointerEvent) {
    if (e.type === 'pointerleave') {
      penHover.current = null
    } else {
      recordPenSample(e, true)
      penHover.current = eraserButton(e) ? 'eraser' : 'tip'
      mouseDocPos.current = screenToDocument(
        { x: e.clientX, y: e.clientY },
        useEditorStore.getState().viewport,
        getCanvasRect(),
      )
    }
    redrawInput()
  }

  // Latch the operation for this contact without changing the selected tool.
  function startInput(pen?: PointerEvent) {
    penHover.current = null
    if (pen) {
      penContact.current = pen.pointerId
      if (eraserButton(pen)) penErase.current = { started: false }
    }
    return moveInput(pen)
  }

  function moveInput(pen?: PointerEvent) {
    if (!pen) {
      brushPressure.current = undefined
      return false
    }
    penTip.current.x = pen.clientX
    penTip.current.y = pen.clientY
    recordPenSample(pen)
    brushPressure.current = penPressure('pen', pen.pressure, pen.tiltX, pen.tiltY)
    const gesture = penErase.current
    if (!gesture) return false
    const state = useEditorStore.getState()
    const board = getActiveArtboard()
    // A side button press while hovering may itself deliver pointerdown.
    if (
      !board ||
      state.readOnlyMode ||
      state.quickMaskActive ||
      getTextEditState().active ||
      (pen.pressure === 0 && !(pen.buttons & 1))
    )
      return true
    const point = screenToDocument({ x: pen.clientX, y: pen.clientY }, state.viewport, getCanvasRect())
    mouseDocPos.current = point
    if (!gesture.started) {
      gesture.started = true
      if (state.selection.layerIds.length !== 1 || !beginEraserStroke()) {
        gesture.ink = { ...point, board: board.id }
      }
    }
    if (isEraserDrawing()) erasePoint(point, board)
    return true
  }

  function finishInput(pen: PointerEvent | undefined, cancelled: boolean) {
    if (
      pen &&
      !cancelled &&
      pen.pointerId === penContact.current &&
      (isPencilDrawing() || isBrushDrawing() || isEraserDrawing())
    ) {
      // Lift reports zero pressure even when the tip travelled since the last move.
      for (const sample of penSamples(pen)) {
        if (sample !== pen && sample.pressure > 0) {
          if (!moveInput(sample)) handleMouseMoveRef.current(sample)
        } else if (penTip.current.x !== sample.clientX || penTip.current.y !== sample.clientY) {
          if (penErase.current) {
            const board = getActiveArtboard()
            if (board && isEraserDrawing())
              erasePoint(
                screenToDocument(
                  { x: sample.clientX, y: sample.clientY },
                  useEditorStore.getState().viewport,
                  getCanvasRect(),
                ),
                board,
              )
          } else handleMouseMoveRef.current(sample)
          penTip.current.x = sample.clientX
          penTip.current.y = sample.clientY
        }
      }
    }
    if (pen) recordPenSample(pen)
    penContact.current = null
    const gesture = penErase.current
    if (!gesture) return false
    penErase.current = null
    if (cancelled) cancelEraserStroke()
    else if (gesture.ink) eraseInkAt(gesture.ink.x, gesture.ink.y, gesture.ink.board)
    else endEraserStroke()
    redrawInput()
    return true
  }

  function handlePointerDown(e: React.PointerEvent) {
    if (penContact.current !== null) return
    if (startInput(e.pointerType === 'pen' ? e.nativeEvent : undefined)) {
      e.preventDefault()
      return
    }
    handleMouseDown(e)
  }
  function handlePointerMove(e: React.PointerEvent) {
    if (penContact.current !== null && penContact.current !== e.pointerId) return
    if (e.pointerType === 'pen') {
      if (penContact.current === null) {
        hoverPen(e.nativeEvent)
        return
      }
      if (penErase.current || isBrushDrawing() || isPencilDrawing() || isEraserDrawing()) {
        for (const sample of penSamples(e.nativeEvent)) {
          if (!moveInput(sample)) handleMouseMove(sample)
        }
        return
      }
      moveInput(e.nativeEvent)
    } else {
      penHover.current = null
      brushPressure.current = undefined
    }
    handleMouseMove(e)
  }
  function handlePointerUp(e: React.PointerEvent) {
    if (penContact.current !== null && penContact.current !== e.pointerId) return
    if (!finishInput(e.pointerType === 'pen' ? e.nativeEvent : undefined, false)) handleMouseUp(e)
  }
  function handlePointerLeave(e: React.PointerEvent) {
    if (penContact.current !== null && penContact.current !== e.pointerId) return
    if (e.pointerType === 'pen') {
      penHover.current = null
      redrawInput()
      if (finishInput(undefined, false)) return
    }
    handleMouseLeave()
  }
  function cancelDrawing() {
    vpDragState.current = null
    if (isFilling()) cancelPaintFill()
    penContact.current = null
    penErase.current = null
    cancelPencilStroke()
    cancelBrushStroke()
    endMixerStroke(true)
    endSmudgeStroke(true)
    cancelEraserStroke()
    isDragging.current = false
    redrawInput()
  }

  // A pointer released outside the window may never deliver pointer-up.
  useEffect(() => {
    function finishDrawing() {
      if (vpDragState.current) cancelDrawing()
      if (isFilling()) cancelPaintFill()
      releaseTouchPointers()
      penHover.current = null
      if (finishInput(undefined, true)) return
      if (!isPencilDrawing() && !isBrushDrawing() && !isEraserDrawing() && !isMixerDrawing() && !isSmudgeDrawing())
        return
      endMixerStroke()
      endSmudgeStroke()
      endPencilStroke()
      endStroke()
      cancelEraserStroke()
      isDragging.current = false
    }
    window.addEventListener('blur', finishDrawing)
    return () => window.removeEventListener('blur', finishDrawing)
  }, [])

  return (
    <div style={{ position: 'relative', width: '100%', height: '100%' }}>
      <canvas
        id="canvas"
        ref={canvasRef}
        tabIndex={0}
        role="application"
        aria-label={tr('Design canvas')}
        style={{
          width: '100%',
          height: '100%',
          display: 'block',
          cursor: cursor ?? undefined,
          touchAction: touchMode ? 'none' : undefined,
        }}
        onPointerDown={touchMode ? undefined : handlePointerDown}
        onPointerMove={touchMode ? undefined : handlePointerMove}
        onPointerUp={touchMode ? undefined : handlePointerUp}
        onPointerLeave={touchMode ? undefined : handlePointerLeave}
        onPointerCancel={
          touchMode
            ? undefined
            : (e) => {
                if (penContact.current !== null && penContact.current !== e.pointerId) return
                if (!finishInput(e.pointerType === 'pen' ? e.nativeEvent : undefined, true)) cancelDrawing()
              }
        }
        onDoubleClick={touchMode ? undefined : handleDoubleClick}
        onContextMenu={(e) => {
          e.preventDefault()
          if ((e.nativeEvent as PointerEvent).pointerType === 'pen' || penErase.current) return
          if (overRuler(e)) {
            unitMenu.current!.showModal()
            return
          }
          if (touchMode) return
          // Don't open context menu when right-click drawing with pixel tools
          const isPixelTool =
            activeTool === 'pixel-draw' ||
            activeTool === 'pixel-line' ||
            activeTool === 'pixel-rect' ||
            activeTool === 'pixel-ellipse' ||
            activeTool === 'pixel-erase'
          if (!isPixelTool) openCanvasContextMenu(e.clientX, e.clientY)
        }}
      />
      <dialog
        ref={unitMenu}
        onChange={() => unitMenu.current!.close()}
        style={{
          border: '1px solid var(--border-subtle)',
          background: 'var(--bg-surface)',
          color: 'var(--text-primary)',
          borderRadius: 8,
        }}
      >
        <DocumentUnits />
        <form method="dialog">
          <button type="submit" aria-label={tr('Close')} style={{ marginTop: 10 }}>
            ×
          </button>
        </form>
      </dialog>
      <PaintReference />
      <div
        ref={pixelCursorRef}
        style={{
          position: 'absolute',
          display: 'none',
          pointerEvents: 'none',
          boxSizing: 'border-box',
          border: '2px solid',
        }}
      />
    </div>
  )
}

// ─── Layer rendering ──────────────────────────────────────────

function renderLayer(ctx: CanvasRenderingContext2D, layer: Layer, guide?: VectorLayer) {
  if (!layer.visible) return

  // Apply animation overrides as temporary layer changes (non-mutating)
  const overrides = getAnimationOverrides().get(layer.id)
  let effectiveLayer = layer
  if (overrides) {
    const newTransform = { ...layer.transform }
    if (overrides.x !== undefined) newTransform.x = overrides.x
    if (overrides.y !== undefined) newTransform.y = overrides.y
    if (overrides.scaleX !== undefined) newTransform.scaleX = overrides.scaleX
    if (overrides.scaleY !== undefined) newTransform.scaleY = overrides.scaleY
    if (overrides.rotation !== undefined) newTransform.rotation = overrides.rotation

    const newOpacity = overrides.opacity !== undefined ? overrides.opacity : layer.opacity

    effectiveLayer = { ...layer, transform: newTransform, opacity: newOpacity } as Layer

    // Apply color overrides for vector layers
    if (effectiveLayer.type === 'vector') {
      const vl = effectiveLayer as VectorLayer
      if (overrides.fillColor !== undefined && vl.fill) {
        effectiveLayer = { ...effectiveLayer, fill: { ...vl.fill, color: overrides.fillColor } } as Layer
      }
      if (overrides.strokeColor !== undefined && vl.stroke) {
        effectiveLayer = { ...effectiveLayer, stroke: { ...vl.stroke, color: overrides.strokeColor } } as Layer
      }
    }
  }

  // Custom blend modes require manual pixel compositing
  if (isCustomBlendMode(effectiveLayer.blendMode as BlendMode)) {
    const w = ctx.canvas.width
    const h = ctx.canvas.height
    const offscreen = acquireCanvas(w, h)
    const offCtx = offscreen.getContext('2d')!
    offCtx.clearRect(0, 0, w, h)

    // Render the layer with normal compositing onto the offscreen canvas
    offCtx.save()
    offCtx.globalAlpha = 1
    switch (effectiveLayer.type) {
      case 'vector':
        renderVectorLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
      case 'raster':
        renderRasterLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
      case 'group':
        renderGroupLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
      case 'text':
        renderTextLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer, guide)
        break
      case 'symbol-instance':
        renderSymbolInstanceLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
      case 'fill':
        renderFillLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
      case 'clone':
        renderCloneLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
      case 'smart-object':
        renderSmartObjectLayer(offCtx as unknown as CanvasRenderingContext2D, effectiveLayer)
        break
    }
    offCtx.restore()

    // Read pixels from both canvases and composite manually
    const baseData = ctx.getImageData(0, 0, w, h)
    const blendData = offCtx.getImageData(0, 0, w, h)
    compositeImageData(baseData, blendData, effectiveLayer.blendMode as BlendMode, effectiveLayer.opacity)
    ctx.putImageData(baseData, 0, 0)
    releaseCanvas(offscreen)
  } else {
    ctx.save()
    ctx.globalCompositeOperation = blendModeToComposite(effectiveLayer.blendMode)
    ctx.globalAlpha = effectiveLayer.opacity

    switch (effectiveLayer.type) {
      case 'vector':
        renderVectorLayer(ctx, effectiveLayer)
        break
      case 'raster':
        renderRasterLayer(ctx, effectiveLayer)
        break
      case 'group':
        renderGroupLayer(ctx, effectiveLayer)
        break
      case 'text':
        renderTextLayer(ctx, effectiveLayer, guide)
        break
      case 'symbol-instance':
        renderSymbolInstanceLayer(ctx, effectiveLayer)
        break
      case 'fill':
        renderFillLayer(ctx, effectiveLayer)
        break
      case 'clone':
        renderCloneLayer(ctx, effectiveLayer)
        break
      case 'smart-object':
        renderSmartObjectLayer(ctx, effectiveLayer)
        break
    }

    ctx.globalCompositeOperation = 'source-over'
    ctx.restore()
  }
}

function applyTransform(
  ctx: CanvasRenderingContext2D,
  t: {
    x: number
    y: number
    scaleX: number
    scaleY: number
    rotation: number
    skewX?: number
    skewY?: number
    anchorX?: number
    anchorY?: number
  },
  bounds?: { width: number; height: number },
) {
  ctx.translate(t.x, t.y)

  // If anchor point is set and bounds are known, offset the transform origin
  const ax = t.anchorX ?? 0.5
  const ay = t.anchorY ?? 0.5
  const hasCustomAnchor = bounds && (Math.abs(ax - 0.5) > 0.001 || Math.abs(ay - 0.5) > 0.001)

  if (hasCustomAnchor) {
    const ox = ax * bounds.width
    const oy = ay * bounds.height
    ctx.translate(ox, oy)
    ctx.scale(t.scaleX, t.scaleY)
    if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)
    if (t.skewX || t.skewY) {
      const sx = Math.tan(((t.skewX ?? 0) * Math.PI) / 180)
      const sy = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
      ctx.transform(1, sy, sx, 1, 0, 0)
    }
    ctx.translate(-ox, -oy)
  } else {
    ctx.scale(t.scaleX, t.scaleY)
    if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)
    if (t.skewX || t.skewY) {
      const sx = Math.tan(((t.skewX ?? 0) * Math.PI) / 180)
      const sy = Math.tan(((t.skewY ?? 0) * Math.PI) / 180)
      ctx.transform(1, sy, sx, 1, 0, 0)
    }
  }
}

// Character width cache: avoids repeated measureText() calls per frame.
// Keyed by "font|char". Cleared when it grows too large (font changes, etc.).
const charWidthCache = new Map<string, number>()
const MAX_CHAR_CACHE = 4096

function measureChar(ctx: CanvasRenderingContext2D, ch: string): number {
  const key = ctx.font + '|' + ch
  const cached = charWidthCache.get(key)
  if (cached !== undefined) return cached
  const w = ctx.measureText(ch).width
  if (charWidthCache.size >= MAX_CHAR_CACHE) charWidthCache.clear()
  charWidthCache.set(key, w)
  return w
}

/** Check if a character is CJK (should remain upright in vertical text). */
function isCJKChar(ch: string): boolean {
  const code = ch.codePointAt(0) ?? 0
  return (
    (code >= 0x4e00 && code <= 0x9fff) || // CJK Unified Ideographs
    (code >= 0x3000 && code <= 0x303f) || // CJK Symbols and Punctuation
    (code >= 0x3040 && code <= 0x309f) || // Hiragana
    (code >= 0x30a0 && code <= 0x30ff) || // Katakana
    (code >= 0xff00 && code <= 0xffef) || // Fullwidth Forms
    (code >= 0xac00 && code <= 0xd7af) // Hangul Syllables
  )
}

function renderTextLayer(ctx: CanvasRenderingContext2D, layer: TextLayer, guide?: VectorLayer) {
  ctx.save()
  if (!guide && layer.pathReference)
    guide = useEditorStore
      .getState()
      .document.artboards.flatMap((a) => a.layers)
      .find(
        (candidate): candidate is VectorLayer => candidate.type === 'vector' && candidate.id === layer.pathReference,
      )
  if (!guide) applyTransform(ctx, layer.transform)

  const style = layer.fontStyle === 'italic' ? 'italic ' : ''
  // The wght axis slider writes to fontVariationAxes, the weight dropdown
  // writes to fontWeight. Prefer the axis value when present so the native
  // ctx.font path honours the axis slider even when no other axis triggers
  // path rendering.
  const wghtAxisEntry = layer.fontVariationAxes?.find((a) => a.tag === 'wght')
  const rawWeight = wghtAxisEntry ? String(Math.round(wghtAxisEntry.value)) : (layer.fontWeight ?? 'normal')
  const weight = rawWeight === 'normal' ? '' : rawWeight === 'bold' ? 'bold ' : `${rawWeight} `

  // Native font shorthand drives the fallback path and letter metrics. It
  // only understands `wght` of the variable axes, and ignores OpenType
  // features entirely; both of those are applied by the fontkit-driven
  // path renderer below (`pathText`) when any non-wght axis or any feature
  // is active.
  const family = layer.fontFamily.includes(' ') ? `"${layer.fontFamily}"` : layer.fontFamily
  ctx.font = `${style}${weight}${layer.fontSize}px ${family}`
  ctx.fillStyle = layer.color
  ctx.textBaseline = 'top'
  ctx.textAlign = layer.textAlign === 'justify' ? 'left' : (layer.textAlign ?? 'left')

  const lineH = layer.fontSize * (layer.lineHeight ?? 1.4)
  const letterSp = layer.letterSpacing ?? 0
  const isVertical = layer.textOrientation === 'vertical'

  // Area text: word-wrap and clip to bounding box
  const isAreaText = layer.textMode === 'area' && layer.textWidth != null && layer.textWidth > 0

  // ── Path-based rendering for non-wght axes and OpenType features ──
  //
  // Chrome Canvas 2D can only drive the `wght` axis of variable fonts
  // (via the numeric font-weight shorthand). Every other axis — wdth,
  // opsz, slnt, custom — is silently ignored. It also ignores every
  // attempt to set OpenType features: there is no context property,
  // `font-feature-settings` is not part of the shorthand, and
  // `@font-face { font-feature-settings: ... }` descriptors are parsed
  // but not applied to Canvas rendering.
  //
  // When the layer has any non-wght variation at a non-default value OR
  // any feature toggled on, we route rendering through `getPathText`,
  // which decompresses the WOFF2 to TTF via a WASM bundle, shapes the
  // string with fontkit's `font.layout()` (applying both variations and
  // GSUB substitutions), and replays the resulting glyph paths into
  // `ctx.fill()`. See `src/fonts/glyph-paths.ts` for the full story.
  //
  // The path renderer returns `ready=false` while loading is in flight;
  // we fall through to the native text stack in that window, and the
  // registered render callback re-triggers paint when the pipeline
  // finishes. First-run for a (family, variation, feature) tuple costs a
  // WASM init + WOFF2 decode; every subsequent glyph is a cached Path2D
  // lookup.
  //
  // The integration point is intentionally surgical: only single-column,
  // non-vertical, non-optical-margin, non-warped text uses the path
  // renderer. Other branches (vertical / columns / optical margin / text
  // warp) keep using native rendering. Since those branches don't yet
  // honour any variable axis or feature at all, this is pure progress —
  // they still render wght correctly but ignore other axes and features,
  // matching the pre-path-rendering baseline.
  // The path renderer drives wght through fontkit's getVariation(), not
  // through ctx.font. When the user picks from the weight dropdown (which
  // clears the wght axis), fontVariationAxes won't have a wght entry —
  // inject one from fontWeight so the path renderer still honours it.
  let pathAxes = layer.fontVariationAxes
  if (pathAxes && !pathAxes.some((a) => a.tag === 'wght')) {
    const wVal = rawWeight === 'bold' ? 700 : rawWeight === 'normal' ? 400 : Number(rawWeight) || 400
    pathAxes = [...pathAxes, { tag: 'wght', name: 'Weight', min: 100, max: 1000, default: 400, value: wVal }]
  }
  const pathText = needsPathRendering(layer.fontVariationAxes, layer.openTypeFeatures)
    ? getPathText(layer.fontFamily, pathAxes, layer.openTypeFeatures, layer.fontSize)
    : null
  const pathReady = pathText !== null && pathText.ready

  // ── Vertical Text ──
  if (isVertical) {
    renderVerticalText(ctx, layer, lineH, letterSp, isAreaText)
    ctx.restore()
    return
  }

  drawHorizontalText(ctx, layer, pathReady ? pathText : null, guide)
  ctx.restore()
}

/**
 * Render vertical text: characters flow top-to-bottom.
 * Latin characters are rotated 90 degrees CW; CJK characters remain upright.
 */
function renderVerticalText(
  ctx: CanvasRenderingContext2D,
  layer: TextLayer,
  lineH: number,
  letterSp: number,
  isAreaText: boolean,
) {
  const text = layer.text
  const charSpacing = lineH // vertical "line height" becomes character spacing
  const columnWidth = layer.fontSize * 1.5 // width of each vertical column
  const align = layer.textAlign ?? 'left' // becomes vertical alignment: left=top, center=center, right=bottom

  if (isAreaText) {
    ctx.save()
    ctx.beginPath()
    ctx.rect(0, 0, layer.textWidth!, layer.textHeight ?? 1000)
    ctx.clip()
  }

  // Split text into paragraphs (which become vertical columns, right-to-left)
  const paragraphs = text.split('\n')
  let colIdx = 0

  for (const paragraph of paragraphs) {
    const chars = [...paragraph] // handle multi-byte chars
    const totalHeight = chars.length * charSpacing + (chars.length - 1) * letterSp
    const areaHeight = isAreaText && layer.textHeight ? layer.textHeight : totalHeight

    let startY = 0
    if (align === 'center') {
      startY = (areaHeight - totalHeight) / 2
    } else if (align === 'right') {
      startY = areaHeight - totalHeight
    }

    // Vertical text columns go right-to-left traditionally
    const colX = colIdx * columnWidth

    for (let ci = 0; ci < chars.length; ci++) {
      const ch = chars[ci]!
      const cy = startY + ci * (charSpacing + letterSp)

      if (isCJKChar(ch)) {
        // CJK: render upright, centered in column
        const charW = measureChar(ctx, ch)
        ctx.fillText(ch, colX + (columnWidth - charW) / 2, cy)
      } else {
        // Latin: rotate 90 degrees clockwise
        ctx.save()
        ctx.translate(colX + columnWidth / 2, cy + charSpacing / 2)
        ctx.rotate(Math.PI / 2)
        ctx.textAlign = 'center'
        ctx.textBaseline = 'middle'
        ctx.fillText(ch, 0, 0)
        ctx.restore()
        // Restore text settings for next character
        ctx.textAlign = layer.textAlign === 'justify' ? 'left' : (layer.textAlign ?? 'left')
        ctx.textBaseline = 'top'
      }
    }
    colIdx++
  }

  if (isAreaText) {
    ctx.restore()
  }
}

function renderVectorLayer(ctx: CanvasRenderingContext2D, layer: VectorLayer) {
  // Pre-compute local bounds for anchor point support
  let localW = 100,
    localH = 100
  for (const p of layer.paths) {
    for (const seg of p.segments) {
      if ('x' in seg) {
        if (seg.x > localW) localW = seg.x
        if (seg.y > localH) localH = seg.y
      }
    }
  }

  // 3D extrusion rendering — replaces normal 2D pipeline
  if (layer.extrude3d) {
    ctx.save()
    applyTransform(ctx, layer.transform, { width: localW, height: localH })
    const allSegments = layer.paths.flatMap((p) => p.segments)
    render3DLayer(ctx, allSegments, layer.extrude3d, {
      x: 0,
      y: 0,
      width: localW,
      height: localH,
    })
    ctx.restore()
    return
  }

  ctx.save()
  applyTransform(ctx, layer.transform, { width: localW, height: localH })

  // Apply envelope distortion if configured
  const renderPaths =
    layer.envelope && layer.envelope.preset !== 'none' ? warpPaths(layer.paths, layer.envelope) : layer.paths

  // Compute bounding box for gradient/noise sizing
  let bboxX = 0,
    bboxY = 0,
    bboxW = 100,
    bboxH = 100
  if ((layer.fill?.type === 'gradient' && layer.fill.gradient) || (layer.fill?.type === 'noise' && layer.fill.noise)) {
    // Approximate bbox from paths
    let minX = Infinity,
      minY = Infinity,
      maxX = -Infinity,
      maxY = -Infinity
    for (const p of renderPaths) {
      for (const seg of p.segments) {
        if ('x' in seg) {
          if (seg.x < minX) minX = seg.x
          if (seg.x > maxX) maxX = seg.x
          if (seg.y < minY) minY = seg.y
          if (seg.y > maxY) maxY = seg.y
        }
      }
    }
    if (minX !== Infinity) {
      bboxX = minX
      bboxY = minY
      bboxW = maxX - minX || 100
      bboxH = maxY - minY || 100
    }
  }

  for (const path of renderPaths) {
    const path2d = segmentsToPath2D(path.segments)
    const fillRule = path.fillRule ?? 'nonzero'

    if (layer.fill) {
      ctx.globalAlpha = layer.opacity * layer.fill.opacity
      const fillColor = layer.fill.type === 'solid' && layer.fill.color ? resolveColor(layer.fill.color) : null
      if (fillColor) {
        ctx.fillStyle = fillColor
        ctx.fill(path2d, fillRule)
      } else if (layer.fill.type === 'gradient' && layer.fill.gradient) {
        const grad = layer.fill.gradient
        if (grad.type === 'mesh' && grad.mesh) {
          ctx.save()
          ctx.clip(path2d, fillRule)
          renderMeshGradient(ctx, grad.mesh, { x: bboxX, y: bboxY, width: bboxW, height: bboxH })
          ctx.restore()
        } else if (grad.type === 'box') {
          const boxCanvas = renderBoxGradient(ctx, grad, bboxW, bboxH)
          ctx.save()
          ctx.clip(path2d, fillRule)
          ctx.drawImage(boxCanvas, 0, 0)
          ctx.restore()
        } else {
          const canvasGrad = createCanvasGradient(ctx, grad, bboxW, bboxH)
          if (canvasGrad) {
            ctx.fillStyle = canvasGrad
            ctx.fill(path2d, fillRule)
          }
        }
      } else if (layer.fill.type === 'noise' && layer.fill.noise) {
        const noisePat = createNoisePattern(
          ctx,
          layer.fill.noise,
          Math.ceil(bboxW) || 100,
          Math.ceil(bboxH) || 100,
          layer.fill.opacity,
        )
        if (noisePat) {
          ctx.fillStyle = noisePat
          ctx.fill(path2d, fillRule)
        }
      }
    }

    if (layer.stroke) {
      const pos = layer.stroke.position ?? 'center'
      ctx.strokeStyle = resolveColor(layer.stroke.color)
      ctx.lineCap = layer.stroke.linecap
      ctx.lineJoin = layer.stroke.linejoin
      ctx.globalAlpha = layer.opacity * layer.stroke.opacity
      if (layer.stroke.dasharray) {
        ctx.setLineDash(layer.stroke.dasharray)
      }

      const hasVariableWidth = layer.stroke.widthProfile && layer.stroke.widthProfile.length > 0
      const hasWiggle = layer.stroke.wiggle?.enabled && layer.stroke.wiggle.amplitude > 0

      if (hasWiggle) {
        // Wiggle stroke: render displaced polyline (always center position)
        ctx.lineWidth = layer.stroke.width
        renderWiggleStroke(ctx, path.segments, layer.stroke.width, {
          amplitude: layer.stroke.wiggle!.amplitude,
          frequency: layer.stroke.wiggle!.frequency,
          seed: layer.stroke.wiggle!.seed,
          taperStart: layer.stroke.wiggle!.taperStart,
          taperEnd: layer.stroke.wiggle!.taperEnd,
        })
      } else if (hasVariableWidth && pos === 'center') {
        // Variable-width stroke: render as filled offset curves
        renderVariableStroke(ctx, path, layer.stroke, path2d)
      } else if (pos === 'inside') {
        ctx.save()
        ctx.clip(path2d)
        ctx.lineWidth = layer.stroke.width * 2
        if (hasVariableWidth) {
          renderVariableStroke(ctx, path, { ...layer.stroke, width: layer.stroke.width * 2 }, path2d)
        } else {
          ctx.stroke(path2d)
        }
        ctx.restore()
      } else if (pos === 'outside') {
        ctx.save()
        // Create an inverted clip: fill the whole canvas, then cut out the path
        ctx.beginPath()
        ctx.rect(-1e5, -1e5, 2e5, 2e5)
        // Add path in reverse winding to create hole
        const region = new Path2D()
        region.addPath(path2d)
        region.rect(-1e5, -1e5, 2e5, 2e5)
        ctx.clip(region, 'evenodd')
        ctx.lineWidth = layer.stroke.width * 2
        if (hasVariableWidth) {
          renderVariableStroke(ctx, path, { ...layer.stroke, width: layer.stroke.width * 2 }, path2d)
        } else {
          ctx.stroke(path2d)
        }
        ctx.restore()
      } else {
        ctx.lineWidth = layer.stroke.width
        if (hasVariableWidth) {
          renderVariableStroke(ctx, path, layer.stroke, path2d)
        } else {
          ctx.stroke(path2d)
        }
      }
      ctx.setLineDash([])
    }

    // Additional fills (rendered on top of primary)
    if (layer.additionalFills) {
      for (const addFill of layer.additionalFills) {
        ctx.globalAlpha = layer.opacity * addFill.opacity
        if (addFill.type === 'solid' && addFill.color) {
          ctx.fillStyle = resolveColor(addFill.color)
          ctx.fill(path2d, fillRule)
        }
      }
    }

    // Additional strokes
    if (layer.additionalStrokes) {
      for (const addStroke of layer.additionalStrokes) {
        ctx.strokeStyle = resolveColor(addStroke.color)
        ctx.lineWidth = addStroke.width
        ctx.lineCap = addStroke.linecap
        ctx.lineJoin = addStroke.linejoin
        ctx.globalAlpha = layer.opacity * addStroke.opacity
        if (addStroke.dasharray) ctx.setLineDash(addStroke.dasharray)
        if (addStroke.wiggle?.enabled && addStroke.wiggle.amplitude > 0) {
          renderWiggleStroke(ctx, path.segments, addStroke.width, {
            amplitude: addStroke.wiggle.amplitude,
            frequency: addStroke.wiggle.frequency,
            seed: addStroke.wiggle.seed,
            taperStart: addStroke.wiggle.taperStart,
            taperEnd: addStroke.wiggle.taperEnd,
          })
        } else if (addStroke.widthProfile && addStroke.widthProfile.length > 0) {
          renderVariableStroke(ctx, path, addStroke, path2d)
        } else {
          ctx.stroke(path2d)
        }
        ctx.setLineDash([])
      }
    }
  }

  ctx.restore()
}

function renderRasterLayer(ctx: CanvasRenderingContext2D, layer: RasterLayer) {
  const rasterCanvas = getRasterCanvas(layer.imageChunkId)
  if (!rasterCanvas) return

  ctx.save()
  applyTransform(ctx, layer.transform, { width: layer.width, height: layer.height })

  // Always render raster data with nearest-neighbor so pixels stay crisp when zoomed
  const prevSmoothing = ctx.imageSmoothingEnabled
  ctx.imageSmoothingEnabled = false
  ctx.drawImage(rasterCanvas, 0, 0)
  ctx.imageSmoothingEnabled = prevSmoothing
  ctx.restore()
}

function paintStackLayer(ctx: OffscreenCanvasRenderingContext2D, layer: Layer, guide?: VectorLayer) {
  renderLayerWithEffects(ctx as unknown as CanvasRenderingContext2D, layer, ctx.canvas.width, ctx.canvas.height, guide)
}

function renderGroupLayer(ctx: CanvasRenderingContext2D, group: GroupLayer) {
  const { width, height } = ctx.canvas
  const canvas = acquireCanvas(width, height)
  const target = canvas.getContext('2d')!
  target.clearRect(0, 0, width, height)
  compositeLayers(target, group.children, paintStackLayer, [group.transform])
  ctx.drawImage(canvas, 0, 0)
  releaseCanvas(canvas)
}

export function resolveSymbolLayers(instance: SymbolInstanceLayer, symbolDef: SymbolDefinition): Layer[] {
  const definitions = useEditorStore.getState().document.symbols ?? []
  return resolveInstance(instance, symbolDef, definitions).children
}

function renderSymbolInstanceLayer(ctx: CanvasRenderingContext2D, layer: SymbolInstanceLayer) {
  const state = useEditorStore.getState()
  const symbolDef = (state.document.symbols ?? []).find((s) => s.id === layer.symbolId)
  if (!symbolDef) return

  ctx.save()
  applyTransform(ctx, layer.transform)

  const resolvedLayers = resolveSymbolLayers(layer, symbolDef)
  for (const child of resolvedLayers) {
    if (child.visible) renderLayer(ctx, child)
  }

  ctx.restore()
}

function renderLayerWithEffects(
  ctx: CanvasRenderingContext2D,
  layer: Layer,
  artboardWidth: number,
  artboardHeight: number,
  guide?: VectorLayer,
) {
  if (!layer.visible) return
  if (layer.type === 'adjustment') return // handled separately
  if (layer.type === 'filter') return // handled separately (modifies composite)

  if (hasActiveEffects(layer.effects ?? [])) {
    const temp = acquireCanvas(artboardWidth, artboardHeight)
    const tempCtx = temp.getContext('2d')!
    tempCtx.clearRect(0, 0, artboardWidth, artboardHeight)
    renderLayerContent(tempCtx, layer)
    const result = applyEffects(temp, layer.effects ?? [])
    releaseCanvas(temp)

    if (isCustomBlendMode(layer.blendMode as BlendMode)) {
      const resCanvas = result instanceof OffscreenCanvas ? result : (result as unknown as OffscreenCanvas)
      const resCtx = resCanvas.getContext('2d')!
      const blendData = resCtx.getImageData(0, 0, artboardWidth, artboardHeight)
      const baseData = ctx.getImageData(0, 0, artboardWidth, artboardHeight)
      compositeImageData(baseData, blendData, layer.blendMode as BlendMode, layer.opacity)
      ctx.putImageData(baseData, 0, 0)
    } else {
      ctx.save()
      ctx.globalCompositeOperation = blendModeToComposite(layer.blendMode)
      ctx.globalAlpha = layer.opacity
      const dx = (result.width - artboardWidth) / 2
      const dy = (result.height - artboardHeight) / 2
      ctx.drawImage(result, -dx, -dy)
      ctx.globalCompositeOperation = 'source-over'
      ctx.restore()
    }
  } else if (layer.mask && layer.maskType === 'alpha') {
    // Alpha / luminance mask: use the brightness of the mask layer as alpha
    const maskCanvas = acquireCanvas(artboardWidth, artboardHeight)
    const maskCtx = maskCanvas.getContext('2d')!
    maskCtx.clearRect(0, 0, artboardWidth, artboardHeight)
    renderLayerContent(maskCtx, layer.mask)

    // Render the actual layer content
    const contentCanvas = acquireCanvas(artboardWidth, artboardHeight)
    const contentCtx = contentCanvas.getContext('2d')!
    contentCtx.clearRect(0, 0, artboardWidth, artboardHeight)
    renderLayerContent(contentCtx, layer)

    // Apply luminance of mask as alpha to content
    const maskData = maskCtx.getImageData(0, 0, artboardWidth, artboardHeight)
    const contentData = contentCtx.getImageData(0, 0, artboardWidth, artboardHeight)
    const mPix = maskData.data
    const cPix = contentData.data
    for (let i = 0; i < mPix.length; i += 4) {
      // Luminance: 0.299*R + 0.587*G + 0.114*B
      const luminance = (0.299 * mPix[i]! + 0.587 * mPix[i + 1]! + 0.114 * mPix[i + 2]!) / 255
      // Multiply the mask alpha by the luminance for full control
      const maskAlpha = (mPix[i + 3]! / 255) * luminance
      cPix[i + 3] = Math.round(cPix[i + 3]! * maskAlpha)
    }
    contentCtx.putImageData(contentData, 0, 0)

    if (isCustomBlendMode(layer.blendMode as BlendMode)) {
      const blendData = contentCtx.getImageData(0, 0, artboardWidth, artboardHeight)
      const baseData = ctx.getImageData(0, 0, artboardWidth, artboardHeight)
      compositeImageData(baseData, blendData, layer.blendMode as BlendMode, layer.opacity)
      ctx.putImageData(baseData, 0, 0)
    } else {
      ctx.save()
      ctx.globalCompositeOperation = blendModeToComposite(layer.blendMode)
      ctx.globalAlpha = layer.opacity
      ctx.drawImage(contentCanvas, 0, 0)
      ctx.globalCompositeOperation = 'source-over'
      ctx.restore()
    }
    releaseCanvas(maskCanvas)
    releaseCanvas(contentCanvas)
  } else if (layer.mask && layer.mask.type === 'vector') {
    // Render with vector mask (clip path)
    ctx.save()
    ctx.globalCompositeOperation = blendModeToComposite(layer.blendMode)
    ctx.globalAlpha = layer.opacity

    const maskT = layer.mask.transform
    ctx.translate(maskT.x, maskT.y)
    ctx.scale(maskT.scaleX, maskT.scaleY)
    if (maskT.rotation) ctx.rotate((maskT.rotation * Math.PI) / 180)
    for (const path of layer.mask.paths) {
      ctx.clip(segmentsToPath2D(path.segments))
    }
    // Reset transform for the layer itself (mask transform was only for clipping)
    ctx.setTransform(1, 0, 0, 1, 0, 0)

    // We need to re-derive the context state — simpler to use temp canvas
    ctx.restore()
    // Fallback: render to temp with clip
    const temp = acquireCanvas(artboardWidth, artboardHeight)
    const tempCtx = temp.getContext('2d')!
    tempCtx.clearRect(0, 0, artboardWidth, artboardHeight)
    // Set up clip on temp
    tempCtx.save()
    tempCtx.translate(maskT.x, maskT.y)
    tempCtx.scale(maskT.scaleX, maskT.scaleY)
    if (maskT.rotation) tempCtx.rotate((maskT.rotation * Math.PI) / 180)
    for (const path of layer.mask.paths) {
      tempCtx.clip(segmentsToPath2D(path.segments))
    }
    tempCtx.restore()
    // Render layer content within clip
    renderLayerContent(tempCtx, layer)
    // Draw masked result
    if (isCustomBlendMode(layer.blendMode as BlendMode)) {
      const blendData = tempCtx.getImageData(0, 0, artboardWidth, artboardHeight)
      const baseData = ctx.getImageData(0, 0, artboardWidth, artboardHeight)
      compositeImageData(baseData, blendData, layer.blendMode as BlendMode, layer.opacity)
      ctx.putImageData(baseData, 0, 0)
    } else {
      ctx.save()
      ctx.globalCompositeOperation = blendModeToComposite(layer.blendMode)
      ctx.globalAlpha = layer.opacity
      ctx.drawImage(temp, 0, 0)
      ctx.globalCompositeOperation = 'source-over'
      ctx.restore()
    }
    releaseCanvas(temp)
  } else {
    renderLayer(ctx, layer, guide)
  }
}

// ─── Fill layer rendering ──────────────────────────────────────

function renderFillLayer(ctx: CanvasRenderingContext2D, layer: FillLayer) {
  const w = ctx.canvas.width
  const h = ctx.canvas.height
  ctx.save()
  if (layer.fillType === 'solid' && layer.color) {
    ctx.fillStyle = resolveColor(layer.color)
    ctx.fillRect(0, 0, w, h)
  } else if (layer.fillType === 'gradient' && layer.gradient) {
    const grad = layer.gradient
    if (grad.type === 'mesh' && grad.mesh) {
      renderMeshGradient(ctx, grad.mesh, { x: 0, y: 0, width: w, height: h })
    } else if (grad.type === 'box') {
      const boxCanvas = renderBoxGradient(ctx, grad, w, h)
      ctx.drawImage(boxCanvas, 0, 0)
    } else {
      const canvasGrad = createCanvasGradient(ctx, grad, w, h)
      if (canvasGrad) {
        ctx.fillStyle = canvasGrad
        ctx.fillRect(0, 0, w, h)
      }
    }
  } else if (layer.fillType === 'pattern' && layer.patternImageId) {
    renderPattern(ctx, layer)
  }
  ctx.restore()
}

// ─── Clone layer rendering ──────────────────────────────────────

function renderCloneLayer(ctx: CanvasRenderingContext2D, layer: CloneLayer) {
  const state = useEditorStore.getState()
  const artboard = state.document.artboards.find((a) => a.layers.some((l) => l.id === layer.id))
  if (!artboard) return
  function findInLayers(layers: Layer[], id: string): Layer | undefined {
    for (const l of layers) {
      if (l.id === id) return l
      if (l.type === 'group') {
        const found = findInLayers((l as GroupLayer).children, id)
        if (found) return found
      }
    }
    return undefined
  }
  const source = findInLayers(artboard.layers, layer.sourceLayerId)
  if (!source) return
  const MAX_CLONE_DEPTH = 8
  let depth = 0
  let check: Layer | undefined = source
  while (check && check.type === 'clone' && depth < MAX_CLONE_DEPTH) {
    check = findInLayers(artboard.layers, (check as CloneLayer).sourceLayerId)
    depth++
  }
  if (depth >= MAX_CLONE_DEPTH) return
  ctx.save()
  ctx.translate(layer.offsetX, layer.offsetY)
  renderLayer(ctx, source)
  ctx.restore()
}

// ─── Smart Object layer rendering ────────────────────────────────

function renderSmartObjectLayer(ctx: CanvasRenderingContext2D, layer: SmartObjectLayer) {
  if (!layer.embeddedData || !layer.embeddedData.data) return
  ctx.save()
  applyTransform(ctx, layer.transform, { width: layer.cachedWidth, height: layer.cachedHeight })
  ctx.drawImage(smartCanvas(layer), 0, 0)
  ctx.restore()
}

/** Render layer content without blend mode / opacity wrapper (for effects pipeline). */
function renderLayerContent(ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D, layer: Layer) {
  switch (layer.type) {
    case 'vector':
      renderVectorLayer(ctx as CanvasRenderingContext2D, layer)
      break
    case 'raster':
      renderRasterLayer(ctx as CanvasRenderingContext2D, layer)
      break
    case 'group':
      for (const child of layer.children) {
        if (child.visible) renderLayerContent(ctx, child)
      }
      break
    case 'text':
      renderTextLayer(ctx as CanvasRenderingContext2D, layer)
      break
    case 'symbol-instance':
      renderSymbolInstanceLayer(ctx as CanvasRenderingContext2D, layer)
      break
    case 'filter':
      // Filter layers don't render visible content — they modify the composite
      break
    case 'fill':
      renderFillLayer(ctx as CanvasRenderingContext2D, layer)
      break
    case 'clone':
      renderCloneLayer(ctx as CanvasRenderingContext2D, layer)
      break
    case 'smart-object':
      renderSmartObjectLayer(ctx as CanvasRenderingContext2D, layer)
      break
  }
}

// ─── Artboard rendering ──────────────────────────────────────

let checkerboardPattern: CanvasPattern | null = null
function getCheckerboardPattern(ctx: CanvasRenderingContext2D): CanvasPattern {
  if (checkerboardPattern) return checkerboardPattern
  const size = 8
  const off = new OffscreenCanvas(size * 2, size * 2)
  const oc = off.getContext('2d')!
  oc.fillStyle = '#ffffff'
  oc.fillRect(0, 0, size * 2, size * 2)
  oc.fillStyle = '#e0e0e0'
  oc.fillRect(0, 0, size, size)
  oc.fillRect(size, size, size, size)
  checkerboardPattern = ctx.createPattern(off, 'repeat')!
  return checkerboardPattern
}

/** Render a dot grid for spatial reference on infinite canvases. */
function renderDotGrid(
  ctx: CanvasRenderingContext2D,
  viewport: { zoom: number; panX: number; panY: number },
  screenW: number,
  screenH: number,
) {
  const spacing = 50 // document-space pixels between dots
  const dotRadius = 1.5 / viewport.zoom // constant screen size

  // Visible area in document space
  const docLeft = -viewport.panX / viewport.zoom
  const docTop = -viewport.panY / viewport.zoom
  const docRight = (screenW - viewport.panX) / viewport.zoom
  const docBottom = (screenH - viewport.panY) / viewport.zoom

  const startX = Math.floor(docLeft / spacing) * spacing
  const startY = Math.floor(docTop / spacing) * spacing

  ctx.save()
  ctx.fillStyle = 'rgba(255,255,255,0.15)'
  for (let x = startX; x <= docRight; x += spacing) {
    for (let y = startY; y <= docBottom; y += spacing) {
      ctx.beginPath()
      ctx.arc(x, y, dotRadius, 0, Math.PI * 2)
      ctx.fill()
    }
  }
  ctx.restore()
}

/** Render an infinite artboard — no chrome, no clipping. */
function renderInfiniteArtboard(ctx: CanvasRenderingContext2D, artboard: Artboard, selectedLayerIds: string[]) {
  const effectiveLayers = getEffectiveLayers(artboard)

  ctx.save()
  ctx.translate(artboard.x, artboard.y)

  // No clip — infinite canvas has no bounds

  // Check for adjustment/filter layers
  const hasAdjustments = effectiveLayers.some((l) => (l.type === 'adjustment' || l.type === 'filter') && l.visible)

  if (hasAdjustments) {
    // For adjustment layers on infinite canvas, use a large working area based on visible viewport
    const zoom = useEditorStore.getState().viewport.zoom
    const workW = Math.ceil(4000 / zoom)
    const workH = Math.ceil(4000 / zoom)
    const offscreen = new OffscreenCanvas(Math.min(workW, 8192), Math.min(workH, 8192))
    const offCtx = offscreen.getContext('2d')!

    for (const layer of effectiveLayers) {
      if (!layer.visible) continue
      if (layer.type === 'adjustment') {
        if (!applyAdjustmentToCanvas(offCtx, layer as AdjustmentLayer, offscreen.width, offscreen.height)) {
          const imageData = offCtx.getImageData(0, 0, offscreen.width, offscreen.height)
          applyAdjustment(imageData, layer as AdjustmentLayer)
          offCtx.putImageData(imageData, 0, 0)
        }
      } else {
        renderLayerWithEffects(offCtx as unknown as CanvasRenderingContext2D, layer, offscreen.width, offscreen.height)
      }
    }
    ctx.drawImage(offscreen, 0, 0)
  } else {
    // Use a large sentinel size for rendering (layers define their own bounds)
    const renderW = 100000
    const renderH = 100000
    for (const layer of effectiveLayers) {
      renderLayerWithEffects(ctx, layer, renderW, renderH)
    }
  }

  // Selection outlines
  ctx.globalAlpha = 1
  ctx.globalCompositeOperation = 'source-over'
  for (const layer of effectiveLayers) {
    if (!selectedLayerIds.includes(layer.id)) continue
    if (layer.type === 'vector') renderSelectionOutline(ctx, layer)
  }

  ctx.restore()
}

function renderArtboard(ctx: CanvasRenderingContext2D, artboard: Artboard, selectedLayerIds: string[], zoom: number) {
  // Branch to infinite renderer if applicable
  if (artboard.isInfinite) {
    renderInfiniteArtboard(ctx, artboard, selectedLayerIds)
    return
  }

  const effectiveW = getEffectiveWidth(artboard)
  const effectiveH = artboard.height
  const effectiveLayers = getEffectiveLayers(artboard)

  // Transparency checkerboard behind artboard
  ctx.save()
  ctx.fillStyle = getCheckerboardPattern(ctx)
  ctx.fillRect(artboard.x, artboard.y, effectiveW, effectiveH)
  ctx.restore()

  // Pass-through adjustments need the artboard pixels without the viewport's transparency checkerboard.
  const useStack = effectiveLayers.some((layer) => layer.type === 'group' || layer.clipToBelow || layer.mask)
  if (!useStack) {
    ctx.fillStyle = artboard.backgroundColor
    ctx.fillRect(artboard.x, artboard.y, effectiveW, effectiveH)
  }

  // Artboard border
  ctx.strokeStyle = '#555'
  ctx.lineWidth = 1
  ctx.strokeRect(artboard.x, artboard.y, effectiveW, effectiveH)

  // Artboard label (constant screen size regardless of zoom)
  ctx.save()
  const fontSize = 12 / zoom
  ctx.fillStyle = '#888'
  ctx.font = `${fontSize}px sans-serif`
  ctx.fillText(artboard.name, artboard.x, artboard.y - 6 / zoom)

  // Responsive width indicator when a breakpoint is active
  if (artboard.activeBreakpointId && artboard.breakpoints) {
    const activeBp = artboard.breakpoints.find((b) => b.id === artboard.activeBreakpointId)
    if (activeBp) {
      const indicatorFontSize = 10 / zoom
      ctx.font = `${indicatorFontSize}px sans-serif`
      const label = `${activeBp.name} \u2014 ${activeBp.width}px`
      const labelW = ctx.measureText(label).width
      const indicatorX = artboard.x + effectiveW / 2 - labelW / 2 - 4 / zoom
      const indicatorY = artboard.y - 22 / zoom
      const pillH = 14 / zoom
      const pillW = labelW + 8 / zoom
      ctx.fillStyle = 'rgba(74, 125, 255, 0.15)'
      ctx.beginPath()
      ctx.roundRect(indicatorX, indicatorY, pillW, pillH, 3 / zoom)
      ctx.fill()
      ctx.fillStyle = '#4a7dff'
      ctx.fillText(label, artboard.x + effectiveW / 2 - labelW / 2, artboard.y - 12 / zoom)
    }
  }
  ctx.restore()

  // 3D exploded view mode
  const { view3d } = useEditorStore.getState().viewport
  if (view3d.enabled) {
    renderArtboard3D(ctx, artboard, effectiveLayers, effectiveW, effectiveH, selectedLayerIds, view3d)
    return
  }

  // Check if any adjustment or filter layers present
  const hasAdjustments = effectiveLayers.some((l) => (l.type === 'adjustment' || l.type === 'filter') && l.visible)

  if (useStack) {
    const canvas = acquireCanvas(effectiveW, effectiveH)
    const target = canvas.getContext('2d')!
    target.clearRect(0, 0, effectiveW, effectiveH)
    target.fillStyle = artboard.backgroundColor
    target.fillRect(0, 0, effectiveW, effectiveH)
    compositeLayers(target, effectiveLayers, paintStackLayer)
    ctx.drawImage(canvas, artboard.x, artboard.y)
    releaseCanvas(canvas)
    ctx.save()
    ctx.translate(artboard.x, artboard.y)
    for (const layer of effectiveLayers) {
      if (layer.type === 'vector' && selectedLayerIds.includes(layer.id)) renderSelectionOutline(ctx, layer)
    }
    ctx.restore()
  } else if (hasAdjustments) {
    renderArtboardWithAdjustments(ctx, artboard, effectiveLayers, effectiveW, effectiveH, selectedLayerIds)
  } else {
    renderArtboardDirect(ctx, artboard, effectiveLayers, effectiveW, effectiveH, selectedLayerIds)
  }
}

// ─── Filter layer application ─────────────────────────────────

/** Determine whether FilterParams represent an adjustment-type filter (pixel-level color math). */

// ─── 3D exploded view rendering ──────────────────────────────

/** Project a 3D point through rotation + perspective to 2D. */
function project3D(
  px: number,
  py: number,
  pz: number,
  cx: number,
  cy: number,
  rxRad: number,
  ryRad: number,
  focal: number,
): { x: number; y: number } {
  // Translate relative to center
  let x = px - cx
  let y = py - cy
  let z = pz

  // Rotate around Y axis
  const cosY = Math.cos(ryRad)
  const sinY = Math.sin(ryRad)
  const x2 = x * cosY + z * sinY
  const z2 = -x * sinY + z * cosY
  x = x2
  z = z2

  // Rotate around X axis
  const cosX = Math.cos(rxRad)
  const sinX = Math.sin(rxRad)
  const y2 = y * cosX - z * sinX
  const z3 = y * sinX + z * cosX
  y = y2
  z = z3

  // Perspective
  const scale = focal / (focal + z)
  return { x: cx + x * scale, y: cy + y * scale }
}

function renderArtboard3D(
  ctx: CanvasRenderingContext2D,
  artboard: Artboard,
  layers: Layer[],
  width: number,
  height: number,
  selectedLayerIds: string[],
  view3d: { rotX: number; rotY: number; spacing: number },
) {
  const rxRad = (view3d.rotX * Math.PI) / 180
  const ryRad = (view3d.rotY * Math.PI) / 180
  const focal = Math.max(width, height) * 2
  const cx = width / 2
  const cy = height / 2

  // Flatten layers for z-indexing
  const flatList: { layer: Layer; index: number }[] = []
  const addLayers = (ls: Layer[]) => {
    for (const l of ls) {
      if (!l.visible) continue
      if (l.type === 'group') {
        flatList.push({ layer: l, index: flatList.length })
        addLayers((l as GroupLayer).children)
      } else {
        flatList.push({ layer: l, index: flatList.length })
      }
    }
  }
  addLayers(layers)

  // Compute projected Z for each layer (for painter's algorithm)
  const total = flatList.length
  const layersWithZ = flatList.map(({ layer, index }) => {
    const z = (total - 1 - index) * view3d.spacing
    // Project center to get depth for sorting
    // Compute the projected Z for sorting (deeper layers first)
    const projZ = z * Math.cos(ryRad) * Math.cos(rxRad)
    return { layer, z, projZ }
  })

  // Sort back-to-front (largest projZ first = furthest away)
  layersWithZ.sort((a, b) => b.projZ - a.projZ)

  ctx.save()
  ctx.translate(artboard.x, artboard.y)

  for (const { layer, z } of layersWithZ) {
    const isSelected = selectedLayerIds.includes(layer.id)
    const isGroup = layer.type === 'group'

    // Project 3 corners to derive affine transform
    const o = project3D(0, 0, z, cx, cy, rxRad, ryRad, focal)
    const ex = project3D(width, 0, z, cx, cy, rxRad, ryRad, focal)
    const ey = project3D(0, height, z, cx, cy, rxRad, ryRad, focal)

    // Affine transform coefficients: maps (0..width, 0..height) → projected quad
    const a = (ex.x - o.x) / width
    const b = (ex.y - o.y) / width
    const c = (ey.x - o.x) / height
    const d = (ey.y - o.y) / height

    ctx.save()
    ctx.transform(a, b, c, d, o.x, o.y)

    if (isGroup) {
      // Groups: render as thin outline frame
      ctx.strokeStyle = 'rgba(255,255,255,0.15)'
      ctx.lineWidth = 1
      ctx.setLineDash([4, 4])
      ctx.strokeRect(0, 0, width, height)
      ctx.setLineDash([])
      // Label
      ctx.fillStyle = 'rgba(255,255,255,0.4)'
      ctx.font = '10px sans-serif'
      ctx.fillText(layer.name, 4, 14)
    } else {
      // Render layer content to an offscreen canvas
      const off = new OffscreenCanvas(width, height)
      const offCtx = off.getContext('2d')!
      renderLayerContent(offCtx, layer)

      // Draw semi-transparent background plane so layers are visible
      ctx.globalAlpha = 0.03
      ctx.fillStyle = '#fff'
      ctx.fillRect(0, 0, width, height)

      // Draw the actual layer content
      ctx.globalAlpha = layer.opacity
      ctx.drawImage(off, 0, 0)
    }

    // Selection highlight
    if (isSelected) {
      ctx.globalAlpha = 1
      ctx.strokeStyle = 'var(--accent, #4a7dff)'
      ctx.lineWidth = 2
      ctx.strokeRect(0, 0, width, height)
    }

    // Thin edge wireframe
    ctx.globalAlpha = 0.15
    ctx.strokeStyle = '#fff'
    ctx.lineWidth = 0.5
    ctx.strokeRect(0, 0, width, height)

    ctx.restore()
  }

  ctx.restore()
}

function renderArtboardDirect(
  ctx: CanvasRenderingContext2D,
  artboard: Artboard,
  layers: Layer[],
  width: number,
  height: number,
  selectedLayerIds: string[],
) {
  ctx.save()
  ctx.translate(artboard.x, artboard.y)
  ctx.beginPath()
  ctx.rect(0, 0, width, height)
  ctx.clip()

  for (const layer of layers) {
    renderLayerWithEffects(ctx, layer, width, height)
  }

  ctx.globalAlpha = 1
  ctx.globalCompositeOperation = 'source-over'

  for (const layer of layers) {
    if (!selectedLayerIds.includes(layer.id)) continue
    if (layer.type === 'vector') renderSelectionOutline(ctx, layer)
  }

  ctx.restore()
}

// Cache for the pre-filter layer composite. When only filter/adjustment params
// change (e.g. slider drags), the layers below are unchanged and we can skip
// re-rendering them — just re-apply the filters on the cached bitmap.
const preFilterCache = new Map<
  string,
  {
    width: number
    height: number
    bgColor: string
    // References to the content layers that were composited into the cache.
    // If any reference changes, the cache is stale.
    contentLayers: Layer[]
    bitmap: ImageBitmap
  }
>()

function renderArtboardWithAdjustments(
  ctx: CanvasRenderingContext2D,
  artboard: Artboard,
  layers: Layer[],
  width: number,
  height: number,
  selectedLayerIds: string[],
) {
  // Split layers into content (rendered) and filter/adjustment (applied to pixels).
  // Content layers are everything that isn't a filter or adjustment.
  const contentLayers: Layer[] = []
  const isFilterOrAdj = (l: Layer) => l.type === 'adjustment' || l.type === 'filter'

  // We need to preserve order, so track the first filter index to know
  // which content layers come before any filters (and thus can be cached).
  let firstFilterIdx = -1
  for (let i = 0; i < layers.length; i++) {
    if (layers[i]!.visible && isFilterOrAdj(layers[i]!)) {
      firstFilterIdx = i
      break
    }
    if (layers[i]!.visible) contentLayers.push(layers[i]!)
  }

  // Try to reuse cached pre-filter composite
  const cached = preFilterCache.get(artboard.id)
  const cacheValid =
    cached &&
    cached.width === width &&
    cached.height === height &&
    cached.bgColor === artboard.backgroundColor &&
    cached.contentLayers.length === contentLayers.length &&
    cached.contentLayers.every((l, i) => l === contentLayers[i])

  const offscreen = acquireCanvas(width, height)
  const offCtx = offscreen.getContext('2d')!
  offCtx.clearRect(0, 0, width, height)

  if (cacheValid) {
    // Fast path: draw cached pre-filter bitmap, then only apply filters
    offCtx.drawImage(cached.bitmap, 0, 0)
  } else {
    // Slow path: render all content layers up to the first filter
    offCtx.fillStyle = artboard.backgroundColor
    offCtx.fillRect(0, 0, width, height)

    for (const layer of contentLayers) {
      renderLayerWithEffects(offCtx as unknown as CanvasRenderingContext2D, layer, width, height)
    }

    // Cache the pre-filter composite for future frames
    const bitmap = offscreen.transferToImageBitmap()
    preFilterCache.set(artboard.id, {
      width,
      height,
      bgColor: artboard.backgroundColor,
      contentLayers: [...contentLayers],
      bitmap,
    })
    // transferToImageBitmap clears the canvas, so draw the bitmap back
    offCtx.drawImage(bitmap, 0, 0)
  }

  // Now apply all layers from firstFilterIdx onward (filters, adjustments,
  // and any content layers interleaved after the first filter)
  if (firstFilterIdx >= 0) {
    for (let i = firstFilterIdx; i < layers.length; i++) {
      const layer = layers[i]!
      if (!layer.visible) continue

      if (layer.type === 'adjustment') {
        if (!applyAdjustmentToCanvas(offCtx, layer as AdjustmentLayer, width, height)) {
          const imageData = offCtx.getImageData(0, 0, width, height)
          applyAdjustment(imageData, layer as AdjustmentLayer)
          offCtx.putImageData(imageData, 0, 0)
        }
      } else if (layer.type === 'filter') {
        applyFilterLayerToCanvas(offCtx, layer as FilterLayer, width, height)
      } else {
        renderLayerWithEffects(offCtx as unknown as CanvasRenderingContext2D, layer, width, height)
      }
    }
  }

  // Draw the composited result onto the main canvas
  ctx.drawImage(offscreen, artboard.x, artboard.y)
  releaseCanvas(offscreen)

  // Selection outlines on main canvas (not affected by adjustments)
  ctx.save()
  ctx.translate(artboard.x, artboard.y)
  ctx.beginPath()
  ctx.rect(0, 0, width, height)
  ctx.clip()

  for (const layer of layers) {
    if (!selectedLayerIds.includes(layer.id)) continue
    if (layer.type === 'vector') renderSelectionOutline(ctx, layer)
  }

  ctx.restore()
}

// ─── Selection outline ────────────────────────────────────────

function renderSelectionOutline(ctx: CanvasRenderingContext2D, layer: VectorLayer) {
  ctx.save()
  const t = layer.transform
  ctx.translate(t.x, t.y)
  ctx.scale(t.scaleX, t.scaleY)
  if (t.rotation) ctx.rotate((t.rotation * Math.PI) / 180)

  const zoom = useEditorStore.getState().viewport.zoom
  ctx.strokeStyle = '#4a7dff'
  ctx.lineWidth = 1.5 / zoom
  ctx.setLineDash([])

  for (const path of layer.paths) {
    const path2d = segmentsToPath2D(path.segments)
    ctx.stroke(path2d)
  }

  const pointRadius = 3.5 / zoom
  for (const path of layer.paths) {
    for (const seg of path.segments) {
      if (seg.type !== 'close' && 'x' in seg) {
        ctx.fillStyle = '#fff'
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = 1.5 / zoom
        ctx.beginPath()
        ctx.arc(seg.x, seg.y, pointRadius, 0, Math.PI * 2)
        ctx.fill()
        ctx.stroke()
      }
    }
  }

  ctx.restore()
}

// ─── Auto-layout group overlay ────────────────────────────────

function renderAutoLayoutOverlay(
  ctx: CanvasRenderingContext2D,
  artboard: Artboard,
  selectedLayerIds: string[],
  zoom: number,
) {
  for (const layer of artboard.layers) {
    if (!selectedLayerIds.includes(layer.id)) continue
    if (layer.type !== 'group') continue
    const group = layer as GroupLayer
    if (!group.autoLayout) continue

    const bbox = getLayerBBox(group, artboard)
    if (bbox.minX === Infinity) continue

    const config = group.autoLayout
    const lineWidth = 1 / zoom

    ctx.save()

    // Outer dashed outline (auto-layout indicator)
    ctx.strokeStyle = '#ff8800'
    ctx.lineWidth = lineWidth
    ctx.setLineDash([4 / zoom, 3 / zoom])
    ctx.strokeRect(bbox.minX, bbox.minY, bbox.maxX - bbox.minX, bbox.maxY - bbox.minY)
    ctx.setLineDash([])

    // Direction indicator arrow
    const cx = (bbox.minX + bbox.maxX) / 2
    const cy = (bbox.minY + bbox.maxY) / 2
    const arrowLen = 12 / zoom
    ctx.strokeStyle = 'rgba(255, 136, 0, 0.6)'
    ctx.lineWidth = 1.5 / zoom
    ctx.beginPath()
    if (config.direction === 'horizontal') {
      ctx.moveTo(cx - arrowLen, cy)
      ctx.lineTo(cx + arrowLen, cy)
      ctx.moveTo(cx + arrowLen - 3 / zoom, cy - 3 / zoom)
      ctx.lineTo(cx + arrowLen, cy)
      ctx.lineTo(cx + arrowLen - 3 / zoom, cy + 3 / zoom)
    } else {
      ctx.moveTo(cx, cy - arrowLen)
      ctx.lineTo(cx, cy + arrowLen)
      ctx.moveTo(cx - 3 / zoom, cy + arrowLen - 3 / zoom)
      ctx.lineTo(cx, cy + arrowLen)
      ctx.lineTo(cx + 3 / zoom, cy + arrowLen - 3 / zoom)
    }
    ctx.stroke()

    // Padding area (subtle inner rectangle)
    const padLeft = config.paddingLeft
    const padTop = config.paddingTop
    const padRight = config.paddingRight
    const padBottom = config.paddingBottom
    const innerX = bbox.minX + padLeft
    const innerY = bbox.minY + padTop
    const innerW = bbox.maxX - bbox.minX - padLeft - padRight
    const innerH = bbox.maxY - bbox.minY - padTop - padBottom
    if (innerW > 0 && innerH > 0) {
      ctx.strokeStyle = 'rgba(255, 136, 0, 0.25)'
      ctx.lineWidth = 0.5 / zoom
      ctx.setLineDash([2 / zoom, 2 / zoom])
      ctx.strokeRect(innerX, innerY, innerW, innerH)
      ctx.setLineDash([])
    }

    // "Auto" label
    ctx.save()
    const labelX = bbox.minX
    const labelY = bbox.minY - 4 / zoom
    ctx.translate(labelX, labelY)
    ctx.scale(1 / zoom, 1 / zoom)
    ctx.fillStyle = '#ff8800'
    ctx.font = '9px sans-serif'
    ctx.fillText(`Auto ${config.direction === 'horizontal' ? 'H' : 'V'} | gap:${config.gap}`, 0, 0)
    ctx.restore()

    ctx.restore()
  }
}

// ─── Handle proximity scaling ─────────────────────────────────

/** Returns a 0.5–1.0 factor: 1.0 when the cursor is on top of the handle,
 *  tapering to 0.5 beyond ~60 screen-pixels away. */
function proximityScale(cursorX: number, cursorY: number, handleX: number, handleY: number, zoom: number): number {
  const dx = (cursorX - handleX) * zoom
  const dy = (cursorY - handleY) * zoom
  const screenDist = Math.sqrt(dx * dx + dy * dy)
  const t = Math.min(1, screenDist / 60)
  return 1 - t * 0.5 // 1.0 → 0.5
}

// ─── Transform handles ────────────────────────────────────────

function renderTransformHandles(
  ctx: CanvasRenderingContext2D,
  doc: { artboards: Artboard[] },
  selectedLayerIds: string[],
  zoom: number,
  touchMode = false,
  cursorX = 0,
  cursorY = 0,
) {
  // Collect bboxes by artboard so multi-select draws ONE combined bbox per artboard.
  const groups = new Map<string, { artboard: Artboard; bbox: BBox }>()
  function visit(layers: Layer[], artboard: Artboard) {
    for (const layer of layers) {
      if (selectedLayerIds.includes(layer.id)) {
        const bbox = getLayerBBox(layer, artboard)
        if (bbox.minX !== Infinity) {
          const g = groups.get(artboard.id)
          if (!g) groups.set(artboard.id, { artboard, bbox: { ...bbox } })
          else {
            if (bbox.minX < g.bbox.minX) g.bbox.minX = bbox.minX
            if (bbox.minY < g.bbox.minY) g.bbox.minY = bbox.minY
            if (bbox.maxX > g.bbox.maxX) g.bbox.maxX = bbox.maxX
            if (bbox.maxY > g.bbox.maxY) g.bbox.maxY = bbox.maxY
          }
        }
      }
      if (layer.type === 'group') visit(layer.children, artboard)
    }
  }
  for (const artboard of doc.artboards) visit(artboard.layers, artboard)

  for (const { bbox } of groups.values()) {
    {
      const baseSize = (touchMode ? 14 : 6) / zoom
      const lineWidth = 1 / zoom

      // Dashed bbox
      ctx.strokeStyle = '#4a7dff'
      ctx.lineWidth = lineWidth
      ctx.setLineDash([4 / zoom, 3 / zoom])
      ctx.strokeRect(bbox.minX, bbox.minY, bbox.maxX - bbox.minX, bbox.maxY - bbox.minY)
      ctx.setLineDash([])

      const handles = getHandlePositions(bbox, zoom)

      // Rotation handle stem
      ctx.strokeStyle = '#4a7dff'
      ctx.lineWidth = lineWidth
      ctx.beginPath()
      ctx.moveTo(handles.n.x, handles.n.y)
      ctx.lineTo(handles.rotation.x, handles.rotation.y)
      ctx.stroke()

      // Rotation handle (circle)
      const rotSize = touchMode
        ? baseSize
        : baseSize * proximityScale(cursorX, cursorY, handles.rotation.x, handles.rotation.y, zoom)
      ctx.fillStyle = '#fff'
      ctx.strokeStyle = '#4a7dff'
      ctx.lineWidth = lineWidth
      ctx.beginPath()
      ctx.arc(handles.rotation.x, handles.rotation.y, rotSize * 0.6, 0, Math.PI * 2)
      ctx.fill()
      ctx.stroke()

      // 8 resize handles (squares)
      const resizeHandles: (keyof typeof handles)[] = ['nw', 'n', 'ne', 'w', 'e', 'sw', 's', 'se']
      for (const key of resizeHandles) {
        const h = handles[key]
        const hs = touchMode ? baseSize : baseSize * proximityScale(cursorX, cursorY, h.x, h.y, zoom)
        ctx.fillStyle = '#fff'
        ctx.strokeStyle = '#4a7dff'
        ctx.lineWidth = lineWidth
        ctx.fillRect(h.x - hs / 2, h.y - hs / 2, hs, hs)
        ctx.strokeRect(h.x - hs / 2, h.y - hs / 2, hs, hs)
      }
    }
  }
}

// ─── Pen preview ──────────────────────────────────────────────

function renderPenPreview(ctx: CanvasRenderingContext2D) {
  const pen = getPenState()
  const preview = getPenPreviewState()
  if (!pen.isDrawing || pen.currentPath.length === 0) return

  const artboard = useEditorStore.getState().document.artboards.find((a) => a.id === pen.artboardId)
  if (!artboard) return

  const zoom = useEditorStore.getState().viewport.zoom

  ctx.save()
  ctx.translate(artboard.x, artboard.y)

  const pointRadius = 4 / zoom
  const lineWidth = 1 / zoom

  // Draw the actual path strokes between placed nodes (always fresh from penState)
  if (pen.currentPath.length >= 2) {
    ctx.strokeStyle = '#4a9eff'
    ctx.lineWidth = 2 / zoom
    ctx.setLineDash([])
    ctx.beginPath()
    for (const seg of pen.currentPath) {
      if (seg.type === 'move') {
        ctx.moveTo(seg.x, seg.y)
      } else if (seg.type === 'line') {
        ctx.lineTo(seg.x, seg.y)
      } else if (seg.type === 'cubic') {
        ctx.bezierCurveTo(seg.cp1x, seg.cp1y, seg.cp2x, seg.cp2y, seg.x, seg.y)
      } else if (seg.type === 'close') {
        ctx.closePath()
      }
    }
    ctx.stroke()
  }

  // Draw anchor points for all placed segments
  for (const seg of pen.currentPath) {
    if (seg.type !== 'close' && 'x' in seg) {
      ctx.fillStyle = '#4a9eff'
      ctx.beginPath()
      ctx.arc(seg.x, seg.y, pointRadius, 0, Math.PI * 2)
      ctx.fill()

      if (seg.type === 'cubic') {
        drawHandle(ctx, seg.x, seg.y, seg.cp2x, seg.cp2y, pointRadius)
      }
    }
  }

  // ── Live bezier preview during drag ──
  if (preview.isDragging && preview.dragHandle && preview.lastPoint) {
    const lp = preview.lastPoint
    const dh = preview.dragHandle

    // Mirror handle: symmetric reflection of dragHandle about lastPoint
    const mirrorHandle = {
      x: 2 * lp.x - dh.x,
      y: 2 * lp.y - dh.y,
    }

    // Draw handle lines (dashed, from anchor to both handles)
    ctx.strokeStyle = 'rgba(255, 255, 255, 0.5)'
    ctx.lineWidth = lineWidth
    ctx.setLineDash([4 / zoom, 3 / zoom])

    // Line from anchor to drag handle (outgoing direction)
    ctx.beginPath()
    ctx.moveTo(lp.x, lp.y)
    ctx.lineTo(dh.x, dh.y)
    ctx.stroke()

    // Line from anchor to mirror handle (incoming direction)
    ctx.beginPath()
    ctx.moveTo(lp.x, lp.y)
    ctx.lineTo(mirrorHandle.x, mirrorHandle.y)
    ctx.stroke()

    ctx.setLineDash([])

    // Draw handle circles (hollow, white fill with dark border)
    const handleRadius = pointRadius * 0.7
    for (const hp of [dh, mirrorHandle]) {
      ctx.fillStyle = '#fff'
      ctx.strokeStyle = '#333'
      ctx.lineWidth = lineWidth
      ctx.beginPath()
      ctx.arc(hp.x, hp.y, handleRadius, 0, Math.PI * 2)
      ctx.fill()
      ctx.stroke()
    }
  }

  // ── Hover preview (line or curve from lastPoint to mouse position) ──
  if (!preview.isDragging && preview.previewPoint && preview.lastPoint) {
    const lp = preview.lastPoint
    const pp = preview.previewPoint

    ctx.strokeStyle = 'rgba(74, 158, 255, 0.6)' // #4a9eff at 60%
    ctx.lineWidth = lineWidth
    ctx.setLineDash([6 / zoom, 4 / zoom])

    ctx.beginPath()
    ctx.moveTo(lp.x, lp.y)

    if (preview.lastHandle) {
      // Previous point had a handle — draw cubic preview
      // cp1 = the outgoing handle (the drag direction itself)
      ctx.bezierCurveTo(preview.lastHandle.x, preview.lastHandle.y, pp.x, pp.y, pp.x, pp.y)
    } else {
      // No previous handle — straight line preview
      ctx.lineTo(pp.x, pp.y)
    }

    ctx.stroke()
    ctx.setLineDash([])
  }

  ctx.restore()
}

function drawHandle(ctx: CanvasRenderingContext2D, px: number, py: number, hx: number, hy: number, radius: number) {
  ctx.strokeStyle = '#4a7dff88'
  ctx.lineWidth = 1 / useEditorStore.getState().viewport.zoom
  ctx.beginPath()
  ctx.moveTo(px, py)
  ctx.lineTo(hx, hy)
  ctx.stroke()

  ctx.fillStyle = '#fff'
  ctx.strokeStyle = '#4a7dff'
  ctx.beginPath()
  ctx.arc(hx, hy, radius * 0.7, 0, Math.PI * 2)
  ctx.fill()
  ctx.stroke()
}

// ─── Node tool overlay ───────────────────────────────────────

function renderNodeToolOverlay(
  ctx: CanvasRenderingContext2D,
  doc: { artboards: Artboard[] },
  selectedLayerId: string,
  zoom: number,
) {
  const nodeState = getNodeState()
  const cursorDoc = getNodeCursorPos()
  const isTouchDevice = useEditorStore.getState().touchMode

  // Proximity constants (in screen pixels)
  const BASE_ANCHOR = 2.5 // minimum anchor half-size
  const MAX_ANCHOR = 5.0 // maximum anchor half-size
  const BASE_HANDLE = 2.0
  const MAX_HANDLE = 3.5
  const PROXIMITY_RADIUS = 80 // screen-px radius for full influence

  for (const artboard of doc.artboards) {
    const layer = artboard.layers.find((l) => l.id === selectedLayerId)
    if (!layer || layer.type !== 'vector') continue

    ctx.save()
    ctx.translate(artboard.x + layer.transform.x, artboard.y + layer.transform.y)
    ctx.scale(layer.transform.scaleX, layer.transform.scaleY)
    if (layer.transform.rotation) ctx.rotate((layer.transform.rotation * Math.PI) / 180)

    const lineWidth = 1 / zoom

    // Compute local cursor position for proximity testing
    let localCursorX = 0
    let localCursorY = 0
    let hasCursor = false
    if (cursorDoc && !isTouchDevice) {
      localCursorX = cursorDoc.x - artboard.x - layer.transform.x
      localCursorY = cursorDoc.y - artboard.y - layer.transform.y
      hasCursor = true
    }

    /** Cubic ease-in-out: 0→0, 0.5→0.5, 1→1 */
    function easeInOut(t: number): number {
      return t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2
    }

    /** Compute proximity scale factor (0 = far, 1 = close) for a local-space point */
    function proximityFactor(lx: number, ly: number): number {
      if (isTouchDevice || !hasCursor) return 1
      const screenDist = Math.sqrt((lx - localCursorX) ** 2 + (ly - localCursorY) ** 2) * zoom
      if (screenDist >= PROXIMITY_RADIUS) return 0
      return easeInOut(1 - screenDist / PROXIMITY_RADIUS)
    }

    for (const path of layer.paths) {
      // Draw the path outline
      const path2d = segmentsToPath2D(path.segments)
      ctx.strokeStyle = '#4a7dff'
      ctx.lineWidth = lineWidth
      ctx.stroke(path2d)

      for (let i = 0; i < path.segments.length; i++) {
        const seg = path.segments[i]!
        if (seg.type === 'close') continue
        if (!('x' in seg)) continue

        const key = `${path.id}:${i}`
        const isSelected = nodeState.selectedNodes.has(key)

        const pf = proximityFactor(seg.x, seg.y)
        const anchorSize = (BASE_ANCHOR + (MAX_ANCHOR - BASE_ANCHOR) * pf) / zoom
        const handleRadius = (BASE_HANDLE + (MAX_HANDLE - BASE_HANDLE) * pf) / zoom

        // Draw control handles for selected nodes
        if (isSelected) {
          if (seg.type === 'cubic') {
            // cp2 handle line + circle
            ctx.strokeStyle = '#4a7dff88'
            ctx.lineWidth = lineWidth
            ctx.beginPath()
            ctx.moveTo(seg.x, seg.y)
            ctx.lineTo(seg.cp2x, seg.cp2y)
            ctx.stroke()

            ctx.fillStyle = '#fff'
            ctx.strokeStyle = '#4a7dff'
            ctx.lineWidth = lineWidth
            ctx.beginPath()
            ctx.arc(seg.cp2x, seg.cp2y, handleRadius, 0, Math.PI * 2)
            ctx.fill()
            ctx.stroke()

            // cp1 handle
            let prevX = 0,
              prevY = 0
            for (let j = i - 1; j >= 0; j--) {
              const prev = path.segments[j]!
              if (prev.type !== 'close') {
                prevX = prev.x
                prevY = prev.y
                break
              }
            }
            ctx.strokeStyle = '#4a7dff88'
            ctx.beginPath()
            ctx.moveTo(prevX, prevY)
            ctx.lineTo(seg.cp1x, seg.cp1y)
            ctx.stroke()

            ctx.fillStyle = '#fff'
            ctx.strokeStyle = '#4a7dff'
            ctx.beginPath()
            ctx.arc(seg.cp1x, seg.cp1y, handleRadius, 0, Math.PI * 2)
            ctx.fill()
            ctx.stroke()
          } else if (seg.type === 'quadratic') {
            ctx.strokeStyle = '#4a7dff88'
            ctx.lineWidth = lineWidth
            ctx.beginPath()
            ctx.moveTo(seg.x, seg.y)
            ctx.lineTo(seg.cpx, seg.cpy)
            ctx.stroke()

            ctx.fillStyle = '#fff'
            ctx.strokeStyle = '#4a7dff'
            ctx.beginPath()
            ctx.arc(seg.cpx, seg.cpy, handleRadius, 0, Math.PI * 2)
            ctx.fill()
            ctx.stroke()
          }
        }

        // Draw anchor point (square for anchors)
        ctx.fillStyle = isSelected ? '#4a7dff' : '#fff'
        ctx.strokeStyle = isSelected ? '#fff' : '#4a7dff'
        ctx.lineWidth = lineWidth
        ctx.fillRect(seg.x - anchorSize, seg.y - anchorSize, anchorSize * 2, anchorSize * 2)
        ctx.strokeRect(seg.x - anchorSize, seg.y - anchorSize, anchorSize * 2, anchorSize * 2)
      }
    }

    ctx.restore()
  }
}

// ─── Prototype flow overlay ──────────────────────────────────────

/** Collect all layers with interactions across all artboards */
function collectAllInteractiveLayers(
  doc: DesignDocument,
): Array<{ artboard: Artboard; layer: Layer; interactions: Interaction[] }> {
  const result: Array<{ artboard: Artboard; layer: Layer; interactions: Interaction[] }> = []
  for (const artboard of doc.artboards) {
    collectLayersRecursive(artboard, artboard.layers, result)
  }
  return result
}

function collectLayersRecursive(
  artboard: Artboard,
  layers: Layer[],
  result: Array<{ artboard: Artboard; layer: Layer; interactions: Interaction[] }>,
) {
  for (const layer of layers) {
    if (layer.interactions && layer.interactions.length > 0) {
      result.push({ artboard, layer, interactions: layer.interactions })
    }
    if (layer.type === 'group') {
      collectLayersRecursive(artboard, (layer as GroupLayer).children, result)
    }
  }
}

/** Render prototype flow overlay: arrows from interactive layers to target artboards */
function renderPrototypeFlowOverlay(ctx: CanvasRenderingContext2D, doc: DesignDocument, zoom: number) {
  const interactiveLayers = collectAllInteractiveLayers(doc)
  if (interactiveLayers.length === 0) return

  ctx.save()

  // Draw interaction indicators on layers
  for (const { artboard, layer, interactions } of interactiveLayers) {
    const bbox = getLayerBBox(layer, artboard)
    if (bbox.minX === Infinity) continue

    const cx = (bbox.minX + bbox.maxX) / 2
    const cy = (bbox.minY + bbox.maxY) / 2

    // Draw interaction trigger icon (blue lightning bolt)
    const iconSize = 12 / zoom
    ctx.save()
    ctx.translate(bbox.maxX - iconSize * 0.5, bbox.minY - iconSize * 0.5)
    ctx.scale(1 / zoom, 1 / zoom)

    // Blue circle background
    ctx.beginPath()
    ctx.arc(0, 0, 8, 0, Math.PI * 2)
    ctx.fillStyle = '#4a7dff'
    ctx.fill()

    // Lightning bolt
    ctx.fillStyle = '#fff'
    ctx.font = 'bold 10px sans-serif'
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillText('\u26A1', 0, 0)
    ctx.restore()

    // Draw blue outline around the interactive layer
    ctx.save()
    ctx.strokeStyle = '#4a7dff'
    ctx.lineWidth = 2 / zoom
    ctx.setLineDash([4 / zoom, 3 / zoom])
    ctx.strokeRect(bbox.minX, bbox.minY, bbox.maxX - bbox.minX, bbox.maxY - bbox.minY)
    ctx.setLineDash([])
    ctx.restore()

    // Draw arrows to target artboards
    for (const ix of interactions) {
      let targetArtboardId: string | null = null
      if (ix.action.type === 'navigate') {
        targetArtboardId = ix.action.targetArtboardId
      } else if (ix.action.type === 'overlay') {
        targetArtboardId = ix.action.targetArtboardId
      }

      if (!targetArtboardId) continue

      const targetArtboard = doc.artboards.find((a) => a.id === targetArtboardId)
      if (!targetArtboard) continue

      // Target center
      const tx = targetArtboard.x + targetArtboard.width / 2
      const ty = targetArtboard.y + targetArtboard.height / 2

      // Arrow from layer center to target artboard center
      const startX = cx
      const startY = cy

      // Calculate arrow end (stop a bit before the target center)
      const dx = tx - startX
      const dy = ty - startY
      const dist = Math.sqrt(dx * dx + dy * dy)
      if (dist < 10) continue

      const endX = tx - (dx / dist) * 30
      const endY = ty - (dy / dist) * 30

      // Draw curved arrow
      ctx.save()
      ctx.strokeStyle = '#4a7dff'
      ctx.lineWidth = 2 / zoom
      ctx.globalAlpha = 0.7

      // Bezier control point offset for a slight curve
      const midX = (startX + endX) / 2
      const midY = (startY + endY) / 2
      const perpX = -(dy / dist) * 40
      const perpY = (dx / dist) * 40
      const cpX = midX + perpX
      const cpY = midY + perpY

      ctx.beginPath()
      ctx.moveTo(startX, startY)
      ctx.quadraticCurveTo(cpX, cpY, endX, endY)
      ctx.stroke()

      // Arrowhead
      const angle = Math.atan2(endY - cpY, endX - cpX)
      const arrowLen = 8 / zoom
      ctx.beginPath()
      ctx.moveTo(endX, endY)
      ctx.lineTo(endX - arrowLen * Math.cos(angle - 0.4), endY - arrowLen * Math.sin(angle - 0.4))
      ctx.lineTo(endX - arrowLen * Math.cos(angle + 0.4), endY - arrowLen * Math.sin(angle + 0.4))
      ctx.closePath()
      ctx.fillStyle = '#4a7dff'
      ctx.fill()

      ctx.restore()
    }
  }

  // Highlight flow starting artboards
  for (const artboard of doc.artboards) {
    if (artboard.flowStarting) {
      ctx.save()
      ctx.strokeStyle = '#00cc88'
      ctx.lineWidth = 3 / zoom
      ctx.setLineDash([8 / zoom, 4 / zoom])
      ctx.strokeRect(
        artboard.x - 2 / zoom,
        artboard.y - 2 / zoom,
        artboard.width + 4 / zoom,
        artboard.height + 4 / zoom,
      )
      ctx.setLineDash([])

      // "Start" label
      ctx.translate(artboard.x, artboard.y - 14 / zoom)
      ctx.scale(1 / zoom, 1 / zoom)
      ctx.fillStyle = '#00cc88'
      ctx.font = 'bold 11px sans-serif'
      ctx.fillText('\u25B6 Flow Start', 0, 0)
      ctx.restore()
    }
  }

  ctx.restore()
}
