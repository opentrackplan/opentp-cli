// Real intervals run against a fresh loopback server. A TLS test endpoint
// also injects faults that are hard to time against a live database.
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { createServer } from 'node:https'
import { join } from 'node:path'
import { fixture, secret, run, configure, certificate, cert, dispose, expected } from './util.mjs'

const database = 'opentp_fixture_' + secret.slice(0, 8)
const table = 'hits'
const columns = [
  'platform',
  'event_name',
  'method',
  'user_id',
  'session_id',
  'step_index',
  'is_trial',
  'kind',
  'receipt',
  'account',
]
const lines = readFileSync(join(fixture, 'silver.jsonl'), 'utf8')
  .trim()
  .split(/\r?\n/)
  .filter((_, i) => i !== 12)
const clean = lines
  .map((s) => JSON.parse(s))
  .map((hit) => Object.fromEntries(columns.map((k) => [k, hit[k] ?? null])))
const rows = clean.map((hit) => JSON.stringify(hit) + '\n').join('')
const source = {
  type: 'clickhouse',
  connection: 'db',
  database,
  table,
  timestamp: 'collector_tstamp',
  columns,
  since: '2h',
}
const start = ['--source', 'warehouse']
const endpoint = process.argv[3]
const profile = (url) => ({ type: 'clickhouse', url, tables: [database + '.' + table] })
function parity(result) {
  assert.deepEqual(result.traffic, { ...expected.traffic, records: 15, malformed: 0 })
  assert.deepEqual(result.coverage, expected.coverage)
  assert.deepEqual(result.observedOverlaps, expected.observedOverlaps)
  assert.equal(result.run.complete, true)
}

async function real() {
  assert.match(endpoint, /^http:\/\/127\.0\.0\.1:\d+$/)
  const sql = async (query) => {
    const response = await fetch(endpoint, {
      method: 'POST',
      body: query,
      signal: AbortSignal.timeout(20000),
    })
    const output = await response.text()
    assert.equal(response.status, 200, output.slice(0, 500))
    return output
  }
  await sql(`CREATE DATABASE ${database}`)
  await sql(`CREATE TABLE ${database}.${table} (
    collector_tstamp DateTime64(3, 'UTC') DEFAULT now64(3) - INTERVAL 1 MINUTE,
    platform Nullable(String), event_name String, method Nullable(String),
    user_id Nullable(String), session_id Nullable(String), step_index Dynamic,
    is_trial Nullable(Bool), kind Nullable(String), receipt Nullable(String), account Nullable(String),
    tags Array(String) DEFAULT ['naïve', '東京'], row_number Int64 DEFAULT 1
  ) ENGINE=Memory`)
  await sql(`INSERT INTO ${database}.${table} FORMAT JSONEachRow\n${rows}`)
  await sql(
    `INSERT INTO ${database}.${table} (collector_tstamp,event_name) VALUES (now64(3)-INTERVAL 3 HOUR,'past'),(now64(3)+INTERVAL 3 HOUR,'future')`,
  )
  const projected = [...columns, 'tags', 'row_number']
  configure({ warehouse: { ...source, columns: projected } }, { db: profile(endpoint) })
  parity((await run(start)).result)
  const short = await run([...start, '--since', '1s'])
  assert.equal(short.result.traffic.records, 0)
  assert.equal(short.result.run.complete, true)
  const limited = await run([...start, '--limit', '3'])
  assert.equal(limited.result.traffic.records, 3)
  assert.equal(limited.result.run.stopReason, 'limit')
  assert.equal(limited.result.source.ordering, 'unspecified')
  configure({ warehouse: { ...source, columns: [...columns, 'missing'] } }, { db: profile(endpoint) })
  await run(start, 2)
  configure({ warehouse: { ...source, timestamp: 'nonexistent' } }, { db: profile(endpoint) })
  await run(start, 2)
  assert.equal((await sql(`SELECT count() FROM ${database}.${table}`)).trim(), '17')
  console.log('Real ClickHouse returned exactly the expected typed projection and UTC interval')
}

