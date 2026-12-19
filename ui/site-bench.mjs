// Measure a real file URL, including parse, startup and the local filter.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { chromium, firefox, webkit } from 'playwright'
import { fixture } from '../tests/bench/review.mjs'

const root = mkdtempSync(join(tmpdir(), 'opentp filter '))
const results = []
const name = process.env.OPENTP_BROWSER ?? 'chromium'
const browser = await { chromium, firefox, webkit }[name].launch({
  channel: process.env.OPENTP_BROWSER_CHANNEL || undefined,
})
try {
  for (const size of [100, 1000, 10000]) {
    const html = join(root, 'reference-' + size + '.html')
    fixture(root, size)
    execFileSync(resolve(process.argv[2]), ['generate', 'site', '--offline', '--root', root, '-o', html], {
      stdio: ['ignore', 'ignore', 'pipe'],
    })
    const opens = [],
      filters = []
    for (let i = 0; i < 3; i++) {
      const page = await browser.newPage()
      const start = performance.now()
      await page.goto(pathToFileURL(html).href)
      await page.locator('h1').waitFor()
      opens.push(+(performance.now() - start).toFixed(2))
      if (i === 2)
        for (let k = -3; k < 30; k++) {
          const key = 'purchase_' + String(((k + 5) * 97) % size).padStart(5, '0')
          const before = performance.now()
          await page.getByLabel('Local filter').fill(key)
          await page.getByRole('heading', { name: key }).waitFor()
          const ms = +(performance.now() - before).toFixed(2)
          assert.equal(await page.locator('nav a').count(), 1)
          if (k >= 0) filters.push(ms)
        }
      await page.close()
    }
    const p95 = filters.toSorted((a, b) => a - b)[28]
    console.log(`${size} events · opens ${opens.join('/')} ms · p95 filter ${p95} ms`)
    results.push({ name, version: browser.version(), size, opens, filters, p95 })
  }
  writeFileSync(process.argv[3], JSON.stringify(results) + '\n')
} finally {
  await browser.close()
  rmSync(root, { recursive: true, force: true })
}
