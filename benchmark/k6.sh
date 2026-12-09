#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD

usage() {
    cat <<'EOF'
Usage: benchmark/k6.sh [--repeat] [smoke|warm|measure]
       benchmark/k6.sh [--repeat] <http[s]://host[:port]>

  URL      Log in as fixture user_1 and test timeline reads for 5 seconds at 20 RPS.
  smoke    Start a disposable PostgreSQL instance and local API, then run k6
           for 5 seconds at 20 RPS (2 RPS for login). This is the default.
  warm     Run a 120-second warm-up and save warm.json.
  measure  Run a 600-second measurement and save k6.json and k6-points.json.gz.

RATE, DURATION_SECONDS, and RUN_DIR are optional for all modes.
--repeat runs the selected mode five times in sequence. Each run saves its
results in run-1 through run-5 under a new batch directory inside RUN_DIR
(default benchmark/output). The batch exits nonzero if any run fails.
Smoke, warm, and measure accept WORKLOAD=mixed|login|contention|high|low.
Smoke also accepts FEED_MODE=read|write and SMOKE_PORT (default 18000).
Warm and measure accept BASE_URL, FIXTURE_DIR, and PAGES_FILE.
Relative paths are resolved from the repository root.
EOF
}

fail() { printf '%s\n' "$*" >&2; exit 1; }

repeat=0
if [[ "${1:-}" == --repeat ]]; then
    repeat=1
    shift
fi
mode=${1:-smoke}
[[ $# -le 1 ]] || { usage >&2; exit 2; }
case "$mode" in
    -h|--help) usage; exit 0 ;;
    smoke|warm|measure) ;;
    http://*|https://*)
        [[ "$mode" =~ ^https?://[^/?#@[:space:]]+(/[^?#[:space:]]*)?$ ]] ||
            fail "Pass an HTTP or HTTPS API URL, such as http://127.0.0.1:8000."
        export BASE_URL=$mode
        mode=url
        ;;
    *) usage >&2; exit 2 ;;
esac
command -v k6 >/dev/null || fail "Install k6 and make it available on PATH."
if [[ "$mode" == url ]]; then
    export WORKLOAD=timeline PAGES_FILE=
else
    export WORKLOAD=${WORKLOAD:-mixed}
    case "$WORKLOAD" in
        mixed|login|contention|high|low) ;;
        *) fail "Set WORKLOAD to mixed, login, contention, high, or low." ;;
    esac
fi

