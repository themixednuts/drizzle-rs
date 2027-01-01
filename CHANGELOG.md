# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.2](https://github.com/themixednuts/drizzle-rs/compare/v0.6.1...v0.6.2) - 2027-01-01

### Added

- *(core)* write SQLite's named placeholders by name where the driver can

### Fixed

- *(postgres)* compile the AWS Data API driver without a date crate
- *(core)* write SQLite's named placeholders as positions

### Performance

- *(libsql)* reuse compiled statements in transactions and prepared statements

## [0.6.1](https://github.com/themixednuts/drizzle-rs/compare/v0.6.0...v0.6.1) - 2026-12-31

### Fixed

- *(cli)* link with rusqlite and libsql together

## [0.6.0](https://github.com/themixednuts/drizzle-rs/compare/v0.5.0...v0.6.0) - 2026-12-31

### Added

- [**breaking**] push renames, and RETURNING of one table
- [**breaking**] index column options, interval columns and exact round trips
- [**breaking**] close the gaps in the builders, schema macros and migrations
- [**breaking**] check aggregates and window functions in every clause
- [**breaking**] share the query builders across dialects and check more of a query at compile time
- *(d1,durable)* [**breaking**] check row types and read rows by position
- *(rows)* [**breaking**] decode outer-joined columns as Option in .rows()
- *(select)* [**breaking**] check every grouped selection against GROUP BY
- *(mysql)* add typed session variables with db.variable
- *(postgres)* add typed settings with db.setting and tx.setting
- *(sqlite)* run PRAGMAs with db.pragma and typed results

### Changed

- [**breaking**] spell LibSQL like the other names, and keep command names
- [**breaking**] spell SQL, SQLite, MySQL and PostgreSQL alike in every name
- [**breaking**] fewer traits, and tuples of more than 32 columns
- *(macros)* [**breaking**] share one attribute parser and one table model
- *(drivers)* [**breaking**] write execute, all, rows and get once per driver
- *(macros)* [**breaking**] generate models, indexes, constraints and views in one place
- *(postgres)* [**breaking**] share the catalog queries between drivers and the CLI
- [**breaking**] replace the Owned* types with 'static ones
- *(macros)* generate SQLite row decoding in one place
- [**breaking**] check prepared statements and share one type between drivers
- *(builder)* share clause forwarding and the constructor macros
- *(types)* list the reflexive SQL coercions once
- *(query)* share one relational query builder between drivers
- [**breaking**] remove public functions nothing uses
- *(core)* list the column-count feature tiers once per crate
- *(macros)* generate PostgreSQL and MySQL table aliases in one place
- *(macros)* remove dead code and the blanket allow that hid it
- *(postgres)* decode postgres and tokio-postgres rows with one impl
- *(migrations)* [**breaking**] remove the unused snapshot serializers
- *(cli)* match the chosen type once in `new`
- *(cli)* resolve the database backend in one place

### Documentation

- say what a reader needs in comments, guides and CLI help
- *(bench)* correct the target counts in the runner time budgets
- *(bench)* describe the benchmark as it runs today
- note that rusqlite and libsql share one SQLite in a binary
- show the current version in install snippets
- describe connection settings and pin their compile errors

### Fixed

- [**breaking**] check subqueries, UNION and INSERT ... SELECT for NULL and GROUP BY
- *(postgres)* lock the rows of a query with a join
- *(core)* [**breaking**] close the gaps in the aggregate and window checks
- *(postgres)* [**breaking**] give `sum` and `avg` the types PostgreSQL returns
- *(sql)* [**breaking**] list CTE columns and insert defaults next to other clauses
- *(bench)* make the criterion pairs measure the same thing
- *(bench)* publish the versions and settings the targets really have
- *(bench)* keep the CI jobs' conditions equal across families
- *(bench)* run the TypeScript targets the way their libraries intend
- *(bench)* make the dashboard say what the runner measures
- enable `std` with every native driver
- [**breaking**] check rows() in transactions like every other query
- *(core)* [**breaking**] reject aggregates selected next to ungrouped columns
- *(sqlite)* [**breaking**] store time::Time as CURRENT_TIME writes it
- *(postgres)* build postgres-sync without the query feature
- *(sqlite)* [**breaking**] store dates as CURRENT_TIMESTAMP writes them
- *(sqlite)* keep triggers when a table is rebuilt
- *(postgres)* declare an introspected unique once
- *(postgres)* keep BYTEA, BOX and PATH built in
- *(postgres)* keep parameter types beside a NULL, enum or array
- *(sqlite)* bind a Uuid as text beside a TEXT column
- *(core)* parenthesize conditions used as comparison operands
- *(core)* reject floats too large to name one integer
- *(mysql)* keep indexes when introspecting
- *(types)* build the SQLite DDL without std

### Performance

- [**breaking**] write table and column names at compile time
- [**breaking**] build statements in place and cache rusqlite's

## [0.5.0](https://github.com/themixednuts/drizzle-rs/compare/v0.4.3...v0.5.0) - 2026-12-03

### Added

- *(migrations)* [**breaking**] write drizzle-kit format 10 PostgreSQL snapshots
- *(postgres)* [**breaking**] run postgres-sync queries through &self, like tokio-postgres
- select scalar subqueries such as count() as columns
- *(postgres)* declare timestamp and time precision with TIMESTAMP(p), TIMESTAMPTZ(p) and TIME(p)
- *(postgres)* support `Vec<Option<T>>` array columns
- *(core)* make the substr length optional
- add count(source) to database and transaction handles
- *(sqlite)* add row_id() for the rowid of a row
- *(seed)* bind PostgreSQL dates and times as jiff values
- *(cli)* write jiff date and time types on PostgreSQL pull, import and new
- *(postgres)* add bulk_insert to the tokio-postgres and postgres-sync drivers
- *(postgres)* add pooler mode for transaction-mode poolers
- *(migrations)* read drizzle-kit format 9 and 10 PostgreSQL snapshots
- *(cli)* import drizzle-kit format 10 PostgreSQL migration folders

### Fixed

- *(postgres)* read and write PostgreSQL date and time text outside years 1-9999
- *(sqlite)* decode integers stored as TEXT or REAL in selected columns
- send zero and negative LIMIT/OFFSET to the database instead of panicking
- *(migrations)* allow a MySQL foreign key to a table outside the schema
- *(migrations)* compare PostgreSQL defaults without their inner casts
- *(migrations)* skip dropping a PostgreSQL check its dropped column took
- *(migrations)* drop a PostgreSQL identity before altering the column
- *(postgres)* run Data API CONCURRENTLY migrations after their transaction commits
- *(migrations)* find CONCURRENTLY indexes behind comments and in shared chunks
- *(migrations)* keep timestamp and time precision on PostgreSQL pull
- *(migrations)* leave pulled defaults whose operators read differently in Rust to the user
- *(migrations)* flag PostgreSQL defaults whose casts carry meaning
- *(migrations)* read jiff date and time fields like the macros do
- *(cli)* stop push re-creating the sequences of PostgreSQL serial columns

## [0.4.3](https://github.com/themixednuts/drizzle-rs/compare/v0.4.2...v0.4.3) - 2026-10-23

### Fixed

- *(macros)* evaluate field cfgs before a table or view macro reads them
- *(migrations)* read cfg_attr-gated derives and attributes per dialect

## [0.4.2](https://github.com/themixednuts/drizzle-rs/compare/v0.4.1...v0.4.2) - 2026-10-23

### Fixed

- write an enum column's default as the value the column stores
- *(migrations)* give text- and integer-stored Postgres enums their column types

## [0.4.1](https://github.com/themixednuts/drizzle-rs/compare/v0.4.0...v0.4.1) - 2026-10-23

### Added

