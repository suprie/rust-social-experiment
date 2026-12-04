# Ngecap social API benchmark

The shared benchmark harness and PostgreSQL schema live in `benchmark/` and `schema.sql`. Run benchmark commands from this directory.

- [laravel-orm](laravel-orm/README.md) contains the existing Laravel Rust ORM app and full benchmark instructions.
- [laravel-sqlx](laravel-sqlx/README.md) serves the same API through Laravel Rust with direct SQLx queries.
- [axum-sqlx](axum-sqlx/README.md) serves the same API directly through Axum and SQLx without Laravel Rust.

The harness selects `laravel-orm` by default. Set `APP_VARIANT=laravel-sqlx` or `APP_VARIANT=axum-sqlx` to select another app. Build the selected app with `(cd "$APP_VARIANT" && cargo build --release --locked)` (or use `laravel-orm` if `APP_VARIANT` is unset).
