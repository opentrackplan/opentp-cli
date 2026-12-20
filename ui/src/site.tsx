import { useEffect, useMemo, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { FileText, LockKeyhole, Menu, Moon, Search, Sun } from 'lucide-react'
import { Logo, Device, Modal } from './common'
import { label, memberPath, useHash } from './api'
import './site.css'

type Field = {
  name: string
  typeId?: string
  title?: string
  members?: { path: string[]; kind: string; typeId: string | null; title: string | null; required: boolean }[]
  kind: string
  item: string | null
  required: boolean
  protected: boolean
  constraints: string[]
  dictionary: { name: string; kind: string } | null
}
type Version = { id: string; name: string | null; current: boolean; deprecated: boolean; fields: Field[] }
type Payload = { target: { id: string; name: string }; versions: Version[] }
type EventView = {
  entry: { id: string; key: string; status: string; taxonomy: Record<string, unknown> }
  payload: Payload[]
}
type DocumentView = {
  info: { title: string; version: string; spec: string; cli: string }
  events: EventView[]
}

const { info, events }: DocumentView = JSON.parse(document.getElementById('plan')!.textContent!)
const targets = Array.from(new Set(events.flatMap((e) => e.payload.map((t) => t.target.name))))
const fold = (s: string) => s.normalize('NFKC').toLowerCase()
const index = events.map(({ entry, payload }) => ({
  text: fold(
    [entry.key, entry.status, ...Object.entries(entry.taxonomy).flatMap(([k, v]) => [k, label(v)])].join(' '),
  ),
  data: payload.map(({ target, versions }) => ({
    target: target.name,
    text: fold(
      [
        target.name,
        ...versions.flatMap((v) => [
          v.name,
          v.current ? 'current' : 'historical',
          v.deprecated ? 'deprecated' : '',
          ...v.fields.flatMap((f) => [
            f.name,
            f.kind,
            f.typeId,
            f.title,
            ...(f.members ?? []).flatMap((m) => [m.typeId, m.title, m.kind, f.name + memberPath(m.path)]),
            f.item,
            f.required ? 'required' : 'optional',
            f.protected ? 'protected' : '',
            ...f.constraints,
            f.dictionary?.name,
            f.dictionary?.kind,
          ]),
        ]),
      ].join(' '),
    ),
  })),
}))

function link(e: EventView, t?: Payload, v?: Version) {
  return '#event=' + e.entry.id + (t ? '&target=' + t.target.id : '') + (v ? '&version=' + v.id : '')
}
function Reference() {
  const route = useHash()
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState('')
  const [count, setCount] = useState(60)
  const [dark, setDark] = useState(() => matchMedia('(prefers-color-scheme: dark)').matches)
  const [drawer, setDrawer] = useState(false)
  const heading = useRef<HTMLHeadingElement>(null)
  const results = useMemo(() => {
    const words = fold(query).trim().split(/\s+/).filter(Boolean)
    return events.filter((_, i) => {
      const { text, data } = index[i]
      const inScope = filter ? data.filter((row) => row.target === filter) : data
      return (
        (!filter || inScope.length > 0) &&
        words.every((word) => text.includes(word) || inScope.some((row) => row.text.includes(word)))
      )
    })
  }, [query, filter])
  const active = results.find((e) => e.entry.id === route.get('event')) ?? results[0]
  const payload = active?.payload.filter((t) => !filter || t.target.name === filter) ?? []
  const item = payload.find((t) => t.target.id === route.get('target')) ?? payload[0]
  const version =
    item?.versions.find((v) => v.id === route.get('version')) ??
    item?.versions.find((v) => v.current) ??
    item?.versions[0]
  useEffect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  }, [dark])
  useEffect(() => {
    document.title = (active?.entry.key ?? info.title) + ' · OpenTrackPlan'
  }, [active])
  useEffect(() => {
    function navigate() {
      heading.current?.focus()
    }
    window.addEventListener('hashchange', navigate)
    return () => window.removeEventListener('hashchange', navigate)
  }, [])
  const reset = () => {
    setFilter('')
    setQuery('')
    setCount(60)
  }
  const navigation = (
    <nav aria-label="Events">
      <div className="controls">
        <label className="filter">
          <Search size={16} />
          <input
            aria-label="Local filter"
            data-focus
            placeholder="Filter events and fields"
            type="search"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value)
              setCount(60)
            }}
          />
        </label>
        <select
          aria-label="Filter by target"
          value={filter}
          onChange={(e) => {
            setFilter(e.target.value)
            setCount(60)
          }}
        >
          <option value="">All targets</option>
          {targets.map((t) => (
            <option key={t} value={t}>
              {t}
            </option>
          ))}
        </select>
        <div className="row">
          <small aria-live="polite">
            {results.length} of {events.length} events
          </small>
          {(query || filter) && <button onClick={reset}>Reset</button>}
        </div>
      </div>
      <div className="list">
        {results.slice(0, count).map((e) => (
          <a
            key={e.entry.id}
            href={link(e, filter ? e.payload.find((p) => p.target.name === filter) : undefined)}
            onClick={() => setDrawer(false)}
            aria-current={e === active ? 'page' : undefined}
          >
            {e.entry.key}
          </a>
        ))}
        {results.length > count && <button onClick={() => setCount(count + 60)}>Show more events</button>}
        {!results.length && <p>No events found</p>}
      </div>
      <small>
        OpenTP {info.cli} · Spec {info.spec}
      </small>
    </nav>
  )

  return (
    <>
      <header>
        <button className="mobile icon-btn" aria-label="Browse events" onClick={() => setDrawer(true)}>
          <Menu size={21} />
        </button>
        <Logo />
        <b>OpenTrackPlan</b>
        <span>{info.title}</span>
        <small>{info.version}</small>
        <button
          className="icon-btn theme"
          aria-label={dark ? 'Use light theme' : 'Use dark theme'}
          onClick={() => setDark(!dark)}
        >
          {dark ? <Sun size={18} /> : <Moon size={18} />}
        </button>
      </header>
      <div className="layout">
        <aside>{navigation}</aside>
        <main>
          {active ? (
            <article key={active.entry.id}>
              <div className="eyebrow">
                <FileText size={15} />
                Offline reference <span>{active.entry.status}</span>
              </div>
              <h1 ref={heading} tabIndex={-1}>
                {active.entry.key}
              </h1>
              <dl>
                {Object.entries(active.entry.taxonomy).map(([k, v]) => (
                  <div key={k}>
                    <dt>{k}</dt>
                    <dd>{label(v)}</dd>
                  </div>
                ))}
              </dl>
              <div className="targets" role="group" aria-label="Targets">
                {payload.map((t) => (
                  <a key={t.target.id} aria-current={t === item ? 'true' : undefined} href={link(active, t)}>
                    <Device target={t.target.name} />
                    {t.target.name}
                  </a>
                ))}
              </div>
              {version ? (
                <>
                  <div className="row options">
                    <h2>
                      Payload <small>{version.fields.length} fields</small>
                    </h2>
                    <select
                      aria-label="Payload version"
                      value={version.id}
                      onChange={(e) => {
                        location.hash = link(
                          active,
                          item,
                          item.versions.find((v) => v.id === e.target.value),
                        )
                      }}
                    >
                      {item.versions.map((v) => (
                        <option key={v.id} value={v.id}>
                          {v.name ?? 'Unversioned'}
                          {v.current ? ' · current' : ' · historical'}
                          {v.deprecated ? ' · deprecated' : ''}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div className="fields">
                    {version.fields.map((f) => (
                      <div className="field" key={f.name}>
                        <strong>
                          {f.name}
                          {f.title && f.title !== f.name && <small className="field-title">{f.title}</small>}
                          {f.protected && (
                            <span className="locked">
                              <LockKeyhole size={12} />
                              Protected
                            </span>
                          )}
                        </strong>
                        <code>
                          {f.typeId && <strong>{f.typeId} · </strong>}
                          {f.kind}
                          {f.item ? ' <' + f.item + '>' : ''}
                        </code>
                        <span className={f.required ? 'required' : ''}>
                          {f.required ? 'Required' : 'Optional'}
                        </span>
                        <span>
                          {f.constraints.join(', ')}
                          {f.dictionary && (
                            <>
                              {' '}
                              · {f.dictionary.name} ({f.dictionary.kind})
                            </>
                          )}
                        </span>
                        {!!f.members?.length && (
                          <details className="nested" open={query.length > 0}>
                            <summary>
                              {f.members.length} nested {f.members.length === 1 ? 'field' : 'fields'}
                            </summary>
                            {f.members.map((member) => (
                              <div key={JSON.stringify(member.path)}>
                                <strong>
                                  {f.name}
                                  {memberPath(member.path)}
                                </strong>{' '}
                                <code>
                                  {member.typeId && member.typeId + ' · '}
                                  {member.kind}
                                </code>{' '}
                                {member.path.at(-1) !== 'items' &&
                                  (member.required ? 'Required' : 'Optional')}
                                {member.title && <small className="field-title">{member.title}</small>}
                              </div>
                            ))}
                          </details>
                        )}
                      </div>
                    ))}
                  </div>
                </>
              ) : (
                <p>No payload for this selection.</p>
              )}
              <footer>
                Internal reference · Field values, examples and implementation details are omitted. Search
                filters this file locally.
              </footer>
            </article>
          ) : (
            <article>
              <h1>{events.length ? 'No matching events' : 'No events in this selection'}</h1>
              {events.length > 0 && <button onClick={reset}>Clear filters</button>}
            </article>
          )}
        </main>
      </div>
      {drawer && (
        <Modal title="Browse events" className="drawer" close={() => setDrawer(false)}>
          {navigation}
        </Modal>
      )}
    </>
  )
}
createRoot(document.getElementById('root')!).render(<Reference />)
