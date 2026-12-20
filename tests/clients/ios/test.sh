#!/usr/bin/env bash
# Run after prepare.mjs from the CLI checkout with Xcode selected.
set -euo pipefail
export OPENTP_CAPTURE="$PWD/tests/clients/build/swift.json"
(
  cd tests/clients/build/ios
  swift --version
  swift test -j 4 --disable-automatic-resolution
  modules="$(swift build --show-bin-path)/Modules"
  if swiftc -typecheck -target "$(uname -m)-apple-macosx13.0" -I "$modules" Bad.swift >negative.log 2>&1; then
    echo "The invalid Swift consumer compiled"
    exit 1
  fi
  node ../../negative.mjs swift negative.log
  xcodebuild -version
  device="$(xcrun simctl list -j devices available | node -e '
    const devices = JSON.parse(require("fs").readFileSync(0)).devices;
    const runtime = Object.keys(devices).filter(k=>k.includes(".iOS-")).sort().reverse();
    const phone = runtime.flatMap(k=>devices[k]).find(d=>d.name.startsWith("iPhone"));
    if (!phone) throw Error("No iOS simulator available");
    console.log(phone.udid);
  ')"
  # Xcode can name a single-product package scheme after the product or the package.
  scheme="$(xcodebuild -list -json -skipPackageUpdates | node -e '
    const project = JSON.parse(require("fs").readFileSync(0));
    const schemes = (project.workspace ?? project.project).schemes;
    const name = ["OpenTPConsumer-Package","OpenTPConsumer"].find(s=>schemes.includes(s));
    if(!name) throw Error("Missing package scheme in " + schemes);
    console.log(name);
  ')"
  xcodebuild test -scheme "$scheme" -configuration Debug -destination "platform=iOS Simulator,id=$device" \
    -derivedDataPath "$PWD/build" -skipPackageUpdates -parallel-testing-enabled NO \
    ENABLE_TESTABILITY=YES CODE_SIGNING_ALLOWED=NO | tee simulator.log
  grep -Ei 'testTrackerBoundary.*passed' simulator.log
  # Resolve the independent Firebase application only after the locked Snowplow build.
  cd firebase
  xcodebuild -resolvePackageDependencies
  firebase_scheme="$(xcodebuild -list -json -skipPackageUpdates | node -e '
    const data=JSON.parse(require("fs").readFileSync(0))
    const schemes=(data.workspace??data.project).schemes
    const scheme=["OpenTPFirebase-Package","OpenTPFirebase"].find(k=>schemes.includes(k))
    if (!scheme) throw Error(schemes.join(", "))
    console.log(scheme)
  ')"
  xcodebuild test -scheme "$firebase_scheme" -configuration Debug -destination "platform=iOS Simulator,id=$device" \
    -derivedDataPath "$PWD/build" -skipPackageUpdates -parallel-testing-enabled NO \
    CODE_SIGNING_ALLOWED=NO | tee simulator.log
  grep -Ei 'testFirebaseDelivery.*passed' simulator.log
)
node tests/clients/verify.mjs swift
