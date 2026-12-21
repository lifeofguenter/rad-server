# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

reoxide Ad Server is an ad server with the features and business logic of
[Revive Adserver](https://github.com/revive-adserver/revive-adserver), written in Rust with an
embedded React/TypeScript admin, backed by Postgres, Redis and S3. It ships as one binary.

Parity means the same features and the same delivery decisions, not the same code:

- Revive's PHP source is the reference for delivery, priority and statistics rules. Read it before
  changing one of those rules, and note the Revive function a rule comes from next to the code.
- URLs, database schema, tag formats and cookies do not have to match Revive. Do not simulate PHP,
  PEAR or its plugin system.
- What Revive ships as plugins (delivery limitations, banner types, invocation tags, reports,
  GeoIP2, video ads) is part of the core here. Video supports VAST 3.0.
- Out of scope: XML-RPC and other third-party APIs, languages other than English, importing a
  Revive database.
- The admin keeps Revive's information architecture, with a look of its own (`DESIGN.md`). The product
  is called "reoxide Ad Server". The name "Revive Adserver" and its logo must not appear in it.

Licensed GPL-3.0; Revive is GPL-2.0-or-later, which permits this.

## Constraints

- Postgres only. Database access goes through the ORM; no handwritten SQL outside migrations,
  except where the query builder cannot express something, with a comment saying why.
- The frontend lives at the repository root (`index.html`, `src/`, `package.json`). Rust code
  therefore lives in workspace crates under `crates/`, never in a root `src/`.
- Priorities, in order: correct delivery and accounting, security, performance. Anything that
  decides which ad is served or how it is counted needs tests.

## Commands

Run `npm ci` before cargo: the server's build reads uap-core's rules for browsers and systems from
`node_modules`. Tests start Postgres, Redis and S3 storage in Docker by themselves, and Mailpit with SpamAssassin for
`crates/server/tests/emails.rs`, which checks every kind of email.

```sh
cargo test --workspace                                   # also writes src/api/types
cargo test -p reoxide-server --test delivery a_click_leads   # one test
cargo clippy --workspace --all-targets && cargo fmt --check

npm run build                                            # types, then crates/webui/dist
npm run lint
npm test -- src/lib/tree.test.ts                         # one file
npm run test:browser -- e2e/delivery.spec.ts             # needs npm run build and cargo build

npm test -- --coverage
cargo llvm-cov --workspace                               # 0.8.6 or newer, older ones miss tests
cargo +nightly llvm-cov --workspace --branch             # branches too, as CI does (see COVERAGE_TOOLCHAIN)
```

For development run `cargo run -- serve` (setup: `README.md`, options: `docs/configuration.md`) and
`npm run dev`, which passes `/api` on to it. A debug build reads `crates/webui/dist` from disk, a
release build embeds it.

`compose.yaml` runs everything locally from the `Dockerfile`, with a sample page
(`crates/server/src/sample.rs`). `.github/workflows/ci.yml` runs the same tests for `main`, pull requests
and tags. It compiles the server once: the browser tests, the image and a release all use that file, so
never compile it again in another job. A tag such as `v0.1.0` is also released, with the version of the tag (`REOXIDE_VERSION`); `Cargo.toml` keeps `0.0.0`.

## Architecture

- `crates/core` decides: ad selection, capping, delivery rules, priorities, HTML and VAST output. It
  does no I/O, so every rule can be tested by itself. `tests/` simulates whole days of delivery.
- `crates/server/src/delivery` answers tags. It never reads the database: `catalog.rs` keeps ads, zones
  and settings in memory and reloads them within a second of a change.
- `crates/server/src/counter.rs` counts exactly once: an answer waits until its events are in Redis,
  and once a minute these move to Postgres together with the id of their batch.
- `crates/server/src/maintenance` runs once per operation interval (an hour by default): completes
  statistics, assigns conversions, starts and stops campaigns, and sets priorities.
- `crates/server/src/admin` is the API under `/api`. `Actor` is the user and the account they work as;
  every query is limited to what that account may see.
- `crates/server/assets` has the scripts that run on other people's websites. They are plain ES5
  without dependencies, and tested in three browsers by `e2e/delivery.spec.ts`.
- `src/` is the admin. `src/lib/api.ts` loads (`useApi`) and changes (`useChange`) everything, and
  `src/api/types` is generated from the Rust structs by `cargo test`: commit it, never edit it.

Sessions and login attempts are in Redis. Uploaded files are only in S3 (`crates/server/src/storage.rs`),
never in Postgres, and browsers load them from the CDN in front of it (`FILES_URL`). What is behind an
address never changes: a new file gets a new name.
