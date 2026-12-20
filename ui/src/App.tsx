import { useEffect, useRef, useState } from 'react'
import { AlertCircle, Menu, Moon, Play, Search, Sun } from 'lucide-react'
import { useHash, usePlan, useSource, type Trial } from './api'
import { Logo, Modal, Problems } from './common'
import { Navigation, SearchPanel } from './Navigation'
import { DictionaryView, Reference } from './Reference'
import { TypeView } from './Types'
import TryHit from './TryHit'
import { Coverage } from './Coverage'

export default function App() {
  const { plan, error } = usePlan()
  const source = useSource()
  const route = useHash()
  const [trial, setTrial] = useState<Trial>()
  const [search, setSearch] = useState(false)
  const [menu, setMenu] = useState(false)
  const [dark, setDark] = useState(
    () =>
      source.kind === 'snapshot' || (window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false),
  )
  const main = useRef<HTMLElement>(null)
  const active = route.get('event') ?? plan?.events[0]?.key ?? ''
  const dictionary = route.get('dictionary') ?? (!active ? plan?.dictionaries[0]?.name : null) ?? null
  const typeId = route.get('type') ?? (!active ? plan?.types?.[0]?.id : undefined)
  const showCoverage = !!plan?.coverageEnabled && route.has('coverage')
  const selectedTarget = route.get('target')
  const target =
    selectedTarget && plan?.targets.includes(selectedTarget)
      ? selectedTarget
      : (plan?.events.find((e) => e.key === active)?.targets[0] ?? plan?.targets[0] ?? '')
  useEffect(() => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  }, [dark])
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k' && plan && !trial) {
        e.preventDefault()
        setMenu(false)
        setSearch(true)
      }
    }
    function clear() {
      setTrial(undefined)
    }
    window.addEventListener('keydown', key)
    window.addEventListener('pagehide', clear)
    return () => {
      window.removeEventListener('keydown', key)
      window.removeEventListener('pagehide', clear)
    }
  }, [plan, trial])
  useEffect(() => {
    if (main.current) main.current.scrollTop = 0
    document.title = `${showCoverage ? 'Coverage' : typeId || dictionary || active || 'Reference'} · OpenTrackPlan`
  }, [active, typeId, dictionary, showCoverage])
  const closeNav = () => setMenu(false)
  const nav = plan && (
    <Navigation
      plan={plan}
      coverage={showCoverage}
      active={dictionary || typeId || showCoverage ? '' : active}
      typeId={typeId}
      dictionary={dictionary}
      close={closeNav}
    />
  )
  return (
    <>
      <header className="top">
        <button
          className="icon-btn mobile-only"
          aria-label="Open navigation"
          disabled={!plan}
          onClick={() => setMenu(true)}
        >
          <Menu size={21} />
        </button>
        <a href="#" className="brand">
          <Logo />
          <span>OpenTrackPlan</span>
        </a>
        {plan && (
          <div className="project">
            <span className="truncate" title={plan.info.title}>
              {plan.info.title}
            </span>
            <small>{plan.info.version}</small>
          </div>
        )}
        <div className="top-tools">
          <button
            className="search-trigger"
            aria-label="Search the plan"
            aria-keyshortcuts="Control+k Meta+k"
            disabled={!plan}
            onClick={() => setSearch(true)}
          >
            <Search size={16} /> <span>Search events, fields, values…</span>
            <kbd>{/Mac/.test(navigator.platform) ? '⌘' : 'Ctrl'} K</kbd>
          </button>
          {source.kind === 'snapshot' ? (
            <span className="live">{source.label}</span>
          ) : (
            <span className="live" title="Local server with live reload" data-live={!!plan}>
              {plan ? 'Live' : error ? 'Paused' : 'Loading'}
            </span>
          )}
          <button
            className="icon-btn"
            aria-label={dark ? 'Use light theme' : 'Use dark theme'}
            onClick={() => setDark(!dark)}
          >
            {dark ? <Sun size={18} /> : <Moon size={18} />}
          </button>
          <button
            disabled={!plan}
            className="primary"
            onClick={() => plan && setTrial({ target, raw: '', generation: plan.generation })}
          >
            <Play size={14} />
            Try a hit
          </button>
        </div>
      </header>
      <div className="shell">
        {nav && <div className="desktop-nav">{nav}</div>}
        <main ref={main}>
          {error ? (
            <section className="problem-screen" role="alert">
              <AlertCircle size={28} />
              <h1>{error.status ? 'Plan unavailable' : 'Reconnecting'}</h1>
              <p>{error.message}</p>
              <Problems issues={error.issues} />
            </section>
          ) : !plan ? (
            <p className="empty" role="status">
              Loading reference…
            </p>
          ) : showCoverage ? (
            <Coverage key={plan.generation} plan={plan} />
          ) : typeId ? (
            <TypeView key={JSON.stringify([plan.generation, typeId])} id={typeId} plan={plan} />
          ) : dictionary ? (
            <DictionaryView key={dictionary} name={dictionary} plan={plan} />
          ) : active ? (
            <Reference plan={plan} eventKey={active} route={route} onTry={setTrial} />
          ) : (
            <section className="empty">
              <h1>{plan.info.title}</h1>
              <p>No events in this plan yet.</p>
            </section>
          )}
        </main>
      </div>
      {menu && plan && (
        <Modal title="Browse plan" className="drawer mobile-nav" close={closeNav}>
          {nav}
        </Modal>
      )}
      {search && plan && <SearchPanel plan={plan} close={() => setSearch(false)} />}
      {trial && <TryHit trial={trial} plan={plan} close={() => setTrial(undefined)} />}
    </>
  )
}
