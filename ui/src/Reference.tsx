import { useEffect, useRef, useState } from 'react'
import {
  ArrowUpRight,
  Braces,
  ChevronDown,
  ChevronRight,
  CircleCheck,
  FileCode2,
  GitMerge,
  LockKeyhole,
  Play,
} from 'lucide-react'
import {
  dictionaryLink,
  eventLink,
  groupName,
  label,
  memberPath,
  typeLink,
  useRemote,
  type Detail,
  type Field,
  type Plan,
  type Trial,
  type Version,
} from './api'
import { CopyButton, Device, Source } from './common'
import { TrackingCode } from './TrackingCode'
import { EventCoverage } from './Coverage'

type Try = (trial: Trial) => void
function Token({ value }: { value: string }) {
  const tokens = value.split(
    /("(?:[^"\\]|\\.)*"(?=\s*:)|"(?:[^"\\]|\\.)*"|-?\d+(?:\.\d+)?(?:e[+-]?\d+)?|true|false|null)/g,
  )
  return tokens.map((part, i) => {
    const color =
      i % 2 === 0
        ? ''
        : part.startsWith('"')
          ? tokens[i + 1]?.trimStart().startsWith(':')
            ? 'key'
            : 'string'
          : 'number'
    return (
      <span key={i} className={color}>
        {part}
      </span>
    )
  })
}

function Sample({ version, onTry }: { version: Version; onTry: () => void }) {
  const [open, setOpen] = useState(true)
  return (
    <section className="sample">
      <div className="sample-title">
        <button onClick={() => setOpen(!open)} aria-expanded={open}>
          <Braces size={17} /> Example payload <ChevronDown size={14} className={open ? '' : '-rotate-90'} />
        </button>
        <CopyButton value={version.example} label="Copy JSON" />
      </div>
      {open && (
        <>
          <div className="code" tabIndex={0}>
            <pre>
              <code>
                {version.example.split('\n').map((line, i) => (
                  <span key={i} className="code-line">
                    <span className="numbering" aria-hidden="true">
                      {i + 1}
                    </span>
                    <span>
                      <Token value={line} />
                    </span>
                  </span>
                ))}
              </code>
            </pre>
          </div>
          <div className="sample-bottom">
            <span>Synthetic · JSON</span>
            <button onClick={onTry}>
              <Play size={13} />
              Try example
            </button>
          </div>
        </>
      )}
      {version.withheld && <p>Protected fields omitted</p>}
    </section>
  )
}

function Pairs({
  plan,
  detail,
  target,
  version,
  onTry,
}: {
  plan: Plan
  detail: Detail
  target: string
  version: Version
  onTry: Try
}) {
  const response = useRemote('overlap', plan.generation, { event: detail.key, target })
  const pairs = response?.data?.pairs.flatMap((pair) => {
    const i = pair.keys.indexOf(detail.key)
    return pair.relations
      .filter((row) => row.versions[i] === version.id)
      .map((row) => ({
        row,
        keys: pair.keys,
        other: pair.keys[1 - i],
        file: pair.files[1 - i],
        otherId: row.versions[1 - i],
        suppressed: pair.suppressedBy,
      }))
  })
  return (
    <section className="pairs">
      <h3>
        <GitMerge size={17} />
        Overlaps {pairs && <small>{pairs.length}</small>}
      </h3>
      {!pairs ? (
        <p>{response?.error || 'Checking overlaps…'}</p>
      ) : !pairs.length ? (
        <p className="flex items-start gap-2">
          <CircleCheck size={16} />
          No overlaps for this version on {target}.
        </p>
      ) : (
        pairs.map(({ row, keys, file, other, otherId, suppressed }, i) => (
          <details key={i} open={i === 0}>
            <summary>
              <ChevronRight size={14} className="caret" />
              <code>{other}</code>
            </summary>
            <a className="text-link" href={eventLink(other, target, otherId)}>
              Open {otherId ?? 'unversioned'} <ArrowUpRight size={14} />
            </a>
            <p>
              {row.broader
                ? `${row.broader} accepts every hit of the other event.`
                : row.kind === 'identical'
                  ? 'Both events recognize the same hits.'
                  : 'Some hits match both events.'}
            </p>
            <small>{file}</small>
            {row.historicalOnly && <small>Historical versions only</small>}
            {suppressed.length > 0 && <small>Hidden in validation · {suppressed.join(', ')}</small>}
            {row.constraints.map((term) => (
              <div key={term.name} className="constraint">
                <code>{term.name}</code>
                {term.redacted
                  ? 'Protected'
                  : term.shared?.map((v) => (v == null ? 'missing or null' : label(v))).join(', ')}
              </div>
            ))}
            <p>{row.advice}</p>
            {row.replayable && row.exampleText ? (
              <>
                <pre>{row.exampleText}</pre>
                <small>{row.recognitionOnly ? 'Recognition only' : 'Both versions valid'}</small>
                {row.missingRequired?.map(
                  (names, j) =>
                    names.length > 0 && (
                      <small key={keys[j]}>
                        {keys[j]} needs {names.join(', ')}
                      </small>
                    ),
                )}
                {row.truncated && <small>Further issues omitted</small>}
                <button
                  className="secondary"
                  onClick={() => onTry({ target, raw: row.exampleText!, generation: plan.generation })}
                >
                  <Play size={13} />
                  Replay in Try a hit
                </button>
              </>
            ) : (
              <small>Example withheld</small>
            )}
          </details>
        ))
      )}
    </section>
  )
}