- classify database errors the same way on every driver
- get returns the row itself when a query always returns one
- get returns Result<Option<T>>
- *(cli)* generate --fix-conflicts deletes conflicting migrations
- *(seed)* generate statements lazily, one table at a time
- *(sqlite)* name foreign keys and primary keys, and keep their names on pull
- *(postgres)* share a transaction snapshot between connections
- *(query)* use a relation as a correlated subquery
- *(postgres)* store enums with discriminants as integers, sized by repr
- *(macros)* one enum across dialects, and TEXT-stored Postgres enums

### Changed

- *(postgres)* name the snapshot export tx.snapshot()
- *(macros)* probe nullable custom columns with AnyNullProbe

### Documentation

- describe the release policy without naming a version
- *(readme)* map text({ enum }) to #[postgres_enum(text)] on PostgreSQL
- *(core)* fix an unresolved link to r#where
- *(postgres)* give the doc-test Row stand-in a len()
- *(seed)* link the Rng re-export from the generator docs

### Fixed

- *(seed)* keep one SeedRows per table under a parameter limit
- every driver attaches the failed statement to its error
- *(query)* give a relation nested in its own where its own alias
- *(core)* get after a set operation and ORDER BY returns Option
- *(core)* classify remote libsql and turso conflicts; ignore row values in messages
- raw execute returns DrizzleError with its SQL on every driver
- *(sqlite)* finish get returning Option on D1 and Durable Objects
- report a get with no row as NotFound on every driver
- *(seed)* pick each foreign key's parent independently
- *(migrations)* reconcile drizzle-kit rc.5 fixes
- *(postgres)* decode bytea columns in relational queries
- *(core)* a None condition filters nothing
- show Postgres server messages and keep parameter values out of errors
- *(postgres)* [u8; N] is bytes; the column's declared type decides
- AWS Data API codecs, u64 round trips and Postgres [u8; N] columns
- *(postgres)* get_column reports undecodable values instead of NULL
- *(macros)* FromRow decodes the right column, raw names and custom types
- *(macros)* decode table and view selects without panics or silent NULLs
- treat a joined model as absent only when all its columns are NULL
- re-export AnyNullProbe through the drizzle umbrella
- *(macros)* probe LEFT JOIN misses with a type-agnostic NULL check
- *(macros)* decode non-NULL values of nullable Postgres custom columns
- *(core)* keep bound values out of QueryContext's Debug output
- *(sqlite)* decode u64/usize through a generic helper
- *(core)* move AnyNullProbe into drizzle-core next to NullProbeRow
- *(macros)* allow has_integer_repr to be unused without sqlite
- *(postgres)* send AWS Data API arrays as array literals
- *(migrations)* find an identity's sequence by OID when introspecting
- *(migrations)* read SQLite fk_name and primary_key(name) in the CLI parser
- *(cli)* --fix-conflicts keeps shared history and deletes only on success
- *(cli)* ask before push only when it loses data

### Other

- Merge remote-tracking branch 'origin/main' into claude/vigilant-archimedes-crmu30

### Performance

- *(query)* build a relation subquery's junction alias only for a junction
- decode bytea in place and write array literals without temporaries

## [0.4.0](https://github.com/themixednuts/drizzle-rs/compare/v0.3.1...v0.4.0) - 2026-10-09

### Added

- [**breaking**] require a WHERE on every UPDATE and DELETE
- *(migrations)* [**breaking**] never guess whether a change is a rename
- *(macros)* [**breaking**] name relations so schemas need no annotations

### Fixed

- build the push data-loss check under hyperdrive
- *(core)* say why a bare join has no foreign key to use
- *(mysql)* create tables that reference each other
- *(macros)* let two tables have foreign keys to each other
- *(schema)* create tables that reference each other
- *(push)* stop before dropping a table or column that holds rows
- *(postgres)* give foreign keys that share a first column distinct names
- *(query)* reject meaningless relation options and fix PostgreSQL edge cases
- *(macros)* catch schema and DDL mistakes at compile time
- *(core)* explain common query mistakes instead of naming internal traits
- *(macros)* update index and schema tests for NAME_SCOPE and the differ
- *(postgres)* keep a custom column's built-in SQL type as written
- *(postgres)* never create or drop an existing view

## [0.3.1](https://github.com/themixednuts/drizzle-rs/compare/v0.3.0...v0.3.1) - 2026-10-08

### Fixed

- *(macros)* let relation name a link table's many-to-many accessors
- *(macros)* detect many-to-many junctions only on link tables

## [0.3.0](https://github.com/themixednuts/drizzle-rs/compare/v0.2.1...v0.3.0) - 2026-10-02

### Added

- *(cli)* ask about PostgreSQL constraint renames like drizzle-kit
- *(cli)* add drizzle import
- *(macros)* name foreign keys and primary keys
- *(postgres)* introspect only the schemas named
- *(cli)* add `drizzle seed`
- *(seed)* seed from snapshots and live databases; write seeds as SQL
- *(seed)* runtime schema builder and name-based settings
- *(seed)* generators module, plain row output, SeedValue conversions
- *(core)* record enum variants in column metadata
- reject out-of-scope columns and non-Option outer-join decodes at compile time
- *(migrations)* list rename-or-create questions and allow turning off rename inference
- *(seed)* [**breaking**] infer titles, URLs, usernames and slugs; seed reserved email domains
- *(cli)* ask about ambiguous renames in generate and push like drizzle-kit

### Changed

- *(cli)* share schema codegen, summary, and the init template

### Documentation

- port drizzle-orm projects with drizzle import
- document rename prompts and hints for the CLI
- document migration transaction scope and branch merges
- *(core)* attach two doc comments to their items
- finish doc-comment audit across the remaining crates
- audit and rewrite doc comments (partial)
- wip doc-comment audit checkpoint
- write PostgreSQL enum types quoted, as the derive now creates them

### Fixed

- *(migrations)* keep implicit PostgreSQL constraint names like drizzle-kit
- *(macros)* quote and qualify PostgreSQL enum types and FK targets
- *(mysql)* run migration SQL over the text protocol
- *(postgres)* run migration chunks whole and report server errors
- *(postgres)* lock before tracking setup and upgrade it atomically
- *(migrations)* count drizzle-orm-upgraded tracking rows as applied
- *(macros)* name MySQL CREATE TABLE constraints like the snapshot
- *(macros)* keep derived MySQL foreign-key names within 64 characters
- *(migrations)* parenthesize MySQL expression-only and function defaults
- *(migrations)* read SQLite CHECK constraints, collations and constraint names on introspection
- *(seed)* leave defaulted columns out of SQLite INSERTs
- *(sqlite)* build without std; check every no_std crate in CI
- *(seed)* drop rows that repeat a composite key
- *(seed)* generate values each column can hold, on every dialect
- *(core)* keep outer-join decode candidates out of unrelated errors
- *(macros)* keep derived names on unnamed MySQL composite foreign keys
- *(migrations)* generate schemas that keep what a snapshot says
- *(types)* do not quote role keywords in PostgreSQL policies
- *(migrations)* never create or drop the PostgreSQL public schema
- *(sqlite)* keep NOT NULL on primary keys that don't alias the rowid
- *(sqlite)* round-trip chrono and time durations through text
- *(migrations)* diff drizzle-kit snapshots without spurious changes
- *(migrations)* read MySQL snapshots written by drizzle-kit
- *(migrations)* write hinted PostgreSQL renames like drizzle-kit
- *(cli)* compare PostgreSQL expressions the way push does
- *(migrations)* recreate PostgreSQL enums before new tables and columns use them
- *(migrations)* warn when a column default uses an enum value added in the same migration
- *(migrations)* treat declared PostgreSQL enums as enums in the schema parser
- *(migrations)* keep default-named PostgreSQL constraints across renames
- *(migrations)* make PostgreSQL push of an unchanged schema a no-op
- *(migrations)* order PostgreSQL statements by dependency and fix column alters
- *(migrations)* diff against every branch after a git merge
- *(cli)* name `drizzle up` folders the way drizzle-kit does
- *(migrations)* split breakpoint files only on markers
- *(migrations)* match legacy tracking rows at second precision
- *(migrations)* treat introspected ENFORCED checks as the default
- *(migrations)* compare MySQL catalog definitions by meaning during push
- *(migrations)* keep rename-related column steps out of MySQL key batches
- *(migrations)* reconcile MySQL character sets and convert inheriting columns
- *(migrations)* handle the indexes InnoDB creates for foreign keys
- *(migrations)* apply MySQL AUTO_INCREMENT key changes in one ALTER TABLE
- *(migrations)* order MySQL column drops and adds by generated dependencies
- *(migrations)* declare MySQL AUTO_INCREMENT secondary keys in CREATE TABLE
- *(migrations)* accurate MySQL warning for new NOT NULL columns
- *(migrations)* manage MySQL column UNIQUE as index steps
- *(migrations)* normalize introspected MySQL defaults and expressions
- *(migrations)* stop rewriting current MySQL definitions on column renames
- *(migrations)* render parsed numeric defaults as decimal SQL
- *(migrations)* write every SQLite change the snapshot records
- *(migrations)* keep the SQLite AUTOINCREMENT counter across a rebuild
- *(migrations)* rebuild SQLite tables for columns ADD COLUMN cannot add
- *(migrations)* SQLite view rename without IF EXISTS; escape backticks; keep FK actions
- *(migrations)* compare SQLite defaults by what the column stores
- *(migrations)* SQLite renames, views and drops that broke migrations
- *(types)* treat drizzle-kit's parenthesized MySQL defaults as their bare form
- *(seed)* bind PostgreSQL integers at the column's width

