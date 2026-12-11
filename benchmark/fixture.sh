#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${DATABASE_URL:?Set DATABASE_URL to a new empty benchmark database}"
output=${OUTPUT_DIR:-benchmark/output/fixture}
mkdir -p "$output"
app=${APP_BIN:-${APP_VARIANT:-laravel-orm}/target/release/rust-social-benchmark}
size=${FIXTURE_SIZE:-reference}
case "$size" in
    reference) fixture=(users=100000 posts_per_user=10 celebrity_followers=10000 hot_users=1000 regular_degree=49 extra_edges=90000 likes_ordinary=2 likes_hot=82 comments_ordinary=1 comments_hot=11) ;;
    comparison) fixture=(users=25000 posts_per_user=10 celebrity_followers=10000 hot_users=250 regular_degree=49 extra_edges=15000 likes_ordinary=2 likes_hot=82 comments_ordinary=1 comments_hot=11) ;;
    capacity) fixture=(users=2000 posts_per_user=10 celebrity_followers=500 hot_users=50 regular_degree=49 extra_edges=1000 likes_ordinary=2 likes_hot=82 comments_ordinary=1 comments_hot=11) ;;
    smoke) fixture=(users=200 posts_per_user=10 celebrity_followers=40 hot_users=20 regular_degree=9 extra_edges=100 likes_ordinary=1 likes_hot=41 comments_ordinary=1 comments_hot=11) ;;
    *) echo "FIXTURE_SIZE must be reference, comparison, capacity, or smoke" >&2; exit 2 ;;
esac
fixture+=(seed="${FIXTURE_SEED:-20261202}")
flags=()
for pair in "${fixture[@]}"; do
    [[ "${pair#*=}" =~ ^[0-9]+$ ]] || exit 2
    flags+=(-v "$pair")
done
psql_run=(psql -X --dbname="$DATABASE_URL" -v ON_ERROR_STOP=1)
case "${1:-seed}" in
    seed)
        hash_args=(fixture-hash)
        if [[ -n "${FIXTURE_ARGON2_ITERATIONS:-}" ]]; then
            hash_args+=("$FIXTURE_ARGON2_ITERATIONS")
        fi
        hash=$("$app" "${hash_args[@]}")
        "${psql_run[@]}" -f schema.sql
        "${psql_run[@]}" "${flags[@]}" -v "fixture_hash=$hash" -f benchmark/fixture.sql
        ;;
    snapshot) ;;
    *) echo "Usage: benchmark/fixture.sh [seed|snapshot]" >&2; exit 2 ;;
esac
"${psql_run[@]}" "${flags[@]}" -v "fixture_size=$size" -At -f benchmark/manifest.sql >"$output/manifest.raw.json"
"${psql_run[@]}" -Atc "SELECT follower_id FROM follows WHERE followee_id = 1 ORDER BY follower_id" >"$output/high-followers.txt"
low_author=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["low_author"]["id"])' "$output/manifest.raw.json")
"${psql_run[@]}" -At -v "low_author=$low_author" >"$output/low-followers.txt" <<'SQL'
SELECT follower_id FROM follows WHERE followee_id = :low_author ORDER BY follower_id;
SQL
pg_dump --dbname="$DATABASE_URL" -Fc --no-owner --no-privileges -f "$output/snapshot.dump"
python3 - "$output" <<'PY'
import hashlib
import json
import sys
from pathlib import Path

output = Path(sys.argv[1])
raw = output / "manifest.raw.json"
manifest = json.loads(raw.read_text())
with (output / "snapshot.dump").open("rb") as dump:
    manifest["snapshot_sha256"] = hashlib.file_digest(dump, "sha256").hexdigest()
(output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
raw.unlink()
PY
