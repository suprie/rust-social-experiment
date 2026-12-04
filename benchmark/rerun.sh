#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD

usage() {
    cat <<'EOF'
Usage: benchmark/rerun.sh [options] [variant ...]

Rebuild, restore a clean PostgreSQL database from the fixture snapshot, start
the selected app variant(s) via Docker Compose, and run warm-up + measurement.

Variants (default: $APP_VARIANT or axum-sqlx):
  laravel-orm   Laravel Rust ORM
  laravel-sqlx  Laravel Rust + direct SQLx
  axum-sqlx     Pure Axum + SQLx

Options:
  --all           Run all three variants in sequence (laravel-orm laravel-sqlx axum-sqlx)
  --conformance   Run benchmark/conformance.py on a separate clean restore first
  --prepare-only  Prepare DB + app on this host and build benchmark/output/k6-bundle
                  for running k6 from another machine (uses first variant)
  -h, --help      Show this help

Environment overrides:
  FEED_MODE          read (default) or write
  WORKLOAD           mixed (default), login, contention, high, or low
  RATE               Offered RPS (default: 100)
  WARM_SECONDS       Warm-up duration in seconds (default: 120)
  MEASURE_SECONDS    Measurement duration in seconds (default: 600)
  WORKLOAD_SEED      k6 seed (default: 20261202)
  FIXTURE_SIZE       smoke (default) or reference (used only if FIXTURE_DIR is missing)
  FIXTURE_DIR        Fixture directory (default: benchmark/output/fixture-$FIXTURE_SIZE)
  APP_BIND           Bind address on host (default: 127.0.0.1, or 0.0.0.0 with --prepare-only)
  POSTGRES_PASSWORD  PostgreSQL password (generated if unset and db is not yet running)
  NGE_CAP_TOKEN_KEY  JWT signing key (generated if unset)
EOF
}

run_conformance=0
prepare_only=0
variants=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --all) variants=(laravel-orm laravel-sqlx axum-sqlx) ;;
        --conformance) run_conformance=1 ;;
        --prepare-only) prepare_only=1 ;;
        -h|--help) usage; exit 0 ;;
        laravel-orm|laravel-sqlx|axum-sqlx) variants+=("$1") ;;
        *) echo "Unknown argument: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

