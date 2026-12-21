# syntax=docker/dockerfile:1

FROM node:26-trixie-slim AS web
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY index.html tsconfig.json vite.config.ts ./
COPY public public
COPY src src
RUN npm run build

FROM rust:1.100.1-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web /app/crates/webui/dist crates/webui/dist
# The server's build reads uap-core's rules for naming browsers and systems.
COPY --from=web /app/node_modules/uap-core/regexes.yaml node_modules/uap-core/regexes.yaml
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/app/target \
    cargo build --release --locked --package reoxide-server && cp target/release/reoxide-server /

# CI puts the file it has tested here, and nothing above runs: --build-context binary=<its folder>
FROM scratch AS binary
COPY --from=build /reoxide-server /

# Not older than the Ubuntu of CI, or the binary would not find its C library.
FROM gcr.io/distroless/cc-debian13:nonroot
LABEL org.opencontainers.image.source=https://github.com/lifeofguenter/reoxide-adserver
LABEL org.opencontainers.image.licenses=GPL-3.0-only
COPY --from=binary --chmod=755 /reoxide-server /usr/local/bin/
EXPOSE 8080
# There is no shell and no curl in here, so the server checks itself.
HEALTHCHECK --interval=10s --timeout=10s --start-period=60s --start-interval=1s \
    CMD ["/usr/local/bin/reoxide-server", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/reoxide-server"]
CMD ["serve"]
