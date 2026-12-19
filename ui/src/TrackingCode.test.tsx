import { render } from './testSource'
import { screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, it, vi } from 'vitest'
import { TrackingCode } from './TrackingCode'
import { eventLink, type Snippet } from './api'

const props = {
  event: 'auth::login',
  target: 'android',
  generation: 3,
  version: {
    id: 'v2',
    current: true,
    deprecated: false,
    aliases: [],
    changes: null,
    fields: [],
    example: '{}',
    withheld: false,
  },
}
const sample: Snippet = {
  key: props.event,
  target: props.target,
  generation: 3,
  version: 'v2',
  language: 'kotlin',
  preferred: true,
  run: 2,
  runs: [2],
  status: 'ready',
  imports: ['import client.Analytics.AuthLogin.AuthMethod'],
  code: 'analytics.auth.login(authMethod = AuthMethod.EMAIL)',
}
const stub = (respond: (query: URLSearchParams) => unknown) =>
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string) => {
      const data = await respond(new URL(url, location.origin).searchParams)
      return new Response(JSON.stringify(data))
    }),
  )
const copy = () => screen.findByRole('button', { name: 'Copy tracking code' })

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('copies exactly one call or its imports, renders text safely and retains keyboard focus', async () => {
  const user = userEvent.setup()
  const swift = 'analytics.auth.login(authMethod: "<img src=x>")'
  stub((q) =>
    q.get('language') === 'swift'
      ? { ...sample, language: 'swift', runs: [], run: undefined, imports: [], code: swift }
      : sample,
  )
  const { container } = render(<TrackingCode {...props} />)
  expect(screen.getByText('Loading call...')).toBeVisible()
  await user.click(await copy())
  expect(await navigator.clipboard.readText()).toBe(sample.code)
  expect(screen.getByRole('button', { name: 'Copied' })).toBeVisible()
  await user.click(screen.getByText('Required imports'))
  expect(container.querySelector('details code')?.textContent).toBe(sample.imports[0])
  expect(container.querySelector('details wbr')).not.toBeNull()
  await user.click(screen.getByRole('button', { name: 'Copy imports' }))
  expect(await navigator.clipboard.readText()).toBe(sample.imports[0])
  const tab = screen.getByRole('tab', { name: 'Kotlin', selected: true })
  tab.focus()
  await user.keyboard('{ArrowRight}')
  expect(screen.getByRole('tab', { name: 'Swift', selected: true })).toHaveFocus()
  const button = await copy()
  expect(container.querySelector('img')).toBeNull()
  expect(screen.getByRole('tabpanel')).toHaveTextContent(swift)
  expect(screen.getByRole('tabpanel')).toHaveTextContent('generate swift')
  vi.spyOn(navigator.clipboard, 'writeText').mockRejectedValue(new Error('denied'))
  await user.click(button)
  expect(await screen.findByRole('button', { name: 'Copy failed' })).toBeVisible()
  expect(getSelection()?.toString()).toBe(swift)
})

it('keeps target and generation fixed when selecting a configured run', async () => {
  const user = userEvent.setup()
  stub((q) =>
    q.has('run')
      ? { ...sample, runs: [2, 4], run: 4 }
      : { ...sample, runs: [2, 4], run: undefined, status: 'chooseRun' },
  )
  render(<TrackingCode {...props} />)
  await user.selectOptions(await screen.findByLabelText('Generator run'), '4')
  expect(await copy()).toBeEnabled()
  expect(fetch).toHaveBeenLastCalledWith(
    '/api/snippet?generation=3&key=auth%3A%3Alogin&target=android&language=kotlin&run=4',
    expect.objectContaining({ signal: expect.anything() }),
  )
})

it('never offers an old call after a revision change, a protected argument or historical navigation', async () => {
  stub((q) => (q.get('generation') === '5' ? { ...sample, generation: 5, status: 'protectedInput' } : sample))
  const { rerender } = render(<TrackingCode {...props} />)
  await copy()
  rerender(<TrackingCode {...props} generation={4} />)
  expect(screen.queryByRole('button', { name: 'Copy tracking code' })).toBeNull()
  expect(await screen.findByText(/Call unavailable/)).toBeVisible()
  rerender(<TrackingCode {...props} generation={5} />)
  expect(await screen.findByText(/argument is protected/)).toBeVisible()
  rerender(<TrackingCode {...props} version={{ ...props.version, current: false }} />)
  expect(screen.getByRole('link')).toHaveAttribute('href', eventLink(props.event, props.target))
  expect(fetch).toHaveBeenCalledTimes(3)
})

it('drops a pending request when switching targets', async () => {
  let finish!: (data: Snippet) => void
  stub((q) =>
    q.get('target') === 'ios'
      ? { ...sample, target: 'ios', language: 'swift', code: 'newClient()' }
      : new Promise<Snippet>((resolve) => {
          finish = resolve
        }),
  )
  const { rerender } = render(<TrackingCode {...props} />)
  await waitFor(() => expect(fetch).toHaveBeenCalledOnce())
  rerender(<TrackingCode {...props} key="ios" target="ios" />)
  await copy()
  finish(sample)
  await waitFor(() => expect(screen.getByRole('tabpanel')).toHaveTextContent('newClient()'))
  expect(screen.getByRole('tabpanel')).not.toHaveTextContent('AuthMethod.EMAIL')
})

it('lists the missing public inputs as text without a copy action', async () => {
  stub(() => ({
    ...sample,
    status: 'noSafeExample',
    fields: ['dimension_1', '<img src=x>'],
  }))
  const { container } = render(<TrackingCode {...props} />)
  expect(await screen.findByRole('status')).toHaveTextContent('dimension_1')
  expect(screen.getByRole('status')).toHaveTextContent('<img src=x>')
  expect(container.querySelector('img')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Copy tracking code' })).toBeNull()
  expect(screen.getByRole('tabpanel')).not.toHaveTextContent('AuthMethod.EMAIL')
})