if [[ ${#variants[@]} -eq 0 ]]; then
    variants=("${APP_VARIANT:-axum-sqlx}")
fi

export PATH="$root/benchmark/pg-tools:$PATH"
export FEED_MODE=${FEED_MODE:-read}
export WORKLOAD=${WORKLOAD:-mixed}
export RATE=${RATE:-100}
export WARM_SECONDS=${WARM_SECONDS:-120}
export MEASURE_SECONDS=${MEASURE_SECONDS:-600}
export WORKLOAD_SEED=${WORKLOAD_SEED:-20261202}
export FIXTURE_SIZE=${FIXTURE_SIZE:-smoke}
export FIXTURE_DIR=${FIXTURE_DIR:-benchmark/output/fixture-$FIXTURE_SIZE}
if [[ "$prepare_only" -eq 1 ]]; then
    export APP_BIND=${APP_BIND:-0.0.0.0}
fi
export APP_URL=${APP_URL:-http://127.0.0.1:8000}
export BASE_URL=${BASE_URL:-$APP_URL}

export POSTGRES_PASSWORD=${POSTGRES_PASSWORD:-$(openssl rand -hex 12)}
export NGE_CAP_TOKEN_KEY=${NGE_CAP_TOKEN_KEY:-$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')}
maint_db_url="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/postgres"

reset_db() {
    local db_name=$1
    psql -X --dbname="$maint_db_url" -v ON_ERROR_STOP=1 \
        -c "DROP DATABASE IF EXISTS \"$db_name\" WITH (FORCE);" >/dev/null
    createdb --maintenance-db="$maint_db_url" "$db_name"
}

wait_for_app() {
    local url=$1
    for _ in $(seq 1 60); do
        local code
        code=$(curl -s -o /dev/null -w '%{http_code}' "$url/v1/timeline" || true)
        if [[ "$code" == "200" || "$code" == "401" ]]; then
            return 0
        fi
        sleep 0.5
    done
    echo "App at $url did not become ready in time" >&2
    docker compose logs --tail=30 app >&2 || true
    return 1
}

echo "==> Starting PostgreSQL container..."
docker compose up -d --wait db
docker compose exec -T db psql -U benchmark -d postgres -v ON_ERROR_STOP=1 \
    -c "ALTER USER benchmark WITH PASSWORD '$POSTGRES_PASSWORD';" >/dev/null

# Ensure fixture exists (build first selected variant locally if needed for token/hash generation).
if [[ ! -s "$FIXTURE_DIR/manifest.json" || ! -s "$FIXTURE_DIR/snapshot.dump" ]]; then
    echo "==> Generating $FIXTURE_SIZE fixture in $FIXTURE_DIR..."
    first_variant=${variants[0]}
    (cd "$first_variant" && cargo build --release --locked)
    fixture_db="fixture_seed"
    reset_db "$fixture_db"
    DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/$fixture_db" \
        OUTPUT_DIR="$FIXTURE_DIR" \
        APP_VARIANT="$first_variant" \
        benchmark/fixture.sh
    psql -X --dbname="$maint_db_url" -v ON_ERROR_STOP=1 \
        -c "DROP DATABASE IF EXISTS \"$fixture_db\" WITH (FORCE);" >/dev/null
fi

pages_file="$FIXTURE_DIR/pages.json"
if [[ ! -s "$pages_file" ]]; then
    echo "==> Preparing cursor pages ($pages_file)..."
    first_variant=${variants[0]}
    APP_VARIANT="$first_variant"
    export APP_VARIANT
    (cd "$first_variant" && cargo build --release --locked)
    APP_VARIANT="$first_variant" benchmark/prepare-tokens.sh
    docker compose build app
    pages_db="pages_seed"
    reset_db "$pages_db"
    DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/$pages_db" \
        RUN_DIR="$FIXTURE_DIR/.pages-tmp" \
        FEED_MODE=read \
        benchmark/restore.sh
    BENCH_DB="$pages_db" FEED_MODE=read docker compose up -d --force-recreate app
    wait_for_app "$APP_URL"
    BASE_URL="$APP_URL" python3 benchmark/prepare-pages.py >"$pages_file.tmp"
    mv "$pages_file.tmp" "$pages_file"
    rm -rf "$FIXTURE_DIR/.pages-tmp"
    docker compose stop app >/dev/null
    psql -X --dbname="$maint_db_url" -v ON_ERROR_STOP=1 \
        -c "DROP DATABASE IF EXISTS \"$pages_db\" WITH (FORCE);" >/dev/null
fi
export PAGES_FILE=$pages_file

timestamp=$(date +%Y%m%d-%H%M%S)
matrix_dir="benchmark/output/rerun-$timestamp"
mkdir -p "$matrix_dir"

for variant in "${variants[@]}"; do
    echo ""
    echo "============================================================"
    echo "Variant: $variant | Mode: $FEED_MODE | Workload: $WORKLOAD @ $RATE RPS"
    echo "============================================================"

    export APP_VARIANT=$variant
    (cd "$variant" && cargo build --release --locked)
    docker compose build app

    # Refresh tokens for the current NGE_CAP_TOKEN_KEY (1h lifetime).
    benchmark/prepare-tokens.sh

    run_dir="$matrix_dir/${FEED_MODE}-${variant}"
    mkdir -p "$run_dir"
    export BENCH_DB="bench_${variant//-/_}_${FEED_MODE}"
    export DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/$BENCH_DB"

    if [[ "$run_conformance" -eq 1 ]]; then
        echo "==> Running conformance on a clean restore..."
        reset_db "$BENCH_DB"
        RUN_DIR="$run_dir/conformance" benchmark/restore.sh
        docker compose up -d --force-recreate app
        wait_for_app "$APP_URL"
        python3 benchmark/conformance.py | tee "$run_dir/conformance.log"
    fi

    echo "==> Restoring clean database ($BENCH_DB) for k6..."
    reset_db "$BENCH_DB"
    RUN_DIR="$run_dir" benchmark/restore.sh
    docker compose up -d --force-recreate app
    wait_for_app "$APP_URL"

    if [[ "$prepare_only" -eq 1 ]]; then
        bundle_dir="$root/benchmark/output/k6-bundle"
        rm -rf "$bundle_dir"
        mkdir -p "$bundle_dir/benchmark" "$bundle_dir/fixture"
        cp "$root/benchmark/k6.sh" "$root/benchmark/scenarios.js" "$bundle_dir/benchmark/"
        cp "$FIXTURE_DIR/manifest.json" "$FIXTURE_DIR/tokens.txt" "$FIXTURE_DIR/pages.json" "$bundle_dir/fixture/"
        for extra in high-followers.txt low-followers.txt; do
            if [[ -f "$FIXTURE_DIR/$extra" ]]; then
                cp "$FIXTURE_DIR/$extra" "$bundle_dir/fixture/"
            fi
        done
        cat >"$bundle_dir/run.sh" <<EOF
#!/usr/bin/env bash
set -euo pipefail
cd "\$(dirname "\$0")"
url=\${1:-\${BASE_URL:?Pass http://<APP_HOST>:8000 or set BASE_URL}}
export BASE_URL=\$url
export FIXTURE_DIR=\$PWD/fixture
export PAGES_FILE=\$PWD/fixture/pages.json
export WORKLOAD=\${WORKLOAD:-$WORKLOAD}
export RATE=\${RATE:-$RATE}
export WORKLOAD_SEED=\${WORKLOAD_SEED:-$WORKLOAD_SEED}
export RUN_DIR=\${RUN_DIR:-\$PWD/results/${FEED_MODE}-${variant}-\$(date +%Y%m%d-%H%M%S)}
mkdir -p "\$RUN_DIR"
DURATION_SECONDS=\${WARM_SECONDS:-$WARM_SECONDS} ./benchmark/k6.sh warm
DURATION_SECONDS=\${MEASURE_SECONDS:-$MEASURE_SECONDS} ./benchmark/k6.sh measure
EOF
        chmod +x "$bundle_dir/run.sh" "$bundle_dir/benchmark/k6.sh"
        echo ""
        echo "==> Host A is ready ($variant on port ${APP_PORT:-8000}, bind $APP_BIND)."
        echo "==> Copy the self-contained k6 bundle to Host B:"
        echo "    rsync -avz --delete benchmark/output/k6-bundle/ <host-b>:~/ngecap-k6/"
        echo "==> Then on Host B, run:"
        echo "    ~/ngecap-k6/run.sh http://<HOST_A_IP>:${APP_PORT:-8000}"
        exit 0
    fi

    echo "==> Running warm-up (${WARM_SECONDS}s @ ${RATE} RPS)..."
    DURATION_SECONDS="$WARM_SECONDS" RUN_DIR="$run_dir" benchmark/k6.sh warm

    echo "==> Running measurement (${MEASURE_SECONDS}s @ ${RATE} RPS)..."
    DURATION_SECONDS="$MEASURE_SECONDS" RUN_DIR="$run_dir" benchmark/k6.sh measure

    python3 - "$run_dir/k6.json" "$variant" <<'PY'
import json
import sys
from pathlib import Path

summary = json.loads(Path(sys.argv[1]).read_text())
variant = sys.argv[2]
m = summary.get("metrics", {})
reqs = m.get("http_reqs", {}).get("values", {})
fails = m.get("http_req_failed", {}).get("values", {})
dur = m.get("http_req_duration", {}).get("values", {})
print(f"[{variant}] reqs={reqs.get('count', 0)} rate={reqs.get('rate', 0):.2f}/s "
      f"fail_rate={fails.get('rate', 0)*100:.3f}% "
      f"p50={dur.get('med', 0):.2f}ms p95={dur.get('p(95)', 0):.2f}ms")
PY
done

echo ""
echo "All runs finished. Artifacts saved under: $matrix_dir"
