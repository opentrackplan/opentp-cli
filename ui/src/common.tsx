import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Check, Copy, Link2, Monitor, Smartphone, Tablet, X } from 'lucide-react'
import type { Origin, Problem } from './api'

export function Logo() {
  return (
    <svg width="30" height="30" viewBox="0 0 32 32" fill="none" aria-hidden="true">
      <rect width="32" height="32" rx="7" fill="#2872ee" />
      <g stroke="white" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
        <path d="M10 8C8 8 7 9 7 11V14C7 15 6 16 5 16C6 16 7 17 7 18V21C7 23 8 24 10 24" />
        <path d="M22 8C24 8 25 9 25 11V14C25 15 26 16 27 16C26 16 25 17 25 18V21C25 23 24 24 22 24" />
        <path d="M12 16L15 19L20 13" />
      </g>
    </svg>
  )
}

export function CopyButton({
  value,
  label = 'Copy',
  link = false,
  compact = false,
  onFailure,
}: {
  value: string
  label?: string
  link?: boolean
  compact?: boolean
  onFailure?: () => void
}) {
  const [status, set] = useState('')
  useEffect(() => {
    if (!status) return
    const id = setTimeout(() => set(''), 1600)
    return () => clearTimeout(id)
  }, [status])
  const Icon = status === 'Copied' ? Check : link ? Link2 : Copy
  return (
    <button
      className="copy inline-flex items-center gap-1.5"
      aria-label={status || label}
      title={status || label}
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(value)
          set('Copied')
        } catch {
          set('Copy failed')
          onFailure?.()
        }
      }}
    >
      <Icon size={15} />{' '}
      <span className={compact ? 'sr-only' : undefined} aria-live="polite">
        {status || label}
      </span>
    </button>
  )
}
export function Device({ target }: { target: string }) {
  const Icon = /^(ios|android|mobile)/i.test(target) ? Smartphone : /tablet/i.test(target) ? Tablet : Monitor
  return <Icon size={16} aria-hidden="true" />
}
export function Source({ data }: { data: Origin }) {
  const path = data.segments
    .map((v, i) => (/^[\w-]+$/.test(v) ? (i ? '.' : '') + v : '[' + JSON.stringify(v) + ']'))
    .join('')
  return (
    <span className="source">
      <code>{data.file}</code> <code>{path}</code>
    </span>
  )
}
export function Modal({
  title,
  children,
  close,
  className = '',
}: {
  title: string
  children: ReactNode
  close: () => void
  className?: string
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const d = dialog.current!
    const focus = document.activeElement
    d.showModal()
    d.querySelector<HTMLElement>('[data-focus]')?.focus()
    return () => {
      d.close()
      if (focus instanceof HTMLElement && focus.isConnected) focus.focus({ preventScroll: true })
    }
  }, [])
  return (
    <dialog
      ref={dialog}
      className={className}
      aria-label={title}
      onCancel={close}
      onClick={(e) => {
        if (e.target === e.currentTarget) close()
      }}
    >
      <div className="modal-body">
        <div className="modal-heading flex items-center justify-between">
          <h2>{title}</h2>
          <button className="icon-btn" aria-label="Close" onClick={close}>
            <X size={19} />
          </button>
        </div>
        {children}
      </div>
    </dialog>
  )
}
export function Problems({ issues }: { issues: Problem[] }) {
  return (
    <ul className="problems">
      {issues.map((v, i) => (
        <li key={i}>
          <code>{v.file || 'opentp.yaml'}</code> {v.path} {v.rule && <b>{v.rule}</b>}
        </li>
      ))}
    </ul>
  )
}
