export function checksum(bytes: Uint8Array | Uint8ClampedArray) {
  let hash = 2166136261
  for (const byte of bytes) hash = Math.imul(hash ^ byte, 16777619)
  return hash >>> 0
}
