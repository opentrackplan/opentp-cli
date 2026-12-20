// Compare native executables only in a release rehearsal. No source checkout,
// installation or credentials are needed. Never execute an unverified download.
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { appendFileSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { fixture as makePlan } from './review.mjs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const [candidate, baseline, output] = process.argv.slice(2)
const hashes = {
  'darwin-arm64': 'cfe8c7fb6fbd20adf52e2c0e54103ec3390e086d7c7fa7ba5f2616ea07e3cd7d',
  'darwin-x64': '339baaa905f8a6acf14149f963e87f7f407eb2ab4e19c028e0064adf2b0ec45b',
  'linux-x64': '34b1b1b6eaf0a9f51815c004bc9121b25458bd9aac9221bb5f28a53a1427ef85',
  'win32-x64': '1979e11a73ecbffd6712548589de242d6566536df4d3ba3a4b7f65ce7466089a',
}
const target = process.platform + '-' + process.arch
assert.equal(
  createHash('sha256').update(readFileSync(baseline)).digest('hex'),
  hashes[target],
  'The comparison executable must match the published 0.17.0 checksum',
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
assert.equal(builds[0].version, 'v0.17.0')
const control = launch(builds[0].exe, args).text
assert.equal(JSON.parse(control).outcome, 'matched')
assert.ok(launch(builds[1].exe, args).text === control, 'The fixture report changed')
const plan = mkdtempSync(join(tmpdir(), 'opentp-startup-'))
const validation = ['validate', '--root', join(fixture, 'plan'), '--offline', '--json']
const comparison = ['diff', '--root', plan, '--base-dir', plan, '--json']
const extras = ['validationMs', 'comparisonMs']
for (const build of builds) for (const key of extras) build[key] = []
try {
  makePlan(plan, 1000)
  const expected = [validation, comparison].map((cmd) => launch(builds[0].exe, cmd).text)
  for (const [i, cmd] of [validation, comparison].entries())
    assert.equal(launch(builds[1].exe, cmd).text, expected[i])
  for (const build of builds) {
    launch(build.exe, ['--version'])
    launch(build.exe, args)
    for (const cmd of [validation, comparison]) launch(build.exe, cmd)
  }
  for (let sample = 0; sample < 9; sample++) {
    for (const build of sample % 2 ? builds.toReversed() : builds) {
      build.versionMs.push(launch(build.exe, ['--version']).ms)
      const result = launch(build.exe, args)
      assert.ok(result.text === control, 'The fixture report changed')
      build.matchMs.push(result.ms)
      for (const [i, cmd] of [validation, comparison].entries()) {
        const next = launch(build.exe, cmd)
        assert.equal(next.text, expected[i])
        build[extras[i]].push(next.ms)
      }
    }
  }
} finally {
  rmSync(plan, { recursive: true, force: true })
}
const results = builds.map(({ exe, ...data }) => data)
const sizeDeltaBytes = results[1].bytes - results[0].bytes
const summary = JSON.stringify({ target, results, sizeDeltaBytes })
console.log(summary)
writeFileSync(output, summary + '\n')
if (process.env.GITHUB_STEP_SUMMARY) {
  const median = (a) => a.toSorted((x, y) => x - y)[4]
  const lines = [
    '### Process startup on ' + target,
    '',
    'Medians of nine fresh processes after warm-up. Both versions returned the same match report.',
    `Executable size change vs ${results[0].version} is ${sizeDeltaBytes > 0 ? '+' : ''}${sizeDeltaBytes} bytes.`,
    '',
    '| Release | Bytes | Version (ms) | One hit (ms) | Validate (ms) | Diff 1,000 (ms) |',
    '| --- | ---: | ---: | ---: | ---: | ---: |',
    ...results.map(
      (r) =>
        `| ${r.version} | ${r.bytes} | ${median(r.versionMs)} | ${median(r.matchMs)} | ${median(r.validationMs)} | ${median(r.comparisonMs)} |`,
    ),
    '',
  ]
  appendFileSync(process.env.GITHUB_STEP_SUMMARY, lines.join('\n') + '\n')
}
