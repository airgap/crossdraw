import { pack, unpack } from 'msgpackr'
import type { DesignDocument } from '@/types'
import { collectRasterChunks, restoreRasterChunks, rasterReferences, type RasterChunks } from '@/store/raster-data'
import { migrateData, canMigrate } from '@/io/migrations'

const MAGIC = 'DESIGN'
const FORMAT_VERSION = 3

/**
 * Encode a DesignDocument to a .crow binary buffer.
 *
 * Layout:
 *   [6 bytes] magic "DESIGN"
 *   [4 bytes] version (u32 LE)
 *   [1 byte]  flags
 *   [1 byte]  reserved
 *   [4 bytes] payload length (u32 LE)
 *   [N bytes] MessagePack payload
 *
 * Zstandard compression is deferred until we validate the round-trip
 * without it first (will add in a follow-up).
 */
export function encodeDocument(doc: DesignDocument, pixels?: (id: string) => ImageData | undefined): ArrayBuffer {
  const serializable = prepareForSerialization(doc, pixels)
  const payload = pack(serializable)

  const headerSize = 6 + 4 + 1 + 1 + 4 // magic + version + flags + reserved + payloadLen
  const buffer = new ArrayBuffer(headerSize + payload.byteLength)
  const view = new DataView(buffer)
  const bytes = new Uint8Array(buffer)

  // Magic
  for (let i = 0; i < MAGIC.length; i++) {
    bytes[i] = MAGIC.charCodeAt(i)
  }

  // Version (u32 LE)
  view.setUint32(6, FORMAT_VERSION, true)

  // Flags (u8) — 0 for now (no compression)
  view.setUint8(10, 0)

  // Reserved
  view.setUint8(11, 0)

  // Payload length (u32 LE)
  view.setUint32(12, payload.byteLength, true)

  // Payload
  bytes.set(payload, headerSize)

  return buffer
}

// A file may reuse every chunk ID of the document it replaces.
export const beforePixelRestore = new Set<() => void>()

/**
 * Decode a .crow binary buffer back to a DesignDocument.
 */
export function decodeDocument(buffer: ArrayBuffer): DesignDocument {
  const { document, chunks } = parseDocument(buffer)
  for (const before of beforePixelRestore) before()
  restoreRasterChunks(chunks)
  return document
}

// Recovery checks must never replace pixels in an open document.
export function parseDocument(buffer: ArrayBuffer) {
  const view = new DataView(buffer)
  const bytes = new Uint8Array(buffer)

  // Verify magic
  const magic = String.fromCharCode(...bytes.slice(0, 6))
  if (magic !== MAGIC) {
    throw new Error(`Invalid .crow file: bad magic "${magic}"`)
  }

  // Version
  const version = view.getUint32(6, true)
  if (version > FORMAT_VERSION) {
    throw new Error(`Unsupported .crow version ${version} (max supported: ${FORMAT_VERSION})`)
  }

  if (buffer.byteLength < 16 || view.getUint16(10) !== 0) throw new Error('Invalid .crow header')

  // Payload
  const payloadLength = view.getUint32(12, true)
  const headerSize = 16
  if (payloadLength !== bytes.length - headerSize) throw new Error('Invalid .crow payload length')
  const payloadBytes = bytes.subarray(headerSize)
  let raw = unpack(payloadBytes) as Record<string, unknown>

  // Basic schema validation
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error('Invalid .crow file: payload is not an object')
  }
  if (typeof raw.id !== 'string') {
    throw new Error('Invalid .crow file: missing required field "id" (string)')
  }
  if (!raw.metadata || typeof raw.metadata !== 'object' || Array.isArray(raw.metadata)) {
    throw new Error('Invalid .crow file: missing required field "metadata" (object)')
  }
  if (!Array.isArray(raw.artboards)) {
    throw new Error('Invalid .crow file: missing required field "artboards" (array)')
  }

  // Apply migrations if needed
  if (version < FORMAT_VERSION) {
    if (!canMigrate(version, FORMAT_VERSION)) {
      throw new Error(`Cannot migrate .crow file from version ${version} to ${FORMAT_VERSION}`)
    }
    raw = migrateData(raw, version, FORMAT_VERSION)
  }

  const chunks: RasterChunks = Object.create(null)
  const source = raw.rasterChunks as RasterChunks | undefined
  delete raw.rasterChunks
  const document = raw as unknown as DesignDocument
  for (const board of document.artboards) {
    if (!Array.isArray(board.layers)) throw new Error('Invalid artboard layer list')
    for (const size of [board.width, board.height]) {
      if (size !== undefined && (!Number.isFinite(size) || size < 0 || (size === 0 && !board.isInfinite)))
        throw new Error('Invalid artboard dimensions')
    }
  }
  for (const id of rasterReferences(document)) {
    // A stale buffer with the same ID can make an incomplete file look valid.
    if (!source || !Object.prototype.hasOwnProperty.call(source, id)) throw new Error(`Missing raster data for "${id}"`)
    const chunk = source[id]!
    const { width, height, data } = chunk
    if (
      !Number.isSafeInteger(width) ||
      width <= 0 ||
      !Number.isSafeInteger(height) ||
      height <= 0 ||
      !(data instanceof Uint8Array) ||
      data.byteLength !== width * height * 4
    ) {
      throw new Error(`Invalid raster data for "${id}"`)
    }
    chunks[id] = chunk
  }
  return { document, chunks }
}

/**
 * Prepare document for serialization. Includes raster chunk data
 * from the separate pixel store alongside the document metadata.
 */
function prepareForSerialization(doc: DesignDocument, pixels?: (id: string) => ImageData | undefined): unknown {
  // Collect raster pixel data from the external store
  const rasterChunks = collectRasterChunks(doc, pixels)

  const cleaned = JSON.parse(
    JSON.stringify(doc, (_key, value) => {
      if (typeof ImageData !== 'undefined' && value instanceof ImageData) {
        return { __type: 'ImageData', width: value.width, height: value.height }
      }
      return value
    }),
  )

  if (Object.keys(rasterChunks).length > 0) {
    cleaned.rasterChunks = rasterChunks
  }

  return cleaned
}
