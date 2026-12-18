// An independent million-row reference for file, pipe and optional warehouse
// measurements. Only a temporary database on a local test server is allowed.
import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { randomBytes } from 'node:crypto'
import { createReadStream, mkdtempSync, writeFileSync, appendFileSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { Readable } from 'node:stream'
import { pipeline } from 'node:stream/promises'

const [binary, plan, address] = process.argv.slice(2)
if (!binary || !plan) throw new Error('Expected BINARY PLAN [http://127.0.0.1:PORT]')
if (address) assert.match(address, /^http:\/\/127\.0\.0\.1:\d+$/)
const cycle = readFileSync(join(plan, 'cycle.jsonl'))
const count = 1_000_000
assert.equal(cycle.length, 2049 * 10_000, 'Use the default single cycle')
const fields = ['seq', 'event_name', 'amount', 'session_id']
const extra = Array.from({ length: 40 }, (_, i) => 'field_' + i)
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
    stdio: ['pipe', 'pipe', 'pipe'],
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
  })
  child.stderr.on('data', (data) => (err += data))
  try {
    if (input) await pipeline(input, child.stdin)
    else child.stdin.end()
    const [code] = await complete
    const ms = performance.now() - start
    assert.equal(code, 0, err.slice(-500))
    const report = JSON.parse(out)
    assert.equal(report.run.complete, true)
    const t = report.traffic
    assert.equal(t.records, count)
    assert.equal(t.matchedCurrent, 700_000)
    assert.equal(t.matchedHistoricalOnly, 100_000)
    assert.equal(t.invalid, 100_000)
    assert.equal(t.unmatched, 100_000)
    assert.equal(report.events.length, 1000)
    const rows = report.events.map(({ lastSeenAt, lastCoveredAt, ...row }) => {
      assert.equal(row.currentHits, 700)
      assert.equal(row.historicalOnlyHits, 100)
      assert.equal(row.invalidHits, 100)
      return row
    })
    const info = { traffic: t, coverage: report.coverage, rows }
    if (expected) assert.deepEqual(info, expected)
    expected ??= info
    const result = {
      name,
      count,
      inputBytes: bytes,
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

const database = 'opentp_load_' + randomBytes(6).toString('hex')
async function query(sql) {
  const res = await fetch(address, { method: 'POST', body: sql, signal: AbortSignal.timeout(240000) })
  if (!res.ok) throw Error('Local warehouse setup failed. ' + (await res.text()).slice(0, 200))
  return res
}
async function exec(sql) {
  return (await query(sql)).text()
}
async function warehouse() {
  const base = database + '.narrow'
  await exec(`CREATE DATABASE ${database}`)
  try {
    await exec(`CREATE TABLE ${base} ENGINE=MergeTree ORDER BY seq AS SELECT
   now64(3,'UTC') - INTERVAL 1 MINUTE AS collector_tstamp,
   leftPad(toString(number),12,'0') AS seq,
   if(number%10=0,'unknown',concat('event_',toString(intDiv(number%10000,10)))) AS event_name,
   if(number%10=1,-1,7) AS amount,
   if(number%10=2,NULL,'session') AS session_id FROM numbers(1000000)`)
    await exec(
      `CREATE VIEW ${database}.wide AS SELECT *, ${extra.map((k) => `repeat('test',8) AS ${k}`).join(',')} FROM ${base}`,
    )
    const profile = join(scratch, 'connections.yaml')
    const settings = join(scratch, 'opentp.cli.yaml')
    writeFileSync(
      profile,
      JSON.stringify({
        connections: { local: { type: 'clickhouse', url: address, tables: [base, database + '.wide'] } },
      }),
    )
    for (const [table, columns] of [
      ['narrow', fields],
      ['wide', fields.concat(extra)],
    ]) {
      const source = {
        type: 'clickhouse',
        connection: 'local',
        database,
        table,
        timestamp: 'collector_tstamp',
        columns,
        since: '1h',
      }
      writeFileSync(
        settings,
        JSON.stringify({ opentp: '2026-11', coverage: { sources: { interval: source } } }),
      )
      const result = await measure('clickhouse-' + table, [
        '--cli-config',
        settings,
        '--source',
        'interval',
        '--connections',
        profile,
      ])
      const start = performance.now()
      const res = await query(`SELECT ${columns.join(',')} FROM ${database}.${table} FORMAT JSONEachRow`)
      let bytes = 0,
        first
      async function* records() {
        for await (const chunk of Readable.fromWeb(res.body)) {
          first ??= performance.now() - start
          bytes += chunk.byteLength
          yield chunk
        }
      }
      await measure('export-' + table, ['-'], Readable.from(records()))
      result.inputBytes = bytes
      result.exportFirstChunkMs = Math.round(first)
      // The default server image records finished queries. Single-process
      // fixtures may deliberately omit the query log.
      try {
        await exec('SYSTEM FLUSH LOGS')
        const metrics = await exec(
          `SELECT read_rows,read_bytes,result_bytes,query_duration_ms FROM system.query_log WHERE type='QueryFinish' AND query_kind='Select' AND has(tables,'${database}.${table}') AND query LIKE '%fromUnixTimestamp64Milli%' ORDER BY event_time_microseconds DESC LIMIT 1 FORMAT JSONEachRow`,
        )
        if (metrics.trim()) result.query = JSON.parse(metrics)
      } catch {}
    }
  } finally {
    await exec(`DROP DATABASE ${database} SYNC`)
  }
}
try {
  for (let i = 0; i < 100; i++) appendFileSync(file, narrow)
  await measure('file', [file], undefined, 100 * Buffer.byteLength(narrow))
  await measure('pipe', ['-'], createReadStream(file), 100 * Buffer.byteLength(narrow))
  await measure('pipe-wide', ['-'], Readable.from(Array(100).fill(cycle)), 100 * cycle.length)
  if (address) await warehouse()
  console.log(JSON.stringify({ exact: true, results }))
} finally {
  rmSync(scratch, { recursive: true, force: true })
}
