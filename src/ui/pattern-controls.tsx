import { useLabel, translateLabel } from '@/i18n'
import { useState } from 'react'
import { v4 as uuid } from 'uuid'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { getRasterData, storeRasterData } from '@/store/raster-data'
import { getSelectionBounds } from '@/tools/raster-selection'
import { usePaintSelection } from '@/tools/paint-region'
import { imageDataToBase64PNG } from '@/io/svg-export'
import type { Artboard, FillLayer, RasterLayer } from '@/types'
import { addToast } from '@/ui/toast'

function addPattern(board: Artboard, tile: ImageData) {
  const store = useEditorStore.getState()
  if (store.readOnlyMode || getActiveArtboard() !== board) return
  const id = uuid()
  storeRasterData(id, tile)
  store.addFillLayer(board.id, 'pattern', { patternScale: 1, patternImageId: id })
  store.selectLayer(getActiveArtboard()!.layers.at(-1)!.id)
}

async function loadPattern(board: Artboard, blob: Blob) {
  const image = await createImageBitmap(blob)
  const canvas = new OffscreenCanvas(image.width, image.height)
  const ctx = canvas.getContext('2d')!
  ctx.drawImage(image, 0, 0)
  image.close()
  addPattern(board, ctx.getImageData(0, 0, canvas.width, canvas.height))
}

export function choosePattern() {
  const board = getActiveArtboard()
  if (!board) return
  const input = document.createElement('input')
  input.type = 'file'
  input.accept = 'image/png,image/jpeg,image/webp,image/gif'
  input.onchange = () => {
    const file = input.files?.[0]
    if (file) void loadPattern(board, file).catch((e: Error) => addToast(e.message, 'error'))
  }
  input.click()
}

function mirrorSelection(board: Artboard, layer: RasterLayer) {
  const area = usePaintSelection.getState()
  if (area.boardId !== board.id || !area.mask) return
  const bounds = getSelectionBounds(area.mask)
  if (!bounds) return
  const { x, y, width, height } = bounds
  const src = getRasterData(layer.imageChunkId)
  if (!src) throw new Error(translateLabel('Missing tile pixels'))
  const out = new ImageData(2 * width, 2 * height)
  for (let j = 0; j < out.height; j++)
    for (let i = 0; i < out.width; i++) {
      const u = x + (i < width ? i : out.width - i - 1)
      const v = y + (j < height ? j : out.height - j - 1)
      const idx = v * src.width + u
      if (area.mask.data[idx]) out.data.set(src.data.subarray(4 * idx, 4 * idx + 4), 4 * (j * out.width + i))
    }
  addPattern(board, out)
}

const libraryKey = 'crossdraw:pattern-library'
type Entry = { name: string; data: string }

export function PatternControls({ board, layer }: { board: Artboard; layer: FillLayer | RasterLayer }) {
  const tr = useLabel()
  const [saved, setSaved] = useState<Entry[]>(() => JSON.parse(localStorage.getItem(libraryKey) ?? '[]'))
  const selection = usePaintSelection()
  function save(entries: Entry[]) {
    try {
      localStorage.setItem(libraryKey, JSON.stringify(entries))
      setSaved(entries)
    } catch (error) {
      addToast(`${translateLabel('Pattern library could not be saved')} — ${(error as Error).message}`, 'error')
    }
  }
  if (layer.type === 'raster') {
    const t = layer.transform
    if (
      selection.boardId !== board.id ||
      !selection.mask ||
      layer.width !== board.width ||
      layer.height !== board.height ||
      t.x ||
      t.y ||
      t.scaleX !== 1 ||
      t.scaleY !== 1 ||
      t.rotation ||
      t.skewX ||
      t.skewY
    )
      return null
    return <button onClick={() => mirrorSelection(board, layer)}>{tr('Mirror selection into seamless tile')}</button>
  }
  if (layer.fillType !== 'pattern') return null
  return (
    <section style={{ display: 'grid', gap: 6, padding: 8 }}>
      <strong>{tr('Pattern')}</strong>
      <label>
        {tr('Scale')}{' '}
        <input
          type="number"
          style={{ width: 64 }}
          value={Math.round((layer.patternScale ?? 1) * 100)}
          min="1"
          max="10000"
          onChange={(e) => {
            if (e.currentTarget.valueAsNumber > 0)
              useEditorStore
                .getState()
                .updateLayer(board.id, layer.id, { patternScale: e.currentTarget.valueAsNumber / 100 })
          }}
        />
        %
      </label>
      <label>
        {tr('Rotation')}{' '}
        <input
          type="range"
          min="-180"
          max="180"
          value={layer.patternRotation ?? 0}
          onChange={(e) =>
            useEditorStore
              .getState()
              .updateLayer(board.id, layer.id, { patternRotation: e.currentTarget.valueAsNumber })
          }
        />
        {layer.patternRotation ?? 0}°
      </label>
      <button
        disabled={!layer.patternImageId}
        onClick={() => {
          const image = getRasterData(layer.patternImageId!)
          if (!image) throw new Error(translateLabel('Missing pattern image'))
          const name = window.prompt(translateLabel('Name this tile'))?.trim()
          if (name)
            save([
              ...saved.filter((s) => s.name !== name),
              { name, data: imageDataToBase64PNG(image, image.width, image.height) },
            ])
        }}
      >
        {tr('Save tile locally')}
      </button>
      {saved.map((s) => (
        <div key={s.name}>
          <button
            onClick={() =>
              void fetch(s.data)
                .then((r) => r.blob())
                .then((blob) => loadPattern(board, blob))
                .catch((e: Error) => addToast(e.message, 'error'))
            }
          >
            {tr('Add')} {s.name}
          </button>
          <button aria-label={`${tr('Remove tile')} ${s.name}`} onClick={() => save(saved.filter((p) => p !== s))}>
            ×
          </button>
        </div>
      ))}
    </section>
  )
}
