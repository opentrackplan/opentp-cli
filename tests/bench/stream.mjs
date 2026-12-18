// Feed a paced, repeatable 2 KiB JSONL workload to a single live observer.
// The producer respects backpressure. Report actual elapsed time at each step.
import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { cliEnv } from '../compat/service.mjs'

const [binary, plan, workers, ...steps] = process.argv.slice(2)
if (!steps.length) throw Error('Expected BINARY PLAN WORKERS SECONDS@RATE [SECONDS@RATE ...]')
const phases = steps.map((step) => {
  assert.match(step, /^[1-9]\d*@[1-9]\d*$/)
  const [seconds, rate] = step.split('@').map(Number)
  assert.ok(Number.isSafeInteger(seconds * rate) && seconds * rate <= 1e9)
  return { seconds, rate }
})
const cycle = readFileSync(join(plan, 'cycle.jsonl'))
const rows = 10_000
const width = 2049
assert.equal(cycle.length, rows * width)
const args = ['coverage', '-', '--root', resolve(plan), '--json', '--window', '15m', '--metrics=127.0.0.1:0']
if (workers !== 'auto') args.push('--workers', workers)
const child = spawn(resolve(binary), args, { env: cliEnv, stdio: ['pipe', 'pipe', 'pipe'] })
const done = once(child, 'close')
const print = (row) => console.log(JSON.stringify({ ms: Date.now(), ...row }))
let sent = 0
let observed = 0
let last
let errors = ''
let url
let ready
const started = new Promise((ok) => (ready = ok))
const guard = setTimeout(
  () => child.kill('SIGKILL'),
  30000 + 2000 * phases.reduce((n, p) => n + p.seconds, 0),
)

function check(t, prefix) {
  // Any half-open interval of this ordered input is made of whole groups
  // of ten plus one contiguous remainder. The lifetime prefix starts at 0.
  const possible = Array.from({ length: prefix ? 1 : 10 }, (_, start) => {
    const n = Math.floor(t.records / 10)
    const expected = [n, n, n, 7 * n]
    for (let i = 0; i < t.records % 10; i++) expected[Math.min((start + i) % 10, 3)]++
    return ['unmatched', 'invalid', 'matchedHistoricalOnly', 'matchedCurrent'].every(
      (k, i) => t[k] === expected[i],
    )
  })
  assert.ok(possible.some(Boolean))
}

child.stderr.on('data', (v) => {
  errors += v
  url = errors.match(/http:\/\/127\.0\.0\.1:\d+\/metrics/)?.[0]
})
const reports = (async () => {
  for await (const line of createInterface({ input: child.stdout })) {
    const data = JSON.parse(line)
    check(data.traffic, true)
    check(data.window.traffic, false)
    const records = data.traffic.records
    assert.ok(records >= observed && records <= sent)
    assert.ok(data.window.traffic.records <= records)
    assert.ok(data.source.peakQueueBytes <= 16 * 1024 * 1024)
    observed = records
    last = data
    print({
      sequence: data.run.sequence,
      records,
      state: data.run.state,
      workers: data.source.workers,
      queued: data.source.peakQueueBytes,
      window: data.window.traffic.records,
      warming: data.window.warmingUp,
    })
    ready()
  }
})()
let sample
try {
  await Promise.race([
    started,
    done.then(() => {
      throw Error(errors || 'No initial snapshot')
    }),
  ])
  assert.equal(observed, 0)
  for (let i = 0; !url && i < 50; i++) await wait(20)
  assert.ok(url)
  const initial = await fetch(url)
  assert.equal(initial.status, 200)
  assert.match(await initial.text(), /opentp_coverage_window_ready 0\n/)
  if (process.platform !== 'win32') {
    sample = setInterval(() => {
      try {
        const [rssKiB, cpuPercent] = execFileSync('ps', ['-p', String(child.pid), '-o', 'rss=,%cpu='], {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'ignore'],
        })
          .trim()
          .split(/\s+/)
          .map(Number)
        print({ rssKiB, cpuPercent })
      } catch {
        // The process may exit between sampling and reading the counters.
      }
    }, 2000)
  }
  for (const { seconds, rate } of phases) {
    const count = seconds * rate
    const start = performance.now()
    const first = sent
    print({ stage: 'start', rate, sent })
    while (sent - first < count) {
      const elapsed = sent - first
      const delay = start + (elapsed / rate) * 1000 - performance.now()
      if (delay > 0) await wait(delay)
      const n = Math.min(256, rows - (sent % rows), count - elapsed, Math.max(1, Math.ceil(rate / 100)))
      const from = (sent % rows) * width
      sent += n
      if (!child.stdin.write(cycle.subarray(from, from + n * width))) await once(child.stdin, 'drain')
    }
    const elapsed = performance.now() - start
    print({
      stage: 'end',
      rate,
      sent,
      elapsedMs: Math.round(elapsed),
      actual: Math.round((1000 * count) / elapsed),
    })
  }
  child.stdin.end()
  const [code] = await done
  await reports
  assert.equal(code, 0, errors)
  assert.equal(observed, sent)
  assert.equal(last.run.complete, true)
  assert.equal(last.events.length, 1000)
  if (sent % rows === 0) {
    for (const row of last.events) {
      assert.equal(row.currentHits, (7 * sent) / rows)
      assert.equal(row.historicalOnlyHits, sent / rows)
      assert.equal(row.invalidHits, sent / rows)
    }
  }
  print({ exact: true, sent, traffic: last.traffic })
} finally {
  clearInterval(sample)
  clearTimeout(guard)
  if (child.exitCode === null) child.kill()
}
