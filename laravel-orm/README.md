# rust-social API benchmark

Run all commands below from the repository root. The default app is `laravel-orm`. Set `APP_VARIANT=laravel-sqlx` to select the SQLx variant and build the corresponding crate. The benchmark harness, Compose configuration, and schema are shared at the repository root.

This repository implements variant A from the [Rust Social API Benchmark PRD](https://chatgpt.com/space/page_016f268e68148191a1d25f4e68055b87). It serves all 16 operations in [OpenAPI v0.1.0](openapi.yaml) through Laravel Rust 0.1.5 and its built-in ORM on PostgreSQL. The original [schema](../schema.sql) is shared by both feed modes.

Set `FEED_MODE=read` for the baseline. It queries posts by the viewer and their current followees. Set `FEED_MODE=write` for the ORM experiment derived from [Benchmark Feed Fan Out on Write](https://chatgpt.com/space/page_bab48997104c8191bf33ad6ec8d6fd92). It queries a delivery table and hydrates the resulting posts through the ORM. Every publish inserts deliveries for the author and current followers in the same transaction. Following backfills eligible posts, unfollowing drops those deliveries, and post deletion cascades. A PostgreSQL advisory transaction lock per author orders these changes against concurrent publishes. Both modes use read-only repeatable-read transactions and batch engagement lookups for returned posts.

The PRD’s Laravel Rust + SQLx and Axum + SQLx comparators and the follow-up’s SQLx-to-SQLx experiment are separate from this implementation.

## Test a running API with k6

With k6 installed, pass the URL of an API seeded with the benchmark fixture.

```sh
benchmark/k6.sh http://127.0.0.1:8000
```

The test signs in once as `user_1`, then sends timeline reads at 20 requests per second for five seconds. It prints the path to `k6.json` under `benchmark/output/`. The URL can include the `/v1` suffix.

## Run a local k6 smoke test

Install k6, Docker Compose, the PostgreSQL 18.6 client tools, Python 3.11 or later, and Rust through `rustup`. Start Docker, then run from the repository root.

```sh
benchmark/k6.sh
```

The command builds the API, starts PostgreSQL in a fresh Compose project, seeds 200 accounts, and runs five seconds of mixed traffic at 20 RPS. It stops the API and removes the database at exit. The printed results directory under `benchmark/output/` keeps `k6.json`, `setup.log`, and `api.log`.

```sh
FEED_MODE=write benchmark/k6.sh
WORKLOAD=login benchmark/k6.sh
```

Set `SMOKE_PORT` if port 18000 is in use. Run `benchmark/k6.sh --help` for the workload, rate, duration, and results options.

## Start the API locally

Install Docker Compose, Python 3.11 or later, and Rust through `rustup`. PostgreSQL and its client tools run in the Compose database container. The package pins Rust 1.99.0 and Laravel Rust 0.1.5. The default Compose configuration uses PostgreSQL 18.6 and caps the app at 1 vCPU and 2 GiB and PostgreSQL at 2 vCPUs and 4 GiB. Use the [small VPS configuration](../README.md#small-vps-benchmark) to benchmark both services on a single 1 vCPU, 2 GB host.

```sh
export POSTGRES_PASSWORD=$(openssl rand -hex 12)
export RUST_SOCIAL_TOKEN_KEY=$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')
export DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/benchmark"
export APP_URL=http://127.0.0.1:8000
export PATH="$PWD/benchmark/pg-tools:$PATH"

docker compose up -d --wait db
(cd "${APP_VARIANT:-laravel-orm}" && cargo build --release --locked)
FIXTURE_SIZE=smoke benchmark/fixture.sh
benchmark/prepare-tokens.sh
docker compose up -d --build app
```

When starting the app with `FEED_MODE=write`, create and backfill the
materialized delivery table after seeding the fixture and before starting the
app:

```sh
psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 \
    -f benchmark/feed.sql \
    -f benchmark/rebuild-feed.sql
```

`schema.sql` deliberately contains only the shared baseline schema, so a
write-mode app pointed at a database that has not run these scripts will fail
when it reads `feed_deliveries`.

Run these commands from the repository root. The client wrappers use the running `db` container and access files in the repository through its bind mount. Keep `DATABASE_URL` pointed at `127.0.0.1:5432` for these commands; that address is resolved inside the database container.

Use a new empty database for fixture generation. `FIXTURE_SIZE=smoke` gives a 200-account fixture. Omit the setting for the reference fixture of 100,000 accounts, 1 million posts, 5 million follows, 10 million likes, and 2 million comments. The reference celebrity is user `1` with exactly 10,000 followers. The manifest records actual counts, degree and engagement percentiles, a low-follower author, the generator seed, and the SHA-256 of the database dump. All accounts share the synthetic password `rust-social-fixture-password` and its fixture Argon2id hash. The API uses a separate dummy hash at the same cost for unknown usernames and permits up to eight simultaneous password verifications.

To create a separate reference database, generate its fixture and tokens, and restart the app against it, run `benchmark/setup-reference.sh` after the setup above. It requires the existing `DATABASE_URL`, `POSTGRES_PASSWORD`, and `RUST_SOCIAL_TOKEN_KEY`. Set `BENCH_DB` to choose an unused database name and `FIXTURE_DIR` to choose a new output directory. Apply the printed exports in your shell before running benchmarks. If setup fails after creating the database, choose a new database name and output directory for a retry.

Use a disposable database for conformance because the suite exercises writes. Set `BASE_URL` to the app address when it differs from the default.

```sh
python3 benchmark/conformance.py
```

To test the second mode, restore the snapshot to a new database and rebuild deliveries before starting the app. Use the same signing key and fixture tokens.

```sh
export FEED_MODE=write BENCH_DB=benchmark_write
export RUN_DIR=benchmark/output/conformance-write
createdb --maintenance-db="$DATABASE_URL" "$BENCH_DB"
export DATABASE_URL="postgres://benchmark:$POSTGRES_PASSWORD@127.0.0.1:5432/$BENCH_DB"
benchmark/restore.sh
docker compose up -d --force-recreate app
python3 benchmark/conformance.py | tee "$RUN_DIR/conformance.log"
```

## Reproduce the benchmark

1. Generate one reference fixture and snapshot. Run conformance with each mode on a disposable restoration and retain its output. Use fresh databases for each measured repeat. Restore with `benchmark/restore.sh`, which validates the snapshot checksum, updates planner statistics, and records feed rebuild time and storage before the workload.
2. Run k6 1.8.3 on separate compute. Verify that it can generate the highest planned rate without exhausting CPU, network bandwidth, or VUs. Set `APP_BIND` and `APP_URL` to the benchmark endpoint reachable by the load host. Laravel checks the host against `APP_URL`. Copy the fixture manifest, follower ID lists, and pre-issued token file to the load host. Refresh tokens between runs because they expire after one hour.
3. Capture mixed-workload cursors once from the unmodified reference snapshot with `python3 benchmark/prepare-pages.py > pages.json`. Reuse that file in both feed modes. The schedule has 32% timeline, 21% post detail, 8% profile, 18% other list reads, and 21% writes. Lists use first pages 80% of the time and sample prepared second and third pages 15% and 5% of the time where available. First pages use the default size of 20 and prepared pages use 4. Fixture records reserved for deletions use distinct IDs per phase.
4. Test offered rates of 100, 250, 500, 1,000, 2,500, and 5,000 RPS. Use three repeats per workload and rate, alternating the starting mode on each repeat. Warm for 120 seconds and measure for 600 seconds. Include at least 1,000 successful samples per operation for a credible P99. Use a longer window for an insufficient operation and match that window across modes. The mixed scenario issues one request per iteration. The high- and low-follower scenarios issue one publish per 100 offered requests with the remainder assigned to timelines of the author’s seeded followers. The login scenario exercises verification and signing by itself. Contention concentrates edge writes on shared keys, while conformance checks concurrent delete and repost sequences.
5. On the application host, after warm-up and immediately before measurement, run `benchmark/db-metrics.sh before`. During measurement, save `benchmark/resource-samples.sh > "$RUN_DIR/resources.csv"`. After k6 drains in-flight work, run `benchmark/db-metrics.sh after`. WAL position deltas are cluster-wide, so keep the PostgreSQL instance dedicated to the run. The statement CSV records executed SQL. For representative plans, run the following after the measured window, with `write_feed=1` for write mode.

   ```sh
   psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -v viewer=2 -v write_feed=0 \
       -f benchmark/diagnostic-plans.sql > "$RUN_DIR/plans.txt"
   ```

6. Copy the matching conformance log to `"$RUN_DIR/conformance.log"` and run `benchmark/check-state.sh`. In write mode, it compares all materialized deliveries with the source graph. Save `run.json` in the same directory with the variant, mode, repeat number and configured pool cap, for example `{"variant":"laravel-orm","mode":"read","repeat":1,"pool_cap":10}`. The [matrix runner](../README.md#single-host-benchmark) records effective limits and container state before and after measurement. Include the equivalent captures when running manually. Record k6 host capacity and run order with the matrix.

On the k6 host, point `FIXTURE_DIR` and `PAGES_FILE` at the copied inputs. Use the same `RUN_DIR` for warm-up and measurement. If the app and k6 run on separate hosts, copy the artifacts into one results directory before reporting.

```sh
export BASE_URL=http://benchmark-host:8000
export FIXTURE_DIR=/path/to/fixture
export PAGES_FILE=/path/to/pages.json
export WORKLOAD=mixed RATE=100 WORKLOAD_SEED=20261202
export RUN_DIR=benchmark/output/matrix/read-mixed-100-1

benchmark/k6.sh warm
# Capture the database starting point and start resource sampling.
benchmark/k6.sh measure
```

Warm-up saves `warm.json`. Measurement saves `k6.json` and `k6-points.json.gz`. The command returns the k6 exit status and keeps the artifacts if a threshold fails. For matched diagnostic runs set `BENCH_DIAGNOSTICS=1` on both the app and k6. Diagnostics collect Laravel query listener events per request, estimate pool acquisition overhead as total transaction-start time minus the reported `BEGIN` time, and count the rows inserted by post fan-out. The estimate includes local transaction setup overhead. Use PostgreSQL statement stats and the representative plans to compare SQL work before assigning a bottleneck. The report groups diagnostic runs separately from the primary runs.

```sh
python3 benchmark/report.py benchmark/output/matrix > benchmark/output/matrix/report.md
```

The report lists the highest tested rate for which every repeat meets the per-operation targets, unexpected failures stay below 0.1%, correctness passes, and k6 drops zero iterations. It also flags the first failed rate and any operation with insufficient P99 samples.

[Local verification results](benchmark/results/README.md) include the generated reference fixture manifest, correctness checks, and k6 smoke summaries.
