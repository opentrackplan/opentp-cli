// Production web app checks. Everything, including the API, comes from Rust.
import assert from 'node:assert/strict'
import { chromium, firefox, webkit } from 'playwright'
import { fixture, getCase, serve, write } from '../tests/compat/service.mjs'

const sample = fixture()
const login = 'events/auth/login.yaml'
const secret = 'PRIVATE_BROWSER_INPUT_X38'
const server = await serve(process.argv[2], sample.dir)
const url = server.address
const engine = { chromium, firefox, webkit }[process.env.OPENTP_BROWSER ?? 'chromium']
const errors = []
let browser
try {
  browser = await engine.launch({ channel: process.env.OPENTP_BROWSER_CHANNEL || undefined })
  const context = await browser.newContext({ viewport: { width: 1376, height: 840 }, colorScheme: 'light' })
  const page = await context.newPage()
  page.setDefaultTimeout(9000)
  const posts = []
  const urls = []
  page.on('pageerror', (err) => errors.push(err.message))
  page.on('request', (req) => {
    urls.push(req.url())
    if (req.method() === 'POST') posts.push(req.postData())
  })
  const button = (name) => page.getByRole('button', { name, exact: true })
  const heading = (name) => page.getByRole('heading', { name, exact: true })
  const match = () => button('Match hit').click()
  const input = page.getByLabel('JSON payload')
  async function verdict(name) {
    await page.locator('.verdict.' + name).waitFor()
    assert.equal((await page.locator('.verdict').textContent()).toLowerCase(), name)
  }
  for (let i = 0; i < 3; i++) {
    const res = await page.goto(url)
    assert.equal(res.status(), 200)
    await heading('auth::login').waitFor()
  }
  await button('Use dark theme').click()
  await button('Use light theme').waitFor()
  const panel = page.getByRole('region', { name: 'Tracking code' })
  const code = panel.locator('pre').first()
  await button('Copy tracking code').waitFor()
  assert.match(await code.innerText(), /analytics\.auth\.login/)
  await page.evaluate(() => {
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: async (value) => {
          window.copied = value
        },
      },
    })
  })
  await button('Copy tracking code').click()
  await panel.getByRole('button', { name: 'Copied' }).waitFor()
  assert.equal(await page.evaluate(() => window.copied), await code.innerText())
  await panel.getByRole('tab', { name: 'TypeScript' }).press('ArrowRight')
  await panel.getByRole('tab', { name: 'Kotlin', selected: true }).waitFor()
  await button('Copy tracking code').waitFor()
  assert.match(await code.innerText(), /userId = /)
  await button('Use light theme').click()
  await page.getByLabel('Payload version').selectOption('v1')
  await panel.getByRole('link', { name: 'View current version' }).waitFor()
  assert.equal(await button('Copy tracking code').count(), 0)
  await page.getByText('This version is deprecated.').waitFor()
  assert.match(page.url(), /version=v1/)
  await page.getByRole('link', { name: 'auth::partner', exact: true }).click()
  await heading('auth::partner').waitFor()
  await page.goBack()
  await heading('auth::login').waitFor()
  await page.getByText('This version is deprecated.').waitFor()
  await page.goForward()
  await heading('auth::partner').waitFor()
  await page.keyboard.press('Control+k')
  const search = page.getByRole('combobox', { name: 'Search reference' })
  await search.fill('auth::login')
  await page
    .getByRole('listbox')
    .getByRole('option')
    .first()
    .getByText('auth::login', { exact: true })
    .waitFor()
  await search.press('Enter')
  await heading('auth::login').waitFor()
  await button('Try a hit').click()
  await input.waitFor()
  const raw = JSON.stringify(
    { ...getCase('recognizedHits').expect.hits.find((v) => v.name === 'partner').hit, private: secret },
    null,
    2,
  )
  await input.fill(raw)
  await match()
  await verdict('matched')
  assert.equal(posts[0], raw)
  write(sample.dir, login, getCase('widenedHits').files[login])
  await page.getByText(/Plan changed/).waitFor()
  assert.equal(await page.locator('.verdict').count(), 0)
  assert.equal(posts.length, 1)
  await match()
  await verdict('ambiguous')
  assert.equal(await page.locator('.results article').count(), 3)
  await page.getByText('session_id', { exact: true }).last().waitFor()
  await page.getByLabel('Current only').check()
  await match()
  await verdict('ambiguous')
  assert.equal(await page.locator('.results article').count(), 2)
  await page.locator('.results').getByRole('link', { name: 'session_id' }).click()
  await page.locator('details.field[open]').getByText('Field sources').waitFor()
  assert.match(page.url(), /field=session_id/)
  await page.locator('.pairs').getByText('events/auth/partner.yaml', { exact: true }).waitFor()
  await page.locator('.pairs').getByText('auth::login needs user_id, session_id', { exact: true }).waitFor()
  await button('Replay in Try a hit').click()
  await match()
  await verdict('ambiguous')
  assert.equal(await page.locator('.badge.invalid').count(), 3)
  await button('Clear').click()
  assert.equal(await input.inputValue(), '')
  const duplicate = String.raw`{"code":"hidden","\u0063ode":1}`
  await input.fill(duplicate)
  await match()
  await page.getByText('Duplicate field in JSON hit', { exact: true }).waitFor()
  assert.equal(posts.at(-1), duplicate)
  await input.fill(raw)
  const count = posts.length
  write(sample.dir, login, 'event: [')
  await page.getByText(/Matching is paused/).waitFor()
  assert.equal(await button('Copy tracking code').count(), 0)
  assert.equal(await button('Match hit').isDisabled(), true)
  write(sample.dir, login, getCase('recognizedHits').files[login])
  await page.getByText(/Plan changed/).waitFor()
  assert.equal(posts.length, count)
  await match()
  await verdict('matched')
  await page.keyboard.press('Escape')
  await page.getByRole('dialog').waitFor({ state: 'detached' })
  await button('Try a hit').click()
  assert.equal(await input.inputValue(), '')
  await button('Close').click()
  assert.ok(urls.every((u) => u.startsWith(url + '/') && !u.includes(secret)))
  const stored = await page.evaluate(async () =>
    JSON.stringify([localStorage, sessionStorage, history.state, await caches.keys(), location.href]),
  )
  assert.ok(!stored.includes(secret))
  assert.ok(
    !(await page
      .locator('body')
      .innerText()
      .then((s) => s.includes(secret))),
  )
  await page.setViewportSize({ width: 390, height: 820 })
  await button('Open navigation').click()
  await page.getByRole('dialog').getByRole('link', { name: 'auth::partner' }).click()
  await heading('auth::partner').waitFor()
  await button('Copy tracking code').waitFor()
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  await button('Try example').click()
  await match()
  await verdict('matched')
  await button('Close').click()
  await page.setViewportSize({ width: 1280, height: 845 })
  const edited = structuredClone(getCase('recognizedHits').files[login])
  edited.event.aliases = [{ key: 'old::login' }]
  edited.event.key = 'auth::login.+(A&B)'
  edited.event.payload.v1.schema.method.enum.push('Купить')
  edited.event.payload.v2.meta = { changes: ['<img src=x onerror=alert(1)>'] }
  write(sample.dir, login, edited)
  await page.getByRole('link', { name: edited.event.key }).waitFor()
  await button('Search the plan').click()
  await search.fill('купить')
  await page.getByRole('listbox').getByRole('option').getByText(edited.event.key, { exact: true }).waitFor()
  await search.fill('old::login')
  await page
    .getByRole('listbox')
    .getByRole('option')
    .first()
    .getByText(edited.event.key, { exact: true })
    .waitFor()
  await search.press('Enter')
  await heading(edited.event.key).waitFor()
  assert.equal(new URLSearchParams(new URL(page.url()).hash.slice(1)).get('event'), edited.event.key)
  await page.reload()
  await heading(edited.event.key).waitFor()
  assert.equal(await page.locator('img').count(), 0)
  await page.goto(url + '/#event=missing')
  await page.getByText('Unknown event', { exact: true }).waitFor()
  // Populate a second page and check the production keyboard/focus behavior.
  for (let n = 0; n < 61; n++) {
    const key = 'sample_' + String(n).padStart(2, '0')
    write(sample.dir, `events/auth/${key}.yaml`, {
      opentp: '2026-11',
      event: { key, payload: { schema: { event_name: { value: key } } } },
    })
  }
  await page.reload()
  await page.getByText('Unknown event', { exact: true }).waitFor()
  await page.setViewportSize({ width: 375, height: 720 })
  await button('Search the plan').click()
  await page.getByText('1-60 of 63', { exact: true }).waitFor()
  await search.press('PageDown')
  await page.getByText('61-63 of 63', { exact: true }).waitFor()
  assert.equal(await page.getByRole('option').count(), 3)
  await button('Previous results').click()
  await page.getByText('1-60 of 63', { exact: true }).waitFor()
  assert.equal(await search.evaluate((el) => el === document.activeElement), true)
  await search.press('ArrowUp')
  const last = page.getByRole('option', { selected: true })
  assert.equal(await last.getAttribute('aria-posinset'), '63')
  const lastKey = await last.locator('strong').innerText()
  await search.press('Enter')
  await heading(lastKey).waitFor()
  assert.deepEqual(errors, [])
  console.log(
    `${engine.name()} passed navigation, history, mobile, theme, search, replay, reload and privacy checks`,
  )
} finally {
  await browser?.close()
  const log = await server.stop()
  sample.dispose()
  assert.ok(!log.includes(secret))
}
