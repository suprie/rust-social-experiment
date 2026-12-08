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
  --cleanup-scratch  Drop this invocation's successful scratch restores after
                     collecting their evidence (requires --conformance)
  --prepare-only  Prepare DB + app on this host and build a run-specific k6 bundle
                  for running k6 from another machine (requires one variant and one repeat)
  -h, --help      Show this help

Environment overrides:
  FEED_MODE          read (default) or write
  WORKLOAD           mixed (default), login, contention, high, or low
  RATE               Offered RPS (default: 10 smoke, 100 reference)
  REPEATS            Fresh restores per variant (default: 1)
  START_REPEAT       First repeat number when resuming a matrix (default: 1)
  BENCH_MIN_FREE_KIB Optional free space required on the workspace filesystem before a restore
  BENCH_NETWORK_SUBNET Private subnet when using the optional benchmark network override
  DB_MAX_CONNECTIONS Shared application pool cap (default: 10)
  BENCH_PROJECT      Optional unused Compose project name beginning rust-social-bench-
  WARM_SECONDS       Warm-up duration in seconds (default: 5 smoke, 120 reference)
  MEASURE_SECONDS    Measurement duration in seconds (default: 5 smoke, 1200 reference)
  WORKLOAD_SEED      k6 seed (default: 20261202)
  FIXTURE_SIZE       smoke (default) or reference (used only if FIXTURE_DIR is missing)
  FIXTURE_DIR        Fixture directory (default: benchmark/output/fixture-$FIXTURE_SIZE)
  APP_BIND           Bind address on host (default: 127.0.0.1, or 0.0.0.0 with --prepare-only)
  POSTGRES_PASSWORD  PostgreSQL password (generated if unset)
  RUST_SOCIAL_TOKEN_KEY  JWT signing key (generated if unset)
EOF
}

run_conformance=0
prepare_only=0
cleanup_scratch=0
variants=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --all) variants=(laravel-orm laravel-sqlx axum-sqlx) ;;
        --conformance) run_conformance=1 ;;
        --cleanup-scratch) cleanup_scratch=1 ;;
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

fail() { printf '%s\n' "$*" >&2; exit 1; }

export FEED_MODE=${FEED_MODE:-read} WORKLOAD=${WORKLOAD:-mixed}
export FIXTURE_SIZE=${FIXTURE_SIZE:-smoke} REPEATS=${REPEATS:-1}
START_REPEAT=${START_REPEAT:-1}
BENCH_MIN_FREE_KIB=${BENCH_MIN_FREE_KIB:-0}
export DB_MAX_CONNECTIONS=${DB_MAX_CONNECTIONS:-10} BENCH_DIAGNOSTICS=${BENCH_DIAGNOSTICS:-0}
export WORKLOAD_SEED=${WORKLOAD_SEED:-20261202}
case "$FIXTURE_SIZE" in
    smoke) default_rate=10; default_warm=5; default_measure=5 ;;
    reference) default_rate=100; default_warm=120; default_measure=1200 ;;
    *) fail "FIXTURE_SIZE must be smoke or reference." ;;
esac
export RATE=${RATE:-$default_rate} WARM_SECONDS=${WARM_SECONDS:-$default_warm}
export MEASURE_SECONDS=${MEASURE_SECONDS:-$default_measure}
case "$FEED_MODE" in read|write) ;; *) fail "FEED_MODE must be read or write." ;; esac
case "$WORKLOAD" in mixed|login|contention|high|low) ;; *) fail "Unknown workload: $WORKLOAD" ;; esac
seen=" "
for variant in "${variants[@]}"; do
    case "$variant" in laravel-orm|laravel-sqlx|axum-sqlx) ;; *) fail "Unknown variant: $variant" ;; esac
    [[ "$seen" != *" $variant "* ]] || fail "Variant specified twice: $variant"
    seen+="$variant "
done
for value in "$WORKLOAD_SEED" "$BENCH_DIAGNOSTICS" "${PREALLOCATED_VUS:-0}" "${MAX_VUS:-0}" "$BENCH_MIN_FREE_KIB"; do
    [[ "$value" =~ ^(0|[1-9][0-9]*)$ ]] || fail "Seed, diagnostics and VU overrides must be nonnegative integers."
