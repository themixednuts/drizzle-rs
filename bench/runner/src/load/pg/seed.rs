//! Server tuning and the seeded dataset for every PostgreSQL target, built-in or
//! external.

use super::*;

const SEED_CACHE_VERSION: &str = "postgres-v3";
const SEED_CACHE_LOCK_KEY: i64 = 0x6472_7a6c_5f62_6e63;

const DROP_PUBLIC_TABLES_SQL: &str = "DROP TABLE IF EXISTS public.order_details;
     DROP TABLE IF EXISTS public.orders;
     DROP TABLE IF EXISTS public.products;
     DROP TABLE IF EXISTS public.suppliers;
     DROP TABLE IF EXISTS public.employees;
     DROP TABLE IF EXISTS public.customers;";

const CREATE_INDEXES_SQL: &str =
    "CREATE INDEX IF NOT EXISTS idx_employees_recipient ON employees(recipient_id);
     CREATE INDEX IF NOT EXISTS idx_products_supplier ON products(supplier_id);
     CREATE INDEX IF NOT EXISTS idx_details_order ON order_details(order_id);
     CREATE INDEX IF NOT EXISTS idx_details_product ON order_details(product_id);";

const RESET_SEQUENCES_SQL: &str =
    "SELECT setval(pg_get_serial_sequence('customers', 'id'), COALESCE((SELECT max(id) FROM customers), 1), true);
     SELECT setval(pg_get_serial_sequence('employees', 'id'), COALESCE((SELECT max(id) FROM employees), 1), true);
     SELECT setval(pg_get_serial_sequence('suppliers', 'id'), COALESCE((SELECT max(id) FROM suppliers), 1), true);
     SELECT setval(pg_get_serial_sequence('products', 'id'), COALESCE((SELECT max(id) FROM products), 1), true);
     SELECT setval(pg_get_serial_sequence('orders', 'id'), COALESCE((SELECT max(id) FROM orders), 1), true);";

/// Server-side tuning every PostgreSQL target runs against.
///
/// Two of these correct assumptions the stock image makes about hardware it is
/// not running on. `random_page_cost` defaults to 4.0, a spinning-disk figure
/// that biases the planner away from index scans; this dataset is ~50k orders on
/// an SSD and, after warmup, in RAM. `effective_cache_size` tells the planner how
/// much of it the machine is actually caching. `work_mem`'s 4 MB default is what
/// the `/orders-with-details` aggregate sorts inside.
///
/// `shared_buffers` is deliberately absent: it needs a restart, and a GitHub
/// Actions `services:` block cannot pass a `command`, so it cannot be set there
/// at all. Setting it locally and not in CI would mean the local and published
/// numbers came from different servers — worse than leaving it at a default that
/// already holds a dataset this size.
///
/// Applied with `ALTER DATABASE` rather than `SET`, so it reaches every client of
/// this database — including the external ORM crates, which open their own
/// connections and never run this code.
const PG_TUNING: &[(&str, &str)] = &[
    ("random_page_cost", "1.1"),
    ("effective_cache_size", "2GB"),
    ("work_mem", "16MB"),
];

pub(in crate::load) fn seed_database_url(database_url: &str, seed: u64) -> Result<(), String> {
    apply_server_tuning(database_url)?;
    seed_database_url_from_schema_cache(database_url, seed)
}

/// Apply `PG_TUNING`, then confirm on a fresh session that it took.
///
/// `ALTER DATABASE` only affects sessions opened after it, so the readback needs
/// its own connection — and it is a readback rather than an assumption because
/// every PostgreSQL target spec *declares* this tuning to the reader. A setting
/// the server rejected or clamped would make that declaration false.
fn apply_server_tuning(database_url: &str) -> Result<(), String> {
    let mut conn = ::postgres::Client::connect(database_url, ::postgres::NoTls)
        .map_err(|err| format!("postgres tuning connect failed: {err}"))?;

    // `ALTER DATABASE` needs the name as an identifier, which no placeholder can
    // carry, so resolve it and quote it here. Setting names and values are
    // compile-time constants.
    let dbname: String = conn
        .query_one("SELECT current_database()", &[])
        .map_err(|err| format!("postgres current_database failed: {err}"))?
        .get(0);
    let quoted = format!("\"{}\"", dbname.replace('"', "\"\""));

    for (name, value) in PG_TUNING {
        conn.batch_execute(&format!("ALTER DATABASE {quoted} SET {name} = '{value}'"))
            .map_err(|err| format!("postgres ALTER DATABASE {name} failed: {err}"))?;
    }
    drop(conn);

    let mut fresh = ::postgres::Client::connect(database_url, ::postgres::NoTls)
        .map_err(|err| format!("postgres tuning readback connect failed: {err}"))?;
    for (name, expected) in PG_TUNING {
        let row = fresh
            .query_one(&format!("SHOW {name}"), &[])
            .map_err(|err| format!("postgres SHOW {name} failed: {err}"))?;
        let actual: String = row.get(0);
        if !same_pg_setting(&actual, expected) {
            return Err(format!(
                "postgres {name} is {actual}, expected {expected}; the declared server tuning \
                 would be false for this run"
            ));
        }
    }
    Ok(())
}

