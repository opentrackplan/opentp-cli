// Real pipes, files and loopback HTTP on all four release platforms.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { appendFileSync, cpSync, readFileSync, truncateSync, writeFileSync } from 'node:fs'
import { get as httpGet } from 'node:http'
import { createConnection } from 'node:net'
import { join } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { cliEnv } from '../compat/service.mjs'
import { binary, clean, dispose, expected, fixture, parity, root } from './util.mjs'

const hits = readFileSync(join(fixture, 'silver.jsonl'), 'utf8').trimEnd() + '\n'
const settings = join(root, 'opentp.cli.yaml')
const occupied = new Set()

function run(args, plan = root) {
  const child = spawn(binary, [...args, '--root', plan], {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: cliEnv,
    timeout: 60000,
  })
  let stdout = ''
  let stderr = ''
  let closed = false
  occupied.add(child)
  child.stdin.on('error', (err) => {
    if (!['EPIPE', 'ECONNRESET'].includes(err.code)) throw err
  })
  child.stdout.on('data', (v) => (stdout += v))
  child.stderr.on('data', (v) => (stderr += v))
  const done = once(child, 'close').then(([code, signal]) => {
    closed = true
    occupied.delete(child)
    return code ?? signal
  })
  async function until(fn, timeout = 25000) {
    const end = Date.now() + timeout
    do {
      const value = await fn()
      if (value) return value
      await wait(50)
    } while (!closed && Date.now() < end)
    assert.fail('Expected live coverage progress. ' + clean(stderr))
  }
  function reports() {
    return clean(stdout)
      .split('\n')
      .slice(0, -1)
      .map((s) => JSON.parse(s))
  }
  const metrics = () =>
    until(() => clean(stderr).match(/Prometheus metrics at (http:\/\/127\.0\.0\.1:\d+\/metrics)/)?.[1])
  const server = () => until(() => clean(stderr).match(/reference at (http:\/\/127\.0\.0\.1:\d+)/)?.[1])
  async function finish(code) {
    const status = await done
    clean(stdout)
    clean(stderr)
    if (code !== undefined) assert.equal(status, code, stderr)
    return { stdout, stderr }
  }
  return { child, reports, finish, until, metrics, server }
}

async function scrape(url) {
  const response = await fetch(url, { signal: AbortSignal.timeout(5000) })
  assert.equal(response.status, 200)
  assert.match(response.headers.get('content-type'), /^text\/plain; version=0\.0\.4/)
  const body = clean(await response.text())
  assert.ok(body.endsWith('\n'))
  assert.doesNotMatch(body, /auth::|checkout::|login|amount|silver\.jsonl|opentp\.yaml|offset|connection/i)
  const rows = body
    .trim()
    .split('\n')
    .filter((s) => !s.startsWith('#'))
  const samples = new Map(
    rows.map((s) => {
      const pos = s.lastIndexOf(' ')
      const n = Number(s.slice(pos + 1))
      assert.ok(Number.isFinite(n))
      return [s.slice('opentp_coverage_'.length, pos), n]
    }),
  )
  assert.equal(samples.size, rows.length)
  return samples
}

function count(metrics) {
  const counters = [...metrics.entries()].filter(([name]) => name.startsWith('records_total{'))
  assert.equal(counters.length, 8)
  return counters.reduce((total, [, value]) => total + value, 0)
}

