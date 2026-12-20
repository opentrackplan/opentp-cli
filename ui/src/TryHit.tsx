import { useEffect, useRef, useState } from 'react'
import { CircleAlert, CircleCheck, Play, Trash2 } from 'lucide-react'
import { ApiError, useSource, eventLink, issuePath, type Plan, type Report, type Trial } from './api'
import { Modal, Source } from './common'

export function Results({ report, close }: { report: Report; close: () => void }) {
  const Valid = report.outcome === 'matched' ? CircleCheck : CircleAlert
  return (
    <section aria-label="Match results" className="results">
      <h3 className="flex items-center gap-2">
        <Valid size={18} />
        <span className={'verdict ' + report.outcome}>{report.outcome}</span>
        <span>
          {report.recognizedKeys} {report.recognizedKeys === 1 ? 'event' : 'events'} · {report.validKeys}{' '}
          valid
        </span>
      </h3>
      {report.hint && <p>{report.hint}</p>}
      {report.historicalOnly && <p>Only historical versions passed validation.</p>}
      {!report.matches.length && <p>No event on {report.target} recognizes these fields.</p>}
      {report.matches.map((m, i) => (
        <article key={i}>
          <div className="flex items-center justify-between gap-2">
            <a onClick={close} href={eventLink(m.key, report.target, m.version)}>
              {m.key}
            </a>
            <span className={'badge ' + m.validation}>{m.validation}</span>
          </div>
          <small>
            {m.version ?? 'Unversioned'} {m.current && ' · Current'} {m.deprecated && ' · Deprecated'}
            {m.extraCount > 0 && ` · ${m.extraCount} extra ${m.extraCount === 1 ? 'field' : 'fields'}`}
          </small>
          {m.unconstrained && <p>Recognizes every hit on this target.</p>}
          {[...m.issues, ...m.skippedChecks].map((issue, j) => (
            <p key={j}>
              <a
                onClick={close}
                href={eventLink(m.key, report.target, m.version, String(issue.segments[0]), issue.segments)}
              >
                <code className="issue-path">{issuePath(issue.segments)}</code>
              </a>{' '}
              {issue.code === 'required' ? 'is required' : (issue.code ?? 'skipped check')} {issue.id}
              {issue.fragment && (
                <span>
                  {' '}
                  · fragment <code>{issue.fragment}</code>
                </span>
              )}
              {issue.source && (
                <span className="issue-origin">
                  Rule <Source data={issue.source} />
                </span>
              )}
              {issue.useSource && (
                <span className="issue-origin">
                  Use <Source data={issue.useSource} />
                </span>
              )}
            </p>
          ))}
          {m.truncated && <p>More issues omitted.</p>}
        </article>
      ))}
    </section>
  )
}

export default function TryHit({ trial, plan, close }: { trial: Trial; plan?: Plan; close: () => void }) {
  const source = useSource()
  const [target, setTarget] = useState(trial.target)
  const [raw, setRaw] = useState(trial.raw)
  const [current, setCurrent] = useState(false)
  const [result, setResult] = useState<Report>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [generation, setGeneration] = useState(trial.generation)
  const inflight = useRef<AbortController | null>(null)
  const stale = generation !== plan?.generation
  function reset() {
    inflight.current?.abort()
    setBusy(false)
    setResult(undefined)
    setError('')
  }
  useEffect(() => {
    reset()
    return () => inflight.current?.abort()
  }, [plan?.generation])
  const usable = plan?.targets.includes(target) ?? false
  async function submit() {
    if (!plan || !usable || busy || !raw.trim()) return
    reset()
    const controller = new AbortController()
    inflight.current = controller
    setGeneration(plan.generation)
    setBusy(true)
    try {
      // Preserve duplicate keys and numeric tokens for Rust.
      const res = await source.match(plan.generation, target, current, raw, controller.signal)
      if (!controller.signal.aborted) setResult(res)
    } catch (e) {
      if (!controller.signal.aborted) setError(e instanceof ApiError ? e.message : 'Local server unavailable')
    } finally {
      if (!controller.signal.aborted) setBusy(false)
    }
  }
  return (
    <Modal title="Try a hit" close={close} className="drawer trial">
      <p>
        Paste a JSON object with the fields sent to your tracker. Matching checks all events on the selected
        target.
      </p>
      <div className="trial-options flex items-center justify-between gap-3">
        <label>
          Target{' '}
          <select
            value={usable ? target : ''}
            onChange={(e) => {
              reset()
              setTarget(e.target.value)
            }}
          >
            {!usable && <option value="">Select a target</option>}
            {plan?.targets.map((t) => (
              <option key={t}>{t}</option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            checked={current}
            onChange={(e) => {
              reset()
              setCurrent(e.target.checked)
            }}
          />{' '}
          Current only
        </label>
      </div>
      <label className="input-label" htmlFor="hit">
        JSON payload
      </label>
      <textarea
        id="hit"
        data-focus
        spellCheck="false"
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        value={raw}
        onChange={(e) => {
          reset()
          setRaw(e.target.value)
        }}
        placeholder={'{\n  "event_name": "login"\n}'}
        onKeyDown={(e) => {
          if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
            e.preventDefault()
            void submit()
          }
        }}
      />
      <div className="flex items-center justify-between gap-3">
        <button className="primary" onClick={submit} disabled={!raw.trim() || !usable || busy}>
          <Play size={15} /> {busy ? 'Checking…' : 'Match hit'}
        </button>
        <button
          className="plain"
          onClick={() => {
            reset()
            setRaw('')
          }}
        >
          <Trash2 size={15} /> Clear
        </button>
      </div>
      <small>Processed locally. Closing this panel clears your input.</small>
      <div aria-live="polite">
        {!plan ? (
          <p className="notice">Matching is paused until the plan is valid.</p>
        ) : stale ? (
          <p className="notice">Plan changed. Submit again to see updated results.</p>
        ) : error ? (
          <p role="alert" className="notice">
            {error}
          </p>
        ) : result && result.generation === plan.generation ? (
          <Results report={result} close={close} />
        ) : null}
      </div>
    </Modal>
  )
}