run_k6() {
    local fixture=${FIXTURE_DIR:-benchmark/output/fixture}
    local pages=${PAGES_FILE:-}
    if [[ "$mode" != url ]]; then
        [[ -s "$fixture/manifest.json" ]] || fail "Missing $fixture/manifest.json. Set FIXTURE_DIR to a prepared fixture."
        if [[ "$WORKLOAD" != login && ! -s "$fixture/tokens.txt" ]]; then
            fail "Missing $fixture/tokens.txt. Generate tokens with benchmark/prepare-tokens.sh on the app host."
        fi
        if [[ "$WORKLOAD" == high || "$WORKLOAD" == low ]]; then
            [[ -s "$fixture/$WORKLOAD-followers.txt" ]] || fail "Missing $fixture/$WORKLOAD-followers.txt."
        fi
        [[ -z "$pages" || -s "$pages" ]] || fail "Missing or empty PAGES_FILE at $pages."
        case "$fixture" in /*) ;; *) fixture="$root/$fixture" ;; esac
        case "$pages" in ''|/*) ;; *) pages="$root/$pages" ;; esac
    fi

    local summary=k6.json
    local -a args=(run --quiet --no-usage-report)
    if [[ "$phase" == warm ]]; then
        summary=warm.json
    elif [[ "$mode" == measure ]]; then
        [[ ! -e "$run_dir/k6-points.json.gz" ]] || fail "Metrics already exist in $run_dir. Choose a new RUN_DIR."
        args+=(--out "json=$run_dir/k6-points.json.gz")
        k6 version >"$run_dir/k6-version.txt"
    fi
    [[ ! -e "$run_dir/$summary" ]] || fail "$run_dir/$summary already exists. Choose a new RUN_DIR."
    printf 'k6 %s (%s) at %s RPS for %s seconds. Summary: %s\n' \
        "$mode" "$WORKLOAD" "$RATE" "$DURATION_SECONDS" "$run_dir/$summary" >&2
    FIXTURE_DIR="$fixture" PAGES_FILE="$pages" PHASE="$phase" \
        SUMMARY_FILE="$run_dir/$summary" k6 "${args[@]}" benchmark/scenarios.js
}

phase=measure
case "$mode" in
    url|smoke) seconds=5; rate=20; [[ "$WORKLOAD" != login ]] || rate=2 ;;
    warm) phase=warm; seconds=120; rate=100 ;;
    measure) seconds=600; rate=100 ;;
esac
export DURATION_SECONDS=${DURATION_SECONDS:-$seconds} RATE=${RATE:-$rate}
[[ "$RATE" =~ ^[1-9][0-9]*$ && "$DURATION_SECONDS" =~ ^[1-9][0-9]*$ ]] ||
    fail "RATE and DURATION_SECONDS must be positive integers."
if (( repeat )); then
    batch_parent=${RUN_DIR:-benchmark/output}
    mkdir -p -- "$batch_parent"
    batch_parent=$(cd -- "$batch_parent" && pwd -P)
    batch_dir=$(mktemp -d "$batch_parent/k6-$mode-batch.XXXXXXXX")
    printf 'k6 batch results: %s\n' "$batch_dir" >&2
    batch_status=0
    for ((run = 1; run <= 5; run++)); do
        printf '\nStarting k6 run %s/5\n' "$run" >&2
        if RUN_DIR="$batch_dir/run-$run" "$root/benchmark/k6.sh" "$@"; then
            continue
        else
            run_status=$?
            printf 'k6 run %s/5 exited with status %s\n' "$run" "$run_status" >&2
            case "$run_status" in 130|143) exit "$run_status" ;; esac
            if (( batch_status == 0 )); then
                batch_status=$run_status
            fi
        fi
    done
    exit "$batch_status"
fi
if [[ -n "${RUN_DIR:-}" ]]; then
    mkdir -p -- "$RUN_DIR"
    run_dir=$(cd -- "$RUN_DIR" && pwd -P)
else
    mkdir -p benchmark/output
    run_dir=$(mktemp -d "$root/benchmark/output/k6-$mode.XXXXXXXX")
fi
if [[ "$mode" != smoke ]]; then
    run_k6
    exit
fi

[[ ! -e "$run_dir/k6.json" && ! -e "$run_dir/api.log" && ! -e "$run_dir/setup.log" ]] ||
    fail "Smoke results already exist in $run_dir. Choose a new RUN_DIR."
for tool in docker python3 psql pg_dump curl; do
    command -v "$tool" >/dev/null || fail "Install $tool to run the local smoke test."
done
docker compose version >/dev/null || fail "Install Docker Compose to run the local smoke test."
docker info >/dev/null || fail "Start Docker to run the local smoke test."
export FEED_MODE=${FEED_MODE:-read}
case "$FEED_MODE" in read|write) ;; *) fail "Set FEED_MODE to read or write." ;; esac
port=${SMOKE_PORT:-18000}
python3 - "$port" <<'PY'
import socket
import sys

try:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", int(sys.argv[1])))
    if int(sys.argv[1]) == 0:
        raise ValueError
except (OSError, OverflowError, ValueError):
    sys.exit("Set SMOKE_PORT to an available local TCP port.")
PY
if [[ -z "${APP_BIN:-}" ]]; then
    command -v cargo >/dev/null || fail "Install Rust through rustup or set APP_BIN to the built API."
    variant=${APP_VARIANT:-laravel-orm}
    (cd "$variant" && cargo build --release --locked)
    export APP_BIN="$variant/target/release/rust-social-benchmark"
fi
[[ -x "$APP_BIN" ]] || fail "APP_BIN is not executable at $APP_BIN."

temp_dir=$(mktemp -d "${TMPDIR:-/tmp}/rust-social-k6.XXXXXXXX")
project="rust-social-k6-$(printf '%s' "${temp_dir##*.}" | tr '[:upper:]' '[:lower:]')"
compose=(docker compose --file "$root/compose.yaml" --project-name "$project")
setup_log="$run_dir/setup.log"
api_pid=
cleanup() {
    local status=$?
    if [[ -n "$api_pid" ]]; then
        kill "$api_pid" 2>/dev/null || true
        wait "$api_pid" 2>/dev/null || true
    fi
    if ! "${compose[@]}" down --volumes >>"$setup_log" 2>&1; then
        printf 'Could not clean up Docker Compose project %s. See %s.\n' "$project" "$setup_log" >&2
        [[ "$status" != 0 ]] || status=1
    fi
    rm -rf -- "$temp_dir"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

POSTGRES_PASSWORD=$(python3 -c 'import secrets; print(secrets.token_hex(12))')
RUST_SOCIAL_TOKEN_KEY=$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')
export POSTGRES_PASSWORD RUST_SOCIAL_TOKEN_KEY
export DB_PORT=0
printf 'Preparing the %s-mode smoke fixture. Setup log: %s\n' "$FEED_MODE" "$setup_log" >&2
"${compose[@]}" up -d --wait db >"$setup_log" 2>&1 || fail "PostgreSQL failed to start. See $setup_log."
db_address=$("${compose[@]}" port db 5432)
export DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:${db_address##*:}/benchmark"
export FIXTURE_DIR="$temp_dir/fixture" PAGES_FILE=
FIXTURE_SIZE=smoke OUTPUT_DIR="$FIXTURE_DIR" benchmark/fixture.sh >>"$setup_log" 2>&1 ||
    fail "Could not seed the smoke fixture. See $setup_log."
if [[ "$FEED_MODE" == write ]]; then
    psql -X --dbname="$DATABASE_URL" -v ON_ERROR_STOP=1 -f benchmark/feed.sql -f benchmark/rebuild-feed.sql \
        >>"$setup_log" 2>&1 || fail "Could not rebuild feed deliveries. See $setup_log."
fi
benchmark/prepare-tokens.sh >>"$setup_log" 2>&1 || fail "Could not issue fixture tokens. See $setup_log."

export BASE_URL="http://127.0.0.1:$port"
APP_URL="$BASE_URL" SERVER_HOST=127.0.0.1 SERVER_PORT="$port" DB_CONNECTION=postgres \
    DB_MAX_CONNECTIONS=10 DB_TIME_PRECISION=6 "$APP_BIN" >"$run_dir/api.log" 2>&1 &
api_pid=$!
read -r token <"$FIXTURE_DIR/tokens.txt"
for ((attempt = 0; attempt < 30; attempt++)); do
    kill -0 "$api_pid" 2>/dev/null || break
    if curl -q --noproxy '*' --fail --silent --max-time 1 \
        --header "Authorization: Bearer $token" "$BASE_URL/v1/users/1" >/dev/null; then
        run_k6
        exit
    fi
    sleep 1
done
fail "The smoke API did not become ready. See $run_dir/api.log."
