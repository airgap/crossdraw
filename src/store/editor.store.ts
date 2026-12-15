import { translateLabel } from '@/i18n'
import { cancelPaintFill, isFilling } from '@/tools/paint-fill'
import { selectPaintArea } from '@/tools/paint-region'
import { createSmartObject, rasterizeToRasterLayer, updateSmartObject, imageDataToBase64 } from '@/layers/smart-object'
import { endSmudgeStroke, isSmudgeDrawing } from '@/tools/smudge'
import { endMixerStroke, isMixerDrawing } from '@/tools/mixer-brush'
import { defaultSelectiveColorParams } from '@/filters/selective-color'
import { useHistoryBrush } from '@/tools/history-brush'
import { detachedInstance } from '@/tools/symbols'
import { applyConstraints } from '@/tools/constraints'
import { defaultUnit } from '@/math/units'
import { cancelEraserStroke, endEraserStroke, isEraserDrawing } from '@/tools/eraser'
import { writeArtwork } from '@/io/write-artwork'
import { create } from 'zustand'
import { MIN_ZOOM, MAX_ZOOM } from '@/math/viewport-constants'
import { v4 as uuid } from 'uuid'
import { enablePatches, produce, produceWithPatches, applyPatches, type Patch } from 'immer'
import type {
  DesignDocument,
  DocumentUnit,
  Artboard,
  Layer,
  VectorLayer,
  RasterLayer,
  GroupLayer,
  AdjustmentLayer,
  AdjustmentParams,
  ViewportState,
  SelectionState,
  Fill,
  Stroke,
  BlendMode,
  Path,
  Segment,
  Effect,
  SymbolDefinition,
  SymbolInstanceLayer,
  NamedColor,
  AutoLayoutConfig,
  BaseLayer,
  ComponentProperty,
  SymbolVariant,
  Breakpoint,
  Comment,
  CommentReply,
  Interaction,
  TextStyle,
  ColorStyle,
  EffectStyle,
  TextLayer,
  PNGTuberTag,
  FilterLayer,
  FilterParams,
  FillLayer,
  CloneLayer,
  SmartObjectLayer,
  Gradient,
  Transform,
} from '@/types'
import { beforeDocumentReplacement, prepareDocumentReplacement, decodeDocument, encodeDocument } from '@/io/file-format'
import { loadDocumentFonts } from '@/fonts/loader'
import { isElectron } from '@/io/electron-bridge'
import {
  CloudRequestError,
  downloadFileVersion,
  entryTag,
  getCloudConfig,
  getCloudContextKey,
  retainCloudContext,
  isCloudConflict,
  updateFile,
  uploadFile,
  type CloudFileEntry,
} from '@/cloud/cloud-client'
import {
  deleteRasterData,
  rasterReferences,
  getRasterData,
  storeRasterData,
  updateRasterCache,
} from '@/store/raster-data'
import { checksum } from '@/io/checksum'
import { endTextEdit, getTextEditState } from '@/tools/text-edit'
import { cancelBrushStroke, endStroke, isBrushDrawing } from '@/tools/brush'
import { cancelPencilStroke, endPencilStroke, isPencilDrawing } from '@/tools/pencil'
import { addToast } from '@/ui/toast'
import { storeSnapshot, getSnapshot, deleteSnapshots } from '@/store/raster-undo'
import { applyGaussianNoise, applyUniformNoise, applyFilmGrain } from '@/filters/noise'
import { applyAutoLayout, computeLayerBounds } from '@/layout/auto-layout'
import { getInfiniteArtboardBounds } from '@/math/bbox'
import {
  createSnapshot as createVersionSnapshotDB,
  getSnapshot as getVersionSnapshotDB,
  readVersionArtwork,
  type VersionSnapshot,
} from '@/versioning/version-store'
import { defaultVariableValue as varDefaultValue, wouldCreateCycle } from '@/variables/variable-types'
import { generateBlend, createBlendGroup } from '@/tools/blend-tool'
import { generateRepeaterInstances, createRepeaterGroup } from '@/tools/repeater'
import { createDefaultPerspectiveConfig } from '@/render/perspective-grid'
import { copyLayerTree, frameLayers, prepareCels, selectCel } from '@/animation/cels'
import { createTimeline, startPlayback, stopPlayback } from '@/animation/timeline'
import { AUTH_CHANGED_EVENT, ensureValidToken, getSession, type AuthUser } from '@/auth/auth'
import { CollabProvider, isTrustedCollabServer, type CollabTermination } from '@/collab/collab-provider'
import { CRDTDocument } from '@/collab/crdt-document'
import { patchesToCollabOps } from '@/collab/patch-bridge'

enablePatches()

// ── Cloud storage types ──

/** Binds a cloud file id to the drawing and server/account it was opened from or saved to. */
export interface CloudLink {
  fileId: string
  /** Opaque id from getCloudContextKey(); never contains raw credentials. */
  contextKey: string
  documentId: string
  /**
   * ETag of the cloud version this drawing was opened from or last saved as; sent as If-Match.
   * Null when the server sent none (older server), in which case updates are unconditional.
   */
  etag?: string | null
  /** The cloud file changed elsewhere (412). Updates stop until the user saves a copy or re-opens. */
  conflict?: boolean
}

export interface CloudSaveOptions {
  /**
   * Background save: silent, never interrupts drawing, and only ever updates the drawing's
   * active link. It never creates a file or re-targets a stale link.
   */
  auto?: boolean
  /** Explicit save as a new cloud file (e.g. to keep local work after a conflict); links the drawing to it. */
  asCopy?: boolean
}

/**
 * Bumped whenever the whole drawing is replaced (open, import, new, cloud open, restore).
 * A save that started under another generation never links its upload: the drawing it
 * uploaded is gone, even if the replacement reuses the same document id.
 */
let documentGeneration = 0

export interface CloudOpenOptions {
  /** The caller confirmed that unsaved local changes may be replaced. */
  discardChanges?: boolean
  /** Refuse unless the cloud context still matches (e.g. the one a file list came from). */
  expectedContextKey?: string
}

export type CloudSaveResult =
  /** `upToDate` is false when edits made during the upload are still unsaved. */
  | { status: 'saved'; entry: CloudFileEntry; created: boolean; upToDate: boolean; contextKey: string }
  /** The upload finished but no longer matches the open drawing or account; nothing local changed. */
  | { status: 'stale'; reason: string; entry: CloudFileEntry; contextKey: string }
  /** The cloud file changed since this drawing's version (412); nothing was written, local work kept. */
  | { status: 'conflict'; reason: string; fileId: string; contextKey: string }
  | { status: 'skipped'; reason: string }
  | { status: 'error'; error: string }

export type CloudOpenResult =
  | { status: 'loaded'; documentId: string }
  | { status: 'stale' | 'skipped'; reason: string }
  | { status: 'error'; error: string }

/**
 * The cloud file the open drawing may overwrite, or null when the link is missing,
 * belongs to another drawing, or was made on another server, API key or account.
 */
export function getActiveCloudFileId(
  state: Pick<EditorState, 'cloudFileId' | 'cloudLink' | 'document'>,
  contextKey: string = getCloudContextKey(),
): string | null {
  const link = state.cloudLink
  if (!state.cloudFileId || !link) return null
  if (link.fileId !== state.cloudFileId || link.documentId !== state.document.id || link.contextKey !== contextKey)
    return null
  return link.fileId
}

/** True when the drawing's active cloud link hit a version conflict that the user has not resolved. */
export function hasCloudConflict(
  state: Pick<EditorState, 'cloudFileId' | 'cloudLink' | 'document'>,
  contextKey: string = getCloudContextKey(),
): boolean {
  return getActiveCloudFileId(state, contextKey) !== null && state.cloudLink?.conflict === true
}

export const CLOUD_CONFLICT_MESSAGE =
  'The cloud file was changed elsewhere since this drawing was opened or saved. Nothing was overwritten and your changes are kept. Save them as a separate copy, or re-open the cloud version.'

/** Returns the artboard that should be used for tool/menu operations.
 *  When viewing an infinite tab, returns that artboard.
 *  In overview, returns the first non-infinite artboard (fallback: first artboard). */
export function getActiveArtboard(): Artboard | null {
  const state = useEditorStore.getState()
  if (state.activeTabId !== 'overview') {
    return state.document.artboards.find((a) => a.id === state.activeTabId) ?? null
  }
  return state.document.artboards.find((a) => !a.isInfinite) ?? state.document.artboards[0] ?? null
}

/** Recursively find a layer by ID within a layer tree (descends into groups). */
export function findLayerDeep(layers: Layer[], layerId: string): Layer | undefined {
  for (const layer of layers) {
    if (layer.id === layerId) return layer
    if (layer.type === 'group') {
      const found = findLayerDeep(layer.children, layerId)
      if (found) return found
    }
  }
  return undefined
}

export interface HistoryEntry {
  description: string
  patches: Patch[]
  inversePatches: Patch[]
  /** Reference IDs into the external raster-undo store */
  rasterBeforeId?: number
  rasterAfterId?: number
  /** Undo or redo may be the only owner of a detached layer's pixels. */
  changedChunks?: string[]
  /** Selection to restore on undo/redo; absent entries leave selection untouched. */
  selectionBefore?: SelectionState
  selectionAfter?: SelectionState
}

export interface EditorState {
  document: DesignDocument
  history: HistoryEntry[]
  historyIndex: number // points to last applied entry (-1 = empty)
  viewport: ViewportState
  selection: SelectionState
  activeTool:
    | 'select'
    | 'pen'
    | 'node'
    | 'rectangle'
    | 'ellipse'
    | 'polygon'
    | 'star'
    | 'text'
    | 'frame-text'
    | 'gradient'
    | 'eyedropper'
    | 'hand'
    | 'measure'
    | 'brush'
    | 'crop'
    | 'line'
    | 'pencil'
    | 'eraser'
    | 'fill'
    | 'zoom'
    | 'lasso'
    | 'polygonal-lasso'
    | 'marquee'
    | 'knife'
    | 'artboard'
    | 'slice'
    | 'clone-stamp'
    | 'dodge'
    | 'burn'
    | 'sponge'
    | 'smudge'
    | 'healing-brush'
    | 'comment'
    | 'shape-builder'
    | 'curvature-pen'
    | 'spiral'
    | 'width'
    | 'color-range'
    | 'sharpen-brush'
    | 'blur-brush'
    | 'red-eye'
    | 'magnetic-lasso'
    | 'quick-selection'
    | 'content-aware-fill'
    | 'content-aware-move'
    | 'spot-healing'
    | 'patch'
    | 'mixer-brush'
    | 'content-aware-scale'
    | 'blend'
    | 'symbol-sprayer'
    | 'perspective-transform'
    | 'liquify'
    | 'touch-type'
    | 'remove-tool'
    | 'mesh-warp'
    | 'puppet-warp'
    | 'perspective-warp'
    | 'cage-transform'
    | 'pixel-draw'
    | 'pixel-line'
    | 'pixel-rect'
    | 'pixel-ellipse'
    | 'pixel-erase'
  selectedCommentId: string | null
  showRulers: boolean
  showGrid: boolean
  snapEnabled: boolean
  gridSize: number
  isDirty: boolean
  filePath: string | null
  pixelPreview: boolean
  showExportModal: boolean
  activeSnapLines: { h: number[]; v: number[] } | null
  snapToGrid: boolean
  snapToGuides: boolean
  snapToLayers: boolean
  snapToArtboard: boolean
  snapToPixel: boolean
  snapThreshold: number
  touchMode: boolean
  fingerDrawing: boolean
  penStabilization: number
  showInspectOverlay: boolean
  showPrototypePlayer: boolean
  prototypeStartArtboardId: string | null
  prototypeMode: boolean

  // AI
  showAIPanel: boolean

  // Cloud storage
  cloudFileId: string | null
  /** Which drawing, server and account `cloudFileId` belongs to; see getActiveCloudFileId. */
  cloudLink: CloudLink | null
  cloudSyncStatus: 'idle' | 'saving' | 'loading' | 'error'

  // Collaboration
  collabProvider: import('@/collab/collab-provider').CollabProvider | null
  collabPresences: import('@/collab/collab-provider').UserPresence[]
  crdtDocument: import('@/collab/crdt-document').CRDTDocument | null

  // Sharing
  readOnlyMode: boolean

  // Dev mode
  devMode: boolean
  devModeReadOnly: boolean

  // Design variables
  activeModeIds: Record<string, string>

  // Team libraries
  subscribedLibraries: { id: string; name: string; version: number }[]

  // PNGtuber
  showPNGTuberPanel: boolean

  // Quick Mask
  quickMaskActive: boolean

  // Refine Edge
  refineEdgeActive: boolean

  // Frame-by-frame animation
  animationPlaying: boolean
  playbackArtboardId?: string
  animationCurrentFrame: number
  animationFps: number

  // Infinite canvas tabs
  activeTabId: 'overview' | string
  tabViewports: Record<string, { zoom: number; panX: number; panY: number }>
}

export interface EditorActions {
  // Document
  newDocument: (opts?: NewDocumentOptions) => void
  setDocumentUnit: (unit: DocumentUnit) => void
  assignRGBProfile: (space: DesignDocument['metadata']['colorspace']) => void

  // Artboard
  addArtboard: (name: string, width: number, height: number) => void
  deleteArtboard: (id: string) => void
  resizeArtboard: (id: string, width: number, height: number) => void
  moveArtboard: (id: string, x: number, y: number) => void
  setArtboardBackground: (id: string, color: string) => void

  // Layer
  /**
   * Add a layer with an undo entry. When `selectionBefore` is given, the new layer is
   * selected and undo/redo restore `selectionBefore` / the new layer's selection.
   */
  editInk: (
    artboardId: string,
    groupId: string,
    description: string,
    edit: (children: Layer[]) => void,
    selectedPath?: string,
  ) => void
  applyBooleanResult: (artboardId: string, inputs: string[], result: VectorLayer) => void
  addLayer: (artboardId: string, layer: Layer, selectionBefore?: SelectionState, beforeLayerId?: string) => void
  /** Insert without creating an undo entry — for in-progress previews that commit via addLayer. */
  addLayerSilent: (artboardId: string, layer: Layer) => void
  /** Remove a top-level layer without creating an undo entry — for discarding previews. */
  removeLayerSilent: (artboardId: string, layerId: string) => void
  importLayersToArtboard: (artboardId: string, layers: Layer[], selectionBefore?: SelectionState) => void
  deleteSelectedLayers: (artboardId: string, operation: 'Cut' | 'Delete') => void
  deleteLayer: (artboardId: string, layerId: string) => void
  updateLayer: (artboardId: string, layerId: string, updates: Partial<Layer>) => void
  /** Update without creating an undo entry — for live drag previews. */
  updateLayerSilent: (artboardId: string, layerId: string, updates: Partial<Layer>) => void
  setLayerVisibility: (artboardId: string, layerId: string, visible: boolean) => void
  setLayerLocked: (artboardId: string, layerId: string, locked: boolean) => void
  setLayerOpacity: (artboardId: string, layerId: string, opacity: number) => void
  setLayerBlendMode: (artboardId: string, layerId: string, mode: BlendMode) => void
  reorderLayer: (artboardId: string, layerId: string, newIndex: number) => void
  moveLayerToGroup: (artboardId: string, layerId: string, groupId: string) => void
  moveLayerOutOfGroup: (artboardId: string, layerId: string, groupId: string, targetIndex: number) => void
  insertScaledCopy: (source: RasterLayer, digest: number, result: ImageData) => boolean
  duplicateLayer: (artboardId: string, layerId: string | string[]) => void

  // Path
  addPath: (artboardId: string, layerId: string, path: Path) => void
  updatePath: (artboardId: string, layerId: string, pathId: string, updates: Partial<Path>) => void
  addSegmentToPath: (artboardId: string, layerId: string, pathId: string, segment: Segment) => void

  // Fill/stroke
  setFill: (artboardId: string, layerId: string, fill: Fill | null) => void
  setStroke: (artboardId: string, layerId: string, stroke: Stroke | null) => void
  /** Apply the same fill to many vector layers in one undo entry. */
  setFillForLayers: (artboardId: string, layerIds: string[], fill: Fill | null) => void
  /** Apply the same stroke to many vector layers in one undo entry. */
  setStrokeForLayers: (artboardId: string, layerIds: string[], stroke: Stroke | null) => void
  /** Commit a batch of transform updates in one undo entry (used after multi-layer drag). */
  translateLayersBatch: (artboardId: string, updates: Array<{ layerId: string; transform: Transform }>) => void
  /** Silent variant of translateLayersBatch — for live drag previews. */
  translateLayersBatchSilent: (artboardId: string, updates: Array<{ layerId: string; transform: Transform }>) => void
  /** Commit arbitrary per-layer updates in one undo entry (multi-layer transforms that touch more than `transform`). */
  updateLayersBatch: (
    artboardId: string,
    items: Array<{ layerId: string; updates: Partial<Layer> }>,
    description?: string,
  ) => void
  /** Silent variant of updateLayersBatch — for live drag previews. */
  updateLayersBatchSilent: (artboardId: string, items: Array<{ layerId: string; updates: Partial<Layer> }>) => void

  // Effects
  addEffect: (artboardId: string, layerId: string, effect: Effect) => void
  removeEffect: (artboardId: string, layerId: string, effectId: string) => void
  updateEffect: (artboardId: string, layerId: string, effectId: string, updates: Partial<Effect>) => void

  // Groups
  groupLayers: (artboardId: string, layerIds: string[]) => void
  ungroupLayer: (artboardId: string, groupId: string) => void

  // Adjustment layers
  addAdjustmentLayer: (artboardId: string, adjustmentType: AdjustmentParams['adjustmentType']) => void

  // Filter layers
  addFilterLayer: (artboardId: string, filterKind: string, customParams?: Partial<FilterParams>) => void

  // Fill layers
  addFillLayer: (
    artboardId: string,
    fillType: 'solid' | 'gradient' | 'pattern',
    opts?: { color?: string; gradient?: Gradient; patternScale?: number; patternImageId?: string },
  ) => void

