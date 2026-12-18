import { Fragment, useId, useRef, useState } from 'react'
import { ChevronRight, CodeXml } from 'lucide-react'
import { endpoint, eventLink, useRemote, type Language, type Snippet, type Version } from './api'
import { CopyButton } from './common'

const titles = { ts: 'TypeScript', kotlin: 'Kotlin', swift: 'Swift' }
const languages = Object.keys(titles) as Language[]
const explanation = {
  chooseRun: 'Select a configured run to see its call.',
  unsupportedBinding: 'This client cannot use the configured tracker.',
  invalidSymbols: 'Resolve the generated name conflicts to see a call.',
  protectedInput: 'A required argument is protected. Supply it in your application.',
  noSafeExample: 'Add a valid example for each required field shown here.',
  tooLarge: 'This call is too large to preview.',
}

// Remember only a language for the lifetime of this page. Never store source or inputs.
let lastLanguage: Language = 'ts'

function Code({ text, label }: { text: string; label: string }) {
  const block = useRef<HTMLElement>(null)
  function selectText() {
    const selection = window.getSelection()
    if (block.current && selection) selection.selectAllChildren(block.current)
  }
  const content = text.startsWith('import ')
    ? text.split('.').map((word, i) => (
        <Fragment key={i}>
          {i > 0 && (
            <>
              .<wbr />
            </>
          )}
          {word}
        </Fragment>
      ))
    : text
        .split(/("(?:[^"\\]|\\.)*"|\b(?:true|false|-?\d+(?:\.\d+)?)\b|[A-Za-z_]\w*(?=\())/gu)
        .map((part, i) =>
          i % 2 ? (
            <span key={i} className={part.startsWith('"') ? 'string-token' : 'symbol'}>
              {part}
            </span>
          ) : (
            part
          ),
        )
  return (
    <div className="snippet">
      <pre tabIndex={0}>
        <code ref={block}>{content}</code>
      </pre>
      <CopyButton compact value={text} label={label} onFailure={selectText} />
    </div>
  )
}

type Props = { event: string; target: string; generation: number; version: Version }

function ClientCall({ event, target, generation, version }: Props) {
  const id = useId()
  const [picked, pick] = useState<Language>()
  const [run, setRun] = useState('')
  const [previous] = useState(lastLanguage)
  const args = { key: event, target }
  const initial = useRemote<Snippet>(picked ? null : endpoint('snippet', generation, args))
  const language = picked ?? (initial?.data?.preferred ? initial.data.language : previous)
  const request = picked || (initial?.data && language !== initial.data.language) || run
  const url = request ? endpoint('snippet', generation, { ...args, language, ...(run && { run }) }) : null
  const selected = useRemote<Snippet>(url)
  const result = url ? selected : initial
  const data = result?.data
  function select(lang: Language) {
    lastLanguage = lang
    pick(lang)
    setRun('')
  }
  const matches =
    data &&
    data.generation === generation &&
    data.key === event &&
    data.target === target &&
    data.version === version.id &&
    data.language === language
  return (
    <>
      <div className="languages" role="tablist" aria-label="Client language">
        {languages.map((lang, index) => (
          <button
            key={lang}
            id={id + lang}
            role="tab"
            aria-controls={id}
            aria-selected={lang === language}
            tabIndex={lang === language ? 0 : -1}
            onClick={() => select(lang)}
            onKeyDown={(e) => {
              const next = {
                ArrowRight: index + 1,
                ArrowLeft: index - 1,
                Home: 0,
                End: languages.length - 1,
              }[e.key]
              if (next === undefined) return
              e.preventDefault()
              const name = languages[(next + languages.length) % languages.length]
              select(name)
              document.getElementById(id + name)?.focus()
            }}
          >
            {titles[lang]}
          </button>
        ))}
      </div>
      <div id={id} role="tabpanel" aria-labelledby={id + language} aria-busy={!result}>
        {!result ? (
          <p>Loading call...</p>
        ) : !matches ? (
          <p role="status">Call unavailable for this revision.</p>
        ) : (
          <>
            {data.runs.length > 1 && (
              <select
                aria-label="Generator run"
                value={data.run ?? ''}
                onChange={(e) => setRun(e.target.value)}
              >
                <option disabled value="">
                  Select a run
                </option>
                {data.runs.map((i) => (
                  <option key={i} value={i}>
                    {titles[language]} · run[{i}]
                  </option>
                ))}
              </select>
            )}
            {data.status !== 'ready' ? (
              <p role="status">
                {explanation[data.status]}
                {data.status === 'noSafeExample' &&
                  data.fields.map((field) => <code key={field}> {field}</code>)}
              </p>
            ) : (
              <>
                <Code key={data.code} text={data.code} label="Copy tracking code" />
                {data.imports.length > 0 && (
                  <details>
                    <summary>
                      <ChevronRight size={14} /> Required imports
                    </summary>
                    <Code key={data.imports.join('\n')} text={data.imports.join('\n')} label="Copy imports" />
                  </details>
                )}
                <p>
                  {data.run == null ? (
                    <>
                      Default <code>generate {language}</code>
                    </>
                  ) : (
                    <>
                      Configured <code>run[{data.run}]</code>
                    </>
                  )}
                  . Initialize <code>analytics</code> first.
                </p>
              </>
            )}
          </>
        )}
      </div>
    </>
  )
}

export function TrackingCode(props: Props) {
  return (
    <section className="tracking" aria-label="Tracking code">
      <h3>
        <CodeXml size={16} />
        Tracking code
      </h3>
      {props.version.current ? (
        <ClientCall {...props} />
      ) : (
        <p>
          Generated clients use the current payload.{' '}
          <a href={eventLink(props.event, props.target)}>View current version</a>
        </p>
      )}
    </section>
  )
}
