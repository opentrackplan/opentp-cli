# Testing generated clients

The tests run a local Rust executable with the reference embedded. No collector is started. Every recorder intercepts the tracker call before delivery. Only the test projects download vendor libraries.

| Input | Purpose |
| --- | --- |
| [plan](plan/opentp.yaml) | A November plan with an inherited current alias, a dictionary, mobile targets and an optional context |
| [cases.json](cases.json) | Independent expectations for the same three logical calls in self-describing, structured and generic modes |
| [edge](edge/opentp.yaml) | A September plan with no binding, escaped strings, reserved words, typed arrays and a deprecated method |
| [extra.json](extra.json) | Two structured calls with target and event overrides, plus seven calls copied from the reference, including native method names and literal wire keys |

The three consumers use the same `android` target so that records can be compared without relaxing assertions. The conversion case reverses category and action for one event, promotes an optional input to a required category and checks boolean, array and numeric conversions. Both native clients also reject a non-numeric value without a tracker call. The applications build a web-only module for a negative test. The generic and unbound native modules have no Snowplow dependency. The positive consumers compile across module boundaries. Six negative calls per language check required inputs, domain membership, wrong scalar and array types, fixed fields and target selection. Do not refresh the expected payloads from generated code.

## Running locally

Build the UI and executable following [the contribution guide](../../CONTRIBUTING.md). Run these commands from the CLI checkout. Use the actual path to the executable on Windows.

```sh
bin=./target/release/opentp
node tests/clients/snippets.mjs "$bin"
```

### December consumers

The Orchard and Labels cases use one domain for multiple calls and check
the raw field names produced for nested records and composite strings.
Compile the snippets returned by the local reference directly. A successful
handoff to a recorder is the end of the test. No SDK connects to a service.

```sh
npm ci --prefix tests/clients/web --ignore-scripts --no-fund --no-audit
node tests/clients/december/web.mjs "$bin"
node ui/node_modules/playwright/cli.js install chromium --only-shell
node ui/trackers-browser.mjs
bash tests/clients/december/native.sh "$bin" kotlin
bash tests/clients/december/native.sh "$bin" swift
```

For browser calls, first compile the actual generated modules. Chromium
replays two consecutive purchases against an application-owned queue and
an injected Google tag, offline. Use `OPENTP_BROWSER=firefox` or
`OPENTP_BROWSER=webkit` to repeat with another installed engine.
The Android and Apple SDK jobs below also check Firebase calls.
See the [shared-domain compiler benchmark](../bench/README.md#december-reader-and-clients)
for large domains and performance measurements.

### TypeScript

Use Node.js 24 and the checked-in lockfile for TypeScript 5.9.3 and `@snowplow/browser-tracker` 4.12.0. The official SDK types are used at compile time. The executable calls use local test trackers.

```sh
npm ci --prefix tests/clients/web --ignore-scripts --no-fund --no-audit
node tests/clients/prepare.mjs "$bin" ts
mkdir -p tests/clients/build
tests/clients/web/node_modules/.bin/tsc --strict --module NodeNext --target ES2020 --skipLibCheck tests/clients/web/build/consumer/consumer.ts
node tests/clients/web/build/consumer/consumer.js > tests/clients/build/ts.json
node tests/clients/verify.mjs ts
node tests/clients/match.mjs "$bin" ts
```

### Android

The shared-type client additionally compiles with Firebase Analytics 23.0.0. Robolectric uses the real Android `Bundle` API and a test callback, with delivery disabled. The Gradle project and Robolectric read dependencies from [Google Cloud's Maven Central mirror](https://docs.cloud.google.com/docs/buildpacks/java). Gradle also retains Maven Central for artifacts missing from the mirror. No repository configuration is installed on the developer's machine.

Use Linux with JDK 17, Android SDK 36 and build tools 35. The test fetches a SHA-256-checked Gradle 8.14.3 wrapper and verifies the distribution before use. The project pins Android Gradle Plugin 8.10.1, Kotlin 2.2.0 and Snowplow Android 6.6.2. It builds two Android libraries and a separate consumer, then runs JVM unit tests with real event and entity objects. Both mobile consumers also share a 4,097-value dictionary between two fields. They check the first and last values, the JVM class boundary and a seventh compiler diagnostic for an enum from the wrong field. The negative compilation log lives under `tests/clients/build/android`.

```sh
node tests/clients/prepare.mjs "$bin" kotlin
bash tests/clients/android/test.sh
node tests/clients/match.mjs "$bin" kotlin
```

### Apple

Use Xcode 26.6 on macOS 26 with an installed iOS simulator. The alternate macOS 15 CI image uses Xcode 26.3. Swift Package Manager resolves the official tracker at the revision for 6.5.0. Debug tests use `@testable` access to inspect the actual self-describing event. Generated files import only public APIs. XCTest compares canonical JSON on macOS and iOS, preserving booleans and numeric wire values.

```sh
node tests/clients/prepare.mjs "$bin" swift
bash tests/clients/ios/test.sh
node tests/clients/match.mjs "$bin" swift
```

Each successful consumer stores its verified calls under `tests/clients/build/captures`. Packaging requires all three recordings to match. The generated applications and caches stay in ignored build directories.
