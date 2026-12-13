import { randomUUID } from 'node:crypto'
import { constants } from 'node:fs'
import { access, link, lstat, open, realpath, rename, unlink } from 'node:fs/promises'
import { basename, dirname, join } from 'node:path'

async function existingFile(path: string) {
  try {
    const info = await lstat(path, { bigint: true })
    if (!info.isFile()) throw new Error('Choose a regular file. Crossdraw cannot replace links or directories.')
    return info
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined
    throw error
  }
}

/** Keep the old drawing intact until all new bytes have been synced and verified. */
export async function writeArtworkFile(path: string, data: ArrayBuffer, copy = false) {
  if (!data.byteLength) throw new Error('Cannot save empty artwork.')
  const folder = await realpath(dirname(path))
  const destination = join(folder, basename(path))
  const original = await existingFile(destination)
  if (original) {
    if (copy) throw new Error('Save Copy needs a new filename. The existing file was left unchanged.')
    if (!(Number(original.mode) & 0o222)) throw new Error('The drawing is read-only.')
    await access(destination, constants.W_OK)
  }

  const bytes = Buffer.from(data)
  const temporary = join(folder, `.crossdraw-${randomUUID()}.tmp`)
  const handle = await open(temporary, 'wx+', 0o600)
  let removeTemporary = true
  try {
    try {
      await handle.writeFile(bytes)
      if (original) await handle.chmod(Number(original.mode) & 0o777)
      await handle.sync()
      const staged = await handle.stat({ bigint: true })
      if (staged.size !== BigInt(bytes.length)) throw new Error('Incomplete drawing write.')
      const chunk = Buffer.allocUnsafe(Math.min(bytes.length, 256 * 1024))
      for (let offset = 0; offset < bytes.length; ) {
        const length = Math.min(chunk.length, bytes.length - offset)
        const { bytesRead } = await handle.read(chunk, 0, length, offset)
        if (!bytesRead || !chunk.subarray(0, bytesRead).equals(bytes.subarray(offset, offset + bytesRead))) {
          throw new Error('The saved file differs from the drawing.')
        }
        offset += bytesRead
      }
      const current = await existingFile(temporary)
      if (current?.dev !== staged.dev || current.ino !== staged.ino) throw new Error('The staged file changed.')
    } finally {
      await handle.close()
    }

    if (original) {
      const current = await existingFile(destination)
      if (current?.dev !== original.dev || current.ino !== original.ino || current.ctimeNs !== original.ctimeNs) {
        throw new Error('The destination changed while saving. Reopen it or choose another filename.')
      }
      await rename(temporary, destination)
      removeTemporary = false
    } else {
      // Atomic no-replace publication also protects a copy if another process wins the name.
      await link(temporary, destination)
      await unlink(temporary)
      removeTemporary = false
    }
    if (process.platform !== 'win32') {
      const directory = await open(folder, 'r')
      try {
        await directory.sync()
      } finally {
        await directory.close()
      }
    }
  } finally {
    if (removeTemporary) await unlink(temporary)
  }
}
