# Benchmark Runner Audit

What runs where, what each target is, and what keeps the comparison fair. The
contract itself, including the CI topology, is in
[`benchmark-spec/runner.v1.md`](benchmark-spec/runner.v1.md).

Last updated: 2026-12-24.

## Execution Surfaces

| Surface | Where | Publishes to the dashboard |
| --- | --- | --- |
| Paced latency, embedded engines | `runners.yml` `paced-linux-embedded`, `paced-desktop-embedded` | Yes |
| Paced latency, libSQL and SpacetimeDB | `runners.yml` `paced-linux-isolated` | Yes |
| Paced latency, PostgreSQL | `runners.yml` `paced-linux-postgres`, `paced-desktop-postgres` | Yes |
| Saturation, every family on one machine per OS | `runners.yml` `linux-all`, `desktop-all` | Yes |
| Criterion microbenches | `criterion.yml`, `benches/` | No, GitHub Actions artifacts only |
| Dashboard | `bench/dashboard`, a Cloudflare Worker reading R2 | Renders published artifacts |

Only publish-class runs upload: a release, or a manual run on `main` or a version
tag with `publish_to_r2` set.

Every family step calls the composite action
`.github/actions/bench-runner-run`, which owns baseline restore, the release
prebuild, the run, artifact validation, upload, and baseline save.

## Coverage

| Target family | Contract target file | Targets |
| --- | --- | --- |
| SQLite/rusqlite | `bench/spec/targets.sqlite.v1.json` | `drizzle-rs-sqlite`, `drizzle-rs-sqlite-query`, `rusqlite-sqlite-prepared`, `rusqlite-sqlite-unprepared` |
| TS SQLite comparators | `bench/spec/targets.sqlite-ts.v1.json` | `bun-sqlite`, `drizzle-orm-sqlite` |
| Drizzle-RS/Turso SQLite | `bench/spec/targets.turso.v1.json` | `drizzle-rs-turso`, `turso-sqlite-prepared`, `turso-sqlite-unprepared`, `toasty-turso` |
| Drizzle-RS/libSQL SQLite | `bench/spec/targets.libsql.v1.json` | `drizzle-rs-libsql`, `libsql-sqlite-prepared`, `libsql-sqlite-unprepared` |
| Drizzle-RS PostgreSQL + driver baselines | `bench/spec/targets.postgres.v1.json` | `drizzle-rs-pg`, `drizzle-rs-pg-query`, `drizzle-rs-pg-sync`, `tokio-postgres-prepared`, `tokio-postgres-unprepared` |
| Rust PostgreSQL ORMs | `bench/spec/targets.postgres-rust-orms.v1.json` | `sqlx-pg`, `diesel-pg`, `seaorm-pg`, `toasty-pg` |
| TS PostgreSQL comparators | `bench/spec/targets.postgres-ts.v1.json` | `bun-sql-pg`, `drizzle-ts-pg`, `prisma-pg` |
| SpacetimeDB | `bench/spec/targets.spacetimedb.v1.json` | `spacetime-pgwire-rs`, `spacetime-sdk-rs`, `spacetime-module-rs` |

MySQL has no target yet.

libSQL is Linux-only in CI, because it has crashed the benchmark process on
Windows and macOS. It is behind the `libsql` cargo feature, and a runner built
with that feature must not measure the rusqlite family: both libraries define
the `sqlite3_*` symbols and the linker keeps libSQL's.

The versions a spec publishes are checked against the lock files, and against
the Bun version `runners.yml` installs, by a unit test in
`bench/runner/src/fairness.rs`. drizzle-rs targets declare `"workspace"`, which
the runner replaces with its own version.

## Same Data

Every target serves the same Northwind schema, filled by `drizzle_seed` from the
workload's seed. `parity` compares each target's responses on every route,
including the `/search*` routes that load runs skip, before anything is timed.

- **PostgreSQL.** External targets call `bench-runner seed-postgres` before they
  print `LISTENING`, so setup is outside the measured load. The first setup for a
  seed keeps a copy of the finished tables in a private `bench_seed_*` schema, and
  later resets replay from it.
- **SQLite and Turso.** Each server gets a fresh file in its own temp directory.
  Built-in targets seed it in process. The Bun targets call
  `bench-runner seed-sqlite` and toasty-turso calls `bench-runner seed-turso`, so
  the file is built by the same code.

## Same Conditions

- **Workers.** One server worker thread for every target. Blocking drivers
  (rusqlite, postgres, Diesel) run queries on Tokio's blocking threads.
- **Pool.** 8 connections for PostgreSQL, rusqlite and libSQL, 4 for Turso and
  SpacetimeDB, 1 for the Bun SQLite targets, whose API is synchronous.
- **One connection per request.** A route that runs two queries holds one
  connection for both. SeaORM cannot do that outside a transaction and checks out
  twice; its spec says so.
- **Prepared statements.** Each spec declares whether statements are reused.
  Raw-driver baselines come in both forms.
- **Connection settings** are declared per family in `fair.tuning`, and a run
  fails when two targets of a family disagree.
- **Builds.** Everything is a release build made before the load starts. Running
  the runner itself through `cargo run` without `--release` serves the built-in
  targets from a debug binary, and those numbers mean nothing.

SpacetimeDB runs three targets against the same Northwind contract and module (`bench/targets/spacetime-module`):

- `spacetime-pgwire-rs` sends SQL over PGWire from a `bench-runner serve` client pool (pool 4); shapes PGWire cannot express are finished in the client process.
- `spacetime-sdk-rs` subscribes to every table and answers from the SDK's client-side cache (`data_access: "in-process-cache"`, exempt from the pool/worker equality check because it does no per-request database work).
- `spacetime-module-rs` is SpacetimeDB's own design point: every route's lookups, joins, aggregates and JSON serialization run inside the database as one `route_*` procedure (`bench/targets/spacetime-module/src/routes.rs`). The HTTP process (`spacetime-native-rs --module-procedures`) only forwards each request as one `POST /v1/database/<db>/call/<procedure>` and copies the returned body. It declares `data_access: "in-database"`, which is *not* exempt: it does real database work per request, so it must match the family's `fair.workers`/`fair.pool` (it caps in-flight calls at `pool.max` = 4, like the PGWire pool). Its per-request cost includes an HTTP/1.1 call with bearer-token auth to the database and a procedure-scoped transaction (2.8 procedures only expose `with_tx`, a mutable transaction).

## Hosting Notes

Benchmarks currently run in GitHub Actions, not Cloudflare Workers. Cloudflare is used for R2 artifact storage and dashboard/API hosting. There is no AWS benchmark runner workflow today; AWS appears only as optional library support in the main crate feature set.

If dedicated hardware is needed for publish-grade numbers, add a self-hosted GitHub runner label or a separate dispatch workflow. Keep artifact output identical and continue publishing immutable run directories plus `index.json` to R2.