function Values({ value, limit = 5 }: { value: unknown; limit?: number }) {
  const values = Array.isArray(value) ? value : [value]
  return (
    <>
      {values.slice(0, limit).map((v, i) => (
        <code className="literal" key={i}>
          {v === '' ? '""' : label(v)}
        </code>
      ))}
      {values.length > limit && <small>+{values.length - limit}</small>}
    </>
  )
}

function FieldRow({ f, selected, focus }: { f: Field; selected: boolean; focus?: string | null }) {
  const row = useRef<HTMLDetailsElement>(null)
  const [expanded, setExpanded] = useState(false)
  useEffect(() => {
    if (selected && row.current) {
      row.current.open = true
      row.current.scrollIntoView?.({ block: 'center' })
      row.current.querySelector('summary')?.focus({ preventScroll: true })
    }
  }, [selected, focus])
  const limits = Object.entries(f.constraints)
  const [k, v] = limits[0] ?? []
  const description = f.description || f.title
  return (
    <details ref={row} className="field" onToggle={(e) => setExpanded(e.currentTarget.open)}>
      <summary>
        <ChevronRight className="caret" size={15} />
        <div className="field-content">
          <div className="field-line">
            <code className="field-name">{f.name}</code>
            {f.protected && (
              <span className="protected">
                <LockKeyhole size={12} />
                PII
              </span>
            )}
            <span className={'type ' + f.type}>{f.type}</span>
            {f.typeId && <span className="nominal">{f.typeId}</span>}
            {!!f.nested?.length && (
              <span className="nominal">{f.nested.length + (f.omitted ?? 0)} nested</span>
            )}
            <span className={'presence ' + (f.required ? 'required' : '')}>
              {f.required ? 'Required' : 'Optional'}
            </span>
          </div>
          {description && <p>{description}</p>}
          {k && (
            <div className="constraint">
              <span>{k === 'value' ? 'Fixed' : k === 'enum' ? 'Allowed' : k}</span>
              <Values value={k === 'value' && Array.isArray(v) ? [v] : v} limit={4} />
            </div>
          )}
        </div>
      </summary>
      <div className="field-body">
        {f.typeId && (
          <a className="text-link" href={typeLink(f.typeId)}>
            Type · {f.typeId}
          </a>
        )}
        {(expanded || selected) && !!f.nested?.length && (
          <section className="members" aria-label={f.name + ' nested fields'}>
            {f.nested.map((child) => {
              const path = f.name + memberPath(child.path)
              const selectedChild = selected && focus === path
              return (
                <details
                  key={JSON.stringify(child.path)}
                  className="member"
                  open={selectedChild}
                  data-selected={selectedChild || undefined}
                >
                  <summary className="field-line">
                    <ChevronRight className="caret" size={14} />
                    <code className="field-name">{path}</code>
                    <span className="type">{child.type}</span>
                    {child.typeId && <span className="nominal">{child.typeId}</span>}
                    {child.path.at(-1) !== 'items' && (
                      <span className="presence">{child.required ? 'Required' : 'Optional'}</span>
                    )}
                  </summary>
                  {child.typeId && (
                    <a className="text-link" href={typeLink(child.typeId)}>
                      Type · {child.typeId}
                    </a>
                  )}
                  {(child.description || child.title) && <p>{child.description || child.title}</p>}
                  {Object.entries(child.constraints).map(([k, v]) => (
                    <div key={k} className="constraint">
                      <span>{k}</span>
                      <Values value={v} />
                    </div>
                  ))}
                  {Object.entries(child.origins).map(([k, source]) => (
                    <div className="origin" key={k}>
                      <span>{k}</span>
                      <Source data={source} />
                    </div>
                  ))}
                </details>
              )
            })}
            {!!f.omitted && <p>{f.omitted} more fields in the source definition.</p>}
          </section>
        )}
        {f.title && f.description && <p>{f.title}</p>}
        {f.dictionary && (
          <a className="text-link" href={dictionaryLink(f.dictionary)}>
            Dictionary · {f.dictionary}
            <ArrowUpRight size={14} />
          </a>
        )}
        {limits.map(([key, value]) => (
          <div key={key} className="constraint">
            <span>{key}</span>
            <Values value={key === 'value' && Array.isArray(value) ? [value] : value} limit={Infinity} />
          </div>
        ))}
        {f.example != null && (
          <div className="constraint">
            <span>Example</span>
            <Values value={f.example} />
          </div>
        )}
        <h4>Field sources</h4>
        <div className="layers">{f.layers.join(' → ')}</div>
        {Object.entries(f.origins).map(([keyword, source]) => (
          <div className="origin" key={keyword}>
            <span>{keyword}</span>
            <Source data={source} />
          </div>
        ))}
      </div>
    </details>
  )
}
type Props = { plan: Plan; route: URLSearchParams; onTry: Try; eventKey: string }
export function Reference({ plan, route, onTry, eventKey }: Props) {
  const result = useRemote('event', plan.generation, { key: eventKey })
  const e = result?.data
  if (!e)
    return (
      <div className="empty" role="status">
        {result?.error || 'Loading event…'}
      </div>
    )
  const requested = route.get('target')
  const payload = requested ? e.payload.find((p) => p.target === requested) : e.payload[0]
  const target = payload?.target
  const v = route.has('version')
    ? payload?.versions.find((v) => v.id === route.get('version'))
    : payload?.versions.find((v) => v.current)
  if (!v || !target || !payload)
    return (
      <div className="empty">
        This target or version is unavailable.{' '}
        <a className="text-link" href={eventLink(e.key)}>
          Open current event
        </a>
      </div>
    )
  const status = e.lifecycle.status
  const parts = e.key.split('::')
  const name = parts.pop()
  const description = e.taxonomy.action ?? e.taxonomy.description ?? e.taxonomy.title
  const required = v.fields.filter((f) => f.required).length
  const copyLink = new URL(eventLink(e.key, target, v.id), location.href).href
  return (
    <div className="reference">
      <div className="document">
        <div className="crumbs">
          <span>Events</span>
          <ChevronRight size={13} />
          <span>{groupName(e)}</span>
          <CopyButton link value={copyLink} label="Copy link" />
        </div>
        <div className="event-title">
          <h1>
            {parts.length > 0 && <span>{parts.join('::')}::</span>}
            {name}
          </h1>
          {status && <span className={'badge ' + status}>{status}</span>}
        </div>
        {description != null && <p className="lead">{label(description)}</p>}
        {plan.coverageEnabled && (
          <EventCoverage
            key={JSON.stringify([plan.generation, e.key, target])}
            generation={plan.generation}
            event={e.key}
            target={target}
          />
        )}
        {e.aliases.length > 0 && (
          <div className="constraint">
            <span>Aliases</span>
            <Values value={e.aliases} />
          </div>
        )}
        {e.lifecycle.replacedBy && (
          <p className="notice">
            Replaced by{' '}
            <a className="text-link" href={eventLink(e.lifecycle.replacedBy)}>
              {e.lifecycle.replacedBy}
            </a>
          </p>
        )}
        {Object.keys(e.taxonomy).length > 0 && (
          <details className="taxonomy" open>
            <summary>
              Taxonomy
              <ChevronDown size={15} />
            </summary>
            <dl>
              {Object.entries(e.taxonomy).map(([k, value]) => {
                const definition = plan.taxonomy.find((t) => t.name === k)
                return (
                  <div key={k}>
                    <dt title={definition?.title}>{k}</dt>
                    <dd>
                      {label(value)}{' '}
                      {definition?.typeId && (
                        <a className="text-link" href={typeLink(definition.typeId)}>
                          {definition.typeId}
                        </a>
                      )}
                    </dd>
                  </div>
                )
              })}
            </dl>
          </details>
        )}
        <div className="section-title">
          <h2>Payload</h2>
          <span>
            {v.fields.length} {v.fields.length === 1 ? 'field' : 'fields'} · {required} required
          </span>
        </div>
        <div className="switcher">
          <div className="target-tabs" aria-label="Payload target">
            {e.payload.map((t) => (
              <a
                href={eventLink(e.key, t.target)}
                aria-current={target === t.target ? 'true' : undefined}
                key={t.target}
              >
                <Device target={t.target} />
                {t.target}
              </a>
            ))}
          </div>
          {v.id != null ? (
            <label className="version-picker">
              <select
                aria-label="Payload version"
                value={v.id}
                onChange={(ev) => {
                  location.hash = eventLink(e.key, target, ev.target.value)
                }}
              >
                {payload.versions.map((row) => (
                  <option key={row.id} value={row.id!}>
                    {row.id}
                    {row.current ? ' · Current' : ''}
                    {row.deprecated ? ' · Deprecated' : ''}
                  </option>
                ))}
              </select>
              <ChevronDown size={14} />
            </label>
          ) : (
            <span className="muted text-xs">Unversioned</span>
          )}
        </div>
        {v.deprecated && <p className="notice">This version is deprecated.</p>}
        <div className="fields" key={JSON.stringify([e.key, target, v.id])}>
          {v.fields.map((f) => (
            <FieldRow
              key={f.name}
              f={f}
              selected={route.get('field') === f.name}
              focus={route.get('member')}
            />
          ))}
          {!v.fields.length && <p className="empty">No fields declared.</p>}
        </div>
      </div>
      <aside className="rail">
        <Sample version={v} onTry={() => onTry({ generation: plan.generation, target, raw: v.example })} />
        <TrackingCode
          key={JSON.stringify([plan.generation, e.key, target, v.id])}
          generation={plan.generation}
          event={e.key}
          target={target}
          version={v}
        />
        <Pairs plan={plan} detail={e} target={target} version={v} onTry={onTry} />
        <section className="file">
          <h3>
            <FileCode2 size={16} />
            Source file
          </h3>
          <div className="flex items-start gap-2">
            <code className="min-w-0 flex-1">{e.file}</code>
            <CopyButton compact value={e.file} label="Copy file path" />
          </div>
        </section>
        {(v.changes != null || v.aliases.length > 0) && (
          <section className="history">
            <h3>Version {v.id}</h3>
            {v.aliases.length > 0 && (
              <div className="constraint">
                <span>Aliases</span>
                <Values value={v.aliases} />
              </div>
            )}
            {v.changes != null &&
              (Array.isArray(v.changes) ? v.changes : [v.changes]).map((v, i) => <p key={i}>{label(v)}</p>)}
          </section>
        )}
      </aside>
    </div>
  )
}