### Other

- AggOr/NullOr/NullAnd become GATs on AggregateKind/Nullability; drop AggToStatus, NamedExt, HasPrimaryKey, SQLPrimaryKey, MySQLIndexMetadata; one RelationalPreparedDriver
- DialectSupports<Feature> replaces 14 *Support traits; Count/Float/Random/Sign/CharLength/DomainMath policies fold into DialectTypes
- EXISTS takes only a SELECT query
- typed pg array/json/ilike/regex operands; set operands, subqueries and derived tables reject DML; Compound/Source clauses replace Completed/SetOperation
- one ClauseAllowed<Clause> trait replaces per-clause state traits; Decoded GAT replaces WidenNullable; drop JoinKind/ReadsWithin
- strict checks on rows() and scope/aggregate checks for d1, durable, aws data api
- statement scope checks for update/delete/insert/returning and relational where
- clause scope UI tests, deterministic table lookup diagnostics
- track expression sources and check clause scope
- alias-tagged columns, bound-free scope markers
- dialect order terms, set operands, derived scope
- Merge remote-tracking branch 'origin/main' into claude/blissful-edison-fulq4x

## [0.2.1](https://github.com/themixednuts/drizzle-rs/compare/v0.2.0...v0.2.1) - 2026-09-24

### Fixed

- *(sqlite)* read back chrono date-times stored with a space

## [0.2.0](https://github.com/themixednuts/drizzle-rs/compare/v0.1.16...v0.2.0) - 2026-09-23

### Breaking changes

Upgrading from 0.1.x: each item below is a change existing code may need. The lists after it are generated from the commits.

- *(msrv)* The minimum supported Rust version is 1.98 (was 1.95).
- *(api)* `Drizzle::new` takes only the connection and builds the schema with `Default`: `let (db, Schema { users, .. }) = Drizzle::new(conn)`. Delete the second argument. When the pattern doesn't name the schema type, put it on the call (`Drizzle::<Schema>::new(conn)`; MySQL `Drizzle::<_, Schema>::new(conn)`), and write `let (db, ()) = Drizzle::new(conn)` for no schema. `hyperdrive::connect` and `connect_raw` drop their schema argument the same way.
- *(macros)* Generated per-column types live in a module named after the table in snake case: `users::Name` (was `UsersName`), `users::AliasedName` (was `AliasedUsersName`), and the insert markers `users::NameSet` / `users::NameNotSet` (were `UsersNameSet` / `UsersNameNotSet`). Code that names these types needs the new paths; code that uses `users.name` is unchanged. In exchange, a `User` table can have a `role: UserRole` column, which used to fail with a duplicate definition. A module of your own with the table's snake-case name, next to the table (`mod users` beside `struct Users`), now collides; rename one of them.
- *(durable)* The Durable Objects driver is built from the object's `State`: `Drizzle::new(DurableStorage::new(&mut state))` instead of `Drizzle::new(state.storage().sql())`. Build it in `DurableObject::new` and keep it on the object. `Transaction::inner()` and the prepared-statement executors take `&DurableStorage` (`.sql()` gives the `SqlStorage`), and `Transaction::config()` is gone.
- *(schema)* `DEFAULT_SQL` / `default_sql` is removed on SQLite, PostgreSQL and MySQL. `default` now covers both cases: a quoted string is a SQL value (`default = "guest"`), and an unquoted SQL keyword or function call is emitted as a database expression (`default = CURRENT_TIMESTAMP`, `default = now()`, `default = strftime("%s", "now")`). Replace `default_sql = "CURRENT_TIMESTAMP"` with `default = CURRENT_TIMESTAMP`.
- *(sqlite)* The SQLite math functions (`sqrt`, `ceil`, `floor`, `trunc`, `exp`, `ln`, `log*`, `power`, `pi`) need the new `math` feature and the `MathExt` import. Stock rusqlite/libsql builds don't ship them, so they used to fail at runtime.
- *(sqlite)* `intersect_all` / `except_all` are gone from the SQLite builders. SQLite has no `INTERSECT ALL` / `EXCEPT ALL`.
- *(transactions)* The public `begin` APIs and explicit transaction guards are removed. Transactions are scoped to `db.transaction(config, |tx| ...)`, which owns commit and rollback.
- *(json)* JSON columns convert through `drizzle::core::Json<T>`, and the table macros no longer implement traits on payload types. Compare a JSON column with a wrapped value (`eq(profiles.settings, Json(value))`), and expect `Json<T>` when selecting a JSON column on its own (`.0` or `.into_inner()` gives the payload). Application crates no longer need a `serde_json` dependency.
- *(sqlite)* Select models type a nullable column that has a `default`/`default_fn` as `Option<T>` (previously `T`, which failed to decode rows holding NULL).
- *(macros)* Generated Select/PartialSelect models implement `Debug`, `Clone`, `PartialEq` and `Default` on every dialect whenever all field types do. A hand-written impl of one of these traits for a generated model now conflicts; delete it.
- *(joins)* The NATURAL join helpers (`natural_join`, `natural_left_join`, ...) take only the table. A NATURAL join matches columns by name and rejects an ON clause, so the old form always failed.
- *(values)* A setter argument that does not fit its column type (an out-of-range integer, a JSON payload that fails to serialize) panics instead of being stored as NULL.
- *(sqlite)* `Drizzle::conn_mut` is no longer `const`: it drops libsql's cached statement, which belongs to the connection the caller may replace.
- *(macros)* Column options that used to be ignored are errors: unknown `#[column]` keys (SQLite), invalid `on_delete`/`on_update` actions and non-`Table::column` references (SQLite), a second `#[column]` attribute and value-less `check`/`references`/`relation` (PostgreSQL), and `#[derive(Clone | Copy | Debug | Default)]` in a separate derive beside a schema derive.
- *(macros)* `include_migrations!` with a missing directory is a compile error instead of an empty list.
- *(cli)* A listed schema path that doesn't exist, or a pattern that matches no file, is an error (it used to be skipped, which could plan `DROP TABLE`). `migrate`, `push` and `pull` exit non-zero when they can't do their job. The `uuid`, `serde`, `chrono`, `cidr`, `geo-types` and `bit-vec` CLI features do nothing now.
- *(postgres)* `push` no longer manages roles it wasn't told about: the library's `push` leaves every role alone, and the CLI follows `entities.roles` (off by default).

