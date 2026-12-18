import { useState } from 'react'
import { ArrowUpRight, ChevronDown, ChevronLeft, ChevronRight, Search } from 'lucide-react'
import { eventLink, type Plan } from './api'
import { useCoverage, type Evidence, type Summary, type Totals } from './coverageData'
import './coverage.css'

const count = (n: number) => n.toLocaleString('en-US')
function time(at: string | null) {
  return at ? new Date(at).toISOString().slice(0, 19).replace('T', ' ') + ' UTC' : 'Never'
}
function rate(a: number, b: number) {
  if (!b) return 'n/a'
  if (a !== b && (100 * a) / b >= 99.95) return '>99.9%'
  if (a && (100 * a) / b < 0.05) return '<0.1%'
  return Number(((100 * a) / b).toFixed(1)) + '%'
}
function state(row: Evidence) {
  if (!row.eligible) return 'Excluded'
  if (row.covered) return 'Covered'
  if (!row.recognizedHits) return 'Unseen'
  if (row.historicalOnlyHits) return 'Historical only'
  if (row.ambiguousHits) return 'Ambiguous'
  if (row.invalidHits) return 'Invalid'
  return 'Incomplete'
}
function Mark({ row }: { row: Evidence }) {
  const name = state(row)
  return (
    <span className="cv-mark" data-status={name}>
      {name}
    </span>
  )
}
function EvidenceDetail({ row, totals }: { row: Evidence; totals: Totals }) {
  const overlaps = totals.observedOverlaps.filter((o) => o.target === row.target && o.keys.includes(row.key))
  return (
    <div className="cv-detail">
      <div className="cv-evidence">
        <span>
          Last recognized <b>{time(row.lastSeenAt)}</b>
        </span>
        <span>
          Last covered <b>{time(row.lastCoveredAt)}</b>
        </span>
      </div>
      {!row.eligible && <p>This {row.lifecycle} event is excluded from active coverage.</p>}
      <p>
        {count(row.historicalOnlyHits)} historical only · {count(row.ambiguousHits)} ambiguous ·{' '}
        {count(row.invalidHits)} invalid · {count(row.incompleteHits)} incomplete
      </p>
      <h4>Version compatibility</h4>
      {row.versions.map((v) => (
        <div className="cv-version" key={v.version ?? ''}>
          <a className="text-link" href={eventLink(row.key, row.target, v.version)}>
            {v.version ?? 'Unversioned'} {v.current && ' (current)'} {v.deprecated && ' (deprecated)'}{' '}
            <ArrowUpRight size={13} />
          </a>
          <span>
            {count(v.valid)} valid · {count(v.invalid)} invalid · {count(v.incomplete)} incomplete
          </span>
        </div>
      ))}
      {row.versions.length > 1 && (
        <p className="muted">
          One hit can be compatible with several versions. It counts once toward traffic.
        </p>
      )}
      {overlaps.length > 0 && <h4>Observed with</h4>}
      {overlaps.map((o) => {
        const other = o.keys.find((k) => k !== row.key)!
        return (
          <div className="cv-version" key={other}>
            <a className="text-link" href={eventLink(other, row.target)}>
              {other} <ArrowUpRight size={13} />
            </a>
            <span>
              {count(o.hits)} {o.hits === 1 ? 'hit' : 'hits'}
            </span>
          </div>
        )
      })}
    </div>
  )
}

function Notice({ summary, error }: { summary?: Summary; error?: string }) {
  if (error)
    return (
      <p className="notice" role="status">
        {error}
      </p>
    )
  if (!summary || summary.status === 'starting')
    return (
      <p role="status" className="muted">
        Waiting for the first coverage report…
      </p>
    )
  if (summary.status === 'stale')
    return (
      <p className="notice" role="alert">
        Coverage is stale. {summary.message}
      </p>
    )
  if (summary.status === 'failed')
    return (
      <p className="notice" role="alert">
        {summary.run ? 'Partial report. Reading stopped.' : 'Source unavailable.'} {summary.message}
      </p>
    )
  if (summary.status === 'delayed')
    return (
      <p className="notice" role="status">
        Updates are delayed. Showing the last report received.
      </p>
    )
  if (summary.status === 'interrupted')
    return (
      <p className="notice" role="status">
        Reading stopped early. These counts are partial.
      </p>
    )
  if (summary.run?.limited)
    return (
      <p className="notice" role="status">
        Sample limit reached. The source may contain more records.
      </p>
    )
  return null
}

export function EventCoverage({
  generation,
  event,
  target,
}: {
  generation: number
  event: string
  target: string
}) {
  const view = useCoverage(generation, { key: event, target })
  const row = view?.page?.events[0]
  return (
    <section className="cv-inline" aria-label="Observed coverage">
      <Notice summary={view?.summary} error={view?.error} />
      {row && view?.summary ? (
        <details>
          <summary>
            <ChevronDown size={14} />
            <b>{target}</b>
            <Mark row={row} />
            <span>
              {count(row.currentHits)} current · {count(row.recognizedHits)} recognized
            </span>
          </summary>
          <EvidenceDetail row={row} totals={view.summary} />
        </details>
      ) : (
        view?.page && <p className="muted">This target is outside the observation scope.</p>
      )}
      <a className="text-link" href="#coverage">
        View coverage <ArrowUpRight size={14} />
      </a>
    </section>
  )
}

