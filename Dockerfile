# syntax=docker/dockerfile:1.7
# Backend image: builds rustmuled and runs it as an unprivileged user.

FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates ./crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p rustmuled \
 && cp target/release/rustmuled /usr/local/bin/rustmuled

FROM debian:bookworm-slim
# ca-certificates: root certificates for HTTPS (importing nodes.dat by URL).
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/*
RUN useradd --uid 1000 --create-home mule \
 && mkdir -p /data/config /data/downloads/incoming /data/downloads/temp \
 && chown -R mule:mule /data
COPY --from=build /usr/local/bin/rustmuled /usr/local/bin/rustmuled

ENV RUSTMULE_API_ADDR=0.0.0.0:8080 \
    RUSTMULE_DATA_DIR=/data/config \
    RUSTMULE_INCOMING_DIR=/data/downloads/incoming \
    RUSTMULE_TEMP_DIR=/data/downloads/temp \
    RUSTMULE_TCP_PORT=34423 \
    RUSTMULE_UDP_PORT=42336 \
    RUST_LOG=info

USER mule
VOLUME ["/data"]
# 8080: API (keep private) · 34423/tcp: peers (with the VPN, the forwarded port
# is used instead) · 42336/udp: Kad and global search
EXPOSE 8080 34423/tcp 42336/udp
STOPSIGNAL SIGTERM
CMD ["rustmuled"]
