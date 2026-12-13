import { zlibSync } from 'fflate'
import { applyFrame } from '@/animation/timeline'
import { renderArtboardCanvas } from '@/io/raster-export'
import type { Artboard } from '@/types'

const crcTable = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let bit = 0; bit < 8; bit++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1
  return n
})

function chunk(type: string, payload: Uint8Array) {
  const result = new Uint8Array(payload.length + 12)
  const fields = new DataView(result.buffer)
  fields.setUint32(0, payload.length)
  result.set(new TextEncoder().encode(type), 4)
  result.set(payload, 8)
  let crc = 0xffffffff
  for (let i = 4; i < result.length - 4; i++) crc = crcTable[(crc ^ result[i]!) & 255]! ^ (crc >>> 8)
  fields.setUint32(result.length - 4, ~crc)
  return result
}

export async function animatedPng(board: Artboard): Promise<ArrayBuffer> {
  const timeline = board.animation
  if (!timeline?.frames.length) throw new Error('No frames to export')
  const { width, height } = board
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1)
    throw new Error('Use whole pixel artboard dimensions for replay')
  const header = new Uint8Array(13)
  const size = new DataView(header.buffer)
  size.setUint32(0, width)
  size.setUint32(4, height)
  header[8] = 8
  header[9] = 6
  const control = new Uint8Array(8)
  const animation = new DataView(control.buffer)
  animation.setUint32(0, timeline.frames.length)
  animation.setUint32(4, timeline.loop ? 0 : 1)
  const pieces = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', header), chunk('acTL', control)]
  let sequence = 0
  const row = width * 4
  const raw = new Uint8Array((row + 1) * height)
  for (const [index, frame] of timeline.frames.entries()) {
    const canvas = await renderArtboardCanvas(applyFrame(timeline, index, board))
    const pixels = canvas.getContext('2d')!.getImageData(0, 0, width, height).data
    for (let y = 0; y < height; y++) raw.set(pixels.subarray(row * y, row * (y + 1)), (row + 1) * y + 1)
    // Full-canvas SOURCE replacement clears transparent pixels left by the previous cel.
    const frameControl = new Uint8Array(26)
    const fields = new DataView(frameControl.buffer)
    fields.setUint32(0, sequence++)
    fields.setUint32(4, width)
    fields.setUint32(8, height)
    const numerator = frame.duration || 1
    const denominator = frame.duration ? 1000 : timeline.fps
    if (![numerator, denominator].every((n) => Number.isInteger(n) && n > 0 && n <= 65535))
      throw new Error('Frame duration is outside the APNG timing range')
    fields.setUint16(20, numerator)
    fields.setUint16(22, denominator)
    pieces.push(chunk('fcTL', frameControl))
    const compressed = zlibSync(raw, { level: 3 })
    if (index === 0) pieces.push(chunk('IDAT', compressed))
    else {
      const data = new Uint8Array(4 + compressed.length)
      new DataView(data.buffer).setUint32(0, sequence++)
      data.set(compressed, 4)
      pieces.push(chunk('fdAT', data))
    }
    await new Promise<void>((done) => setTimeout(done, 0))
  }
  pieces.push(chunk('IEND', new Uint8Array(0)))
  return new Blob(pieces, { type: 'image/apng' }).arrayBuffer()
}
