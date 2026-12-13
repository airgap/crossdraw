import { useEditorStore } from '@/store/editor.store'
import { isBrushDrawing } from '@/tools/brush'
import { isEraserDrawing } from '@/tools/eraser'
import { isMixerDrawing } from '@/tools/mixer-brush'
import { isFilling } from '@/tools/paint-fill'
import { isPencilDrawing } from '@/tools/pencil'
import { isSmudgeDrawing } from '@/tools/smudge'
import { getTextEditState } from '@/tools/text-edit'
import { createSnapshot, listSnapshots, mergeSnapshots, type MergeConflict, type VersionBranch } from './version-store'

export async function mergeBranch(source: VersionBranch, target: VersionBranch, resolutions?: MergeConflict[]) {
  const starting = useEditorStore.getState()
  function checkDrawing() {
    const current = useEditorStore.getState()
    if (current.collabProvider || current.readOnlyMode) throw new Error('Merge versions in a local editable drawing.')
    if (
      current.document !== starting.document ||
      current.history !== starting.history ||
      current.historyIndex !== starting.historyIndex ||
      isFilling() ||
      isBrushDrawing() ||
      isPencilDrawing() ||
      isMixerDrawing() ||
      isSmudgeDrawing() ||
      isEraserDrawing() ||
      getTextEditState().active
    )
      throw new Error('The drawing changed. Finish editing and try the merge again.')
  }

  checkDrawing()
  const versions = await listSnapshots(starting.document.id)
  checkDrawing()
  const byId = new Map(versions.map((version) => [version.id, version]))
  const theirs = byId.get(source.headSnapshotId)
  const ours = byId.get(target.headSnapshotId)
  if (!theirs || !ours) throw new Error('A branch version is missing.')
  // Using the target as a guessed base treats target-only strokes as source deletions.
  function lineage(id: string) {
    const path = new Set<string>()
    let version = byId.get(id)
    while (version) {
      if (path.has(version.id)) throw new Error('The version history contains a cycle.')
      path.add(version.id)
      version = version.parentId ? byId.get(version.parentId) : undefined
    }
    return path
  }
  const targetPath = lineage(ours.id)
  const common = [...lineage(theirs.id)].find((id) => targetPath.has(id))
  if (!common) throw new Error('The branches have no shared saved version. Restore each version separately.')
  const base = byId.get(common)!
  // File saves and version saves are independent. Even a clean file can have extra strokes.
  if (JSON.stringify(starting.document) !== ours.documentData)
    throw new Error('Save the current drawing as a version on the target branch before merging.')
  const { merged, conflicts } = mergeSnapshots(base, theirs, ours, resolutions)
  if (conflicts.length) return conflicts

  // Keep the live drawing and its undo history until the merged artwork is durable.
  const name = `Merge ${source.name} into ${target.name}${resolutions ? ' (resolved)' : ''}`
  const saved = await createSnapshot(merged, name, target.name, '', ours.id, source)
  checkDrawing()
  await starting.revertToSnapshot(saved.id)
  return []
}
