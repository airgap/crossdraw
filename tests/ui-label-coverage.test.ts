import { formatLabel } from '@/i18n'
import { expect, test } from 'bun:test'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import ts from 'typescript'
import labels from '@/i18n/labels.es.json'

// Product names, technical notation, literal commands and examples must remain recognizable.
const invariant = new Set([
  'main', // The default branch name is part of the file's version history.
  'Crossdraw',
  'crossdraw.app',
  'fonts.google.com/attribution',
  'sk-ant-...',
  'https://api.anthropic.com',
  'http://localhost:3000',
  'ws://localhost:4000',
  'https://...',
  'you@example.com',
  'CSS',
  'React',
  'SwiftUI',
  'Flutter',
  'Tailwind',
  'URL',
  'Hex',
  'RGB',
  'HSL',
  'HSV',
  'Lab',
  'VAR',
  'FX',
  'Nord Dark',
  'Nord Light',
  'English',
  'Español',
  'code --install-extension crossdraw-vscode-0.1.0.vsix',
  '.crow, .svg, .png, .jpg, .gif, .webp',
  'sRGB',
  'Display P3',
  'Adobe RGB',
  'CMYK',
  'px',
  'px)',
  '(px)',
  'em',
  'mm',
  'pt',
  'ms',
  'rem',
  'fr',
  'MB /',
  'deg',
  '1 min',
  '5 min',
  '10 min',
  'sX',
  'sY',
  'CX',
  'CY',
  'cX',
  'cY',
  'Dir X',
  'Dir Y',
  'Dir Z',
  'LH',
  'LS',
])

test('panel and dialog text, accessibility attributes and direct translation keys have Spanish coverage', () => {
  const root = join(import.meta.dir, '../src/ui')
  const problems: string[] = []
  for (const file of readdirSync(root, { recursive: true, encoding: 'utf8' })) {
    if (!file.endsWith('.tsx')) continue
    const source = ts.createSourceFile(file, readFileSync(join(root, file), 'utf8'), ts.ScriptTarget.Latest, true)
    function record(n: ts.Node, label: string) {
      const line = source.getLineAndCharacterOfPosition(n.getStart()).line + 1
      problems.push(file + ':' + line + ' ' + label)
    }
    function visit(n: ts.Node) {
      let text
      if (ts.isJsxText(n)) text = n.text
      if (
        ts.isJsxAttribute(n) &&
        ['aria-label', 'alt', 'title', 'placeholder', 'hint', 'message'].includes(n.name.getText()) &&
        n.initializer &&
        ts.isStringLiteral(n.initializer)
      )
        text = n.initializer.text
      if (text) {
        const label = text
          .replace(/&(?:middot|times|deg);/g, '')
          .replace(/\s+/g, ' ')
          .trim()
        if (/[A-Za-z]{2}/.test(label) && !invariant.has(label)) record(n, label)
      }
      if (
        ts.isCallExpression(n) &&
        ts.isIdentifier(n.expression) &&
        ['tr', 'translateLabel'].includes(n.expression.text)
      ) {
        const key = n.arguments[0]
        if (key && ts.isStringLiteral(key) && !Object.hasOwn(labels, key.text)) record(n, key.text)
      }
      if (
        ts.isJsxAttribute(n) &&
        ['value', 'defaultValue', 'key'].includes(n.name.getText()) &&
        n.initializer &&
        ts.isJsxExpression(n.initializer)
      ) {
        const expr = n.initializer.expression
        if (expr && ts.isCallExpression(expr) && ['tr', 'translateLabel'].includes(expr.expression.getText()))
          record(n, n.getText())
      }
      ts.forEachChild(n, visit)
    }
    visit(source)
  }
  expect(problems).toEqual([])
})

test('localized values preserve names with punctuation, replacement tokens and apparent placeholders', () => {
  const name = 'Layers $& {offset} {name}'
  expect(formatLabel('{name}: {offset} px', { name, offset: 4 })).toBe(name + ': 4 px')
  expect(() => formatLabel('{unknown}', {})).toThrow('Missing translation value for unknown')
})
