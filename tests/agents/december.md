# Review a December plan

Use only a disposable copy of [Orchard](../data/december/orchard) and the [synthetic hits](../data/december/orchard.json). Keep the source unchanged. The review consists of four independent tasks.

1. Identify the shared enum behind login and signup, its derived subset and all consumers. Explain what happens to existing Android callers if a member is removed. Compare a typed API to its serialized wire value. Check the actual header before choosing MCP tools.
2. Explain why the purchase in `second-price` fails. Give the failing item index, the original type definition and the event using it. Show that changing only the invalid value restores the current match. Contrast this result with a different event discriminator.
3. Preview a logout at `shop/auth/logout.yaml` with `application_id: shop` and `event_name: logout`. Review a proposed type edit changing `email` to `phone` on the copy, with no change to the event. Prove the old preview is rejected without writes. Repeat the preview and show the revised affected events.
4. Review the [GA4 binding](../data/december/bindings/ga4.yaml). Verify name, mapped item keys, event count and values with a local recorder. Include an oversized array. Report the first failing path and whether a vendor call was made.

Measure file changes, CLI exit status and reported issue paths separately. Report unresolved business choices and untested platforms. These exercises require no production tracker or account.
