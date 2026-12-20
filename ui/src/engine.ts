// Typed bridge shared by consumers of the portable library. Keep input raw
// until it reaches Rust so duplicate keys and large numbers remain observable.
import type { Report, SearchResults } from './api'

type Exports = {
  memory: WebAssembly.Memory
  reserve: (kind: number, length: number) => number
  respond: (target: number, current: number) => number
  reply_len: () => number
}
export type Engine = {
  load: (bytes: Uint8Array, version: string) => string[]
  search: (query: string) => SearchResults
  match: (target: string, currentOnly: boolean, text: string) => Report
}
const decoder = new TextDecoder('utf-8', { fatal: true })
const encoder = new TextEncoder()
function raw(text: string, limit: number, label: string) {
  if (text.length > limit) throw new Error(label)
  if (/[\uD800-\uDFFF]/u.test(text)) throw new Error('Invalid Unicode input')
  const bytes = encoder.encode(text)
  if (bytes.length > limit) throw new Error(label)
  return bytes
}
function strings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((item) => typeof item === 'string')
}
export async function engine(module: WebAssembly.Module): Promise<Engine> {
  const names = WebAssembly.Module.exports(module)
    .map(({ name }) => name)
    .sort()
  if (WebAssembly.Module.imports(module).length || names.join() !== 'memory,reply_len,reserve,respond')
    throw new Error('Unsupported reference engine')
  const instance = await WebAssembly.instantiate(module, {})
  const ex = instance.exports as unknown as Exports
  let targets: string[] | undefined
  function exchange(kind: number, bytes: Uint8Array, target = 0, current = false) {
    const ptr = ex.reserve(kind, bytes.length)
    if (ptr <= 0 || ptr + bytes.length > ex.memory.buffer.byteLength) throw new Error('Invalid engine input')
    new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes)
    const offset = ex.respond(target, current ? 1 : 0)
    const len = ex.reply_len()
    if (offset <= 0 || len <= 0 || len > 524288 || offset + len > ex.memory.buffer.byteLength)
      throw new Error('Invalid engine response')
    const result = JSON.parse(decoder.decode(new Uint8Array(ex.memory.buffer, offset, len)))
    if (!result || typeof result !== 'object') throw new Error('Invalid engine response')
    if (typeof result.error === 'string') throw new Error(result.error)
    return result
  }
  return {
    load(bytes, version) {
      targets = undefined
      const result = exchange(0, bytes)
      if (result.cli !== version || result.format !== 2 || !strings(result.targets) || !result.targets.length)
        throw new Error('Reference version mismatch')
      targets = result.targets
      return [...result.targets]
    },
    search(query) {
      if (!targets) throw new Error('Reference unavailable')
      const result = exchange(1, raw(query, 1024, 'Invalid search query'))
      if (
        !strings(result.keys) ||
        !strings(result.dictionaries) ||
        (result.types !== undefined && !strings(result.types))
      )
        throw new Error('Invalid search response')
      return result
    },
    match(target, current, text) {
      if (!targets) throw new Error('Reference unavailable')
      const index = targets.indexOf(target)
      if (index < 0) throw new Error('Unknown target')
      const report = exchange(2, raw(text, 65536, 'Reference hit exceeds 64 KiB'), index, current)
      if (
        report.target !== target ||
        report.currentOnly !== current ||
        !Array.isArray(report.matches) ||
        !['matched', 'ambiguous', 'invalid', 'unmatched', 'incomplete'].includes(report.outcome)
      )
        throw new Error('Invalid hit response')
      return report
    },
  }
}
