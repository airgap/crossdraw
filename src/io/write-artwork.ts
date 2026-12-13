import { Capacitor, registerPlugin } from '@capacitor/core'
import { parseDocument } from '@/io/file-format'

const files = registerPlugin<{
  create(options: { name: string }): Promise<{ cancelled: boolean }>
  append(options: { data: string }): Promise<void>
  finish(options: { sha256: string }): Promise<void>
  abort(): Promise<void>
}>('ArtworkFiles')

export async function writeArtwork(buffer: ArrayBuffer, suggestedName: string) {
  parseDocument(buffer)
  return writeFileCopy(buffer, suggestedName, '.crow')
}

export async function writeFileCopy(
  buffer: ArrayBuffer,
  suggestedName: string,
  extension: '.crow' | '.psd' | '.pdf' | '.png' | '.json',
) {
  const bytes = new Uint8Array(buffer)
  if (Capacitor.getPlatform() === 'android') {
    const digest = await crypto.subtle.digest('SHA-256', buffer)
    const sha256 = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('')
    const { cancelled } = await files.create({ name: suggestedName })
    if (cancelled) return 'cancelled'
    try {
      // Bound both the WebView bridge payload and the number of spread arguments.
      for (let offset = 0; offset < bytes.length; offset += 196608) {
        const parts: string[] = []
        const end = Math.min(offset + 196608, bytes.length)
        for (let i = offset; i < end; i += 24576) parts.push(btoa(String.fromCharCode(...bytes.subarray(i, i + 24576))))
        await files.append({ data: parts.join('') })
      }
      await files.finish({ sha256 })
    } catch (error) {
      await files.abort()
      throw error
    }
    return 'verified'
  }
  if (window.showSaveFilePicker) {
    const handle = await window.showSaveFilePicker({
      suggestedName,
      types: [
        {
          description: extension.slice(1).toUpperCase() + ' files',
          accept: { 'application/octet-stream': [extension] },
        },
      ],
    })
    const writable = await handle.createWritable()
    await writable.write(buffer)
    await writable.close()
    const copy = new Uint8Array(await (await handle.getFile()).arrayBuffer())
    if (copy.length !== bytes.length || copy.some((value, i) => value !== bytes[i]))
      throw new Error('The saved file differs from the drawing.')
    return 'verified'
  }
  const url = URL.createObjectURL(new Blob([buffer], { type: 'application/octet-stream' }))
  const link = document.createElement('a')
  link.href = url
  link.download = suggestedName
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 60000)
  return 'download'
}