/// PostgreSQL echoes a setting in its own canonical spelling — `2GB` may come
/// back as `2GB`, and a float as `1.1`. Compare case-insensitively with
/// whitespace stripped rather than demanding an exact byte match.
fn same_pg_setting(actual: &str, expected: &str) -> bool {
    let norm = |s: &str| s.trim().replace(' ', "").to_ascii_lowercase();
    norm(actual) == norm(expected)
}

fn seed_database_url_from_schema_cache(database_url: &str, seed: u64) -> Result<(), String> {
    let conn = ::postgres::Client::connect(database_url, ::postgres::NoTls)
        .map_err(|err| format!("postgres connect failed: {err}"))?;
    let (mut db, schema) = drizzle::postgres::sync::Drizzle::<Schema>::new(conn);

    db.conn_mut()
        .execute("SELECT pg_advisory_lock($1)", &[&SEED_CACHE_LOCK_KEY])
        .map_err(|err| format!("postgres seed cache lock failed: {err}"))?;

    let result = (|| {
        ensure_seed_cache(&mut db, &schema, seed)?;
        reset_public_from_cache(&mut db, seed)
    })();

    let unlock = db
        .conn_mut()
        .execute("SELECT pg_advisory_unlock($1)", &[&SEED_CACHE_LOCK_KEY])
        .map_err(|err| format!("postgres seed cache unlock failed: {err}"));

    match (result, unlock) {
        (Ok(()), Ok(_)) => Ok(()),
        (Err(err), Ok(_)) => Err(err),
        (Ok(()), Err(err)) => Err(err),
        (Err(seed_err), Err(unlock_err)) => Err(format!("{seed_err}; {unlock_err}")),
    }
}

fn seed_cache_schema(seed: u64) -> String {
    format!("bench_seed_{SEED_CACHE_VERSION}_{seed}").replace('-', "_")
}

fn postgres_seed_statements(
    schema: &Schema,
    seed: u64,
) -> Vec<drizzle_seed::PostgresSeedStatement> {
    drizzle_seed::SeedConfig::postgres(schema)
        .seed(seed)
        .count(&schema.customer, super::SEED_CUSTOMERS)
        .count(&schema.employee, super::SEED_EMPLOYEES)
        .count(&schema.supplier, super::SEED_SUPPLIERS)
        .count(&schema.product, super::SEED_PRODUCTS)
        .count(&schema.order, super::SEED_ORDERS)
        .relation(&schema.order, &schema.detail, 6)
        .generate()
        .collect()
}

