#!/usr/bin/env bash
# Run after prepare.mjs, from the CLI checkout with JDK 17 and Android SDK 36.
set -euo pipefail
export OPENTP_CAPTURE="$PWD/tests/clients/build/kotlin.json"
(
  cd tests/clients/build/android
  jar=gradle/wrapper/gradle-wrapper.jar
  curl -fsSL --retry 4 "https://raw.githubusercontent.com/gradle/gradle/v8.14.3/$jar" -o "$jar"
  echo "7d3a4ac4de1c32b59bc6a4eb8ecb8e612ccd0cf1ae1e99f66902da64df296172  $jar" | sha256sum --strict -c -
  wrapper=(java -cp "$jar" org.gradle.wrapper.GradleWrapperMain --no-daemon --console plain)
  "${wrapper[@]}" :library:assembleDebug :generic:assembleDebug :consumer:testDebugUnitTest
  # The invalid application must fail for each deliberate error, after the valid one built.
  cp Bad.kt consumer/src/main/kotlin/Bad.kt
  trap 'rm -f consumer/src/main/kotlin/Bad.kt' EXIT
  if "${wrapper[@]}" :consumer:compileDebugKotlin > negative.log 2>&1; then
    echo "The invalid Kotlin consumer compiled"
    exit 1
  fi
  node ../../negative.mjs kt negative.log
)
node tests/clients/verify.mjs kotlin