async function transport() {
  let mode = 'ok',
    calls = 0
  const trap = 'SYNTHETIC_PRIVATE_ERROR'
  const server = createServer(certificate(), async (request, response) => {
    calls++
    const url = new URL(request.url, 'https://localhost')
    assert.ok(!request.url.includes(secret))
    assert.equal(request.method, 'POST')
    assert.equal(url.searchParams.get('param_db'), database)
    assert.equal(url.searchParams.get('param_table'), table)
    assert.equal(url.searchParams.get('param_ts'), 'collector_tstamp')
    assert.equal(
      Number(url.searchParams.get('param_end')) - Number(url.searchParams.get('param_start')),
      7200000,
    )
    for (const [i, column] of columns.entries()) assert.equal(url.searchParams.get('param_c' + i), column)
    let query = ''
    for await (const chunk of request) query += chunk
    assert.match(query, /^SELECT \{c0:Identifier\}, /)
    assert.match(query, /FROM \{db:Identifier\}\.\{table:Identifier\}/)
    assert.match(query, /WHERE \{ts:Identifier\} >= .*AND \{ts:Identifier\} < .*FORMAT JSONEachRow$/)
    assert.ok(!query.includes(database))
    if (request.headers['x-clickhouse-user'] !== 'tester' || request.headers['x-clickhouse-key'] !== secret) {
      response.writeHead(403)
      return response.end(trap)
    }
    const first = JSON.stringify(clean[0]) + '\n'
    switch (mode) {
      case 'ok': {
        response.writeHead(200, { 'X-ClickHouse-Format': 'JSONEachRow' })
        for (let i = 0; i < rows.length; i += 7) response.write(rows.slice(i, i + 7))
        return response.end()
      }
      case 'exception':
        response.writeHead(200, { 'X-ClickHouse-Exception-Code': '123' })
        return response.end(rows)
      case 'late':
        response.write(first)
        return response.end('Code: 49. ' + trap + '\n')
      case 'row':
        response.write(first)
        return response.end('{"a":1,"a":2}\n')
      case 'cut':
        response.write(first)
        return response.end('{"event_name":"' + trap)
      case 'length':
        response.writeHead(200, {
          'Content-Length': String(Buffer.byteLength(first) + 100),
          Connection: 'close',
        })
        return response.end(first)
      case 'encoding':
        response.writeHead(200, { 'Content-Encoding': 'br' })
        return response.end(rows)
      case 'redirect':
        response.writeHead(307, { Location: '/redirected' })
        return response.end(trap)
      default:
        throw Error('Unknown test mode')
    }
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const url = 'https://127.0.0.1:' + server.address().port
  const secure = { ...profile(url), caFile: cert, usernameEnv: 'READER_USER', passwordEnv: 'READER_TOKEN' }
  try {
    configure({ warehouse: source }, { db: secure })
    parity((await run(start)).result)
    await run(start, 2, { READER_TOKEN: 'incorrect' })
    for (const kind of ['exception', 'late', 'cut', 'row', 'length', 'encoding', 'redirect']) {
      mode = kind
      const prior = calls
      const failed = await run(start, 2)
      if (kind === 'late' || kind === 'cut' || kind === 'row') {
        assert.equal(failed.result.run.state, 'failed')
        assert.equal(failed.result.traffic.records, 1)
      }
      assert.equal(calls, prior + 1, 'No replay or redirect after a partial result')
    }
    const prior = calls
    await run(start, 2, { READER_TOKEN: '' })
    for (const invalid of [
      { ...secure, caFile: undefined },
      { ...secure, url: url.replace('127.0.0.1', 'localhost') },
      { ...secure, url: url + '?password=PRIVATE' },
      { ...secure, url: url.replace('https', 'http') },
      { ...secure, tables: ['other.hits'] },
      { ...secure, usernameEnv: undefined },
    ]) {
      configure({ warehouse: source }, { db: invalid })
      await run(start, 2)
    }
    for (const bad of [
      { ...source, columns: columns.slice(1) },
      { ...source, columns: columns.slice(0, -1) },
      { ...source, table: 'hits; DROP TABLE hits' },
      { ...source, columns: [...columns, 'amount AS total'] },
      { ...source, columns: [...columns, 'platform'] },
      { ...source, sql: 'SELECT 1' },
    ]) {
      configure({ warehouse: bad }, { db: secure })
      await run(start, 2)
    }
    assert.equal(calls, prior)
    console.log(
      'TLS, credentials, identifier binding, projection checks, partial HTTP failures and redaction passed',
    )
  } finally {
    server.closeAllConnections()
    server.close()
  }
}
try {
  if (endpoint) await real()
  await transport()
} finally {
  dispose()
}
