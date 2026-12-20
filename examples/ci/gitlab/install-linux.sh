#!/bin/sh
# Run in a trusted provisioning step. Use a fresh, runner-owned directory.
set -eu
umask 077
version=0.18.0
base=https://github.com/opentrackplan/opentp-cli/releases/download/v$version
[ "$(uname -sm)" = 'Linux x86_64' ] || exit 2
[ -n "${1:-}" ] && mkdir -m 700 -- "$1" || exit 2
cd "$1"
for asset in SHA256SUMS opentp-linux; do
  curl --proto '=https' --proto-redir '=https' --retry 2 --max-time 90 -fsSL "$base/$asset" -o "$asset"
done
awk '$2=="opentp-linux" && NF==2 {print; n++} END {exit (n!=1)}' SHA256SUMS > selected
sha256sum --strict -c selected
mv opentp-linux opentp
chmod 700 opentp
./opentp --version > version.txt
grep -Fx "opentp v$version (spec 2026-12)" version.txt
