FROM rust:1.99.0-slim-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN useradd --system --no-create-home benchmark
COPY --from=build /build/target/release/ngecap-benchmark /usr/local/bin/ngecap-benchmark
WORKDIR /app
USER benchmark
ENV SERVER_HOST=0.0.0.0 SERVER_PORT=8000
EXPOSE 8000
ENTRYPOINT ["ngecap-benchmark"]
