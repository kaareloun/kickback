FROM rust:1-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p kickback-server

FROM debian:bookworm-slim
COPY --from=build /src/target/release/kickback-server /usr/local/bin/kickback-server
EXPOSE 3000
CMD ["kickback-server"]
