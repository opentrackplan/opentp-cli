import { createAnalytics, trackAuthSignup, type AuthMethod, type Product } from "./orchard.js"
import { createAnalytics as labels } from "./labels.js"

const hits: Record<string, unknown>[] = []
const tracker = {send(key: string, data: Record<string, unknown>) { hits.push({key, ...data}) }}
const api = createAnalytics(tracker)
function record(method: AuthMethod) {
  api.auth.login({authMethod: method})
  trackAuthSignup(tracker, {authMethod: method})
}
record("google")
api.auth.social({authMethod: "apple"})
const items: Product[] = [
  {productId: "P42", price: 10, quantity: 2, variant: "M"},
  {productId: "P43", price: 5, quantity: 1},
]
const purchase = {transactionId: "T1", amount: 25, currency: "USD" as const, items}
api.checkout.purchase(purchase)
api.profile.save()
api.profile.save({preferences: {locale: "en", tags: []}})
labels(tracker).cart.open({label: "Open - Panel - offer", labels: ["Close - Screen - menu"], item: {code: "A-001"}})
if (false) {
  // @ts-expect-error The available social methods exclude email.
  api.auth.social({authMethod: "email"})
  // @ts-expect-error The public field is productId.
  api.checkout.purchase({...purchase, items: [{product_id:"P", price: 1, quantity: 1}]})
  // @ts-expect-error Product requires a price.
  api.checkout.purchase({...purchase, items: [{productId:"P", quantity: 1}]})
  // @ts-expect-error Captures are not call arguments.
  labels(tracker).cart.open({verb: "Open"})
}
try {
  api.checkout.purchase({...purchase, items: [{...items[0], price: Infinity}]})
  throw Error("non-finite price escaped")
} catch (error) {
  if (!(error instanceof TypeError)) throw error
}
console.log(JSON.stringify(hits))