### Added

- *(macros)* [**breaking**] keep generated column types in a module named after the table
- *(api)* infer the schema in Drizzle::new
- support jiff date and time types
- compare date and time values in filters
- *(postgres)* add select_distinct_on to transactions
- *(core)* add Json<T> for JSON column values
- *(sqlite)* gate the optional math functions behind MathExt and a `math` feature
- *(query)* add checked insert-select parity
- add typed derived table sources
- add shared decoded row cursors
- *(mysql)* add custom column codecs
- *(mysql)* support advanced index key parts
- support typed update expressions
- *(mysql)* support serial column shorthand
- *(mysql)* add safe schema introspection and push
- *(mysql)* support multiple index hints
- unify transaction configuration and lifecycle
- *(mysql)* add runtime migrations and simplify internals
- *(mysql)* document release-ready adapter contract
- *(postgres)* support relational queries in transactions
- *(seed)* add MySQL seeding and reset plans
- *(mysql)* add live CLI schema workflows
- *(mysql)* add migration generation
- *(mysql)* add relational query support
- *(mysql)* add mysql_async adapter
- *(mysql)* add blocking mysql adapter
- *(mysql)* add shared driver contracts
- *(mysql)* add native query capabilities
- *(mysql)* add typed query builders
- *(mysql)* generate schema macros
- *(mysql)* establish dialect foundation
- *(json)* align dialect codecs and storage
- *(schema)* simplify database defaults

### Changed

- scope transactions to callbacks

### Documentation

- prepare for 0.2.0
- rework the README and fix stale doc comments
- drop stale MySQL WIP note
- test README as crate documentation
- *(sqlite)* correct row codec support
- *(mysql)* remove stale WIP packaging label

### Fixed

- *(macros)* break the drizzle-macros -> drizzle release cycle
- *(durable)* [**breaking**] run transactions through transactionSync
- *(macros)* reject column options they used to ignore
- read time-crate values back on SQLite and as selected columns
- mark query builders #[must_use]
- report a failed rollback together with the error that caused it
- *(postgres)* fail the commit after a swallowed statement error
- *(postgres)* re-prepare cached statements the server rejects as stale
- *(postgres)* make tokio-postgres transaction futures Send
- *(libsql)* reset the cached statement after use
- *(sqlite)* run RETURNING statements to completion in execute()
- panic on a value that fails to convert instead of storing NULL
- *(macros)* write bound values into view definitions as literals
- *(core)* keep subquery scopes in relational query filters
- *(sqlite)* let INSERT ... SELECT take an upsert clause
- natural joins take no join condition
- fill omitted columns with DEFAULT in multi-row inserts
- keep the whole value in InsertValue::into_owned
- *(mysql)* use i64::MAX as the unbounded LIMIT before OFFSET
- *(sqlite)* render OFFSET without LIMIT as LIMIT -1 OFFSET
- *(core)* expand the projection of SELECT DISTINCT without columns
- *(sqlite)* bind a repeated named placeholder once
- *(core)* group set-operation operands that need it
- *(core)* parenthesize operands by operator precedence
- *(ci)* run the downstream fixtures only in their own job
- *(macros)* stop linking database drivers into the proc-macro
- *(sqlite)* keep Option<T> for nullable columns with defaults
- *(macros)* convert JSON columns through Json<T>, never the payload type
- *(deps)* admit turso 0.8.0-pre.12
- *(sqlite)* drop INTERSECT ALL / EXCEPT ALL from the SQLite builders
- *(query)* make math, statistical and JSON expressions execute on PostgreSQL
- *(query)* order compound selects by output columns
- make builder macros hygienic
- enforce API documentation tests
- *(query)* keep empty sets and derived projections portable
- *(query)* expand joined derived projections
- *(seed)* omit generated columns from inserts
- *(schema)* align defaults and MySQL numeric metadata
- *(macros)* qualify generated update values
- *(mysql)* correct aliased selects and migration tests
- *(mysql)* allow hinted select set operations
- *(mysql)* support relational queries on views
- *(sqlite)* flatten Turso transaction future
- *(postgres)* preserve bounded character types
- *(mysql)* validate generated column constraints
- *(query)* preserve postgres view search paths
- *(mysql)* correct join and savepoint execution
- *(core)* preserve no_std projection checks
- *(macros)* make include_migrations! fail on a missing directory
- *(macros)* decode date and time fields on turso and libsql
- *(macros)* bound generated model traits on their field types
- *(postgres)* keep explicit json/jsonb Vec fields as JSON documents
- *(macros)* decode SQLite UUID columns through the declared field type
- *(macros)* make PostgresEnum and PostgresFromRow work outside this repo
- *(macros)* generate view FK markers for MySQL and free the SQL capture in drizzle::test
- *(macros)* qualify generated update SQL paths
- *(migrations)* preserve introspected schema identities
- *(sqlite)* enable chrono's alloc feature with the chrono feature
- *(postgres)* honor search_path in REFRESH MATERIALIZED VIEW and view introspection
- *(transactions)* preserve compatible options
- *(postgres)* support runtime deferrable transactions
- leave PostgreSQL roles alone unless told to manage them
- *(cli)* describe `drizzle status` accurately
- *(migrations)* keep generated defaults compilable
- *(postgres)* normalize live schema metadata
- *(cli)* gate SqliteRawData::empty on rusqlite
- *(cli)* gate migration-plan helpers on the drivers that use them
- *(cli)* keep migrate --plan, --dry-run and --verify read-only
- *(cli)* mask secret query parameters in printed URLs
- *(cli)* print the plan warnings of generate and pull
- *(cli)* fail when a listed schema path or pattern finds nothing
- *(cli)* exit non-zero when migrate, push or pull cannot do their job

## [0.1.16](https://github.com/themixednuts/drizzle-rs/compare/v0.1.15...v0.1.16) - 2026-08-25

### Added

- *(indexes)* support SQLite partial indexes
- *(bench/dashboard)* show both measurements of a run on one row
- *(bench)* run every family per OS, with PostgreSQL 18 everywhere it fits
- *(bench/dashboard)* rebuild the ranking around the field, the ramp and the board
- *(bench)* read latency where the target still keeps up
- *(migrations)* partial-migration recovery
- *(migrations)* syn-based schema parser with producer parity
- *(bench/dashboard)* compose comparison-group labels, order the strip by engine
- *(bench/dashboard)* scope fairness to the comparison group, not the database
- *(bench/dashboard)* peak throughput at an SLO as the primary number
- *(query)* transaction-scoped relational queries for sqlite drivers
- *(query)* parameterize the sqlite relational query builder over its runner
- *(query)* relational query executors for d1 and durable drivers
- *(query)* row-shape-aware prepare and named relation decode
- *(bench-runner)* add the feature-gated libsql benchmark family
- *(bench)* add the sqlite-ts benchmark family
- *(bench)* dashboard polish — deltas, hover, mobile, CLS, home restructure
- *(bench)* dashboard redesign — SSR-first, no-JS, comp theme, de-noised
- *(bench)* replace cloudflare-isr with native Workers Cache API
- *(bench)* migrate dashboard to SvelteKit 3
- *(bench)* dashboard on shadcn-svelte with fairness-grouped presentation
- *(bench)* cross-runtime targets with enforced fairness contracts
- *(bench)* contract benchmark runner with phase-tagged measurement
- *(core)* GROUP BY primary-key functional dependency
- *(core)* accept condition tuples and add all/any combinators
- add no_std/alloc support to sqlite, postgres, and mysql crates
- *(migrations)* add typed SQLite rebuild data plans
- *(seed)* chrono temporal generators and generator registry extensions
- *(postgres)* Cloudflare Hyperdrive driver — tokio-postgres on wasm32