done
[[ "$BENCH_DIAGNOSTICS" == 0 || "$BENCH_DIAGNOSTICS" == 1 ]] || fail "BENCH_DIAGNOSTICS must be 0 or 1."
for value in "$RATE" "$REPEATS" "$START_REPEAT" "$WARM_SECONDS" "$MEASURE_SECONDS" "$DB_MAX_CONNECTIONS"; do
    [[ "$value" =~ ^[1-9][0-9]*$ ]] || fail "Rate, repeats, durations and pool size must be positive integers."
done
if [[ "$WORKLOAD" != login ]] && (( WARM_SECONDS + MEASURE_SECONDS >= 3600 )); then
    fail "Warm-up and measurement must fit within the one-hour fixture token lifetime."
fi
if (( prepare_only )); then
    [[ ${#variants[@]} == 1 && "$REPEATS" == 1 ]] || fail "--prepare-only requires one variant and one repeat."
    export APP_BIND=${APP_BIND:-0.0.0.0}
fi
if (( cleanup_scratch )); then
    (( run_conformance && ! prepare_only )) || fail "--cleanup-scratch requires a local run with --conformance."
    command -v dropdb >/dev/null || fail "Install dropdb to use --cleanup-scratch."
fi

for tool in docker curl cargo python3 psql pg_dump pg_restore createdb; do
    command -v "$tool" >/dev/null || fail "Install $tool before running the benchmark."
done
if (( ! prepare_only )); then
    command -v k6 >/dev/null || fail "Install k6 before running the benchmark."
fi
export COMPOSE_FILE=${COMPOSE_FILE:-compose.yaml}
case "$COMPOSE_FILE" in
    compose.yaml|compose.yaml:compose.small-vps.yaml) ;;
    compose.yaml:compose.benchmark-network.yaml|compose.yaml:compose.small-vps.yaml:compose.benchmark-network.yaml)
        : "${BENCH_NETWORK_SUBNET:?Set an unused private IPv4 subnet for the benchmark network}"
        ;;
    *) fail "Use compose.yaml with the documented small VPS or benchmark network overrides." ;;
