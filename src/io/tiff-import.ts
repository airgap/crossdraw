import { parseICCProfile } from '@/io/icc-profile'

export async function readTIFF(buffer: ArrayBuffer) {
  const view = new DataView(buffer)
  const little = view.getUint16(0) === 0x4949
  const short = (off: number) => view.getUint16(off, little)
  const long = (off: number) => view.getUint32(off, little)
  if ((!little && short(0) !== 0x4d4d) || short(2) !== 42) throw new Error('Invalid TIFF signature')
  const ifd = long(4)
  const entries = new Map<number, number>()
  for (let i = 0; i < short(ifd); i++) {
    const pos = ifd + 2 + i * 12
    entries.set(short(pos), pos)
  }
  function values(tag: number) {
    const pos = entries.get(tag)
    if (pos === undefined) return []
    const type = short(pos + 2),
      count = long(pos + 4)
    if ((type !== 3 && type !== 4) || count > 1000000) throw new Error('Unsupported TIFF field')
    const size = type === 3 ? 2 : 4
    const start = size * count > 4 ? long(pos + 8) : pos + 8
    return Array.from({ length: count }, (_, i) => (size === 2 ? short(start + 2 * i) : long(start + 4 * i)))
  }
  const width = values(256)[0],
    height = values(257)[0],
    samples = values(277)[0]
  if (!width || !height || width * height > 128 * 1024 * 1024) throw new Error('Invalid TIFF dimensions')
  const bits = values(258)
  const photo = values(262)[0]
  const cmyk = photo === 5
  if (cmyk && (samples !== 4 || (values(332)[0] ?? 1) !== 1 || (values(334)[0] ?? 4) !== 4 || entries.has(338)))
    throw new Error('Choose a separated CMYK TIFF with four ink channels and no alpha.')
  if (
    (samples !== 3 && samples !== 4) ||
    (!cmyk && samples === 4 && values(338)[0] !== 2) ||
    bits.length !== samples ||
    bits.some((v) => v !== 8) ||
    (values(259)[0] ?? 1) !== 1 ||
    (photo !== 2 && !cmyk) ||
    (values(274)[0] ?? 1) !== 1 ||
    (values(284)[0] ?? 1) !== 1 ||
    long(ifd + 2 + 12 * short(ifd))
  )
    throw new Error('Choose a single uncompressed 8-bit RGB, straight-alpha RGBA or profiled CMYK TIFF.')
  const strips = values(273),
    lengths = values(279)
  if (lengths.length !== strips.length || lengths.reduce((a, b) => a + b, 0) !== width * height * samples)
    throw new Error('Incomplete TIFF strips')
  const profile = entries.get(34675)
  if (profile && (![1, 7].includes(short(profile + 2)) || long(profile + 4) > 16 * 1024 * 1024))
    throw new Error('Invalid TIFF ICC profile')
  const embedded = profile ? new Uint8Array(buffer, long(profile + 8), long(profile + 4)) : undefined
  if (cmyk && !embedded) throw new Error('A separated TIFF needs an embedded CMYK printer profile.')
  if (!cmyk && embedded && new TextDecoder().decode(embedded.subarray(16, 20)) !== 'RGB ')
    throw new Error('RGB TIFF requires an RGB ICC profile.')
  const pixels = new Uint8ClampedArray(width * height * 4)
  let p = 0
  for (const [i, offset] of strips.entries()) {
    const strip = new Uint8Array(buffer, offset, lengths[i])
    if (strip.length % samples) throw new Error('Incomplete TIFF pixel')
    if (samples === 4) {
      pixels.set(strip, p)
      p += strip.length
    } else {
      for (let j = 0; j < strip.length; j += samples) {
        pixels[p++] = strip[j]!
        pixels[p++] = strip[j + 1]!
        pixels[p++] = strip[j + 2]!
        pixels[p++] = 255
      }
    }
  }
  const resolution = entries.get(282)
  let dpi: number | undefined
  if (resolution && short(resolution + 2) === 5) {
    const pos = long(resolution + 8)
    const ratio = long(pos) / long(pos + 4)
    const unit = values(296)[0] ?? 2
    if ((unit === 2 || unit === 3) && Number.isFinite(ratio) && ratio > 0) dpi = ratio * (unit === 3 ? 2.54 : 1)
  }
  if (cmyk) {
    const { convertFromPrint, workingProfile } = await import('@/io/rgb-profile')
    const rgba = await convertFromPrint(pixels, embedded!)
    // Reusing the printer profile would tag the converted sRGB samples as CMYK.
    const imageData = new ImageData(new Uint8ClampedArray(rgba.buffer), width, height)
    return { imageData, iccProfile: workingProfile({ colorspace: 'srgb' }), dpi }
  }
  const iccProfile = embedded ? parseICCProfile(embedded.slice()) : undefined
  return { imageData: new ImageData(pixels, width, height), iccProfile, dpi }
}
