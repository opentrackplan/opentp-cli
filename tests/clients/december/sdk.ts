// Type-only consumers. No credentials, tracker initialization or network calls.
import type { PostHog } from "posthog-js"
import type { AnalyticsBrowser } from "@segment/analytics-next"
import type { Mixpanel } from "mixpanel-browser"
import type * as amplitude from "@amplitude/analytics-browser"
import { createAnalytics as gtm } from "./gtm.js"
import { createAnalytics as ga4 } from "./ga4.js"
import { createAnalytics as posthog } from "./posthog.js"
import { createAnalytics as mixpanel } from "./mixpanel.js"
import { createAnalytics as segment } from "./segment.js"
import { createAnalytics as amp } from "./amplitude.js"

export function consumers(
  queue: Record<string, unknown>[], tag: Gtag.Gtag, ph: PostHog, mp: Mixpanel,
  analytics: AnalyticsBrowser, client: typeof amplitude
) {
  return [gtm(queue), ga4(tag), posthog(ph), mixpanel(mp), segment(analytics), amp(client)]
}
