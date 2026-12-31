# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Drizzle-RS is a type-safe SQL ORM/query builder for Rust inspired by Drizzle ORM. It uses procedural macros to generate type-safe schema definitions and query builders at compile time.

## Build Commands

```bash
# Build
cargo build --all-features

# Test SQLite
cargo test --features "rusqlite,uuid"

# Test PostgreSQL (requires Docker)
just test::pg             # starts container automatically, runs tests
just test::pg-matrix      # full PostgreSQL feature matrix

# Test MySQL (requires Docker)
just test::mysql-matrix   # both drivers

# Test with libsql (requires single-threaded execution)
cargo test --features "rusqlite,libsql,uuid" -- --test-threads=1

# Lint (requires nightly)
cargo +nightly fmt --all -- --check
cargo clippy --all-features -- -D warnings

# Generate docs
cargo doc --all-features --no-deps

# Run benchmarks
cargo bench --features "rusqlite,uuid"
```

## Project Architecture

### Workspace Crates

- **drizzle** (root) - Main library with driver implementations in `src/builder/` and re-exports
- **drizzle-core** - SQL generation engine, type-safe expression system (`expr/`), no_std compatible
- **drizzle-macros** - Procedural macros. Attributes: `#[SQLiteTable]`, `#[SQLiteView]`, `#[SQLiteIndex]` and the same for `Postgres` and `MySQL`, plus `#[PostgresPolicy]`. Derives: `SQLiteSchema`, `SQLiteEnum`, `SQLiteFromRow` and the same for `Postgres` and `MySQL`
- **drizzle-sqlite** - SQLite query builder implementation
- **drizzle-postgres** - PostgreSQL query builder implementation
- **drizzle-mysql** - MySQL query builder implementation
- **drizzle-migrations** - Snapshots, diffs, SQL generation, introspection, and `src/attributes/`, the parser of the schema attributes that the macros and the CLI share
- **drizzle-seed** - Deterministic test data
- **drizzle-types** - SQL type markers (`Int`, `Text`, `Bool`, etc.)
- **drizzle-cli** - CLI tool (`drizzle` binary) for migrations

### Key Architectural Patterns

Crate `drizzle-x` is in folder `x/`, except `drizzle-macros`, which is in `procmacros/`.

**Type-Safe Expressions** (`core/src/expr/`): The `Expr<'a, V>` trait enforces compile-time type checking with associated types for `SQLType`, `Nullable` (NonNull/Null), and `Aggregate` (Scalar/Agg).

**Sealed Trait Pattern**: Internal traits use `private::Sealed` to prevent external implementations.

**Feature-Gated Drivers**: Each database driver is optional:
- SQLite: `rusqlite` (sync), `libsql` (async), `turso` (async), and on `wasm32` `d1` (async) and `durable` (sync)
- PostgreSQL: `postgres-sync`, `tokio-postgres`, `aws-data-api` (async), and on `wasm32` `hyperdrive` (async)
- MySQL: `mysql-sync`, `mysql-async`

**Macro Code Generation**: Procedural macros generate column accessors, Select/Insert/Update models, and schema metadata. Common code is in `procmacros/src/common/`.

### Test Organization

- `tests/sqlite/` - SQLite integration tests
- `tests/postgres/` - PostgreSQL integration tests
- `tests/mysql/` - MySQL integration tests
- `tests/common/` - tests that several dialects or drivers share
- `tests/ui/` - Compile-time type safety, run by `tests/compile_fail.rs` with `trybuild`

## Configuration

- MSRV: Rust 1.98
- Edition: 2024
- Resolver: v3

## PostgreSQL Testing

PostgreSQL tests require a running container. The `docker-compose.yml` provides PostgreSQL 18-Alpine with database `drizzle_test` and credentials `postgres:postgres`.

```bash
just pg-up      # start container
just pg-down    # stop container
just pg-shell   # connect with psql
```

## Releases & Versioning (pre-1.0)

While the project is pre-1.0, **every release is a patch bump** (`0.x.y → 0.x.(y+1)`) unless a commit declares a breaking change. The trend is intentional — pinning to a `0.x.y` version means "I accept anything up to the latest `0.x` release", and we want that contract to hold for the whole minor series.

The release tooling enforces this:

- `release-plz.toml` sets `features_always_increment_minor = false`. In 0.x, `feat:` commits are treated as patch-level changes (release-plz only starts incrementing the minor on `feat:` once the workspace hits `1.x`).
- `semver_check = false` so `cargo-semver-checks` doesn't escalate the bump when it spots an API change. The developer decides when to roll the second number, not the tool.

### Commit type → bump effect

