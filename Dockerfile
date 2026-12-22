FROM rust:1.99-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
RUN cargo build --locked --release --no-default-features

FROM debian:bookworm-slim
ARG DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl ffmpeg calibre poppler-utils tzdata && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /build/target/release/shelf-reader /usr/local/bin/shelf-reader
RUN mkdir -p /data /cache && chmod 777 /data /cache
ENV APP_DATA=/data AUDIO_CACHE=/cache PORT=8090 HOME=/tmp QT_QPA_PLATFORM=offscreen
USER 1000:1000
EXPOSE 8090
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s CMD curl --fail --silent http://127.0.0.1:${PORT}/health || exit 1
CMD ["shelf-reader", "--serve"]
