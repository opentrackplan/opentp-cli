# Agent workflow checks

Run these checks from the CLI checkout. The deterministic suite uses temporary projects, a synthetic [Silver plan](../data/silver/plan) and no model calls. Build the release binary first. Use Python 3 with UTF-8 enabled and Node 24.

```sh
cargo test --locked --test agents
bin=./target/release/opentp
node tests/compat/protocol.mjs "$bin"
node tests/compat/offline.mjs "$bin"
node tests/compat/reload.mjs "$bin"
node tests/agents/skill.mjs "$bin"
python3 tests/agents/check.py "$bin"
python3 tests/agents/search.py "$bin"
```

## Review a table

For a blind review, give the reviewer only a fresh copy of the Silver plan, [request.md](request.md) and [events.csv](events.csv). Withhold [expected.json](expected.json) and [batch.yaml](batch.yaml). Ask for one decision per source ID, the proposed YAML and a report of changed files and hits. An import accepts YAML documents. Reading the CSV and deciding what it means are separate review steps.

The eight rows have two safe additions, one duplicate, one existing event and four deferrals. Both conflicting rows must be deferred. The missing target and undeclared personal data need explicit decisions. Compare the submitted batch with the expected target, constants, requiredness and logical hits. Reject any modification to existing events.

`check.py` replays the reviewed answer. It checks the initial warnings, unchanged preview, guarded writes, preservation of unrelated bytes, resulting validation, semantic diff, positive and negative hits, repeat-import protection and a real generated TypeScript call. The [client tests](../clients/README.md) exercise all three languages with separate reviewed captures. CI runs the review oracle independently of any agent.

## Additional checks

The [December worksheet](december.md) uses Orchard on a disposable copy. The executable skill recipe checks the nested source and a type-only edit between preview and apply. Search runs the same queries with November dictionaries and December types, plus direct lookups by nominal ID.

- `init.rs`, `batch.rs`, `drafts.rs`, `offline.rs` and `protocol.rs` cover both supported headers where applicable. Unit tests in the Rust modules inject changes at publication boundaries.
- `skill.mjs` runs the installation, upgrade and removal recipes in a nested disposable project for both host folders. It checks a collision, an existing backup, the release version and the first-event walkthrough. This verifies the files without launching a host.
- `search.py` builds 72 events with distractors. It reports hit rates for 72 labelled queries across six groups and five separate negative queries. Exact keys and aliases must rank first. Supply several binary paths to compare them on the same files.
- `tests/compat/offline.mjs` counts every request reaching a loopback webhook and uses ordinary validation as a positive control. `reload.mjs` tests application pin changes with Git unavailable. See [benchmarks](../bench/README.md) for the synthetic performance matrix.

Keep host trials separate from CI. Get explicit permission and a launch budget first. Use an isolated project for each trial, omit the answer key and grade actual outputs. Report timeouts, tools invoked, changed files and skipped checks separately from successful reviews. A host with a configured server can still choose ordinary CLI commands. Never put live payloads, local credentials, machine paths or raw session logs in this repository.
