// Release-mode executable checks. The output contains aggregate measurements
// only. Timings on shared runners are observations, never a pass/fail budget.
import assert from 'node:assert/strict'
import { execFileSync, spawnSync } from 'node:child_process'
import { join, resolve } from 'node:path'
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { cliEnv } from '../compat/service.mjs'
import { binary, fixture, parity, clean, dispose } from './util.mjs'

const baseline = { linux: 11555880, darwin: process.arch === 'arm64' ? 9157968 : 10591448, win32: 10817536 }
function linkage() {
  if (process.platform === 'darwin') {
    const libs = execFileSync('otool', ['-L', binary], { encoding: 'utf8' })
      .trim()
      .split('\n')
      .slice(1)
      .map((s) => s.trim().split(' ')[0])
    assert.ok(
      libs.every((s) => s.startsWith('/usr/lib/') || s.startsWith('/System/Library/')),
      libs.join(' '),
    )
    return libs
  }
  if (process.platform === 'linux') {
    const info = execFileSync('readelf', ['-d', binary], { encoding: 'utf8' })
    assert.doesNotMatch(info, /NEEDED/)
    return []
  }
  const find = join(process.env['ProgramFiles(x86)'], 'Microsoft Visual Studio', 'Installer', 'vswhere.exe')
  const vs = execFileSync(
    find,
    [
      '-latest',
      '-products',
      '*',
      '-requires',
      'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
      '-property',
      'installationPath',
    ],
    { encoding: 'utf8' },
  ).trim()
  const tools = join(vs, 'VC', 'Tools', 'MSVC')
  const dump = readdirSync(tools)
    .sort()
    .reverse()
    .map((v) => join(tools, v, 'bin', 'Hostx64', 'x64', 'dumpbin.exe'))
    .find((p) => existsSync(p))
  assert.ok(dump, 'Missing Visual Studio tools')
  const info = execFileSync(dump, ['/DEPENDENTS', binary], { encoding: 'utf8' })
  const libs = info.match(/[\w.-]+\.dll/gi) ?? []
  assert.ok(libs.length)
  assert.doesNotMatch(libs.join(' '), /kafka|zstd|sasl|libssl|libcrypto|snappy|lz4/i)
  return libs
}

try {
  const calls = []
  const versionMs = []
  const file = join(fixture, 'silver.jsonl')
  const data = readFileSync(file)
  const base = [
    'coverage',
    '--root',
    join(fixture, 'plan'),
    '--cli-config',
    join(fixture, 'coverage.example.yaml'),
    '--json',
  ]
  let version
  for (let i = 0; i < 7; i++) {
    const start = performance.now()
    const value = execFileSync(binary, ['--version'], { env: cliEnv, encoding: 'utf8' }).trim()
    versionMs.push(Number((performance.now() - start).toFixed(3)))
    version ??= value
    assert.equal(value, version)
  }
  const prior = baseline[process.platform]
  const bytes = statSync(binary).size
  for (let i = 0; i < 7; i++) {
    const start = performance.now()
    const result = spawnSync(binary, [...base, i % 2 ? '-' : file], {
      env: cliEnv,
      input: i % 2 ? data : undefined,
    })
    calls.push(Number((performance.now() - start).toFixed(3)))
    assert.equal(result.status, 0, clean(result.stderr))
    parity(JSON.parse(clean(result.stdout)))
  }
  assert.equal(spawnSync(binary, [...base, '-', '--limit', '0'], { env: cliEnv }).status, 2)
  const metrics = {
    version,
    platform: process.platform,
    arch: process.arch,
    bytes,
    baseline014Bytes: prior,
    increasePercent: Number(((bytes / prior - 1) * 100).toFixed(1)),
    libraries: linkage(),
    versionMs,
    fixtureMs: calls,
  }
  console.log(JSON.stringify(metrics))
  if (process.argv[3]) writeFileSync(resolve(process.argv[3]), JSON.stringify(metrics, null, 2) + '\n')
} finally {
  dispose()
}
