#!/usr/bin/env bash
set -euo pipefail
: "${DATABASE_URL:?Set DATABASE_URL to the run database}"
output=${RUN_DIR:?Set RUN_DIR to the directory for the run results}
mkdir -p "$output"
psql_run=(psql -X --dbname="$DATABASE_URL" -v ON_ERROR_STOP=1)
case "${1:-}" in
    before)
        "${psql_run[@]}" -c 'CREATE EXTENSION IF NOT EXISTS pg_stat_statements'
        "${psql_run[@]}" -c 'SELECT pg_stat_statements_reset(0, (SELECT oid FROM pg_database WHERE datname = current_database()), 0)'
        dest="$output/db-before.json"
        ;;
    after) dest="$output/db-after.json" ;;
    *) echo "Usage: benchmark/db-metrics.sh {before|after}" >&2; exit 2 ;;
esac
"${psql_run[@]}" -Atc "
    SELECT json_build_object(
        'lsn', pg_current_wal_insert_lsn()::text, 'database', current_database(),
        'version', current_setting('server_version'),
        'fsync', current_setting('fsync'),
        'full_page_writes', current_setting('full_page_writes'),
        'synchronous_commit', current_setting('synchronous_commit'),
        'shared_buffers', current_setting('shared_buffers'),
        'max_connections', current_setting('max_connections'),
        'connections', (SELECT coalesce(json_agg(counts), '[]'::json) FROM (
            SELECT application_name, state, wait_event_type, wait_event, count(*) AS connections
            FROM pg_stat_activity
            WHERE datname = current_database() AND backend_type = 'client backend' AND pid <> pg_backend_pid()
            GROUP BY application_name, state, wait_event_type, wait_event
        ) counts)
    )" >"$dest"
if [[ "$1" == after ]]; then
    "${psql_run[@]}" -c "\copy (SELECT queryid, query, calls, rows, total_plan_time, total_exec_time, shared_blks_hit, shared_blks_read, temp_blks_written, wal_records, wal_bytes FROM pg_stat_statements WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) ORDER BY total_exec_time DESC) TO STDOUT WITH CSV HEADER" >"$output/statements.csv"
    if [[ "${FEED_MODE:-read}" == write ]]; then
        "${psql_run[@]}" -Atc "SELECT json_build_object('rows', count(*), 'bytes', pg_total_relation_size('feed_deliveries')) FROM feed_deliveries" >"$output/feed-after.json"
    else
        echo '{"rows":0,"bytes":0}' >"$output/feed-after.json"
    fi
fi
