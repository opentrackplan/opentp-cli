// Make a fresh, disposable two-version plan and 10,000 logical hits.
// The same byte frames feed the file, stdin, ClickHouse and Kafka runs.
import { mkdirSync, writeFileSync, openSync, writeSync, closeSync } from 'node:fs'
import { join } from 'node:path'

const [root, repeats = '1'] = process.argv.slice(2)
if (!root || !/^[1-9]\d*$/.test(repeats)) throw new Error('Expected NEW_DIRECTORY [CYCLES]')
mkdirSync(root)
mkdirSync(join(root, 'events'))
function yaml(file, data) {
  writeFileSync(join(root, file), JSON.stringify({ opentp: '2026-11', ...data }) + '\n')
}
yaml('opentp.yaml', {
  info: { title: 'Synthetic silver stream', version: '1' },
  spec: {
    paths: { events: { root: '/events', template: '{name}.yaml' } },
    events: {
      taxonomy: { name: { type: 'string', title: 'Name' } },
      payload: {
        targets: { all: ['web'] },
        schema: {
          event_name: { type: 'string', required: true },
          amount: { type: 'integer', minimum: 0 },
          session_id: { type: 'string', minLength: 1 },
        },
      },
    },
  },
})
yaml('opentp.cli.yaml', {
  coverage: { sources: { kafka: { type: 'kafka', topic: 'silver.perf', connection: 'test' } } },
})
const fd = openSync(join(root, 'cycle.jsonl'), 'wx')
const frames = []
for (let key = 0; key < 1000; key++) {
  const name = 'event_' + key
  yaml(`events/${name}.yaml`, {
    event: {
      key: name,
      taxonomy: {},
      payload: {
        current: 'v2',
        v1: { schema: { event_name: { value: name }, amount: { required: true } } },
        v2: { $ref: 'v1', schema: { session_id: { required: true } } },
      },
    },
  })
  for (let i = 0; i < 10; i++) {
    const hit = {
      seq: String(10 * key + i).padStart(12, '0'),
      event_name: i === 0 ? 'unknown' : name,
      amount: i === 1 ? -1 : 7,
      session_id: i === 2 ? null : 'session',
    }
    for (let j = 0; j < 40; j++) hit[`field_${j}`] = 'test'.repeat(8)
    const bytes = JSON.stringify(hit)
    frames.push(bytes.padEnd(2048) + '\n')
  }
}
const block = Buffer.from(frames.join(''))
if (block.length !== 2049 * 10_000) throw new Error('Frame size changed')
for (let n = 0; n < Number(repeats); n++) writeSync(fd, block)
closeSync(fd)
