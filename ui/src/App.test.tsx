import { render } from './testSource'
import { render as mount, screen, within, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { eventLink, ReferenceContext, type ReferenceSource, type Plan } from './api'
import { Navigation, SearchPanel } from './Navigation'
import TryHit from './TryHit'
import App from './App'

const plan: Plan = {
  info: { title: 'Review', version: '1' },
  generation: 11,
  opentp: '2026-11',
  cli: '0.17.0',
  targets: ['web', 'ios'],
  taxonomy: [],
  warnings: [],
  dictionaries: [{ name: 'a/b', type: 'string', count: 1 }],
  events: [
    {
      key: 'auth::login',
      path: 'a/login.yaml',
      file: 'events/a/login.yaml',
      taxonomy: {},
      lifecycle: { status: 'active' },
      aliases: [],
      targets: ['web'],
    },
    {
      key: 'shop::buy',
      path: 'b/buy.yaml',
      file: 'events/b/buy.yaml',
      taxonomy: { action: '<b>Buy</b>' },
      lifecycle: { status: 'draft' },
      aliases: [],
      targets: ['ios'],
    },
  ],
}
const mock = (data: unknown, status = 200) =>
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response(JSON.stringify(data), { status })),
  )
afterEach(() => {
  vi.unstubAllGlobals()
  location.hash = ''
})

it('round trips literal segments in links, including the version sentinel', () => {
  const parts = ['+% &=#/? ::', 'web', '__unversioned__', 'a.b&c']
  expect([
    ...new URLSearchParams(eventLink(...(parts as [string, string, string, string])).slice(1)).values(),
  ]).toEqual(parts)
  expect(eventLink('key', 'web', null)).not.toContain('version')
})

it('combines target and lifecycle filters and resets an empty list', async () => {
  const user = userEvent.setup()
  render(<Navigation plan={plan} active="auth::login" dictionary={null} close={vi.fn()} />)
  expect(screen.getByRole('link', { name: 'auth::login' })).toHaveAttribute('aria-current', 'page')
  await user.selectOptions(screen.getByLabelText('Filter by target'), 'ios')
  expect(screen.queryByRole('link', { name: 'auth::login' })).toBeNull()
  await user.selectOptions(screen.getByLabelText('Filter by status'), 'active')
  await user.click(screen.getByText('Reset filters'))
  expect(screen.getByRole('link', { name: 'shop::buy' })).toBeVisible()
  expect(screen.getByRole('link', { name: 'a/b' })).toHaveAttribute('href', '#dictionary=a%2Fb')
})

it('renders text safely, reports missing search results, and navigates with the keyboard', async () => {
  const user = userEvent.setup()
  const close = vi.fn()
  mock({ keys: [], dictionaries: [] })
  render(<SearchPanel plan={plan} close={close} />)
  const input = screen.getByRole('combobox')
  expect(input).toHaveFocus()
  expect(screen.getByText('<b>Buy</b>')).toBeVisible()
  await user.type(input, 'none')
  expect(await screen.findByText('No results found')).toBeVisible()
  await user.clear(input)
  await user.keyboard('{ArrowDown}{Enter}')
  expect(location.hash).toEqual(eventLink('shop::buy'))
  expect(close).toHaveBeenCalledOnce()
})

