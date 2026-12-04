# Laravel SQLx comparison

This app serves all 16 [OpenAPI operations](openapi.yaml) through Laravel Rust and uses SQLx directly for PostgreSQL. It uses the shared schema and supports both `FEED_MODE=read` and `FEED_MODE=write`.

From the repository root, select this app before following the shared setup instructions. [Shared benchmark instructions](../laravel-orm/README.md)

```sh
export APP_VARIANT=laravel-sqlx
(cd "$APP_VARIANT" && cargo build --release --locked)
```

The SQLx pool reads `DATABASE_URL` and `DB_MAX_CONNECTIONS` from the process environment. The pool defaults to 10 connections. With `BENCH_DIAGNOSTICS=1`, the diagnostic headers report application SQL statements, elapsed pool acquisition time, and rows inserted by post fan-out.