### Changed

- *(bench/dashboard)* stop calling the paced busiest bucket a "peak"
- *(core)* macro-generated RowColumnList arities and dep-gated driver codegen
- *(no_std)* full workspace audit, const fn, and prelude cleanup
- *(api)* naming — catalog vocabulary, de-stuttered modules, ConfigValue

### Documentation

- *(bench)* describe the per-OS ranking topology
- *(bench)* record the sqlite-ts and libsql families
- *(bench)* record workers.dev hosting decision and dormant-cache behavior

### Fixed

- *(indexes)* preserve partial index metadata
- *(ci)* decode mirrored SpacetimeDB version
- *(ci)* install SpacetimeDB non-interactively
- *(bench/dashboard)* address accessibility audit
- *(sqlite)* enforce safe rebuild execution across adapters
- *(enums)* complete type-owned storage across drivers
- *(sqlite)* make enum storage type-owned across drivers
- *(bench/ci)* make the Windows PostgreSQL start report why it failed
- *(bench/dashboard)* fit the ratio rail to data that clusters
- *(bench)* stop the libsql parser build racing on Windows
- *(bench)* dashboard naming and profiles for the sqlite-ts and libsql families
- *(ci)* publish R2 objects with --remote
- *(bench)* make the headroom gate opt-in instead of unconditionally fatal
- *(macros)* FK target resolution, snapshot fidelity, enum schema support
- *(release)* publish drizzle-mysql in lockstep with the workspace
- *(migrations)* drop the redundant must_use on default_filter
- *(migrations)* watch the migrations out_dir in build::Config::watch
- *(cli)* make migrate --verify a real integrity gate, --plan a pure dry-run
- *(migrations)* lifecycle — TS upgrade path, atomic publish, snapshot lineage
- *(migrations)* postgres dialect correctness
- *(migrations)* sqlite dialect correctness and determinism
- *(types)* correct DDL rendering and serde round-trips

### Other

- stop rendering the sync PG driver as the database, bump SpacetimeDB to 2.8
- *(dashboard)* keep the hero on every sort, and name the engine class
- *(dashboard)* name what the standings belong to, and drop the win-only rule
- show every OS ranking, and stop boxing the active sort link
- *(dashboard)* keep in-process caches out of the hero
- *(dashboard)* open the ranking on the winner's ramp, not on a filter bar
- *(dashboard)* cut the method page by two thirds and correct what it claimed
- *(dashboard)* cut the method page opening to five claims
- *(dashboard)* stop the page explaining itself before it shows anything
- *(saturation)* find the ceiling by throughput turning over, not by latency
- *(targets)* tune each engine for the workload it is measured on
- *(dashboard)* name both cpuset splits instead of calling them a conflict
- *(dashboard)* scope the ranking to one operating system
- *(runner)* record the database cpuset in topology.cpu_pinning
- *(spec)* end the saturation ramp at 512 VUs and budget-check the sequence
- *(ci)* add db-cpuset input for three-way core isolation
- Cache prepared statements in Turso transactions

### Performance

- *(postgres)* bind numeric LIMIT/OFFSET as parameters on PostgreSQL
- *(postgres)* cache tokio-postgres statements instead of re-preparing per call
- *(query)* paginate PostgreSQL relational queries in a derived table

## [0.1.15](https://github.com/themixednuts/drizzle-rs/compare/v0.1.14...v0.1.15) - 2026-07-21

### Added

- *(query)* concrete With* relation fields and reverse FK naming

### Documentation

- tighten relational query README and CLI release install

### Fixed

- keep workspace rusqlite lock on 0.39
- allow rusqlite 0.40
- stop type features from pulling unrelated dialect deps

## [0.1.14](https://github.com/themixednuts/drizzle-rs/compare/v0.1.13...v0.1.14) - 2026-07-18

### Fixed

- support turso 0.7 and restore transaction panic rollback

## [0.1.13](https://github.com/themixednuts/drizzle-rs/compare/v0.1.12...v0.1.13) - 2026-07-14

### Fixed

- resolve audit CI regressions
- harden migrations and type safety
- restore all-features builds and README setup

## [0.1.12](https://github.com/themixednuts/drizzle-rs/compare/v0.1.11...v0.1.12) - 2026-07-03

### Added

- *(macros)* DDL macro surface, attr-const docs, and constraint fixes
- *(migrations)* DDL correctness, new features, and a single renderer per dialect

### Changed

- unify dialect query builders on shared state machine

### Documentation

- update AGENTS.md test recipe references to just test:: module

### Fixed

- *(drivers)* typed errors, statement caching, savepoint cleanup, cancellation
- *(ci)* correct CLI push-SQL assertion and PostgresPolicy doctest shim

### Performance

- *(core)* slim SQL chunks, capacity heuristics, and shared builder infra

## [0.1.11](https://github.com/themixednuts/drizzle-rs/compare/v0.1.10...v0.1.11) - 2026-06-29

### Added

- align query APIs with rc

## [0.1.10](https://github.com/themixednuts/drizzle-rs/compare/v0.1.9...v0.1.10) - 2026-06-25

### Fixed

- *(sqlite)* use re-exported backend paths in macros

## [0.1.9](https://github.com/themixednuts/drizzle-rs/compare/v0.1.8...v0.1.9) - 2026-06-20

### Added

- support custom column comparison values

## [0.1.8](https://github.com/themixednuts/drizzle-rs/compare/v0.1.7...v0.1.8) - 2026-06-02

### Added

- add ORM comparison examples

### Fixed

- compare byte buffers as scalar expressions

## [0.1.7](https://github.com/themixednuts/drizzle-rs/compare/v0.1.6...v0.1.7) - 2026-05-20

### Fixed

- *(ci)* publish.yml verification no longer self-references
- *(migrations)* preserve column marker metadata

## [0.1.6](https://github.com/themixednuts/drizzle-rs/compare/v0.1.5...v0.1.6) - 2026-05-16

### Added