fn ensure_seed_cache(
    db: &mut drizzle::postgres::sync::Drizzle<Schema>,
    schema: &Schema,
    seed: u64,
) -> Result<(), String> {
    let cache_schema = seed_cache_schema(seed);
    if seed_cache_ready(db, &cache_schema, seed)? {
        return Ok(());
    }

    // The seeder's INSERTs name their tables schema-qualified (`"public"."customers"`,
    // because that is the tables' declared schema), so `search_path` cannot
    // redirect them into the cache schema. Build the dataset in `public`, where
    // the statements point, then move the finished tables into the cache schema
    // in the same transaction. `reset_public_from_cache` recreates `public`
    // from the cache right after.
    let cache_ident = quote_ident(&cache_schema);
    db.conn_mut()
        .batch_execute(&format!(
            "BEGIN;
             DROP SCHEMA IF EXISTS {cache_ident} CASCADE;
             CREATE SCHEMA {cache_ident};
             SET LOCAL search_path TO public;"
        ))
        .map_err(|err| format!("postgres seed cache init failed: {err}"))?;

    let result = (|| {
        db.conn_mut()
            .batch_execute(DROP_PUBLIC_TABLES_SQL)
            .map_err(|err| format!("postgres seed cache drop failed: {err}"))?;
        db.create()
            .map_err(|err| format!("postgres seed cache create failed: {err}"))?;

        for stmt in postgres_seed_statements(schema, seed) {
            let preview = stmt.sql();
            db.execute(stmt).map_err(|err| {
                format!("postgres seed cache insert failed in `{preview}`: {err:?}")
            })?;
        }

        // The cache only feeds `INSERT ... SELECT *` during reset, so it needs
        // no secondary indexes; `reset_public_from_cache` builds them on the
        // tables the targets actually query.
        db.conn_mut()
            .batch_execute(&move_public_tables_sql(&cache_ident))
            .map_err(|err| format!("postgres seed cache move failed: {err}"))?;
        write_seed_cache_meta(db, &cache_ident, seed)
    })();

    finish_transaction(db, result, "postgres seed cache")
}

/// The tables the seed cache holds, in the order a reset copies them back
/// (parents before children).
const SEED_TABLES: [&str; 6] = [
    "customers",
    "employees",
    "suppliers",
    "products",
    "orders",
    "order_details",
];

/// Move every freshly seeded `public` table into the cache schema. Serial
/// sequences owned by a column move with their table.
fn move_public_tables_sql(cache_ident: &str) -> String {
    SEED_TABLES
        .iter()
        .map(|table| format!("ALTER TABLE public.{table} SET SCHEMA {cache_ident};\n"))
        .collect()
}

fn seed_cache_ready(
    db: &mut drizzle::postgres::sync::Drizzle<Schema>,
    cache_schema: &str,
    seed: u64,
) -> Result<bool, String> {
    let row = db
        .conn_mut()
        .query_one(
            "SELECT EXISTS (
               SELECT 1
               FROM pg_class c
               JOIN pg_namespace n ON n.oid = c.relnamespace
               WHERE n.nspname = $1 AND c.relname = '__bench_seed_meta'
             )",
            &[&cache_schema],
        )
        .map_err(|err| format!("postgres seed cache lookup failed: {err}"))?;
    if !row.get::<_, bool>(0) {
        return Ok(false);
    }

    let cache_ident = quote_ident(cache_schema);
    let Ok(meta) = db.conn_mut().query_one(
        &format!(
            "SELECT version, seed, customers, employees, suppliers, products, orders
             FROM {cache_ident}.__bench_seed_meta
             LIMIT 1"
        ),
        &[],
    ) else {
        return Ok(false);
    };

    Ok(meta.get::<_, String>(0) == SEED_CACHE_VERSION
        && meta.get::<_, i64>(1) == seed as i64
        && meta.get::<_, i64>(2) == super::SEED_CUSTOMERS as i64
        && meta.get::<_, i64>(3) == super::SEED_EMPLOYEES as i64
        && meta.get::<_, i64>(4) == super::SEED_SUPPLIERS as i64
        && meta.get::<_, i64>(5) == super::SEED_PRODUCTS as i64
        && meta.get::<_, i64>(6) == super::SEED_ORDERS as i64)
}

fn write_seed_cache_meta(
    db: &mut drizzle::postgres::sync::Drizzle<Schema>,
    cache_ident: &str,
    seed: u64,
) -> Result<(), String> {
    db.conn_mut()
        .batch_execute(&format!(
            "CREATE TABLE {cache_ident}.__bench_seed_meta (
               version text PRIMARY KEY,
               seed bigint NOT NULL,
               customers bigint NOT NULL,
               employees bigint NOT NULL,
               suppliers bigint NOT NULL,
               products bigint NOT NULL,
               orders bigint NOT NULL
             );"
        ))
        .map_err(|err| format!("postgres seed cache metadata create failed: {err}"))?;

    db.conn_mut()
        .execute(
            &format!(
                "INSERT INTO {cache_ident}.__bench_seed_meta
                 (version, seed, customers, employees, suppliers, products, orders)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)"
            ),
            &[
                &SEED_CACHE_VERSION,
                &(seed as i64),
                &(super::SEED_CUSTOMERS as i64),
                &(super::SEED_EMPLOYEES as i64),
                &(super::SEED_SUPPLIERS as i64),
                &(super::SEED_PRODUCTS as i64),
                &(super::SEED_ORDERS as i64),
            ],
        )
        .map(|_| ())
        .map_err(|err| format!("postgres seed cache metadata insert failed: {err}"))
}

