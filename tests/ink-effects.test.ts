import { describe, expect, test } from 'bun:test'
import { applyEdgeStyle } from '@/effects/ink-effects'

function block() {
  const data = new Uint8ClampedArray(12 * 12 * 4)
  for (let y = 3; y < 9; y++) for (let x = 3; x < 9; x++) data.set([80, 80, 80, 255], (y * 12 + x) * 4)
  return { data, width: 12, height: 12, colorSpace: 'srgb' } as ImageData
}

describe('Layer styles', () => {
  test('outline respects position independently of the object stroke', () => {
    for (const position of ['inside', 'outside', 'center'] as const) {
      const { data } = applyEdgeStyle(block(), { kind: 'edge-stroke', size: 2, position, color: '#ff0000' }, 1)
      expect(data[(6 * 12 + 3) * 4]).toBe(position === 'outside' ? 80 : 255)
      expect(data[(6 * 12 + 2) * 4 + 3]).toBe(position === 'inside' ? 0 : 255)
      expect(data[(6 * 12 + 1) * 4 + 3]).toBe(position === 'outside' ? 255 : 0)
      expect(data[(6 * 12 + 6) * 4]).toBe(80)
    }
  })
  test('inner glow preserves coverage and shades only the inside boundary', () => {
    const image = block()
    const { data } = applyEdgeStyle(
      image,
      { kind: 'inner-glow', size: 2, blendMode: 'screen', choke: 0.5, color: '#ffffff' },
      0.5,
    )
    expect(data[(6 * 12 + 3) * 4]).toBe(168)
    expect(data[(6 * 12 + 4) * 4]).toBe(124)
    expect(data[(6 * 12 + 6) * 4]).toBe(80)
    expect(data[(6 * 12 + 2) * 4 + 3]).toBe(0)
  })
  test('a gradient map uses luminance and preserves alpha', () => {
    const image = block()
    image.data.set([255, 255, 255, 128])
    const { data } = applyEdgeStyle(image, { kind: 'gradient-map', color: '#ff0000', endColor: '#0000ff' }, 1)
    expect([...data.slice(0, 4)]).toEqual([0, 0, 255, 128])
    expect([...data.slice(4, 8)]).toEqual([255, 0, 0, 0])
    expect(data[(6 * 12 + 6) * 4]).toBe(175)
    expect(data[(6 * 12 + 6) * 4 + 2]).toBe(80)
  })
})
