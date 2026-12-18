# syntax=docker/dockerfile:1
ARG PG_MAJOR=18

# The builder stage has the Rust toolchain, cargo-pgrx, and the PGDG
# Postgres headers, but no Lead source.  CI runs the tests in it as the
# postgres user (Postgres refuses to run as root), so the directories that
# cargo and `cargo pgrx test` write to are world-writable.
FROM postgres:${PG_MAJOR}-trixie AS builder
ARG PG_MAJOR
ENV DEBIAN_FRONTEND=noninteractive \
    RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PGRX_HOME=/usr/local/pgrx \
    USER=postgres \
    CARGO_NET_RETRY=10 \
    CARGO_HTTP_MULTIPLEXING=false \
    PATH=/usr/local/cargo/bin:$PATH \
    PG_CONFIG=/usr/lib/postgresql/${PG_MAJOR}/bin/pg_config

RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        build-essential \
        ca-certificates \
        clang \
        curl \
        git \
        libclang-dev \
        libicu-dev \
        libssl-dev \
        pkg-config \
        postgresql-server-dev-${PG_MAJOR} \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY rust-toolchain.toml .
COPY --from=rust:1.99.1-slim-trixie@sha256:f6c4a35d21dbb3c89d7a8d056c193e94fc09037f2b58dd858b09c39a47dd02d7 /usr/local/rustup /usr/local/rustup
COPY --from=rust:1.99.1-slim-trixie@sha256:f6c4a35d21dbb3c89d7a8d056c193e94fc09037f2b58dd858b09c39a47dd02d7 /usr/local/cargo /usr/local/cargo
RUN rustup toolchain install --no-self-update \
    && rustup component add clippy

RUN cargo install cargo-pgrx --version 0.20.1 --locked \
    && cargo pgrx init --pg${PG_MAJOR}=${PG_CONFIG} \
    && rm -rf "$CARGO_HOME/registry" \
    && chmod -R a+rwX "$CARGO_HOME" "$PGRX_HOME" \
        "$(${PG_CONFIG} --pkglibdir)" "$(${PG_CONFIG} --sharedir)/extension"

FROM builder AS package
ARG PG_MAJOR
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo pgrx package --debug --package tin \
        --no-default-features --features pg${PG_MAJOR} \
        --pg-config ${PG_CONFIG} --out-dir /out

# CI replaces this stage with the files from its own `cargo pgrx package`
# run, using `--build-context artifacts=<dir>`, and then skips the package
# stage.
FROM scratch AS artifacts
COPY --from=package /out/ /

FROM postgres:${PG_MAJOR}-trixie
ARG PG_MAJOR

LABEL org.opencontainers.image.title="Lead" \
      org.opencontainers.image.description="PostgreSQL ${PG_MAJOR} with the Lead extension (debug build, for development and CI, not production)" \
      org.opencontainers.image.source="https://github.com/planetscale/lead" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later"

COPY --from=artifacts / /
COPY docker/initdb-tin.sql /docker-entrypoint-initdb.d/10-tin.sql

EXPOSE 5432
