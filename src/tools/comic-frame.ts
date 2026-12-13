import { v4 as uuid } from 'uuid'
import { getActiveArtboard, useEditorStore } from '@/store/editor.store'
import { storeRasterData } from '@/store/raster-data'
import { generateRectangle } from '@/tools/shapes'
import type { Artboard, GroupLayer, Layer, Segment, VectorLayer } from '@/types'

type Frame = NonNullable<GroupLayer['comicFrame']>

function base(name: string) {
  return {
    id: uuid(),
    name,
    visible: true,
    opacity: 1,
    locked: false,
    transform: { x: 0, y: 0, scaleX: 1, scaleY: 1, rotation: 0 },
    blendMode: 'normal' as const,
  }
}

function outline(frame: Frame): Segment[] {
  const { width: w, height: h, gutter } = frame
  const inset = gutter / 2
  if (frame.kind === 'panel') return generateRectangle(inset, inset, w - gutter, h - gutter)
  return [
    { type: 'move', x: w * 0.5, y: 0 },
    { type: 'cubic', cp1x: w * 1.15, cp1y: 0, cp2x: w * 1.16, cp2y: h * 0.7, x: w * 0.55, y: h * 0.8 },
    { type: 'line', x: w * 0.24, y: h },
    { type: 'line', x: w * 0.34, y: h * 0.78 },
    { type: 'cubic', cp1x: -w * 0.18, cp1y: h * 0.66, cp2x: -w * 0.09, cp2y: 0, x: w * 0.5, y: 0 },
    { type: 'close' },
  ]
}

export function updateFrame(group: GroupLayer, changes: Partial<Frame>, text?: string) {
  const frame = { ...group.comicFrame!, ...changes }
  frame.width = Math.max(32, frame.width)
  frame.height = Math.max(32, frame.height)
  frame.gutter = Math.max(0, Math.min(frame.gutter, frame.width - 16, frame.height - 16))
  const shape = outline(frame)
  const paths = [{ id: uuid(), segments: shape, closed: true }]
  const mask: VectorLayer = {
    ...base('Panel bounds'),
    id: group.mask?.id ?? uuid(),
    type: 'vector',
    paths,
    fill: { type: 'solid', opacity: 1, color: '#ffffff' },
    stroke: null,
  }
  const children = group.children.map((child): Layer => {
    if (child.type === 'vector' && child.comicRole === 'frame') return { ...child, paths }
    if (child.type === 'text' && child.comicRole === 'lettering') {
      const x = frame.kind === 'panel' ? frame.gutter / 2 + 6 : frame.width * 0.18
      const y = frame.kind === 'panel' ? frame.gutter / 2 + 6 : frame.height * 0.16
      return {
        ...child,
        text: text ?? child.text,
        textWidth: frame.width - 2 * x,
        textHeight: (frame.kind === 'panel' ? frame.height : frame.height * 0.8) - 2 * y,
        transform: { ...child.transform, x, y },
      }
    }
    return child
  })
  return {
    ...group,
    comicFrame: frame,
    children,
    mask: frame.kind === 'panel' ? mask : undefined,
    maskType: 'vector' as const,
  }
}

function dotTile() {
  const tile = new ImageData(16, 16)
  for (let y = 0; y < tile.height; y++)
    for (let x = 0; x < tile.width; x++) {
      const radius = Math.hypot(x - 7.5, y - 7.5)
      tile.data[(y * tile.width + x) * 4 + 3] = 255 * Math.min(1, Math.max(0, 4.5 - radius))
    }
  const id = uuid()
  storeRasterData(id, tile)
  return id
}

export function createComicFrame(artboard: Artboard, kind: Frame['kind'], dpi: number) {
  const panel = kind === 'panel'
  const width = Math.max(32, Math.floor(artboard.width * (panel ? 0.5 : 0.35)))
  const height = Math.max(32, Math.floor(artboard.height * (panel ? 0.5 : 0.28)))
  const frame = { width, height, gutter: panel ? Math.round((dpi * 3) / 25.4) : 0, kind }
  const others = artboard.layers.filter((l): l is GroupLayer => l.type === 'group' && l.comicFrame?.kind === kind)
  const index = others.length % 4
  const props = base(panel ? 'Comic panel' : 'Speech balloon')
  props.transform.x = (index % 2) * Math.floor(artboard.width / 2) + (panel ? 0 : Math.round(width / 5))
  props.transform.y = Math.floor(index / 2) * Math.floor(artboard.height / 2) + (panel ? 0 : Math.round(height / 4))
  const children: Layer[] = []
  if (panel) {
    const tone = others.flatMap((g) => g.children).find((c) => c.comicRole === 'tone')
    const id = tone?.type === 'fill' ? tone.patternImageId : dotTile()
    children.push({
      ...base('Dot screentone'),
      comicRole: 'tone',
      type: 'fill',
      fillType: 'pattern',
      patternImageId: id,
      patternScale: 1,
      opacity: 0.55,
    })
  }
  children.push({
    ...base(panel ? 'Border' : 'Balloon'),
    type: 'vector',
    comicRole: 'frame',
    paths: [],
    fill: panel ? null : { type: 'solid', color: '#ffffff', opacity: 1 },
    stroke: {
      color: '#111111',
      opacity: 1,
      width: panel ? 4 : 2,
      position: 'center',
      linecap: 'round',
      linejoin: 'round',
      miterLimit: 4,
    },
  })
  children.push({
    ...base('Lettering'),
    type: 'text',
    comicRole: 'lettering',
    textMode: 'area',
    text: panel ? '' : 'Hello!',
    color: '#111111',
    fontSize: Math.max(8, Math.min(height / 8, dpi / 6)),
    fontWeight: 'normal',
    fontStyle: 'normal',
    fontFamily: 'sans-serif',
    textAlign: panel ? 'left' : 'center',
    lineHeight: 1.2,
    letterSpacing: 0,
  })
  return updateFrame({ ...props, type: 'group', comicFrame: frame, children }, {})
}

export function insertComicFrame(kind: Frame['kind']) {
  const store = useEditorStore.getState()
  const board = getActiveArtboard()
  if (!board || store.readOnlyMode) return
  store.addLayer(board.id, createComicFrame(board, kind, store.document.metadata.dpi ?? 96), store.selection)
}
