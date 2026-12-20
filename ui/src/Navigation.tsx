import { useEffect, useMemo, useRef, useState } from 'react'
import {
  BookOpen,
  ChartNoAxesCombined,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  FileJson2,
  Folder,
  FolderOpen,
  Layers3,
  Search,
  X,
  Zap,
} from 'lucide-react'
import { dictionaryLink, typeLink, eventLink, label, useRemote, type Entry, type Plan } from './api'
import { TypeNav } from './Types'
import { Modal, Problems } from './common'

type NavProps = {
  plan: Plan
  coverage?: boolean
  active: string
  dictionary: string | null
  typeId?: string
  close: () => void
}
type Tree = { children: Map<string, Tree>; entries: Entry[]; count: number }
const branch = (): Tree => ({ children: new Map(), entries: [], count: 0 })
function treeOf(entries: Entry[]) {
  const root = branch()
  for (const e of entries) {
    let node = root
    for (const part of e.path.split('/').slice(0, -1)) {
      if (!node.children.has(part)) node.children.set(part, branch())
      node = node.children.get(part)!
      node.count++
    }
    node.entries.push(e)
  }
  return root
}
function TreeItems({
  node,
  active,
  selectedPath,
  target,
  close,
  expanded,
}: {
  node: Tree
  active: string
  selectedPath: string[]
  target: string
  close: () => void
  expanded: boolean
}) {
  return (
    <>
      {[...node.children].map(([name, sub]) => {
        const current = name === selectedPath[0]
        return (
          <details key={name} open={current || expanded} className="folder">
            <summary>
              <ChevronRight size={14} className="caret" />
              <Folder size={16} className="closed" />
              <FolderOpen size={16} className="opened" />
              <span className="truncate">{name}</span>
              <small>{sub.count}</small>
            </summary>
            <div className="tree-children">
              <TreeItems
                node={sub}
                active={active}
                selectedPath={current ? selectedPath.slice(1) : []}
                target={target}
                close={close}
                expanded={expanded}
              />
            </div>
          </details>
        )
      })}
      {node.entries.map((e) => (
        <a
          href={eventLink(e.key, target)}
          key={e.key}
          title={e.key}
          aria-label={e.key}
          aria-current={active === e.key ? 'page' : undefined}
          onClick={close}
          className="nav-row"
        >
          <Zap size={14} />
          <span className="truncate">{e.key.split('::').at(-1) || e.key}</span>
        </a>
      ))}
    </>
  )
}

export function Navigation({ plan, active, dictionary, typeId, close, coverage }: NavProps) {
  const [target, setTarget] = useState('')
  const [status, setStatus] = useState('')
  const statuses = [...new Set(plan.events.map((e) => e.lifecycle.status || 'Unspecified'))]
  const rows = useMemo(
    () =>
      plan.events.filter(
        (e) =>
          (!target || e.targets.includes(target)) &&
          (!status || (e.lifecycle.status || 'Unspecified') === status),
      ),
    [plan, target, status],
  )
  const tree = useMemo(() => treeOf(rows), [rows])
  const activePath = rows.find((e) => e.key === active)?.path.split('/') ?? []
  const [problems, showProblems] = useState(false)
  const nav = useRef<HTMLElement>(null)
  useEffect(() => {
    const row = nav.current?.querySelector<HTMLElement>('[aria-current]')
    let parent = row?.closest('details')
    while (parent) {
      parent.open = true
      parent = parent.parentElement?.closest('details') || null
    }
    row?.scrollIntoView?.({ block: 'nearest' })
  }, [active, dictionary, typeId, coverage])
  return (
    <nav ref={nav} aria-label="Plan navigation" className="navigation">
      <div className="nav-scroll">
        {plan.coverageEnabled && (
          <a
            className="nav-row coverage-link"
            href="#coverage"
            aria-current={coverage ? 'page' : undefined}
            onClick={close}
          >
            <ChartNoAxesCombined size={17} />
            Coverage
          </a>
        )}
        <div className="nav-title">
          <Layers3 size={16} />
          Events<span>{rows.length}</span>
        </div>
        <div className="filters">
          <label>
            <select aria-label="Filter by target" value={target} onChange={(e) => setTarget(e.target.value)}>
              <option value="">All targets</option>
              {plan.targets.map((t) => (
                <option key={t}>{t}</option>
              ))}
            </select>
            <ChevronDown size={13} />
          </label>
          <label>
            <select aria-label="Filter by status" value={status} onChange={(e) => setStatus(e.target.value)}>
              <option value="">All statuses</option>
              {statuses.map((t) => (
                <option key={t}>{t}</option>
              ))}
            </select>
            <ChevronDown size={13} />
          </label>
        </div>
        <TreeItems
          node={tree}
          active={active}
          selectedPath={activePath}
          target={target}
          close={close}
          expanded={rows.length < 60}
        />
        {!rows.length && (
          <div className="nav-empty">
            No events{' '}
            {(target || status) && (
              <button
                className="text-link"
                onClick={() => {
                  setStatus('')
                  setTarget('')
                }}
              >
                Reset filters
              </button>
            )}
          </div>
        )}
        {plan.types ? (
          <TypeNav entries={plan.types} close={close} active={typeId} />
        ) : (
          <details className="dictionaries" open>
            <summary className="nav-title">
              <BookOpen size={16} />
              Dictionaries<span>{plan.dictionaries.length}</span>
              <ChevronRight size={14} className="caret" />
            </summary>
            {plan.dictionaries.map((d) => (
              <a
                key={d.name}
                title={d.name}
                className="nav-row"
                onClick={close}
                href={dictionaryLink(d.name)}
                aria-current={dictionary === d.name ? 'page' : undefined}
              >
                <FileJson2 size={15} />
                <span className="truncate">{d.name}</span>
              </a>
            ))}
            {!plan.dictionaries.length && <small className="nav-empty">No dictionaries</small>}
          </details>
        )}
      </div>
      <footer>
        {!!plan.warnings.length && (
          <button className="warnings" onClick={() => showProblems(true)}>
            {plan.warnings.length} plan {plan.warnings.length === 1 ? 'warning' : 'warnings'}
          </button>
        )}
        <span>Spec {plan.opentp}</span>
        <span>CLI {plan.cli}</span>
      </footer>
      {problems && (
        <Modal title="Plan warnings" close={() => showProblems(false)} className="drawer">
          <Problems issues={plan.warnings} />
        </Modal>
      )}
    </nav>
  )
}