| Commit type | Bump | Use for |
|---|---|---|
| `fix:` | patch | bug fixes |
| `refactor:` | patch | internal restructuring, no public-API surface change |
| `chore:` | patch | repo housekeeping, deps, tooling |
| `docs:` | patch | documentation only |
| `perf:` | patch | performance only |
| `test:` | patch | test-only |
| `feat:` | **patch** (pre-1.0 policy) | new public API — tagged for changelog but doesn't escalate the version |
| `feat!:` / `BREAKING CHANGE:` footer | **minor** (in 0.x: `0.x.y → 0.(x+1).0`) | intentional breaking API change |

### When to roll the second number

Until we hit 1.0, stay on the current minor series and mark a commit breaking (`feat!:`, `fix!:` or a `BREAKING CHANGE:` footer) only when it genuinely breaks callers; that declares the next minor. When ready for 1.0:

- Flip `features_always_increment_minor` to `true` in `release-plz.toml` so `feat:` starts incrementing minor again.
- Re-enable `semver_check = true` so accidental API breaks get caught.
- Bump `[workspace.package].version` to `1.0.0-rc.1` (or whatever prep version) and let release-plz take it from there.

### Internal crates are pinned exactly — keep it that way

Every intra-workspace dependency in `[workspace.dependencies]` uses an exact requirement (`version = "=0.x.y"`), and release-plz rewrites these in lockstep on each release (its requirement updater preserves the `=` operator). **Never loosen these to a caret requirement like `"0.x"`.**

Why: the workspace crates release as one atomic unit — `feat:` commits ship in patch releases (see the table above), driver major bumps land inside a minor series, and `drizzle-macros` output must match the runtime crates exactly. A caret requirement published to crates.io asserts that any mix within a minor series is compatible, which is false. That assertion is how drizzle 0.1.15 shipped resolvable against drizzle-core/sqlite/macros 0.1.9, putting turso 0.6.1 and 0.7.2 in the same tree with colliding types (stale lockfiles and pins satisfy `^0.1` without pulling internals forward). Exact pins make a torn graph unrepresentable, and the "Verify published resolution" step in `publish.yml` fails the release if crates.io ever resolves the umbrella against mismatched internals.

### Manual override

If release-plz proposes a wrong version on a release PR, edit the workspace version in the PR before merging. release-plz publishes whatever's in `Cargo.toml` after the merge.

### CI must pass before publish

`publish.yml` runs a `gh pr checks` verification before invoking release-plz. If the release PR's head commit doesn't have all-green CI, the publish step refuses and the run fails. This protects against:

- Force-merged PRs that bypass branch protection
- PRs merged with skipped/stale CI runs
- PRs where CI was queued but never completed

For belt-and-suspenders, enable **branch protection** on `main`:

- Repo → Settings → Branches → Branch protection rules
- Add a rule for `main`
- Require status checks to pass before merging
- Required: `Lint`, `Documentation`, `MSRV Check`, at least one `test::sqlite` job, at least one `test::pg` job
- (Optional) Require pull request reviews

This gives you two layers of defense — the branch can't merge a red PR, and even if someone bypasses that, `publish.yml` re-verifies before pushing crates to crates.io.

> [!IMPORTANT]
> CI does *not* skip release PRs. `ci.yml` has no `push` trigger and no skip logic, so every run gets the full lint/build/test/docs matrix. Release PRs are opened with `GITHUB_TOKEN`, which doesn't start normal `pull_request` runs, so `update.yml` dispatches `ci.yml` and `criterion.yml` on the release branch. `ci.yml` runs on `main` only when someone dispatches it there by hand, so its rust-cache steps (`save-if: main`) almost never save, and jobs build from scratch.

## Git: Splitting Commits by Intent

When a single working tree has changes spanning multiple features, use `git apply --cached` to stage individual hunks non-interactively (no `-i` / `-p` needed).

### Workflow

```bash
# 1. Unstage everything to start clean
git restore --staged .

# 2. For files that belong entirely to one commit, just git add them
git add path/to/new_file.rs path/to/single_intent_change.rs

# 3. For shared files (changes from multiple features in one file),
#    write a patch with only the hunks you want staged:
cat > ./tmp/feature_a.patch << 'PATCH'
diff --git a/shared/file.rs b/shared/file.rs
--- a/shared/file.rs
+++ b/shared/file.rs
@@ -10,6 +10,7 @@ existing context line
 more context
 another context line
+pub mod feature_a;
 trailing context
 more trailing context

PATCH

# 4. Stage just those hunks (--cached = index only, working tree untouched)
git apply --cached ./tmp/feature_a.patch

# 5. Commit, then repeat for the next intent
git commit -m "feat(a): description"
```

### Tips

- **Get the full diff first** for reference: `git diff path/to/shared_file.rs > ./tmp/full.patch`
- **Context lines matter** — include 3 lines of surrounding context so git can locate the hunk
- **Trailing newline required** — patches must end with a blank line after the last hunk
- **Line numbers are fuzzy** — git uses context matching, so `@@` line numbers don't need to be exact
- **New files** can't use `apply --cached` — just `git add` them directly
- **Verify before committing**: `git diff --cached --stat` to confirm only intended files/hunks are staged
