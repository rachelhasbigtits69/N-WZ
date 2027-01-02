# syntax=docker/dockerfile:1
# Build the RMLX binary with the exact Rust toolchain pinned by rust-toolchain.toml.
FROM rust:1.100.1-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake clang pkg-config nasm ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY . .
RUN cargo build --release --locked -p rmlx --features mongo \
    && install -D -m 0755 target/release/rmlx /out/rmlx \
    && install -D -m 0755 packaging/run.sh /out/run.sh \
    && install -D -m 0644 config_sample.toml /out/config_sample.toml

# Runtime image: keep build tools and Rust out of the final image.
FROM debian:bookworm-slim AS runtime
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates ffmpeg aria2 curl rclone p7zip-full unrar-free \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 1000 rmlx \
    && useradd --uid 1000 --gid 1000 --create-home --home-dir /rmlx rmlx \
    && mkdir -p /rmlx/data /rmlx/downloads \
    && chown -R 1000:1000 /rmlx

WORKDIR /rmlx
COPY --from=builder --chown=1000:1000 /out/rmlx /rmlx/rmlx
COPY --from=builder --chown=1000:1000 /out/run.sh /rmlx/run.sh
COPY --from=builder --chown=1000:1000 /out/config_sample.toml /rmlx/config_sample.toml

USER 1000:1000
VOLUME ["/rmlx/data", "/rmlx/downloads"]
ENTRYPOINT ["/rmlx/run.sh"]
