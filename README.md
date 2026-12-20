# reoxide Ad Server

[![CI](https://github.com/lifeofguenter/reoxide-adserver/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/lifeofguenter/reoxide-adserver/actions/workflows/ci.yml)
[![Coverage](https://coveralls.io/repos/github/lifeofguenter/reoxide-adserver/badge.svg?branch=main)](https://coveralls.io/github/lifeofguenter/reoxide-adserver?branch=main)
[![Release](https://img.shields.io/github/v/release/lifeofguenter/reoxide-adserver)](https://github.com/lifeofguenter/reoxide-adserver/releases)
[![License](https://img.shields.io/github/license/lifeofguenter/reoxide-adserver)](LICENSE)

An ad server with the features of [Revive Adserver](https://github.com/revive-adserver/revive-adserver),
written in Rust, with an admin in React. One binary that needs Postgres, Redis and S3.

## Try it

Needs Docker.

```sh
docker compose up --build --detach
docker compose logs server
```

Open the link in the log to create the first administrator. There is a sample campaign, whose ads are
on the page at <http://localhost:8094>.

## Develop

Needs Rust, Node.js 24 and Docker.

```sh
cp .env.example .env
docker compose up --detach postgres redis bucket
npm ci && npm run build
cargo run -- migrate
cargo run -- serve
```

Open the link it prints to create the first administrator. `npm run dev` in another terminal shows changes to the admin at once. The tests start what they need:

```sh
cargo test --workspace
npm test
npx playwright install && npm run test:browser
```

## More

- [Configuration](docs/configuration.md) for production. Images are at `ghcr.io/lifeofguenter/reoxide-adserver`.
  The binaries of a release need Ubuntu 24.04, Debian 13 or newer.
- [Differences from Revive](docs/differences-from-revive.md)

To release, set the version in `Cargo.toml` and push a tag such as `v0.1.0`.
