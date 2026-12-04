# Ngecap social API benchmark

The shared benchmark harness and PostgreSQL schema live in `benchmark/` and `schema.sql`. Run benchmark commands from this directory.

- [laravel-orm](laravel-orm/README.md) contains the existing Laravel Rust ORM app and full benchmark instructions.
- [laravel-sqlx](laravel-sqlx/README.md) serves the same API through Laravel Rust with direct SQLx queries.
- [axum-sqlx](axum-sqlx/README.md) serves the same API directly through Axum and SQLx without Laravel Rust.

The harness selects `laravel-orm` by default. Set `APP_VARIANT=laravel-sqlx` or `APP_VARIANT=axum-sqlx` to select another app. Build the selected app with `(cd "$APP_VARIANT" && cargo build --release --locked)` (or use `laravel-orm` if `APP_VARIANT` is unset).

## Single-host rerun

Use [benchmark/rerun.sh](benchmark/rerun.sh) to restore a clean PostgreSQL database from the fixture snapshot, build and start the selected variant(s), and run warm-up + measurement:

```sh
# Run one variant (e.g. axum-sqlx)
benchmark/rerun.sh axum-sqlx

# Run all three variants on the reference fixture with conformance checks
FIXTURE_SIZE=reference RATE=100 benchmark/rerun.sh --all --conformance
```

## Two-host benchmark (Host A: App + DB, Host B: k6)

1. **On Host A (App + PostgreSQL)**, restore a clean DB, start the app bound to `0.0.0.0`, and generate the self-contained k6 bundle in `benchmark/output/k6-bundle/`:

   ```sh
   FIXTURE_SIZE=reference benchmark/rerun.sh --prepare-only axum-sqlx
   ```

   Ensure port `8000` (or `APP_PORT`) is reachable from Host B.

2. **Copy the bundle from Host A to Host B** (excludes `snapshot.dump`, Rust, and PostgreSQL):

   ```sh
   rsync -avz --delete benchmark/output/k6-bundle/ <host-b>:~/ngecap-k6/
   ```

3. **On Host B (k6 runner)**, run warm-up and measurement against Host A:

   ```sh
   ~/ngecap-k6/run.sh http://<HOST_A_IP>:8000
   ```

   Override `RATE`, `WARM_SECONDS`, `MEASURE_SECONDS`, or `WORKLOAD` as needed (for example `RATE=500 ~/ngecap-k6/run.sh http://<HOST_A_IP>:8000`). Refresh tokens by re-running `--prepare-only` on Host A if a session exceeds the 1-hour JWT lifetime, and re-run `--prepare-only` before switching variants so each starts from a clean database.