async function live() {
  const process = run([
    'coverage',
    '-',
    '--json',
    '--metrics',
    '127.0.0.1:0',
    '--window',
    '1m',
    '--workers',
    '2',
  ])
  const url = await process.metrics()
  const initial = await scrape(url)
  assert.equal(count(initial), 0)
  assert.equal(initial.get('window_seconds'), 60)
  assert.equal(initial.get('window_ready'), 0)
  assert.equal(initial.has('last_record_timestamp_seconds'), false)
  assert.equal(initial.size, 20)
  assert.equal((await fetch(new URL('/other', url))).status, 404)
  assert.equal((await fetch(url, { method: 'POST' })).status, 405)
  assert.equal((await fetch(url, { headers: { Origin: 'https://example.org' } })).status, 403)

  const hostStatus = await new Promise((ok, fail) => {
    httpGet(url, { headers: { Host: 'untrusted.invalid' } }, (res) => {
      res.resume()
      ok(res.statusCode)
    }).once('error', fail)
  })
  assert.equal(hostStatus, 403)

  // A conflict must fail without waiting for stdin, consuming it or producing a report.
  const second = run(['coverage', '-', '--json', '--metrics=' + new URL(url).host])
  const result = await second.finish(2)
  assert.equal(result.stdout, '')
  assert.match(result.stderr, /Cannot listen for Prometheus/)

  const idle = createConnection(Number(new URL(url).port), '127.0.0.1')
  try {
    await once(idle, 'connect')
    idle.write('GET /metrics HTTP/1.1\r\n')
    assert.equal(count(await scrape(url)), 0)
  } finally {
    idle.destroy()
  }

  process.child.stdin.write(hits + '{"platform":"web","event_name":"pa')
  const ready = await process.until(() => process.reports().find((r) => r.window.traffic.records === 16))
  parity(ready)
  for (const key of ['traffic', 'coverage', 'observedOverlaps']) {
    assert.deepEqual(ready.window[key], expected[key])
  }
  const observed = await scrape(url)
  assert.equal(count(observed), 16)
  assert.equal(observed.size, 21)
  assert.equal(observed.get('window_records'), 16)
  assert.equal(observed.get('events{state="covered"}'), 3)
  assert.equal(observed.get('events{state="eligible"}'), 6)
  assert.equal(observed.get('deployments{target="web",state="covered"}'), 2)
  assert.equal(observed.get('records_total{outcome="matched_current"}'), 6)
  assert.equal(observed.get('records_total{outcome="matched_historical_only"}'), 2)
  assert.equal(observed.get('records_total{outcome="unrouted"}'), 2)
  assert.equal(observed.get('records_total{outcome="malformed"}'), 1)
  assert.ok(observed.get('snapshot_timestamp_seconds') > initial.get('snapshot_timestamp_seconds'))
  assert.equal(observed.get('last_record_timestamp_seconds'), Date.parse(ready.source.lastRecordAt) / 1000)
  process.child.stdin.end('y","kind":"normal"}')
  await process.finish(0)
  const final = process.reports().at(-1)
  assert.equal(final.run.state, 'complete')
  assert.equal(final.traffic.records, 17)
  assert.equal(final.traffic.matchedCurrent, 7)
  assert.equal(final.source.linesRead, 17)
}

async function files() {
  const path = join(root, 'stream with space.jsonl')
  writeFileSync(path, '\n{"platform":')
  const tail = run(['coverage', path, '--follow', '--workers', '1', '--json', '--limit', '2'])
  await tail.until(() => tail.reports().length)
  await wait(300)
  appendFileSync(path, '"web","event_name":"pay","kind":"normal"}\r\n\n')
  await wait(200)
  appendFileSync(path, 'bad\n{}\n')
  const { stderr } = await tail.finish(0)
  assert.doesNotMatch(stderr, /Prometheus/)
  const sample = tail.reports().at(-1)
  assert.equal(sample.run.state, 'sample')
  assert.equal(sample.traffic.records, 2)
  assert.equal(sample.traffic.malformed, 1)
  assert.equal(sample.traffic.matchedCurrent, 1)
  assert.equal(sample.source.linesRead, 4)

  const follow = run(['coverage', path, '--json', '--metrics=127.0.0.1:0'])
  const url = await follow.metrics()
  const total = await follow.until(async () => {
    const snapshot = await scrape(url)
    return count(snapshot) === 3 && snapshot
  })
  assert.equal(total.get('window_seconds'), 0)
  assert.equal(total.get('window_ready'), 1)
  assert.equal(total.get('window_records'), 3)
  assert.equal(total.get('events{state="covered"}'), 1)
  truncateSync(path, 0)
  assert.match((await follow.finish(2)).stderr, /truncated/)
  const partial = follow.reports().at(-1)
  assert.equal(partial.run.state, 'failed')
  assert.equal(partial.traffic.records, 3)
}

