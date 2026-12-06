# NX2 Station without a window: the DNS + HTTP services and their web
# page. Build with `docker build -t nx2-station .`; see the README for
# how to run it.

FROM rust:1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs scripts.example.yaml ./
COPY assets ./assets
COPY lang ./lang
COPY src ./src
COPY tests ./tests
# Only the headless build: no window toolkit is compiled or needed.
RUN cargo build --release --locked --no-default-features --features web --bin nx2-station-web

FROM debian:stable-slim
# The certificates serve the scripts' own downloads; the program
# carries its own for the ban-list update.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/nx2-station-web /usr/local/bin/nx2-station-web
# Settings, the ban list, scripts.yaml and the scripts' runtimes all
# live under /data: mount a volume there to keep them.
ENV XDG_CONFIG_HOME=/data/config \
    XDG_DATA_HOME=/data/share \
    NX2_WEB_ADDR=0.0.0.0:8080
VOLUME /data
# DNS for the consoles, the connection-test page, the admin page.
EXPOSE 53/udp 53/tcp 80/tcp 8080/tcp
ENTRYPOINT ["/usr/local/bin/nx2-station-web"]
