FROM rust:1-slim AS web
RUN rustup target add wasm32-unknown-unknown && cargo install wasm-bindgen-cli --version 0.2.130 --locked
WORKDIR /src
COPY . .
# The cache mounts keep built crates between deploys, so a deploy only builds the changed code again.
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target bash web/build.sh

FROM rust:1-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p kickback-server

FROM debian:bookworm-slim
COPY --from=build /src/target/release/kickback-server /usr/local/bin/kickback-server
COPY --from=web /src/dist /srv/web
ENV KICKBACK_WEB=/srv/web
# The leaderboard file. Soroi Deploy keeps /data between deploys when the app's data path is /data.
ENV KICKBACK_DATA=/data
RUN mkdir -p /data
EXPOSE 3000
CMD ["kickback-server"]
