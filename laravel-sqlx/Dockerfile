FROM rust:1.99.0-slim-bookworm AS build
WORKDIR /build/laravel-sqlx
COPY laravel-sqlx/Cargo.toml laravel-sqlx/Cargo.lock laravel-sqlx/rust-toolchain.toml ./
COPY laravel-sqlx/src ./src
COPY rust-social-sqlx /build/rust-social-sqlx
COPY rust-social-api /build/rust-social-api
COPY rust-social-core /build/rust-social-core
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN useradd --system --no-create-home benchmark
COPY --from=build /build/laravel-sqlx/target/release/rust-social-benchmark /usr/local/bin/rust-social-benchmark
WORKDIR /app
USER benchmark
ENV SERVER_HOST=0.0.0.0 SERVER_PORT=8000
EXPOSE 8000
ENTRYPOINT ["rust-social-benchmark"]
