# rust-social API benchmark

The shared benchmark harness and PostgreSQL schema live in `benchmark/` and `schema.sql`. Run benchmark commands from this directory.

- [laravel-orm](laravel-orm/README.md) contains the existing Laravel Rust ORM app and full benchmark instructions.
- [laravel-sqlx](laravel-sqlx/README.md) serves the same API through Laravel Rust with direct SQLx queries.
- [axum-sqlx](axum-sqlx/README.md) serves the same API directly through Axum and SQLx without Laravel Rust.

The standalone fixture tools select `laravel-orm` by default. The rerun wrapper selects `axum-sqlx` when no variant is specified. Set `APP_VARIANT=laravel-sqlx` or `APP_VARIANT=axum-sqlx` to select another app. Build the selected app with `(cd "$APP_VARIANT" && cargo build --release --locked)` (or use `laravel-orm` if `APP_VARIANT` is unset).

## Single-host benchmark

Use the repository's default resource profile on a Docker host with at least 4 CPUs and 7 GiB available to Docker. The app is limited to 1 CPU and 2 GiB. PostgreSQL is limited to 2 CPUs and 4 GiB. Use an 8 GiB or larger Docker VM when k6 also runs on this machine. Install Docker Compose, Rust, Python 3.11+, k6, and PostgreSQL client tools that can read the fixture dump.

```sh
# Short harness smoke check
benchmark/rerun.sh axum-sqlx

# Three variants, three fresh restores per variant, rotating variant order
FIXTURE_SIZE=reference RATE=100 MEASURE_SECONDS=1200 REPEATS=3 PREALLOCATED_VUS=80 MAX_VUS=120 \
  FEED_MODE=read benchmark/rerun.sh --all --conformance

# Reuse the same snapshot and settings for the write-feed matrix
FIXTURE_SIZE=reference RATE=100 MEASURE_SECONDS=1200 REPEATS=3 PREALLOCATED_VUS=80 MAX_VUS=120 \
  FEED_MODE=write benchmark/rerun.sh --all --conformance
```

To compare both feed modes in one report, pass both printed matrix directories. `--require-reference` also checks every expected repeat at 100 RPS and returns a failure status when a capture is missing or ineligible, or when the fixtures or settings differ across runs.

```sh
python3 benchmark/report.py READ_MATRIX WRITE_MATRIX --repeats 3 --require-reference
```

When a failed capture has been retried, pass its successful replacement and the other selected run directories explicitly. Keep the original capture in its project report for diagnosis.

The runner prints the artifact directory and unique Compose project. It never rewrites the source snapshot or any existing database. It stops its services after the matrix and retains the volume for inspection. Each repeat uses a fresh measurement database and checks its final state. With `--conformance`, each implementation also gets a separate restore for its conformance suite. Successful conformance evidence is reused only within the same implementation, feed mode, and matrix. Three repeats across three implementations retain 12 databases per feed mode. Budget for the databases, PostgreSQL indexes and WAL, and k6 artifacts. Use `FIXTURE_DIR` to reuse a specific complete fixture across runs. Mixed warm-up uses reads only. Before warm-up the runner verifies the reserved deletion pairs and compares cursor fixtures across variants. The raw HTTP points tag pagination depth and size. First pages use the API default of 20 and prepared cursor pages use 4 so the same schedule works with the smoke fixture.

For a local matrix on a host with limited storage, explicitly add `--cleanup-scratch` alongside `--conformance`. This permanently removes each conformance restore after its suite succeeds and each measurement restore after k6, the state check, and artifact collection succeed. Only databases created by that invocation are eligible. The batch stops at the first failure and retains that database for inspection. Budget disk space for at least one full restore, its indexes and WAL. Set `START_REPEAT` to keep repeat numbers consistent when collecting the remaining slots in another project. Use the combined report to check the full matrix.

If Docker exhausts its default address pools, append `:compose.benchmark-network.yaml` to `COMPOSE_FILE` and set `BENCH_NETWORK_SUBNET` to an unused private IPv4 subnet for the new project. Check the Docker subnets and host routes for overlap first. The runner records the subnet in `compose-network-subnet.txt`. Use that value for later Compose commands targeting the project.

