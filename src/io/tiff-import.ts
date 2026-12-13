import { parseICCProfile } from '@/io/icc-profile'

/** Crossdraw writes uncompressed, chunky RGB TIFF. Refuse other layouts before allocating pixels. */
export function readTIFF(buffer: ArrayBuffer) {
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
  if (
    (samples !== 3 && samples !== 4) ||
    (samples === 4 && values(338)[0] !== 2) ||
    bits.length !== samples ||
    bits.some((v) => v !== 8) ||
    (values(259)[0] ?? 1) !== 1 ||
    values(262)[0] !== 2 ||
    (values(274)[0] ?? 1) !== 1 ||
    (values(284)[0] ?? 1) !== 1 ||
    long(ifd + 2 + 12 * short(ifd))
  )
    throw new Error('Choose a single uncompressed 8-bit RGB or straight-alpha RGBA TIFF.')
  const strips = values(273),
    lengths = values(279)
  if (lengths.length !== strips.length || lengths.reduce((a, b) => a + b, 0) !== width * height * samples)
    throw new Error('Incomplete TIFF strips')
  const profile = entries.get(34675)
  const iccProfile = profile
    ? parseICCProfile(new Uint8Array(buffer, long(profile + 8), long(profile + 4)).slice())
    : undefined
  const imageData = new ImageData(width, height)
  let p = 0
  for (const [i, offset] of strips.entries()) {
    const strip = new Uint8Array(buffer, offset, lengths[i])
    if (strip.length % samples) throw new Error('Incomplete TIFF pixel')
    for (let j = 0; j < strip.length; j += samples) {
      imageData.data[p++] = strip[j]!
      imageData.data[p++] = strip[j + 1]!
      imageData.data[p++] = strip[j + 2]!
      imageData.data[p++] = samples === 4 ? strip[j + 3]! : 255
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
  return { imageData, iccProfile, dpi }
}
