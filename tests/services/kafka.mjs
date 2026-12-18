// Start the same Apache Kafka distribution on each native runner. The CLI
// under test has an empty PATH. Java belongs to the test broker only.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { once } from 'node:events'
import { createServer, createConnection } from 'node:net'
import { get } from 'node:http'
import { readFileSync, writeFileSync } from 'node:fs'
import { join, resolve, delimiter } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { serve } from '../compat/service.mjs'
import {
  binary,
  settings,
  profiles as connectionsFile,
  root,
  fixture,
  port,
  certificate,
  cert,
  secret,
  clean,
  configure,
  run,
  command,
  parity,
  dispose,
  expected,
} from './util.mjs'

const libs = join(resolve(process.argv[3]), '*')
const [plain, control, tls, sasl, local, relayPort] = await Promise.all(
  Array.from({ length: 6 }, () => port()),
)
const host = '127.0.0.1'
const address = (p) => host + ':' + p
// Only the live reader uses this loopback path. Drop its open sockets once,
// leaving the broker, the producer and every group untouched.
const readers = new Set()
let accepted = 0
const relay = createServer((client) => {
  const upstream = createConnection({ host, port: local })
  accepted++
  readers.add(client)
  client.on('close', () => {
    readers.delete(client)
    upstream.destroy()
  })
  upstream.on('close', () => client.destroy())
  client.on('error', () => client.destroy())
  upstream.on('error', () => upstream.destroy())
  client.pipe(upstream).pipe(client)
})

const java = ['-Xms96m', '-Xmx512m', '-Djava.awt.headless=true', '-cp', libs + delimiter + root]
const writerSource = fileURLToPath(new URL('KafkaFixture.java', import.meta.url))
const serverConfig = join(root, 'server.properties')
const file = (name) => join(root, name).replaceAll('\\', '/')
const brokerLog = []
let broker, writer, lines, writerDone, brokerDone
const timeout = (ms) => AbortSignal.timeout(ms)
async function stop(proc, done) {
  if (proc && proc.exitCode === null && proc.signalCode === null) {
    proc.kill()
    const timer = setTimeout(() => proc.kill('SIGKILL'), 6000)
    await done
    clearTimeout(timer)
  }
}
function capture(data) {
  brokerLog.push(data.toString().replaceAll(secret, '[redacted]'))
  if (brokerLog.length > 20) brokerLog.shift()
}
async function controlWriter(command) {
  if (command !== 'ready') writer.stdin.write(command + '\n')
  for (;;) {
    const guard = timeout(65000)
    const result = await Promise.race([
      lines.next(),
      once(guard, 'abort').then(() => {
        throw Error('Broker fixture timed out')
      }),
    ])
    if (result.done) throw new Error('Fixture stopped before ' + command)
    if (result.value === 'FIXTURE ' + command) return
    capture(result.value)
  }
}

function prepare() {
  certificate()
  execFileSync(
    'openssl',
    [
      'pkcs12',
      '-export',
      '-in',
      'server.pem',
      '-inkey',
      'server.key',
      '-certfile',
      'ca.pem',
      '-out',
      'server.p12',
      '-passout',
      'pass:disposable',
    ],
    { cwd: root, stdio: 'pipe' },
  )
  execFileSync('javac', ['-proc:none', '-cp', libs, '-d', root, writerSource], { cwd: root, timeout: 60000 })
}