fn reset_public_from_cache(
    db: &mut drizzle::postgres::sync::Drizzle<Schema>,
    seed: u64,
) -> Result<(), String> {
    let cache_ident = quote_ident(&seed_cache_schema(seed));
    let replica_role = set_replication_role_replica(db);
    db.conn_mut()
        .batch_execute(
            "BEGIN;
             SET LOCAL search_path TO public;
             SET LOCAL synchronous_commit TO off;",
        )
        .map_err(|err| {
            reset_replication_role(db, replica_role);
            format!("postgres reset begin failed: {err}")
        })?;

    let result = (|| {
        db.conn_mut()
            .batch_execute(DROP_PUBLIC_TABLES_SQL)
            .map_err(|err| format!("postgres drop failed: {err}"))?;
        db.create()
            .map_err(|err| format!("postgres create failed: {err}"))?;

        for table in SEED_TABLES {
            db.conn_mut()
                .batch_execute(&format!(
                    "INSERT INTO public.{table} SELECT * FROM {cache_ident}.{table};"
                ))
                .map_err(|err| format!("postgres copy {table} from seed cache failed: {err}"))?;
        }

        db.conn_mut()
            .batch_execute(CREATE_INDEXES_SQL)
            .map_err(|err| format!("postgres create indexes failed: {err}"))?;
        db.conn_mut()
            .batch_execute(RESET_SEQUENCES_SQL)
            .map_err(|err| format!("postgres reset sequences failed: {err}"))?;
        // Every postgres target (including the external TS/ORM ones, which call
        // `seed-postgres`) plans against these statistics; without ANALYZE the
        // first target to warm the table would get a different plan than the
        // rest.
        db.conn_mut()
            .batch_execute("ANALYZE;")
            .map_err(|err| format!("postgres analyze failed: {err}"))?;

        Ok(())
    })();

    let result = finish_transaction(db, result, "postgres public reset");
    reset_replication_role(db, replica_role);
    result
}

fn finish_transaction(
    db: &mut drizzle::postgres::sync::Drizzle<Schema>,
    result: Result<(), String>,
    context: &str,
) -> Result<(), String> {
    let end = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
    let tx = db
        .conn_mut()
        .batch_execute(end)
        .map_err(|err| format!("{context} {end} failed: {err}"));
    match (result, tx) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(err), Ok(())) => Err(err),
        (Ok(()), Err(err)) => Err(err),
        (Err(err), Err(tx_err)) => Err(format!("{err}; {tx_err}")),
    }
}

fn quote_ident(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn set_replication_role_replica(db: &mut drizzle::postgres::sync::Drizzle<Schema>) -> bool {
    db.conn_mut()
        .batch_execute("SET session_replication_role = replica;")
        .is_ok()
}

fn reset_replication_role(db: &mut drizzle::postgres::sync::Drizzle<Schema>, enabled: bool) {
    if enabled {
        let _ = db
            .conn_mut()
            .batch_execute("SET session_replication_role = DEFAULT;");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seed-cache build depends on where the seeder's INSERTs land. They
    /// name `"public"."<table>"` explicitly, so a `search_path` pointed at the
    /// cache schema does not redirect them — the defect that failed every
    /// PostgreSQL family with `relation "public.customers" does not exist`.
    /// The cache is therefore built in `public` and moved; if the seeder ever
    /// stops qualifying, this test says the move is no longer what the SQL
    /// relies on.
    #[test]
    fn seed_inserts_target_public_tables_explicitly() {
        let schema = Schema::new();
        let statements = postgres_seed_statements(&schema, 42);
        let first = statements.first().expect("seed statements").sql();
        assert!(first.contains(r#""public"."#), "{first}");
    }

    #[test]
    fn every_seeded_table_is_moved_into_the_cache() {
        let sql = move_public_tables_sql(r#""bench_seed_x""#);
        for table in SEED_TABLES {
            assert!(
                sql.contains(&format!(
                    r#"ALTER TABLE public.{table} SET SCHEMA "bench_seed_x";"#
                )),
                "{sql}"
            );
        }
    }
}
