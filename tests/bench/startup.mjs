// Compare native executables only in a release rehearsal. No source checkout,
// installation or credentials are needed. Never execute an unverified download.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const [candidate, baseline, output] = process.argv.slice(2)
const hashes = {
  'darwin-arm64': '74cd5e6054c695fb8b381002ea5d77e12819d2fbd45978f10fd5bad070231acd',
  'darwin-x64': '4087a4b06866ecaf502ba7ee34e24875158f61e4fd2a721c8b9f67e24c3156f0',
  'linux-x64': '8f1e235eb665dbec6c00d47ad68e024708d0248310edbc2779f3cbe292199f40',
  'win32-x64': '07371be5aef9dd737a8800c9a473f02da83c43f60d1bd52593dce9fdb0413408',
}
const target = process.platform + '-' + process.arch
assert.equal(
  createHash('sha256').update(readFileSync(baseline)).digest('hex'),
  hashes[target],
  'The comparison executable must match the published 0.14.0 checksum',
)

const fixture = fileURLToPath(new URL('../data/silver/', import.meta.url))
const input = readFileSync(join(fixture, 'silver.jsonl'), 'utf8').split('\n')[0]
const args = ['match', '-', '--target', 'android', '--root', join(fixture, 'plan'), '--json']
const env = { PATH: '', OPENTP_LOG_LEVEL: 'error' }
for (const name of ['SystemRoot', 'TEMP', 'TMP', 'TMPDIR']) {
  if (process.env[name]) env[name] = process.env[name]
}
function launch(path, command) {
  const start = performance.now()
  const run = spawnSync(path, command, { env, input, timeout: 30000, encoding: 'utf8' })
  const ms = Number((performance.now() - start).toFixed(3))
  assert.equal(run.status, 0, 'Native comparison command failed')
  assert.equal(run.stderr, '')
  return { text: run.stdout, ms }
}

const builds = [baseline, candidate].map((path) => {
  const bytes = statSync(path).size
  const exe = resolve(path)
  const version = launch(exe, ['--version']).text.split(/\s+/)[1]
  assert.match(version, /^v\d+\.\d+\.\d+$/)
  return { exe, version, bytes, versionMs: [], matchMs: [] }
})
assert.equal(builds[0].version, 'v0.14.0')
const control = launch(builds[0].exe, args).text
assert.equal(JSON.parse(control).outcome, 'matched')
assert.ok(launch(builds[1].exe, args).text === control, 'The fixture report changed')
for (let sample = 0; sample < 9; sample++) {
  for (const build of sample % 2 ? builds.toReversed() : builds) {
    build.versionMs.push(launch(build.exe, ['--version']).ms)
    const result = launch(build.exe, args)
    assert.ok(result.text === control, 'The fixture report changed')
    build.matchMs.push(result.ms)
  }
}
const results = builds.map(({ version, bytes, versionMs, matchMs }) => ({ version, bytes, versionMs, matchMs }))
const summary = JSON.stringify({ target, results })
console.log(summary)
writeFileSync(output, summary + '\n')
if (process.env.GITHUB_STEP_SUMMARY) {
  const median = (a) => a.toSorted((x, y) => x - y)[4]
  const lines = [
    '### Process startup on ' + target,
    '',
    'Medians of nine fresh processes after warm-up. Both versions returned the same match report.',
    '',
    '| Release | Bytes | Version (ms) | One hit (ms) |',
    '| --- | ---: | ---: | ---: |',
    ...results.map((r) => `| ${r.version} | ${r.bytes} | ${median(r.versionMs)} | ${median(r.matchMs)} |`),
    '',
  ]
  appendFileSync(process.env.GITHUB_STEP_SUMMARY, lines.join('\n') + '\n')
}
