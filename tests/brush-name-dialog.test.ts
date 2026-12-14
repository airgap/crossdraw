import { expect, test } from 'bun:test'

// React detects DOM support once at import. Keep this JSDOM and its event constructors local to this suite.
test('brush name dialog saves, cancels and validates in a fresh DOM', () => {
  const result = Bun.spawnSync([process.execPath, 'test', './tests/fixtures/brush-name-dialog.tsx'], {
    cwd: import.meta.dir + '/..',
    stdout: 'inherit',
    stderr: 'inherit',
  })
  expect(result.exitCode).toBe(0)
})
