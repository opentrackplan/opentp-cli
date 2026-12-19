import { useEffect, useState } from 'react'
import { ApiError, useSource } from './api'

type Counts = { eligible: number; covered: number }
export type Evidence = {
  key: string
  target: string
  lifecycle: string
  eligible: boolean
  covered: boolean
  recognizedHits: number
  currentHits: number
  historicalOnlyHits: number
  ambiguousHits: number
  incompleteHits: number
  invalidHits: number
  lastSeenAt: string | null
  lastCoveredAt: string | null
  versions: {
    version: string | null
    current: boolean
    deprecated: boolean
    valid: number
    invalid: number
    incomplete: number
    recognized: number
  }[]
}
export type Totals = {
  traffic: {
    records: number
    evaluated: number
    matched: number
    matchedHistoricalOnly: number
    invalid: number
    incomplete: number
    ambiguous: number
    unmatched: number
    malformed: number
    unrouted: number
  }
  coverage: { events: Counts; pairs: Counts; byTarget: (Counts & { target: string; evaluated: number })[] }
  diagnostics: {
    excludedPairs: number
    unseenPairs: number
    unconstrainedHits: number
    detailTruncated: boolean
    omittedPairObservations: number
  }
  observedOverlaps: { target: string; keys: string[]; hits: number }[]
}
export type Summary = Totals & {
  generation: number
  status: string
  message?: string
  plan: { warnings: number; skippedPaths: number }
  source: {
    type: 'jsonl'
    mode: 'follow' | 'finite'
    targets: string[]
    workers: number
    linesRead: number
    lastRecordAt: string | null
    progressAgeMs: number | null
  }
  run: {
    asOf: string
    startedAt: string
    sequence: number
    state: string
    limited: boolean
    noData: boolean
  }
  window?: Totals & { start: string; end: string; warmingUp: boolean; seconds: number }
}

export type Page = { generation: number; sequence: number; total: number; offset: number; events: Evidence[] }
type Result = { query: string; generation: number; summary?: Summary; page?: Page; error?: string }

export function useCoverage(generation: number, params: Record<string, string>) {
  const source = useSource()
  const [view, setView] = useState<Result>()
  const query = JSON.stringify(params)
  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    let timer: ReturnType<typeof setTimeout>
    async function poll(retry = true) {
      let delay = 2500
      try {
        const summary = await source.read('coverage', generation, {}, signal)
        const args = JSON.parse(query) as Record<string, string>
        if (summary.generation !== generation) throw new ApiError(409, 'Plan changed')
        let page: Page | undefined
        if (summary.run) {
          if (args.target && !summary.source.targets.includes(args.target)) {
            page = { generation, sequence: summary.run.sequence, events: [], total: 0, offset: 0 }
          } else {
            page = await source.read(
              'coverage/events',
              generation,
              { ...args, sequence: String(summary.run.sequence) },
              signal,
            )
            if (page.generation !== generation || page.sequence !== summary.run.sequence)
              throw new ApiError(409, 'Report changed')
          }
        }
        if (signal.aborted) return
        setView({ query, generation, summary, page })
        if (summary.status === 'starting') delay = 700
        if (!['starting', 'running', 'delayed'].includes(summary.status)) return
      } catch (e) {
        if (signal.aborted) return
        if (source.kind === 'snapshot') {
          setView({ query, generation, error: 'Coverage report unavailable.' })
          return
        }
        if (e instanceof ApiError && e.status === 409 && retry) {
          timer = setTimeout(() => void poll(false), 80)
          return
        }
        setView({ query, generation, error: 'Waiting for a consistent coverage report. Retrying…' })
      }
      if (source.kind === 'live') timer = setTimeout(() => void poll(), delay)
    }
    timer = setTimeout(() => void poll(), 120)
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [source, generation, query])
  return view?.generation === generation
    ? { ...view, page: view.query === query ? view.page : undefined }
    : undefined
}
