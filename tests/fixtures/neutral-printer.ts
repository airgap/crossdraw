// A two-point ICC v2 LUT avoids depending on a particular OS or a licensed press profile.
// Its neutral axis runs from paper Lab(100,0,0) to black Lab(0,0,0) as K increases.
export function neutralPrinter() {
  const tag = 144
  const data = new Uint8Array(tag + 48 + 4 * 256 + 16 * 3 + 3 * 256)
  const view = new DataView(data.buffer)
  const ascii = (at: number, text: string) => data.set(new TextEncoder().encode(text), at)
  view.setUint32(0, data.length)
  view.setUint32(8, 0x02100000)
  ascii(12, 'prtrCMYKLab ')
  ascii(36, 'acsp')
  view.setUint32(128, 1)
  ascii(132, 'A2B0')
  view.setUint32(136, tag)
  view.setUint32(140, data.length - tag)
  ascii(tag, 'mft1')
  data.set([4, 3, 2], tag + 8)
  for (const offset of [12, 28, 44]) view.setUint32(tag + offset, 65536)
  const ramp = Uint8Array.from({ length: 256 }, (_, i) => i)
  let offset = tag + 48
  for (let i = 0; i < 4; i++, offset += 256) data.set(ramp, offset)
  for (let i = 0; i < 16; i++, offset += 3) data.set([i % 2 ? 0 : 255, 128, 128], offset)
  for (let i = 0; i < 3; i++, offset += 256) data.set(ramp, offset)
  return data
}