export function DictionaryView({ plan, name }: { plan: Plan; name: string }) {
  const response = useRemote('dictionary', plan.generation, { name })
  const [q, setQ] = useState('')
  const d = response?.data
  if (!d) return <div className="empty">{response?.error || 'Loading dictionary…'}</div>
  const values = d.values.filter((v) => label(v).toLowerCase().includes(q.trim().toLowerCase()))
  return (
    <section className="dictionary document">
      <div className="crumbs">
        Dictionaries
        <ChevronRight size={13} />
        {d.type}
        <CopyButton link value={location.href} label="Copy link" />
      </div>
      <h1>{d.name}</h1>
      <Source data={d.source} />
      <div className="section-title">
        <h2>Values</h2>
        <span>
          {values.length} of {d.values.length}
        </span>
      </div>
      <input
        type="search"
        value={q}
        aria-label="Filter values"
        placeholder="Filter values"
        onChange={(e) => setQ(e.target.value)}
      />
      <ul>
        {values.map((v, i) => (
          <li className="flex items-center justify-between gap-3" key={i}>
            <code>{JSON.stringify(v)}</code>
            <CopyButton compact label="Copy value" value={label(v)} />
          </li>
        ))}
      </ul>
      {!values.length && <p className="empty">No matching values</p>}
    </section>
  )
}