- db.migrate returns MigrateOutcome across all drivers
- *(migrations)* build::Config::from_toml + getters + auto-watch
- *(drizzle)* re-export Casing at the crate root
- *(postgres,core)* Postgres COLLATE + Constraint enum + expr-level collate()
- *(sqlite)* column-level COLLATE attribute
- align postgres codecs with drizzle rc1
- *(postgres)* AWS Aurora Data API driver
- *(sqlite)* Durable Objects transactions + savepoints, doc refresh
- *(core)* add sqlcommenter-style .comment() and .comment_tags()
- *(sqlite)* scaffold Cloudflare Durable Objects SQL driver (WASM-only)
- *(sqlite)* scaffold Cloudflare D1 driver (WASM-only)
- *(builder)* typestate deduplication and compile-time GROUP BY validation
- *(types)* improve SQL type system correctness
- *(migrations)* align folder layout and tracking upgrades
- *(migrations)* redesign runtime and build migration APIs
- *(core)* support &ZST tables/columns across macros and traits
- add percent_rank/cume_dist window functions and improve expr docs
- many-to-many relations through junction tables
- add `.first()` sugar on RelationHandle
- handle BLOB and boolean columns in query API JSON serialization
- move enum value conversions from table macro to enum derive
- compile-time view query DSL with const SQL generation
- support foreign key references on views for relational queries
- add relational query API with nested relation loading
- *(builder)* expand transaction builders with group_by, set ops, CTEs, and select_distinct
- *(core)* add tag! macro for defining aliases in one line
- *(builder)* add .value() shorthand for single-row inserts
- *(builder)* expand DrizzleBuilder with IntoSelect, set operations, group_by, having, and PG joins
- *(prepared)* add debug_assert for parameter count validation
- *(core)* constrain PostgreSQL cast() with Compatible bound
- *(core)* enforce Textual bound on group_concat()
- *(core)* enforce BooleanLike constraint on WHERE, HAVING, and logical operators
- close type propagation gaps for SQLite and PostgreSQL value layers
- *(prepared)* use const-generic arrays for parameter bindings
- *(postgres)* add time crate date/time type support
- *(prepared)* validate parameter bindings and add ParamSet
- *(postgres)* add rust-decimal Numeric value support
- *(types)* add Assignable trait and nullable typed placeholders
- *(bind)* add typed placeholders and remove params macros
- *(expr)* add typed subqueries with CASE/window support
- *(types)* strengthen marker inference and prevent Any widening
- *(postgres)* add dedicated markers for extended postgres types
- *(expr)* enforce dialect-aware scalar typing and strict decode
- *(sqlite)* reject implicit Any fallback in type inference
- *(select)* block untyped raw expressions in strict decode
- *(cast)* enforce sqlite compatibility for typed cast targets
- *(expr)* add dialect-aware aggregate result policy
- *(sqlite)* enforce dialect cast targets and strict affinity guards
- *(expr)* infer coalesce_many nullability for strict decode
- *(expr)* accept dialect marker values in cast targets
- *(types)* add sqlite/postgres type alias modules
- *(select)* enforce typed row-shape matching for strict decode
- *(select)* enforce strict row-shape checks for strict decode
- *(dml)* add typed returning markers with scoped validation
- *(row)* enforce selector table scopes at compile time
- *(alias)* introduce Tag-based aliases for tables and CTEs
- *(types)* improve row type inference across builders and macros
- *(push)* scope and normalize live snapshot for idempotent push
- *(push)* execute statements directly instead of returning them
- *(postgres)* add introspect and push to Postgres drivers
- *(sqlite)* add introspect and push to all SQLite drivers
- *(core)* add asc and desc order-by helpers
- *(cli)* add JSON import/export to `drizzle new`
- *(cli)* add `drizzle new` interactive schema builder
- *(test)* capture SQL, params, and source expression in test failure reports
- add no_std/alloc support to sqlite, postgres, and mysql crates
- add executor traits for async SQLite prepared statements
- *(tests)* add prepared statement transaction tests
- add SQL::map_params() and ToSQL<BorrowedValue> for OwnedPreparedStatement
- *(tests)* add async edge case tests for cloned Drizzle across tasks
- make Drizzle cloneable for sharing across async tasks
- auto-derive Debug for schema types in macros
- store schema in Transaction structs and add schema() accessor
- *(bench)* add tokio-postgres benchmarks and split CI runs
- *(tests)* add postgres transaction and savepoint tests
- store schema in Drizzle struct and derive Copy for schema types
- *(ci)* extract structured failure reports from turso test output
- *(examples)* add turso async driver example
- generate reverse Joinable impls for auto-FK chained joins
- add JoinedTable associated type to JoinArg for chained joins
- *(tests)* add many-to-many join tests and FK references to junction tables
- *(joins)* auto-derive join conditions from FK metadata
- *(constraints)* compile-time FK, PK, and constraint type system
- *(seed)* add deterministic database seeder with type-safe config
- *(relations)* auto-derive relation metadata from FK attributes
- *(savepoints)* add nested transaction support via SQL savepoints
- *(tracing)* add feature-gated tracing integration alongside puffin
- *(types)* add smallserial parity and flexible text/blob wrappers
- add datetime, math, and PG sequence expressions
- add aggregate expressions (total, every, json_object_agg)
- add string expressions (concat_ws, char_length, translate, regexp)
- add comparison expressions and dialect-aware greatest/least
- *(core)* propagate aggregate markers and enforce type constraints
- *(core)* add AggOr combinator trait for aggregate propagation
- *(sqlite)* add serde_json::Value conversions
- *(bind)* expand ValueTypeForDialect for all supported Rust types
- *(update)* add Empty/NonEmpty typestate to prevent empty updates and improve FK/PK error spans
- compile-time SQL generation for PostgreSQL tables, indexes, and enums
- *(procmacros)* add PostgreSQL enum FromSql/ToSql and feature-gate cleanup
- *(types)* add distinct sqlite/postgres marker modules
- *(postgres)* align rc2 type normalization
- *(postgres)* add `Enum` variant to `OwnedPostgresValue`
- *(postgres)* fill AWS Data API row impls for chrono FixedOffset/Duration and time crate
- *(migrations)* add postgres introspection queries to migrations crate
- *(migrations)* add generate() for programmatic migration diffing
- *(cli)* add parity overrides and migration planning modes
- *(types)* lift EnvOr/EnvOrError into drizzle-types::migration
- *(cli)* add cargo-binstall metadata
- *(cli)* Cloudflare D1 HTTP driver for the CLI
- *(cli)* emit migrations.js bundle index on generate when configured
- *(cli)* add JSON Schema derives for config types

### Changed

- *(tx)* centralize savepoint logic in shared module
- *(builder,tx)* collapse DrizzleBuilder + TransactionBuilder into one
- *(tx)* collapse per-driver Postgres TransactionBuilder behind generic
- *(tx)* collapse per-driver SQLite TransactionBuilder behind generic
- *(tx)* macro-driven typestate for SQLite TransactionBuilder delete
- *(procmacros,tests)* migrate test macros to #[drizzle::test] attribute with DI
- *(core,procmacros)* pack ColumnRef metadata into ColumnFlags byte
- *(migrations)* identify migrations by name, not created_at
- simplify migration APIs
- *(sqlite)* remove unchecked decode feature path
- convert query extension traits to inherent methods, add LATERAL fix
- rename `.select_columns()` to `.columns()` on table ZSTs
- replace dyn trait objects with const Copy structs for schema metadata
- use file-based temp DBs for fully parallel SQLite tests
- schema-centric architecture with compile-time SQL and metadata traits
- add Clauses typestate to prevent duplicate query clauses
- deduplicate transaction query builder constructors with macros
- replace row() wrapper with direct tuple support in in_subquery
- restructure justfile with test module system
- *(tests)* replace manual result structs with SelectSimple and add DB validation
- *(types)* normalize impl ordering to canonical type order
- *(types)* replace core SQL type markers with dialect-resolved types
- *(alias)* remove runtime alias_named in favor of tag aliases
- *(postgres)* consolidate snapshot push API and deduplicate nextval parsing
- rename expressions() path helper and clean up prelude imports
- consolidate expressions module into expr
- *(test)* remove DDL from EXECUTED STATEMENTS
- *(test)* migrate postgres tests to drizzle_exec! => pattern
- *(test)* migrate sqlite tests to drizzle_exec! => pattern
- make prepared statement inner fields pub(crate)
- rename connection accessors to conn()/conn_mut() and inner()
- rename SQLSchema::sql() to ddl() for clarity
- *(tokio-postgres)* use collect for param_refs and restructure profiling scopes
- *(examples)* move imports inside main and add clone demo
- migrate transaction closures from Box::pin to AsyncFnOnce
- *(tests)* improve assertions and remove debug output
- *(tests)* fix feature-gate warnings and clean up imports
- *(tests)* consolidate feature-gated schema definitions
- *(tests)* clean up test infrastructure and remove dead code
- *(tests)* migrate compile-fail tests from trybuild to doc tests
- *(seed)* feature-gate backends and refine public API
- *(insert)* restructure ON CONFLICT with builder pattern
- *(core/row)* tighten row-decoding for sqlite + postgres
- *(core)* unify libsql + turso row decoding behind SqliteValueRow
- *(no_std)* full workspace audit, const fn, and prelude cleanup
- *(core)* macro-ify `ValueTypeForDialect` impls in bind.rs
- *(core)* share `checked_float_to_int` helper across dialects
- *(core)* add ParamStyle to decouple placeholder syntax from dialect
- *(types)* derive expr markers from resolved column types
- *(types)* move SQL marker system into drizzle-types
- *(alias)* switch typed aliases to generic Tagged wrapper
- *(shared)* consolidate CTE and JoinArg macro implementations
- *(core)* remove dead markers and unused migration helpers
- *(core)* replace manual tuple impls with recursive accumulator macros and add diagnostic error messages
- *(macros)* factor model-marker generation, slim view + insert codegen
- *(macros)* drop is_primary/is_unique bools from FieldInfo
- *(macros)* Constraint enum for SQLite primary/unique state
- *(macros)* unify Postgres DDL emission with SQLite pattern
- *(macros)* unify SQLite DDL emission into single fragment emitter
- *(procmacros)* dedupe view flag packing and test assertion macros
- use const SQL in SQLite schema create_statements for consistency
- clean up proc macro compile error messages
- deduplicate constraint generation between SQLite and PostgreSQL proc macros
- *(macros)* replace too-many-args with config structs
- *(migrations)* extract Snapshot<E> + canonical EntityCollection
- make migration version helpers const fn
- remove unused VersionLt trait
- *(types)* share casing and migration tracking config
- apply let-chains and match-style rewrites (MSRV 1.95)
- zero-copy seed crate by replacing String keys with &'static str
- *(cli)* centralize command harness boilerplate
- *(cli)* use canonical queries from migrations crate

