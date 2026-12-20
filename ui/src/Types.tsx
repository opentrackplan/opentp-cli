import { useState } from 'react'
import { Boxes, ChevronRight, FileJson2 } from 'lucide-react'
import { CopyButton, Source } from './common'
import {
  eventLink,
  label,
  typeLink,
  useRemote,
  type Plan,
  type TypeDetail,
  type TypeShape,
  type TypeSummary,
} from './api'

type NavProps = { entries: TypeSummary[]; active?: string; close: () => void }
export function TypeNav({ entries, active, close }: NavProps) {
  const [query, setQuery] = useState('')
  const [end, setEnd] = useState(60)
  const rows = entries.filter((t) =>
    [t.id, t.title, t.kind, t.parent].some((v) => v?.toLowerCase().includes(query.trim().toLowerCase())),
  )
  return (
    <details className="dictionaries type-nav" open>
      <summary className="nav-title">
        <Boxes size={16} />
        Types<span>{entries.length}</span>
        <ChevronRight size={14} className="caret" />
      </summary>
      {entries.length > 8 && (
        <input
          type="search"
          aria-label="Filter types"
          placeholder="Filter types"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value)
            setEnd(60)
          }}
        />
      )}
      {rows.slice(0, end).map((t) => (
        <a
          key={t.id}
          title={t.title}
          className="nav-row"
          onClick={close}
          href={typeLink(t.id)}
          aria-current={active === t.id ? 'page' : undefined}
        >
          <FileJson2 size={15} />
          <span className="truncate">{t.id}</span>
        </a>
      ))}
      {rows.length > end && (
        <button className="text-link" onClick={() => setEnd(end + 60)}>
          Show more types
        </button>
      )}
      {!rows.length && (
        <small className="nav-empty">{entries.length ? 'No matching types' : 'No named types'}</small>
      )}
    </details>
  )
}

const metadata = new Set([
  'type',
  'title',
  'typeId',
  'description',
  'enumCount',
  'propertiesCount',
  'fragmentsCount',
  'required',
  'properties',
  'fragments',
  'items',
  'pii',
  'opentp',
])
function Constraints({ shape }: { shape: TypeShape }) {
  const rules = Object.entries(shape).filter(([k]) => !metadata.has(k))
  return (
    <>
      {shape.description && <p>{shape.description}</p>}
      {rules.map(([k, v]) => (
        <div className="constraint" key={k}>
          <span>{k}</span>
          <code>{label(v)}</code>
        </div>
      ))}
      {shape.items && (
        <div className="shape-item">
          <span className="type">Array item</span>{' '}
          {shape.items.typeId ? (
            <a className="text-link" href={typeLink(shape.items.typeId)}>
              {shape.items.typeId}
            </a>
          ) : (
            <code>{shape.items.type}</code>
          )}
          <Constraints shape={shape.items} />
        </div>
      )}
    </>
  )
}

function Members({ data }: { data: TypeDetail }) {
  if (!data.memberCount)
    return (
      <p className="type-empty">No individual members. The constraints above apply to the entire value.</p>
    )
  return (
    <ul className="type-list">
      {data.members?.map((row, i) =>
        typeof row === 'object' ? (
          <li key={row.name}>
            <div className="field-line">
              <code className="field-name">{row.name}</code>
              {row.effective.typeId && (
                <a className="text-link" href={typeLink(row.effective.typeId)}>
                  {row.effective.typeId}
                </a>
              )}
              <span className="type">{row.effective.type}</span>
              <span className="presence">
                {row.effective.required || row.effective.value !== undefined ? 'Required' : 'Optional'}
              </span>
              {row.inherited && <span className="presence">Inherited</span>}
            </div>
            {row.effective.title && <p>{row.effective.title}</p>}
            <Constraints shape={row.effective} />
          </li>
        ) : (
          <li key={i} className="flex items-center justify-between gap-3">
            <code>{JSON.stringify(row)}</code>
            <CopyButton compact label="Copy value" value={label(row)} />
          </li>
        ),
      )}
    </ul>
  )
}

function Uses({ data }: { data: TypeDetail }) {
  if (!data.useCount) return <p className="type-empty">No references in this plan.</p>
  return (
    <ul className="type-list">
      {data.uses?.map((use) => (
        <li key={JSON.stringify(use)}>
          <div className="field-line">
            {use.key ? (
              <a
                className="text-link"
                href={eventLink(
                  use.key,
                  undefined,
                  undefined,
                  use.segments[0] === 'payload' ? use.segments[1] : undefined,
                )}
              >
                {use.key}
              </a>
            ) : use.typeId ? (
              <a className="text-link" href={typeLink(use.typeId)}>
                {use.typeId}
              </a>
            ) : (
              <strong>Plan</strong>
            )}
            {use.inherited && <span className="type">Inherited</span>}
          </div>
          <Source data={use} />
        </li>
      ))}
    </ul>
  )
}

type Section = 'members' | 'uses'
export function TypeView({ plan, id }: { plan: Plan; id: string }) {
  const [section, setSection] = useState<Section>('members')
  const [cursors, setCursors] = useState<string[]>([])
  const cursor = cursors.at(-1)
  const response = useRemote('type', plan.generation, { id, section, ...(cursor ? { cursor } : {}) })
  const data = response?.data
  function select(s: Section) {
    setSection(s)
    setCursors([])
  }
  const type = data ?? plan.types?.find((t) => t.id === id)
  return (
    <article className="type-view document">
      <div className="crumbs">
        Types
        <ChevronRight size={13} />
        {type?.kind}
        <CopyButton link value={location.href} label="Copy link" />
      </div>
      <h1>{id}</h1>
      {type?.title && type.title !== id && <p className="lead">{type.title}</p>}
      {type?.parent && (
        <p>
          Extends{' '}
          <a className="text-link" href={typeLink(type.parent)}>
            {type.parent}
          </a>
        </p>
      )}
      {data && (
        <>
          <Source data={{ file: data.file, segments: [] }} />
          <div className="type-rules">
            <Constraints shape={data.effective} />
          </div>
        </>
      )}
      {type && (
        <div className="type-controls" role="group" aria-label="Type details">
          <button aria-pressed={section === 'members'} onClick={() => select('members')}>
            Members <span>{type.memberCount}</span>
          </button>
          <button aria-pressed={section === 'uses'} onClick={() => select('uses')}>
            Where used <span>{type.useCount}</span>
          </button>
        </div>
      )}
      {!data && (
        <p role="status" className="type-empty">
          {response?.error || 'Loading type…'}
        </p>
      )}
      {data && (section === 'members' ? <Members data={data} /> : <Uses data={data} />)}
      {(cursors.length > 0 || data?.nextCursor) && (
        <div className="type-pager">
          <button disabled={!cursors.length} onClick={() => setCursors(cursors.slice(0, -1))}>
            Previous
          </button>
          <span role="status">Page {cursors.length + 1}</span>
          <button
            disabled={!data?.nextCursor}
            onClick={() => data?.nextCursor && setCursors([...cursors, data.nextCursor])}
          >
            Next
          </button>
        </div>
      )}
    </article>
  )
}