it('preserves the original JSON bytes, shows every match and invalidates without resubmitting', async () => {
  const user = userEvent.setup()
  const rows = plan.events.map(({ key }, i) => ({
    key,
    version: null,
    current: true,
    validation: i ? 'valid' : 'invalid',
    issues: i ? [] : [{ segments: ['a.b', 1], code: 'enum' }],
    skippedChecks: [],
    extraCount: i + 1,
  }))
  mock({
    matches: rows,
    target: 'web',
    generation: plan.generation,
    outcome: 'ambiguous',
    recognizedKeys: 2,
    validKeys: 1,
  })
  const raw = '{"x":1, "x":9007199254740993}'
  const trial = { raw, target: 'web', generation: 11 }
  const view = render(<TryHit plan={plan} trial={trial} close={vi.fn()} />)
  await user.click(screen.getByText('Match hit'))
  expect(fetch).toHaveBeenCalledWith(
    '/api/match?generation=11&target=web&currentOnly=false',
    expect.objectContaining({ body: raw, method: 'POST', credentials: 'omit', cache: 'no-store' }),
  )
  const results = await screen.findByRole('region', { name: 'Match results' })
  expect(within(results).getAllByRole('article')).toHaveLength(2)
  expect(results).toHaveTextContent('1 extra field')
  expect(results).not.toHaveTextContent('1 extra fields')
  expect(results).toHaveTextContent('2 extra fields')
  expect(within(results).getByText('["a.b"][1]').closest('a')).toHaveAttribute(
    'href',
    eventLink('auth::login', 'web', null, 'a.b', ['a.b', 1]),
  )
  view.rerender(<TryHit plan={{ ...plan, generation: 12 }} trial={trial} close={vi.fn()} />)
  expect(screen.queryByText('ambiguous')).not.toBeInTheDocument()
  expect(screen.getByText(/Plan changed/)).toBeVisible()
  expect(fetch).toHaveBeenCalledOnce()
  await user.click(screen.getByText('Clear'))
  expect(screen.getByLabelText('JSON payload')).toHaveValue('')
  view.rerender(<TryHit trial={trial} close={vi.fn()} />)
  expect(screen.getByText('Match hit')).toBeDisabled()
})

it('never shows the previous plan on an invalid load', async () => {
  mock({ error: 'Invalid plan', issues: [{ file: 'event.yaml', path: 'event.payload' }] }, 422)
  render(<App />)
  await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('Invalid plan'))
  expect(screen.getByText('Try a hit')).toBeDisabled()
  expect(screen.queryByRole('navigation')).toBeNull()
})

it('keeps every event and dictionary reachable across search pages', async () => {
  const events = Array.from({ length: 80 }, (_, i) => ({ ...plan.events[0], key: 'event-' + i }))
  const dictionaries = Array.from({ length: 41 }, (_, i) => ({ ...plan.dictionaries[0], name: 'dict-' + i }))
  const user = userEvent.setup()
  mock({ keys: events.map((e) => e.key), dictionaries: dictionaries.map((d) => d.name) })
  render(<SearchPanel plan={{ ...plan, events, dictionaries }} close={vi.fn()} />)
  const input = screen.getByRole('combobox')
  expect(screen.getByText('1-60 of 121')).toBeVisible()
  expect(screen.getByRole('button', { name: 'Previous results' })).toBeDisabled()
  await user.keyboard('{PageDown}')
  expect(screen.getByText('event-60').closest('a')).toHaveAttribute('aria-selected', 'true')
  await user.click(screen.getByRole('button', { name: 'Next results' }))
  expect(input).toHaveFocus()
  expect(screen.getByText('121-121 of 121')).toBeVisible()
  expect(screen.getByRole('button', { name: 'Next results' })).toBeDisabled()
  await user.keyboard('{ArrowUp}')
  expect(screen.getByText('dict-39').closest('a')).toHaveAttribute('aria-selected', 'true')
  await user.keyboard('{ArrowDown}{ArrowDown}')
  expect(screen.getByText('event-0').closest('a')).toHaveAttribute('aria-selected', 'true')
  await user.type(input, 'dict-40')
  expect((await screen.findByText('dict-40')).closest('a')).toHaveAttribute('aria-posinset', '1')
  await user.keyboard('{Enter}')
  expect(location.hash).toEqual('#dictionary=dict-40')
})
it('loads and searches a snapshot without contacting a local server', async () => {
  const user = userEvent.setup()
  vi.stubGlobal('fetch', vi.fn())
  const source: ReferenceSource = {
    kind: 'snapshot',
    label: 'Offline',
    plan: { ...plan, events: [], dictionaries: [] },
    read: vi.fn().mockResolvedValue({ keys: [], dictionaries: [] }),
    match: vi.fn(),
  }
  mount(
    <ReferenceContext.Provider value={source}>
      <App />
    </ReferenceContext.Provider>,
  )
  expect(screen.getByText('Offline')).toBeVisible()
  expect(screen.getByText('No events in this plan yet.')).toBeVisible()
  await user.keyboard('{Control>}k{/Control}')
  await user.type(within(screen.getByRole('dialog')).getByRole('combobox'), 'example')
  await waitFor(() =>
    expect(source.read).toHaveBeenCalledWith(
      'search',
      plan.generation,
      expect.objectContaining({ q: 'example' }),
      expect.any(AbortSignal),
    ),
  )
  expect(fetch).not.toHaveBeenCalled()
})
