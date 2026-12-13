import { formatLabel } from './index'

// History stores English commands for undo and redo. Quoted names may contain
// quotes, newlines or placeholders, so translate only the surrounding command.
export function historyLabel(description: string, tr: (key: string) => string) {
  const named = /^([^"]+) "([\s\S]*)"([^"]*)$/.exec(description)
  if (named) {
    const template = named[1] + ' "{name}"' + named[3]
    const translated = tr(template)
    return translated === template ? description : formatLabel(translated, { name: named[2]! })
  }
  const count = /^(?:Import |Move |Transform |Set fill \(|Set stroke \()(\d+)/.exec(description)
  if (count) {
    const template = description.replace(count[1]!, '{count}')
    const translated = tr(template)
    return translated === template ? description : formatLabel(translated, { count: count[1]! })
  }
  return tr(description)
}
