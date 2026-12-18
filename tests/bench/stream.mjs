// Run only on an isolated local broker. This producer appends to silver.perf.
// Timing starts at publication of the initial, frozen "latest" cursor.
import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { mkdtempSync, writeFileSync, rmSync, statSync } from 'node:fs'
import { resolve, join } from 'node:path'
import { tmpdir } from 'node:os'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'
import { cliEnv } from '../compat/service.mjs'

const [binary, plan, libs, address, workers, lanes, mode, ...steps] = process.argv.slice(2)
if (!steps.length || !['base', 'window', 'checkpoint'].includes(mode))
  throw new Error(
    'Expected BINARY PLAN KAFKA_LIBS 127.0.0.1:PORT WORKERS LANES base|window|checkpoint SECONDS@RATE ...',
  )
assert.match(address, /^127\.0\.0\.1:\d+$/)
assert.match(workers, /^[1-9]\d?$/)
assert.match(lanes, /^[1-9]\d?$/)
const phases = steps.map((s) => {
  assert.match(s, /^[1-9]\d*@[1-9]\d*$/)
  return s.split('@').map(Number)
})
const count = phases.reduce((n, [seconds, rate]) => n + seconds * rate, 0)
assert.ok(Number.isSafeInteger(count) && count % 10000 === 0, 'Use complete cycles of 10,000 rows')
const dir = mkdtempSync(join(tmpdir(), 'opentp-traffic-'))
const profile = join(dir, 'local.yaml')
const checkpoint = join(dir, 'cursor.json')
const codec = process.env.OPENTP_TEST_CODEC ?? 'zstd'
// A single partition with repeated padding can compress far beyond real
// traffic. Keep these fixtures under the independent batch expansion cap.
const batchBytes = Number(process.env.OPENTP_TEST_BATCH_BYTES ?? (Number(lanes) === 1 ? 16384 : 196608))
assert.ok(Number.isInteger(batchBytes) && batchBytes >= 1024 && batchBytes <= 1048576)
assert.ok(['none', 'gzip', 'snappy', 'lz4', 'zstd'].includes(codec))
writeFileSync(
  profile,
  JSON.stringify({
    connections: {
      test: { type: 'kafka', brokers: [address], topics: ['silver.perf'], security: 'plaintext' },
    },
  }),
)
const options = [
  'coverage',
  '--root',
  resolve(plan),
  '--connections',
  profile,
  '--source',
  'kafka',
  '--from',
  'latest',
  '--follow',
  '--workers',
  workers,
  '--limit',
  String(count),
  '--json',
]
if (mode !== 'base') options.push('--window', '15m')
if (mode === 'checkpoint') options.push('--checkpoint', checkpoint)
const child = spawn(resolve(binary), options, { env: cliEnv, stdio: ['ignore', 'pipe', 'inherit'] })
const exit = once(child, 'close')
const deadline = setTimeout(
  () => child.kill('SIGKILL'),
  (phases.reduce((n, [seconds]) => n + seconds, 0) + 180) * 1000,
)
let producer,
  finish,
  start,
  previous,
  last,
  peakKiB = 0
const print = (data) => console.log(JSON.stringify({ ms: Date.now(), ...data }))
const clock = setInterval(() => {
  if (process.platform === 'win32' || child.exitCode !== null) return
  try {
    const [rssKiB, cpuPercent] = execFileSync('ps', ['-p', String(child.pid), '-o', 'rss=,%cpu='], {
      stdio: ['ignore', 'pipe', 'ignore'],
    })
      .toString()
      .trim()
      .split(/\s+/)
      .map(Number)
    peakKiB = Math.max(peakKiB, rssKiB)
    print({ rssKiB, cpuPercent })
  } catch {
    /* The process can finish during a sample. */
  }
}, 2000)
try {
  for await (const line of createInterface({ input: child.stdout })) {
    const d = JSON.parse(line)
    if (!producer) {
      assert.equal(d.run.state, 'running')
      assert.equal(d.traffic.records, 0)
      assert.ok(d.source.partitions.length >= Number(lanes))
      const writer = fileURLToPath(new URL('Traffic.java', import.meta.url))
      start = Date.now()
      producer = spawn(
        'java',
        [
          '-Xms96m',
          '-Xmx384m',
          '-cp',
          join(resolve(libs), '*'),
          writer,
          address,
          join(resolve(plan), 'cycle.jsonl'),
          lanes,
          ...steps,
        ],
        {
          env: { ...process.env, OPENTP_TEST_CODEC: codec, OPENTP_TEST_BATCH_BYTES: String(batchBytes) },
          stdio: ['ignore', 'pipe', 'inherit'],
        },
      )
      finish = once(producer, 'close')
      producer.once('close', (code) => {
        if (code !== 0) child.kill()
      })
      createInterface({ input: producer.stdout }).on('line', (line) => {
        const [stage, at, rate, sent, confirmed] = line.split(' ')
        if (['tick', 'start', 'end'].includes(stage))
          print({ stage, at: +at, rate: +rate, sent: +sent, confirmed: +confirmed })
      })
    }
    const { source: s, traffic: t } = d
    const lag = s.partitions.map((p) => Number(p.lagOffsets))
    print({
      elapsed: (Date.now() - start) / 1000,
      records: t.records,
      lag,
      latency: s.pollToApplyMs,
      state: d.run.state,
      queued: s.peakQueueBytes,
      window: d.window?.traffic.records,
      checkpointBytes: mode === 'checkpoint' ? statSync(checkpoint).size : undefined,
    })
    assert.ok(
      lag.reduce((sum, n) => sum + n, 0) <= 2_000_000 && Math.max(...lag) <= 500_000,
      'Lag safety limit reached',
    )
    if (!previous || previous.records !== t.records) previous = { records: t.records, at: Date.now() }
    assert.ok(Date.now() - previous.at < 45000, 'No progress')
    last = d
  }
  assert.equal((await exit)[0], 0)
  assert.equal((await finish)[0], 0)
  const t = last.traffic
  assert.equal(t.records, count)
  assert.equal(t.matchedCurrent, (count * 7) / 10)
  for (const key of ['matchedHistoricalOnly', 'invalid', 'unmatched']) assert.equal(t[key], count / 10)
  assert.equal(last.events.length, 1000)
  for (const e of last.events) {
    assert.equal(e.currentHits, (7 * count) / 10000)
    assert.equal(e.historicalOnlyHits, count / 10000)
    assert.equal(e.invalidHits, count / 10000)
  }
  for (const p of last.source.partitions) {
    const n = Number(p.partition)
    const expected =
      n >= Number(lanes) ? 0 : Math.floor(count / Number(lanes)) + Number(n < count % Number(lanes))
    assert.equal(BigInt(p.next) - BigInt(p.start), BigInt(expected))
  }
  print({
    exact: true,
    workers: Number(workers),
    lanes: Number(lanes),
    codec,
    batchBytes,
    mode,
    steps,
    count,
    peakKiB,
    elapsed: (Date.now() - start) / 1000,
  })
} finally {
  clearInterval(clock)
  clearTimeout(deadline)
  if (producer && producer.exitCode === null) producer.kill('SIGKILL')
  if (child.exitCode === null) child.kill('SIGKILL')
  await Promise.allSettled([exit, finish])
  rmSync(dir, { recursive: true, force: true })
}
