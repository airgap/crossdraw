import assert from 'node:assert/strict'
import { pathToFileURL } from 'node:url'
import { readFileSync } from 'node:fs'
import { parseDocument, encodeDocument } from '../../src/io/file-format.ts'

const url = pathToFileURL(process.argv[2])
const { default: init, LetteringCopy } = await import(url)
await init({ module_or_path: readFileSync(new URL('crossdraw_wasm_bg.wasm', url)) })
const fixture = (name) =>
  parseDocument(Uint8Array.from(readFileSync(new URL('../fixtures/' + name + '.crow', import.meta.url))).buffer)
    .document
const doc = fixture('lettering')
const first = doc.artboards[0]
const caption = first.layers.find((l) => l.type === 'text')
const second = {
  ...first,
  id: 'page-2',
  name: '第二頁',
  layers: [
    {
      id: 'group',
      name: 'Nested',
      type: 'group',
      locked: false,
      visible: true,
      opacity: 1,
      blendMode: 'normal',
      transform: caption.transform,
      children: [
        {
          ...caption,
          id: 'nested-text',
          openTypeFeatures: { liga: true, kern: false },
          fontVariationAxes: [{ tag: 'wght', name: 'Weight', min: 100, max: 900, default: 400, value: 550 }],
          textOrientation: 'vertical',
        },
      ],
    },
  ],
}
doc.artboards.push(second)
const source = new Uint8Array(encodeDocument(doc))
const targets = LetteringCopy.layers(source)
assert.equal(targets.length, 2)
assert.match(targets[1], /第二頁$/)
const edit = new LetteringCopy(source, 1)
const text = 'السماء 👩‍🎨\n夕陽'.repeat(200)
assert.ok(edit.replace(text))
const saved = edit.save()
assert.ok(edit.undo())
assert.deepEqual(edit.save(), source)
assert.ok(edit.redo())
assert.deepEqual(edit.save(), saved)
const expected = parseDocument(source.buffer).document
expected.artboards[1].layers[0].children[0].text = text
const reopened = parseDocument(saved.buffer).document
assert.deepEqual(reopened, expected)
const again = new LetteringCopy(new Uint8Array(encodeDocument(reopened)), 1)
assert.equal(again.text, text)
again.free()
edit.free()
second.layers[0].locked = true
assert.equal(LetteringCopy.layers(new Uint8Array(encodeDocument(doc))).length, 1)
second.layers[0].locked = false
second.animation = fixture('web-cels').artboards[0].animation
assert.equal(LetteringCopy.layers(new Uint8Array(encodeDocument(doc))).length, 1)
console.log(
  'Web lettering round trip retained both boards, group, font properties and Unicode. Locked or cel-backed text refused.',
)
