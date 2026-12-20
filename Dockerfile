# syntax=docker/dockerfile:1

FROM node:24-bookworm-slim AS web
WORKDIR /app
COPY package.json package-lock.json ./
RUN npm ci
COPY index.html tsconfig.json vite.config.ts ./
COPY public public
COPY src src
RUN npm run build

FROM rust:1.100.1-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web /app/crates/webui/dist crates/webui/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/app/target \
    cargo build --release --locked --package reoxide-server && cp target/release/reoxide-server /

# Only the binary, for releases: docker build --target binary --output dist .
FROM scratch AS binary
COPY --from=build /reoxide-server /

FROM gcr.io/distroless/cc-debian12:nonroot
LABEL org.opencontainers.image.source=https://github.com/lifeofguenter/reoxide-adserver
LABEL org.opencontainers.image.licenses=GPL-3.0-only
COPY --from=build /reoxide-server /usr/local/bin/
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/reoxide-server"]
CMD ["serve"]
