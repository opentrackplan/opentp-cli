// Compare the same million logical hits from a file, a pipe and a wider pipe.
import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { createReadStream, mkdtempSync, appendFileSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'

const [binary, plan, sizes = 'auto'] = process.argv.slice(2)
if (!binary || !plan) throw new Error('Expected BINARY PLAN [auto,1,2,4]')
const workers = sizes.split(',')
assert.ok(workers.every((s) => s === 'auto' || (/^\d+$/.test(s) && Number(s) >= 1 && Number(s) <= 32)))
const cycle = readFileSync(join(plan, 'cycle.jsonl'))
const nested = JSON.parse(cycle.toString('utf8', 0, 2048)).items !== undefined
const repeats = nested ? 10 : 100
const count = 10_000 * repeats
assert.equal(cycle.length, 2049 * 10_000, 'Use the default single cycle')
const fields = ['seq', 'event_name', 'amount', 'session_id']
if (nested) fields.push('items')
const narrow = cycle
  .toString('utf8')
  .trimEnd()
  .split('\n')
  .map((line) => {
    const hit = JSON.parse(line)
    return JSON.stringify(Object.fromEntries(fields.map((k) => [k, hit[k]]))) + '\n'
  })
  .join('')
const scratch = mkdtempSync(join(tmpdir(), 'opentp-interval-'))
const file = join(scratch, 'narrow.jsonl')
const results = []
let expected
async function measure(name, args, input, bytes) {
  const start = performance.now()
  const child = spawn(resolve(binary), ['coverage', '--root', resolve(plan), '--json', ...args], {
    stdio: ['pipe', 'pipe', 'pipe'], timeout: 240_000,
  })
  let out = '',
    err = '',
    peakKiB = 0,
    first
  const complete = once(child, 'close')
  const sample = setInterval(() => {
    if (process.platform === 'win32' || child.exitCode !== null) return
    try {
      const kib = Number(
        execFileSync('ps', ['-p', String(child.pid), '-o', 'rss='], { stdio: ['ignore', 'pipe', 'ignore'] }),
      )
      peakKiB = Math.max(peakKiB, kib)
    } catch {
      /* The process can finish during a sample. */
    }
  }, 250)
  child.stdout.on('data', (data) => {
    first ??= performance.now() - start
    out += data
    if (out.length > 8 * 1024 * 1024) child.kill()
  })
  child.stderr.on('data', (data) => {
    err += data
    if (err.length > 1024 * 1024) child.kill()
  })
  try {
    if (input) await pipeline(input, child.stdin)
    else child.stdin.end()
    const [code] = await complete
    const ms = performance.now() - start
    assert.equal(code, 0, err.slice(-500))
    const report = JSON.parse(out)
    assert.equal(report.run.complete, true)
    assert.ok(report.source.peakQueueBytes <= 16 * 1024 * 1024)
    const t = report.traffic
    assert.equal(t.records, count)
    assert.equal(t.matchedCurrent, count * 7 / 10)
    assert.equal(t.matchedHistoricalOnly, count / 10)
    assert.equal(t.invalid, count / 10)
    assert.equal(t.unmatched, count / 10)
    assert.equal(report.events.length, 1000)
    const rows = report.events.map(({ lastSeenAt, lastCoveredAt, ...row }) => {
      assert.equal(row.currentHits, 7 * repeats)
      assert.equal(row.historicalOnlyHits, repeats)
      assert.equal(row.invalidHits, repeats)
      return row
    })
    const info = { traffic: t, coverage: report.coverage, rows }
    if (expected) assert.deepEqual(info, expected)
    expected ??= info
    const result = {
      name,
      workers: report.source.workers,
      peakQueueBytes: report.source.peakQueueBytes,
      count,
      inputBytes: bytes,
      items: nested ? count * 10 : 0,
      ms: Math.round(ms),
      firstReportMs: Math.round(first),
      rowsPerSecond: Math.round((1000 * count) / ms),
      peakKiB: peakKiB || null,
    }
    console.log(JSON.stringify(result))
    results.push(result)
    return result
  } finally {
    clearInterval(sample)
    if (child.exitCode === null) child.kill()
  }
}

try {
  for (let i = 0; i < repeats; i++) appendFileSync(file, narrow)
  for (const n of workers) {
    const flags = n === 'auto' ? [] : ['--workers', n]
    await measure('file', [file, ...flags], undefined, repeats * Buffer.byteLength(narrow))
    await measure('pipe', ['-', ...flags], createReadStream(file), repeats * Buffer.byteLength(narrow))
    await measure('pipe-wide', ['-', ...flags], Readable.from(Array(repeats).fill(cycle)), repeats * cycle.length)
  }
  console.log(JSON.stringify({ exact: true, results }))
} finally {
  rmSync(scratch, { recursive: true, force: true })
}
