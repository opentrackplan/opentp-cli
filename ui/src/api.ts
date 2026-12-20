import { createContext, useContext, useEffect, useState } from 'react'
import type { Summary, Page } from './coverageData'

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
export type TypeSummary = {
  id: string
  title: string
  kind: string
  parent?: string
  memberCount: number
  useCount: number
}
export type TypeUse = Origin & { key?: string; typeId?: string; inherited: boolean }
export type TypeShape = {
  type: string
  typeId?: string
  title?: string
  description?: string
  required?: boolean
  items?: TypeShape
  [key: string]: unknown
}
export type TypeMember = { name: string; effective: TypeShape; declaration?: TypeShape; inherited?: boolean }
export type TypeDetail = TypeSummary & {
  file: string
  declaration: TypeShape
  effective: TypeShape
  count: number
  nextCursor?: string
  memberKind?: 'enum' | 'properties' | 'fragments'
  members?: (TypeMember | number | string | boolean)[]
  uses?: TypeUse[]
}
export type Problem = { file: string; path: string; rule?: string }
export type Plan = {
  coverageEnabled?: boolean
  generation: number
  info: { title: string; description?: string; version: string }
  opentp: string
  cli: string
  taxonomy: { name: string; title: string; typeId?: string }[]
  events: Entry[]
  targets: string[]
  dictionaries: Dictionary[]
  types?: TypeSummary[]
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
  typeId?: string | null
  nested?: (Omit<Field, 'layers' | 'nested'> & { path: string[] })[]
  omitted?: number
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
export type SearchResults = { keys: string[]; dictionaries: string[]; types?: string[] }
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
type Issue = {
  segments: (string | number)[]
  code?: string
  id?: string
  fragment?: string
  source?: Origin
  useSource?: Origin
}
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
export type Resources = {
  type: TypeDetail
  event: Detail
  dictionary: DictionaryDetail
  overlap: Overlaps
  search: SearchResults
  snippet: Snippet
  coverage: Summary
  'coverage/events': Page
}
type State = { plan?: Plan; error?: ApiError }
export type Params = Record<string, string>
export type ReferenceSource = {
  read<K extends keyof Resources>(
    name: K,
    generation: number,
    params: Params,
    signal: AbortSignal,
  ): Promise<Resources[K]>
  match(
    generation: number,
    target: string,
    currentOnly: boolean,
    raw: string,
    signal: AbortSignal,
  ): Promise<Report>
} & (
  | { kind: 'live'; watch(set: (state: State) => void): () => void }
  | { kind: 'snapshot'; plan: Plan; label: string }
)

export const ReferenceContext = createContext<ReferenceSource | null>(null)
export function useSource() {
  const source = useContext(ReferenceContext)
  if (!source) throw new Error('Provide a reference source')
  return source
}

export function useRemote<K extends keyof Resources>(
  name: K,
  generation: number,
  params: Params | null,
  wait = 0,
) {
  const source = useSource()
  const key = params && JSON.stringify(params)
  type Result = {
    key: string
    source: ReferenceSource
    generation: number
    data?: Resources[K]
    error?: string
  }
  const [result, setResult] = useState<Result>()
  useEffect(() => {
    if (!key) return
    const controller = new AbortController()
    const { signal } = controller
    const timer = setTimeout(async () => {
      try {
        const data = await source.read(name, generation, JSON.parse(key), signal)
        if (!signal.aborted) setResult({ key, generation, source, data })
      } catch (e) {
        if (!signal.aborted)
          setResult({
            key,
            generation,
            source,
            error: e instanceof ApiError ? e.message : 'Reference unavailable',
          })
      }
    }, wait)
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [source, name, key, generation, wait])
  return result?.key === key && result.generation === generation && result.source === source
    ? result
    : undefined
}

export function usePlan(): State {
  const source = useSource()
  const [state, set] = useState<State>({})
  useEffect(() => {
    if (source.kind === 'live') return source.watch(set)
  }, [source])
  return source.kind === 'snapshot' ? { plan: source.plan } : state
}

export function eventLink(
  key: string,
  target?: string,
  version?: string | null,
  field?: string,
  segments?: (string | number)[],
) {
  const params = new URLSearchParams({ event: key })
  if (target) params.set('target', target)
  if (version != null) params.set('version', version)
  if (field) params.set('field', field)
  if (segments && segments.length > 1)
    params.set(
      'member',
      String(segments[0]) +
        segments
          .slice(1)
          .map((s) =>
            typeof s === 'number'
              ? '[]'
              : /^[a-zA-Z_$][\w$]*$/.test(s)
                ? '.' + s
                : '[' + JSON.stringify(s) + ']',
          )
          .join(''),
    )
  return '#' + params.toString()
}
export function dictionaryLink(name: string) {
  return '#' + new URLSearchParams({ dictionary: name }).toString()
}
export function typeLink(id: string) {
  return '#' + new URLSearchParams({ type: id }).toString()
}
export function issuePath(parts: (string | number)[]) {
  return parts
    .map((value, i) =>
      typeof value === 'number'
        ? '[' + value + ']'
        : /^[a-zA-Z_$][\w$]*$/.test(value)
          ? (i ? '.' : '') + value
          : '[' + JSON.stringify(value) + ']',
    )
    .join('')
}
export function memberPath(segments: string[]) {
  let path = ''
  for (let i = 0; i < segments.length; i++) {
    const part = segments[i]
    if (part === 'items') path += '[]'
    else if (part === 'properties' || part === 'fragments') {
      const name = segments[++i]
      path +=
        (part === 'fragments' ? ' · ' : '') +
        (/^[a-zA-Z_$][\w$]*$/.test(name)
          ? (part === 'properties' ? '.' : '') + name
          : '[' + JSON.stringify(name) + ']')
    }
  }
  return path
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
