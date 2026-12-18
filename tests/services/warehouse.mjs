// Boot an isolated ClickHouse on localhost with no persistent state. On a
// Windows runner the server lives in the job's disposable WSL distribution.
// In every case the client is the native release executable.
import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { createServer } from 'node:net'
import assert from 'node:assert/strict'

const wsl = process.platform === 'win32'
const work = mkdtempSync(join(tmpdir(), 'opentp-warehouse-'))
const [binary, program] = process.argv.slice(2)
const listener = createServer().listen(0, '127.0.0.1')
await once(listener, 'listening')
const port = listener.address().port
await new Promise((ok) => listener.close(ok))
const local = `http://127.0.0.1:${port}`
const config = `<clickhouse>
  <logger><level>warning</level><console>true</console></logger>
  <listen_host>127.0.0.1</listen_host><http_port>${port}</http_port>
  <path>./data/</path><tmp_path>./tmp/</tmp_path><user_files_path>./files/</user_files_path>
  <format_schema_path>./schemas/</format_schema_path>
  <profiles><default><max_threads>4</max_threads></default></profiles>
  <users><default><password/><networks><ip>127.0.0.1</ip></networks><profile>default</profile><quota>default</quota></default></users>
  <quotas><default/></quotas>
  <max_server_memory_usage>1600000000</max_server_memory_usage>
  <background_schedule_pool_size>8</background_schedule_pool_size>
</clickhouse>`
const wslArgs = ['-d', program, '-u', 'root', '--cd', '/tmp', '--exec']
if (wsl) execFileSync('wsl.exe', [...wslArgs, 'sh', '-c', 'cat > ci.xml'], { input: config })
else writeFileSync(join(work, 'ci.xml'), config)
const args = ['server', '--config-file', 'ci.xml']
const service = spawn(
  wsl ? 'wsl.exe' : resolve(program),
  wsl ? [...wslArgs, 'env', 'CLICKHOUSE_WATCHDOG_ENABLE=0', '/usr/bin/clickhouse', ...args] : args,
  { cwd: work, env: { ...process.env, CLICKHOUSE_WATCHDOG_ENABLE: '0' }, stdio: ['ignore', 'pipe', 'pipe'] },
)
const closed = once(service, 'close')
let log = ''
for (const stream of [service.stdout, service.stderr])
  stream.on('data', (data) => {
    log = (log + data).slice(-2000)
  })
try {
  let ready = false
  for (let i = 0; i < 200 && service.exitCode === null; i++) {
    try {
      const res = await fetch(local + '/ping', { signal: AbortSignal.timeout(1000) })
      if ((await res.text()).trim() === 'Ok.') {
        ready = true
        break
      }
    } catch {}
    await wait(250)
  }
  assert.ok(ready, 'ClickHouse startup failed. ' + log)
  const check = spawn(
    process.execPath,
    [fileURLToPath(new URL('clickhouse.mjs', import.meta.url)), resolve(binary), local],
    { stdio: 'inherit', timeout: 150000 },
  )
  assert.equal((await once(check, 'close'))[0], 0)
} finally {
  if (wsl) execFileSync('wsl.exe', ['--terminate', program])
  else service.kill()
  const timer = setTimeout(() => service.kill('SIGKILL'), 8000)
  await closed
  clearTimeout(timer)
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 })
}
