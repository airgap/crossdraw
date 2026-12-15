import { describe, test, expect } from 'bun:test'
import { encodeGIF, encodeAnimatedGIF } from '@/io/gif-encoder'
import { decodeGIF, isAnimatedGIF } from '@/io/gif-decoder'

describe('gif-decoder', () => {
  function makeImageData(w: number, h: number, r: number, g: number, b: number): ImageData {
    const data = new Uint8ClampedArray(w * h * 4)
    for (let i = 0; i < w * h; i++) {
      data[i * 4] = r
      data[i * 4 + 1] = g
      data[i * 4 + 2] = b
      data[i * 4 + 3] = 255
    }
    return new ImageData(data, w, h)
  }

  describe('single-frame GIF', () => {
    test('decodes dimensions correctly', () => {
      const img = makeImageData(10, 8, 255, 0, 0)
      const encoded = encodeGIF(img)
      const decoded = decodeGIF(encoded.buffer as ArrayBuffer)

      expect(decoded.width).toBe(10)
      expect(decoded.height).toBe(8)
      expect(decoded.frames.length).toBe(1)
    })

    test('decodes pixel data', () => {
      const img = makeImageData(4, 4, 255, 0, 0)
      const encoded = encodeGIF(img)
      const decoded = decodeGIF(encoded.buffer as ArrayBuffer)

      const frame = decoded.frames[0]!
      expect(frame.imageData.width).toBe(4)
      expect(frame.imageData.height).toBe(4)

      // Check first pixel is reddish (quantization may shift exact values)
      const r = frame.imageData.data[0]!
      const g = frame.imageData.data[1]!
      const b = frame.imageData.data[2]!
      expect(r).toBeGreaterThan(200)
      expect(g).toBeLessThan(50)
      expect(b).toBeLessThan(50)
    })

    test('keeps long runs of the most frequent color', () => {
      const img = makeImageData(512, 2, 42, 105, 230)
      img.data.set([255, 255, 255, 255], 512 * 4)
      const { frames } = decodeGIF(encodeGIF(img).buffer as ArrayBuffer)
      expect(frames[0]!.imageData.data).toEqual(img.data)
    })

    test('distinguishes transparent pixels from the dominant color', () => {
      const img = makeImageData(4, 2, 120, 40, 10)
      img.data.fill(0, 0, 4)
      const { frames } = decodeGIF(encodeGIF(img).buffer as ArrayBuffer)
      expect(frames[0]!.imageData.data).toEqual(img.data)
    })

    test('decodes the end marker when the last pixel changes code width', () => {
      const img = makeImageData(255, 1, 0, 0, 0)
      for (let x = 0; x < img.width; x++) {
        img.data[4 * x] = (x & 31) << 3
        img.data[4 * x + 1] = (x >> 5) << 3
      }
      const { frames } = decodeGIF(encodeGIF(img).buffer as ArrayBuffer)
      expect(frames[0]!.imageData.data).toEqual(img.data)
    })

    test('isAnimatedGIF returns false', () => {
      const img = makeImageData(4, 4, 0, 0, 255)
      const encoded = encodeGIF(img)
      expect(isAnimatedGIF(encoded.buffer as ArrayBuffer)).toBe(false)
    })
  })

  describe('animated GIF', () => {
    test('keeps palette indices across code width changes and dictionary resets', () => {
      const img = makeImageData(256, 256, 0, 0, 0)
      let seed = 42
      for (let i = 0; i < img.data.length; i += 4) {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0
        img.data[i] = (seed >>> 24) & 224
        img.data[i + 1] = (seed >>> 21) & 224
        img.data[i + 2] = (seed >>> 18) & 192
      }
      const bytes = encodeAnimatedGIF([img, img], { delayMs: 120, loopCount: 0 })
      const { frames } = decodeGIF(bytes.buffer as ArrayBuffer)
      expect(frames).toHaveLength(2)
      for (const frame of frames) expect(frame.imageData.data).toEqual(img.data)
    })

    test('clears previous paint where the next frame is transparent', () => {
      const first = makeImageData(4, 2, 200, 10, 4)
      const second = makeImageData(4, 2, 0, 50, 180)
      second.data.fill(0, 4)
      const encoded = encodeAnimatedGIF([first, second], { delayMs: 250, loopCount: 1 })
      const { frames } = decodeGIF(encoded.buffer as ArrayBuffer)
      expect(frames[0]!.imageData.data).toEqual(first.data)
      expect(frames[1]!.imageData.data).toEqual(second.data)
    })

    test('refuses incompatible frames and values outside GIF fields', () => {
      const first = makeImageData(4, 2, 200, 10, 4)
      const other = makeImageData(2, 4, 200, 10, 4)
      expect(() => encodeAnimatedGIF([first, other], { delayMs: 20, loopCount: 0 })).toThrow('dimensions')
      expect(() => encodeAnimatedGIF([first], { delayMs: 655360, loopCount: 0 })).toThrow('delay')
      expect(() => encodeAnimatedGIF([first], { delayMs: 20, loopCount: 65536 })).toThrow('loop')
      expect(() => encodeGIF(makeImageData(65536, 1, 0, 0, 0))).toThrow('dimensions')
    })

    test('decodes multiple frames', () => {
      const frame1 = makeImageData(8, 8, 255, 0, 0)
      const frame2 = makeImageData(8, 8, 0, 255, 0)
      const frame3 = makeImageData(8, 8, 0, 0, 255)

      const encoded = encodeAnimatedGIF([frame1, frame2, frame3], {
        delayMs: 200,
        loopCount: 0,
      })

      const decoded = decodeGIF(encoded.buffer as ArrayBuffer)

      expect(decoded.width).toBe(8)
      expect(decoded.height).toBe(8)
      expect(decoded.frames.length).toBe(3)
      expect(decoded.loopCount).toBe(0)
    })

    test('preserves frame delays', () => {
      const frame1 = makeImageData(4, 4, 255, 0, 0)
      const frame2 = makeImageData(4, 4, 0, 255, 0)

      const encoded = encodeAnimatedGIF([frame1, frame2], {
        delayMs: 500,
        loopCount: 3,
      })

      const decoded = decodeGIF(encoded.buffer as ArrayBuffer)

      // 500ms → 50 centiseconds → 500ms back
      expect(decoded.frames[0]!.delayMs).toBe(500)
      expect(decoded.frames[1]!.delayMs).toBe(500)
      expect(decoded.loopCount).toBe(3)
    })

    test('isAnimatedGIF returns true', () => {
      const frame1 = makeImageData(4, 4, 255, 0, 0)
      const frame2 = makeImageData(4, 4, 0, 255, 0)

      const encoded = encodeAnimatedGIF([frame1, frame2], {
        delayMs: 100,
        loopCount: 0,
      })

      expect(isAnimatedGIF(encoded.buffer as ArrayBuffer)).toBe(true)
    })

    test('frames have correct imageData dimensions', () => {
      const frame1 = makeImageData(16, 12, 100, 100, 100)
      const frame2 = makeImageData(16, 12, 200, 200, 200)

      const encoded = encodeAnimatedGIF([frame1, frame2], {
        delayMs: 100,
        loopCount: 0,
      })

      const decoded = decodeGIF(encoded.buffer as ArrayBuffer)

      for (const frame of decoded.frames) {
        expect(frame.imageData.width).toBe(16)
        expect(frame.imageData.height).toBe(12)
        expect(frame.imageData.data.length).toBe(16 * 12 * 4)
      }
    })

    test('different coloured frames decode to distinct pixel data', () => {
      const red = makeImageData(4, 4, 255, 0, 0)
      const green = makeImageData(4, 4, 0, 255, 0)

      const encoded = encodeAnimatedGIF([red, green], {
        delayMs: 100,
        loopCount: 0,
      })

      const decoded = decodeGIF(encoded.buffer as ArrayBuffer)

      // Frame 1 should be reddish
      const f1 = decoded.frames[0]!.imageData.data
      expect(f1[0]!).toBeGreaterThan(200) // R
      expect(f1[1]!).toBeLessThan(50) // G

      // Frame 2 should be greenish
      const f2 = decoded.frames[1]!.imageData.data
      expect(f2[1]!).toBeGreaterThan(200) // G
      expect(f2[0]!).toBeLessThan(50) // R
    })
  })

  describe('error handling', () => {
    test('rejects truncated frames instead of filling missing pixels with the first color', () => {
      const encoded = encodeGIF(makeImageData(80, 100, 0, 0, 140))
      expect(() => decodeGIF(encoded.slice(0, -10).buffer)).toThrow('Truncated GIF')
      const invalid = encoded.slice()
      invalid[791] = 12
      expect(() => decodeGIF(invalid.buffer)).toThrow('code size')
      const unfinished = encoded.slice()
      unfinished[793] = 0xff
      unfinished[794] = 0xff
      expect(() => decodeGIF(unfinished.buffer)).toThrow('LZW')
    })

    test('throws on invalid signature', () => {
      const bad = new ArrayBuffer(10)
      expect(() => decodeGIF(bad)).toThrow('Not a GIF')
    })

    test('isAnimatedGIF returns false for non-GIF data', () => {
      const bad = new ArrayBuffer(10)
      expect(isAnimatedGIF(bad)).toBe(false)
    })
  })
})
