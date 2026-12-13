import { v4 as uuid } from 'uuid'
import { checksum } from '@/io/checksum'
/**
 * Mesh Warp tool — NxM grid deformation for raster layers.
 *
 * The user drags grid points to deform the image.  For each cell (quad) in the
 * deformed grid, we use inverse bilinear mapping (Newton iteration) to find the
 * source pixel for every destination pixel, then sample with bilinear
 * interpolation.
 */

import { bilinearSample } from '@/filters/distort'
import { getRasterData, storeRasterData } from '@/store/raster-data'
import { useEditorStore, getActiveArtboard } from '@/store/editor.store'

// ── Types ────────────────────────────────────────────────────────────────────

export interface Point2D {
  x: number
  y: number
}

export interface MeshWarpState {
  active: boolean
  /** Current (deformed) grid positions: [row][col] */
  gridPoints: Point2D[][]
  /** Original (undeformed) grid positions */
  originalGrid: Point2D[][]
  /** Grid dimensions */
  rows: number
  cols: number
  /** Layer bounds */
  layerBounds: { x: number; y: number; width: number; height: number }
  /** Chunk ID of the raster layer */
  originalChecksum: number
  outputChecksum: number
  layerId: string | null
  chunkId: string | null
  /** Original image snapshot */
  originalSnapshot: ImageData | null
}

export interface MeshWarpSettings {
  gridRows: number
  gridCols: number
  showGrid: boolean
}

// ── Module state ─────────────────────────────────────────────────────────────

const state: MeshWarpState = {
  active: false,
  gridPoints: [],
  originalGrid: [],
  rows: 0,
  cols: 0,
  layerBounds: { x: 0, y: 0, width: 0, height: 0 },
  originalChecksum: 0,
  outputChecksum: 0,
  layerId: null,
  chunkId: null,
  originalSnapshot: null,
}

const defaultSettings: MeshWarpSettings = {
  gridRows: 4,
  gridCols: 4,
  showGrid: true,
}

let currentSettings: MeshWarpSettings = { ...defaultSettings }

// ── Settings ─────────────────────────────────────────────────────────────────

export function getMeshWarpSettings(): MeshWarpSettings {
  return { ...currentSettings }
}

export function setMeshWarpSettings(patch: Partial<MeshWarpSettings>): void {
  Object.assign(currentSettings, patch)
}

// ── Query ────────────────────────────────────────────────────────────────────

export function isMeshWarpActive(): boolean {
  return state.active
}

export function getMeshWarpGrid(): { points: Point2D[][]; rows: number; cols: number } {
  return {
    points: state.gridPoints.map((row) => row.map((p) => ({ ...p }))),
    rows: state.rows,
    cols: state.cols,
  }
}

// ── Grid helpers ─────────────────────────────────────────────────────────────

function createGrid(
  bounds: { x: number; y: number; width: number; height: number },
  rows: number,
  cols: number,
): Point2D[][] {
  const grid: Point2D[][] = []
  for (let r = 0; r <= rows; r++) {
    const row: Point2D[] = []
    for (let c = 0; c <= cols; c++) {
      row.push({
        x: bounds.x + (c / cols) * bounds.width,
        y: bounds.y + (r / rows) * bounds.height,
      })
    }
    grid.push(row)
  }
  return grid
}

function cloneGrid(grid: Point2D[][]): Point2D[][] {
  return grid.map((row) => row.map((p) => ({ ...p })))
}

// ── Inverse bilinear mapping ─────────────────────────────────────────────────

/**
 * Given a deformed quad (p00, p10, p01, p11) and a point (px, py) inside it,
 * find the parametric coordinates (u, v) in [0,1]x[0,1] using Newton iteration.
 *
 * The bilinear mapping is:
 *   P(u,v) = (1-u)(1-v)*p00 + u*(1-v)*p10 + (1-u)*v*p01 + u*v*p11
 *
 * Returns [u, v] or null if the point is outside the quad.
 */