function Metric({ name, n, d }: { name: string; n: number; d: number }) {
  return (
    <div>
      <dt>{name}</dt>
      <dd>
        <strong>{count(n)}</strong>
        <span> / {count(d)}</span>
      </dd>
      <div className="cv-metric-caption">{rate(n, d)}</div>
    </div>
  )
}
function Traffic({ data }: { data: Totals }) {
  const t = data.traffic
  const values = [
    ['Matched', t.matched, 'green'],
    ['Invalid', t.invalid, 'red'],
    ['Incomplete', t.incomplete, 'amber'],
    ['Ambiguous', t.ambiguous, 'violet'],
    ['Unmatched', t.unmatched, 'muted'],
    ['Unrouted', t.unrouted, 'accent'],
    ['Malformed', t.malformed, 'text'],
  ] as const
  let offset = 0
  return (
    <section aria-label="Traffic outcomes" className="cv-traffic">
      {t.records > 0 && (
        <svg viewBox="0 0 1000 10" preserveAspectRatio="none" aria-hidden="true">
          {values.map(([label, n, color]) => {
            const x = offset
            offset += (n * 1000) / t.records
            return <rect key={label} x={x} y={0} height={10} width={offset - x} fill={`var(--${color})`} />
          })}
        </svg>
      )}
      <div>
        {values.map(([label, n, color]) => (
          <span key={label}>
            <svg width="8" height="8" aria-hidden="true">
              <circle cx={4} cy={4} r={4} fill={`var(--${color})`} />
            </svg>
            {label} <b>{count(n)}</b>
          </span>
        ))}
      </div>
    </section>
  )
}

