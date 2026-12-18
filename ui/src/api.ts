import { useEffect, useState } from 'react'

export type Entry = {
  key: string
  path: string
  file: string
  taxonomy: Record<string, unknown>
  lifecycle: { status?: string; replacedBy?: string; reason?: string }
  aliases: string[]
  targets: string[]
}
export type Dictionary = { name: string; type: string; count: number }
export type Problem = { file: string; path: string; rule?: string }
export type Plan = {
  coverageEnabled?: boolean
  generation: number
  info: { title: string; description?: string; version: string }
  opentp: string
  cli: string
  taxonomy: { name: string; title: string }[]
  events: Entry[]
  targets: string[]
  dictionaries: Dictionary[]
  warnings: Problem[]
}
export type Origin = { file: string; segments: string[] }
export type Field = {
  name: string
  type: string
  title: string | null
  description: string | null
  required: boolean
  protected: boolean
  layers: string[]
  origins: Record<string, Origin>
  constraints: Record<string, unknown>
  example: unknown
  dictionary: string | null
}
export type Version = {
  id: string | null
  aliases: string[]
  changes: unknown
  current: boolean
  deprecated: boolean
  fields: Field[]
  example: string
  withheld: boolean
}
export type Language = 'ts' | 'kotlin' | 'swift'
export type Snippet = {
  generation: number
  key: string
  target: string
  version: string | null
  language: Language
  preferred: boolean
  run?: number
  runs: number[]
} & (
  | { status: 'ready'; code: string; imports: string[] }
  | { status: 'noSafeExample'; fields: string[] }
  | {
      status: 'chooseRun' | 'unsupportedBinding' | 'invalidSymbols' | 'protectedInput' | 'tooLarge'
    }
)
export type Detail = Entry & { payload: { target: string; versions: Version[] }[] }
export type DictionaryDetail = Dictionary & { values: unknown[]; source: Origin }
export type SearchResults = { keys: string[]; dictionaries: string[] }
export type Relation = {
  target: string
  versions: (string | null)[]
  current: boolean[]
  deprecated: boolean[]
  kind: string
  broader: string | null
  historicalOnly: boolean
  constraints: { name: string; shared?: unknown[]; redacted: boolean }[]
  replayable: boolean
  exampleText?: string
  redacted: boolean
  recognitionOnly: boolean
  validation?: string[]
  missingRequired?: string[][]
  truncated?: boolean
  advice: string
}
export type Overlaps = {
  pairs: { keys: string[]; files: string[]; suppressedBy: string[]; relations: Relation[] }[]
}
type Issue = { segments: (string | number)[]; code?: string; id?: string }
type Row = {
  key: string
  version: string | null
  deprecated: boolean
  current: boolean
  validation: string
  issues: Issue[]
  skippedChecks: Issue[]
  extraCount: number
  unconstrained: boolean
  truncated?: boolean
}
export type Report = {
  generation: number
  target: string
  outcome: string
  recognizedKeys: number
  validKeys: number
  historicalOnly: boolean
  hint?: string
  matches: Row[]
}
export type Trial = { target: string; raw: string; generation: number }

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
    public issues: Problem[] = [],
  ) {
    super(message)
  }
}
export async function request<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, { cache: 'no-store', credentials: 'omit', ...init })
  const value = await response.json()
  if (!response.ok) throw new ApiError(response.status, value.error, value.issues)
  return value
}
export function endpoint(name: string, generation: number, args: Record<string, string> = {}) {
  return `/api/${name}?${new URLSearchParams({ generation: String(generation), ...args })}`
}
export function useRemote<T>(url: string | null, wait = 0) {
  type Result = { url: string; data?: T; error?: string }
  const [result, setResult] = useState<Result>()
  useEffect(() => {
    if (!url) return
    const controller = new AbortController()
    const timer = setTimeout(async () => {
      try {
        const data = await request<T>(url, { signal: controller.signal })
        if (!controller.signal.aborted) setResult({ url, data })
      } catch (e) {
        if (!controller.signal.aborted)
          setResult({ url, error: e instanceof ApiError ? e.message : 'Local server unavailable' })
      }
    }, wait)
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [url, wait])
  return url === result?.url ? result : undefined
}

export function usePlan() {
  const [state, set] = useState<{ plan?: Plan; error?: ApiError }>({})
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>
    let generation: number | undefined
    const controller = new AbortController()
    async function poll() {
      try {
        const init = { signal: controller.signal }
        const status = await request<{ generation: number }>('/api/status', init)
        if (generation !== status.generation) {
          const plan = await request<Plan>('/api/plan', init)
          generation = plan.generation
          if (!controller.signal.aborted) set({ plan })
        }
      } catch (err) {
        generation = undefined
        if (!controller.signal.aborted) {
          set({
            error:
              err instanceof ApiError
                ? err
                : new ApiError(0, 'Connection lost. Waiting for the local server.'),
          })
        }
      } finally {
        if (!controller.signal.aborted) timer = setTimeout(poll, 1200)
      }
    }
    void poll()
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [])
  return state
}

export function eventLink(key: string, target?: string, version?: string | null, field?: string) {
  const params = new URLSearchParams({ event: key })
  if (target) params.set('target', target)
  if (version != null) params.set('version', version)
  if (field) params.set('field', field)
  return '#' + params.toString()
}
export function dictionaryLink(name: string) {
  return '#' + new URLSearchParams({ dictionary: name }).toString()
}
export function label(value: unknown): string {
  return typeof value === 'string' ? value : (JSON.stringify(value) ?? '')
}
export function groupName(entry: Entry) {
  return entry.path.split('/').slice(0, -1).join('/') || 'Ungrouped'
}
export function useHash() {
  const [hash, set] = useState(location.hash)
  useEffect(() => {
    const changed = () => set(location.hash)
    window.addEventListener('hashchange', changed)
    return () => window.removeEventListener('hashchange', changed)
  }, [])
  return new URLSearchParams(hash.slice(1))
}
