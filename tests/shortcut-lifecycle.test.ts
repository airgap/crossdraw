import { expect, test } from 'bun:test'
import { getBindings, initShortcuts } from '@/ui/shortcut-registry'

test('late teardown of a previous shortcut owner preserves the current bindings', () => {
  const first = initShortcuts()
  const second = initShortcuts()
  try {
    const registered = getBindings()
    expect(registered.some((item) => item.id === 'edit.undo')).toBe(true)
    first()
    expect(getBindings()).toBe(registered)
  } finally {
    second()
  }
  expect(getBindings()).toHaveLength(0)
})