At 100 RPS, the two 1%-share delete operations need at least 1,000 seconds each to reach 1,000 successful samples. The 1,200-second example leaves headroom. Keep this sample count in mind when testing lower rates. Warm-up must finish with zero unexpected responses and dropped iterations before measurement starts. A passing measurement group needs adequate per-operation samples, fewer than 0.1% unexpected responses, zero dropped iterations, passing conformance and post-run state checks, and matching run settings. Keep raw k6 points and database captures. Increase k6's `PREALLOCATED_VUS` and `MAX_VUS` for all variants together if the generator cannot deliver the target rate. Check the generator's CPU, memory and network separately before attributing drops to the API.

Set `DB_MAX_CONNECTIONS` to compare pool caps in separate matrices.

```sh
for cap in 5 10 20; do
  FIXTURE_SIZE=reference RATE=100 MEASURE_SECONDS=1200 REPEATS=3 \
    DB_MAX_CONNECTIONS="$cap" benchmark/rerun.sh --all --conformance
done
```

The SQLx variants share the same pool and query code. The ORM uses its framework-managed pool. The pinned implementations are lazy with zero minimum connections, a 30-second acquisition timeout, a 30-minute maximum lifetime, a 10-minute idle timeout, and a health check after 60 seconds idle. Both use SQLx’s 100-entry default statement cache per connection for the configured connection URL. PostgreSQL connection counts before and after measurement are snapshots and can miss transient peaks. The ORM pool-wait estimate and the explicit SQLx acquisition timings have different scopes. Statement captures expose calls and affected rows, including differences caused by concurrent idempotent writes.

## Two-host benchmark

For a whole-stack VPS experiment, use a Linux host with 1 vCPU and 2 GB RAM. The override shares host resources between PostgreSQL and the app and sets PostgreSQL `shared_buffers` to 256 MB. Keep the same override for every variant and feed mode. On a larger host measuring the capped containers, omit `COMPOSE_FILE`.

```sh
# Host A
COMPOSE_FILE=compose.yaml:compose.small-vps.yaml FIXTURE_SIZE=reference \
  RATE=100 MEASURE_SECONDS=1200 benchmark/rerun.sh --prepare-only --conformance axum-sqlx

# Copy the printed bundle directory to Host B as a fresh directory.
# On Host B, use the prepared settings and the address reachable from that host.
./k6-bundle/run.sh http://HOST_A:8000
```

Run each prepared bundle once against its fresh database and start it within the one-hour token lifetime. The bundle contains bearer tokens. Transfer it privately and limit access to the app port on Host A. Set `APP_URL` on Host A if the app needs to advertise its external URL. Keep the printed run metadata with the returned k6 files. The bundled command captures k6 evidence. For a full report, run the phases separately and collect Host A data around measurement.

1. Run `./k6-bundle/run.sh http://HOST_A:8000 warm` on Host B.
2. Run `benchmark/collect-remote.sh RUN_DIR before` on Host A. In a second terminal on Host A, run `benchmark/collect-remote.sh RUN_DIR sample`. Here `RUN_DIR` is the directory containing the generated bundle.
3. Run `./k6-bundle/run.sh http://HOST_A:8000 measure` on Host B. Stop the sampler with Ctrl+C after measurement.
4. On Host A, run `benchmark/collect-remote.sh RUN_DIR after`. Copy the contents of Host B’s `k6-bundle/results` directory into `RUN_DIR` and run `python3 benchmark/report.py MATRIX_DIR --repeats 1` against its parent directory. Record the generator hardware and utilization separately.

Before preparing another variant on the same port, stop the previous project from the repo root. The placeholder password is used only for Compose interpolation.

```sh
POSTGRES_PASSWORD=unused COMPOSE_FILE="$(cat MATRIX_DIR/compose-file.txt)" \
  docker compose -p "$(cat MATRIX_DIR/compose-project.txt)" stop
```
