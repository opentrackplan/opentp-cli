// Test-only, private loopback endpoints. No external credentials or plans.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { cliEnv } from '../compat/service.mjs'

export const binary = resolve(process.argv[2])
export const root = mkdtempSync(join(tmpdir(), 'opentp-transport-'))
export const fixture = fileURLToPath(new URL('../data/silver/', import.meta.url))
export const expected = JSON.parse(readFileSync(join(fixture, 'expected.json')))
export const secret = randomBytes(19).toString('hex')
export const settings = join(root, 'opentp.cli.yaml')
export const profiles = join(root, 'local.yaml')
export const env = { ...cliEnv, READER_USER: 'tester', READER_TOKEN: secret }
export const fields = { field: 'platform', map: { web: 'web', android: 'android', ios: 'ios' } }
export const cert = join(root, 'ca.pem')
const forbidden = [
  secret,
  'SYNTHETIC_KAFKA_HEADER',
  'NEVER_RETURN_THIS',
  'SYNTHETIC_PRIVATE_ERROR',
  'session-a',
  'user-a',
]
export function clean(buffer) {
  const text = buffer.toString()
  for (const word of forbidden) assert.ok(!text.includes(word), 'Leaked a test marker')
  return text
}
export function dispose() {
  rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 })
}

export async function port() {
  const listener = createServer()
  await new Promise((ok, fail) => listener.once('error', fail).listen(0, '127.0.0.1', ok))
  const num = listener.address().port
  await new Promise((ok) => listener.close(ok))
  return num
}

export function certificate() {
  // SAN covers the address but deliberately excludes localhost for the host test.
  const call = (...args) => execFileSync('openssl', args, { cwd: root, stdio: 'pipe' })
  call(
    'req',
    '-x509',
    '-newkey',
    'rsa:2048',
    '-sha256',
    '-nodes',
    '-keyout',
    'ca.key',
    '-out',
    'ca.pem',
    '-days',
    '2',
    '-subj',
    '/CN=OpenTP test authority',
    '-addext',
    'basicConstraints=critical,CA:TRUE',
  )
  call(
    'req',
    '-new',
    '-newkey',
    'rsa:2048',
    '-nodes',
    '-keyout',
    'server.key',
    '-out',
    'server.csr',
    '-subj',
    '/CN=127.0.0.1',
  )
  writeFileSync(
    join(root, 'san.ini'),
    'subjectAltName=IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\n',
  )
  call(
    'x509',
    '-req',
    '-in',
    'server.csr',
    '-CA',
    'ca.pem',
    '-CAkey',
    'ca.key',
    '-CAcreateserial',
    '-out',
    'server.pem',
    '-days',
    '2',
    '-sha256',
    '-extfile',
    'san.ini',
  )
  return { cert: readFileSync(join(root, 'server.pem')), key: readFileSync(join(root, 'server.key')) }
}

export function configure(sources, connections) {
  writeFileSync(settings, JSON.stringify({ opentp: '2026-11', coverage: { target: fields, sources } }))
  writeFileSync(profiles, JSON.stringify({ connections }))
}
export function command(args, extra = {}) {
  return spawn(
    binary,
    [
      'coverage',
      '--root',
      join(fixture, 'plan'),
      '--cli-config',
      settings,
      '--connections',
      profiles,
      '--json',
      ...args,
    ],
    { env: { ...env, ...extra }, stdio: ['ignore', 'pipe', 'pipe'] },
  )
}
export function run(args, code = 0, extra = {}) {
  return new Promise((ok, fail) => {
    const child = command(args, extra)
    const timeout = setTimeout(() => child.kill('SIGKILL'), 75000)
    let out = '',
      err = ''
    child.stdout.on('data', (data) => (out += data))
    child.stderr.on('data', (data) => (err += data))
    child.on('error', fail)
    child.on('close', (exit, signal) => {
      clearTimeout(timeout)
      try {
        clean(out)
        clean(err)
        assert.equal(exit, code, JSON.stringify(args) + ' ' + signal + ' ' + err.slice(-500))
        const rows = out
          .trim()
          .split('\n')
          .filter(Boolean)
          .map((s) => JSON.parse(s))
        if (code === 0) assert.ok(rows.length)
        if (!args.includes('--follow')) assert.ok(rows.length <= 1)
        if (code !== 0 && rows.length) assert.equal(rows.at(-1).run.complete, false)
        ok({ result: rows.at(-1), rows, err })
      } catch (e) {
        fail(e)
      }
    })
  })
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
