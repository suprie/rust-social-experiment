#!/usr/bin/env bash
set -euo pipefail
: "${DATABASE_URL:?Set DATABASE_URL to the run database}"
output=${RUN_DIR:?Set RUN_DIR to the directory for the run results}
psql_run=(psql -X --dbname="$DATABASE_URL" -v ON_ERROR_STOP=1)
if [[ "${FEED_MODE:-read}" == write ]]; then
    status=$("${psql_run[@]}" -At -f "$(dirname "$0")/check-feed.sql")
else
    status=$("${psql_run[@]}" -Atc "
        SELECT NOT EXISTS (
            SELECT FROM pg_constraint WHERE conrelid IN (
                'users'::regclass, 'posts'::regclass, 'follows'::regclass, 'likes'::regclass, 'comments'::regclass
            ) AND NOT convalidated
        )")
fi
[[ "$status" == t ]]
if [[ -s "$output/conformance.log" ]] && grep -q '^PASS equivalent_deliveries$' "$output/conformance.log"; then
    echo '{"correctness_passed":true}' >"$output/correctness.json"
else
    echo 'Attach this mode’s passing conformance log before reporting the run' >&2
    exit 1
fi