export function inverseBilinear(
  px: number,
  py: number,
  p00: Point2D,
  p10: Point2D,
  p01: Point2D,
  p11: Point2D,
): [number, number] | null {
  // Coefficients: P(u,v) = A + B*u + C*v + D*u*v
  const ax = p00.x
  const ay = p00.y
  const bx = p10.x - p00.x
  const by = p10.y - p00.y
  const cx = p01.x - p00.x
  const cy = p01.y - p00.y
  const dx = p11.x - p10.x - p01.x + p00.x
  const dy = p11.y - p10.y - p01.y + p00.y

  // Newton iteration to solve:
  //   f(u,v) = A + B*u + C*v + D*u*v - P = 0
  let u = 0.5
  let v = 0.5

  for (let iter = 0; iter < 20; iter++) {
    const fx = ax + bx * u + cx * v + dx * u * v - px
    const fy = ay + by * u + cy * v + dy * u * v - py

    // Check convergence
    if (Math.abs(fx) < 1e-6 && Math.abs(fy) < 1e-6) break

    // Jacobian
    const j00 = bx + dx * v // df_x/du
    const j01 = cx + dx * u // df_x/dv
    const j10 = by + dy * v // df_y/du
    const j11 = cy + dy * u // df_y/dv

    const det = j00 * j11 - j01 * j10
    if (Math.abs(det) < 1e-12) return null

    const invDet = 1 / det
    u -= (j11 * fx - j01 * fy) * invDet
    v -= (-j10 * fx + j00 * fy) * invDet
  }

  // Accept if within bounds (with small tolerance)
  if (u < -0.01 || u > 1.01 || v < -0.01 || v > 1.01) return null

  return [Math.max(0, Math.min(1, u)), Math.max(0, Math.min(1, v))]
}

// ── Warp application ─────────────────────────────────────────────────────────

/**
 * Apply a mesh warp deformation to an ImageData.
 *
 * For each pixel in the output, determine which deformed grid cell it falls
 * into, compute the inverse bilinear parametric coordinates, map back to
 * the original grid cell, and sample the source image.
 */
export function applyMeshWarp(
  src: ImageData,
  gridPoints: Point2D[][],
  originalGrid: Point2D[][],
  rows: number,
  cols: number,
): ImageData {
  const { width: w, height: h } = src
  const dst = new ImageData(w, h)
  const dd = dst.data

  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      let found = false

      // Search grid cells for the one containing this pixel
      for (let r = 0; r < rows && !found; r++) {
        for (let c = 0; c < cols && !found; c++) {
          const dp00 = gridPoints[r]![c]!
          const dp10 = gridPoints[r]![c + 1]!
          const dp01 = gridPoints[r + 1]![c]!
          const dp11 = gridPoints[r + 1]![c + 1]!

          if (
            x < Math.min(dp00.x, dp01.x, dp10.x, dp11.x) ||
            x > Math.max(dp00.x, dp01.x, dp10.x, dp11.x) ||
            y < Math.min(dp00.y, dp01.y, dp10.y, dp11.y) ||
            y > Math.max(dp00.y, dp01.y, dp10.y, dp11.y)
          )
            continue
          const uv = inverseBilinear(x, y, dp00, dp10, dp01, dp11)
          if (!uv) continue

          const [u, v] = uv

          // Map back to original grid cell
          const op00 = originalGrid[r]![c]!
          const op10 = originalGrid[r]![c + 1]!
          const op01 = originalGrid[r + 1]![c]!
          const op11 = originalGrid[r + 1]![c + 1]!

          const sx = (1 - u) * (1 - v) * op00.x + u * (1 - v) * op10.x + (1 - u) * v * op01.x + u * v * op11.x
          const sy = (1 - u) * (1 - v) * op00.y + u * (1 - v) * op10.y + (1 - u) * v * op01.y + u * v * op11.y

          if (sx >= 0 && sx < w && sy >= 0 && sy < h) {
            const [rv, g, b, a] = bilinearSample(src, sx, sy)
            const idx = (y * w + x) * 4
            dd[idx] = rv
            dd[idx + 1] = g
            dd[idx + 2] = b
            dd[idx + 3] = a
          }
          found = true
        }
      }
    }
  }

  return dst
}

