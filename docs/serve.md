---
title: opentp serve
description: Browse a local tracking plan, search events and named types, and test individual hits in a browser.
---

# opentp serve

Start the read-only reference from a plan directory and open the URL written to stderr.

```sh
opentp serve
opentp serve --root ./plan --port 0
```

The default is `http://127.0.0.1:8080/`. Use `--port 0` to pick an available port or specify a port from 1 to 65535. Keep the process running while you browse. Stop it with Ctrl+C. The released Rust executable contains the React application, styles and fonts. It works offline without installing Node.js or starting a separate web server.

## Find an event

- Browse the event tree or filter by target and lifecycle. On narrow screens, open the navigation drawer.
- Open search with Ctrl+K or Command+K. Search for a key, old alias, taxonomy, field, type name, fixed value or legacy dictionary value. An exact key or alias comes first. Search uses the local text index shared with MCP. Move with the arrow keys, Page Up or Page Down and open the selected result with Enter. Each page holds up to 60 results.
- For a December plan open **Types**. Follow `Product` to `Amount`, then **Where used** to find the affected events, including inherited uses. Earlier profiles retain the dictionary browser.
- Choose a target and version on the event page. Inspect the resolved taxonomy, current and deprecated markers, field requirements, constraints and their source declarations. Open linked dictionaries to inspect values.
- Copy a link to the current view or navigate through browser history. The URL points to this local server. A new process on another port needs a new URL.

## Tracking code

Select a target on an event page and open **Tracking code**. Use the TypeScript, Kotlin or Swift tabs to copy a call for an initialized `analytics` client. The target stays fixed when you switch languages. Copy Kotlin imports separately into the header of your source file. If clipboard access fails, use the selected text and the system copy shortcut.

The panel uses a matching [generator run](/cli/config#generate) when available. Choose the run index when several configurations apply. Otherwise it labels the default named generator. A unique configured language takes priority over your last tab on this page. Historical versions link to the current payload. A deprecated event still has a method.

The server builds the example locally from effective field constraints and the generated names. It omits protected arguments and withholds the call when a required value is protected or has no safe example. When no safe example exists, the panel lists up to eight affected field names. It never names a protected argument in that list. It never runs a webhook, opens a configured template or sends the event. You can still browse fields and try a logical hit if a binding or name conflict prevents code generation.

## Try a hit

Select **Try a hit** and paste a logical JSON object. Choose a target and optionally restrict the search to current versions. Submit the object explicitly. The Rust service applies the same [match rules](/cli/match) and input limits as the CLI. A selected event provides context. The search still considers every event on the target.

A generated example illustrates the selected schema. An [overlap example](/cli/overlap) demonstrates recognition and may need extra fields to pass validation. Protected fields are withheld from examples. Use synthetic data when testing. The UI lists all recognized keys, versions, skipped checks and field issues.

Use **Clear** or close the panel to discard the input. The browser sends the JSON in the request body. The service never logs or stores it, and the UI keeps it out of links and browser storage. Browser developer tools, the system clipboard and other local software may still see data you submit or copy.

## Edits and local access

The service checks the plan and its settings for changes. A successful reload replaces the event view and search index together. A failed reload displays the problem and suspends matching. Fix the plan and save again. Old results are invalidated. Review the input and resubmit it yourself.

The server listens only on IPv4 loopback. Open the exact printed URL. The service checks Host and Origin, rejects cross-site submissions and has no write or file browser API. Other programs on your machine can make local requests. Use it on a trusted machine and avoid exposing the port through a proxy or tunnel.

Like `match` and `overlap`, `serve` never runs webhooks, fetches Git dependencies or executes generation settings. An application repository can use a directory or a previously cached pin. Run the normal application workflow to populate an absent cache first.

## Observed coverage

Provide a [JSONL file or stdin](/cli/coverage) explicitly. A file runs once by default. With `--follow` the server keeps reading newly appended lines. Use `--coverage -` to read a pipe until EOF. `--window` and `--metrics` enable live reports automatically.

```sh
opentp serve --coverage silver.jsonl --target web
opentp serve --coverage silver.jsonl --target web --window 15m --metrics
cat silver.jsonl | opentp serve --coverage - --target web --workers 1
```

Open **Coverage** in the navigation. The totals cover the selected source. Filter deployments by target, search or evidence, then expand a row to compare valid versions, recognition times, credit and observed overlaps. Each event page shows the same evidence for its selected target. A rolling interval uses completed processing-time buckets. Lifetime totals remain available.

One reader serves every tab. The browser requests aggregate snapshots and pages of up to 100 deployments from the local server. It never receives raw hits or input paths. The optional [Prometheus endpoint](/cli/coverage#prometheus) uses the same reader and a separate listening port. Other local programs can read these aggregates too. Run the server on a trusted machine.

After stdin closes, the last report stays visible in the reference and the metrics listener closes. A read failure leaves the plan reference available. Plan or settings edits stop the reader and invalidate its data. Restart `serve` with a fresh input for the new revision. A pipe cannot be rewound. Reloading a browser tab never starts a new reader. Without `--coverage` the coverage endpoints are disabled.

## Building from source

A development build without UI assets prints build instructions. From the CLI checkout with Node.js 24 and the pinned Rust toolchain, run the following commands.

```sh
(cd ui && npm ci --ignore-scripts && npm test && npm run build)
cargo build --locked --release --features embed-ui
./target/release/opentp serve --root ./tests/data/coverage-valid --port 0
```

Rebuild the assets after changing the UI. The native build verifies the manifest against its sources and each asset before embedding them.