### Documentation

- *(readme)* comprehensive cleanup + runnable smoke test
- *(readme)* regroup query features under single Querying H2, lift Migrations out of Getting Started, compress duplicated sections
- *(readme)* update group_by syntax and add condition examples
- *(readme)* clarify migration workflow
- tighten README flow
- *(doctest)* convert ignored fragments to runnable rust examples
- add query type alias example to README
- clean up README section ordering and remove internal details
- add trait import note for relational queries
- add relational query API to README
- add expressions, group by, and set operations to README
- clean up jargon, add missing doc comments, hide internal types
- overhaul README with generated models, CLI reference, and runtime migrations
- restructure README with getting started guide and CLI workflow
- add transaction, savepoint, and prepared statement examples to driver modules
- add transactions and savepoints section to README
- point install instructions to git repo instead of crates.io
- *(readme)* update join syntax and add order_by/limit/offset
- move project instructions to AGENTS.md and add git hunk tips
- *(readme)* update to 0.1.5 and align postgres schema example
- *(types)* add diagnostic::on_unimplemented to CountPolicy and ArithmeticOutput
- replace todo/ignore in prepared statement doctests with compilable scaffolds
- *(postgres)* add missing types module to doctest scaffolds
- *(migrations)* update crate-level docs with compilable examples

### Fixed

- *(docs)* repair pre-existing broken postgres doc tests
- address ci benchmark and lint failures
- *(transaction)* decouple query lifetimes from tx borrows
- *(tests)* drop unneeded wildcard fields covered by `..` in postgres/query
- *(ci)* drop libsql from Linux benchmarks too
- *(ci)* drop libsql from macOS benchmarks
- *(bench)* skip turso RETURNING benchmark
- *(ci)* use per-OS feature matrix for sqlite benchmarks
- *(test)* update sqlite returning doctest
- *(macros)* resolve optional-feature schema and helper compile errors
- satisfy pre-commit checks for ref trait impls
- update compile_fail stderr files for Deref type path changes
- make greatest/least PostgreSQL-only instead of mapping to SQLite MAX/MIN
- filter views query by schema during push to avoid concurrent DDL failures
- regenerate trybuild .stderr snapshots for current compiler
- query API param ordering, codegen, and error improvements
- increase prepared statement perf test tolerance to 5x
- feature-gate trybuild tests requiring uuid extension types
- use TransactionError and From for PG transaction error handling
- filter null elements from json_group_array and improve query API docs
- *(ci)* gate raw_sql_ui trybuild test on uuid feature
- resolve CI failures from missing ToSQL import and cross-driver catch_unwind
- use drizzle_catch_unwind! macro for cross-driver prepared statement tests, correct sign() return type
- *(builder)* enforce BooleanLike on ON CONFLICT WHERE clauses
- *(macros)* use specific driver features for postgres proc macro codegen
- *(postgres)* decode optional select models via NullProbeRow
- *(expr)* infer non-null coalesce/ifnull result nullability
- *(test)* enable foreign_keys pragma in SQLite test setup
- *(test)* capture Turso failures in structured reports
- *(test)* improve failure report readability
- *(tests)* wrap async prepared calls in drizzle_try!() for transactions
- *(tests)* update transaction tests for AsyncFnOnce closure syntax
- *(tokio-postgres)* remove Send bound from transaction future closures
- *(tests)* improve wrap_text and long test name rendering in failure reports
- *(examples)* feature-gate rusqlite example imports
- *(postgres)* convert doc tests from ignore to no_run with mod drizzle shim
- *(tests)* correct FK type mismatch in Post.author_id
- *(parity)* align sqlite metadata DDL and serde-gated test structs
- *(migrations)* track applied entries by created_at
- *(postgres)* improve alias ergonomics and add regressions
- *(sqlite)* decode named FromRow structs by column
- *(fromrow)* decode named postgres structs by column
- *(ci)* add workflow_dispatch trigger to release workflow
- *(core)* escape embedded double-quotes in SQL identifiers
- correct nullability in greatest/least and setval, fix sign doc
- remove extraneous Mo::Nullable bound in make_timestamp
- propagate nullability and aggregate kind in make_timestamp and date_bin
- rename duplicate 'Distinct Wrapper' section header in agg.rs
- ensure inner subquery exposes FK columns needed by nested relations
- emit compile error for invalid composite FK fields instead of silent fallback
- correct PG param ordering, UTF-8 safety, and query API robustness
- eliminate unnecessary string allocations in SQL generation
- *(core)* detect f32 overflow in SQLite FromRow conversions
- *(types)* complete tuple type propagation support
- use impl Iterator for create_statements to auto-derive Send
- *(macros)* resolve const_format path via proc-macro-crate
- expose postgres driver types in doctests
- *(ci)* align macro doctest feature wiring and time ISO formatting
- *(doctest)* wire feature-gated macro docs across drivers
- prevent duplicate `From` impls for `#[derive(PostgresEnum)]` fields
- use unwrapped base type for partial select model fields
- *(fromrow)* generate offset-aware row decoding in macros
- *(postgres)* prevent SERIAL columns from getting GENERATED AS IDENTITY
- *(test)* capture prepared statement SQL and params in reports
- *(fromrow)* fix turso JSON field temporary lifetime error
- *(ddl)* harden SQL generation and migration execution
- *(sqlite)* add shim to on_conflict doc test so it compiles with no_run
- *(postgres)* propagate scope markers in join_using methods
- *(postgres)* move schema() to SQLTableInfo impl in refresh test
- *(lint)* remove redundant .into_iter() in topological sort
- *(postgres)* fix PgTypeCategory misclassifying integer as serial
- *(postgres)* harden sequence and index introspection queries
- *(codegen)* map BOOLEAN SQL type to bool in SQLite introspection
- *(types)* always serialize Option fields in DDL snapshot structs
- *(seed)* split dialect imports so single-feature builds resolve
- *(cli)* bind view schema filter when introspecting postgres views
- remove spurious bind parameter from VIEWS_QUERY calls
- *(cli)* cfg-gate driver-dependent code and suppress warnings

### Other

- *(sqlite)* add raw prepared parity across drivers
- add postgres suite and puffin scope reporting

### Performance

- *(sqlite)* preallocate async prepared bind params
- *(drivers)* optimize decode paths and add fluent rows cursors
- *(core)* reduce SQL render allocations and bind overhead

## [0.1.5](https://github.com/themixednuts/drizzle-rs/compare/v0.1.4...v0.1.5) - 2026-02-11

### Added

