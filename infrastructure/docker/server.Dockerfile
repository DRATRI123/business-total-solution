FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --locked --release -p businessos-server && cp target/release/businessos-server /businessos-server

FROM debian:bookworm-slim
RUN useradd --system --uid 10001 businessos
COPY --from=build /businessos-server /usr/local/bin/
USER businessos
EXPOSE 8080
ENTRYPOINT ["businessos-server"]
CMD ["serve"]
