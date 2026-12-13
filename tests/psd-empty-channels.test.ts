import { expect, test } from 'bun:test'
import { importPSD } from '@/io/psd-import'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { getRasterData } from '@/store/raster-data'

// ibisPaint can omit the entire channel block for zero-area layers, including
// the two-byte compression field. Both neighboring layers carry distinct PackBits data.
function fixture(emptyWidth = 0, declaredLength = 0) {
  const u16 = (n: number) => [(n >>> 8) & 255, n & 255]
  const u32 = (n: number) => [...u16(n >>> 16), ...u16(n)]
  const str = (s: string) => Array.from(new TextEncoder().encode(s))
  const block = (bytes: number[]) => [...u32(bytes.length), ...bytes]
  const records: number[] = []
  const pixels: number[] = []
  for (const [i, name] of ['Ink', 'Gap', 'Dry', 'Top'].entries()) {
    const empty = i === 1 || i === 2
    const channels: number[] = []
    for (const id of [-1, 0, 1, 2]) {
      const plane = empty ? [] : [0, 1, 0, 3, 1, 100 + i * 10 + id, 200 + i * 10 + id]
      channels.push(...u16(id), ...u32(empty ? declaredLength : plane.length))
      pixels.push(...plane)
    }
    records.push(
      ...u32(0),
      ...u32(0),
      ...u32(empty ? emptyWidth : 1),
      ...u32(empty ? emptyWidth : 2),
      ...u16(4),
      ...channels,
      ...str('8BIMnorm'),
      255,
      0,
      0,
      0,
      ...block([...u32(0), ...u32(0), 3, ...str(name)]),
    )
  }
  const info = [...u16(-4), ...records, ...pixels]
  return new Uint8Array([
    ...str('8BPS'),
    ...u16(1),
    ...u32(0),
    ...u16(0),
    ...u16(4),
    ...u32(1),
    ...u32(2),
    ...u16(8),
    ...u16(3),
    ...u32(0),
    ...u32(0),
    ...block([...block(info), ...u32(0)]),
    ...u16(0),
    ...u32(0),
    ...u32(0),
  ]).buffer
}
test('two consecutive zero-byte layers do not consume the next RLE compression marker', async () => {
  let warnings: readonly string[] = []
  const doc = await importPSD(fixture(), (messages) => {
    warnings = messages
    return true
  })
  expect(warnings.join(' ')).toContain('Empty layers')
  const layers = decodeDocument(encodeDocument(doc)).artboards[0]!.layers
  expect(layers.map((l) => l.name)).toEqual(['Ink', 'Top'])
  const rgba = layers.map((l) => {
    if (l.type !== 'raster') throw Error('Expected raster')
    return [...getRasterData(l.imageChunkId)!.data]
  })
  expect(rgba).toEqual([
    [100, 101, 102, 99, 200, 201, 202, 199],
    [130, 131, 132, 129, 230, 231, 232, 229],
  ])
})
test('missing channels on nonempty layers and partial compression markers fail before review', async () => {
  let reviewed = false
  for (const bytes of [fixture(1, 0), fixture(1, 1), fixture(0, 1)]) {
    await expect(importPSD(bytes, () => (reviewed = true))).rejects.toThrow('Incomplete PSD channel')
  }
  expect(reviewed).toBe(false)
})