const pageSize = 60

export function SearchPanel({ plan, close }: { plan: Plan; close: () => void }) {
  const [input, setInput] = useState('')
  const search = input.trim()
  const response = useRemote('search', plan.generation, search ? { q: search } : null, 120)
  const [cursor, setSelected] = useState(0)
  const field = useRef<HTMLInputElement>(null)
  const entries = useMemo(() => new Map(plan.events.map((e) => [e.key, e])), [plan])
  const results = useMemo(() => {
    const events = search ? (response?.data?.keys ?? []) : plan.events.map((e) => e.key)
    const dicts = search ? (response?.data?.dictionaries ?? []) : plan.dictionaries.map((e) => e.name)
    const types = search ? (response?.data?.types ?? []) : (plan.types ?? []).map((t) => t.id)
    const rows = [
      ...events.map((key) => ({
        key,
        href: eventLink(key),
        kind: 'Event',
        sub: label(entries.get(key)?.taxonomy.action ?? ''),
      })),
      ...dicts.map((key) => ({ key, href: dictionaryLink(key), kind: 'Dictionary', sub: '' })),
      ...types.map((key) => ({ key, href: typeLink(key), kind: 'Type', sub: '' })),
    ]
    if (search) rows.sort((a, b) => Number(b.key === search) - Number(a.key === search))
    return rows
  }, [plan, entries, response?.data, search])
  // Keep the entire ranking reachable, with a bounded number of DOM nodes.
  const selected = Math.max(0, Math.min(cursor, results.length - 1))
  const start = Math.floor(selected / pageSize) * pageSize
  const end = Math.min(start + pageSize, results.length)
  function changePage(next: boolean) {
    setSelected(next ? Math.min(start + pageSize, results.length - 1) : Math.max(0, start - pageSize))
    field.current?.focus()
  }
  const list = useRef<HTMLDivElement>(null)
  useEffect(() => {
    list.current?.querySelector('[aria-selected=true]')?.scrollIntoView?.({ block: 'nearest' })
  }, [selected, results])
  return (
    <Modal title="Search the plan" close={close} className="finder">
      <div className="search-box flex items-center gap-3">
        <Search size={20} />
        <input
          data-focus
          ref={field}
          autoComplete="off"
          autoCorrect="off"
          spellCheck="false"
          value={input}
          role="combobox"
          aria-label="Search reference"
          aria-expanded="true"
          aria-controls="suggestions"
          aria-activedescendant={results[selected] ? 'result-' + selected : undefined}
          onChange={(e) => {
            setInput(e.target.value)
            setSelected(0)
          }}
          onKeyDown={(e) => {
            if (!results.length) return
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault()
              setSelected((selected + results.length + (e.key === 'ArrowDown' ? 1 : -1)) % results.length)
            }
            if (e.key === 'PageDown' || e.key === 'PageUp') {
              e.preventDefault()
              changePage(e.key === 'PageDown')
            }
            if (e.key === 'Enter' && results[selected]) {
              e.preventDefault()
              location.hash = results[selected].href
              close()
            }
          }}
          placeholder={
            plan.types
              ? 'Search events, fields, values or types'
              : 'Search events, fields, values or dictionaries'
          }
        />
        {search && (
          <button
            className="icon-btn"
            aria-label="Clear search"
            onClick={() => {
              field.current?.focus()
              setInput('')
              setSelected(0)
            }}
          >
            <X size={15} />
          </button>
        )}
      </div>
      <div role="listbox" id="suggestions" ref={list} aria-label="Results" className="suggestions">
        {results.slice(start, end).map((r, i) => (
          <a
            key={r.href}
            role="option"
            tabIndex={-1}
            id={'result-' + (start + i)}
            aria-posinset={start + i + 1}
            aria-setsize={results.length}
            aria-selected={selected === start + i}
            href={r.href}
            onClick={close}
          >
            {r.kind === 'Event' ? <Zap size={16} /> : <BookOpen size={16} />}
            <div className="min-w-0 flex-1">
              <strong>{r.key}</strong>
              {r.sub && <small className="truncate">{r.sub}</small>}
            </div>
            <small>{r.kind}</small>
          </a>
        ))}
        {!results.length && (
          <p className="empty">
            {search && !response ? 'Searching…' : response?.error || 'No results found'}
          </p>
        )}
      </div>
      <footer>
        <span className="hidden sm:inline">↑ ↓ Navigate</span>
        <span>Enter to open</span>
        {results.length > pageSize ? (
          <div className="paging">
            <button
              type="button"
              aria-label="Previous results"
              disabled={!start}
              onClick={() => changePage(false)}
            >
              <ChevronLeft size={16} />
            </button>
            <span aria-live="polite">
              {start + 1}-{end} of {results.length}
            </span>
            <button
              type="button"
              aria-label="Next results"
              disabled={end === results.length}
              onClick={() => changePage(true)}
            >
              <ChevronRight size={16} />
            </button>
          </div>
        ) : (
          <span>Esc to close</span>
        )}
      </footer>
    </Modal>
  )
}
