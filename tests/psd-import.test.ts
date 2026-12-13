import { describe, it, expect } from 'bun:test'
import { importPSD } from '@/io/psd-import'
import { getRasterData } from '@/store/raster-data'

// Helper to build a minimal valid PSD buffer
function buildPSD(opts?: {
  width?: number
  height?: number
  depth?: number
  colorMode?: number
  numChannels?: number
  layers?: {
    name: string
    top: number
    left: number
    bottom: number
    right: number
    opacity?: number
    visible?: boolean
    blendMode?: string
    sectionDivider?: number
    tag?: { key: string; bytes: number[] }
    channels?: { id: number; data: Uint8Array }[]
  }[]
}): ArrayBuffer {
  const width = opts?.width ?? 4
  const height = opts?.height ?? 4
  const depth = opts?.depth ?? 8
  const colorMode = opts?.colorMode ?? 3 // RGB
  const numChannels = opts?.numChannels ?? 3
  const layers = opts?.layers ?? []

  // We'll build the buffer piece by piece
  const parts: number[] = []

  function writeBytes(bytes: number[]) {
    parts.push(...bytes)
  }

  function writeString(s: string) {
    for (let i = 0; i < s.length; i++) parts.push(s.charCodeAt(i))
  }

  function writeU16BE(v: number) {
    parts.push((v >> 8) & 0xff, v & 0xff)
  }

  function writeU32BE(v: number) {
    parts.push((v >> 24) & 0xff, (v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff)
  }

  // 1. File Header
  writeString('8BPS') // signature
  writeU16BE(1) // version = 1 (PSD)
  writeBytes([0, 0, 0, 0, 0, 0]) // reserved
  writeU16BE(numChannels) // channels
  writeU32BE(height)
  writeU32BE(width)
  writeU16BE(depth)
  writeU16BE(colorMode)

  // 2. Color Mode Data
  writeU32BE(0) // length = 0

  // 3. Image Resources
  writeU32BE(0) // length = 0

  // 4. Layer and Mask Information
  if (layers.length === 0) {
    writeU32BE(0) // layerMaskInfoLen = 0
  } else {
    // Build the layer info section
    const layerInfoParts: number[] = []

    function lU8(v: number) {
      layerInfoParts.push(v & 0xff)
    }
    function lU16BE(v: number) {
      layerInfoParts.push((v >> 8) & 0xff, v & 0xff)
    }
    function lI16BE(v: number) {
      lU16BE(v < 0 ? v + 0x10000 : v)
    }
    function lI32BE(v: number) {
      const uv = v < 0 ? v + 0x100000000 : v
      layerInfoParts.push((uv >> 24) & 0xff, (uv >> 16) & 0xff, (uv >> 8) & 0xff, uv & 0xff)
    }
    function lU32BE(v: number) {
      layerInfoParts.push((v >> 24) & 0xff, (v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff)
    }
    function lString(s: string) {
      for (let i = 0; i < s.length; i++) layerInfoParts.push(s.charCodeAt(i))
    }

    // Layer count
    lI16BE(layers.length)

    // Layer records
    for (const layer of layers) {
      lI32BE(layer.top)
      lI32BE(layer.left)
      lI32BE(layer.bottom)
      lI32BE(layer.right)

      const chanCount = layer.channels?.length ?? 3
      lU16BE(chanCount)

      const lw = layer.right - layer.left
      const lh = layer.bottom - layer.top
      const pixelCount = Math.max(lw, 0) * Math.max(lh, 0)
      const bytesPerPixel = depth === 16 ? 2 : 1

      for (let c = 0; c < chanCount; c++) {
        const chanId = layer.channels?.[c]?.id ?? c
        lI16BE(chanId)
        // data length = 2 (compression) + uncompressed data
        const dataLen = pixelCount > 0 ? 2 + pixelCount * bytesPerPixel : 2
        lU32BE(dataLen)
      }

      // Blend mode signature
      lString('8BIM')
      // Blend mode key
      const bm = layer.blendMode ?? 'norm'
      lString(bm)

      // Opacity
      lU8(layer.opacity !== undefined ? Math.round(layer.opacity * 255) : 255)
      lU8(0) // clipping
      // Flags: bit 1 set = invisible
      const flags = layer.visible === false ? 0x02 : 0x00
      lU8(flags)
      lU8(0) // filler

      // Extra data
      // Compute extra data: layerMaskData(4) + blendingRanges(4) + name + sectionDivider
      const nameBytes = new TextEncoder().encode(layer.name)
      const nameLen = nameBytes.length
      const nameFieldLen = nameLen + 1
      const namePadding = (4 - (nameFieldLen % 4)) % 4
      const nameTotal = nameFieldLen + namePadding

      let sectionDividerSize = 0
      if (layer.sectionDivider !== undefined) {
        // 8BIM + lsct + len(4) + divider(4) = 16
        sectionDividerSize = 16
      }

      const tagSize = layer.tag ? 12 + layer.tag.bytes.length + (layer.tag.bytes.length % 2) : 0
      const maskSize = layer.channels?.some((c) => c.id === -2) ? 20 : 0
      const extraDataLen = 4 + maskSize + 4 + nameTotal + sectionDividerSize + tagSize
      lU32BE(extraDataLen)

      lU32BE(maskSize)
      if (maskSize) {
        lI32BE(layer.top)
        lI32BE(layer.left)
        lI32BE(layer.bottom)
        lI32BE(layer.right)
        lU8(255)
        lU8(0)
        lU16BE(0)
      }
      // Blending ranges length = 0
      lU32BE(0)

      // Layer name (Pascal string padded to multiple of 4)
      lU8(nameLen)
      for (let i = 0; i < nameLen; i++) lU8(nameBytes[i]!)
      for (let i = 0; i < namePadding; i++) lU8(0)

      // Section divider
      if (layer.sectionDivider !== undefined) {
        lString('8BIM')
        lString('lsct')
        lU32BE(4)
        lU32BE(layer.sectionDivider)
      }
      if (layer.tag) {
        lString('8BIM' + layer.tag.key)
        lU32BE(layer.tag.bytes.length)
        layerInfoParts.push(...layer.tag.bytes)
        if (layer.tag.bytes.length % 2) lU8(0)
      }
    }

    // Channel image data for each layer
    for (const layer of layers) {
      const lw = layer.right - layer.left
      const lh = layer.bottom - layer.top
      const chanCount = layer.channels?.length ?? 3
      const pixelCount = Math.max(lw, 0) * Math.max(lh, 0)
      const bytesPerPixel = depth === 16 ? 2 : 1

      for (let c = 0; c < chanCount; c++) {
        if (pixelCount <= 0) {
          lU16BE(0) // compression = raw
          continue
        }
        lU16BE(0) // compression = 0 (raw)
        if (layer.channels?.[c]?.data) {
          const d = layer.channels[c]!.data
          for (let i = 0; i < d.length; i++) lU8(d[i]!)
        } else {
          // Fill with zeros
          for (let i = 0; i < pixelCount * bytesPerPixel; i++) lU8(128)
        }
      }
    }

    // Now wrap: layerInfoLen(4) + layerInfoParts
    const layerInfoLen = layerInfoParts.length
    // layerMaskInfoLen = 4 (layerInfoLen field) + layerInfoLen
    const layerMaskInfoLen = 4 + layerInfoLen

    writeU32BE(layerMaskInfoLen)
    writeU32BE(layerInfoLen)
    writeBytes(layerInfoParts)
  }

  // 5. Image Data section - minimal (we skip this but need the buffer to end cleanly)
  // PSD spec requires image data section but importPSD only reads up to layer/mask end

  const buf = new ArrayBuffer(parts.length)
  const u8 = new Uint8Array(buf)
  for (let i = 0; i < parts.length; i++) u8[i] = parts[i]!
  return buf
}

describe('importPSD', () => {
  it('should reject non-PSD files', async () => {
    const buf = new ArrayBuffer(50)
    const u8 = new Uint8Array(buf)
    u8[0] = 'N'.charCodeAt(0)
    u8[1] = 'O'.charCodeAt(0)
    u8[2] = 'T'.charCodeAt(0)
    u8[3] = 'P'.charCodeAt(0)

    await expect(importPSD(buf)).rejects.toThrow('Not a PSD file')
  })

  it('should reject grayscale with no layers or merged image', async () => {
    const buf = buildPSD({ colorMode: 1 }) // 1 = Grayscale
    await expect(importPSD(buf)).rejects.toThrow('No readable layers or merged image in PSD')
  })

  it('decodes a grayscale layer, alpha and mask by channel ID independent of order', async () => {
    const buf = buildPSD({
      colorMode: 1,
      numChannels: 2,
      layers: [
        {
          name: 'Shading',
          top: 2,
          left: 1,
          bottom: 3,
          right: 3,
          channels: [
            { id: -2, data: Uint8Array.of(100, 254) },
            { id: -1, data: Uint8Array.of(5, 187) },
            { id: 0, data: Uint8Array.of(78, 201) },
          ],
        },
      ],
    })
    const doc = await importPSD(buf)
    const layer = doc.artboards[0]!.layers[0]!
    if (layer.type !== 'raster' || layer.mask?.type !== 'raster') throw Error('Expected a masked pixel layer')
    expect(layer.transform).toMatchObject({ x: 1, y: 2 })
    expect(layer.mask.transform).toMatchObject({ x: 1, y: 2 })
    expect([...getRasterData(layer.imageChunkId)!.data]).toEqual([78, 78, 78, 5, 201, 201, 201, 187])
    expect([...getRasterData(layer.mask.imageChunkId)!.data]).toEqual([100, 100, 100, 255, 254, 254, 254, 255])
  })

  it('should reject unsupported bit depths', async () => {
    const buf = buildPSD({ depth: 32 })
    await expect(importPSD(buf)).rejects.toThrow('Only 8-bit and 16-bit channels are supported')
  })

  it('should import a minimal PSD with no layers', async () => {
    const buf = buildPSD({ width: 100, height: 50 })
    const doc = await importPSD(buf)

    expect(doc.metadata.width).toBe(100)
    expect(doc.metadata.height).toBe(50)
    expect(doc.metadata.title).toBe('PSD Import')
    expect(doc.metadata.colorspace).toBe('srgb')
    expect(doc.artboards.length).toBe(1)
    expect(doc.artboards[0]!.width).toBe(100)
    expect(doc.artboards[0]!.height).toBe(50)
    expect(doc.artboards[0]!.layers.length).toBe(0)
  })

  it('should import a PSD with a single raster layer', async () => {
    const lw = 4
    const lh = 4
    const pixelCount = lw * lh
    const rData = new Uint8Array(pixelCount)
    const gData = new Uint8Array(pixelCount)
    const bData = new Uint8Array(pixelCount)
    rData.fill(255)
    gData.fill(0)
    bData.fill(128)

    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'Red Layer',
          top: 0,
          left: 0,
          bottom: lh,
          right: lw,
          opacity: 1.0,
          visible: true,
          channels: [
            { id: 0, data: rData },
            { id: 1, data: gData },
            { id: 2, data: bData },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    expect(doc.artboards[0]!.layers.length).toBe(1)

    const layer = doc.artboards[0]!.layers[0]!
    expect(layer.type).toBe('raster')
    expect(layer.name).toBe('Red Layer')
    expect(layer.visible).toBe(true)
    expect(layer.opacity).toBeCloseTo(1.0, 2)
  })

  it('should handle invisible layers', async () => {
    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'Hidden',
          top: 0,
          left: 0,
          bottom: 2,
          right: 2,
          visible: false,
          channels: [
            { id: 0, data: new Uint8Array(4) },
            { id: 1, data: new Uint8Array(4) },
            { id: 2, data: new Uint8Array(4) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    expect(doc.artboards[0]!.layers[0]!.visible).toBe(false)
  })

  it('should map blend modes correctly', async () => {
    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'Multiply',
          top: 0,
          left: 0,
          bottom: 2,
          right: 2,
          blendMode: 'mul ',
          channels: [
            { id: 0, data: new Uint8Array(4) },
            { id: 1, data: new Uint8Array(4) },
            { id: 2, data: new Uint8Array(4) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    expect(doc.artboards[0]!.layers[0]!.blendMode).toBe('multiply')
  })

  it('should handle layer opacity correctly', async () => {
    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'HalfOpacity',
          top: 0,
          left: 0,
          bottom: 2,
          right: 2,
          opacity: 0.5,
          channels: [
            { id: 0, data: new Uint8Array(4) },
            { id: 1, data: new Uint8Array(4) },
            { id: 2, data: new Uint8Array(4) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    expect(doc.artboards[0]!.layers[0]!.opacity).toBeCloseTo(0.5, 1)
  })

  it('should handle empty layers (zero dimensions)', async () => {
    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'Empty',
          top: 5,
          left: 5,
          bottom: 5, // zero height
          right: 5, // zero width
          channels: [
            { id: 0, data: new Uint8Array(0) },
            { id: 1, data: new Uint8Array(0) },
            { id: 2, data: new Uint8Array(0) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    // Empty layers should not be added
    expect(doc.artboards[0]!.layers.length).toBe(0)
  })

  it('should set layer transform from bounds', async () => {
    const buf = buildPSD({
      width: 100,
      height: 100,
      layers: [
        {
          name: 'Offset',
          top: 10,
          left: 20,
          bottom: 30,
          right: 40,
          channels: [
            { id: 0, data: new Uint8Array(20 * 20).fill(100) },
            { id: 1, data: new Uint8Array(20 * 20).fill(100) },
            { id: 2, data: new Uint8Array(20 * 20).fill(100) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    const layer = doc.artboards[0]!.layers[0]! as any
    expect(layer.transform.x).toBe(20) // left
    expect(layer.transform.y).toBe(10) // top
  })

  it('should import groups via section dividers', async () => {
    // PSD layer records are stored bottom-to-top.
    // buildLayers iterates forward (0 → N-1), matching PSD bottom-to-top order.
    // In the PSD file format, a group looks like (from bottom to top in the array):
    //   [0] End marker (sectionDivider=3) — name = "</Layer group>"
    //   [1] Child layer
    //   [2] Group header (sectionDivider=1) — name = "MyGroup"
    // buildLayers processes from index 0 → 2:
    //   i=0: sectionDivider=3 → push stack (start collecting children)
    //   i=1: regular layer → add to stack top's children
    //   i=2: sectionDivider=1 → pop stack, finalize group with name/props
    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: '</Layer group>',
          top: 0,
          left: 0,
          bottom: 0,
          right: 0,
          sectionDivider: 3,
          channels: [
            { id: 0, data: new Uint8Array(0) },
            { id: 1, data: new Uint8Array(0) },
            { id: 2, data: new Uint8Array(0) },
          ],
        },
        {
          name: 'Child',
          top: 0,
          left: 0,
          bottom: 2,
          right: 2,
          channels: [
            { id: 0, data: new Uint8Array(4).fill(200) },
            { id: 1, data: new Uint8Array(4).fill(100) },
            { id: 2, data: new Uint8Array(4).fill(50) },
          ],
        },
        {
          name: 'MyGroup',
          top: 0,
          left: 0,
          bottom: 0,
          right: 0,
          sectionDivider: 1,
          channels: [
            { id: 0, data: new Uint8Array(0) },
            { id: 1, data: new Uint8Array(0) },
            { id: 2, data: new Uint8Array(0) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    const layers = doc.artboards[0]!.layers
    expect(layers.length).toBe(1)
    expect(layers[0]!.type).toBe('group')
    expect(layers[0]!.name).toBe('MyGroup')
    expect((layers[0] as any).children.length).toBe(1)
    expect((layers[0] as any).children[0].name).toBe('Child')
  })

  it('should handle 16-bit depth', async () => {
    const lw = 2
    const lh = 2
    const pixelCount = lw * lh
    // 16-bit: 2 bytes per pixel per channel
    const rData = new Uint8Array(pixelCount * 2)
    const gData = new Uint8Array(pixelCount * 2)
    const bData = new Uint8Array(pixelCount * 2)
    // Set high bytes
    for (let i = 0; i < pixelCount; i++) {
      rData[i * 2] = 200 // high byte
      gData[i * 2] = 100
      bData[i * 2] = 50
    }

    const buf = buildPSD({
      width: 10,
      height: 10,
      depth: 16,
      layers: [
        {
          name: '16bit',
          top: 0,
          left: 0,
          bottom: lh,
          right: lw,
          channels: [
            { id: 0, data: rData },
            { id: 1, data: gData },
            { id: 2, data: bData },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    expect(doc.artboards[0]!.layers.length).toBe(1)
    expect(doc.artboards[0]!.layers[0]!.type).toBe('raster')
  })

  it('should import multiple layers in correct order', async () => {
    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'Bottom',
          top: 0,
          left: 0,
          bottom: 2,
          right: 2,
          channels: [
            { id: 0, data: new Uint8Array(4) },
            { id: 1, data: new Uint8Array(4) },
            { id: 2, data: new Uint8Array(4) },
          ],
        },
        {
          name: 'Top',
          top: 0,
          left: 0,
          bottom: 2,
          right: 2,
          channels: [
            { id: 0, data: new Uint8Array(4) },
            { id: 1, data: new Uint8Array(4) },
            { id: 2, data: new Uint8Array(4) },
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    // PSD layers are bottom-to-top; Crossdraw also stores bottom-to-top
    // (layers[0] drawn first = bottom, layers[last] drawn last = top)
    expect(doc.artboards[0]!.layers.length).toBe(2)
    expect(doc.artboards[0]!.layers[0]!.name).toBe('Bottom')
    expect(doc.artboards[0]!.layers[1]!.name).toBe('Top')
  })

  it('should produce a document with expected structure', async () => {
    const buf = buildPSD({ width: 50, height: 30 })
    const doc = await importPSD(buf)

    expect(doc.id).toBeTruthy()
    expect(doc.metadata).toBeTruthy()
    expect(doc.artboards).toBeInstanceOf(Array)
    expect(doc.assets.gradients).toBeInstanceOf(Array)
    expect(doc.assets.patterns).toBeInstanceOf(Array)
    expect(doc.assets.colors).toBeInstanceOf(Array)
  })

  it('should handle layers with alpha channel', async () => {
    const lw = 2
    const lh = 2
    const pixelCount = lw * lh

    const buf = buildPSD({
      width: 10,
      height: 10,
      layers: [
        {
          name: 'WithAlpha',
          top: 0,
          left: 0,
          bottom: lh,
          right: lw,
          channels: [
            { id: -1, data: new Uint8Array(pixelCount).fill(128) }, // alpha
            { id: 0, data: new Uint8Array(pixelCount).fill(255) }, // R
            { id: 1, data: new Uint8Array(pixelCount).fill(0) }, // G
            { id: 2, data: new Uint8Array(pixelCount).fill(0) }, // B
          ],
        },
      ],
    })

    const doc = await importPSD(buf)
    expect(doc.artboards[0]!.layers.length).toBe(1)
  })

  it('should handle various blend modes', async () => {
    const modes: [string, string][] = [
      ['norm', 'normal'],
      ['dark', 'darken'],
      ['lite', 'lighten'],
      ['scrn', 'screen'],
      ['over', 'overlay'],
      ['diff', 'difference'],
    ]

    for (const [psdMode, expected] of modes) {
      const buf = buildPSD({
        width: 10,
        height: 10,
        layers: [
          {
            name: `Mode_${psdMode}`,
            top: 0,
            left: 0,
            bottom: 2,
            right: 2,
            blendMode: psdMode,
            channels: [
              { id: 0, data: new Uint8Array(4) },
              { id: 1, data: new Uint8Array(4) },
              { id: 2, data: new Uint8Array(4) },
            ],
          },
        ],
      })

      const doc = await importPSD(buf)
      expect(doc.artboards[0]!.layers[0]!.blendMode).toBe(expected as any)
    }
  })
})

describe('independent PSD adjustment records', () => {
  const bounds = { top: 0, left: 0, bottom: 0, right: 0 }
  const base = { ...bounds, name: 'Source', bottom: 1, right: 1 }
  function tagged(key: string, bytes: number[]) {
    return { ...bounds, name: key, tag: { key, bytes } }
  }
  const hue = [0, 2, 0, 0, 0, 0, 0, 25, 0, 0, 255, 226, 0, 42, 255, 247, ...new Array(84).fill(0)]
  const curves = [0, 0, 1, 0, 0, 0, 1, 0, 3, 0, 0, 0, 0, 0, 144, 0, 80, 0, 255, 0, 255]
  const mixer = [
    0,
    1,
    0,
    0,
    ...[0, 110, 255, 246, 0, 0, 0, 0, 0, 0],
    ...[0, 0, 0, 100, 0, 0, 0, 0, 0, 0],
    ...[0, 0, 0, 0, 0, 100, 0, 0, 0, 0],
    ...new Array(10).fill(0),
  ]
  function changed(bytes: number[], offset: number, value: number) {
    const copy = bytes.slice()
    copy[offset] = value
    return copy
  }

  it('reads signed hue and mixer values, output-first curves and padded or unpadded level fields', async () => {
    const bytes = buildPSD({
      layers: [
        base,
        tagged('nvrt', []),
        tagged('thrs', [0, 70]),
        tagged('post', [0, 12, 0, 0]),
        tagged('hue2', hue),
        tagged('curv', curves),
        tagged('mixr', mixer),
      ],
    })
    const layers = (await importPSD(bytes)).artboards[0]!.layers
    expect(layers).toHaveLength(7)
    expect(layers[1]).toMatchObject({ type: 'filter', filterParams: { kind: 'color-adjust', adjustType: 'invert' } })
    expect(layers[2]).toMatchObject({ filterParams: { adjustType: 'threshold', thresholdValue: 70 } })
    expect(layers[3]).toMatchObject({ filterParams: { adjustType: 'posterize', levels: 12 } })
    expect(layers[4]).toMatchObject({
      type: 'adjustment',
      adjustmentType: 'hue-sat',
      params: { hue: -30, saturation: 42, lightness: -9 },
    })
    expect(layers[5]).toMatchObject({
      adjustmentType: 'curves',
      params: {
        points: [
          [0, 0],
          [80, 144],
          [255, 255],
        ],
      },
    })
    expect(layers[6]).toMatchObject({
      filterParams: {
        adjustType: 'channel-mixer',
        channelMatrix: { rr: 1.1, rg: -0.1, rb: 0, gr: 0, gg: 1, gb: 0, br: 0, bg: 0, bb: 1 },
      },
    })
  })
  it('requires explicit review for unsupported versions, colorize, channel controls and conflicting extended curves', async () => {
    for (const record of [
      tagged('hue2', changed(hue, 1, 3)),
      tagged('hue2', changed(hue, 2, 1)),
      tagged('hue2', changed(hue, 27, 1)),
      tagged('mixr', changed(mixer, 1, 2)),
      tagged('mixr', changed(mixer, 3, 1)),
      tagged('mixr', changed(mixer, 13, 20)),
      tagged('curv', changed(curves, 2, 2)),
      tagged('curv', changed(curves, 6, 2)),
      tagged('curv', [...curves, 67, 114, 118, 32, 0, 4, 0, 0, 0, 1, 0, 0, ...changed(curves.slice(7), 7, 23)]),
      tagged('post', [0, 1]),
      tagged('thrs', [1, 1]),
    ]) {
      const bytes = buildPSD({ layers: [base, record] })
      await expect(importPSD(bytes)).rejects.toThrow('Unsupported adjustment')
      let warnings: readonly string[] = []
      await expect(
        importPSD(bytes, (w) => {
          warnings = w
          return false
        }),
      ).rejects.toMatchObject({ name: 'AbortError' })
      expect(warnings.join(' ')).toContain(record.name)
      expect((await importPSD(bytes, () => true)).artboards[0]!.layers.map((l) => l.name)).toEqual(['Source'])
    }
  })
  it('bounds each adjustment before accessing subsequent layer records', async () => {
    for (const record of [
      tagged('curv', curves.slice(0, -1)),
      tagged('mixr', mixer.slice(0, -1)),
      tagged('post', [0]),
      tagged('hue2', hue.slice(0, -1)),
    ]) {
      await expect(importPSD(buildPSD({ layers: [record, base] }), () => true)).rejects.toThrow(
        'Invalid PSD block length',
      )
    }
  })
})

describe('independent PSD vector mask records', () => {
  function documentBytes(mask: number[]) {
    return buildPSD({
      width: 4,
      height: 2,
      layers: [{ name: 'Masked', top: 0, left: 0, bottom: 2, right: 4, tag: { key: 'vmsk', bytes: mask } }],
    })
  }
  const fill = [0, 6, ...new Array(24).fill(0), 0, 8, ...new Array(24).fill(0)]
  const closed = [0, 0, 0, 3, 0, 1, 0, 1, ...new Array(18).fill(0)]
  const knot = (y: number, x: number) => [0, 2, ...Array(3).fill([y, 0, 0, 0, x, 0, 0, 0]).flat()]
  const triangle = [0, 0, 0, 3, 0, 0, 0, 0, ...fill, ...closed, ...knot(0, 0), ...knot(0, 1), ...knot(1, 1)]
  it('converts document-normalized Y/X in 8.24 format to path vertices', async () => {
    const imported = await importPSD(documentBytes(triangle))
    expect(imported.artboards[0]!.layers[0]!.mask).toMatchObject({
      type: 'vector',
      visible: true,
      paths: [
        {
          closed: true,
          fillRule: 'evenodd',
          segments: [
            { type: 'move', x: 0, y: 0 },
            { type: 'line', x: 4, y: 0 },
            { type: 'line', x: 4, y: 2 },
            { type: 'close' },
          ],
        },
      ],
    })
  })
  it('refuses truncated knots and requires review before losing inverted, compound or unknown-version masks', async () => {
    await expect(importPSD(documentBytes(triangle.slice(0, -1)), () => true)).rejects.toThrow(
      'Invalid PSD block length',
    )
    for (const mask of [
      [0, 0, 0, 4, ...triangle.slice(4)],
      [...triangle.slice(0, 7), 1, ...triangle.slice(8)],
      [...triangle, ...triangle.slice(60)],
    ]) {
      const bytes = documentBytes(mask)
      await expect(importPSD(bytes)).rejects.toThrow('Unsupported vector mask')
      let report: readonly string[] = []
      await expect(
        importPSD(bytes, (w) => {
          report = w
          return false
        }),
      ).rejects.toMatchObject({ name: 'AbortError' })
      expect(report.join(' ')).toContain('Masked')
    }
  })
})
