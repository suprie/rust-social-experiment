#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
fixture=${FIXTURE_DIR:-benchmark/output/fixture}
app=${APP_BIN:-target/release/ngecap-benchmark}
users=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["users"])' "$fixture/manifest.json")
umask 077
tokens=$(mktemp "$fixture/tokens.XXXXXX")
trap 'rm -f "$tokens"' EXIT
seq 1 "$users" | "$app" fixture-tokens >"$tokens"
mv "$tokens" "$fixture/tokens.txt"
