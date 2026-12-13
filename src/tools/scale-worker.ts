import { performContentAwareScale } from './content-aware-scale'

self.onmessage = ({ data }: MessageEvent<{ image: ImageData; width: number; height: number; mask?: Uint8Array }>) => {
  try {
    self.postMessage({ pixels: performContentAwareScale(data.image, data.width, data.height, data.mask) })
  } catch (error) {
    self.postMessage({ error: String(error) })
  }
}
