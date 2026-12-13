declare module 'lcms-wasm' {
  export const cmsFLAGS_COPY_ALPHA: number
  export const TYPE_GRAY_8: number
  export const TYPE_Lab_8: number
  export const TYPE_RGBA_8: number
  export const TYPE_CMYK_8: number
  export const INTENT_RELATIVE_COLORIMETRIC: number
  export function instantiate(options?: { locateFile: (filename: string) => string }): Promise<{
    HEAPU8: Uint8Array
    _malloc(bytes: number): number
    _free(address: number): void
    _cmsOpenProfileFromMem(data: number, bytes: number): number
    cmsCloseProfile(profile: number): void
    cmsCreate_sRGBProfile(): number
    cmsCreateLab4Profile(): number
    cmsGetColorSpaceASCII(profile: number): string | null
    cmsCreateTransform(
      input: number,
      inputFormat: number,
      output: number,
      outputFormat: number,
      intent: number,
      flags: number,
    ): number
    _cmsDoTransform(transform: number, input: number, output: number, pixels: number): void
    cmsDeleteTransform(transform: number): void
  }>
}