  // Clone layers
  addCloneLayer: (artboardId: string, sourceLayerId: string, offsetX?: number, offsetY?: number) => void

  // Smart objects
  convertToSmartObject: (artboardId: string, layerId: string, rendered?: ImageData) => void
  rasterizeSmartObject: (artboardId: string, layerId: string) => void

  // Masks
  setLayerMask: (artboardId: string, layerId: string, mask: Layer) => void
  removeLayerMask: (artboardId: string, layerId: string) => void

  // Selection
  selectLayer: (layerId: string, multiselect?: boolean) => void
  deselectAll: () => void

  // Viewport
  setZoom: (zoom: number) => void
  setPan: (x: number, y: number) => void
  toggleView3D: () => void
  setView3DRotation: (rotX: number, rotY: number) => void
  setView3DSpacing: (spacing: number) => void
  zoomToFit: (viewportWidth: number, viewportHeight: number) => void
  setActiveTool: (tool: EditorState['activeTool']) => void
  toggleRulers: () => void
  toggleGrid: () => void
  toggleSnap: () => void
  setGridSize: (size: number) => void
  addGuide: (artboardId: string, axis: 'horizontal' | 'vertical', position: number) => void
  removeGuide: (artboardId: string, axis: 'horizontal' | 'vertical', index: number) => void
  updateGuide: (artboardId: string, axis: 'horizontal' | 'vertical', index: number, position: number) => void
  clearGuides: (artboardId: string) => void

  // Undo/redo
  undo: () => void
  redo: () => void
  canUndo: () => boolean
  canRedo: () => boolean
  pushRasterHistory: (description: string, chunkId: string, before: ImageData, after: ImageData) => void

  // Dirty
  setDirty: (dirty: boolean) => void

  // File save
  save: () => Promise<void>
  saveAs: () => Promise<void>
  saveCopy: () => Promise<void>

  // Pixel preview
  togglePixelPreview: () => void

  // Inspect overlay
  setShowInspectOverlay: (show: boolean) => void

  // Snap lines (transient)
  setActiveSnapLines: (lines: { h: number[]; v: number[] } | null) => void

  // Granular snap toggles
  toggleSnapToGrid: () => void
  toggleSnapToGuides: () => void
  toggleSnapToLayers: () => void
  toggleSnapToArtboard: () => void
  toggleSnapToPixel: () => void
  setSnapThreshold: (px: number) => void

  // Export modal
  openExportModal: () => void
  closeExportModal: () => void

  // Slices
  addSlice: (artboardId: string, slice: import('@/types').ExportSlice) => void
  removeSlice: (artboardId: string, sliceId: string) => void
  updateSlice: (artboardId: string, sliceId: string, updates: Partial<import('@/types').ExportSlice>) => void

  // Touch mode
  toggleTouchMode: () => void

  // Symbols
  detachInstance: (artboardId: string, instanceId: string) => void
  createSymbolDefinition: (name: string, layerIds: string[]) => void
  deleteSymbolDefinition: (symbolId: string) => void
  createSymbolInstance: (artboardId: string, symbolId: string) => void
  renameSymbol: (symbolId: string, name: string) => void
  addComponentProperty: (symbolId: string, prop: ComponentProperty) => void
  removeComponentProperty: (symbolId: string, propId: string) => void
  addVariant: (symbolId: string, variant: SymbolVariant) => void
  removeVariant: (symbolId: string, variantId: string) => void
  setInstanceProperty: (artboardId: string, layerId: string, propId: string, value: string | boolean) => void
  setInstanceVariant: (artboardId: string, layerId: string, variantName: string) => void

  // Slots
  markAsSlot: (symbolId: string, layerId: string, slotName: string) => void
  unmarkSlot: (symbolId: string, layerId: string) => void
  setSlotContent: (artboardId: string, instanceLayerId: string, slotName: string, content: Layer[]) => void
  clearSlotContent: (artboardId: string, instanceLayerId: string, slotName: string) => void

  // Document colors
  addDocumentColor: (color: NamedColor) => void
  removeDocumentColor: (id: string) => void
  updateDocumentColor: (id: string, updates: Partial<NamedColor>) => void

  // Filters
  applyFilter: (
    artboardId: string,
    layerId: string,
    filterType: string,
    params: Record<string, number | boolean>,
  ) => void

  // Auto-layout
  setAutoLayout: (artboardId: string, layerId: string, config: AutoLayoutConfig | null) => void
  setLayoutSizing: (artboardId: string, layerId: string, sizing: BaseLayer['layoutSizing']) => void
  runAutoLayout: (artboardId: string, groupId: string) => void

  // Breakpoints
  addBreakpoint: (artboardId: string, breakpoint: Breakpoint) => void
  removeBreakpoint: (artboardId: string, breakpointId: string) => void
  setActiveBreakpoint: (artboardId: string, breakpointId: string | null) => void
  setBreakpointOverride: (
    artboardId: string,
    layerId: string,
    breakpointId: string,
    overrides: Partial<{
      visible: boolean
      transform: Partial<import('@/types').Transform>
      fontSize: number
      textAlign: 'left' | 'center' | 'right'
    }>,
  ) => void

  // Comments
  addComment: (comment: Comment) => void
  removeComment: (commentId: string) => void
  resolveComment: (commentId: string) => void
  addReply: (commentId: string, reply: CommentReply) => void
  selectComment: (commentId: string | null) => void

  // Prototype interactions
  addInteraction: (artboardId: string, layerId: string, interaction: Interaction) => void
  removeInteraction: (artboardId: string, layerId: string, interactionId: string) => void
  updateInteraction: (artboardId: string, layerId: string, interactionId: string, updates: Partial<Interaction>) => void
  setFlowStarting: (artboardId: string, flowStarting: boolean) => void
  openPrototypePlayer: (startArtboardId?: string) => void
  closePrototypePlayer: () => void
  togglePrototypeMode: () => void

  // AI
  toggleAIPanel: () => void

  // Cloud storage
  saveToCloud: (options?: CloudSaveOptions) => Promise<CloudSaveResult>
  openFromCloud: (fileId: string, options?: CloudOpenOptions) => Promise<CloudOpenResult>
  setCloudFileId: (id: string | null) => void

  // Collaboration
  /**
   * Join `roomId` on `serverUrl`. The sign-in token (and `password`, for edit-share rooms) is
   * only sent when `serverUrl` is exactly this site's /ws endpoint; a password for any other
   * server throws. Logout, account switch, expired sign-in or a revoked/expired share ends the
   * session and keeps the drawing.
   */
  startCollabSession: (roomId: string, serverUrl: string, password?: string) => void
  leaveCollabSession: () => void
  updateCollabPresence: (cursorX: number, cursorY: number) => void

  // Sharing
  setReadOnlyMode: (readOnly: boolean) => void

  // Version control
  createVersionSnapshot: (name: string, branch?: string, parentId?: string) => Promise<VersionSnapshot>
  revertToSnapshot: (snapshotId: string) => Promise<void>

  // Design variables
  addVariableCollection: (name: string) => void
  removeVariableCollection: (id: string) => void
  renameVariableCollection: (id: string, name: string) => void
  addVariableMode: (collectionId: string, name: string) => void
  removeVariableMode: (collectionId: string, modeId: string) => void
  addVariable: (collectionId: string, name: string, type: import('@/variables/variable-types').VariableType) => void
  removeVariable: (collectionId: string, variableId: string) => void
  setVariableValue: (
    collectionId: string,
    variableId: string,
    modeId: string,
    value: import('@/variables/variable-types').VariableValue,
  ) => void
  setActiveMode: (collectionId: string, modeId: string) => void
  setCollectionExtends: (collectionId: string, extendsId: string | null) => void
  removeVariableOverride: (collectionId: string, variableId: string) => void
  bindLayerProperty: (
    layerId: string,
    artboardId: string,
    propertyPath: string,
    variableId: string,
    collectionId: string,
  ) => void
  unbindLayerProperty: (layerId: string, artboardId: string, propertyPath: string) => void

  // Shared styles
  addTextStyle: (style: TextStyle) => void
  updateTextStyle: (id: string, changes: Partial<TextStyle>) => void
  removeTextStyle: (id: string) => void
  addColorStyle: (style: ColorStyle) => void
  updateColorStyle: (id: string, changes: Partial<ColorStyle>) => void
  removeColorStyle: (id: string) => void
  addEffectStyle: (style: EffectStyle) => void
  updateEffectStyle: (id: string, changes: Partial<EffectStyle>) => void
  removeEffectStyle: (id: string) => void
  applyTextStyle: (layerId: string, artboardId: string, styleId: string) => void
  detachTextStyle: (layerId: string, artboardId: string) => void
  applyColorStyle: (layerId: string, artboardId: string, styleId: string) => void
  detachColorStyle: (layerId: string, artboardId: string) => void
  applyEffectStyle: (layerId: string, artboardId: string, styleId: string) => void
  detachEffectStyle: (layerId: string, artboardId: string) => void

  // Dev mode
  toggleDevMode: () => void
  toggleDevModeReadOnly: () => void
  setReadyForDev: (artboardId: string, ready: boolean) => void
  setDevAnnotation: (layerId: string, artboardId: string, annotation: string) => void

  // Blend
  createBlend: (
    artboardId: string,
    layerId1: string,
    layerId2: string,
    steps: number,
    method?: 'linear' | 'smooth',
  ) => void

  // Repeater
  createRepeater: (artboardId: string, layerId: string, config: import('@/tools/repeater').RepeaterConfig) => void

  // AI bulk rename
  bulkRenameLayers: (artboardId: string, renames: { layerId: string; newName: string }[]) => void

  // Perspective grid
  setPerspectiveGrid: (artboardId: string, config: import('@/types').PerspectiveConfig | null) => void
  togglePerspectiveGrid: (artboardId: string) => void

  // Team libraries
  subscribeToLibrary: (id: string, name: string, version: number) => void
  unsubscribeFromLibrary: (id: string) => void
  importSymbolFromLibrary: (symbol: SymbolDefinition) => void

  // PNGtuber
  setPNGTuberEnabled: (enabled: boolean) => void
  addExpression: (name: string) => void
  removeExpression: (name: string) => void
  setDefaultExpression: (name: string) => void
  setLayerPNGTuberTag: (artboardId: string, layerId: string, tag: PNGTuberTag | undefined) => void
  setLayerExpression: (artboardId: string, layerId: string, expression: string | undefined) => void
  setLayerParallaxDepth: (artboardId: string, layerId: string, depth: number) => void
  togglePNGTuberPanel: () => void

  // Quick Mask
  toggleQuickMask: () => void

  // Refine Edge
  toggleRefineEdge: () => void

  // Frame-by-frame animation timeline
  initTimeline: (artboardId: string, fps?: number) => void
  addAnimationFrame: (artboardId: string, afterIndex?: number) => void
  holdAnimationFrame: (artboardId: string, index: number) => void
  toggleOnionSkin: (artboardId: string) => void
  duplicateAnimationFrame: (artboardId: string, index: number) => void
  deleteAnimationFrame: (artboardId: string, index: number) => void
  reorderAnimationFrame: (artboardId: string, from: number, to: number) => void
  setAnimationFrameDuration: (artboardId: string, index: number, duration: number) => void
  goToFrame: (artboardId: string, index: number) => void
  setAnimationFps: (artboardId: string, fps: number) => void
  setAnimationLoop: (artboardId: string, loop: boolean) => void
  setFrameLayerVisibility: (artboardId: string, frameIndex: number, layerId: string, visible: boolean) => void
  setFrameLayerOpacity: (artboardId: string, frameIndex: number, layerId: string, opacity: number) => void
  playAnimation: (artboardId: string) => void
  stopAnimationPlayback: () => void
  nextFrame: (artboardId: string) => void
  prevFrame: (artboardId: string) => void

  // Infinite canvas tabs
  switchTab: (tabId: 'overview' | string) => void
  addInfiniteArtboard: (name: string) => void
  toggleArtboardInfinite: (artboardId: string) => void
}

interface NewDocumentOptions {
  unit?: DocumentUnit
  title?: string
  width?: number
  height?: number
  colorspace?: 'srgb' | 'p3' | 'adobe-rgb'
  backgroundColor?: string
  dpi?: number
}

function createDefaultDocument(opts: NewDocumentOptions = {}): DesignDocument {
  const { title = 'Untitled', width = 1920, height = 1080, colorspace = 'srgb', backgroundColor = '#ffffff' } = opts
  const artboardId = uuid()
  return {
    id: uuid(),
    metadata: {
      unit: opts.unit ?? defaultUnit(),
      dpi: opts.dpi ?? 72,
      title,
      author: '',
      created: new Date().toISOString(),
      modified: new Date().toISOString(),
      colorspace,
      width,
      height,
    },
    artboards: [
      {
        id: artboardId,
        name: 'Artboard 1',
        x: 0,
        y: 0,
        width,
        height,
        backgroundColor,
        layers: [],
      },
    ],
    assets: {
      gradients: [],
      patterns: [],
      colors: [],
    },
  }
}

function createDefaultVectorLayer(name = 'Layer'): VectorLayer {
  return {
    id: uuid(),
    name,
    type: 'vector',
    visible: true,
    locked: false,
    opacity: 1,
    blendMode: 'normal',
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    effects: [],
    paths: [],
    fill: { type: 'solid', color: '#000000', opacity: 1 },
    stroke: null,
  }
}

const MAX_HISTORY = 200
const RASTER_HISTORY_BYTES = 128 * 1024 * 1024

function appendHistory(state: EditorState, entry: HistoryEntry) {
  const entries = state.history.slice(0, state.historyIndex + 1)
  entries.push(entry)
  let bytes = 0
  const counted = new Set<string>()
  let start = entries.length
  while (start > 0 && entries.length - start < MAX_HISTORY) {
    const candidate = entries[start - 1]!
    for (const id of [candidate.rasterBeforeId, candidate.rasterAfterId]) {
      if (id !== undefined) bytes += getSnapshot(id)!.data.byteLength
    }
    for (const id of candidate.changedChunks ?? []) {
      if (counted.has(id)) continue
      counted.add(id)
      const pixels = getRasterData(id)
      if (pixels) bytes += pixels.data.byteLength
    }
    // Retain the most recent undo even if a single edit exceeds the budget.
    if (bytes > RASTER_HISTORY_BYTES && start < entries.length) break
    start--
  }
  const history = entries.slice(start)
  return { history, historyIndex: history.length - 1, isDirty: true }
}

/** Compute bounding box of pixels that differ between two ImageData buffers. */
function computeDirtyBBox(a: ImageData, b: ImageData): { x: number; y: number; w: number; h: number } | null {
  const w = a.width
  const h = a.height
  const ad = a.data
  const bd = b.data
  let minX = w,
    minY = h,
    maxX = -1,
    maxY = -1

  for (let y = 0; y < h; y++) {
    const rowOff = y * w * 4
    for (let x = 0; x < w; x++) {
      const i = rowOff + x * 4
      if (ad[i] !== bd[i] || ad[i + 1] !== bd[i + 1] || ad[i + 2] !== bd[i + 2] || ad[i + 3] !== bd[i + 3]) {
        if (x < minX) minX = x
        if (x > maxX) maxX = x
        if (y < minY) minY = y
        if (y > maxY) maxY = y
      }
    }
  }

  if (maxX < 0) return null // no change
  return { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 }
}

/** Extract a sub-region of ImageData as a compact snapshot. */
function extractRegion(
  chunkId: string,
  source: ImageData,
  bbox: { x: number; y: number; w: number; h: number },
): import('@/store/raster-undo').RasterRegion {
  const { x, y, w, h } = bbox
  const data = new Uint8ClampedArray(w * h * 4)
  const sw = source.width
  const sd = source.data
  for (let row = 0; row < h; row++) {
    const srcOff = ((y + row) * sw + x) * 4
    const dstOff = row * w * 4
    data.set(sd.subarray(srcOff, srcOff + w * 4), dstOff)
  }
  return { chunkId, x, y, width: w, height: h, data }
}

/** Apply a raster snapshot region back onto the live ImageData + render cache. */
function applyRasterSnapshot(snapshotId: number) {
  const snap = getSnapshot(snapshotId)
  if (!snap) throw new Error('Missing raster history region')
  const target = getRasterData(snap.chunkId)
  if (!target) throw new Error('Missing raster history target')
  const td = target.data
  const tw = target.width
  const { x, y, width: w, height: h, data: sd } = snap
  for (let row = 0; row < h; row++) {
    const dstOff = ((y + row) * tw + x) * 4
    const srcOff = row * w * 4
    td.set(sd.subarray(srcOff, srcOff + w * 4), dstOff)
  }
  // Refresh in-place (no reallocation)
  updateRasterCache(snap.chunkId)
}

