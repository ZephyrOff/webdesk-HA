# Built locally by the Supervisor on first install (no prebuilt image): the first build compiles
# the Rust server and can take several minutes, especially on ARM.
FROM rust:1-bookworm AS build
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake clang \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src

# Build dependencies first so source-only changes rebuild quickly.
COPY app/Cargo.toml app/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/webdesk-browser target/release/deps/webdesk_browser*

# COPY keeps the original file mtimes, which can be OLDER than the dummy build above: cargo would
# then consider the package up to date and ship the empty `fn main() {}` binary (a container that
# starts and exits immediately, without any log). Force a real rebuild, then check the result.
COPY app/src ./src
RUN touch src/*.rs \
    && rm -rf target/release/.fingerprint/webdesk-browser-* \
    && cargo build --release --locked \
    && ./target/release/webdesk-browser --version | grep -q '^webdesk-browser '

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/webdesk-browser /usr/local/bin/webdesk-browser
COPY app/static /app/static
ENV STATIC_DIR=/app/static DATA_DIR=/data LISTEN=0.0.0.0:8099 RUST_LOG=webdesk_browser=info
EXPOSE 8099
CMD ["webdesk-browser"]
