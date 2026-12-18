// Exercise the actual embedded assets and their read-only Rust API together.
import assert from 'node:assert/strict'
import { appendFileSync, cpSync, mkdtempSync, rmSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { setTimeout as wait } from 'node:timers/promises'
import { join } from 'node:path'
import { chromium, firefox, webkit } from 'playwright'
import { serve } from '../tests/compat/service.mjs'

const dir = mkdtempSync(join(tmpdir(), 'opentp-coverage-'))
const src = new URL('../tests/data/silver/', import.meta.url)
cpSync(new URL('plan/', src), dir, { recursive: true })
cpSync(new URL('silver.jsonl', src), join(dir, 'silver.jsonl'))
const settings = join(dir, 'opentp.cli.yaml')
cpSync(new URL('coverage.example.yaml', src), settings)
const secret = 'NEVER_RETURN_THIS'
const binary = process.argv[2]
const engine = { chromium, firefox, webkit }[process.env.OPENTP_BROWSER ?? 'chromium']
let browser, server
async function settled(load) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const value = await load()
    if (value.status !== 'starting' && value.status !== 'running') return value
    await wait(50)
  }
  throw new Error('Coverage did not settle on the finite test source')
}
const errors = []
const logs = []
try {
  server = await serve(binary, dir)
  assert.equal((await fetch(server.address + '/api/coverage')).status, 404)
  assert.equal((await fetch(server.address + '/api/coverage/events')).status, 404)
  assert.equal((await (await fetch(server.address + '/api/plan')).json()).coverageEnabled, undefined)
  logs.push(await server.stop())
  server = await serve(binary, dir, ['--coverage', join(dir, 'silver.jsonl'), '--workers', '1'])
  const base = server.address
  const get = async (path, code = 200, options = {}) => {
    const response = await fetch(base + '/api/' + path, options)
    const raw = await response.text()
    assert.equal(response.status, code, raw.slice(0, 200))
    assert.equal(response.headers.get('cache-control'), 'no-store')
    assert.ok(!raw.includes(secret) && !raw.includes(dir))
    return JSON.parse(raw)
  }
  const plan = await get('plan')
  assert.equal(plan.coverageEnabled, true)
  const generation = plan.generation
  const report = await settled(() => get('coverage'))
  assert.equal(report.status, 'complete')
  assert.equal(report.events, undefined)
  assert.equal(report.traffic.records, 16)
  assert.equal(report.source.type, 'jsonl')
  assert.equal(report.source.workers, 1)
  assert.equal(report.source.linesRead, 16)
  assert.equal(report.diagnostics.unseenPairs, 1)
  assert.equal(report.coverage.pairs.covered, 4)
  const params = 'coverage/events?generation=' + generation + '&sequence=' + report.run.sequence
  assert.equal((await get(params + '&target=web&filter=uncovered')).total, 1)
  assert.equal((await get(params + '&filter=problems')).total, 4)
  assert.equal((await get(params + '&filter=excluded')).total, 1)
  const found = await get(params + '&q=login')
  assert.equal(found.events.filter((e) => e.key === 'auth::login').length, 3)
  assert.deepEqual(new Set(found.events.map((e) => e.key)), new Set((await get('search?q=login')).keys))
  assert.equal((await get(params + '&limit=2&offset=2')).events.length, 2)
  await get(params + '&limit=101', 400)
  await get(params + '&scope=window', 400)
  await get(params + '&filter=foo', 400)
  await get('coverage/events', 409)
  await get('coverage/events?generation=' + generation + '&sequence=0', 409)
  await get('coverage?generation=0', 409)
  await get('coverage', 403, { headers: { Origin: 'https://unrelated.invalid' } })
  await get('coverage', 405, { method: 'POST' })

  browser = await engine.launch({ channel: process.env.OPENTP_BROWSER_CHANNEL || undefined })
  const page = await browser.newPage({ viewport: { width: 1376, height: 900 }, colorScheme: 'dark' })
  page.setDefaultTimeout(7500)
  page.on('pageerror', (err) => errors.push(err.message))
  page.on('console', (message) => logs.push(message.text()))
  page.on('request', (req) => {
    logs.push(req.url())
    assert.ok(req.url().startsWith(base + '/'))
  })
  await page.goto(base)
  await page
    .getByRole('region', { name: 'Observed coverage' })
    .getByText('Covered', { exact: true })
    .first()
    .waitFor()
  const nav = page.getByRole('link', { name: 'Coverage', exact: true })
  await nav.focus()
  await page.keyboard.press('Enter')
  await page.getByRole('heading', { name: 'Coverage', exact: true }).waitFor()
  const rows = page.locator('.cv-list details')
  await rows.nth(9).waitFor()
  const visible = (selector) => page.locator(selector).evaluate((el) => el.scrollWidth <= el.clientWidth + 1)
  assert.ok(await visible('main'))
  if (process.env.OPENTP_SCREENSHOTS) {
    await page.mouse.click(1000, 110)
    await page.screenshot({ path: join(process.env.OPENTP_SCREENSHOTS, 'coverage-dark.png') })
  }
  const first = rows.first().locator('summary')
  await first.focus()
  await page.keyboard.press('Enter')
  await rows.first().getByText('Version compatibility').waitFor()
  await rows.first().getByText('3 valid', { exact: false }).waitFor()
  await page.getByRole('button', { name: 'Use light theme' }).click()
  assert.equal(await page.locator('html').getAttribute('data-theme'), 'light')
  await page.getByRole('button', { name: 'android 1/3' }).click()
  await page.getByText('1-3 of 3', { exact: true }).waitFor()
  await page.getByLabel('Filter by coverage').selectOption('unseen')
  await page.getByText('1-1 of 1', { exact: true }).waitFor()
  assert.ok((await first.innerText()).includes('catalog::search'))
  await page.getByLabel('Search deployments').fill('zzzzzzzzzzzzzzzzz')
  await page.getByText('No deployments match these filters.').waitFor()
  await page.getByLabel('Search deployments').fill('')
  await page.getByLabel('Filter by coverage').selectOption('all')
  await page.getByRole('button', { name: 'All targets' }).click()
  await rows.nth(9).waitFor()
  await page.setViewportSize({ width: 375, height: 760 })
  assert.ok(await visible('body'))
  assert.ok(await visible('main'))
  if (process.env.OPENTP_SCREENSHOTS) {
    await page.screenshot({ path: join(process.env.OPENTP_SCREENSHOTS, 'coverage-mobile.png') })
  }
  await page
    .getByRole('region', { name: 'Observed overlaps' })
    .getByRole('link', { name: 'checkout::pay' })
    .click()
  const inline = page.getByRole('region', { name: 'Observed coverage' })
  await inline.locator('summary').click()
  await inline.getByRole('link', { name: 'checkout::express' }).waitFor()
  logs.push(await page.locator('body').innerText())
  logs.push(await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])))
  assert.deepEqual(errors, [])
  const second = await get('coverage')
  assert.equal(second.run.sequence, report.run.sequence)
  assert.equal(second.run.startedAt, report.run.startedAt)
  writeFileSync(settings, readFileSync(settings, 'utf8') + '\n# revision\n')
  const stale = await get('coverage')
  assert.equal(stale.status, 'stale')
  assert.equal(stale.traffic, undefined)
  await get(params, 409)
  await inline.getByText(/Coverage is stale/).waitFor()
  logs.push(await server.stop())
  await page.close()
  const path = join(dir, 'live.jsonl')
  writeFileSync(path, '')
  server = await serve(binary, dir, ['--coverage', path, '--workers', '2', '--window', '1m'])
  const tabs = await Promise.all([browser.newPage({ colorScheme: 'dark' }), browser.newPage()])
  const records = (tab) =>
    tab.locator('.cv-metrics > div').filter({ hasText: 'Source records' }).locator('strong')
  for (const tab of tabs) {
    tab.on('pageerror', (err) => errors.push(err.message))
    await tab.goto(server.address)
    await tab.getByRole('link', { name: 'Coverage', exact: true }).click()
    await tab.getByText('Live', { exact: true }).waitFor()
    await tab.getByText('No records observed in this interval.').waitFor()
    assert.equal(await records(tab).innerText(), '0')
  }
  appendFileSync(path, readFileSync(new URL('silver.jsonl', src), 'utf8').trimEnd() + '\n')
  for (const tab of tabs) {
    await records(tab).filter({ hasText: /^16$/ }).waitFor({ timeout: 20000 })
    await tab
      .getByText(/Last record/)
      .first()
      .waitFor()
    assert.equal(await records(tab).innerText(), '16')
  }
  const live = tabs[0]
  await live.getByRole('button', { name: 'Rolling window' }).click()
  await live.getByText(/Processing time from .*Warming up/).waitFor()
  await records(live).filter({ hasText: /^16$/ }).waitFor({ timeout: 25000 })
  assert.equal(await tabs[1].getByRole('button', { name: 'Lifetime' }).getAttribute('aria-pressed'), 'true')
  if (process.env.OPENTP_SCREENSHOTS) {
    await live.setViewportSize({ width: 1376, height: 900 })
    await live.screenshot({ path: join(process.env.OPENTP_SCREENSHOTS, 'coverage-live-dark.png') })
  }
  for (const tab of tabs) {
    logs.push(await tab.locator('body').innerText())
    await tab.close()
  }
  assert.deepEqual(errors, [])
  logs.push(await server.stop())
  server = await serve(binary, dir, ['--coverage', 'absent'])
  const unavailable = await settled(async () => (await fetch(server.address + '/api/coverage')).json())
  assert.equal(unavailable.status, 'failed')
  assert.equal((await fetch(server.address + '/api/plan')).status, 200)
  console.log(
    `${engine.name()} passed filters, two live tabs, a rolling window, narrow screens, privacy and stale reports`,
  )
} finally {
  await browser?.close()
  if (server) logs.push(await server.stop())
  rmSync(dir, { recursive: true, force: true })
  assert.ok(!logs.join(' ').includes(secret))
}