- *(schema)* return Result from create_statements and detect duplicates
- *(values)* add UpdateValue types for SQLite and PostgreSQL
- *(sqlite)* align pragma API with SQLite docs
- *(postgres)* add FOR UPDATE/SHARE row locking
- *(postgres)* add array operators (@>, <@, &&)
- *(core)* implement Expr and ToSQL for Placeholder
- *(core)* add SQL::assignments_sql() for pre-built SQL fragments
- *(values)* support Box/Rc/Arc conversions
- *(postgres)* add materialized view refresh and builder enhancements
- *(macros)* add #[json] support to rusqlite FromRow and unify error types
- *(macros)* generate UpdateValue-based update models
- *(postgres)* add PgArray wrapper and Vec<T> array conversions
- *(migrations)* add SQLite view codegen and PostgreSQL view alterations

### Fixed

- *(ci)* use env var for commit message in skip check
- *(macros)* enforce deterministic schema ordering and clearer failures
- *(macros)* always generate FromSQLiteValue for enums
- *(macros)* quote column names and fix default value escaping in DDL
- *(sqlite)* use explicit import for SQLiteValue in tests
- *(migrations)* remove trailing comma in PostgreSQL schema table identifier
- *(schema)* restructure JSON schema for tombi compatibility

### Other

- include all sub-crate commits in main changelog
- apply cargo fmt across workspace
- rewrite README with cleaner flow and idiomatic schema.rs pattern
- add rusqlite JSON deserialization test and feature-gate schema modules
- clean up redundant dev-dependencies
- *(builder)* unify CTE conversion API and reduce state duplication
- *(core)* remove dead SQLComparable trait
- *(core)* clean up Placeholder and ParamBind APIs
- *(sqlite)* add placeholder update tests
- *(deps)* update Cargo.lock
- *(readme)* remove redundant sections
- remove re-exports and use explicit module paths
- *(readme)* use GitHub alert syntax for note
- *(readme)* expand examples and simplify install instructions
- *(postgres)* use boxed future for async transaction callbacks
- *(postgres)* use transaction builder for sync driver
- *(lib)* simplify module documentation
- remove section divider comments from builder and transaction modules
- make release-plz update manual only
- *(core)* add schema namespace to SQLTableInfo and unify view hierarchy
- *(core)* harden trait contracts and remove unsafe defaults
- *(core)* remove unused SQLExpr::as_sql()
- *(core)* add into_sql() to ToSQL trait and adopt across expr layer
- *(core)* optimize SQL internals and unify spacing logic
- *(core)* remove dead SQLChunk::Alias variant
- *(macros)* move has_json_attribute to shared helpers
- *(macros)* improve type checking and error handling in proc macros
- *(traits)* split DrizzleRow and add checked numeric conversions
- *(macros)* remove dead code and add targeted warning suppressions
- *(macros)* extract shared enum discriminant parsing into enum_utils
- *(macros)* unify ModelType usage across postgres and sqlite
- apply rustfmt and fix clippy warnings
- *(postgres)* optimize view SQL generation with write! macro

## [0.1.4](https://github.com/themixednuts/drizzle-rs/compare/v0.1.3...v0.1.4) - 2026-01-24

### Added

- add view support and CTE improvements
- *(view)* add macros, metadata, and markers
- *(builders)* implement Expr trait for query builders
- *(turso)* include SQL in error messages
- *(tests)* add structured failure reports with SQL capture
- *(cli)* add multi-database support and working migrations
- add standalone CLI crate with TOML configuration
- improve prepared statements, dialect system, and query builders
- *(postgres)* add PreparedStatement execute/all/get methods
- export ON_DELETE/ON_UPDATE and referential action markers in preludes
- *(tokio-postgres)* add client_mut method to Drizzle
- export attribute markers for IDE support
- *(schema)* add missing files for column builder implementation
- *(cli)* add drizzle CLI for migration management
- implement postgres-sync and tokio-postgres driver modules
- add tokio-postgres async test driver support
- add Docker Compose setup for local PostgreSQL testing
- *(migrations)* add compile-time embedded migrations
- *(drizzle)* add db.migrate() method to SQLite drivers
- *(macros)* generate table metadata for migrations
- add arrayvec support for SQLite and PostgreSQL

### Fixed

- *(cte)* relax builder bounds and update tests
- *(sqlite)* import prepared macro from prepared_common
- *(expr)* preserve type in null functions
- *(ci)* use postgres-sync feature (includes postgres dialect)
- *(procmacros)* remove dev-dependencies that leaked features
- *(tests)* gate turso module on turso feature only
- *(cli)* support multi-dialect schema files
- re-export drizzle_migrations for macro-generated code
- *(lifetimes)* change lifetimes to better support closure lifetimes
- *(tests)* update tests to handle iterator-based params()
- fixing postgres macro
- resolve clippy warnings with all features enabled
- resolve clippy warnings with nightly

### Other

- *(release-plz)* disable changelog for drizzle-types and drizzle-migrations
- consolidate tests into 2 jobs
- improve update and publish workflows
- use impl ToSQL for builder methods
- *(view)* cover defaults and existing views
- update README and examples/benches for refactor
- unify table pipeline + improve diagnostics/type mapping
- refactor root builders to shared driver/common modules
- add release workflow and scripts
- update README and add project config files
- update types and examples
- update and add compile-fail tests
- *(drivers)* update driver implementations
- add compile-fail tests for type safety
- improve README and fix sqlite doctests
- clean up module structure and remove dead code
- simplify and clean up GitHub Actions workflows
- *(parser)* modularize schema parser with nom combinators
- lint(fmt)
- *(turso)* parse test failures and save as artifacts
- *(tests)* use structured assertion macros
- fix imports in driver module examples
- lint(fmt)
- lint(clippy)
- add Zed editor settings
- update workspace dependencies
- update benchmarks and examples for refactored API
- *(cli)* update snapshot builder for new migrations API
- update tests for refactored API
- *(drizzle)* reorganize transaction and builder modules
- *(procmacros)* reorganize module structure
- *(migrations)* remove config module and update for new API
- *(postgres)* reorganize module structure
- *(sqlite)* reorganize module structure and add connection helper
- *(core)* reorganize module structure and clean up traits
- *(types)* update DDL types for Cow-based API
- *(procmacros)* add const validation for foreign key references
- *(procmacros)* use const blocks for index column name validation
- *(migrations)* update tests for new Cow-based API
- update Cargo.lock with dependency changes
- add missing core module imports to tests and benchmarks
- simplify documentation and clean up public API
- remove CLI module
- *(types)* add a shared types crate
- *(README)* update postgres json
- fix PostgreSQL example to use correct API
- *(postgres)* add module-level documentation with examples for PostgreSQL drivers
- *(sqlite)* add module-level documentation with examples for SQLite drivers
- remaining module updates
- miscellaneous updates and fixes
- *(postgres)* add PostgreSQL prepared statement tests
- remove columns module from dialect crates
- *(postgres)* Add PostgreSQL foreign keys tests
- Update Cargo.lock
- *(sqlite)* Update SQLite foreign keys tests
- Update main lib and libsql module
- *(postgres)* Add JSON/JSONB custom struct roundtrip tests
- add on_delete = cascade example to sqlite test schema
- update README with new API syntax
- remove sqlite/postgres preludes within base prelude
- migrate to unified column attribute syntax
- update feature flags and add type inference dependencies
- add postgres errors
- *(tests)* update tests to use driver-specific preludes
- wip add from row for postgres select models
- refactor to reduce trait conflicts
- update docs for FromRow; update macro paths
- adjust arrayvec tests/impl
- *(cli)* use workspace deps and fix deprecations
- format postgres values.rs and fix unused variable
- comprehensive README rewrite with validated API documentation
- update test common module and rusqlite example
- update SQLite tests for consistency
- convert PostgreSQL tests to end-to-end assertions
- *(postgres)* add arrayvec integration tests
- update postgres test expectation to use numbered placeholder
- *(postgres)* add comprehensive PostgreSQL test suite
- rename drizzle-schema to drizzle-migrations

