#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${DATABASE_URL:?Set DATABASE_URL to a new empty run database}"
fixture=${FIXTURE_DIR:-benchmark/output/fixture}
output=${RUN_DIR:?Set RUN_DIR to the directory for the run results}
mkdir -p "$output"
psql_run=(psql -X --dbname="$DATABASE_URL" -v ON_ERROR_STOP=1)
python3 - "$fixture" <<'PY'
import hashlib
import json
import sys
from pathlib import Path

fixture = Path(sys.argv[1])
with (fixture / "snapshot.dump").open("rb") as dump:
    actual = hashlib.file_digest(dump, "sha256").hexdigest()
if actual != json.loads((fixture / "manifest.json").read_text())["snapshot_sha256"]:
    sys.exit("Snapshot checksum does not match the manifest")
PY
pg_restore --exit-on-error --no-owner --no-privileges --dbname="$DATABASE_URL" "$fixture/snapshot.dump"
"${psql_run[@]}" -c 'ANALYZE'
cp "$fixture/manifest.json" "$output/fixture.json"
case "${FEED_MODE:-read}" in
    write)
        "${psql_run[@]}" -f benchmark/feed.sql
        { time "${psql_run[@]}" -f benchmark/rebuild-feed.sql; } 2>"$output/feed-rebuild.time"
        "${psql_run[@]}" -Atc "SELECT json_build_object('rows', count(*), 'bytes', pg_total_relation_size('feed_deliveries')) FROM feed_deliveries" >"$output/feed-before.json"
        ;;
    read) echo '{"rows":0,"bytes":0}' >"$output/feed-before.json" ;;
    *) echo "FEED_MODE must be read or write" >&2; exit 2 ;;
esac