esac
export APP_PORT=${APP_PORT:-8000} DB_PORT=0
local_url="http://127.0.0.1:$APP_PORT"
export APP_URL=${APP_URL:-$local_url}
# Always exercise the app in this project. APP_URL may advertise an external URL.
export BASE_URL=$local_url
export POSTGRES_PASSWORD=${POSTGRES_PASSWORD:-$(openssl rand -hex 12)}
[[ "$POSTGRES_PASSWORD" =~ ^[a-zA-Z0-9]+$ ]] || fail "Use an alphanumeric POSTGRES_PASSWORD."
export RUST_SOCIAL_TOKEN_KEY=${RUST_SOCIAL_TOKEN_KEY:-$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')}
export BENCH_READ_ONLY_WARM=1

umask 077
mkdir -p benchmark/output
matrix_dir=$(mktemp -d "$root/benchmark/output/rerun.XXXXXXXX")
export COMPOSE_PROJECT_NAME=${BENCH_PROJECT:-"rust-social-bench-$(basename "$matrix_dir" | tr '[:upper:]' '[:lower:]' | tr . -)"}
[[ "$COMPOSE_PROJECT_NAME" =~ ^rust-social-bench-[a-z0-9][a-z0-9_-]*$ ]] ||
    fail "Choose an unused BENCH_PROJECT starting with rust-social-bench-."
project_label="label=com.docker.compose.project=$COMPOSE_PROJECT_NAME"
for object in container volume network; do
    if [[ "$object" == container ]]; then
        existing=$(docker container ls -aq --filter "$project_label")
    else
        existing=$(docker "$object" ls -q --filter "$project_label")
    fi
    [[ -z "$existing" ]] || fail "Compose project $COMPOSE_PROJECT_NAME already has a $object."
done
export FIXTURE_DIR=${FIXTURE_DIR:-$root/benchmark/output/fixture-$FIXTURE_SIZE}
printf '%s\n' "$COMPOSE_PROJECT_NAME" >"$matrix_dir/compose-project.txt"
printf '%s\n' "$COMPOSE_FILE" >"$matrix_dir/compose-file.txt"
if [[ "$COMPOSE_FILE" == *:compose.benchmark-network.yaml ]]; then
    printf '%s\n' "$BENCH_NETWORK_SUBNET" >"$matrix_dir/compose-network-subnet.txt"
fi
printf 'Artifacts: %s\nCompose project: %s\n' "$matrix_dir" "$COMPOSE_PROJECT_NAME"
first_variant=${variants[0]}
export APP_VARIANT=$first_variant
docker info --format '{{json .}}' | python3 -c '
import json, sys
info = json.load(sys.stdin)
print(json.dumps({key: info[key] for key in ("NCPU", "MemTotal", "Architecture", "OSType", "ServerVersion")}))
' >"$matrix_dir/docker-host.json"
docker compose config --format json | python3 benchmark/verify-resources.py "$matrix_dir/docker-host.json" >"$matrix_dir/profile.json"

db_started=0
keep_running=0
cleanup() {
    if (( db_started && ! keep_running )); then
        docker compose stop >>"$matrix_dir/compose.log" 2>&1 || echo "Could not stop $COMPOSE_PROJECT_NAME" >&2
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
db_started=1
docker compose up -d --wait db >>"$matrix_dir/compose.log" 2>&1
db_address=$(docker compose port db 5432)
db_url="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:${db_address##*:}"
use_new_db() {
    if (( BENCH_MIN_FREE_KIB )); then
        local free_kib
        free_kib=$(df -Pk "$root" | awk 'END { print $4 }')
        [[ "$free_kib" =~ ^[0-9]+$ ]] && (( free_kib >= BENCH_MIN_FREE_KIB )) ||
            fail "Only $free_kib KiB free before restoring $1. Required $BENCH_MIN_FREE_KIB KiB."
    fi
    scratch_database=
    export BENCH_DB=$1 DATABASE_URL="$db_url/$1"
    createdb --maintenance-db="$db_url/postgres" "$BENCH_DB"
    scratch_database=$BENCH_DB
}

remove_verified_scratch_db() {
    local evidence_dir=$1
    [[ -n "$scratch_database" && "$scratch_database" == "$BENCH_DB" ]] ||
        fail "Refusing to remove a database this run did not create."
    docker compose stop app
    dropdb --maintenance-db="$db_url/postgres" "$scratch_database"
    printf '%s\n' "$scratch_database" >>"$evidence_dir/removed-scratch-databases.txt"
    scratch_database=
}

if [[ ! -d "$FIXTURE_DIR" ]]; then
    (cd "$first_variant" && cargo build --release --locked)
    use_new_db fixture_seed
    # Publish the completed fixture without replacing an existing directory.
    mkdir -p "$(dirname "$FIXTURE_DIR")"
    stage=$(mktemp -d "$(dirname "$FIXTURE_DIR")/.fixture.XXXXXXXX")
    OUTPUT_DIR="$stage" benchmark/fixture.sh
    python3 - "$stage" "$FIXTURE_DIR" <<'PY'
import os
import sys
from pathlib import Path

source, target = map(Path, sys.argv[1:])
target.mkdir()
for artifact in source.iterdir():
    os.rename(artifact, target / artifact.name)
source.rmdir()
PY
fi
[[ -s "$FIXTURE_DIR/manifest.json" && -s "$FIXTURE_DIR/snapshot.dump" ]] ||
    fail "Fixture is incomplete. Choose a new FIXTURE_DIR or supply a verified snapshot."
snapshot_dir=$FIXTURE_DIR
export FIXTURE_DIR="$matrix_dir/input"
mkdir "$FIXTURE_DIR"
cp "$snapshot_dir/manifest.json" "$FIXTURE_DIR/"
for extra in high-followers.txt low-followers.txt; do
    if [[ -f "$snapshot_dir/$extra" ]]; then
        cp "$snapshot_dir/$extra" "$FIXTURE_DIR/"
    fi
done
python3 - "$FIXTURE_DIR/manifest.json" "$FIXTURE_SIZE" <<'PY'
import json
import sys
from pathlib import Path

expected = {"smoke": 200, "reference": 100000}[sys.argv[2]]
if json.loads(Path(sys.argv[1]).read_text())["users"] != expected:
    sys.exit(f"FIXTURE_SIZE={sys.argv[2]} requires {expected} users.")
PY

start_app() {
    docker compose up -d --no-deps --force-recreate app
    local token
    read -r token <"$FIXTURE_DIR/tokens.txt"
    for ((attempt = 0; attempt < 60; attempt++)); do
        if curl -q --noproxy '*' -fsS --max-time 2 -o /dev/null \
            -H "Authorization: Bearer $token" "$BASE_URL/v1/users/1" 2>/dev/null; then
            return
        fi
        sleep 1
    done
    docker compose logs --tail=30 app
    return 1
}

capture_limits() {
    docker inspect "$(docker compose ps -aq app)" "$(docker compose ps -aq db)" |
        python3 benchmark/verify-resources.py "$matrix_dir/profile.json" --inspect
}

run_variant() (
    set -e
    local variant=$1 repeat=$2 run_dir=$3 sampler= measure_status=0
    export APP_VARIANT=$variant RUN_DIR=$run_dir
    export PAGES_FILE=
    trap 'if [[ -n "$sampler" ]]; then kill "$sampler" 2>/dev/null || true; wait "$sampler" 2>/dev/null || true; fi; docker compose logs --no-color app >"$run_dir/app.log" 2>&1 || true; if (( ! prepare_only )) || [[ ! -e "$run_dir/prepared" ]]; then docker compose stop app >/dev/null 2>&1 || true; fi' EXIT

    [[ -e "$matrix_dir/built-$variant" ]] || fail "Image build failed. See $matrix_dir/build-$variant.log."
    local db_prefix="${variant//-/_}_${FEED_MODE}_$repeat"
    if (( run_conformance )); then
        local proof_log="$matrix_dir/$FEED_MODE-$variant-conformance.log"
        if [[ -s "$proof_log" ]]; then
            cp "$proof_log" "$run_dir/conformance.log"
        else
            use_new_db "${db_prefix}_proof"
            FIXTURE_DIR="$snapshot_dir" RUN_DIR="$run_dir/conformance" benchmark/restore.sh
            benchmark/prepare-tokens.sh
            start_app
            python3 benchmark/conformance.py | tee "$run_dir/conformance.log"
            cp "$run_dir/conformance.log" "$proof_log"
            if (( cleanup_scratch )); then
                remove_verified_scratch_db "$run_dir"
            fi
        fi
    fi

    use_new_db "$db_prefix"
    FIXTURE_DIR="$snapshot_dir" benchmark/restore.sh
    if [[ "$WORKLOAD" == mixed ]]; then
        python3 benchmark/check-deletions.py
    fi
    benchmark/prepare-tokens.sh
    start_app
    capture_limits >"$run_dir/limits-before.json"
    if [[ "$WORKLOAD" == mixed ]]; then
        PAGES_FILE="$run_dir/pages.json"
        python3 benchmark/prepare-pages.py >"$PAGES_FILE"
        if [[ ! -s "$matrix_dir/pages.json" ]]; then
            cp "$PAGES_FILE" "$matrix_dir/pages.json"
        fi
        cmp "$PAGES_FILE" "$matrix_dir/pages.json" || fail "Cursor fixtures differ across runs."
    fi

    if (( prepare_only )); then
        bundle_dir="$run_dir/k6-bundle"
        mkdir -p "$bundle_dir/benchmark"
        cp -R "$FIXTURE_DIR" "$bundle_dir/fixture"
        cp benchmark/{k6.sh,scenarios.js} "$bundle_dir/benchmark/"
        [[ -z "$PAGES_FILE" ]] || cp "$PAGES_FILE" "$bundle_dir/fixture/pages.json"
        cat >"$bundle_dir/run.sh" <<BUNDLE
#!/usr/bin/env bash
set -euo pipefail
cd "\$(dirname "\$0")"
export BASE_URL=\${1:?Pass the prepared API URL}
export FIXTURE_DIR=\$PWD/fixture
if [[ -s fixture/pages.json ]]; then export PAGES_FILE=\$PWD/fixture/pages.json; fi
export WORKLOAD=$WORKLOAD RATE=$RATE WORKLOAD_SEED=$WORKLOAD_SEED BENCH_READ_ONLY_WARM=1
export BENCH_DIAGNOSTICS=$BENCH_DIAGNOSTICS
export PREALLOCATED_VUS=${PREALLOCATED_VUS:-} MAX_VUS=${MAX_VUS:-}
export RUN_DIR=\${RUN_DIR:-\$PWD/results}
measure() {
    local status=0
    DURATION_SECONDS=$MEASURE_SECONDS ./benchmark/k6.sh measure || status=\$?
    if [[ -f "\$RUN_DIR/k6.json" ]]; then
        printf '%s\\n' "\$status" >"\$RUN_DIR/measurement-exit-status"
    fi
    return "\$status"
}
case "\${2:-both}" in
    warm) DURATION_SECONDS=$WARM_SECONDS ./benchmark/k6.sh warm ;;
    measure) measure ;;
    both)
        DURATION_SECONDS=$WARM_SECONDS ./benchmark/k6.sh warm
        measure
        ;;
    *) echo "Choose warm, measure, or both." >&2; exit 2 ;;
