// Run the candidate's compiled web modules with pre-existing, offline queues.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { chromium, firefox, webkit } from 'playwright'

const engines = { chromium, firefox, webkit }
const engine = process.env.OPENTP_BROWSER || 'chromium'
const browser = await engines[engine].launch({
  channel: process.env.OPENTP_BROWSER_CHANNEL || undefined,
})
try {
  const expected = JSON.parse(readFileSync('tests/data/december/bindings/expected.json', 'utf8'))
  const modules = Object.fromEntries(
    ['ga4', 'ga4-auth', 'gtm', 'gtm-auth'].map((name) => [
      name,
      readFileSync('tests/clients/web/build/december/' + name + '.js', 'utf8'),
    ]),
  )
  const context = await browser.newContext({
    offline: true,
    serviceWorkers: 'block',
  })
  const requests = []
  await context.route(/^https?:/, async (route) => {
    requests.push(route.request().url())
    await route.abort()
  })
  const page = await context.newPage()
  const result = await page.evaluate(async (sources) => {
    const queue = [{ start: true }]
    window.dataLayer = queue
    const tags = []
    function gtag() {
      tags.push(Array.from(arguments))
    }
    window.gtag = gtag
    const clients = {}
    for (const [name, source] of Object.entries(sources)) {
      const url = URL.createObjectURL(new Blob([source], { type: 'text/javascript' }))
      try {
        clients[name] = (await import(url)).createAnalytics
      } finally {
        URL.revokeObjectURL(url)
      }
    }
    const items = Object.freeze([
      Object.freeze({ productId: 'P42', price: 10, quantity: 2, variant: 'M' }),
      Object.freeze({ productId: 'P43', price: 5, quantity: 1 }),
    ])
    const order = Object.freeze({
      transactionId: 'T1',
      currency: 'USD',
      amount: 25,
      items,
    })
    const purchase = clients.gtm(queue).checkout.purchase
    const record = clients.ga4(gtag).checkout.purchase
    const auth = { authMethod: 'google' }
    clients['gtm-auth'](queue).auth.login(auth)
    clients['ga4-auth'](gtag).auth.login(auth)
    for (const send of [purchase, record]) {
      send(order)
      send(order)
    }
    let rejections = 0
    for (const send of [purchase, record]) {
      try {
        send({ ...order, items: [{ ...items[0], price: NaN }] })
      } catch (error) {
        if (error instanceof TypeError) rejections++
      }
    }
    const thrown = []
    for (const failAt of [1, 2]) {
      let calls = 0
      const sentinel = new Error('test SDK failure')
      try {
        clients
          .gtm({
            push() {
              if (++calls === failAt) throw sentinel
            },
          })
          .checkout.purchase(order)
      } catch (error) {
        if (error === sentinel) thrown.push(calls)
      }
    }
    return {
      queue,
      tags,
      rejections,
      thrown,
      intact: window.dataLayer === queue && window.gtag === gtag,
    }
  }, modules)
  const login = { application_id: 'shop', method: 'google' }
  const pushes = expected.gtm.map((call) => call.args[0])
  assert.deepEqual(result.queue, [{ start: true }, { event: 'login', ...login }, ...pushes, ...pushes])
  assert.deepEqual(result.tags, [['event', 'login', login], expected.ga4[0].args, expected.ga4[0].args])
  assert.equal(result.rejections, 2)
  assert.deepEqual(result.thrown, [1, 2])
  assert.ok(result.intact)
  assert.deepEqual(requests, [])
  console.log('Offline dataLayer and gtag calls passed on ' + engine)
} finally {
  await browser.close()
}
