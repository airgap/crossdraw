import type { DocumentMetadata, ICCProfile } from '@/types'
import { SRGB_PROFILE, ADOBE_RGB_PROFILE } from '@/color/icc-profile'

// ICC v2 matrix display profiles use D50-adapted primaries in the profile connection space.
export function workingProfile(
  metadata: Pick<DocumentMetadata, 'colorspace' | 'iccProfile'>,
): ICCProfile & { data: Uint8Array } {
  if (metadata.iccProfile?.data) return { name: metadata.iccProfile.name, data: metadata.iccProfile.data }
  const space = metadata.colorspace
  const name =
    space === 'p3' ? 'Display P3' : space === 'adobe-rgb' ? ADOBE_RGB_PROFILE.description : SRGB_PROFILE.description
  const matrix =
    space === 'p3'
      ? [0.486571, 0.228975, 0, 0.265668, 0.691739, 0.045113, 0.198217, 0.079287, 1.043944]
      : (space === 'adobe-rgb' ? ADOBE_RGB_PROFILE : SRGB_PROFILE).matrix!
  const data = new Uint8Array(4096)
  const view = new DataView(data.buffer)
  const ascii = (pos: number, text: string) => data.set(new TextEncoder().encode(text), pos)
  function xyz(pos: number, x: number, y: number, z: number) {
    for (const value of [x, y, z]) {
      view.setInt32(pos, Math.round(value * 65536))
      pos += 4
    }
  }
  view.setUint32(8, 0x02100000)
  ascii(12, 'mntrRGB XYZ ')
  const date = new Date()
  ;[
    date.getUTCFullYear(),
    date.getUTCMonth() + 1,
    date.getUTCDate(),
    date.getUTCHours(),
    date.getUTCMinutes(),
    date.getUTCSeconds(),
  ].forEach((value, i) => view.setUint16(24 + 2 * i, value))
  ascii(36, 'acsp')
  xyz(68, 0.9642, 1, 0.8249)
  let count = 0
  let offset = 132 + 9 * 12
  function tag(key: string, type: string, length: number) {
    const row = 132 + 12 * count++
    ascii(row, key)
    view.setUint32(row + 4, offset)
    view.setUint32(row + 8, length)
    const start = offset
    ascii(start, type)
    offset += Math.ceil(length / 4) * 4
    return start
  }
  const desc = tag('desc', 'desc', 91 + name.length)
  view.setUint32(desc + 8, name.length + 1)
  ascii(desc + 12, name)
  ascii(tag('cprt', 'text', 19) + 8, 'Crossdraw')
  xyz(tag('wtpt', 'XYZ ', 20) + 8, 0.9642, 1, 0.8249)
  for (const [i, component] of ['r', 'g', 'b'].entries()) {
    const x = matrix[i * 3]!,
      y = matrix[i * 3 + 1]!,
      z = matrix[i * 3 + 2]!
    xyz(
      tag(component + 'XYZ', 'XYZ ', 20) + 8,
      1.047811 * x + 0.022887 * y - 0.050127 * z,
      0.029542 * x + 0.990484 * y - 0.017049 * z,
      -0.009235 * x + 0.015044 * y + 0.752132 * z,
    )
    const samples = space === 'adobe-rgb' ? 1 : 512
    const trc = tag(component + 'TRC', 'curv', 12 + samples * 2)
    view.setUint32(trc + 8, samples)
    if (samples === 1) view.setUint16(trc + 12, 563)
    else
      for (let j = 0; j < samples; j++) {
        const v = j / (samples - 1)
        view.setUint16(trc + 12 + j * 2, Math.round(65535 * (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)))
      }
  }
  view.setUint32(128, count)
  view.setUint32(0, offset)
  return { name, data: data.slice(0, offset) }
}
