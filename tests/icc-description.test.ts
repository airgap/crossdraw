import { describe, expect, test } from 'bun:test'
import { parseICCProfileData } from '@/color/icc-profile'

const DEFAULT_DESCRIPTION = 'ICC RGB (mntr)'

type Bytes = Uint8Array | number[]

function concat(...parts: Bytes[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  let at = 0
  for (const p of parts) {
    out.set(p, at)
    at += p.length
  }
  return out
}

function u32(n: number): number[] {
  return [(n >>> 24) & 0xff, (n >>> 16) & 0xff, (n >>> 8) & 0xff, n & 0xff]
}

function ascii(s: string): number[] {
  return Array.from(s, (c) => c.charCodeAt(0))
}

function utf16be(s: string): Uint8Array {
  const out = new Uint8Array(s.length * 2)
  for (let i = 0; i < s.length; i++) {
    out[i * 2] = s.charCodeAt(i) >> 8
    out[i * 2 + 1] = s.charCodeAt(i) & 0xff
  }
  return out
}

interface TagSpec {
  sig: string
  data: Uint8Array
  /** Overrides the tag table offset to point somewhere other than the data. */
  offset?: number
  /** Overrides the tag table length. */
  length?: number
}

function buildProfile(tags: TagSpec[]): ArrayBuffer {
  let cursor = 132 + tags.length * 12
  const placed = tags.map((t) => {
    const at = cursor
    cursor += (t.data.length + 3) & ~3
    return at
  })
  const out = new Uint8Array(cursor)
  const view = new DataView(out.buffer)
  out[8] = 4
  out.set(ascii('mntr'), 12)
  out.set(ascii('RGB '), 16)
  out.set(ascii('XYZ '), 20)
  view.setUint32(128, tags.length)
  tags.forEach((t, i) => {
    const entry = 132 + i * 12
    out.set(ascii(t.sig), entry)
    view.setUint32(entry + 4, t.offset ?? placed[i]!)
    view.setUint32(entry + 8, t.length ?? t.data.length)
    out.set(t.data, placed[i]!)
  })
  return out.buffer
}

function textDescription(
  asciiBytes: Bytes,
  opts: { asciiCount?: number; unicode?: Uint8Array; unicodeCount?: number } = {},
): Uint8Array {
  const unicode = opts.unicode ?? new Uint8Array(0)
  return concat(
    ascii('desc'),
    u32(0),
    u32(opts.asciiCount ?? asciiBytes.length),
    asciiBytes,
    u32(0),
    u32(opts.unicodeCount ?? unicode.length / 2),
    unicode,
    [0, 0, 0],
    new Uint8Array(67),
  )
}

interface MlucRecord {
  lang: string
  country: string
  text?: string
  raw?: Uint8Array
  length?: number
  offset?: number
}

function multiLocalized(records: MlucRecord[], opts: { count?: number; recordSize?: number } = {}): Uint8Array {
  const recordSize = opts.recordSize ?? 12
  // Lay records out at a sane stride even when the header lies about the size.
  const stride = Math.max(recordSize, 12)
  const payloads = records.map((r) => r.raw ?? utf16be(r.text!))
  const table = new Uint8Array(records.length * stride)
  const view = new DataView(table.buffer)
  let cursor = 16 + table.length
  records.forEach((r, i) => {
    const rec = i * stride
    table.set(ascii(r.lang + r.country), rec)
    view.setUint32(rec + 4, r.length ?? payloads[i]!.length)
    view.setUint32(rec + 8, r.offset ?? cursor)
    cursor += payloads[i]!.length
  })
  return concat(ascii('mluc'), u32(0), u32(opts.count ?? records.length), u32(recordSize), table, ...payloads)
}

function descriptionOf(data: Uint8Array, overrides: Partial<TagSpec> = {}): string {
  return parseICCProfileData(buildProfile([{ sig: 'desc', data, ...overrides }])).description
}

describe('ICC textDescriptionType (desc)', () => {
  test('reads the ASCII description', () => {
    expect(descriptionOf(textDescription([...ascii('Display P3'), 0]))).toBe('Display P3')
  })

  test('reads ASCII without a NUL terminator', () => {
    expect(descriptionOf(textDescription(ascii('Gray')))).toBe('Gray')
  })

  test('falls back to the Unicode block when ASCII is empty', () => {
    expect(descriptionOf(textDescription([], { asciiCount: 0, unicode: utf16be('Wide Gamut\0') }))).toBe('Wide Gamut')
  })

  test('falls back to the Unicode block when ASCII contains non-ASCII bytes', () => {
    const latin1 = [0x43, 0xe9, 0x00]
    expect(descriptionOf(textDescription(latin1, { unicode: utf16be('Cé\0') }))).toBe('Cé')
  })

  test('uses the default when ASCII is non-ASCII and there is no Unicode text', () => {
    expect(descriptionOf(textDescription([0x43, 0xe9, 0x00]))).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the ASCII count overruns the tag', () => {
    expect(descriptionOf(textDescription([...ascii('sRGB'), 0], { asciiCount: 0xffffffff }))).toBe(DEFAULT_DESCRIPTION)
  })

  test('bounds the ASCII count by the tag length, not the file length', () => {
    // The following Unicode block and script code keep the file long enough to hold the count.
    const data = textDescription([...ascii('sRGB'), 0], { asciiCount: 40 })
    expect(descriptionOf(data, { length: 20 })).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the Unicode count overruns the tag', () => {
    const data = textDescription([], { asciiCount: 0, unicode: utf16be('Wide\0'), unicodeCount: 0x7fffffff })
    expect(descriptionOf(data)).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the Unicode header is cut off by the tag length', () => {
    const data = textDescription([], { asciiCount: 0, unicode: utf16be('Wide\0') })
    expect(descriptionOf(data, { length: 16 })).toBe(DEFAULT_DESCRIPTION)
  })

  test('rejects an unpaired surrogate in the Unicode block', () => {
    const data = textDescription([], { asciiCount: 0, unicode: new Uint8Array([0xd8, 0x00, 0x00, 0x41]) })
    expect(descriptionOf(data)).toBe(DEFAULT_DESCRIPTION)
  })
})

describe('ICC multiLocalizedUnicodeType (mluc)', () => {
  test('prefers en-US over other locales', () => {
    const data = multiLocalized([
      { lang: 'de', country: 'DE', text: 'Bildschirm' },
      { lang: 'en', country: 'GB', text: 'Colour Monitor' },
      { lang: 'en', country: 'US', text: 'Color Monitor' },
    ])
    expect(descriptionOf(data)).toBe('Color Monitor')
  })

  test('falls back to the first English record', () => {
    const data = multiLocalized([
      { lang: 'fr', country: 'FR', text: 'Moniteur' },
      { lang: 'en', country: 'GB', text: 'Colour Monitor' },
      { lang: 'en', country: 'AU', text: 'Aussie Monitor' },
    ])
    expect(descriptionOf(data)).toBe('Colour Monitor')
  })

  test('falls back to the first valid record when there is no English', () => {
    const data = multiLocalized([
      { lang: 'ja', country: 'JP', raw: new Uint8Array([0x30, 0x42, 0x30]) },
      { lang: 'fr', country: 'FR', text: 'Moniteur' },
      { lang: 'de', country: 'DE', text: 'Bildschirm' },
    ])
    expect(descriptionOf(data)).toBe('Moniteur')
  })

  test('skips a malformed en-US record and uses English', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', text: 'Color', offset: 0xfffffff0 },
      { lang: 'en', country: 'GB', text: 'Colour' },
    ])
    expect(descriptionOf(data)).toBe('Colour')
  })

  test('skips records with odd byte lengths', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', text: 'Color', length: 9 },
      { lang: 'fr', country: 'FR', text: 'Couleur' },
    ])
    expect(descriptionOf(data)).toBe('Couleur')
  })

  test('skips records whose string points into the header or record table', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', text: 'Color', offset: 4 },
      { lang: 'fr', country: 'FR', text: 'Couleur' },
    ])
    expect(descriptionOf(data)).toBe('Couleur')
  })

  test('skips records whose string ends past the tag length', () => {
    const data = multiLocalized([{ lang: 'en', country: 'US', text: 'Color' }])
    expect(descriptionOf(data, { length: data.length - 2 })).toBe(DEFAULT_DESCRIPTION)
  })

  test('skips records with reversed surrogate pairs', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', raw: new Uint8Array([0xdc, 0x00, 0xd8, 0x00]) },
      { lang: 'en', country: 'GB', text: 'Colour' },
    ])
    expect(descriptionOf(data)).toBe('Colour')
  })

  test('skips records ending in a dangling high surrogate', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', raw: concat(utf16be('A'), [0xd8, 0x3d]) },
      { lang: 'en', country: 'GB', text: 'Colour' },
    ])
    expect(descriptionOf(data)).toBe('Colour')
  })

  test('decodes surrogate pairs', () => {
    expect(descriptionOf(multiLocalized([{ lang: 'en', country: 'US', text: 'Paint 🎨' }]))).toBe('Paint 🎨')
  })

  test('stops at an embedded NUL', () => {
    expect(descriptionOf(multiLocalized([{ lang: 'en', country: 'US', text: 'sRGB\0\0' }]))).toBe('sRGB')
  })

  test('skips empty strings', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', text: '' },
      { lang: 'en', country: 'GB', text: 'Colour' },
    ])
    expect(descriptionOf(data)).toBe('Colour')
  })

  test('honours record sizes larger than 12', () => {
    const data = multiLocalized(
      [
        { lang: 'fr', country: 'FR', text: 'Couleur' },
        { lang: 'en', country: 'US', text: 'Color' },
      ],
      { recordSize: 16 },
    )
    expect(descriptionOf(data)).toBe('Color')
  })

  test('uses the default when the record size is below 12', () => {
    const data = multiLocalized([{ lang: 'en', country: 'US', text: 'Color' }], { recordSize: 8 })
    expect(descriptionOf(data)).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the record count overruns the tag', () => {
    const data = multiLocalized([{ lang: 'en', country: 'US', text: 'Color' }], { count: 0xffffffff })
    expect(descriptionOf(data)).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when there are no records', () => {
    expect(descriptionOf(multiLocalized([]))).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the header is truncated', () => {
    expect(descriptionOf(multiLocalized([]).subarray(0, 12))).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when every record is invalid', () => {
    const data = multiLocalized([
      { lang: 'en', country: 'US', text: 'Color', length: 3 },
      { lang: 'de', country: 'DE', raw: new Uint8Array([0xdc, 0x00]) },
    ])
    expect(descriptionOf(data)).toBe(DEFAULT_DESCRIPTION)
  })
})

describe('ICC description tag table bounds', () => {
  const valid = textDescription([...ascii('sRGB'), 0])

  test('uses the default when there is no desc tag', () => {
    expect(parseICCProfileData(buildProfile([])).description).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the tag offset is past the end of the file', () => {
    expect(descriptionOf(valid, { offset: 0x7fffffff })).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the tag length runs past the end of the file', () => {
    expect(descriptionOf(valid, { length: 0xffffffff })).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default when the tag is shorter than a type header', () => {
    expect(descriptionOf(valid, { length: 11 })).toBe(DEFAULT_DESCRIPTION)
  })

  test('uses the default for an unsupported tag type', () => {
    expect(descriptionOf(concat(ascii('text'), u32(0), ascii('sRGB'), [0]))).toBe(DEFAULT_DESCRIPTION)
  })
})