esac
BUNDLE
        chmod +x "$bundle_dir/run.sh"
        touch "$run_dir/prepared"
        printf 'Copy the bundle to the load host: %s\n' "$bundle_dir"
        return
    fi

    DURATION_SECONDS="$WARM_SECONDS" benchmark/k6.sh warm
    benchmark/db-metrics.sh before
    benchmark/resource-samples.sh >"$run_dir/resources.csv" &
    sampler=$!
    DURATION_SECONDS="$MEASURE_SECONDS" benchmark/k6.sh measure || measure_status=$?
    kill "$sampler" 2>/dev/null || true
    wait "$sampler" 2>/dev/null || true
    sampler=
    benchmark/db-metrics.sh after
    capture_limits >"$run_dir/limits-after.json"
    if (( run_conformance )); then
        benchmark/check-state.sh
    fi
    if (( cleanup_scratch && measure_status == 0 )); then
        local artifact
        for artifact in warm.json k6.json k6-points.json.gz fixture.json correctness.json \
            limits-before.json limits-after.json resources.csv db-before.json db-after.json; do
            [[ -s "$run_dir/$artifact" ]] || fail "Missing $artifact. Keeping $BENCH_DB for inspection."
        done
        cmp "$run_dir/limits-before.json" "$run_dir/limits-after.json" ||
            fail "Container state changed. Keeping $BENCH_DB for inspection."
        remove_verified_scratch_db "$run_dir"
    fi
    return "$measure_status"
)