async function start(directory = 'logs') {
  const listeners = [
    ['PLAINTEXT', plain],
    ['SSL', tls],
    ['SASL_SSL', sasl],
  ]
    .map(([protocol, p]) => protocol + '://' + address(p))
    .join(',')
  writeFileSync(
    serverConfig,
    [
      'process.roles=broker,controller',
      'node.id=1',
      'controller.listener.names=CONTROLLER',
      'controller.quorum.bootstrap.servers=' + address(control),
      'listener.security.protocol.map=CONTROLLER:PLAINTEXT,PLAINTEXT:PLAINTEXT,SSL:SSL,SASL_SSL:SASL_SSL,LIVE:PLAINTEXT',
      'listeners=' + listeners + ',CONTROLLER://' + address(control) + ',LIVE://' + address(local),
      'advertised.listeners=' + listeners + ',LIVE://' + address(relayPort),
      'inter.broker.listener.name=PLAINTEXT',
      'log.dirs=' + file(directory),
      'offsets.topic.num.partitions=1',
      'offsets.topic.replication.factor=1',
      'group.initial.rebalance.delay.ms=0',
      'transaction.state.log.replication.factor=1',
      'transaction.state.log.min.isr=1',
      'transaction.state.log.num.partitions=1',
      'auto.create.topics.enable=false',
      // Only this disposable broker listens on loopback. Its controller and
      // fixture writer use the local listener. SCRAM readers need topic ACLs.
      'authorizer.class.name=org.apache.kafka.metadata.authorizer.StandardAuthorizer',
      'super.users=User:ANONYMOUS',
      'log.retention.bytes=64000000',
      'log.segment.bytes=8388608',
      'ssl.keystore.type=PKCS12',
      'ssl.keystore.location=' + file('server.p12'),
      'ssl.keystore.password=disposable',
      'ssl.key.password=disposable',
      'ssl.client.auth=none',
      'sasl.enabled.mechanisms=SCRAM-SHA-256,SCRAM-SHA-512',
      ...[256, 512].map(
        (bits) =>
          'listener.name.sasl_ssl.scram-sha-' +
          bits +
          '.sasl.jaas.config=org.apache.kafka.common.security.scram.ScramLoginModule required;',
      ),
    ].join('\n'),
  )
  const scram = [256, 512].flatMap((bits) => [
    '--add-scram',
    `SCRAM-SHA-${bits}=[name=tester,password=${secret}]`,
  ])
  try {
    execFileSync(
      'java',
      [
        ...java,
        'kafka.tools.StorageTool',
        'format',
        '--standalone',
        '--config',
        serverConfig,
        '--cluster-id',
        'OPENTPtest0150NativeAA',
        ...scram,
      ],
      { cwd: root, timeout: 60000, stdio: 'pipe' },
    )
  } catch (e) {
    throw Error('Cannot initialize broker ' + String(e.stderr).replaceAll(secret, '[redacted]').slice(-500))
  }
  broker = spawn('java', [...java, 'kafka.Kafka', serverConfig], {
    cwd: root,
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  brokerDone = once(broker, 'close')
  broker.stderr.on('data', capture)
  broker.stdout.on('data', capture)
  writer = spawn('java', [...java, 'KafkaFixture', address(plain), join(fixture, 'silver.jsonl')], {
    cwd: root,
    stdio: ['pipe', 'pipe', 'pipe'],
  })
  writerDone = once(writer, 'close')
  writer.stderr.on('data', capture)
  lines = createInterface({ input: writer.stdout })[Symbol.asyncIterator]()
  await controlWriter('ready')
}

const topics = ['events', 'transactions', 'time', 'bytes', 'tail', 'recovery', 'compressed', 'missing']
function profiles() {
  const sources = {},
    connections = {}
  const add = (name, topic, p, security, options = {}) => {
    const alias = 'local_' + name
    sources[name] = { type: 'kafka', topic: 'silver.' + topic, connection: alias }
    connections[alias] = {
      type: 'kafka',
      brokers: [address(p)],
      topics: ['silver.' + topic],
      security,
      ...options,
    }
  }
  for (const name of topics) add(name, name, plain, 'plaintext')
  add('reconnect', 'tail', relayPort, 'plaintext')
  add('trusted', 'events', tls, 'tls', { caFile: cert })
  add('untrusted', 'events', tls, 'tls')
  add('wronghost', 'events', tls, 'tls', { caFile: cert, brokers: ['localhost:' + tls] })
  for (const bits of [256, 512])
    add('scram' + bits, 'events', sasl, 'sasl_tls', {
      caFile: cert,
      mechanism: 'scram_sha_' + bits,
      usernameEnv: 'READER_USER',
      passwordEnv: 'READER_TOKEN',
    })
  add('denied', 'bytes', sasl, 'sasl_tls', {
    caFile: cert,
    mechanism: 'scram_sha_512',
    usernameEnv: 'READER_USER',
    passwordEnv: 'READER_TOKEN',
  })
  configure(sources, connections)
}
const scan = (name, ...args) => ['--source', name, '--from', 'earliest', ...args]
async function finite() {
  const tx = await run(scan('transactions'))
  assert.equal(tx.result.traffic.records, 1, 'Respect the open transaction boundary')
  assert.equal(tx.result.traffic.matchedCurrent, 1)
  await controlWriter('abort')
  const after = await run(scan('transactions'))
  assert.equal(after.result.traffic.records, 2, 'Skip aborted records and control batches')
  assert.equal(after.result.traffic.matchedCurrent, 2)
  assert.ok(Number(after.result.source.partitions[0].end) > 2)
  await controlWriter('compressed')
  const packed = await run(scan('compressed', '--partitions', '0', '--workers', '4'))
  assert.equal(packed.result.source.workers, 4)
  assert.equal(packed.result.traffic.matchedCurrent, 160)
  const guard = join(root, 'compressed.json')
  const overflow = await run(scan('compressed', '--partitions', '1', '--checkpoint', guard), 2)
  assert.match(overflow.err, /32 MiB decompression limit/)
  assert.equal(overflow.result, undefined)
  const saved = JSON.parse(clean(readFileSync(guard)))
  assert.equal(saved.payload.cut.partitions[1].next, 0)
  console.log('20 MiB batch accepted and 36 MiB batch rejected without advancing')
  const timed = await run(['--source', 'time', '--since', '1h'])
  assert.equal(timed.result.traffic.records, 2)
  assert.equal(timed.result.diagnostics.filteredByTime, 2)
  const malformed = await run(scan('bytes'))
  assert.equal(malformed.result.traffic.records, 5)
  assert.deepEqual(malformed.result.diagnostics.reasons, { tombstone: 1, invalidJson: 2, oversize: 1 })
  console.log(
    'Read committed transactions, gaps, non-monotone timestamps, tombstones and compressed bytes passed',
  )
  for (const [source, workers] of [
    ['events', 1],
    ['trusted', 2],
    ['scram256', 4],
    ['scram512', 4],
  ]) {
    const { result } = await run(scan(source, '--workers', String(workers)))
    parity(result)
    assert.equal(result.run.complete, true)
    assert.equal(result.source.partitions.length, 4)
    for (const p of result.source.partitions) assert.equal(p.next, p.end)
    console.log(source, 'verified', workers, 'workers')
  }
  for (const source of ['untrusted', 'wronghost', 'missing']) await run(scan(source), 2)
  for (const args of [scan('denied'), ['--source', 'denied', '--follow']]) {
    const denied = await run(args, 2)
    assert.match(denied.err, /Kafka access denied/)
    assert.equal(denied.result, undefined)
  }
  console.log('The authenticated metadata-only reader was denied access to message values')
  await run(scan('scram256'), 2, { READER_TOKEN: 'wrong' })
  await run(scan('scram512'), 2, { READER_TOKEN: '' })
  const explicit = await run([
    '--source',
    'events',
    '--partitions',
    '0,3',
    '--from',
    '0=1,3=0',
    '--until',
    '0=3,3=0',
  ])
  assert.equal(explicit.result.traffic.records, 2)
  assert.equal(explicit.result.source.partitions[0].next, '3')
  await run(['--source', 'events', '--partitions', '0', '--from', '0=0', '--until', '0=1234'], 2)
}

async function revokeRead() {
  const child = command(['--source', 'scram512', '--follow', '--from', 'latest'])
  const finish = once(child, 'close')
  const timer = setTimeout(() => child.kill('SIGKILL'), 40000)
  let stderr = ''
  child.stderr.on('data', (data) => (stderr += data))
  const reports = []
  try {
    for await (const line of createInterface({ input: child.stdout })) {
      reports.push(JSON.parse(clean(line)))
      if (reports.length === 1) {
        assert.equal(reports[0].run.state, 'running')
        await controlWriter('revoke')
      }
    }
    const [exit] = await finish
    assert.equal(exit, 2, clean(stderr))
    assert.match(clean(stderr), /Kafka access denied/)
    assert.equal(reports.at(-1).run.state, 'failed')
    assert.equal(reports.at(-1).run.complete, false)
    assert.ok(reports.every((r) => r.traffic.records === 0))
    console.log('Revoking read access on an idle subscription stopped the reader explicitly')
  } finally {
    clearTimeout(timer)
    await stop(child, finish)
  }
}

async function resume() {
  const cp = join(root, 'session.json')
  const checkpoints = ['--checkpoint', cp]
  const first = await run(scan('events', ...checkpoints, '--limit', '8'))
  assert.equal(first.result.traffic.records, 8)
  const saved = clean(readFileSync(cp))
  await run(scan('events', ...checkpoints), 2)
  await run(['--source', 'events', ...checkpoints, '--target', 'web'], 2)
  await run(['--source', 'events', ...checkpoints, '--follow'], 2)
  assert.equal(clean(readFileSync(cp)), saved)
  for (let i = 0; i < 2; i++) {
    const resumed = await run(['--source', 'events', ...checkpoints])
    parity(resumed.result)
    assert.equal(resumed.result.source.resumed, true)
  }
  const partial = join(root, 'expired.json')
  await run(scan('events', '--partitions', '0', '--checkpoint', partial, '--limit', '1'))
  await controlWriter('trim')
  await run(['--source', 'events', '--partitions', '0', '--checkpoint', partial], 2)
  const trimmed = await run(scan('events', '--partitions', '0'))
  assert.equal(trimmed.result.source.partitions[0].start, '2')
  assert.equal(trimmed.result.traffic.records, 4)
  console.log('Finite bounds, checkpoint reuse, changed scope and expired offsets passed')
}

async function follow() {
  const checkpoint = join(root, 'tail.json')
  const live = ['--source', 'reconnect', '--follow', '--window', '1m', '--checkpoint', checkpoint]
  const child = command([...live, '--limit', '16'])
  const finish = once(child, 'close')
  const guard = setTimeout(() => child.kill('SIGKILL'), 30000)
  let stderr = ''
  child.stderr.on('data', (data) => (stderr += data))
  let priorConnections
  const reports = []
  try {
    for await (const line of createInterface({ input: child.stdout })) {
      reports.push(JSON.parse(clean(line)))
      if (reports.length === 1) {
        assert.equal(reports[0].traffic.records, 0)
        clean(readFileSync(checkpoint))
        assert.ok(readers.size > 0)
        priorConnections = accepted
        for (const socket of readers) socket.destroy()
        await controlWriter('append')
      }
    }
    const [exit] = await finish
    assert.equal(exit, 0, clean(stderr))
    assert.ok(accepted > priorConnections, 'The reader did not reconnect')
    parity(reports.at(-1))
    assert.equal(reports.at(-1).run.state, 'sample')
    assert.ok(reports.at(-1).window.warmingUp)
  } finally {
    clearTimeout(guard)
    await stop(child, finish)
  }
  if (process.platform !== 'win32') {
    const idle = command(live)
    const end = once(idle, 'close')
    const timer = setTimeout(() => idle.kill('SIGKILL'), 20000)
    const records = []
    try {
      for await (const line of createInterface({ input: idle.stdout })) {
        records.push(JSON.parse(clean(line)))
        if (records.length === 1) idle.kill('SIGINT')
      }
      assert.equal((await end)[0], 130)
      assert.equal(records.at(-1).run.stopReason, 'interrupted')
      assert.equal(records.at(-1).traffic.records, 16)
    } finally {
      clearTimeout(timer)
      await stop(idle, end)
    }
  }
  await controlWriter('extend')
  await run(live, 2)
  console.log('Live tail, final snapshot, window and changed partition set passed')
}

async function liveUi() {
  const server = await serve(binary, join(fixture, 'plan'), [
    '--cli-config',
    settings,
    '--connections',
    connectionsFile,
    '--coverage',
    'tail',
    '--window',
    '1m',
  ])
  try {
    // The local HTTP server closes every connection. Do not reuse stale
    // sockets or make a five-second transport deadline coincide with a
    // five-second publication tick. Keep a separate bound on the whole wait.
    const read = async (path = 'coverage', status = 200) => {
      const url = server.address + '/api/' + path
      const endpoint = path.split('?')[0]
      const response = await new Promise((ok, fail) => {
        const req = get(url, { agent: false, signal: timeout(15000) }, ok)
        req.on('error', (err) => fail(Error('Live ' + endpoint + ' request failed: ' + err.code)))
      })
      const chunks = []
      for await (const chunk of response) chunks.push(chunk)
      const text = clean(Buffer.concat(chunks))
      assert.ok(response.complete, 'Incomplete live response for ' + endpoint)
      assert.equal(response.statusCode, status, endpoint + ' status')
      assert.ok(!text.includes(root) && !text.includes('silver.tail') && !text.includes(address(plain)))
      return JSON.parse(text)
    }
    const until = async (n) => {
      const start = performance.now()
      let last
      do {
        last = await read()
        assert.notEqual(last.status, 'failed', last.message)
        assert.notEqual(last.status, 'stale')
        if (last.status === 'running' && last.traffic.records === n) return last
        await wait(300)
      } while (performance.now() - start < 30000)
      throw Error(`Live coverage expected ${n} records, got ${last.traffic?.records} (${last.status})`)
    }
    const initial = await until(0)
    console.log('Live HTTP reader published its initial cut')
    const { generation } = await read('plan')
    const stale = `coverage/events?generation=${generation}&sequence=${initial.run.sequence}`
    await controlWriter('append')
    const updated = await until(16)
    console.log('Live HTTP reader observed all 16 appended records')
    assert.equal(updated.run.startedAt, initial.run.startedAt)
    assert.deepEqual(updated.traffic, expected.traffic)
    assert.equal(updated.source.partitions, undefined)
    assert.ok(updated.run.sequence > initial.run.sequence)
    const [a, b] = await Promise.all([read(), read()])
    assert.equal(a.run.startedAt, b.run.startedAt)
    assert.deepEqual(a.coverage, b.coverage)
    await read(stale, 409)
    const events = await read(
      `coverage/events?generation=${generation}&sequence=${b.run.sequence}&scope=window`,
    )
    assert.ok(events.events.length > 0)
    console.log('Concurrent live UI clients share a generation and reject stale pages')
  } finally {
    clean(await server.stop())
  }
}

async function crash() {
  const cp = join(root, 'crash.json')
  const args = ['--source', 'recovery', '--checkpoint', cp]
  const child = command([...args, '--from', 'earliest'])
  const done = once(child, 'close')
  const timer = setTimeout(() => child.kill('SIGKILL'), 20000)
  try {
    for (let i = 0; i < 2000; i++) {
      try {
        clean(readFileSync(cp))
        break
      } catch (e) {
        if (e.code !== 'ENOENT') throw e
      }
      await wait(2)
    }
    child.kill('SIGKILL')
    await done
  } finally {
    clearTimeout(timer)
    await stop(child, done)
  }
  const sample = await run([...args, '--limit', '129'])
  assert.equal(sample.result.traffic.records, 129)
  const final = await run(args)
  for (const [k, value] of Object.entries(expected.traffic))
    assert.equal(final.result.traffic[k], value * 1000, k)
  assert.equal(
    final.result.source.partitions.every((p) => p.next === p.end),
    true,
  )
  await controlWriter('verify')
  console.log('Killed reader, exact recovery, unchanged group and no topic creation passed')

  // Kafka 4.1 on Windows cannot reliably rename the open replica files
  // during topic deletion. Format a new store with the same cluster ID,
  // endpoint, name and partitions. The broker will assign a new topic ID.
  if (process.platform === 'win32' || process.env.OPENTP_TEST_RESTART) {
    await controlWriter('quit')
    await writerDone
    await stop(broker, brokerDone)
    await start('replacement')
    await controlWriter('abort')
  } else {
    await controlWriter('replace')
  }
  const rejected = await run(args, 2)
  assert.match(rejected.err, /checkpoint belongs to a different plan, source/)
  // A dead broker must never satisfy the identity test.
  const current = await run(scan('recovery', '--limit', '1'))
  assert.equal(current.result.traffic.records, 1)
  console.log('Topic replacement rejected against a healthy broker')
}

try {
  relay.listen(relayPort, host)
  await once(relay, 'listening')
  prepare()
  await start()
  profiles()
  await finite()
  await revokeRead()
  await resume()
  await follow()
  await liveUi()
  await crash()
  await controlWriter('verify')
  await controlWriter('quit')
  console.log('No group changes and no automatic topic creation')
} catch (e) {
  console.error(brokerLog.join('').slice(-1800))
  if (process.env.GITHUB_ACTIONS) {
    const where = e.stack?.split('\n').find((line) => line.includes('kafka.mjs:')) ?? ''
    const hint = String(e.message).replaceAll(secret, '[redacted]').split('\n')[0].slice(0, 160)
    console.error('::error title=Kafka integration::' + hint + ' ' + where.trim())
  }
  throw e
} finally {
  await stop(writer, writerDone)
  await stop(broker, brokerDone)
  for (const socket of readers) socket.destroy()
  relay.close()
  dispose()
}
