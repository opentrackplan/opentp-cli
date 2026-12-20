#!/usr/bin/env bash
# Compile in a separate module so internal members cannot satisfy a public API test.
set -euo pipefail
bin=$1
lang=$2
src=tests/clients/december
dest=tests/clients/build/december/$lang
mkdir -p "$dest"
generate() {
    "$bin" generate "$lang" --root tests/data/december/orchard --target "$1" > "$dest/$2"
}
if [ "$lang" = kotlin ]; then
    compiler=("${KOTLINC:-kotlinc}")
    if [[ -f "${KOTLINC:-kotlinc}" && ! -x "${KOTLINC:-kotlinc}" ]]; then compiler=(bash "$KOTLINC"); fi
    generate android Analytics.kt
    node "$src/copy.mjs" "$bin" kotlin "$dest/Copy.kt"
    "${compiler[@]}" "$dest/Analytics.kt" -d "$dest/client.jar"
    "${compiler[@]}" "$src/Consumer.kt" "$dest/Copy.kt" -classpath "$dest/client.jar" -include-runtime -d "$dest/test.jar"
    java -cp "$dest/client.jar:$dest/test.jar" ConsumerKt
    cat > "$dest/Invalid.kt" <<'EOF'
import opentp.generated.Analytics
fun invalid(client: Analytics) {
    client.auth.social(Analytics.Types.AuthMethod.GOOGLE)
    client.auth.social(Analytics.Types.SocialAuthMethod.EMAIL)
    client.checkout.purchase("T", 25.0, Analytics.Types.Currency.USD, listOf("P"))
}
EOF
    if "${compiler[@]}" "$dest/Invalid.kt" -classpath "$dest/client.jar" -d "$dest/negative.jar" > "$dest/negative.log" 2>&1; then exit 1; fi
    for line in 3 4 5; do grep -F "Invalid.kt:$line:" "$dest/negative.log"; done
else
    generate ios Analytics.swift
    node "$src/copy.mjs" "$bin" swift "$dest/Copy.swift"
    swiftc -emit-module -module-name Orchard -emit-library -static "$dest/Analytics.swift" -o "$dest/libOrchard.a" -emit-module-path "$dest/Orchard.swiftmodule"
    swiftc -I "$dest" -L "$dest" -lOrchard "$src/main.swift" "$dest/Copy.swift" -o "$dest/client"
    "$dest/client"
    cat > "$dest/Invalid.swift" <<'EOF'
import Orchard
func invalid(_ client: Analytics) {
    client.auth.social(authMethod: Analytics.Types.AuthMethod.google)
    client.auth.social(authMethod: .email)
    client.checkout.purchase(transactionId: "T", amount: 25, currency: .uSD, items: ["P"])
}
EOF
    if swiftc -typecheck -I "$dest" "$dest/Invalid.swift" > "$dest/negative.log" 2>&1; then exit 1; fi
    for line in 3 4 5; do grep -F "Invalid.swift:$line:" "$dest/negative.log"; done
fi
