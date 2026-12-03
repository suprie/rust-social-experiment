#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
app=$(docker compose ps -q app)
db=$(docker compose ps -q db)
[[ -n "$app" && -n "$db" ]]
while true; do
    timestamp=$(date -u '+%Y-%m-%dT%H:%M:%SZ')
    docker stats --no-stream --no-trunc --format '{{.Container}},{{.CPUPerc}},{{.MemUsage}}' "$app" "$db" |
        awk -F, -v ts="$timestamp" -v app="$app" 'BEGIN { OFS="," } { print ts, ($1 == app ? "app" : "db"), $2, $3 }'
    sleep "${SAMPLE_INTERVAL_SECONDS:-2}"
done