export const useEditorStore = create<EditorState & EditorActions>()((set, get) => {
  function finishDrawing() {
    endStroke()
    endSmudgeStroke()
    endMixerStroke()
    endEraserStroke()
    endPencilStroke()
  }

  async function saveFile(mode: 'save' | 'as' | 'copy') {
    finishDrawing()
    const { document, filePath, history, historyIndex } = get()
    try {
      const buffer = encodeDocument(document)
      let path = filePath
      if (isElectron()) {
        const api = window.electronAPI!
        path = mode === 'save' && filePath ? filePath : await api.fileSaveDialog()
        if (!path) return
        if (mode === 'copy' && path === filePath) throw new Error('Choose a different destination for the copy.')
        await api.fileSave(path, buffer, mode === 'copy')
      } else {
        const name = document.metadata.title || 'Untitled'
        const result = await writeArtwork(buffer, name + (mode === 'copy' ? ' copy.crow' : '.crow'))
        if (result === 'cancelled') return
        if (result === 'download') {
          addToast(translateLabel('Download requested. Reopen the file to verify it.'), 'info')
          return
        }
      }
      if (mode === 'copy') {
        addToast(translateLabel('Copy saved.'), 'success')
        return
      }
      const latest = get()
      if (latest.document === document && latest.history === history && latest.historyIndex === historyIndex)
        set({ filePath: path, isDirty: false })
    } catch (err) {
      if (err instanceof Error && err.name === 'AbortError') return
      addToast(`${translateLabel('Failed to save:')} ${err instanceof Error ? err.message : String(err)}`, 'error')
    }
  }

  // ── Cloud request bookkeeping ──

  let cloudSaveQueue: Promise<unknown> = Promise.resolve()
  let cloudOpenSeq = 0
  let cloudStatusToken = 0

  function beginCloudStatus(status: 'saving' | 'loading'): number {
    set({ cloudSyncStatus: status })
    return ++cloudStatusToken
  }

  /** Only the most recent cloud request may report status, so a stale one can't clear 'loading'. */
  function endCloudStatus(token: number, status: 'idle' | 'error') {
    if (token === cloudStatusToken) set({ cloudSyncStatus: status })
  }

  function failCloud(token: number, label: string, err: unknown, quiet: boolean): { status: 'error'; error: string } {
    const error = err instanceof Error ? err.message : String(err)
    endCloudStatus(token, 'error')
    if (!quiet) addToast(`${translateLabel(label)} ${error}`, 'error')
    return { status: 'error', error }
  }

  function isEditingInProgress(): boolean {
    return (
      isFilling() || isBrushDrawing() || isPencilDrawing() || isMixerDrawing() || isSmudgeDrawing() || isEraserDrawing()
    )
  }

  // ── Collab session bookkeeping ──

  /** setTimeout clamps larger delays to ~1 ms; long sign-in expiries are re-armed in steps. */
  const MAX_TIMER_DELAY_MS = 2_147_483_647

  const COLLAB_TERMINATION_NOTICES: Record<CollabTermination, string> = {
    revoked: 'The share link was revoked, so the collaboration session ended. Your drawing was kept.',
    expired: 'The share link expired, so the collaboration session ended. Your drawing was kept.',
    unavailable: 'The collaboration room is no longer available. Your drawing was kept.',
    replaced: 'This collaboration session was opened in another window. Your drawing was kept here.',
  }

  /** Stops the active session's sign-in watch (auth events and expiry timer). */
  let stopCollabAuthWatch: (() => void) | null = null

  /**
   * End `provider`'s session if it is still the active one. The drawing, its history and its
   * unsaved state are left as they are.
   */
  function endCollabSession(provider: CollabProvider, notice: string | null) {
    if (get().collabProvider !== provider) return
    stopCollabAuthWatch?.()
    stopCollabAuthWatch = null
    provider.disconnect()
    set({ collabProvider: null, collabPresences: [], crdtDocument: null })
    if (notice) addToast(notice, 'error')
  }

  function sameCollabUser(a: AuthUser, b: AuthUser): boolean {
    return a.id || b.id ? a.id === b.id : a.email === b.email
  }

  /** Renew an expired sign-in for `provider`'s session; ends the session when that fails. */
  async function renewCollabAuth(provider: CollabProvider): Promise<boolean> {
    let token: string | null
    try {
      token = await ensureValidToken()
    } catch (err) {
      endCollabSession(
        provider,
        `${translateLabel('Could not renew your sign-in, so the collaboration session ended. Your drawing was kept.')} ${err instanceof Error ? err.message : String(err)}`,
      )
      return false
    }
    if (get().collabProvider !== provider) return false
    if (!token) {
      endCollabSession(
        provider,
        translateLabel('Your sign-in expired, so the collaboration session ended. Your drawing was kept.'),
      )
      return false
    }
    return true
  }

  /**
   * Keep a signed-in session tied to the account it joined with. Logout or an account switch
   * (in any tab) ends it; a refresh for the same account only swaps the token used for
   * reconnects; a sign-in that expires and cannot be renewed ends it.
   */
  function watchCollabAuth(provider: CollabProvider, user: AuthUser): void {
    let timer: ReturnType<typeof setTimeout> | null = null
    const arm = (expiresAt: number) => {
      if (timer !== null) clearTimeout(timer)
      timer = setTimeout(onExpiry, Math.min(Math.max(expiresAt - Date.now(), 0), MAX_TIMER_DELAY_MS))
    }
    const follow = () => {
      if (get().collabProvider !== provider) return
      const session = getSession()
      if (!session || !sameCollabUser(session.user, user)) {
        endCollabSession(
          provider,
          translateLabel('You signed out, so the collaboration session ended. Your drawing was kept.'),
        )
        return
      }
      provider.setAuthToken(session.accessToken)
      arm(session.expiresAt)
    }
    const onExpiry = () => {
      timer = null
      if (get().collabProvider !== provider) return
      const session = getSession()
      if (session && session.expiresAt > Date.now()) {
        arm(session.expiresAt)
        return
      }
      void renewCollabAuth(provider).then((renewed) => {
        if (renewed) follow()
      })
    }

    const win = typeof window !== 'undefined' && typeof window.addEventListener === 'function' ? window : null
    win?.addEventListener(AUTH_CHANGED_EVENT, follow)
    // Registered before the first check, which may already end the session.
    stopCollabAuthWatch = () => {
      win?.removeEventListener(AUTH_CHANGED_EVENT, follow)
      if (timer !== null) clearTimeout(timer)
      timer = null
    }
    follow()
  }

  async function runCloudSave({ auto = false, asCopy = false }: CloudSaveOptions): Promise<CloudSaveResult> {
    const skip = (reason: string): CloudSaveResult => {
      if (!auto) addToast(translateLabel(reason), 'error')
      return { status: 'skipped', reason }
    }
    if (get().readOnlyMode) return skip('Read-only drawings cannot be saved to the cloud.')
    if (auto) {
      if (!get().isDirty) return { status: 'skipped', reason: 'No unsaved changes.' }
      // Never cut a stroke short from a background timer.
      if (isEditingInProgress()) return { status: 'skipped', reason: 'Editing in progress.' }
    } else {
      if (isFilling()) return skip('Finish the fill before saving to the cloud.')
      finishDrawing()
    }

    const state = get()
    const config = getCloudConfig()
    if (!config.serverUrl) return skip('Cloud storage is not configured.')
    const contextKey = getCloudContextKey(config)
    // A copy is always a new file; background saves never make copies.
    const linkedId = auto || !asCopy ? getActiveCloudFileId(state, contextKey) : null
    // Background saves only update the active link: a link made for another drawing, server
    // or account is never re-targeted, and a new file is only created by an explicit save.
    if (auto && !linkedId)
      return {
        status: 'skipped',
        reason: state.cloudFileId
          ? 'This drawing is linked to a different cloud account, server or drawing.'
          : 'This drawing is not linked to a cloud file.',
      }
    // After a conflict, neither auto nor manual saves may overwrite the newer cloud version.
    if (linkedId && state.cloudLink?.conflict) {
      const reason = CLOUD_CONFLICT_MESSAGE
      if (!auto) addToast(translateLabel(reason), 'error')
      return { status: 'conflict', reason, fileId: linkedId, contextKey }
    }

    const { document, history, historyIndex, cloudFileId, cloudLink } = state
    const generation = documentGeneration
    const token = beginCloudStatus('saving')
    try {
      const data = encodeDocument(document)
      const title = document.metadata.title || 'Untitled'
      // Sent only if the credentials still map to contextKey, so the link matches the account written to.
      // Updates are conditional on the version this drawing last saw (If-Match), when one is known.
      const entry = linkedId
        ? await updateFile(linkedId, data, config, contextKey, cloudLink?.etag ?? null)
        : await uploadFile(`${title}${asCopy ? ' (copy)' : ''}.crow`, data, config, contextKey)

      const latest = get()
      let reason = ''
      if (getCloudContextKey() !== contextKey)
        reason = 'The cloud account or server changed during the save. The upload was not linked to this drawing.'
      else if (
        generation !== documentGeneration ||
        latest.document.id !== document.id ||
        latest.cloudFileId !== cloudFileId ||
        latest.cloudLink !== cloudLink
      )
        reason = 'Another drawing was opened during the cloud save. The upload was not linked to it.'
      if (reason) {
        endCloudStatus(token, 'idle')
        if (!auto) addToast(translateLabel(reason), 'info')
        return { status: 'stale', reason, entry, contextKey }
      }

      // Edits made while uploading stay dirty; the link still lets the next save update this file.
      const upToDate =
        latest.document === document && latest.history === history && latest.historyIndex === historyIndex
      // The cloud now holds exactly the bytes sent, so the response's tag is the next If-Match.
      const fileId = linkedId ?? entry.id
      retainCloudContext(contextKey)
      const link: CloudLink = { fileId, contextKey, documentId: document.id, etag: entryTag(entry) }
      set({
        cloudFileId: fileId,
        cloudLink: link,
        ...(upToDate ? { isDirty: false } : {}),
      })
      endCloudStatus(token, 'idle')
      return { status: 'saved', entry, created: !linkedId, upToDate, contextKey }
    } catch (err) {
      // The cloud file changed since our version: nothing was written. Keep the drawing and
      // its edits, stop further updates to that file, and let the user choose (copy or re-open).
      if (linkedId && isCloudConflict(err)) {
        const latest = get()
        if (
          getCloudContextKey() === contextKey &&
          generation === documentGeneration &&
          latest.cloudFileId === cloudFileId &&
          latest.cloudLink === cloudLink
        )
          set({ cloudLink: { ...cloudLink!, conflict: true } })
        const reason = CLOUD_CONFLICT_MESSAGE
        endCloudStatus(token, 'error')
        // Not quiet even for auto-save: background saves to this file have stopped.
        addToast(translateLabel(reason), 'error')
        return { status: 'conflict', reason, fileId: linkedId, contextKey }
      }
      // The linked file was deleted or access to it was revoked. Unlink it so the panel stops
      // offering "Update" and auto-save stops; never fall back to creating a file here.
      // 401 (credentials) and other failures keep the link: the file itself may be fine.
      const latest = get()
      if (
        linkedId &&
        err instanceof CloudRequestError &&
        (err.status === 403 || err.status === 404 || err.status === 410) &&
        getCloudContextKey() === contextKey &&
        generation === documentGeneration &&
        latest.cloudFileId === cloudFileId &&
        latest.cloudLink === cloudLink
      ) {
        retainCloudContext(null)
        set({ cloudFileId: null, cloudLink: null })
        const notice =
          'The cloud file was deleted or you no longer have access to it. This drawing was unlinked. Use Save to Cloud to save a new copy.'
        // Not quiet even for auto-save: the user must learn their background saves stopped.
        return failCloud(
          token,
          'Failed to save to cloud:',
          new Error(`${err.message}. ${translateLabel(notice)}`),
          false,
        )
      }
      return failCloud(token, 'Failed to save to cloud:', err, auto)
    }
  }

  /**
   * Apply a mutation to `document` via Immer, record patches for undo/redo.
   */
  function mutateDocument(
    description: string,
    recipe: (draft: DesignDocument) => void,
    selection?: { before: SelectionState; after: SelectionState },
  ) {
    if (get().readOnlyMode) return
    // A command can arrive while a silent preview occupies the next layer index.
    finishDrawing()
    const state = get()
    const [nextDoc, patches, inversePatches] = produceWithPatches(state.document, recipe)
    if (patches.length === 0) return // no-op

    const changed = rasterReferences(state.document)
    for (const id of rasterReferences(nextDoc)) {
      if (!changed.delete(id)) changed.add(id)
    }
    set({
      document: nextDoc,
      ...appendHistory(state, {
        description,
        patches,
        inversePatches,
        ...(changed.size ? { changedChunks: [...changed] } : {}),
        ...(selection ? { selectionBefore: selection.before, selectionAfter: selection.after } : {}),
      }),
      ...(selection ? { selection: selection.after } : {}),
    })

    broadcastChanges(patches, state.document, nextDoc)
  }

  // An edit and its Undo can share a millisecond. A peer must receive a strictly later
  // timestamp for the second value of the same property.
  let lastBroadcast = 0
  function broadcastChanges(patches: Patch[], before: DesignDocument, doc: DesignDocument) {
    const { collabProvider, crdtDocument } = get()
    if (!collabProvider || !crdtDocument) return
    for (const op of patchesToCollabOps(patches, collabProvider.clientId, doc, before)) {
      lastBroadcast = Math.max(lastBroadcast + 1, op.timestamp)
      op.timestamp = lastBroadcast
      collabProvider.broadcastOperation(op)
      crdtDocument.applyLocal(structuredClone(op))
    }
  }

  function findArtboard(doc: DesignDocument, artboardId: string): Artboard | undefined {
    return doc.artboards.find((a) => a.id === artboardId)
  }

  function findLayerIndex(artboard: Artboard, layerId: string): number {
    return artboard.layers.findIndex((l) => l.id === layerId)
  }

  /** Find the parent group of a layer, or null if it's at the top level. */
  function findParentGroup(layers: Layer[], layerId: string): GroupLayer | null {
    for (const layer of layers) {
      if (layer.type === 'group') {
        if (layer.children.some((c) => c.id === layerId)) return layer
        const found = findParentGroup(layer.children, layerId)
        if (found) return found
      }
    }
    return null
  }

  /** Run auto-layout on a group and all its ancestor auto-layout groups. */
  function runAutoLayoutOnGroup(artboard: Artboard, groupId: string): void {
    const group = findLayerDeep(artboard.layers, groupId) as GroupLayer | undefined
    if (!group || group.type !== 'group' || !group.autoLayout) return

    const bounds = computeLayerBounds(group.children)

    // Estimate group dimensions from existing children bounds or use a default
    let groupW = 0
    let groupH = 0
    for (const child of group.children) {
      const b = bounds.get(child.id)
      if (b) {
        groupW = Math.max(groupW, b.width)
        groupH = Math.max(groupH, b.height)
      }
    }
    // Add padding for minimum group size
    groupW = Math.max(groupW + group.autoLayout.paddingLeft + group.autoLayout.paddingRight, 100)
    groupH = Math.max(groupH + group.autoLayout.paddingTop + group.autoLayout.paddingBottom, 100)

    if (group.autoLayout.wrap && group.autoLayout.layoutMode !== 'grid') {
      if (group.autoLayout.direction === 'horizontal') groupW = group.autoLayout.wrapSize ?? artboard.width
      else groupH = group.autoLayout.wrapSize ?? artboard.height
    }
    applyAutoLayout(group, bounds, groupW, groupH)

    // Propagate up: if this group's parent is also an auto-layout group, re-run it
    const parent = findParentGroup(artboard.layers, groupId)
    if (parent && parent.autoLayout) {
      runAutoLayoutOnGroup(artboard, parent.id)
    }
  }

  return {
    // Initial state
    document: createDefaultDocument(),
    history: [],
    historyIndex: -1,
    viewport: {
      zoom: 1,
      panX: 0,
      panY: 0,
      artboardId: null,
      view3d: { enabled: false, rotX: -25, rotY: 35, spacing: 40 },
    },
    selection: { layerIds: [] },
    activeTool: 'select',
    selectedCommentId: null,
    showRulers: true,
    showGrid: false,
    snapEnabled: true,
    gridSize: 8,
    isDirty: false,
    filePath: null,
    pixelPreview: false,
    showExportModal: false,
    activeSnapLines: null,
    snapToGrid: true,
    snapToGuides: true,
    snapToLayers: true,
    snapToArtboard: true,
    snapToPixel: false,
    snapThreshold: 5,
    fingerDrawing: false,
    penStabilization: 0,
    touchMode: (() => {
      try {
        const stored = localStorage.getItem('crossdraw:touch-mode')
        if (stored !== null) return stored === 'true'
        // Auto-detect: only enable touch mode if the device has touch AND no fine pointer (mouse/trackpad)
        if (typeof window === 'undefined') return false
        const hasTouch = 'ontouchstart' in window || navigator.maxTouchPoints > 0
        const hasFinePointer = window.matchMedia?.('(pointer: fine)')?.matches ?? false
        return hasTouch && !hasFinePointer
      } catch {
        return false
      }
    })(),
    showInspectOverlay: false,
    showPrototypePlayer: false,
    prototypeStartArtboardId: null,
    prototypeMode: false,

    // AI
    showAIPanel: false,

    // Cloud storage
    cloudFileId: null,
    cloudLink: null,
    cloudSyncStatus: 'idle',

    // Collaboration
    collabProvider: null,
    collabPresences: [],
    crdtDocument: null,

    // Sharing
    readOnlyMode: false,

    // Dev mode
    devMode: false,
    devModeReadOnly: false,

    // Design variables
    activeModeIds: {},

    // Team libraries
    subscribedLibraries: [],

    // PNGtuber
    showPNGTuberPanel: false,

    // Quick Mask
    quickMaskActive: false,

    // Refine Edge
    refineEdgeActive: false,

    // Frame-by-frame animation
    animationPlaying: false,
    animationCurrentFrame: 0,
    animationFps: 12,

    // Infinite canvas tabs
    activeTabId: 'overview' as 'overview' | string,
    tabViewports: {} as Record<string, { zoom: number; panX: number; panY: number }>,

    // Document
    newDocument(opts) {
      prepareDocumentReplacement()
      set({
        document: createDefaultDocument(opts),
        cloudFileId: null,
        history: [],
        historyIndex: -1,
        selection: { layerIds: [] },
        isDirty: false,
        filePath: null,
        activeTabId: 'overview',
        viewport: { ...get().viewport, artboardId: null },
        tabViewports: {},
      })
    },

    assignRGBProfile(space) {
      const { metadata } = get().document
      if (get().readOnlyMode || (metadata.colorspace === space && !metadata.iccProfile)) return
      mutateDocument('Assign working profile', (draft) => {
        draft.metadata.colorspace = space
        delete draft.metadata.iccProfile
      })
    },

    setDocumentUnit(unit) {
      if ((get().document.metadata.unit ?? 'px') === unit) return
      mutateDocument('Change document units', (draft) => {
        draft.metadata.unit = unit
      })
    },

    // Artboard
    addArtboard(name, width, height) {
      mutateDocument(`Add artboard "${name}"`, (draft) => {
        const lastArtboard = draft.artboards[draft.artboards.length - 1]
        const x = lastArtboard ? lastArtboard.x + lastArtboard.width + 100 : 0
        draft.artboards.push({
          id: uuid(),
          name,
          x,
          y: 0,
          width,
          height,
          backgroundColor: '#ffffff',
          layers: [],
        })
      })
    },

    deleteArtboard(id) {
      // If deleting the active infinite artboard tab, switch back to overview
      if (get().activeTabId === id) {
        get().switchTab('overview')
      }
      mutateDocument('Delete artboard', (draft) => {
        draft.artboards = draft.artboards.filter((a) => a.id !== id)
      })
    },

    resizeArtboard(id, width, height) {
      mutateDocument('Resize artboard', (draft) => {
        const artboard = findArtboard(draft, id)
        if (artboard) {
          const newWidth = Math.max(1, width)
          const newHeight = Math.max(1, height)
          for (const layer of artboard.layers) {
            if (!layer.constraints) continue
            const transform = applyConstraints(
              layer,
              layer.constraints,
              artboard.width,
              artboard.height,
              newWidth,
              newHeight,
            )
            Object.assign(layer.transform, transform)
          }
          artboard.width = newWidth
          artboard.height = newHeight
          for (const layer of artboard.layers) {
            if (layer.type === 'group' && layer.autoLayout?.wrap && !layer.autoLayout.wrapSize)
              runAutoLayoutOnGroup(artboard, layer.id)
          }
        }
      })
    },

    moveArtboard(id, x, y) {
      mutateDocument('Move artboard', (draft) => {
        const artboard = findArtboard(draft, id)
        if (artboard) {
          artboard.x = x
          artboard.y = y
        }
      })
    },

    setArtboardBackground(id, color) {
      mutateDocument('Set artboard background', (draft) => {
        const artboard = findArtboard(draft, id)
        if (artboard) artboard.backgroundColor = color
      })
    },

    // Layer
    editInk(artboardId, groupId, description, edit, selectedPath) {
      const after: SelectionState = { layerIds: [groupId] }
      if (selectedPath) after.pathIds = [selectedPath]
      mutateDocument(
        description,
        (draft) => {
          const group = findArtboard(draft, artboardId)?.layers.find((l) => l.id === groupId)
          if (group?.type === 'group' && group.inkLayer && group.visible && !group.locked) edit(group.children)
        },
        { before: get().selection, after },
      )
    },

    applyBooleanResult(artboardId, inputs, result) {
      const before = get().selection
      mutateDocument(
        result.name,
        (draft) => {
          const board = findArtboard(draft, artboardId)
          if (!board) return
          const remaining = board.layers.filter((layer) => !inputs.includes(layer.id))
          if (remaining.length + inputs.length !== board.layers.length) return
          board.layers = remaining
          board.layers.push(result)
        },
        { before, after: { layerIds: [result.id] } },
      )
    },

    addLayer(artboardId, layer, selectionBefore, beforeLayerId) {
      mutateDocument(
        `Add layer "${layer.name}"`,
        (draft) => {
          const artboard = findArtboard(draft, artboardId)
          if (!artboard) return
          if (beforeLayerId) {
            const index = artboard.layers.findIndex((l) => l.id === beforeLayerId)
            if (index < 0) throw new Error('Missing reference layer')
            artboard.layers.splice(index, 0, layer)
          } else artboard.layers.push(layer)
        },
        selectionBefore ? { before: selectionBefore, after: { layerIds: [layer.id] } } : undefined,
      )
    },

    addLayerSilent(artboardId, layer) {
      const doc = produce(get().document, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.layers.push(layer)
      })
      set({ document: doc })
    },

    removeLayerSilent(artboardId, layerId) {
      const doc = produce(get().document, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.layers = artboard.layers.filter((l) => l.id !== layerId)
      })
      set({ document: doc })
    },

    importLayersToArtboard(artboardId, layers, selectionBefore) {
      if (layers.length === 0) return
      mutateDocument(
        selectionBefore ? 'Paste layers' : `Import ${layers.length} layer${layers.length !== 1 ? 's' : ''}`,
        (draft) => {
          findArtboard(draft, artboardId)?.layers.push(...layers)
        },
        selectionBefore ? { before: selectionBefore, after: { layerIds: layers.map((l) => l.id) } } : undefined,
      )
    },

    deleteSelectedLayers(artboardId, operation) {
      const before = get().selection
      mutateDocument(
        `${operation} layers`,
        (draft) => {
          const board = findArtboard(draft, artboardId)
          if (board) board.layers = board.layers.filter((layer) => !before.layerIds.includes(layer.id))
        },
        { before, after: { layerIds: [] } },
      )
    },

    deleteLayer(artboardId, layerId) {
      mutateDocument('Delete layer', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) {
          artboard.layers = artboard.layers.filter((l) => l.id !== layerId)
        }
      })
    },

    updateLayer(artboardId, layerId, updates) {
      mutateDocument('Update layer', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        // Try top-level first, then deep search
        const idx = findLayerIndex(artboard, layerId)
        if (idx !== -1) {
          Object.assign(artboard.layers[idx]!, updates)
        } else {
          const layer = findLayerDeep(artboard.layers, layerId)
          if (layer) Object.assign(layer, updates)
        }
        // Re-run auto-layout on parent group if this layer is inside one
        const parent = findParentGroup(artboard.layers, layerId)
        if (parent && parent.autoLayout) {
          runAutoLayoutOnGroup(artboard, parent.id)
        }
      })
    },

    updateLayerSilent(artboardId, layerId, updates) {
      const doc = produce(get().document, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const idx = findLayerIndex(artboard, layerId)
        if (idx !== -1) {
          Object.assign(artboard.layers[idx]!, updates)
        } else {
          const layer = findLayerDeep(artboard.layers, layerId)
          if (layer) Object.assign(layer, updates)
        }
        // Re-run auto-layout on parent group if this layer is inside one
        const parent = findParentGroup(artboard.layers, layerId)
        if (parent && parent.autoLayout) {
          runAutoLayoutOnGroup(artboard, parent.id)
        }
      })
      set({ document: doc })
    },

    setLayerVisibility(artboardId, layerId, visible) {
      mutateDocument(visible ? 'Show layer' : 'Hide layer', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (layer) layer.visible = visible
      })
    },

    setLayerLocked(artboardId, layerId, locked) {
      mutateDocument(locked ? 'Lock layer' : 'Unlock layer', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (layer) layer.locked = locked
      })
    },

    setLayerOpacity(artboardId, layerId, opacity) {
      mutateDocument('Set layer opacity', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (layer) layer.opacity = opacity
      })
    },

    setLayerBlendMode(artboardId, layerId, mode) {
      mutateDocument('Set blend mode', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (layer) layer.blendMode = mode
      })
    },

    reorderLayer(artboardId, layerId, newIndex) {
      mutateDocument('Reorder layer', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const idx = findLayerIndex(artboard, layerId)
        if (idx === -1) return
        const [layer] = artboard.layers.splice(idx, 1)
        artboard.layers.splice(newIndex, 0, layer!)
      })
    },

    moveLayerToGroup(artboardId, layerId, groupId) {
      mutateDocument('Move layer into group', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const idx = findLayerIndex(artboard, layerId)
        if (idx === -1) return
        const group = artboard.layers.find((l) => l.id === groupId)
        if (!group || group.type !== 'group') return
        // Prevent circular: can't move a group into itself or its descendants
        if (layerId === groupId) return
        const layer = artboard.layers[idx]!
        if (layer.type === 'group') {
          const containsGroup = (g: GroupLayer, targetId: string): boolean => {
            for (const c of g.children) {
              if (c.id === targetId) return true
              if (c.type === 'group' && containsGroup(c as GroupLayer, targetId)) return true
            }
            return false
          }
          if (containsGroup(layer as GroupLayer, groupId)) return
        }
        const [removed] = artboard.layers.splice(idx, 1)
        group.children.push(removed!)
        // Re-run auto-layout on the target group if it has auto-layout
        if (group.autoLayout) {
          runAutoLayoutOnGroup(artboard, groupId)
        }
      })
    },

    moveLayerOutOfGroup(artboardId, layerId, groupId, targetIndex) {
      mutateDocument('Move layer out of group', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const group = artboard.layers.find((l) => l.id === groupId)
        if (!group || group.type !== 'group') return
        const childIdx = group.children.findIndex((c) => c.id === layerId)
        if (childIdx === -1) return
        const [removed] = group.children.splice(childIdx, 1)
        artboard.layers.splice(targetIndex, 0, removed!)
        // Re-run auto-layout on the source group if it has auto-layout
        if (group.autoLayout) {
          runAutoLayoutOnGroup(artboard, groupId)
        }
      })
    },

    insertScaledCopy(source, digest, result) {
      const state = get()
      const board = getActiveArtboard()
      if (
        !board ||
        state.readOnlyMode ||
        state.selection.layerIds.length !== 1 ||
        state.selection.layerIds[0] !== source.id ||
        source.locked ||
        !source.visible ||
        source.mask ||
        source.cropRegion ||
        !board.layers.includes(source)
      )
        return false
      const original = getRasterData(source.imageChunkId)
      if (!original || checksum(original.data) !== digest) return false
      const copy: RasterLayer = {
        ...source,
        id: uuid(),
        name: source.name + ' (resized)',
        width: result.width,
        height: result.height,
        imageChunkId: uuid(),
        meshWarp: undefined,
      }
      storeRasterData(copy.imageChunkId, result)
      const index = board.layers.indexOf(source)
      mutateDocument(
        'Content-aware scale',
        (draft) => {
          const target = findArtboard(draft, board.id)!
          target.layers[index]!.visible = false
          target.layers.splice(index + 1, 0, copy)
        },
        { before: state.selection, after: { layerIds: [copy.id] } },
      )
      return true
    },

    duplicateLayer(artboardId, layerId) {
      const state = get()
      const board = findArtboard(state.document, artboardId)
      if (!board || state.readOnlyMode) return
      const ids = new Set(Array.isArray(layerId) ? layerId : [layerId])
      const originals = board.layers.filter((layer) => ids.has(layer.id))
      if (!originals.length) return
      const copies = copyLayerTree(originals, 'duplicate')
      for (const copy of copies) copy.name += ' Copy'
      mutateDocument(
        'Duplicate layer',
        (draft) => {
          const target = findArtboard(draft, artboardId)!
          for (let i = copies.length - 1; i >= 0; i--) {
            target.layers.splice(findLayerIndex(target, originals[i]!.id) + 1, 0, copies[i]!)
          }
        },
        { before: state.selection, after: { layerIds: copies.map((copy) => copy.id) } },
      )
    },

    // Path
    addPath(artboardId, layerId, path) {
      mutateDocument('Add path', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer && layer.type === 'vector') {
          layer.paths.push(path)
        }
      })
    },

    updatePath(artboardId, layerId, pathId, updates) {
      mutateDocument('Update path', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer && layer.type === 'vector') {
          const path = layer.paths.find((p) => p.id === pathId)
          if (path) Object.assign(path, updates)
        }
      })
    },

    addSegmentToPath(artboardId, layerId, pathId, segment) {
      mutateDocument('Add segment', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer && layer.type === 'vector') {
          const path = layer.paths.find((p) => p.id === pathId)
          if (path) path.segments.push(segment)
        }
      })
    },

    // Fill/stroke
    setFill(artboardId, layerId, fill) {
      mutateDocument('Set fill', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (layer && layer.type === 'vector') {
          layer.fill = fill
        }
      })
    },

    setStroke(artboardId, layerId, stroke) {
      mutateDocument('Set stroke', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (layer && layer.type === 'vector') {
          layer.stroke = stroke
        }
      })
    },

    setFillForLayers(artboardId, layerIds, fill) {
      if (layerIds.length === 0) return
      mutateDocument(layerIds.length > 1 ? `Set fill (${layerIds.length})` : 'Set fill', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        for (const id of layerIds) {
          const layer = findLayerDeep(artboard.layers, id)
          if (layer && layer.type === 'vector') layer.fill = fill
        }
      })
    },

    setStrokeForLayers(artboardId, layerIds, stroke) {
      if (layerIds.length === 0) return
      mutateDocument(layerIds.length > 1 ? `Set stroke (${layerIds.length})` : 'Set stroke', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        for (const id of layerIds) {
          const layer = findLayerDeep(artboard.layers, id)
          if (layer && layer.type === 'vector') layer.stroke = stroke
        }
      })
    },

    translateLayersBatch(artboardId, updates) {
      if (updates.length === 0) return
      mutateDocument(updates.length > 1 ? `Move ${updates.length} layers` : 'Move layer', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        for (const u of updates) {
          const layer = findLayerDeep(artboard.layers, u.layerId)
          if (layer) layer.transform = u.transform
        }
      })
    },

    translateLayersBatchSilent(artboardId, updates) {
      if (updates.length === 0) return
      const doc = produce(get().document, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        for (const u of updates) {
          const layer = findLayerDeep(artboard.layers, u.layerId)
          if (layer) layer.transform = u.transform
        }
      })
      set({ document: doc })
    },

    updateLayersBatch(artboardId, items, description) {
      if (items.length === 0) return
      mutateDocument(
        description ?? (items.length > 1 ? `Transform ${items.length} layers` : 'Transform layer'),
        (draft) => {
          const artboard = findArtboard(draft, artboardId)
          if (!artboard) return
          for (const item of items) {
            const layer = findLayerDeep(artboard.layers, item.layerId)
            if (layer) Object.assign(layer, item.updates)
          }
        },
      )
    },

    updateLayersBatchSilent(artboardId, items) {
      if (items.length === 0) return
      const doc = produce(get().document, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        for (const item of items) {
          const layer = findLayerDeep(artboard.layers, item.layerId)
          if (layer) Object.assign(layer, item.updates)
        }
      })
      set({ document: doc })
    },

    // Effects
    addEffect(artboardId, layerId, effect) {
      mutateDocument('Add effect', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer) (layer.effects ??= []).push(effect)
      })
    },

    removeEffect(artboardId, layerId, effectId) {
      mutateDocument('Remove effect', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer) {
          layer.effects = (layer.effects ?? []).filter((e) => e.id !== effectId)
        }
      })
    },

    updateEffect(artboardId, layerId, effectId, updates) {
      mutateDocument('Update effect', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (!layer) return
        const effect = (layer.effects ?? []).find((e) => e.id === effectId)
        if (effect) Object.assign(effect, updates)
      })
    },

    // Groups
    groupLayers(artboardId, layerIds) {
      mutateDocument('Group layers', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || layerIds.length < 2) return

        const indices = layerIds
          .map((id) => artboard.layers.findIndex((l) => l.id === id))
          .filter((i) => i !== -1)
          .sort((a, b) => a - b)

        if (indices.length < 2) return

        const children = indices.map((i) => artboard.layers[i]!)
        const group: GroupLayer = {
          id: uuid(),
          name: 'Group',
          type: 'group',
          visible: true,
          locked: false,
          opacity: 1,
          blendMode: 'normal',
          transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
          effects: [],
          children: [...children],
        }

        // Remove grouped layers (reverse order to keep indices stable)
        for (let i = indices.length - 1; i >= 0; i--) {
          artboard.layers.splice(indices[i]!, 1)
        }
        // Insert group at position of the first selected layer
        artboard.layers.splice(indices[0]!, 0, group)
      })
    },

    ungroupLayer(artboardId, groupId) {
      mutateDocument('Ungroup', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const idx = artboard.layers.findIndex((l) => l.id === groupId)
        if (idx === -1) return
        const group = artboard.layers[idx]!
        if (group.type !== 'group') return
        // Replace group with its children
        artboard.layers.splice(idx, 1, ...group.children)
      })
    },

    // Adjustment layers
    addAdjustmentLayer(artboardId, adjustmentType) {
      const defaults: Record<AdjustmentParams['adjustmentType'], AdjustmentParams> = {
        levels: { adjustmentType: 'levels', params: { blackPoint: 0, whitePoint: 255, gamma: 1 } },
        curves: {
          adjustmentType: 'curves',
          params: {
            points: [
              [0, 0],
              [128, 128],
              [255, 255],
            ],
          },
        },
        'hue-sat': { adjustmentType: 'hue-sat', params: { hue: 0, saturation: 0, lightness: 0 } },
        'color-balance': { adjustmentType: 'color-balance', params: { shadows: 0, midtones: 0, highlights: 0 } },
      }
      const adj = defaults[adjustmentType]!
      const layer: AdjustmentLayer = {
        id: uuid(),
        name: `${adjustmentType} adjustment`,
        type: 'adjustment',
        visible: true,
        locked: false,
        opacity: 1,
        blendMode: 'normal',
        transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
        effects: [],
        ...adj,
      }
      mutateDocument(`Add ${adjustmentType} adjustment`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.layers.push(layer)
      })
    },

    // Filter layers
    addFilterLayer(artboardId, filterKind, customParams) {
      const filterDefaults: Record<string, FilterParams> = {
        // Adjustment types
        levels: { kind: 'levels', blackPoint: 0, whitePoint: 255, gamma: 1 },
        curves: {
          kind: 'curves',
          points: [
            [0, 0],
            [128, 128],
            [255, 255],
          ],
        },
        'hue-sat': { kind: 'hue-sat', hue: 0, saturation: 0, lightness: 0 },
        'color-balance': { kind: 'color-balance', shadows: 0, midtones: 0, highlights: 0 },
        'gradient-map': { kind: 'gradient-map', color: '#17203b', endColor: '#ffe8bd' },
        'photo-filter': { kind: 'photo-filter', color: '#ec8a33', density: 30, preserveLuminosity: true },
        'selective-color': { kind: 'selective-color', ...defaultSelectiveColorParams() },
        lut: {
          kind: 'lut',
          size: 2,
          lutData: [0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0, 0, 0, 1, 1, 0, 1, 0, 1, 1, 1, 1, 1],
        },
        // Effect types
        blur: { kind: 'blur', radius: 4, quality: 'medium' },
        shadow: { kind: 'shadow', offsetX: 4, offsetY: 4, blurRadius: 8, spread: 0, color: '#00000088', opacity: 0.5 },
        glow: { kind: 'glow', radius: 8, spread: 0, color: '#ffcc0088', opacity: 0.8 },
        'inner-shadow': {
          kind: 'inner-shadow',
          offsetX: 2,
          offsetY: 2,
          blurRadius: 6,
          color: '#00000088',
          opacity: 0.5,
        },
        'background-blur': { kind: 'background-blur', radius: 10 },
        'progressive-blur': {
          kind: 'progressive-blur',
          direction: 'linear',
          angle: 90,
          startRadius: 0,
          endRadius: 20,
          startPosition: 0,
          endPosition: 1,
        },
        noise: { kind: 'noise', noiseType: 'gaussian', amount: 25, monochrome: false, seed: 0 },
        sharpen: { kind: 'sharpen', amount: 50, radius: 1, threshold: 0 },
        'motion-blur': { kind: 'motion-blur', angle: 0, distance: 10 },
        'radial-blur': { kind: 'radial-blur', centerX: 0.5, centerY: 0.5, amount: 10 },
        'color-adjust': { kind: 'color-adjust', adjustType: 'posterize', levels: 4 },
        wave: { kind: 'wave', amplitudeX: 10, amplitudeY: 10, frequencyX: 0.05, frequencyY: 0.05 },
        twirl: { kind: 'twirl', angle: 45, radius: 100 },
        pinch: { kind: 'pinch', amount: 0.5 },
        spherize: { kind: 'spherize', amount: 0.5 },
        distort: { kind: 'distort', distortType: 'warp', intensity: 0.5, scale: 1 },
      }

      const defaults = filterDefaults[filterKind]
      if (!defaults) return

      const filterParams: FilterParams = customParams ? ({ ...defaults, ...customParams } as FilterParams) : defaults
      const layer: FilterLayer = {
        id: uuid(),
        name: `${filterKind} filter`,
        type: 'filter',
        visible: true,
        locked: false,
        opacity: 1,
        blendMode: 'normal',
        transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
        effects: [],
        filterParams,
      }
      mutateDocument(`Add ${filterKind} filter`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.layers.push(layer)
      })
    },

    addFillLayer(artboardId, fillType, opts) {
      const nameMap = { solid: 'Solid Color Fill', gradient: 'Gradient Fill', pattern: 'Pattern Fill' }
      const layer: FillLayer = {
        id: uuid(),
        name: nameMap[fillType] ?? 'Fill',
        type: 'fill',
        visible: true,
        locked: false,
        opacity: 1,
        blendMode: 'normal',
        transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
        effects: [],
        fillType,
        color: opts?.color ?? (fillType === 'solid' ? '#ffffff' : undefined),
        gradient: opts?.gradient,
        patternScale: opts?.patternScale ?? (fillType === 'pattern' ? 1 : undefined),
        patternImageId: opts?.patternImageId,
      }
      mutateDocument(`Add ${nameMap[fillType]}`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.layers.push(layer)
      })
    },

    addCloneLayer(artboardId, sourceLayerId, offsetX, offsetY) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard) return
      const sourceLayers = artboard.layers
      const source = findLayerDeep(sourceLayers, sourceLayerId)
      if (!source) return

      const layer: CloneLayer = {
        id: uuid(),
        name: `Clone of ${source.name}`,
        type: 'clone',
        visible: true,
        locked: false,
        opacity: 1,
        blendMode: 'normal',
        transform: {
          x: source.transform.x + (offsetX ?? 20),
          y: source.transform.y + (offsetY ?? 20),
          scaleX: 1,
          scaleY: 1,
          rotation: 0,
        },
        effects: [],
        sourceLayerId,
        offsetX: offsetX ?? 20,
        offsetY: offsetY ?? 20,
      }
      mutateDocument(`Clone layer "${source.name}"`, (draft) => {
        const ab = findArtboard(draft, artboardId)
        if (ab) ab.layers.push(layer)
      })
    },

    // Smart objects
    convertToSmartObject(artboardId, layerId, rendered) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard) return
      const source = artboard.layers.find((l) => l.id === layerId)
      if (!source || source.locked || state.readOnlyMode) return

      if (!rendered && source.type !== 'raster') {
        if (source.type !== 'vector' || source.paths.length)
          throw new Error('Render the artwork before converting it to an embedded image.')
        rendered = new ImageData(artboard.width, artboard.height)
      }
      let smartObj = createSmartObject(source)
      if (rendered) {
        smartObj = updateSmartObject(smartObj, imageDataToBase64(rendered), rendered.width, rendered.height)
        smartObj.transform = { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 }
        smartObj.effects = []
        smartObj.mask = undefined
      }
      if (source.type === 'raster' && !smartObj.embeddedData?.data) throw new Error('Missing smart object source')
      smartObj.id = source.id

      mutateDocument(`Convert "${source.name}" to Smart Object`, (draft) => {
        const ab = findArtboard(draft, artboardId)
        if (!ab) return
        const idx = ab.layers.findIndex((l) => l.id === layerId)
        if (idx >= 0) {
          ab.layers.splice(idx, 1, smartObj as SmartObjectLayer)
        }
      })
    },

    rasterizeSmartObject(artboardId, layerId) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard) return
      const source = artboard.layers.find((l) => l.id === layerId)
      if (!source || source.type !== 'smart-object' || source.locked || state.readOnlyMode) return

      const rasterLayer = rasterizeToRasterLayer(source as SmartObjectLayer)
      rasterLayer.id = source.id

      mutateDocument(`Rasterize Smart Object "${source.name}"`, (draft) => {
        const ab = findArtboard(draft, artboardId)
        if (!ab) return
        const idx = ab.layers.findIndex((l) => l.id === layerId)
        if (idx >= 0) {
          ab.layers.splice(idx, 1, rasterLayer)
        }
      })
    },

    // Masks
    setLayerMask(artboardId, layerId, mask) {
      mutateDocument('Set layer mask', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer) layer.mask = mask
      })
    },

    removeLayerMask(artboardId, layerId) {
      mutateDocument('Remove layer mask', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = artboard.layers.find((l) => l.id === layerId)
        if (layer) delete layer.mask
      })
    },

    // Selection
    selectLayer(layerId, multiselect = false) {
      // End text editing if selecting a different layer
      const textState = getTextEditState()
      if (textState.active && textState.layerId !== layerId) {
        endTextEdit()
      }
      set((state) => ({
        selection: {
          layerIds: multiselect
            ? state.selection.layerIds.includes(layerId)
              ? state.selection.layerIds.filter((id) => id !== layerId)
              : [...state.selection.layerIds, layerId]
            : [layerId],
        },
      }))
    },

    deselectAll() {
      // End text editing when deselecting all layers
      if (getTextEditState().active) {
        endTextEdit()
      }
      set({ selection: { layerIds: [] } })
    },

    // Viewport
    setZoom(zoom) {
      set({ viewport: { ...get().viewport, zoom: Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom)) } })
    },

    setPan(x, y) {
      set({ viewport: { ...get().viewport, panX: x, panY: y } })
    },

    toggleView3D() {
      const vp = get().viewport
      set({ viewport: { ...vp, view3d: { ...vp.view3d, enabled: !vp.view3d.enabled } } })
    },

    setView3DRotation(rotX: number, rotY: number) {
      const vp = get().viewport
      set({ viewport: { ...vp, view3d: { ...vp.view3d, rotX, rotY } } })
    },

    setView3DSpacing(spacing: number) {
      const vp = get().viewport
      set({ viewport: { ...vp, view3d: { ...vp.view3d, spacing } } })
    },

    zoomToFit(viewportWidth, viewportHeight) {
      const artboard = getActiveArtboard()
      if (!artboard || viewportWidth <= 0 || viewportHeight <= 0) return
      // Account for ruler gutter (20px on each axis) when rulers are visible
      const rulerSize = get().showRulers ? 20 : 0
      const availW = viewportWidth - rulerSize
      const availH = viewportHeight - rulerSize
      if (availW <= 0 || availH <= 0) return

      let fitW: number, fitH: number, fitX: number, fitY: number
      if (artboard.isInfinite) {
        // For infinite artboards, zoom to fit layer content bounds
        const bounds = getInfiniteArtboardBounds(artboard)
        fitW = bounds.width
        fitH = bounds.height
        fitX = bounds.offsetX
        fitY = bounds.offsetY
      } else {
        fitW = artboard.width
        fitH = artboard.height
        fitX = artboard.x
        fitY = artboard.y
      }

      const scale = Math.min((availW * 0.8) / fitW, (availH * 0.8) / fitH, MAX_ZOOM)
      const panX = rulerSize + (availW - fitW * scale) / 2 - fitX * scale
      const panY = rulerSize + (availH - fitH * scale) / 2 - fitY * scale
      set({ viewport: { ...get().viewport, zoom: scale, panX, panY } })
    },

    setActiveTool(tool) {
      // End text editing when switching away from text tool
      if (tool !== 'text' && tool !== 'frame-text' && getTextEditState().active) {
        endTextEdit()
      }
      if (tool !== 'eraser') endEraserStroke()
      if (tool !== 'brush') endStroke()
      if (tool !== 'smudge') endSmudgeStroke()
      if (tool !== 'mixer-brush') endMixerStroke()
      if (tool !== 'pencil' && isPencilDrawing()) {
        endPencilStroke()
      }
      set({ activeTool: tool, activeSnapLines: null })
    },

    toggleRulers() {
      set({ showRulers: !get().showRulers })
    },
    toggleGrid() {
      set({ showGrid: !get().showGrid })
    },
    toggleSnap() {
      set({ snapEnabled: !get().snapEnabled })
    },
    setGridSize(size) {
      set({ gridSize: Math.max(1, size) })
    },

    addGuide(artboardId, axis, position) {
      if (!Number.isFinite(position)) throw new Error('Guide position must be finite')
      mutateDocument('Add guide', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        if (!artboard.guides) artboard.guides = { horizontal: [], vertical: [] }
        artboard.guides[axis].push(position)
      })
    },

    removeGuide(artboardId, axis, index) {
      mutateDocument('Remove guide', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard?.guides) return
        if (!Number.isInteger(index) || index < 0 || index >= artboard.guides[axis].length) {
          throw new RangeError('Invalid guide index')
        }
        artboard.guides[axis].splice(index, 1)
      })
    },

    updateGuide(artboardId, axis, index, position) {
      if (!Number.isFinite(position)) throw new Error('Guide position must be finite')
      mutateDocument('Move guide', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard?.guides) return
        if (!Number.isInteger(index) || index < 0 || index >= artboard.guides[axis].length) {
          throw new RangeError('Invalid guide index')
        }
        artboard.guides[axis][index] = position
      })
    },

    clearGuides(artboardId) {
      mutateDocument('Clear all guides', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        artboard.guides = { horizontal: [], vertical: [] }
      })
    },

    // Undo/redo
    undo() {
      if (isEraserDrawing()) return cancelEraserStroke()
      if (isBrushDrawing()) return cancelBrushStroke()
      if (isSmudgeDrawing()) return endSmudgeStroke(true)
      if (isMixerDrawing()) return endMixerStroke(true)
      // The in-progress stroke is not in history yet, so undo retracts just that stroke
      if (isPencilDrawing()) {
        cancelPencilStroke()
        return
      }
      const { history, historyIndex, document } = get()
      if (historyIndex < 0) return
      const entry = history[historyIndex]!
      let nextDoc = document
      if (entry.patches.length > 0) {
        nextDoc = applyPatches(document, entry.inversePatches)
      }
      if (entry.rasterBeforeId != null) {
        applyRasterSnapshot(entry.rasterBeforeId)
        // Force new document reference so viewport re-renders
        if (nextDoc === document) nextDoc = { ...document }
      }
      set({
        document: nextDoc,
        historyIndex: historyIndex - 1,
        isDirty: true,
        ...(entry.selectionBefore ? { selection: entry.selectionBefore } : {}),
      })
      broadcastChanges(entry.inversePatches, document, nextDoc)
    },

    redo() {
      endSmudgeStroke(true)
      endMixerStroke(true)
      cancelEraserStroke()
      cancelBrushStroke()
      // Redo patches address layer indices of the pre-stroke document, which the preview shifts
      cancelPencilStroke()
      const { history, historyIndex, document } = get()
      if (historyIndex >= history.length - 1) return
      const entry = history[historyIndex + 1]!
      let nextDoc = document
      if (entry.patches.length > 0) {
        nextDoc = applyPatches(document, entry.patches)
      }
      if (entry.rasterAfterId != null) {
        applyRasterSnapshot(entry.rasterAfterId)
        if (nextDoc === document) nextDoc = { ...document }
      }
      set({
        document: nextDoc,
        historyIndex: historyIndex + 1,
        isDirty: true,
        ...(entry.selectionAfter ? { selection: entry.selectionAfter } : {}),
      })
      broadcastChanges(entry.patches, document, nextDoc)
    },

    canUndo() {
      return get().historyIndex >= 0
    },

    canRedo() {
      const { history, historyIndex } = get()
      return historyIndex < history.length - 1
    },

    pushRasterHistory(description, chunkId, beforeData, afterData) {
      const state = get()
      // Compute dirty bounding box from the diff
      const bbox = computeDirtyBBox(beforeData, afterData)
      if (!bbox) return // no pixels changed

      const beforeId = storeSnapshot(extractRegion(chunkId, beforeData, bbox))
      const afterId = storeSnapshot(extractRegion(chunkId, afterData, bbox))

      set({
        // Pixel buffers live outside Immer, but the viewport still needs to repaint on commit.
        document: { ...state.document },
        ...appendHistory(state, {
          description,
          patches: [],
          inversePatches: [],
          rasterBeforeId: beforeId,
          rasterAfterId: afterId,
        }),
      })
    },

    setDirty(dirty) {
      set({ isDirty: dirty })
    },

    save: () => saveFile('save'),
    saveAs: () => saveFile('as'),
    saveCopy: () => saveFile('copy'),

    togglePixelPreview() {
      set({ pixelPreview: !get().pixelPreview })
    },

    setShowInspectOverlay(show: boolean) {
      set({ showInspectOverlay: show })
    },

    setActiveSnapLines(lines) {
      set({ activeSnapLines: lines })
    },

    toggleSnapToGrid() {
      set({ snapToGrid: !get().snapToGrid })
    },
    toggleSnapToGuides() {
      set({ snapToGuides: !get().snapToGuides })
    },
    toggleSnapToLayers() {
      set({ snapToLayers: !get().snapToLayers })
    },
    toggleSnapToArtboard() {
      set({ snapToArtboard: !get().snapToArtboard })
    },
    toggleSnapToPixel() {
      set({ snapToPixel: !get().snapToPixel })
    },
    setSnapThreshold(px) {
      set({ snapThreshold: Math.max(1, Math.min(20, Math.round(px))) })
    },

    openExportModal() {
      set({ showExportModal: true })
    },
    closeExportModal() {
      set({ showExportModal: false })
    },

    addSlice(artboardId, slice) {
      mutateDocument('Add slice', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) {
          if (!artboard.slices) artboard.slices = []
          artboard.slices.push(slice)
        }
      })
    },

    removeSlice(artboardId, sliceId) {
      mutateDocument('Remove slice', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard && artboard.slices) {
          artboard.slices = artboard.slices.filter((s) => s.id !== sliceId)
        }
      })
    },

    updateSlice(artboardId, sliceId, updates) {
      mutateDocument('Update slice', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard && artboard.slices) {
          const slice = artboard.slices.find((s) => s.id === sliceId)
          if (slice) Object.assign(slice, updates)
        }
      })
    },

    toggleTouchMode() {
      const next = !get().touchMode
      set({ touchMode: next })
      try {
        localStorage.setItem('crossdraw:touch-mode', String(next))
      } catch {}
      // Toggle CSS class on root element
      if (typeof document !== 'undefined') {
        document.documentElement.classList.toggle('touch-mode', next)
      }
    },

    // Symbols
    detachInstance(artboardId, instanceId) {
      const state = get()
      const board = findArtboard(state.document, artboardId)
      if (!board || state.readOnlyMode) return
      const instance = findLayerDeep(board.layers, instanceId)
      if (instance?.type !== 'symbol-instance' || instance.locked) return
      const group = detachedInstance(instance, state.document.symbols ?? [])
      mutateDocument('Detach symbol instance', (draft) => {
        const artboard = findArtboard(draft, artboardId)!
        const siblings = findParentGroup(artboard.layers, instanceId)?.children ?? artboard.layers
        siblings[siblings.findIndex((l) => l.id === instanceId)] = group
      })
    },

    createSymbolDefinition(name, layerIds) {
      const state = get()
      // Find the active artboard
      const artboardId = state.viewport.artboardId
      const artboard = state.document.artboards.find((a) => a.id === artboardId) ?? getActiveArtboard()
      if (!artboard) return

      // Collect selected layers from the artboard
      const selectedLayers = layerIds
        .map((id) => artboard.layers.find((l) => l.id === id))
        .filter((l): l is Layer => l != null)
      if (selectedLayers.length === 0) return

      // Compute bounding box from selected layers
      let minX = Infinity,
        minY = Infinity,
        maxX = -Infinity,
        maxY = -Infinity
      for (const layer of selectedLayers) {
        const lx = layer.transform.x
        const ly = layer.transform.y
        let lw = 100
        let lh = 100
        if (layer.type === 'vector' && layer.shapeParams) {
          lw = layer.shapeParams.width
          lh = layer.shapeParams.height
        } else if (layer.type === 'raster') {
          lw = layer.width
          lh = layer.height
        } else if (layer.type === 'text') {
          lw = layer.fontSize * (layer.text.length || 1) * 0.6
          lh = layer.fontSize * layer.lineHeight
        }
        if (lx < minX) minX = lx
        if (ly < minY) minY = ly
        if (lx + lw > maxX) maxX = lx + lw
        if (ly + lh > maxY) maxY = ly + lh
      }

      const symbolId = uuid()
      // Deep-clone the layers so the symbol definition is independent
      const clonedLayers: Layer[] = JSON.parse(JSON.stringify(selectedLayers))

      const symbolDef: SymbolDefinition = {
        id: symbolId,
        name,
        layers: clonedLayers,
        width: Math.max(1, maxX - minX),
        height: Math.max(1, maxY - minY),
      }

      mutateDocument(`Create symbol "${name}"`, (draft) => {
        if (!draft.symbols) draft.symbols = []
        draft.symbols.push(symbolDef)
      })
    },

    deleteSymbolDefinition(symbolId) {
      mutateDocument('Delete symbol', (draft) => {
        if (!draft.symbols) return
        draft.symbols = draft.symbols.filter((s) => s.id !== symbolId)
      })
    },

    createSymbolInstance(artboardId, symbolId) {
      const state = get()
      const symbolDef = (state.document.symbols ?? []).find((s) => s.id === symbolId)
      if (!symbolDef) return

      const instanceLayer: SymbolInstanceLayer = {
        id: uuid(),
        name: `${symbolDef.name} Instance`,
        type: 'symbol-instance',
        visible: true,
        locked: false,
        opacity: 1,
        blendMode: 'normal',
        transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
        effects: [],
        symbolId,
      }

      mutateDocument(`Insert symbol "${symbolDef.name}"`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.layers.push(instanceLayer)
      })
    },

    renameSymbol(symbolId, name) {
      mutateDocument(`Rename symbol to "${name}"`, (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (sym) sym.name = name
      })
    },

    addComponentProperty(symbolId, prop) {
      mutateDocument(`Add component property "${prop.name}"`, (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (!sym) return
        if (!sym.componentProperties) sym.componentProperties = []
        sym.componentProperties.push(prop)
      })
    },

    removeComponentProperty(symbolId, propId) {
      mutateDocument('Remove component property', (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (!sym || !sym.componentProperties) return
        sym.componentProperties = sym.componentProperties.filter((p) => p.id !== propId)
      })
    },

    addVariant(symbolId, variant) {
      mutateDocument(`Add variant "${variant.name}"`, (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (!sym) return
        if (!sym.variants) sym.variants = []
        sym.variants.push(variant)
      })
    },

    removeVariant(symbolId, variantId) {
      mutateDocument('Remove variant', (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (!sym || !sym.variants) return
        sym.variants = sym.variants.filter((v) => v.id !== variantId)
      })
    },

    setInstanceProperty(artboardId, layerId, propId, value) {
      mutateDocument('Set instance property', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const idx = artboard.layers.findIndex((l) => l.id === layerId)
        if (idx < 0) return
        const layer = artboard.layers[idx]!
        if (layer.type !== 'symbol-instance') return
        const inst = layer as SymbolInstanceLayer
        if (!inst.propertyValues) inst.propertyValues = {}
        inst.propertyValues[propId] = value
      })
    },

    setInstanceVariant(artboardId, layerId, variantName) {
      mutateDocument(`Set variant "${variantName}"`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const idx = artboard.layers.findIndex((l) => l.id === layerId)
        if (idx < 0) return
        const layer = artboard.layers[idx]!
        if (layer.type !== 'symbol-instance') return
        ;(layer as SymbolInstanceLayer).activeVariant = variantName
      })
    },

    // Slots
    markAsSlot(symbolId, layerId, slotName) {
      mutateDocument(`Mark layer as slot "${slotName}"`, (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (!sym) return
        const layer = findLayerDeep(sym.layers, layerId)
        if (!layer || layer.type !== 'group') return
        const group = layer as GroupLayer
        group.isSlot = true
        group.slotName = slotName
      })
    },

    unmarkSlot(symbolId, layerId) {
      mutateDocument('Unmark slot', (draft) => {
        if (!draft.symbols) return
        const sym = draft.symbols.find((s) => s.id === symbolId)
        if (!sym) return
        const layer = findLayerDeep(sym.layers, layerId)
        if (!layer || layer.type !== 'group') return
        const group = layer as GroupLayer
        delete group.isSlot
        delete group.slotName
        delete group.slotDefaultContent
      })
    },

    setSlotContent(artboardId, instanceLayerId, slotName, content) {
      mutateDocument(`Set slot "${slotName}" content`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, instanceLayerId)
        if (!layer || layer.type !== 'symbol-instance') return
        const inst = layer as SymbolInstanceLayer
        if (!inst.slotContent) inst.slotContent = {}
        inst.slotContent[slotName] = JSON.parse(JSON.stringify(content))
      })
    },

    clearSlotContent(artboardId, instanceLayerId, slotName) {
      mutateDocument(`Clear slot "${slotName}"`, (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, instanceLayerId)
        if (!layer || layer.type !== 'symbol-instance') return
        const inst = layer as SymbolInstanceLayer
        if (inst.slotContent) {
          delete inst.slotContent[slotName]
          if (Object.keys(inst.slotContent).length === 0) {
            delete inst.slotContent
          }
        }
      })
    },

    // Document colors
    addDocumentColor(color) {
      mutateDocument(`Add document color "${color.name}"`, (draft) => {
        draft.assets.colors.push(color)
      })
    },

    removeDocumentColor(id) {
      mutateDocument('Remove document color', (draft) => {
        draft.assets.colors = draft.assets.colors.filter((c) => c.id !== id)
      })
    },

    updateDocumentColor(id, updates) {
      mutateDocument('Update document color', (draft) => {
        const color = draft.assets.colors.find((c) => c.id === id)
        if (!color) return
        const oldValue = color.value
        Object.assign(color, updates)
        // Propagate value changes to all layers referencing the old color
        if (updates.value && updates.value !== oldValue) {
          const newValue = updates.value
          const updateLayerColors = (layer: Layer) => {
            if (layer.type === 'vector') {
              if (layer.fill?.color?.toLowerCase() === oldValue.toLowerCase()) {
                layer.fill.color = newValue
              }
              if (layer.stroke?.color?.toLowerCase() === oldValue.toLowerCase()) {
                layer.stroke.color = newValue
              }
              if (layer.additionalFills) {
                for (const f of layer.additionalFills) {
                  if (f.color?.toLowerCase() === oldValue.toLowerCase()) {
                    f.color = newValue
                  }
                }
              }
              if (layer.additionalStrokes) {
                for (const s of layer.additionalStrokes) {
                  if (s.color?.toLowerCase() === oldValue.toLowerCase()) {
                    s.color = newValue
                  }
                }
              }
            } else if (layer.type === 'text') {
              if (layer.color?.toLowerCase() === oldValue.toLowerCase()) {
                layer.color = newValue
              }
            } else if (layer.type === 'group') {
              for (const child of layer.children) {
                updateLayerColors(child)
              }
            }
          }
          for (const artboard of draft.artboards) {
            for (const layer of artboard.layers) {
              updateLayerColors(layer)
            }
          }
        }
      })
    },

    // Filters
    applyFilter(artboardId, layerId, filterType, params) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard) return
      const layer = artboard.layers.find((l) => l.id === layerId)
      if (!layer || layer.type !== 'raster') return

      const chunkId = (layer as import('@/types').RasterLayer).imageChunkId
      const original = getRasterData(chunkId)
      if (!original) return

      // Clone the image data so we can push undo history
      const beforeData = new ImageData(new Uint8ClampedArray(original.data), original.width, original.height)

      // Apply the requested filter in-place on the original
      const amount = typeof params.amount === 'number' ? params.amount : 25
      const monochrome = typeof params.monochrome === 'boolean' ? params.monochrome : false
      const seed = typeof params.seed === 'number' ? params.seed : Date.now()
      const size = typeof params.size === 'number' ? params.size : 3

      switch (filterType) {
        case 'gaussian-noise':
          applyGaussianNoise(original, amount, monochrome, seed)
          break
        case 'uniform-noise':
          applyUniformNoise(original, amount, monochrome, seed)
          break
        case 'film-grain':
          applyFilmGrain(original, amount, size, seed)
          break
        default:
          console.warn(`Unknown filter type: ${filterType}`)
          return
      }

      // Refresh the render cache so the viewport re-paints
      updateRasterCache(chunkId)

      // Push undo entry with before/after snapshots
      get().pushRasterHistory(`Apply ${filterType}`, chunkId, beforeData, original)
    },

    // Auto-layout
    setAutoLayout(artboardId, layerId, config) {
      mutateDocument(config ? 'Enable auto-layout' : 'Disable auto-layout', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer || layer.type !== 'group') return
        ;(layer as GroupLayer).autoLayout = config ?? undefined
        if (config) {
          runAutoLayoutOnGroup(artboard, layerId)
        }
      })
    },

    setLayoutSizing(artboardId, layerId, sizing) {
      mutateDocument('Set layout sizing', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        layer.layoutSizing = sizing
        // Re-run parent auto-layout if applicable
        const parent = findParentGroup(artboard.layers, layerId)
        if (parent && parent.autoLayout) {
          runAutoLayoutOnGroup(artboard, parent.id)
        }
      })
    },

    runAutoLayout(artboardId, groupId) {
      mutateDocument('Re-run auto-layout', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        runAutoLayoutOnGroup(artboard, groupId)
      })
    },

    // ── Breakpoints ──────────────────────────────────────────────

    addBreakpoint(artboardId, breakpoint) {
      mutateDocument('Add breakpoint', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        if (!artboard.breakpoints) artboard.breakpoints = []
        artboard.breakpoints.push(breakpoint)
      })
    },

    removeBreakpoint(artboardId, breakpointId) {
      mutateDocument('Remove breakpoint', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.breakpoints) return
        artboard.breakpoints = artboard.breakpoints.filter((b) => b.id !== breakpointId)
        if (artboard.activeBreakpointId === breakpointId) {
          artboard.activeBreakpointId = undefined
        }
        // Clean up breakpoint overrides from all layers
        function cleanOverrides(layers: Layer[]) {
          for (const layer of layers) {
            if (layer.breakpointOverrides) {
              delete layer.breakpointOverrides[breakpointId]
              if (Object.keys(layer.breakpointOverrides).length === 0) {
                layer.breakpointOverrides = undefined
              }
            }
            if (layer.type === 'group') cleanOverrides(layer.children)
          }
        }
        cleanOverrides(artboard.layers)
      })
    },

    setActiveBreakpoint(artboardId, breakpointId) {
      mutateDocument('Set active breakpoint', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        artboard.activeBreakpointId = breakpointId ?? undefined
      })
    },

    setBreakpointOverride(artboardId, layerId, breakpointId, overrides) {
      mutateDocument('Set breakpoint override', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        if (!layer.breakpointOverrides) layer.breakpointOverrides = {}
        layer.breakpointOverrides[breakpointId] = {
          ...layer.breakpointOverrides[breakpointId],
          ...overrides,
        }
      })
    },

    // ── Comments ──────────────────────────────────────────────

    addComment(comment) {
      mutateDocument('Add comment', (draft) => {
        if (!draft.comments) draft.comments = []
        draft.comments.push(comment)
      })
    },

    removeComment(commentId) {
      mutateDocument('Remove comment', (draft) => {
        if (!draft.comments) return
        draft.comments = draft.comments.filter((c) => c.id !== commentId)
      })
      if (get().selectedCommentId === commentId) {
        set({ selectedCommentId: null })
      }
    },

    resolveComment(commentId) {
      mutateDocument('Resolve comment', (draft) => {
        if (!draft.comments) return
        const comment = draft.comments.find((c) => c.id === commentId)
        if (comment) comment.resolved = !comment.resolved
      })
    },

    addReply(commentId, reply) {
      mutateDocument('Add reply', (draft) => {
        if (!draft.comments) return
        const comment = draft.comments.find((c) => c.id === commentId)
        if (comment) comment.replies.push(reply)
      })
    },

    selectComment(commentId) {
      set({ selectedCommentId: commentId })
    },

    // Prototype interactions
    addInteraction(artboardId, layerId, interaction) {
      mutateDocument('Add interaction', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        if (!layer.interactions) layer.interactions = []
        layer.interactions.push(interaction)
      })
    },

    removeInteraction(artboardId, layerId, interactionId) {
      mutateDocument('Remove interaction', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer || !layer.interactions) return
        layer.interactions = layer.interactions.filter((i) => i.id !== interactionId)
      })
    },

    updateInteraction(artboardId, layerId, interactionId, updates) {
      mutateDocument('Update interaction', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer || !layer.interactions) return
        const interaction = layer.interactions.find((i) => i.id === interactionId)
        if (interaction) Object.assign(interaction, updates)
      })
    },

    setFlowStarting(artboardId, flowStarting) {
      mutateDocument('Set flow starting point', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.flowStarting = flowStarting
      })
    },

    openPrototypePlayer(startArtboardId) {
      const doc = get().document
      let artboardId: string | null = startArtboardId ?? null
      if (!artboardId) {
        // Find a flow starting artboard, or use the first one
        const flowStart = doc.artboards.find((a) => a.flowStarting)
        artboardId = flowStart ? flowStart.id : (getActiveArtboard()?.id ?? null)
      }
      set({ showPrototypePlayer: true, prototypeStartArtboardId: artboardId })
    },

    closePrototypePlayer() {
      set({ showPrototypePlayer: false, prototypeStartArtboardId: null })
    },

    togglePrototypeMode() {
      set({ prototypeMode: !get().prototypeMode })
    },

    // ── Collaboration ──

    startCollabSession(roomId: string, serverUrl: string, password?: string) {
      // The signed-in identity (token and name) only goes to this site's own /ws endpoint,
      // never to a custom server or one named by an invite link.
      const session = isTrustedCollabServer(serverUrl) ? getSession() : null
      const user = session?.user ?? null

      // Built first: it throws (leaving any current session running) for a password bound
      // for an untrusted server.
      const clientId = crypto.randomUUID()
      const provider = new CollabProvider(
        roomId,
        serverUrl,
        clientId,
        session?.accessToken ?? '',
        user?.displayName,
        password,
      )

      // Tear down existing session if any
      const existing = get().collabProvider
      if (existing) endCollabSession(existing, null)

      // Create a persistent CRDTDocument for this session
      const crdt = new CRDTDocument(get().document)

      // Callbacks from a session that has since ended are stale and ignored.
      const isActive = () => get().collabProvider === provider

      provider.onAcknowledged((id) => {
        if (isActive()) crdt.acknowledge(id)
      })

      // Listen for remote operations
      provider.onRemoteOperation((op) => {
        if (!isActive()) return
        // Some local edits have no wire representation. Keep those when a peer changes a layer.
        crdt.setState(get().document)
        const applied = crdt.applyRemote(op)
        if (applied) {
          // Collaborators' edits exist only in this drawing until it is saved.
          // The CRDT mutates its state in place, including layers held by pending saves.
          set({ document: structuredClone(crdt.getState()), isDirty: true })
        }
      })

      // Listen for remote raster updates
      provider.onRasterUpdate((chunkId, data) => {
        if (!isActive()) return
        const doc = get().document
        const layers = doc.artboards.flatMap((board) => board.layers)
        for (const layer of layers) {
          if (layer.type === 'group') layers.push(...layer.children)
          if (layer.type !== 'raster' || layer.imageChunkId !== chunkId) continue
          const { width, height } = layer
          if (data.byteLength !== width * height * 4) return
          storeRasterData(chunkId, new ImageData(new Uint8ClampedArray(data), width, height))
          // An earlier in-flight save compares the document identity before clearing dirty state.
          set({ document: { ...doc }, isDirty: true })
          return
        }
      })

      // Listen for presence updates
      provider.onPresenceUpdate((presences) => {
        if (isActive()) set({ collabPresences: presences })
      })

      // The server ended the session (share revoked/expired, room gone, opened elsewhere).
      provider.onTerminated((reason) => {
        endCollabSession(provider, translateLabel(COLLAB_TERMINATION_NOTICES[reason]))
      })

      set({ collabProvider: provider, collabPresences: [], crdtDocument: crdt })
      if (user) watchCollabAuth(provider, user)
      if (!isActive()) return

      // Send initial presence with current selection
      provider.updatePresence({
        selectedLayerIds: get().selection.layerIds,
      })

      try {
        provider.connect()
      } catch (err) {
        endCollabSession(provider, null)
        throw err
      }
    },

    leaveCollabSession() {
      const provider = get().collabProvider
      if (provider) endCollabSession(provider, null)
    },

    updateCollabPresence(cursorX: number, cursorY: number) {
      const provider = get().collabProvider
      if (!provider) return
      const state = get()
      let viewportBounds: { x: number; y: number; width: number; height: number } | undefined
      try {
        const canvas = globalThis.document?.querySelector?.('canvas')
        if (canvas) {
          const rect = (canvas as HTMLCanvasElement).getBoundingClientRect()
          const vp = state.viewport
          viewportBounds = {
            x: -vp.panX / vp.zoom,
            y: -vp.panY / vp.zoom,
            width: rect.width / vp.zoom,
            height: rect.height / vp.zoom,
          }
        }
      } catch {
        // DOM not available (test environment)
      }
      provider.updatePresence({
        cursorX,
        cursorY,
        selectedLayerIds: state.selection.layerIds,
        viewportBounds,
      })
    },

    // ── Cloud storage ──

    saveToCloud(options = {}) {
      // Serialize saves so a second save sees the file the first one created (no duplicate
      // uploads) and PUT responses can't land out of order.
      const context = getCloudContextKey()
      const generation = documentGeneration
      const fileId = get().cloudFileId
      const execute = (): CloudSaveResult | Promise<CloudSaveResult> => {
        if (
          generation !== documentGeneration ||
          context !== getCloudContextKey() ||
          (fileId && get().cloudFileId !== fileId)
        ) {
          const reason = 'The drawing or account changed before the queued save could start.'
          if (!options.auto) addToast(translateLabel(reason), 'error')
          return { status: 'skipped', reason }
        }
        return runCloudSave(options)
      }
      const run = cloudSaveQueue.then(execute, execute)
      cloudSaveQueue = run
      return run
    },

    async openFromCloud(fileId: string, { discardChanges = false, expectedContextKey }: CloudOpenOptions = {}) {
      const skip = (reason: string): CloudOpenResult => {
        addToast(translateLabel(reason), 'error')
        return { status: 'skipped', reason }
      }
      const config = getCloudConfig()
      const contextKey = getCloudContextKey(config)
      if (!config.serverUrl) return skip('Cloud storage is not configured.')
      if (expectedContextKey !== undefined && expectedContextKey !== contextKey)
        return skip('The cloud account or server changed. Refresh the file list and try again.')
      const start = get()
      if (start.isDirty && !discardChanges) return skip('Save or discard your changes before opening a cloud file.')
      if (isEditingInProgress()) return skip('Finish editing before opening a cloud file.')

      const seq = ++cloudOpenSeq
      const token = beginCloudStatus('loading')
      let data: ArrayBuffer
      let etag: string | null
      try {
        // The tag comes from the same response as the bytes, so it names exactly this version.
        ;({ data, etag } = await downloadFileVersion(fileId, config, contextKey))
      } catch (err) {
        if (seq !== cloudOpenSeq) return { status: 'stale', reason: 'A newer cloud file request replaced this one.' }
        return failCloud(token, 'Failed to open cloud file:', err, false)
      }

      // Only replace the drawing the user agreed to replace, for the account that sent it.
      const latest = get()
      let reason = ''
      if (seq !== cloudOpenSeq) reason = 'A newer cloud file request replaced this one.'
      else if (getCloudContextKey() !== contextKey)
        reason = 'The cloud account or server changed while the file was loading.'
      else if (
        latest.document !== start.document ||
        latest.history !== start.history ||
        latest.historyIndex !== start.historyIndex ||
        (latest.isDirty && !start.isDirty) ||
        latest.readOnlyMode !== start.readOnlyMode ||
        latest.collabProvider !== start.collabProvider ||
        isEditingInProgress()
      )
        reason = 'The drawing changed while the cloud file was loading. Your changes were kept.'
      if (reason) {
        if (seq === cloudOpenSeq) {
          endCloudStatus(token, 'idle')
          addToast(translateLabel(reason), 'info')
        }
        return { status: 'stale', reason }
      }

      let doc: DesignDocument
      try {
        doc = decodeDocument(data)
      } catch (err) {
        return failCloud(token, 'Failed to open cloud file:', err, false)
      }
      retainCloudContext(contextKey)
      set({
        document: doc,
        history: [],
        historyIndex: -1,
        selection: { layerIds: [] },
        isDirty: false,
        filePath: null,
        cloudFileId: fileId,
        cloudLink: { fileId, contextKey, documentId: doc.id, etag },
        activeTabId: 'overview',
        viewport: { ...get().viewport, artboardId: null },
        tabViewports: {},
      })
      endCloudStatus(token, 'idle')
      loadDocumentFonts(doc)
      return { status: 'loaded', documentId: doc.id }
    },

    setCloudFileId(id: string | null) {
      retainCloudContext(id ? getCloudContextKey() : null)
      set({
        cloudFileId: id,
        cloudLink: id ? { fileId: id, contextKey: getCloudContextKey(), documentId: get().document.id } : null,
      })
    },

    // ── Sharing ──

    setReadOnlyMode(readOnly: boolean) {
      set({ readOnlyMode: readOnly })
    },

    // ── Version control ──

    async createVersionSnapshot(name, branch = 'main', parentId) {
      if (isFilling()) throw new Error('Finish the fill before saving a version.')
      finishDrawing()
      return createVersionSnapshotDB(get().document, name, branch, '', parentId)
    },

    async revertToSnapshot(snapshotId: string) {
      const starting = get()
      const snapshot = await getVersionSnapshotDB(snapshotId)
      if (!snapshot) throw new Error('This version no longer exists.')
      const bytes = await readVersionArtwork(snapshot, starting.document.id)
      const current = get()
      if (current.collabProvider || current.readOnlyMode)
        throw new Error('Restore versions in a local editable drawing.')
      if (
        current.document !== starting.document ||
        current.history !== starting.history ||
        current.historyIndex !== starting.historyIndex ||
        isFilling() ||
        isBrushDrawing() ||
        isPencilDrawing() ||
        isMixerDrawing() ||
        isSmudgeDrawing() ||
        isEraserDrawing()
      )
        throw new Error('The drawing changed. Finish editing and try again.')
      const { cloudFileId, cloudLink } = current
      const doc = decodeDocument(bytes)
      set({
        document: doc,
        history: [],
        historyIndex: -1,
        selection: { layerIds: [] },
        isDirty: true,
        activeTabId: 'overview',
        viewport: { ...get().viewport, artboardId: null },
        tabViewports: {},
        // decodeDocument dropped the cloud link; an older version of the same drawing keeps it
        // (getActiveCloudFileId still checks the document id and account).
        ...(doc.id === current.document.id ? { cloudFileId, cloudLink } : {}),
      })
      loadDocumentFonts(doc)
    },

    // ── AI ──

    toggleAIPanel() {
      set({ showAIPanel: !get().showAIPanel })
    },

    // ── Design Variables ──

    addVariableCollection(name) {
      const collectionId = uuid()
      const defaultModeId = uuid()
      mutateDocument('Add variable collection', (draft) => {
        if (!draft.variableCollections) draft.variableCollections = []
        draft.variableCollections.push({
          id: collectionId,
          name,
          modes: [{ id: defaultModeId, name: 'Default' }],
          variables: [],
          values: {},
        })
      })
      // Set active mode for the new collection
      set({ activeModeIds: { ...get().activeModeIds, [collectionId]: defaultModeId } })
    },

    removeVariableCollection(id) {
      mutateDocument('Remove variable collection', (draft) => {
        if (!draft.variableCollections) return
        draft.variableCollections = draft.variableCollections.filter((c) => c.id !== id)
      })
      const newModes = { ...get().activeModeIds }
      delete newModes[id]
      set({ activeModeIds: newModes })
    },

    renameVariableCollection(id, name) {
      mutateDocument('Rename variable collection', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === id)
        if (collection) collection.name = name
      })
    },

    addVariableMode(collectionId, name) {
      mutateDocument('Add variable mode', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection) return
        collection.modes.push({ id: uuid(), name })
      })
    },

    removeVariableMode(collectionId, modeId) {
      mutateDocument('Remove variable mode', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection || collection.modes.length <= 1) return
        collection.modes = collection.modes.filter((m) => m.id !== modeId)
        // Clean up values for removed mode
        for (const varId of Object.keys(collection.values)) {
          const varValues = collection.values[varId]
          if (varValues) {
            delete varValues[modeId]
          }
        }
      })
      // If the removed mode was active, switch to the first available mode
      const currentActive = get().activeModeIds[collectionId]
      if (currentActive === modeId) {
        const collection = get().document.variableCollections?.find((c) => c.id === collectionId)
        const firstMode = collection?.modes[0]
        if (firstMode) {
          set({ activeModeIds: { ...get().activeModeIds, [collectionId]: firstMode.id } })
        }
      }
    },

    addVariable(collectionId, name, type) {
      const variableId = uuid()
      mutateDocument('Add variable', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection) return
        collection.variables.push({ id: variableId, name, type, collectionId })
        // Initialize values for all modes with the default value
        collection.values[variableId] = {}
        const defaultVal = varDefaultValue(type)
        for (const mode of collection.modes) {
          collection.values[variableId]![mode.id] = defaultVal
        }
      })
    },

    removeVariable(collectionId, variableId) {
      mutateDocument('Remove variable', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection) return
        collection.variables = collection.variables.filter((v) => v.id !== variableId)
        delete collection.values[variableId]
      })
    },

    setVariableValue(collectionId, variableId, modeId, value) {
      mutateDocument('Set variable value', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection) return
        if (!collection.values[variableId]) collection.values[variableId] = {}
        collection.values[variableId]![modeId] = value
      })
    },

    setActiveMode(collectionId, modeId) {
      set({ activeModeIds: { ...get().activeModeIds, [collectionId]: modeId } })
    },

    setCollectionExtends(collectionId, extendsId) {
      const collections = get().document.variableCollections ?? []
      // Reject if it would create a cycle
      if (extendsId !== null && wouldCreateCycle(collectionId, extendsId, collections)) return
      mutateDocument('Set collection extends', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection) return
        if (extendsId === null) {
          delete collection.extendsCollectionId
        } else {
          collection.extendsCollectionId = extendsId
        }
      })
    },

    removeVariableOverride(collectionId, variableId) {
      mutateDocument('Remove variable override', (draft) => {
        if (!draft.variableCollections) return
        const collection = draft.variableCollections.find((c) => c.id === collectionId)
        if (!collection) return
        delete collection.values[variableId]
      })
    },

    bindLayerProperty(layerId, artboardId, propertyPath, variableId, collectionId) {
      mutateDocument('Bind layer property to variable', (draft) => {
        const artboard = draft.artboards.find((a) => a.id === artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        if (!layer.variableBindings) layer.variableBindings = {}
        layer.variableBindings[propertyPath] = { variableId, collectionId, field: propertyPath }
      })
    },

    unbindLayerProperty(layerId, artboardId, propertyPath) {
      mutateDocument('Unbind layer property from variable', (draft) => {
        const artboard = draft.artboards.find((a) => a.id === artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        if (!layer.variableBindings) return
        delete layer.variableBindings[propertyPath]
      })
    },

    // ── Shared Styles ──

    addTextStyle(style) {
      mutateDocument('Add text style', (draft) => {
        if (!draft.styles) draft.styles = { textStyles: [], colorStyles: [], effectStyles: [] }
        draft.styles.textStyles.push(style)
      })
    },

    updateTextStyle(id, changes) {
      mutateDocument('Update text style', (draft) => {
        if (!draft.styles) return
        const style = draft.styles.textStyles.find((s) => s.id === id)
        if (!style) return
        Object.assign(style, changes)
        // Propagate changes to all linked layers
        for (const artboard of draft.artboards) {
          const propagate = (layers: Layer[]) => {
            for (const layer of layers) {
              if (layer.textStyleId === id && layer.type === 'text') {
                const tl = layer as TextLayer
                if (changes.fontFamily !== undefined) tl.fontFamily = changes.fontFamily
                if (changes.fontSize !== undefined) tl.fontSize = changes.fontSize
                if (changes.fontWeight !== undefined) tl.fontWeight = changes.fontWeight
                if (changes.fontStyle !== undefined) tl.fontStyle = changes.fontStyle
                if (changes.lineHeight !== undefined) tl.lineHeight = changes.lineHeight
                if (changes.letterSpacing !== undefined) tl.letterSpacing = changes.letterSpacing
                if (changes.color !== undefined) tl.color = changes.color
              }
              if (layer.type === 'group') {
                propagate((layer as GroupLayer).children)
              }
            }
          }
          propagate(artboard.layers)
        }
      })
    },

    removeTextStyle(id) {
      mutateDocument('Remove text style', (draft) => {
        if (!draft.styles) return
        draft.styles.textStyles = draft.styles.textStyles.filter((s) => s.id !== id)
        for (const artboard of draft.artboards) {
          const detach = (layers: Layer[]) => {
            for (const layer of layers) {
              if (layer.textStyleId === id) delete layer.textStyleId
              if (layer.type === 'group') detach((layer as GroupLayer).children)
            }
          }
          detach(artboard.layers)
        }
      })
    },

    addColorStyle(style) {
      mutateDocument('Add color style', (draft) => {
        if (!draft.styles) draft.styles = { textStyles: [], colorStyles: [], effectStyles: [] }
        draft.styles.colorStyles.push(style)
      })
    },

    updateColorStyle(id, changes) {
      mutateDocument('Update color style', (draft) => {
        if (!draft.styles) return
        const style = draft.styles.colorStyles.find((s) => s.id === id)
        if (!style) return
        Object.assign(style, changes)
        for (const artboard of draft.artboards) {
          const propagate = (layers: Layer[]) => {
            for (const layer of layers) {
              if (layer.fillStyleId === id && layer.type === 'vector') {
                const vecLayer = layer as VectorLayer
                if (vecLayer.fill) {
                  if (changes.color !== undefined) vecLayer.fill.color = changes.color
                  if (changes.opacity !== undefined) vecLayer.fill.opacity = changes.opacity
                }
              }
              if (layer.type === 'group') propagate((layer as GroupLayer).children)
            }
          }
          propagate(artboard.layers)
        }
      })
    },

    removeColorStyle(id) {
      mutateDocument('Remove color style', (draft) => {
        if (!draft.styles) return
        draft.styles.colorStyles = draft.styles.colorStyles.filter((s) => s.id !== id)
        for (const artboard of draft.artboards) {
          const detach = (layers: Layer[]) => {
            for (const layer of layers) {
              if (layer.fillStyleId === id) delete layer.fillStyleId
              if (layer.type === 'group') detach((layer as GroupLayer).children)
            }
          }
          detach(artboard.layers)
        }
      })
    },

    addEffectStyle(style) {
      mutateDocument('Add effect style', (draft) => {
        if (!draft.styles) draft.styles = { textStyles: [], colorStyles: [], effectStyles: [] }
        draft.styles.effectStyles.push(style)
      })
    },

    updateEffectStyle(id, changes) {
      mutateDocument('Update effect style', (draft) => {
        if (!draft.styles) return
        const style = draft.styles.effectStyles.find((s) => s.id === id)
        if (!style) return
        Object.assign(style, changes)
        for (const artboard of draft.artboards) {
          const propagate = (layers: Layer[]) => {
            for (const layer of layers) {
              if (layer.effectStyleId === id) {
                if (changes.effects !== undefined) {
                  layer.effects = JSON.parse(JSON.stringify(changes.effects))
                }
              }
              if (layer.type === 'group') propagate((layer as GroupLayer).children)
            }
          }
          propagate(artboard.layers)
        }
      })
    },

    removeEffectStyle(id) {
      mutateDocument('Remove effect style', (draft) => {
        if (!draft.styles) return
        draft.styles.effectStyles = draft.styles.effectStyles.filter((s) => s.id !== id)
        for (const artboard of draft.artboards) {
          const detach = (layers: Layer[]) => {
            for (const layer of layers) {
              if (layer.effectStyleId === id) delete layer.effectStyleId
              if (layer.type === 'group') detach((layer as GroupLayer).children)
            }
          }
          detach(artboard.layers)
        }
      })
    },

    applyTextStyle(layerId, artboardId, styleId) {
      mutateDocument('Apply text style', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const style = draft.styles?.textStyles.find((s) => s.id === styleId)
        if (!style) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer || layer.type !== 'text') return
        const tl = layer as TextLayer
        tl.textStyleId = styleId
        tl.fontFamily = style.fontFamily
        tl.fontSize = style.fontSize
        tl.fontWeight = style.fontWeight
        tl.fontStyle = style.fontStyle
        tl.lineHeight = style.lineHeight
        tl.letterSpacing = style.letterSpacing
        tl.color = style.color
      })
    },

    detachTextStyle(layerId, artboardId) {
      mutateDocument('Detach text style', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        delete layer.textStyleId
      })
    },

    applyColorStyle(layerId, artboardId, styleId) {
      mutateDocument('Apply color style', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const style = draft.styles?.colorStyles.find((s) => s.id === styleId)
        if (!style) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer || layer.type !== 'vector') return
        const vecLayer = layer as VectorLayer
        vecLayer.fillStyleId = styleId
        if (!vecLayer.fill) {
          vecLayer.fill = { type: 'solid', color: style.color, opacity: style.opacity }
        } else {
          vecLayer.fill.color = style.color
          vecLayer.fill.opacity = style.opacity
        }
      })
    },

    detachColorStyle(layerId, artboardId) {
      mutateDocument('Detach color style', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        delete layer.fillStyleId
      })
    },

    applyEffectStyle(layerId, artboardId, styleId) {
      mutateDocument('Apply effect style', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const style = draft.styles?.effectStyles.find((s) => s.id === styleId)
        if (!style) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        layer.effectStyleId = styleId
        layer.effects = JSON.parse(JSON.stringify(style.effects))
      })
    },

    detachEffectStyle(layerId, artboardId) {
      mutateDocument('Detach effect style', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        delete layer.effectStyleId
      })
    },

    // ── Dev Mode ──

    toggleDevMode() {
      const current = get().devMode
      set({ devMode: !current, devModeReadOnly: !current ? get().devModeReadOnly : false })
    },

    toggleDevModeReadOnly() {
      set({ devModeReadOnly: !get().devModeReadOnly })
    },

    setReadyForDev(artboardId, ready) {
      mutateDocument(ready ? 'Mark artboard ready for dev' : 'Unmark artboard ready for dev', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (artboard) artboard.readyForDev = ready
      })
    },

    setDevAnnotation(layerId, artboardId, annotation) {
      mutateDocument('Set dev annotation', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        if (annotation) {
          layer.devAnnotation = annotation
        } else {
          delete layer.devAnnotation
        }
      })
    },

    createBlend(artboardId, layerId1, layerId2, steps, method) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard) return

      const layer1 = findLayerDeep(artboard.layers, layerId1) as VectorLayer | undefined
      const layer2 = findLayerDeep(artboard.layers, layerId2) as VectorLayer | undefined
      if (!layer1 || !layer2 || layer1.type !== 'vector' || layer2.type !== 'vector') return

      const config = { steps, spacing: 'even' as const, method: method ?? ('linear' as const) }
      const intermediates = generateBlend(layer1, layer2, config)
      const blendGroup = createBlendGroup(layer1, layer2, intermediates, artboardId)

      mutateDocument('Create blend', (draft) => {
        const ab = findArtboard(draft, artboardId)
        if (!ab) return

        // Find indices of the two layers (top-level)
        const idx1 = ab.layers.findIndex((l) => l.id === layerId1)
        const idx2 = ab.layers.findIndex((l) => l.id === layerId2)
        if (idx1 === -1 || idx2 === -1) return

        const minIdx = Math.min(idx1, idx2)
        const maxIdx = Math.max(idx1, idx2)

        // Remove the two layers (in reverse order to preserve indices)
        ab.layers.splice(maxIdx, 1)
        ab.layers.splice(minIdx, 1)

        // Insert the blend group at the position of the first layer
        ab.layers.splice(minIdx, 0, blendGroup)
      })
    },

    // ── Repeater ──

    createRepeater(artboardId, layerId, config) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard) return

      const sourceLayer = findLayerDeep(artboard.layers, layerId)
      if (!sourceLayer) return

      const instances = generateRepeaterInstances(sourceLayer, config)
      const repeaterGroup = createRepeaterGroup(sourceLayer, instances)

      mutateDocument('Create repeater', (draft) => {
        const ab = findArtboard(draft, artboardId)
        if (!ab) return

        const idx = ab.layers.findIndex((l) => l.id === layerId)
        if (idx === -1) return

        // Remove the source layer and insert the repeater group
        ab.layers.splice(idx, 1, repeaterGroup)
      })
    },

    // ── AI bulk rename ──

    bulkRenameLayers(artboardId, renames) {
      if (renames.length === 0) return

      mutateDocument('AI bulk rename layers', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return

        for (const { layerId, newName } of renames) {
          const layer = findLayerDeep(artboard.layers, layerId)
          if (layer) {
            layer.name = newName
          }
        }
      })
    },

    // ── Perspective grid ──

    setPerspectiveGrid(artboardId, config) {
      mutateDocument('Set perspective grid', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        if (config === null) {
          delete artboard.perspectiveGrid
        } else {
          artboard.perspectiveGrid = config
        }
      })
    },

    togglePerspectiveGrid(artboardId) {
      const state = get()
      const artboard = findArtboard(state.document, artboardId)
      if (!artboard) return

      if (artboard.perspectiveGrid) {
        mutateDocument('Toggle perspective grid off', (draft) => {
          const ab = findArtboard(draft, artboardId)
          if (ab) delete ab.perspectiveGrid
        })
      } else {
        const config = createDefaultPerspectiveConfig(artboard.width, artboard.height, '1-point')
        mutateDocument('Toggle perspective grid on', (draft) => {
          const ab = findArtboard(draft, artboardId)
          if (ab) ab.perspectiveGrid = config
        })
      }
    },

    // ── Team libraries ──

    subscribeToLibrary(id, name, version) {
      const existing = get().subscribedLibraries
      if (existing.some((l) => l.id === id)) return
      set({ subscribedLibraries: [...existing, { id, name, version }] })
    },

    unsubscribeFromLibrary(id) {
      set({ subscribedLibraries: get().subscribedLibraries.filter((l) => l.id !== id) })
    },

    importSymbolFromLibrary(symbol) {
      mutateDocument('Import symbol from library', (draft) => {
        if (!draft.symbols) {
          draft.symbols = []
        }
        // Replace if a symbol with the same ID already exists, otherwise append
        const existingIdx = draft.symbols.findIndex((s) => s.id === symbol.id)
        if (existingIdx >= 0) {
          draft.symbols[existingIdx] = symbol
        } else {
          draft.symbols.push(symbol)
        }
      })
    },

    // ── PNGtuber ──

    setPNGTuberEnabled(enabled) {
      mutateDocument(enabled ? 'Enable PNGtuber mode' : 'Disable PNGtuber mode', (draft) => {
        if (!draft.pngtuber) {
          draft.pngtuber = {
            enabled,
            expressions: ['idle', 'talking', 'happy', 'sad', 'surprised'],
            maxFileSize: 2 * 1024 * 1024,
            defaultExpression: 'idle',
          }
        } else {
          draft.pngtuber.enabled = enabled
        }
      })
    },

    addExpression(name) {
      mutateDocument('Add PNGtuber expression', (draft) => {
        if (!draft.pngtuber) {
          draft.pngtuber = {
            enabled: true,
            expressions: ['idle', 'talking', 'happy', 'sad', 'surprised'],
            maxFileSize: 2 * 1024 * 1024,
            defaultExpression: 'idle',
          }
        }
        const trimmed = name.trim().toLowerCase()
        if (trimmed && !draft.pngtuber.expressions.includes(trimmed)) {
          draft.pngtuber.expressions.push(trimmed)
        }
      })
    },

    removeExpression(name) {
      mutateDocument('Remove PNGtuber expression', (draft) => {
        if (!draft.pngtuber) return
        draft.pngtuber.expressions = draft.pngtuber.expressions.filter((e) => e !== name)
        // If we removed the default expression, fall back to first available
        if (draft.pngtuber.defaultExpression === name) {
          draft.pngtuber.defaultExpression = draft.pngtuber.expressions[0] ?? 'idle'
        }
      })
    },

    setDefaultExpression(name) {
      mutateDocument('Set default PNGtuber expression', (draft) => {
        if (!draft.pngtuber) return
        if (draft.pngtuber.expressions.includes(name)) {
          draft.pngtuber.defaultExpression = name
        }
      })
    },

    setLayerPNGTuberTag(artboardId, layerId, tag) {
      mutateDocument('Set PNGtuber layer tag', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        layer.pngtuberTag = tag
      })
    },

    setLayerExpression(artboardId, layerId, expression) {
      mutateDocument('Set PNGtuber layer expression', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        layer.pngtuberExpression = expression
      })
    },

    setLayerParallaxDepth(artboardId, layerId, depth) {
      mutateDocument('Set PNGtuber parallax depth', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        const layer = findLayerDeep(artboard.layers, layerId)
        if (!layer) return
        layer.parallaxDepth = Math.max(0, Math.min(1, depth))
      })
    },

    togglePNGTuberPanel() {
      set({ showPNGTuberPanel: !get().showPNGTuberPanel })
    },

    toggleQuickMask() {
      set({ quickMaskActive: !get().quickMaskActive })
    },

    toggleRefineEdge() {
      set({ refineEdgeActive: !get().refineEdgeActive })
    },

    // ── Frame-by-frame animation timeline ──

    initTimeline(artboardId, fps = 12) {
      mutateDocument('Initialize animation timeline', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard) return
        if (artboard.animation) return // already initialized
        artboard.animation = createTimeline(fps)
        prepareCels(artboard.animation)
      })
      set({ animationFps: fps })
    },

    addAnimationFrame(artboardId, afterIndex?) {
      mutateDocument(
        'Add animation frame',
        (draft) => {
          const artboard = findArtboard(draft, artboardId)
          if (!artboard || !artboard.animation) return
          const tl = artboard.animation
          const insertAt = afterIndex === undefined ? tl.frames.length : afterIndex + 1
          if (insertAt < 0 || insertAt > tl.frames.length) return
          prepareCels(tl)
          const id = uuid()
          tl.cels![id] = []
          tl.frames.splice(insertAt, 0, {
            id,
            celId: id,
            name: 'Frame ' + (tl.frames.length + 1),
            duration: 0,
            layerVisibility: {},
          })
          if (insertAt <= tl.currentFrame) tl.currentFrame++
          selectCel(artboard, insertAt)
        },
        { before: get().selection, after: { layerIds: [] } },
      )
    },

    toggleOnionSkin(artboardId) {
      mutateDocument('Toggle onion skin', (draft) => {
        const tl = findArtboard(draft, artboardId)?.animation
        if (tl) tl.onionSkin = !tl.onionSkin
      })
    },

    holdAnimationFrame(artboardId, index) {
      mutateDocument('Hold animation cel', (draft) => {
        const board = findArtboard(draft, artboardId)
        if (!board?.animation?.frames[index]) return
        const tl = board.animation
        prepareCels(tl)
        const source = tl.frames[index]!
        tl.frames.splice(index + 1, 0, {
          ...source,
          id: uuid(),
          name: source.name + ' hold',
          layerVisibility: { ...source.layerVisibility },
          layerOpacity: source.layerOpacity ? { ...source.layerOpacity } : undefined,
        })
        if (index < tl.currentFrame) tl.currentFrame++
        selectCel(board, index + 1)
      })
    },

    duplicateAnimationFrame(artboardId, index) {
      const original = findArtboard(get().document, artboardId)
      if (!original?.animation?.frames[index] || get().readOnlyMode) return
      const copy = copyLayerTree(frameLayers(original, index), 'cel')
      mutateDocument('Duplicate animation frame', (draft) => {
        const board = findArtboard(draft, artboardId)!
        const tl = board.animation!
        prepareCels(tl)
        const source = tl.frames[index]!
        const id = uuid()
        tl.cels![id] = copy
        tl.frames.splice(index + 1, 0, {
          ...source,
          id,
          celId: id,
          name: source.name + ' copy',
          layerVisibility: { ...source.layerVisibility },
          layerOpacity: source.layerOpacity ? { ...source.layerOpacity } : undefined,
        })
        if (index < tl.currentFrame) tl.currentFrame++
        selectCel(board, index + 1)
      })
    },

    deleteAnimationFrame(artboardId, index) {
      mutateDocument(
        'Delete animation frame',
        (draft) => {
          const artboard = findArtboard(draft, artboardId)
          if (!artboard || !artboard.animation) return
          const tl = artboard.animation
          if (tl.frames.length <= 1) return
          if (index < 0 || index >= tl.frames.length) return
          const id = tl.frames[index]!.celId
          if (index === tl.currentFrame) selectCel(artboard, index === tl.frames.length - 1 ? index - 1 : index + 1)
          tl.frames.splice(index, 1)
          if (index < tl.currentFrame) tl.currentFrame--
          if (id && !tl.frames.some((f) => f.celId === id)) delete tl.cels![id]
        },
        { before: get().selection, after: { layerIds: [] } },
      )
    },

    reorderAnimationFrame(artboardId, from, to) {
      mutateDocument('Reorder animation frame', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.animation) return
        const tl = artboard.animation
        if (from < 0 || from >= tl.frames.length) return
        if (to < 0 || to >= tl.frames.length) return
        if (from === to) return
        const [moved] = tl.frames.splice(from, 1)
        tl.frames.splice(to, 0, moved!)
        if (tl.currentFrame === from) {
          tl.currentFrame = to
        } else {
          if (from < tl.currentFrame && to >= tl.currentFrame) tl.currentFrame--
          else if (from > tl.currentFrame && to <= tl.currentFrame) tl.currentFrame++
        }
      })
    },

    setAnimationFrameDuration(artboardId, index, duration) {
      mutateDocument('Set frame duration', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.animation) return
        const frame = artboard.animation.frames[index]
        if (frame) frame.duration = duration
      })
    },

    goToFrame(artboardId, index) {
      mutateDocument(
        'Go to frame',
        (draft) => {
          const artboard = findArtboard(draft, artboardId)
          if (!artboard || !artboard.animation) return
          const tl = artboard.animation
          if (index < 0 || index >= tl.frames.length) return
          selectCel(artboard, index)
        },
        { before: get().selection, after: { layerIds: [] } },
      )
      set({ animationCurrentFrame: index })
    },

    setAnimationFps(artboardId, fps) {
      mutateDocument('Set animation FPS', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.animation) return
        artboard.animation.fps = fps
      })
      set({ animationFps: fps })
    },

    setAnimationLoop(artboardId, loop) {
      mutateDocument('Set animation loop', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.animation) return
        artboard.animation.loop = loop
      })
    },

    setFrameLayerVisibility(artboardId, frameIndex, layerId, visible) {
      mutateDocument('Set frame layer visibility', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.animation) return
        const frame = artboard.animation.frames[frameIndex]
        if (!frame) return
        frame.layerVisibility[layerId] = visible
      })
    },

    setFrameLayerOpacity(artboardId, frameIndex, layerId, opacity) {
      mutateDocument('Set frame layer opacity', (draft) => {
        const artboard = findArtboard(draft, artboardId)
        if (!artboard || !artboard.animation) return
        const frame = artboard.animation.frames[frameIndex]
        if (!frame) return
        if (!frame.layerOpacity) frame.layerOpacity = {}
        frame.layerOpacity[layerId] = opacity
      })
    },

    playAnimation(artboardId) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard || !artboard.animation) return

      startPlayback(
        artboard.animation,
        (index) => set({ animationCurrentFrame: index }),
        () => get().stopAnimationPlayback(),
      )
      set({
        animationPlaying: true,
        playbackArtboardId: artboardId,
        animationCurrentFrame: artboard.animation.currentFrame,
      })
    },

    stopAnimationPlayback() {
      stopPlayback()
      set({ animationPlaying: false, playbackArtboardId: undefined })
    },

    nextFrame(artboardId) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard || !artboard.animation) return
      const tl = artboard.animation
      let next = tl.currentFrame + 1
      if (next >= tl.frames.length) {
        next = tl.loop ? 0 : tl.frames.length - 1
      }
      get().goToFrame(artboardId, next)
    },

    prevFrame(artboardId) {
      const state = get()
      const artboard = state.document.artboards.find((a) => a.id === artboardId)
      if (!artboard || !artboard.animation) return
      const tl = artboard.animation
      let prev = tl.currentFrame - 1
      if (prev < 0) {
        prev = tl.loop ? tl.frames.length - 1 : 0
      }
      get().goToFrame(artboardId, prev)
    },

    // ─── Infinite canvas tabs ──────────────────────────────────
    switchTab(tabId) {
      const state = get()
      const currentTabId = state.activeTabId
      if (currentTabId === tabId) return

      // Save current tab's viewport
      const tabViewports = { ...state.tabViewports }
      tabViewports[currentTabId] = {
        zoom: state.viewport.zoom,
        panX: state.viewport.panX,
        panY: state.viewport.panY,
      }

      // Restore target tab's viewport or keep current
      const saved = tabViewports[tabId]
      const newViewport = saved
        ? {
            ...state.viewport,
            zoom: saved.zoom,
            panX: saved.panX,
            panY: saved.panY,
            artboardId: tabId === 'overview' ? null : tabId,
          }
        : { ...state.viewport, artboardId: tabId === 'overview' ? null : tabId }

      set({
        activeTabId: tabId,
        tabViewports,
        viewport: newViewport,
        selection: { layerIds: [] },
      })
    },

    addInfiniteArtboard(name) {
      const id = uuid()
      mutateDocument(`Add infinite canvas "${name}"`, (draft) => {
        draft.artboards.push({
          id,
          name,
          x: 0,
          y: 0,
          width: 0,
          height: 0,
          backgroundColor: '#2a2a2a',
          layers: [],
          isInfinite: true,
        })
      })
      // Auto-switch to the new infinite tab
      get().switchTab(id)
    },

    toggleArtboardInfinite(artboardId) {
      mutateDocument('Toggle infinite canvas', (draft) => {
        const ab = draft.artboards.find((a) => a.id === artboardId)
        if (!ab) return
        if (ab.isInfinite) {
          // Switching back to bounded — give sensible defaults
          ab.isInfinite = false
          ab.width = ab.width || 1920
          ab.height = ab.height || 1080
          if (ab.backgroundColor === '#2a2a2a') ab.backgroundColor = '#ffffff'
        } else {
          ab.isInfinite = true
          ab.width = 0
          ab.height = 0
          ab.backgroundColor = '#2a2a2a'
        }
      })

      // If toggling to infinite, switch to that tab
      const ab = get().document.artboards.find((a) => a.id === artboardId)
      if (ab?.isInfinite) {
        get().switchTab(artboardId)
      } else if (get().activeTabId === artboardId) {
        // Was viewing infinite tab, toggled back to bounded — go to overview
        get().switchTab('overview')
      }
    },
  }
})

