#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$root"
if [[ $# != 2 ]]; then
    echo "Usage: benchmark/collect-remote.sh RUN_DIR {before|sample|after}" >&2
    exit 2
fi
RUN_DIR=$(cd "$1" && pwd -P)
matrix=$(dirname "$RUN_DIR")
[[ -f "$RUN_DIR/prepared" && -f "$matrix/compose-project.txt" ]]
read -r COMPOSE_PROJECT_NAME <"$matrix/compose-project.txt"
[[ "$COMPOSE_PROJECT_NAME" =~ ^rust-social-bench-[a-z0-9][a-z0-9_-]*$ ]]
metadata=$(python3 - "$RUN_DIR/run.json" <<'PY'
import json
import sys
from pathlib import Path

run = json.loads(Path(sys.argv[1]).read_text())
variant, mode, repeat = (run[name] for name in ("variant", "mode", "repeat"))
assert variant in ("laravel-orm", "laravel-sqlx", "axum-sqlx")
assert mode in ("read", "write")
assert isinstance(repeat, int) and repeat > 0
print(variant, mode, f"{variant.replace('-', '_')}_{mode}_{repeat}")
PY
)
read -r APP_VARIANT FEED_MODE BENCH_DB <<<"$metadata"
# Compose needs a value for interpolation when looking up the existing
# containers. The PostgreSQL commands use the local socket inside db.
export COMPOSE_PROJECT_NAME RUN_DIR APP_VARIANT FEED_MODE BENCH_DB
export POSTGRES_PASSWORD=unused
export DATABASE_URL="postgresql:///$BENCH_DB?user=benchmark"
export PATH="$root/benchmark/pg-tools:$PATH"
export COMPOSE_FILE
read -r COMPOSE_FILE <"$matrix/compose-file.txt"
if [[ "$COMPOSE_FILE" == *:compose.benchmark-network.yaml ]]; then
    export BENCH_NETWORK_SUBNET
    read -r BENCH_NETWORK_SUBNET <"$matrix/compose-network-subnet.txt"
fi
capture_limits() {
    docker inspect "$(docker compose ps -aq app)" "$(docker compose ps -aq db)" |
        python3 benchmark/verify-resources.py "$matrix/profile.json" --inspect
}
case "$2" in
    before)
        capture_limits >"$RUN_DIR/limits-before.json"
        benchmark/db-metrics.sh before </dev/null
        ;;
    sample)
        exec benchmark/resource-samples.sh >"$RUN_DIR/resources.csv"
        ;;
    after)
        capture_limits >"$RUN_DIR/limits-after.json"
        benchmark/db-metrics.sh after </dev/null
        benchmark/check-state.sh </dev/null
        ;;
    *) echo "Choose before, sample, or after." >&2; exit 2 ;;
esac
