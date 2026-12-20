import { render } from './testSource'
import { screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { Coverage, EventCoverage } from './Coverage'
import { type Plan, ReferenceContext } from './api'
import { liveSource } from './live'
import type { Evidence, Summary } from './coverageData'

const plan = { generation: 4 } as Plan
const never = '2026-01-01T10:20:30Z'
const row: Evidence = {
  key: 'cart::open',
  target: 'web',
  eligible: true,
  covered: false,
  lifecycle: 'active',
  recognizedHits: 2,
  currentHits: 0,
  historicalOnlyHits: 1,
  ambiguousHits: 1,
  invalidHits: 0,
  incompleteHits: 0,
  lastSeenAt: never,
  lastCoveredAt: null,
  versions: [
    { version: 'old', current: false, deprecated: true, valid: 2, recognized: 2, invalid: 0, incomplete: 0 },
    { version: null, current: true, deprecated: false, valid: 1, recognized: 1, invalid: 0, incomplete: 0 },
  ],
}
const totals = {
  coverage: {
    events: { covered: 0, eligible: 1 },
    pairs: { covered: 0, eligible: 1 },
    byTarget: [{ target: 'web', covered: 0, eligible: 1, evaluated: 2 }],
  },
  traffic: {
    records: 2,
    evaluated: 2,
    matched: 1,
    invalid: 0,
    incomplete: 0,
    matchedHistoricalOnly: 1,
    ambiguous: 1,
    malformed: 0,
    unrouted: 0,
    unmatched: 0,
  },
  diagnostics: {
    excludedPairs: 0,
    unseenPairs: 0,
    detailTruncated: true,
    omittedPairObservations: 3,
    unconstrainedHits: 2,
  },
  observedOverlaps: [{ keys: [row.key, 'cart::close'], target: 'web', hits: 1 }],
}
const report: Summary = {
  ...totals,
  generation: 4,
  status: 'complete',
  source: {
    type: 'jsonl',
    mode: 'follow',
    targets: ['web'],
    workers: 4,
    linesRead: 10,
    lastRecordAt: never,
    progressAgeMs: 1200,
  },
  run: { state: 'complete', sequence: 10, startedAt: never, asOf: never, limited: false, noData: false },
  plan: { warnings: 0, skippedPaths: 0 },
  window: {
    ...totals,
    start: never,
    end: never,
    warmingUp: true,
    seconds: 60,
    traffic: {
      ...totals.traffic,
      records: 0,
      evaluated: 0,
      matched: 0,
      ambiguous: 0,
      matchedHistoricalOnly: 0,
    },
  },
}

function respond(summary: object = report, race = false) {
  const calls: URLSearchParams[] = []
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const { pathname, searchParams } = new URL(url, 'http://localhost')
      if (pathname === '/api/coverage') return Response.json({ generation: 4, ...summary })
      calls.push(searchParams)
      if (race && calls.length === 1) return Response.json({ error: 'Changed' }, { status: 409 })
      const offset = Number(searchParams.get('offset'))
      return Response.json({ generation: 4, sequence: 10, total: 31, events: offset ? [] : [row], offset })
    }),
  )
  return calls
}
afterEach(() => vi.unstubAllGlobals())

it('labels metric values and hides wall clock data on a recorded sample', async () => {
  respond()
  const source = {
    kind: 'snapshot' as const,
    label: 'Sample',
    plan,
    read: liveSource.read,
    match: liveSource.match,
  }
  const { container } = render(
    <ReferenceContext.Provider value={source}>
      <Coverage plan={plan} />
    </ReferenceContext.Provider>,
  )
  await screen.findByText('Deployments covered')
  await screen.findByText('Version compatibility')
  expect(container.querySelector('.cv-meta, .cv-evidence')).toBeNull()
  const groups = container.querySelectorAll('.cv-metrics > div')
  expect(groups).toHaveLength(4)
  groups.forEach((g) => expect(Array.from(g.children, (el) => el.tagName)).toEqual(['DT', 'DD', 'DD']))
})

it('retries a stale page, shows live JSONL activity and switches to the processing window', async () => {
  const user = userEvent.setup()
  const calls = respond(report, true)
  render(<Coverage plan={plan} />)
  expect(await screen.findByText('Historical only', { exact: true })).toBeVisible()
  expect(calls).toHaveLength(2)
  expect(calls[0].get('sequence')).toBe('10')
  expect(screen.getByText(/4 workers/)).toBeVisible()
  expect(screen.getByText(/Last record/)).toBeVisible()
  expect(screen.getByText(/Overlap details are truncated/)).toBeVisible()
  expect(screen.getByText(/without identity constraints/)).toBeVisible()
  await user.click(screen.getByRole('button', { name: 'Next deployments' }))
  expect(await screen.findByText('No deployments match these filters.')).toBeVisible()
  expect(calls.at(-1)?.get('offset')).toBe('30')
  await user.click(screen.getByRole('button', { name: 'Rolling window' }))
  expect(await screen.findByText(/Warming up/)).toBeVisible()
  expect(screen.getByText('No records observed in this interval.')).toBeVisible()
  expect(await screen.findByText('Historical only', { exact: true })).toBeVisible()
  expect(calls.at(-1)?.get('scope')).toBe('window')
  expect(calls.at(-1)?.get('offset')).toBe('0')
})

it('links to version compatibility and other keys without showing a stored hit', async () => {
  const user = userEvent.setup()
  const calls = respond()
  render(<EventCoverage event={row.key} target="web" generation={4} />)
  await user.click(await screen.findByText('Historical only'))
  const evidence = within(screen.getByRole('region', { name: 'Observed coverage' }))
  expect(evidence.getByText(/One hit can be compatible/)).toBeVisible()
  expect(evidence.getByRole('link', { name: /cart::close/ })).toHaveAttribute(
    'href',
    '#event=cart%3A%3Aclose&target=web',
  )
  expect(calls[0].get('key')).toBe(row.key)
})

it.each([
  [{ status: 'starting' }, /Waiting for the first/],
  [{ status: 'stale', message: 'Restart serve' }, /Coverage is stale/],
  [{ status: 'failed', message: 'Configuration' }, /Source unavailable/],
  [{ ...report, status: 'failed' }, /Partial report/],
  [{ ...report, status: 'delayed' }, /Updates are delayed/],
  [{ ...report, status: 'interrupted' }, /Reading stopped early/],
  [{ ...report, status: 'sample', run: { ...report.run, limited: true } }, /Sample limit reached/],
] as const)('reports a non-complete session %#', async (summary, pattern) => {
  respond(summary)
  render(<Coverage plan={plan} />)
  expect(await screen.findByText(pattern)).toBeVisible()
})
