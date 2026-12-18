// Isolated process checks use synthetic hits and loopback sockets only.
import assert from 'node:assert/strict'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

export const binary = resolve(process.argv[2])
export const root = mkdtempSync(join(tmpdir(), 'opentp-coverage-'))
export const fixture = fileURLToPath(new URL('../data/silver/', import.meta.url))
export const expected = JSON.parse(readFileSync(join(fixture, 'expected.json')))
const forbidden = ['NEVER_RETURN_THIS', 'SYNTHETIC_PRIVATE_ERROR', 'session-a', 'user-a']
export function clean(buffer) {
  const text = buffer.toString()
  for (const word of forbidden) assert.ok(!text.includes(word), 'Leaked a test marker')
  return text
}
export function dispose() {
  rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 })
}

export function parity(report) {
  for (const key of ['traffic', 'coverage', 'observedOverlaps']) assert.deepEqual(report[key], expected[key])
  assert.equal(report.reportVersion, 1)
  assert.deepEqual(
    report.events.filter((e) => e.covered).map((e) => [e.key, e.target]),
    expected.coveredPairs,
  )
  assert.deepEqual(
    report.events.filter((e) => e.eligible && !e.recognizedHits).map((e) => [e.key, e.target]),
    expected.unseenPairs,
  )
}
