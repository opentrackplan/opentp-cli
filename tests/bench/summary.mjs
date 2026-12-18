// Retain only the synthetic release benchmark rows, never raw build logs.
// The timings are descriptive. Candidate counts are deterministic on every OS.
import assert from 'node:assert/strict'
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs'

const [input, output] = process.argv.slice(2)
const samples = readFileSync(input, 'utf8')
  .split(/\r?\n/)
  .filter((line) => line.startsWith('OPENTP_MATCH '))
  .map((line) => JSON.parse(line.slice('OPENTP_MATCH '.length)))
const expected = new Set([
  ...[10, 100, 1000, 5000, 10000].map((n) => 'unique-' + n),
  'shared-1000',
  'history-1000',
  'wide-1000',
  'skew-1000',
  'broad-1000',
])
const median = (series) => {
  assert.equal(series.length, 9)
  assert.ok(series.every((x) => Number.isSafeInteger(x) && x >= 0))
  return series.toSorted((a, b) => a - b)[4]
}
const lines = [
  '### Matching throughput on ' + process.platform + ' ' + process.arch,
  '',
  'Medians of nine samples in hits/s on a shared runner. Timing is informational.',
  '',
  '| Workload | Candidates p95 | Linear | Indexed | Compact | Parse only |',
  '| --- | ---: | ---: | ---: | ---: | ---: |',
]
for (const row of samples) {
  const name = row.case + '-' + row.keys
  assert.ok(expected.delete(name), 'Unexpected or repeated workload ' + name)
  const count = row.case === 'broad' ? row.keys : row.case === 'history' ? 2 : 1
  assert.equal(row.p50Candidates, count, name)
  assert.equal(row.p95Candidates, count, name)
  const rates = [row.linear, row.index, row.compact, row.parse].map(median)
  lines.push('| ' + [name, count, ...rates].join(' | ') + ' |')
}
assert.equal(expected.size, 0, 'Missing workloads ' + [...expected].join(', '))
writeFileSync(output, JSON.stringify(samples, null, 2) + '\n')
const summary = lines.join('\n') + '\n'
process.stdout.write(summary)
if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, summary)