export { createDefaultVectorLayer }

// Document switches and vector edits can discard raster history too.
useEditorStore.subscribe((next, previous) => {
  if (next.document.id !== previous.document.id || (next.history.length === 0 && previous.history !== next.history))
    useHistoryBrush.setState({ source: null })
  if (next.history === previous.history) return
  const detached = next.history.length === 0 ? rasterReferences(previous.document) : new Set<string>()
  const retained = new Set(next.history)
  const removed: number[] = []
  for (const entry of previous.history) {
    if (retained.has(entry)) continue
    for (const id of entry.changedChunks ?? []) detached.add(id)
    if (entry.rasterBeforeId !== undefined) removed.push(entry.rasterBeforeId)
    if (entry.rasterAfterId !== undefined) removed.push(entry.rasterAfterId)
  }
  deleteSnapshots(removed)
  if (detached.size) {
    for (const entry of next.history) for (const id of entry.changedChunks ?? []) detached.delete(id)
    for (const id of rasterReferences(next.document)) detached.delete(id)
    for (const id of detached) deleteRasterData(id)
  }
})

// Cancel before replacing pixels, since two files can share chunk IDs.
function cancelDocumentInteractions() {
  useEditorStore.getState().stopAnimationPlayback()
  if (isFilling()) cancelPaintFill()
  selectPaintArea('', 0, 0, [])
  cancelPencilStroke()
  endSmudgeStroke(true)
  endMixerStroke(true)
  cancelEraserStroke()
  cancelBrushStroke()
  useHistoryBrush.setState({ source: null })
}

beforeDocumentReplacement.add(cancelDocumentInteractions)

// Every whole-drawing replacement (local open, import, new, share/embed load, cloud open)
// runs prepareDocumentReplacement, directly or via decodeDocument. Drop the cloud link there
// so no opener has to remember to: a local copy with the same document id must not inherit
// the link and get auto-saved over the cloud file. openFromCloud and version restore set it again.
function dropCloudLink() {
  retainCloudContext(null)
  documentGeneration++
  const { cloudFileId, cloudLink } = useEditorStore.getState()
  if (cloudFileId !== null || cloudLink !== null) useEditorStore.setState({ cloudFileId: null, cloudLink: null })
}

beforeDocumentReplacement.add(dropCloudLink)