const pageSize = 30
export function Coverage({ plan }: { plan: Plan }) {
  const [offset, setOffset] = useState(0)
  const [search, setSearch] = useState('')
  const [target, setTarget] = useState('')
  const [filter, setFilter] = useState('all')
  const [rolling, setRolling] = useState(false)
  const view = useCoverage(plan.generation, {
    q: search,
    filter,
    ...(target ? { target } : {}),
    limit: String(pageSize),
    offset: String(offset),
    scope: rolling ? 'window' : 'lifetime',
  })
  const summary = view?.summary
  const page = view?.page
  const data = summary?.run ? (rolling ? summary.window : summary) : undefined
  const run = summary?.run
  const source = summary?.source
  const traffic = data?.traffic
  const totals = data?.coverage
  const diag = data?.diagnostics
  return (
    <div className="coverage-page">
      <div className="cv-header">
        <h1>Coverage</h1>
        {run && (
          <span className="cv-mark" data-status={summary.status}>
            {summary.status === 'running' ? 'Live' : summary.status}
          </span>
        )}
        {summary?.window && (
          <div className="cv-switch" role="group" aria-label="Observation interval">
            <button
              aria-pressed={!rolling}
              onClick={() => {
                setRolling(false)
                setOffset(0)
              }}
            >
              Lifetime
            </button>
            <button
              aria-pressed={rolling}
              onClick={() => {
                setRolling(true)
                setOffset(0)
              }}
            >
              Rolling window
            </button>
          </div>
        )}
      </div>
      {source && run && (
        <p className="cv-meta">
          <b>{{ jsonl: 'JSONL', kafka: 'Kafka', clickhouse: 'ClickHouse' }[source.type] ?? source.type}</b>
          {' · '}Updated {time(run.asOf)}
          {source.type === 'kafka' && <> · Lag {source.lagOffsets} offsets</>}
        </p>
      )}
      <Notice summary={summary} error={view?.error} />
      {data && traffic && totals && diag && summary && (
        <>
          {rolling && summary.window && (
            <p className="cv-meta">
              Processing time from {time(summary.window.start)} to {time(summary.window.end)}
              {summary.window.warmingUp ? ' · Warming up' : ''}
              {summary.window.observationGap ? ' · Observation gap' : ''}
            </p>
          )}
          {source?.timestampFrom && (
            <p className="cv-meta">
              Source interval from {time(source.timestampFrom)}{' '}
              {source.timestampUntil ? 'to ' + time(source.timestampUntil) : 'onward'}
            </p>
          )}
          {source?.retentionMayLimitHistory && (
            <p className="notice">Retention may limit the available history.</p>
          )}
          {!traffic.records && (
            <p className="notice" role="status">
              No records observed in this interval.
            </p>
          )}
          {summary.plan.skippedPaths > 0 && (
            <p className="notice">
              {summary.plan.skippedPaths} event files outside the path template were skipped.
            </p>
          )}
          {diag.unconstrainedHits > 0 && (
            <p className="notice">
              {count(diag.unconstrainedHits)} hits matched a version without identity constraints.
            </p>
          )}
          {diag.detailTruncated && (
            <p className="notice">
              Overlap details are truncated. {count(diag.omittedPairObservations)} pair observations omitted.
            </p>
          )}
          <dl className="cv-metrics">
            <Metric name="Events covered" n={totals.events.covered} d={totals.events.eligible} />
            <Metric name="Deployments covered" n={totals.pairs.covered} d={totals.pairs.eligible} />
            <Metric name="Matched / evaluated" n={traffic.matched} d={traffic.evaluated} />
            <div>
              <dt>Source records</dt>
              <dd>
                <strong>{count(traffic.records)}</strong>
              </dd>
              <div className="cv-metric-caption">{count(traffic.matchedHistoricalOnly)} historical only</div>
            </div>
          </dl>
          <Traffic data={data} />
          <div className="cv-section">
            <h2>Deployments</h2>
            <span>
              {count(diag.unseenPairs)} unseen · {count(diag.excludedPairs)} excluded
            </span>
          </div>
          <p className="cv-caption">
            Coverage requires one unambiguous, valid hit for the current version of an active event. An unseen
            event may be outside this sample.
          </p>
          <div className="cv-targets" role="group" aria-label="Coverage targets">
            <button
              aria-pressed={!target}
              onClick={() => {
                setTarget('')
                setOffset(0)
              }}
            >
              All targets
            </button>
            {totals.byTarget.map((t) => (
              <button
                key={t.target}
                aria-pressed={target === t.target}
                onClick={() => {
                  setTarget(t.target)
                  setOffset(0)
                }}
              >
                {t.target}{' '}
                <span>
                  {count(t.covered)}/{count(t.eligible)}
                </span>
              </button>
            ))}
          </div>
          <div className="cv-tools">
            <label>
              <Search size={16} />
              <input
                aria-label="Search deployments"
                type="search"
                placeholder="Search events, fields or taxonomy"
                maxLength={512}
                value={search}
                onChange={(e) => {
                  setSearch(e.target.value)
                  setOffset(0)
                }}
              />
            </label>
            <select
              aria-label="Filter by coverage"
              value={filter}
              onChange={(e) => {
                setFilter(e.target.value)
                setOffset(0)
              }}
            >
              <option value="all">All evidence</option>
              <option value="covered">Covered</option>
              <option value="uncovered">Uncovered</option>
              <option value="unseen">Unseen</option>
              <option value="historical">Historical hits</option>
              <option value="problems">Problem hits</option>
              <option value="excluded">Excluded</option>
            </select>
          </div>
          <div className="cv-list" aria-busy={!page}>
            <div className="cv-grid cv-columns" aria-hidden="true">
              <span>Event</span>
              <span>Target</span>
              <span>Coverage</span>
              <span>Current</span>
              <span>Recognized</span>
            </div>
            {page?.events.map((row) => (
              <details key={JSON.stringify([row.key, row.target])}>
                <summary className="cv-grid">
                  <span className="cv-key">
                    <ChevronRight size={15} />
                    <span>{row.key}</span>
                  </span>
                  <span>{row.target}</span>
                  <Mark row={row} />
                  <span>
                    <small>Current </small>
                    {count(row.currentHits)}
                  </span>
                  <span>
                    <small>Recognized </small>
                    {count(row.recognizedHits)}
                  </span>
                </summary>
                <EvidenceDetail row={row} totals={data} />
              </details>
            ))}
            {(!page || !page.events.length) && (
              <p className="empty" role="status">
                {page ? 'No deployments match these filters.' : 'Loading deployments…'}
              </p>
            )}
          </div>
          {page && (
            <div className="cv-pager">
              <span>
                {page.total
                  ? `${count(Math.min(offset + 1, page.total))}-${count(Math.min(offset + page.events.length, page.total))} of ${count(page.total)}`
                  : '0 results'}
              </span>
              <button
                className="icon-btn"
                disabled={!offset}
                aria-label="Previous deployments"
                onClick={() => setOffset(Math.max(0, offset - pageSize))}
              >
                <ChevronLeft size={16} />
              </button>
              <button
                className="icon-btn"
                disabled={offset + pageSize >= page.total}
                aria-label="Next deployments"
                onClick={() => setOffset(offset + pageSize)}
              >
                <ChevronRight size={16} />
              </button>
            </div>
          )}
          {data.observedOverlaps.length > 0 && (
            <section aria-label="Observed overlaps">
              <div className="cv-section">
                <h2>Observed overlaps</h2>
                <span>{count(traffic.ambiguous)} ambiguous hits</span>
              </div>
              {data.observedOverlaps
                .filter((o) => !target || o.target === target)
                .map((o) => (
                  <div className="cv-overlap" key={JSON.stringify([o.target, ...o.keys])}>
                    <span>{o.target}</span>
                    <a className="text-link" href={eventLink(o.keys[0], o.target)}>
                      {o.keys[0]}
                    </a>
                    <span>+</span>
                    <a className="text-link" href={eventLink(o.keys[1], o.target)}>
                      {o.keys[1]}
                    </a>
                    <b>
                      {count(o.hits)} {o.hits === 1 ? 'hit' : 'hits'}
                    </b>
                  </div>
                ))}
            </section>
          )}
        </>
      )}
    </div>
  )
}
