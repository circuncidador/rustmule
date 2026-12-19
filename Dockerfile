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
RUN useradd --uid 1000 --create-home mule \
 && mkdir -p /data/config /data/incoming /data/temp \
 && chown -R mule:mule /data
COPY --from=build /usr/local/bin/rustmuled /usr/local/bin/rustmuled

ENV RUSTMULE_API_ADDR=0.0.0.0:8080 \
    RUSTMULE_DATA_DIR=/data/config \
    RUSTMULE_INCOMING_DIR=/data/incoming \
    RUSTMULE_TEMP_DIR=/data/temp \
    RUSTMULE_TCP_PORT=4662 \
    RUSTMULE_UDP_PORT=4672 \
    RUST_LOG=info

USER mule
VOLUME ["/data"]
# 8080: API (keep private) · 4662/tcp: peers (open it for HighID) · 4672/udp: reserved for Kad
EXPOSE 8080 4662/tcp 4672/udp
STOPSIGNAL SIGTERM
CMD ["rustmuled"]
