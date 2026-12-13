import { expect, test } from 'bun:test'
import { ImageData as NativeImageData } from '@napi-rs/canvas'
import { applyAdjustment } from '@/effects/adjustments'
import { applyChannelMixer } from '@/filters/color-adjust'
import { applySelectiveColor, defaultSelectiveColorParams } from '@/filters/selective-color'
import { encodeDocument, decodeDocument } from '@/io/file-format'
import { useEditorStore } from '@/store/editor.store'
import type { ColorAdjustEffectParams, ColorBalanceParams } from '@/types'

function strip(...values: number[]) {
  return new NativeImageData(new Uint8ClampedArray(values), values.length / 4, 1) as unknown as ImageData
}
const rotate = { rr: 0, rg: 0, rb: 1, gr: 1, gg: 0, gb: 0, br: 0, bg: 1, bb: 0 }
const curves: ColorAdjustEffectParams = {
  kind: 'color-adjust',
  adjustType: 'channel-mixer',
  channelMatrix: rotate,
  inputCurves: {
    red: [
      [0, 0],
      [128, 64],
      [255, 255],
    ],
  },
  outputCurves: {
    green: [
      [0, 0],
      [64, 160],
      [255, 255],
    ],
  },
}

test('input curves precede mixing and output curves follow the mixed result', () => {
  const image = strip(128, 21, 211, 90, 64, 33, 164, 255)
  const result = applyChannelMixer(image, {
    ...rotate,
    inputCurves: curves.inputCurves,
    outputCurves: curves.outputCurves,
  })
  expect([...result.data]).toEqual([211, 160, 21, 90, 164, 80, 33, 255])
  expect([...image.data]).toEqual([128, 21, 211, 90, 64, 33, 164, 255])
})

test('absolute selective color can lift black and remove magenta from red without changing other hues', () => {
  const image = strip(0, 0, 0, 212, 255, 0, 0, 255, 0, 255, 0, 255)
  const params = defaultSelectiveColorParams()
  params.blacks.black = -40
  params.reds.magenta = -20
  expect([...applySelectiveColor(image, params).data]).toEqual([...image.data])
  expect([...applySelectiveColor(image, { ...params, method: 'absolute' }).data]).toEqual([
    102, 102, 102, 212, 255, 51, 0, 255, 0, 255, 0, 255,
  ])
})

test('independent channel shifts blend across shadows, midtones and highlights without changing alpha', () => {
  const state = useEditorStore.getState
  state().newDocument({ width: 5, height: 1, title: 'Tonal bands' })
  const id = state().document.artboards[0]!.id
  state().addAdjustmentLayer(id, 'color-balance')
  const layer = state().document.artboards[0]!.layers[0]!
  if (layer.type !== 'adjustment') throw new Error('Missing color balance layer')
  const params: ColorBalanceParams = { shadows: [30, 0, 0], midtones: [0, 30, 0], highlights: [0, 0, -30] }
  const image = strip(0, 0, 0, 176, 17, 17, 17, 180, 128, 128, 128, 255, 238, 238, 238, 255, 255, 255, 255, 255)
  applyAdjustment(image, { ...layer, adjustmentType: 'color-balance', params })
  expect([...image.data]).toEqual([
    30, 0, 0, 176, 41, 23, 17, 180, 128, 158, 128, 255, 238, 244, 214, 255, 255, 255, 225, 255,
  ])
})

test('mixer curve edits restore both channels through undo, redo and project reopen', () => {
  const state = useEditorStore.getState
  state().newDocument({ width: 64, height: 64, title: 'Mix' })
  const id = state().document.artboards[0]!.id
  const original: ColorAdjustEffectParams = { kind: 'color-adjust', adjustType: 'channel-mixer', channelMatrix: rotate }
  state().addFilterLayer(id, 'color-adjust', original)
  const layer = state().document.artboards[0]!.layers[0]!
  if (layer.type !== 'filter') throw new Error('Missing mixer layer')
  const before = layer.filterParams
  state().updateLayer(id, layer.id, { filterParams: curves })
  const stored = () => {
    const doc = decodeDocument(encodeDocument(state().document))
    const current = doc.artboards[0]!.layers[0]!
    if (current.type !== 'filter') throw new Error('Reopened filter missing')
    return current.filterParams
  }
  expect(stored()).toEqual(curves)
  state().undo()
  expect(stored()).toEqual(before)
  state().redo()
  expect(stored()).toEqual(curves)
})

test('all mixer channels use their own input and output curve, with clipping before output lookup', () => {
  const image = strip(10, 20, 30, 155)
  const result = applyChannelMixer(image, {
    ...rotate,
    rb: 2,
    bg: -1,
    inputCurves: { red: [[10, 50]], green: [[20, 75]], blue: [[30, 200]] },
    outputCurves: { red: [[255, 90]], green: [[50, 120]], blue: [[0, 210]] },
  })
  expect([...result.data]).toEqual([90, 120, 210, 155])
})

test('an RGB edit leaves single-value shifts in the other two ranges intact', () => {
  const state = useEditorStore.getState
  state().newDocument({ width: 3, height: 1, title: 'Mixed tone controls' })
  const id = state().document.artboards[0]!.id
  state().addAdjustmentLayer(id, 'color-balance')
  const layer = state().document.artboards[0]!.layers[0]!
  if (layer.type !== 'adjustment') throw new Error('Missing color balance layer')
  const params: ColorBalanceParams = { shadows: 30, midtones: [0, 7, 9], highlights: -20 }
  const image = strip(0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255)
  applyAdjustment(image, { ...layer, adjustmentType: 'color-balance', params })
  expect([...image.data]).toEqual([30, 0, 0, 255, 128, 135, 137, 255, 235, 255, 255, 255])
})