// ── Tool lifecycle ───────────────────────────────────────────────────────────

/**
 * Begin a mesh warp session on the current raster layer.
 */
export function beginMeshWarp(bounds: { x: number; y: number; width: number; height: number }): boolean {
  const store = useEditorStore.getState()
  const artboard = getActiveArtboard()
  if (!artboard) return false

  const selectedId = store.selection.layerIds[0]
  const layer = artboard.layers.find((l) => l.id === selectedId)
  if (
    store.readOnlyMode ||
    store.selection.layerIds.length !== 1 ||
    layer?.type !== 'raster' ||
    layer.locked ||
    !layer.visible
  )
    return false
  const mesh = layer.meshWarp
  const source = getRasterData(mesh?.sourceChunkId ?? layer.imageChunkId)
  const output = getRasterData(layer.imageChunkId)
  if (!source || !output) throw new Error('Missing mesh pixels')
  if (mesh && mesh.renderedChecksum !== checksum(output.data)) {
    throw new Error('Pixels changed after warping. Bake the current result before starting a new mesh.')
  }
  if (bounds.x !== 0 || bounds.y !== 0 || bounds.width !== source.width || bounds.height !== source.height)
    throw new Error('Use local pixel bounds for the mesh.')
  state.originalChecksum = checksum(source.data)
  state.outputChecksum = checksum(output.data)
  state.originalSnapshot = source
  state.layerId = layer.id
  state.chunkId = layer.imageChunkId
  state.layerBounds = { ...bounds }
  state.rows = mesh ? mesh.grid.length - 1 : currentSettings.gridRows
  state.cols = mesh ? mesh.grid[0]!.length - 1 : currentSettings.gridCols
  state.originalGrid = createGrid(bounds, state.rows, state.cols)
  state.gridPoints = cloneGrid(mesh?.grid ?? state.originalGrid)
  state.active = true

  return true
}

/**
 * Drag a grid point to a new position.
 */
export function dragGridPoint(row: number, col: number, x: number, y: number): void {
  if (!state.active) return
  if (row < 0 || row > state.rows || col < 0 || col > state.cols) return
  state.gridPoints[row]![col] = { x, y }
}

export function meshPreview() {
  if (!state.originalSnapshot) throw new Error('No active mesh')
  return applyMeshWarp(state.originalSnapshot, state.gridPoints, state.originalGrid, state.rows, state.cols)
}

export function commitMeshWarp(): boolean {
  if (!state.active || !state.chunkId || !state.originalSnapshot) return false
  const board = getActiveArtboard()
  const layer = board?.layers.find((l) => l.id === state.layerId)
  const store = useEditorStore.getState()
  if (!board || layer?.type !== 'raster' || layer.imageChunkId !== state.chunkId || layer.locked || store.readOnlyMode)
    return false
  const current = getRasterData(state.chunkId)
  const original = getRasterData(layer.meshWarp?.sourceChunkId ?? state.chunkId)
  if (
    !current ||
    !original ||
    original !== state.originalSnapshot ||
    checksum(original.data) !== state.originalChecksum ||
    checksum(current.data) !== state.outputChecksum
  )
    return false
  const result = meshPreview()
  // Keep both the original and each committed render addressable across Undo and Redo.
  const imageChunkId = uuid()
  storeRasterData(imageChunkId, result)
  store.updateLayer(board.id, layer.id, {
    imageChunkId,
    meshWarp: {
      sourceChunkId: layer.meshWarp?.sourceChunkId ?? state.chunkId,
      grid: cloneGrid(state.gridPoints),
      renderedChecksum: checksum(result.data),
    },
  })
  cancelMeshWarp()
  return true
}

export function cancelMeshWarp(): void {
  state.rows = 0
  state.cols = 0
  state.active = false
  state.layerId = null
  state.chunkId = null
  state.originalSnapshot = null
  state.gridPoints = []
  state.originalGrid = []
}