matrix_status=0
# Keep compilation out of the measured sequence and record each build failure.
for variant in "${variants[@]}"; do
    printf '\n=== Building %s ===\n' "$variant"
    if (export APP_VARIANT=$variant
        (cd "$variant" && cargo build --release --locked) && docker compose build app
    ) >"$matrix_dir/build-$variant.log" 2>&1; then
        touch "$matrix_dir/built-$variant"
    else
        tail -20 "$matrix_dir/build-$variant.log" >&2
    fi
done
for ((repeat = START_REPEAT; repeat < START_REPEAT + REPEATS; repeat++)); do
    for ((slot = 0; slot < ${#variants[@]}; slot++)); do
        variant=${variants[(slot + repeat - 1) % ${#variants[@]}]}
        run_dir="$matrix_dir/$FEED_MODE-$variant-$repeat"
        mkdir "$run_dir"
        python3 - "$variant" "$FEED_MODE" "$repeat" "$DB_MAX_CONNECTIONS" "$APP_PORT" <<'PY' >"$run_dir/run.json"
import json
import sys

variant, mode, repeat, pool, port = sys.argv[1:]
print(json.dumps(dict(variant=variant, mode=mode, repeat=int(repeat), pool_cap=int(pool), app_port=int(port))))
PY
        printf '\n=== %s %s repeat %s ===\n' "$variant" "$FEED_MODE" "$repeat"
        # Keep errexit inside the run, while retaining the status and continuing the matrix.
        set +e
        run_variant "$variant" "$repeat" "$run_dir" 2>&1 | tee "$run_dir/run.log"
        run_status=${PIPESTATUS[0]}
        set -e
        printf '%s\n' "$run_status" >"$run_dir/exit-status"
        if (( run_status != 0 )); then
            matrix_status=1
            if (( cleanup_scratch )); then
                echo 'Stopping the batch after a failed run. Its database is retained for inspection.' >&2
                break 2
            fi
        fi
    done
done

if (( prepare_only && matrix_status == 0 )); then
    keep_running=1
elif (( ! prepare_only )); then
    python3 benchmark/report.py "$matrix_dir" --repeats "$REPEATS" >"$matrix_dir/report.md"
    printf 'Report: %s/report.md\n' "$matrix_dir"
fi
exit "$matrix_status"
