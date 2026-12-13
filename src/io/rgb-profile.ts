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

async function colorEngine() {
  const { instantiate } = await import('lcms-wasm')
  if (!engine) {
    const url = (await import('lcms-wasm/dist/lcms.wasm?url')).default
    engine = instantiate(typeof window === 'undefined' ? undefined : { locateFile: () => url })
  }
  return engine
}

function open(
  cms: Awaited<ReturnType<typeof colorEngine>>,
  profiles: number[],
  data: Uint8Array,
  expected: 'RGB' | 'CMYK' | 'GRAY' | 'Lab',
) {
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

// Reuse one transform while the source profile is assigned. The display buffer is
// disposable, while document pixels and color picks stay in working RGB.
export async function displayTransform(profile: Uint8Array, destination?: Uint8Array) {
  const { TYPE_RGBA_8, INTENT_RELATIVE_COLORIMETRIC, cmsFLAGS_COPY_ALPHA } = await import('lcms-wasm')
  const cms = await colorEngine()
  const profiles: number[] = []
  const capacity = 1024 * 1024
  const buffer = cms._malloc(capacity)
  if (!buffer) throw new Error('Insufficient memory for color preview')
  let transform: number
  try {
    const rgb = open(cms, profiles, profile, 'RGB')
    const display = destination ? open(cms, profiles, destination, 'RGB') : cms.cmsCreate_sRGBProfile()
    if (!display) throw new Error('Cannot create the sRGB preview profile')
    if (!destination) profiles.push(display)
    transform = cms.cmsCreateTransform(
      rgb,
      TYPE_RGBA_8,
      display,
      TYPE_RGBA_8,
      INTENT_RELATIVE_COLORIMETRIC,
      cmsFLAGS_COPY_ALPHA,
    )
    if (!transform) throw new Error('Unsupported RGB preview profile')
  } catch (error) {
    cms._free(buffer)
    throw error
  } finally {
    profiles.forEach((p) => cms.cmsCloseProfile(p))
  }
  return {
    apply(pixels: Uint8ClampedArray) {
      for (let i = 0; i < pixels.length; i += capacity) {
        const chunk = pixels.subarray(i, i + capacity)
        cms.HEAPU8.set(chunk, buffer)
        cms._cmsDoTransform(transform, buffer, buffer, chunk.length / 4)
        chunk.set(cms.HEAPU8.subarray(buffer, buffer + chunk.length))
      }
    },
    close() {
      cms.cmsDeleteTransform(transform)
      cms._free(buffer)
    },
  }
}

// Smart objects keep the editable project in its own profile. Only composite pixels belong to the parent space.
export async function convertPreview(image: ImageData, source: Uint8Array, destination: Uint8Array) {
  if (source.length === destination.length && source.every((v, i) => v === destination[i])) return
  const transform = await displayTransform(source, destination)
  try {
    transform.apply(image.data)
  } finally {
    transform.close()
  }
}

export function convertForPrint(image: ImageData, source: Uint8Array, printer: Uint8Array, proof = false) {
  return transformPixels(image.data, 'CMYK', printer, source, proof)
}

export function convertFromPrint(inks: Uint8ClampedArray, printer: Uint8Array) {
  return transformPixels(inks, 'CMYK', printer, null, true)
}

export function convertGrayOrLab(pixels: Uint8ClampedArray, space: 'GRAY' | 'Lab', profile: Uint8Array | undefined) {
  return transformPixels(pixels, space, profile, null, true)
}

async function transformPixels(
  pixels: Uint8ClampedArray,
  space: 'GRAY' | 'Lab' | 'CMYK',
  profile: Uint8Array | undefined,
  source: Uint8Array | null,
  displayRGB: boolean,
) {
  const { TYPE_RGBA_8, TYPE_CMYK_8, TYPE_GRAY_8, TYPE_Lab_8, INTENT_RELATIVE_COLORIMETRIC } = await import('lcms-wasm')
  const cms = await colorEngine()
  const profiles: number[] = []
  const transforms: number[] = []
  const stride = space === 'GRAY' ? 1 : space === 'Lab' ? 3 : 4
  const pixelCount = pixels.byteLength / stride
  if (!Number.isInteger(pixelCount) || !pixelCount) throw new Error('Incomplete ICC pixel data')
  const bytes = Math.min(1024 * 1024, pixelCount * 4)
  // The output always needs four bytes per pixel, including single-channel grayscale input.
  const input = cms._malloc(2 * bytes)
  if (!input) throw new Error('Insufficient memory for print conversion')
  const output = input + bytes
  try {
    // Untagged Photoshop Lab is D50. Printer inks require the original separation profile.
    const format = space === 'GRAY' ? TYPE_GRAY_8 : space === 'Lab' ? TYPE_Lab_8 : TYPE_CMYK_8
    let device: number
    if (profile) device = open(cms, profiles, profile, space)
    else {
      if (space !== 'Lab') throw new Error('Missing ICC profile')
      device = cms.cmsCreateLab4Profile()
      if (!device) throw new Error('Cannot create a D50 Lab profile')
      profiles.push(device)
    }
    if (source) {
      const rgb = open(cms, profiles, source, 'RGB')
      const print = cms.cmsCreateTransform(rgb, TYPE_RGBA_8, device, TYPE_CMYK_8, INTENT_RELATIVE_COLORIMETRIC, 0)
      if (!print) throw new Error('The printer profile does not support RGB to CMYK conversion')
      transforms.push(print)
    }
    if (displayRGB) {
      const display = cms.cmsCreate_sRGBProfile()
      if (!display) throw new Error('Cannot create the sRGB proof profile')
      profiles.push(display)
      const preview = cms.cmsCreateTransform(device, format, display, TYPE_RGBA_8, INTENT_RELATIVE_COLORIMETRIC, 0)
      if (!preview) throw new Error(`The profile does not support ${space} to sRGB conversion`)
      transforms.push(preview)
    }
    const result = new Uint8Array(pixelCount * 4)
    for (let start = 0; start < result.length; start += bytes) {
      const count = Math.min(bytes, result.length - start) / 4
      const chunk = pixels.subarray((start / 4) * stride, (start / 4 + count) * stride)
      cms.HEAPU8.set(chunk, input)
      let from = input,
        to = output
      for (const transform of transforms) {
        cms._cmsDoTransform(transform, from, to, count)
        ;[from, to] = [to, from]
      }
      result.set(cms.HEAPU8.subarray(from, from + count * 4), start)
    }
    if (displayRGB) for (let i = 3; i < result.length; i += 4) result[i] = 255
    return result
  } finally {
    transforms.forEach((t) => cms.cmsDeleteTransform(t))
    profiles.forEach((p) => cms.cmsCloseProfile(p))
    cms._free(input)
  }
}
