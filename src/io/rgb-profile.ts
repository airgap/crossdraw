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

let engine: ReturnType<typeof import('lcms-wasm').instantiate> | undefined

export function convertForPrint(image: ImageData, source: Uint8Array, printer: Uint8Array, proof = false) {
  return transformPrintPixels(image.data, printer, source, proof)
}

export function convertFromPrint(inks: Uint8ClampedArray, printer: Uint8Array) {
  return transformPrintPixels(inks, printer, null, true)
}

async function transformPrintPixels(
  pixels: Uint8ClampedArray,
  printer: Uint8Array,
  source: Uint8Array | null,
  displayRGB: boolean,
) {
  const { instantiate, TYPE_RGBA_8, TYPE_CMYK_8, INTENT_RELATIVE_COLORIMETRIC } = await import('lcms-wasm')
  if (!engine) {
    const url = (await import('lcms-wasm/dist/lcms.wasm?url')).default
    engine = instantiate(typeof window === 'undefined' ? undefined : { locateFile: () => url })
  }
  const cms = await engine
  const profiles: number[] = []
  const transforms: number[] = []
  const bytes = Math.min(1024 * 1024, pixels.byteLength)
  // Both layouts use four bytes per pixel. The binding's JS wrapper counts the
  // input alpha channel again when computing the size of the CMYK output.
  const input = cms._malloc(2 * bytes)
  if (!input) throw new Error('Insufficient memory for print conversion')
  const output = input + bytes
  function open(data: Uint8Array, expected: 'RGB' | 'CMYK') {
    if (
      data.length < 132 ||
      data.length > 16 * 1024 * 1024 ||
      new DataView(data.buffer, data.byteOffset).getUint32(0) !== data.length ||
      (expected === 'CMYK' && new TextDecoder().decode(data.subarray(12, 16)) !== 'prtr')
    )
      throw new Error(`Choose a valid ${expected} ICC ${expected === 'CMYK' ? 'printer ' : ''}profile.`)
    // Large printer tables exceed Emscripten's stack-based array argument limit.
    const address = cms._malloc(data.length)
    if (!address) throw new Error('Insufficient memory for the ICC profile')
    try {
      cms.HEAPU8.set(data, address)
      const profile = cms._cmsOpenProfileFromMem(address, data.length)
      if (!profile) throw new Error('Unreadable ICC profile')
      profiles.push(profile)
      if (cms.cmsGetColorSpaceASCII(profile) !== expected) throw new Error(`Expected a ${expected} ICC profile`)
      return profile
    } finally {
      cms._free(address)
    }
  }
  try {
    const cmyk = open(printer, 'CMYK')
    if (source) {
      const rgb = open(source, 'RGB')
      const print = cms.cmsCreateTransform(rgb, TYPE_RGBA_8, cmyk, TYPE_CMYK_8, INTENT_RELATIVE_COLORIMETRIC, 0)
      if (!print) throw new Error('The printer profile does not support RGB to CMYK conversion')
      transforms.push(print)
    }
    if (displayRGB) {
      const display = cms.cmsCreate_sRGBProfile()
      if (!display) throw new Error('Cannot create the sRGB proof profile')
      profiles.push(display)
      const preview = cms.cmsCreateTransform(cmyk, TYPE_CMYK_8, display, TYPE_RGBA_8, INTENT_RELATIVE_COLORIMETRIC, 0)
      if (!preview) throw new Error('The printer profile does not support CMYK to sRGB conversion')
      transforms.push(preview)
    }
    const result = new Uint8Array(pixels.byteLength)
    for (let start = 0; start < result.length; start += bytes) {
      const chunk = pixels.subarray(start, start + bytes)
      cms.HEAPU8.set(chunk, input)
      let from = input,
        to = output
      for (const transform of transforms) {
        cms._cmsDoTransform(transform, from, to, chunk.length / 4)
        ;[from, to] = [to, from]
      }
      result.set(cms.HEAPU8.subarray(from, from + chunk.length), start)
    }
    if (displayRGB) for (let i = 3; i < result.length; i += 4) result[i] = 255
    return result
  } finally {
    transforms.forEach((t) => cms.cmsDeleteTransform(t))
    profiles.forEach((p) => cms.cmsCloseProfile(p))
    cms._free(input)
  }
}
