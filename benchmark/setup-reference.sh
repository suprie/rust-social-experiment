#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

: "${POSTGRES_PASSWORD:?Set POSTGRES_PASSWORD to the existing database password}"
: "${DATABASE_URL:?Set DATABASE_URL to an existing maintenance database}"
: "${RUST_SOCIAL_TOKEN_KEY:?Set RUST_SOCIAL_TOKEN_KEY to the app token signing key}"

export PATH="$PWD/benchmark/pg-tools:$PATH"
export BENCH_DB=${BENCH_DB:-benchmark_reference}
export FIXTURE_DIR=${FIXTURE_DIR:-benchmark/output/$BENCH_DB}
export OUTPUT_DIR="$FIXTURE_DIR"

app=${APP_BIN:-${APP_VARIANT:-laravel-orm}/target/release/rust-social-benchmark}
[[ -x "$app" ]] || { echo "Missing executable $app. Build the selected app first." >&2; exit 1; }
if [[ -e "$FIXTURE_DIR" ]]; then
    echo "Fixture output already exists: $FIXTURE_DIR. Choose a new FIXTURE_DIR." >&2
    exit 1
fi

createdb --maintenance-db="$DATABASE_URL" "$BENCH_DB"
export DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/$BENCH_DB"
FIXTURE_SIZE=reference benchmark/fixture.sh
benchmark/prepare-tokens.sh
docker compose up -d --force-recreate app

printf '\nReference fixture ready. For subsequent commands, set:\n'
printf 'export BENCH_DB=%q\n' "$BENCH_DB"
printf 'export FIXTURE_DIR=%q\n' "$FIXTURE_DIR"
printf 'export DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/$BENCH_DB"\n'
