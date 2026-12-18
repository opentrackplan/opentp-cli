import type { trackSelfDescribingEvent, trackStructEvent } from "@snowplow/browser-tracker";
import * as Self from "./self.js";
import * as Convert from "./convert.js";
import * as Structured from "./structured.js";
import * as Generic from "./generic.js";
import * as Bare from "./bare.js";
import * as Web from "./web.js";

// This assignment type-checks the actual tracker contract without starting a browser tracker.
function withSdk(tracker: {
  trackSelfDescribingEvent: typeof trackSelfDescribingEvent;
  trackStructEvent: typeof trackStructEvent;
}) {
  Self.createAnalytics(tracker);
  Convert.createAnalytics(tracker);
  Structured.createAnalytics(tracker);
}

function negative(
  client: ReturnType<typeof Self.createAnalytics>,
  web: ReturnType<typeof Web.createAnalytics>,
) {
  // @ts-expect-error a required parameter is missing
  client.auth.login();
  // @ts-expect-error unknown dictionary member
  client.auth.login({ authMethod: "sms" });
  // @ts-expect-error wrong scalar type
  client.auth.login({ authMethod: 3 });
  // @ts-expect-error target-exclusive event
  web.onboarding.stepView({ stepIndex: 1 });
  // @ts-expect-error no argument for a fixed value
  client.auth.login({ authMethod: "email", eventName: "login" });
  // @ts-expect-error wrong item type
  client.onboarding.stepView({ stepIndex: 1, methods: [123] });
}

const calls: Record<string, unknown[]> = { self: [], structured: [], generic: [] };
let reads = 0;
let locale: string | undefined = "en";
const app = () => {
  reads++;
  return { locale };
};
const clients = [
  Self.createAnalytics({ trackSelfDescribingEvent: (hit) => calls.self.push(hit) }, app),
  Structured.createAnalytics({ trackStructEvent: (hit) => calls.structured.push(hit) }, app),
  Generic.createAnalytics({ send: (key, payload) => calls.generic.push({ key, payload }) }, app),
];
for (const analytics of clients) {
  locale = "en";
  analytics.auth.login({ authMethod: "email", experimentGroup: "blue" });
  locale = undefined;
  analytics.auth.login({ authMethod: "phone" });
  analytics.onboarding.stepView({ stepIndex: 0, isTrial: false, methods: ["google", "email"] });
}
if (reads !== 9) throw Error("The app provider must run once per call");
calls.conversion = [];
const converted = Convert.createAnalytics({ trackStructEvent: (hit) => calls.conversion.push(hit) });
converted.auth.login({ authMethod: "email", experimentGroup: "12.5" });
converted.onboarding.stepView({ stepIndex: 0, isTrial: false, methods: ["phone", "email"] });
calls.snippets = [];
{
  const analytics = Self.createAnalytics({ trackSelfDescribingEvent: (hit) => calls.snippets.push(hit) });
  // Insert tracker calls
}
{
  const analytics = Bare.createAnalytics({ send: (key, payload) => calls.snippets.push({ key, payload }) });
  // Insert unbound calls
}
console.log(JSON.stringify(calls));
