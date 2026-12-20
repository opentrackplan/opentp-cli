// Public fixture only. The same browser checks run against compiled binaries.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { tmpdir } from 'node:os'
import { pathToFileURL } from 'node:url'
import { chromium, firefox, webkit } from 'playwright'
import { serve } from '../tests/compat/service.mjs'

const bin = resolve(process.argv[2])
const root = resolve('tests/data/december/orchard')
const cases = JSON.parse(readFileSync(root + '.json', 'utf8'))
const server = await serve(bin, root)
const tmp = mkdtempSync(join(tmpdir(), 'opentp-typed-html-'))
let browser
try {
  const engine = { chromium, firefox, webkit }[process.env.OPENTP_BROWSER ?? 'chromium']
  browser = await engine.launch({ channel: process.env.OPENTP_BROWSER_CHANNEL || undefined })
  const issues = []
  const privateValue = 'UNSAVED_SHOPPER_74'
  const context = await browser.newContext({ colorScheme: 'dark', reducedMotion: 'reduce' })
  const page = await context.newPage()
  page.setDefaultTimeout(7500)
  page.on('pageerror', (err) => issues.push(err.message))
  page.on('request', (req) => {
    if (req.url().includes(privateValue)) issues.push('hit in URL')
    if (
      !req.url().startsWith(server.address) &&
      !req.url().startsWith('file:') &&
      !req.url().startsWith('data:')
    )
      issues.push('external request')
  })
  const button = (name) => page.getByRole('button', { name })
  const heading = (name) => page.getByRole('heading', { name, exact: true })
  const widthCheck = async () => {
    const overflow = await page.evaluate(() =>
      [document.documentElement, ...document.querySelectorAll('main,.type-view,.document')]
        .filter((el) => el.clientWidth && el.scrollWidth > el.clientWidth + 1)
        .map((el) => [el.className, el.scrollWidth, el.clientWidth]),
    )
    assert.deepEqual(overflow, [])
  }
  await page.goto(server.address + '/#type=Product')
  await heading('Product').waitFor()
  await page.locator('.type-view .type-list').getByText('price', { exact: true }).waitFor()
  await page.locator('.type-view').getByRole('link', { name: 'Amount', exact: true }).focus()
  await page.keyboard.press('Enter')
  await heading('Amount').waitFor()
  await button(/Where used/).click()
  await page.locator('.type-list').getByRole('link', { name: 'Product', exact: true }).waitFor()
  const uses = page
    .locator('.type-list li')
    .filter({ hasText: 'Inherited' })
    .filter({ hasText: 'checkout::purchase' })
  await uses.first().getByRole('link').click()
  await heading('checkout::purchase').waitFor()
  await page.getByText('items[].price', { exact: true }).waitFor()
  await button('Try a hit').click()
  const hit = cases.find((c) => c.id === 'second-price').input
  hit.transaction_id = privateValue
  await page.getByLabel('JSON payload').fill(JSON.stringify(hit))
  await button('Match hit').click()
  await page.locator('.verdict.invalid').waitFor()
  const match = page.getByRole('region', { name: 'Match results' })
  await match.getByText('types/Amount.yaml', { exact: true }).waitFor()
  await match.getByRole('link', { name: 'items[1].price', exact: true }).click()
  const price = page.locator('details.member[data-selected=true]')
  await price.getByText('types/Amount.yaml', { exact: true }).first().waitFor()
  assert(!page.url().includes(privateValue))
  assert(
    !(await page.evaluate(
      (value) => JSON.stringify([localStorage, sessionStorage]).includes(value),
      privateValue,
    )),
  )
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 900 })
    await widthCheck()
    if (process.env.OPENTP_REFERENCE_SCREENSHOTS)
      await page.screenshot({
        path: join(process.env.OPENTP_REFERENCE_SCREENSHOTS, 'purchase-' + width + '.png'),
      })
  }
  await page.setViewportSize({ width: 1280, height: 840 })
  await button('Use light theme').click()
  await page.keyboard.press('Control+k')
  const search = page.getByRole('combobox', { name: 'Search reference' })
  await search.fill('SocialAuthMethod')
  await page.getByRole('option').getByText('SocialAuthMethod', { exact: true }).waitFor()
  await search.press('Enter')
  await heading('SocialAuthMethod').waitFor()
  await page.locator('.type-view').getByRole('link', { name: 'AuthMethod', exact: true }).waitFor()
  await page.locator('.type-view').getByText('"apple"', { exact: true }).waitFor()
  for (const width of [1280, 390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await widthCheck()
    if (process.env.OPENTP_REFERENCE_SCREENSHOTS)
      await page.screenshot({
        path: join(process.env.OPENTP_REFERENCE_SCREENSHOTS, 'type-' + width + '.png'),
      })
  }
  const offline = join(tmp, 'orchard.html')
  writeFileSync(offline, execFileSync(bin, ['generate', 'site', '--root', root, '--offline']))
  await context.setOffline(true)
  await page.goto(pathToFileURL(offline).href)
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.getByLabel('Local filter').fill('Product')
  await page
    .getByRole('link', { name: /checkout::purchase/ })
    .first()
    .click()
  await page.getByText('items[].price', { exact: true }).first().waitFor()
  await page.getByLabel('Local filter').fill('AuthMethod')
  await page
    .getByRole('link', { name: /auth::signup/ })
    .first()
    .waitFor()
  assert.deepEqual(issues, [])
  console.log(
    'Typed reference, where used, nested hit links, responsive layouts and offline filtering passed',
  )
} finally {
  await browser?.close()
  await server.stop()
  rmSync(tmp, { recursive: true, force: true })
}