async function reference() {
  const app = run(['serve', '--port', '0', '--coverage', '-', '--metrics=127.0.0.1:0', '--workers', '1'])
  const [addr, url] = await Promise.all([app.server(), app.metrics()])
  const api = async () => (await fetch(addr + '/api/coverage')).json()
  const initial = await app.until(async () => {
    const data = await api()
    return data.source && data
  })
  assert.equal(initial.source.mode, 'follow')
  assert.equal(initial.source.workers, 1)
  app.child.stdin.write(hits)
  const summary = await app.until(async () => {
    const data = await api()
    return data.traffic?.records === 16 && data
  })
  assert.deepEqual(summary.coverage, expected.coverage)
  assert.equal(count(await scrape(url)), 16)
  const second = await api()
  assert.equal(summary.run.startedAt, second.run.startedAt)
  assert.equal(second.traffic.records, 16)
  appendFileSync(settings, '\n# new plan generation\n')
  await app.until(async () => (await api()).status === 'stale')
  assert.equal((await api()).traffic, undefined)
  await app.until(async () =>
    fetch(url).then(
      () => false,
      () => true,
    ),
  )
  app.child.kill('SIGINT')
  const result = await app.finish(process.platform === 'win32' ? undefined : 0)
  assert.equal(result.stdout, '')
}

async function orchard() {
  const plan = join(root, 'orchard')
  const examples = join(fixture, '..', 'december')
  cpSync(join(examples, 'orchard'), plan, { recursive: true })
  writeFileSync(
    join(plan, 'opentp.cli.yaml'),
    readFileSync(join(fixture, 'coverage.example.yaml'), 'utf8').replace('2026-11', '2026-12'),
  )
  const cases = JSON.parse(readFileSync(join(examples, 'orchard.json')))
  const app = run(
    ['serve', '--port', '0', '--coverage', '-', '--window', '1m', '--metrics=127.0.0.1:0', '--workers', '4'],
    plan,
  )
  const [addr, url] = await Promise.all([app.server(), app.metrics()])
  const api = async () => JSON.parse(clean(await (await fetch(addr + '/api/coverage')).text()))
  const payloads = ['ios', 'android', 'web'].flatMap((platform) =>
    cases.map(({ input }) => JSON.stringify({ ...input, platform, debug: 'NEVER_RETURN_THIS🍎' }) + '\n'),
  )
  const bytes = Buffer.from(payloads.join(''))
  const middle = bytes.indexOf(Buffer.from('🍎')) + 1
  app.child.stdin.write(bytes.subarray(0, middle))
  await wait(60)
  app.child.stdin.write(bytes.subarray(middle))
  const report = await app.until(async () => {
    const r = await api()
    return r.window?.traffic?.records === 51 && r
  })
  for (const sample of [report, report.window]) {
    assert.equal(sample.traffic.matchedCurrent, 24)
    assert.equal(sample.traffic.invalid, 18)
    assert.equal(sample.traffic.unmatched, 9)
    assert.deepEqual(sample.coverage.events, { covered: 5, eligible: 5 })
    assert.deepEqual(sample.coverage.pairs, { covered: 15, eligible: 15 })
  }
  const counters = await scrape(url)
  assert.equal(count(counters), 51)
  assert.equal(counters.get('records_total{outcome="invalid"}'), 18)
  assert.equal(counters.get('records_total{outcome="matched_current"}'), 24)
  assert.equal(counters.get('records_total{outcome="unmatched"}'), 9)
  const amount = join(plan, 'types', 'Amount.yaml')
  writeFileSync(amount, readFileSync(amount, 'utf8').replace('minimum: 0', 'minimum: 1'))
  await app.until(async () => (await api()).status === 'stale')
  assert.equal((await api()).traffic, undefined)
  app.child.kill('SIGINT')
  await app.finish(process.platform === 'win32' ? undefined : 0)
}

async function interrupt() {
  if (process.platform === 'win32') return
  const stream = run(['coverage', '--follow', '--json'])
  stream.child.stdin.write(hits + '{"unfinished":')
  await stream.until(() => stream.reports().at(-1)?.traffic.records === 16)
  stream.child.kill('SIGINT')
  await stream.finish(130)
  const last = stream.reports().at(-1)
  assert.equal(last.run.state, 'interrupted')
  assert.equal(last.run.complete, false)
  parity(last)
}

try {
  cpSync(join(fixture, 'plan'), root, { recursive: true })
  cpSync(join(fixture, 'coverage.example.yaml'), settings)
  await Promise.all([live(), files(), interrupt(), reference()])
  await orchard()
  console.log(
    'Passed live JSONL, nested orders, partial lines, append and truncation, shared snapshots, HTTP and metrics',
  )
} finally {
  for (const child of occupied) child.kill('SIGKILL')
  dispose()
}
