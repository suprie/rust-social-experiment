# Pure Axum + SQLx comparison

This app serves all 16 OpenAPI operations directly through Axum and SQLx without `laravel-rust`. It uses the shared schema and supports both `FEED_MODE=read` and `FEED_MODE=write`.

From the repository root, select this app before following the [shared benchmark instructions](../laravel-orm/README.md):

```sh
export APP_VARIANT=axum-sqlx
(cd "$APP_VARIANT" && cargo build --release --locked)
```

The server reads `SERVER_HOST` (default `127.0.0.1`), `SERVER_PORT` (default `8000`), `DATABASE_URL`, and `DB_MAX_CONNECTIONS` (default `10`) from the process environment. With `BENCH_DIAGNOSTICS=1`, the diagnostic headers report application SQL statements, elapsed pool acquisition time, and rows inserted by post fan-out.
