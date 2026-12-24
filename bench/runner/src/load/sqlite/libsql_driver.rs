//! libsql benchmark targets.
//!
//! Structurally this is the turso module, an async embedded SQLite driver
//! behind a connection pool, but the SQL shapes are the rusqlite module's:
//! `/orders-with-details` is one aggregate query.

use super::*;
use ::libsql::Result as LibsqlResult;
use std::collections::BTreeMap;

type LibsqlDb = drizzle::sqlite::libsql::Drizzle<Schema>;

row_decoders!(::libsql::Row, LibsqlResult);
order_aggregate_decoder!(::libsql::Row, LibsqlResult);

/// Every statement the raw baselines issue, in the order they are compiled.
const RAW_SQL: [&str; 14] = [
    SQL_CUSTOMERS,
    SQL_CUSTOMER_BY_ID,
    SQL_EMPLOYEES,
    SQL_SUPPLIERS,
    SQL_SUPPLIER_BY_ID,
    SQL_PRODUCTS,
    SQL_EMPLOYEE_WITH_RECIPIENT,
    SQL_PRODUCT_WITH_SUPPLIER,
    SQL_ORDERS_WITH_DETAILS,
    SQL_ORDER_BY_ID,
    SQL_ORDER_DETAILS,
    SQL_ORDER_DETAIL_PRODUCTS,
    SQL_SEARCH_CUSTOMER,
    SQL_SEARCH_PRODUCT,
];

/// One pooled connection: the drizzle handle plus, for the prepared baseline,
/// its precompiled statements.
///
/// libsql exposes no `prepare_cached` (unlike turso), so "prepared" has to mean
/// statements the target compiled once and kept. They are per connection
/// because a `libsql::Statement` is bound to the connection that made it.
struct LibsqlConn {
    db: LibsqlDb,
    statements: Option<BTreeMap<&'static str, ::libsql::Statement>>,
}

impl LibsqlConn {
    /// Run one raw query and decode its rows.
    ///
    /// The prepared baseline reuses the connection's compiled statement; the
    /// unprepared baseline compiles the SQL afresh on every call.
    ///
    /// Rows are decoded inside the cursor loop: libsql's `Row` is a view over
    /// the statement, so a row kept past the next `next()` no longer decodes.
    async fn raw_query<T>(
        &self,
        sql: &'static str,
        params: impl ::libsql::params::IntoParams,
        decode: fn(&::libsql::Row) -> LibsqlResult<T>,
    ) -> Result<Vec<T>, StatusCode> {
        let mut rows = match self.statements.as_ref().and_then(|cache| cache.get(sql)) {
            Some(stmt) => {
                // Every execution of a `Statement` shares one `sqlite3_stmt`.
                // Without a reset the previous bindings survive and `query`
                // replays them: page 2 of a paginated route comes back as page
                // 1. The pool hands out a connection exclusively, so no other
                // request can be midway through this statement.
                stmt.reset();
                stmt.query(params).await
            }
            None => self.db.conn().query(sql, params).await,
        }
        .map_err(db_err)?;

        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err)? {
            out.push(decode(&row).map_err(db_err)?);
        }
        Ok(out)
    }
}

#[derive(Clone)]
struct AppState {
    pool: AsyncResourcePool<LibsqlConn>,
    mode: LibsqlMode,
    // Table ZSTs are `Copy`; the schema handle is built once at startup.
    schema: Schema,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum LibsqlMode {
    /// drizzle-rs typed select builder.
    Drizzle,
    RawPrepared,
    RawUnprepared,
}

impl LibsqlMode {
    fn is_raw(self) -> bool {
        matches!(self, Self::RawPrepared | Self::RawUnprepared)
    }
}

async fn acquire(state: &AppState) -> Result<PooledResource<LibsqlConn>, StatusCode> {
    state.pool.acquire().await.map_err(db_err)
}

pub async fn serve(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, LibsqlMode::Drizzle).await
}

pub async fn serve_raw_prepared(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, LibsqlMode::RawPrepared).await
}

pub async fn serve_raw_unprepared(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, LibsqlMode::RawUnprepared).await
}

/// Journal mode every libsql target runs under, matching the rusqlite family.
const LIBSQL_JOURNAL_MODE: &str = "wal";

/// Set WAL and read the mode back.
///
/// libsql has no `pragma_update`/`pragma_query` (turso does), so the pragma is
/// issued as SQL. A pragma that does not apply reports success with the old
/// value still in effect, so the read-back is the only real confirmation.
async fn enable_wal(conn: &::libsql::Connection) -> Result<(), Fail> {
    let mut rows = conn
        .query("PRAGMA journal_mode = WAL", ())
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql journal_mode failed: {err}")))?;
    let observed = rows
        .next()
        .await
        .map_err(|err| {
            Fail::new(
                Code::RunFail,
                format!("libsql journal_mode read-back failed: {err}"),
            )
        })?
        .and_then(|row| row.get::<String>(0).ok());

    match observed.as_deref() {
        Some(mode) if mode.eq_ignore_ascii_case(LIBSQL_JOURNAL_MODE) => Ok(()),
        other => Err(Fail::new(
            Code::RunFail,
            format!(
                "libsql journal_mode is {other:?}, expected {LIBSQL_JOURNAL_MODE:?}; \
                 the target would benchmark a different storage engine than declared"
            ),
        )),
    }
}

/// Apply the read tuning and confirm each setting took.
///
/// Two libsql quirks are load-bearing here. A pragma that does not apply reports
/// success with the old value still in effect, so only the read-back proves
/// anything — the same reason `enable_wal` reads its mode back. And `mmap_size`
/// returns a row, so `execute` rejects it with "Execute returned rows"; it has to
/// go through `query`.
async fn apply_read_tuning(conn: &::libsql::Connection) -> Result<(), Fail> {
    conn.execute("PRAGMA temp_store = MEMORY", ())
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql pool pragmas failed: {err}")))?;
    // This family declared `query_only=ON` for a long time without anything
    // setting it, so its pooled connections were writable while the rusqlite
    // family's were not. Applying it is the fix rather than dropping the claim:
    // these connections only ever read, and the declaration is what a reader uses
    // to decide the two SQLite families are comparable.
    conn.execute("PRAGMA query_only = ON", ())
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql query_only failed: {err}")))?;
    conn.execute(&format!("PRAGMA cache_size = -{READ_CACHE_KIB}"), ())
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql cache_size failed: {err}")))?;
    read_pragma_i64(conn, &format!("PRAGMA mmap_size = {READ_MMAP_BYTES}")).await?;

    let query_only = read_pragma_i64(conn, "PRAGMA query_only").await?;
    if query_only != Some(1) {
        return Err(Fail::new(
            Code::RunFail,
            format!("libsql query_only is {query_only:?}, expected 1"),
        ));
    }
    let cache = read_pragma_i64(conn, "PRAGMA cache_size").await?;
    if cache != Some(-READ_CACHE_KIB) {
        return Err(Fail::new(
            Code::RunFail,
            format!(
                "libsql cache_size is {cache:?}, expected {}",
                -READ_CACHE_KIB
            ),
        ));
    }
    let mmap = read_pragma_i64(conn, "PRAGMA mmap_size").await?;
    if mmap != Some(READ_MMAP_BYTES) {
        return Err(Fail::new(
            Code::RunFail,
            format!(
                "libsql mmap_size is {mmap:?}, expected {READ_MMAP_BYTES}; the declared tuning \
                 would be false for this run"
            ),
        ));
    }
    Ok(())
}

async fn read_pragma_i64(conn: &::libsql::Connection, sql: &str) -> Result<Option<i64>, Fail> {
    let mut rows = conn
        .query(sql, ())
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql `{sql}` failed: {err}")))?;
    let row = rows.next().await.map_err(|err| {
        Fail::new(
            Code::RunFail,
            format!("libsql `{sql}` read-back failed: {err}"),
        )
    })?;
    Ok(row.and_then(|row| row.get::<i64>(0).ok()))
}

async fn open_connection(
    database: &::libsql::Database,
    mode: LibsqlMode,
) -> Result<LibsqlConn, Fail> {
    let conn = database
        .connect()
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql connect failed: {err}")))?;
    apply_read_tuning(&conn).await?;

    // Compile every statement now, so the first measured request of each route
    // does not pay for its own prepare.
    let statements = if mode == LibsqlMode::RawPrepared {
        let mut map = BTreeMap::new();
        for sql in RAW_SQL {
            let stmt = conn
                .prepare(sql)
                .await
                .map_err(|err| Fail::new(Code::RunFail, format!("libsql prepare failed: {err}")))?;
            map.insert(sql, stmt);
        }
        Some(map)
    } else {
        None
    };

    let (db, _) = drizzle::sqlite::libsql::Drizzle::<Schema>::new(conn);
    Ok(LibsqlConn { db, statements })
}

async fn serve_with_mode(seed: u64, mode: LibsqlMode) -> Result<ServerHandle, Fail> {
    // File-backed, like the rest of the SQLite family: an in-memory database
    // would let libsql skip the storage costs its counterparts pay, and the
    // families are ranked against each other.
    let temp_dir = tempfile::Builder::new()
        .prefix("drizzle-bench-libsql-")
        .tempdir()
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql tempdir failed: {err}")))?;
    let db_path = temp_dir.path().join("bench.sqlite3");

    let database = ::libsql::Builder::new_local(&db_path)
        .build()
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql build failed: {err}")))?;
    let conn = database
        .connect()
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql connect failed: {err}")))?;
    enable_wal(&conn).await?;
    let (db, schema) = drizzle::sqlite::libsql::Drizzle::<Schema>::new(conn);
    db.create()
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql create failed: {err}")))?;

    db.conn()
        .execute_batch(CREATE_INDEXES_SQL)
        .await
        .map_err(|err| {
            Fail::new(
                Code::RunFail,
                format!("libsql create indexes failed: {err}"),
            )
        })?;

    for stmt in seed_statements(&schema, seed) {
        db.execute(stmt)
            .await
            .map_err(|err| Fail::new(Code::RunFail, format!("libsql seed failed: {err}")))?;
    }

    // Statistics, so the planner picks the indexes just created rather than
    // guessing from rowid counts.
    db.conn()
        .execute_batch("ANALYZE;")
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("libsql analyze failed: {err}")))?;
    drop(db);

    let pool_size = configured_pool_size(SQLITE_POOL_SIZE);
    let mut resources = Vec::with_capacity(pool_size);
    for _ in 0..pool_size {
        resources.push(open_connection(&database, mode).await?);
    }

    let router = Router::new()
        .route("/stats", get(super::stats))
        .route("/customers", get(customers))
        .route("/customer-by-id", get(customer_by_id))
        .route("/employees", get(employees))
        .route("/suppliers", get(suppliers))
        .route("/supplier-by-id", get(supplier_by_id))
        .route("/products", get(products))
        .route("/employee-with-recipient", get(employee_with_recipient))
        .route("/product-with-supplier", get(product_with_supplier))
        .route("/orders-with-details", get(orders_with_details))
        .route("/order-with-details", get(order_with_details))
        .route(
            "/order-with-details-and-products",
            get(order_with_details_and_products),
        )
        .route("/search-customer", get(search_customer))
        .route("/search-product", get(search_product))
        .with_state(AppState {
            pool: AsyncResourcePool::new(resources),
            mode,
            schema: Schema::new(),
        });
    let mut handle = spawn_server(router).await?;
    handle.temp_dirs.push(temp_dir);
    Ok(handle)
}

#[debug_handler(state = AppState)]
async fn customers(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_CUSTOMERS,
                (limit as i64, offset as i64),
                customer_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectCustomer> = conn
        .db
        .select(())
        .from(schema.customer)
        .order_by([asc(schema.customer.id)])
        .limit(limit)
        .offset(offset)
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn customer_by_id(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_CUSTOMERS as i32);
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(SQL_CUSTOMER_BY_ID, [id], customer_from_row)
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectCustomer> = conn
        .db
        .select(())
        .from(schema.customer)
        .r#where(eq(schema.customer.id, id))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn employees(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<EmployeeResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_EMPLOYEES,
                (limit as i64, offset as i64),
                employee_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectEmployee> = conn
        .db
        .select(())
        .from(schema.employee)
        .order_by([asc(schema.employee.id)])
        .limit(limit)
        .offset(offset)
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn suppliers(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SupplierResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_SUPPLIERS,
                (limit as i64, offset as i64),
                supplier_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectSupplier> = conn
        .db
        .select(())
        .from(schema.supplier)
        .order_by([asc(schema.supplier.id)])
        .limit(limit)
        .offset(offset)
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn supplier_by_id(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SupplierResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_SUPPLIERS as i32);
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(SQL_SUPPLIER_BY_ID, [id], supplier_from_row)
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectSupplier> = conn
        .db
        .select(())
        .from(schema.supplier)
        .r#where(eq(schema.supplier.id, id))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn products(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_PRODUCTS,
                (limit as i64, offset as i64),
                product_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectProduct> = conn
        .db
        .select(())
        .from(schema.product)
        .order_by([asc(schema.product.id)])
        .limit(limit)
        .offset(offset)
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn employee_with_recipient(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<EmployeeWithRecipientResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_EMPLOYEES as i32);
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_EMPLOYEE_WITH_RECIPIENT,
                [id],
                employee_with_recipient_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let recipient = Employee::alias::<super::RecipientAlias>();
    let rows: Vec<EmployeeWithRecipientRow> = conn
        .db
        .select((
            schema.employee.id,
            schema.employee.last_name,
            schema.employee.first_name,
            schema.employee.title,
            schema.employee.title_of_courtesy,
            schema.employee.birth_date,
            schema.employee.hire_date,
            schema.employee.address,
            schema.employee.city,
            schema.employee.postal_code,
            schema.employee.country,
            schema.employee.home_phone,
            schema.employee.extension,
            schema.employee.notes,
            schema.employee.recipient_id,
            super::nullable(recipient.last_name),
            super::nullable(recipient.first_name),
        ))
        .from(schema.employee)
        .left_join((recipient, eq(schema.employee.recipient_id, recipient.id)))
        .r#where(eq(schema.employee.id, id))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn product_with_supplier(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductWithSupplierResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_PRODUCTS as i32);
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_PRODUCT_WITH_SUPPLIER,
                [id],
                product_with_supplier_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<ProductWithSupplierRow> = conn
        .db
        .select((
            schema.product.id,
            schema.product.name,
            schema.product.qt_per_unit,
            schema.product.unit_price,
            schema.product.units_in_stock,
            schema.product.units_on_order,
            schema.product.reorder_level,
            schema.product.discontinued,
            schema.product.supplier_id,
            schema.supplier.id,
            schema.supplier.company_name,
            schema.supplier.contact_name,
            schema.supplier.contact_title,
            schema.supplier.address,
            schema.supplier.city,
            schema.supplier.region,
            schema.supplier.postal_code,
            schema.supplier.country,
            schema.supplier.phone,
        ))
        .from(schema.product)
        .inner_join((
            schema.supplier,
            eq(schema.product.supplier_id, schema.supplier.id),
        ))
        .r#where(eq(schema.product.id, id))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn orders_with_details(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<OrderWithDetailsResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(
                SQL_ORDERS_WITH_DETAILS,
                (limit as i64, offset as i64),
                order_aggregate_from_row,
            )
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<OrderAggregateRow> = conn
        .db
        .select((
            schema.order.id,
            schema.order.shipped_date,
            schema.order.ship_name,
            schema.order.ship_city,
            schema.order.ship_country,
            alias(count(schema.detail.product_id), "products_count"),
            alias(coalesce(sum(schema.detail.quantity), 0), "quantity_sum"),
            alias(
                coalesce(sum(schema.detail.quantity * schema.detail.unit_price), 0),
                "total_price",
            ),
        ))
        .from(schema.order)
        .left_join((schema.detail, eq(schema.order.id, schema.detail.order_id)))
        .group_by(schema.order.id)
        .order_by([asc(schema.order.id)])
        .limit(limit)
        .offset(offset)
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn order_with_details(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SingleOrderWithDetailsResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_ORDERS as i32);
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        let orders = conn
            .raw_query(SQL_ORDER_BY_ID, [id], order_from_row)
            .await?;
        let details = conn
            .raw_query(SQL_ORDER_DETAILS, [id], detail_from_row)
            .await?;
        return Ok(Json(with_details(orders, details)));
    }

    let schema = state.schema;
    let orders: Vec<SelectOrder> = conn
        .db
        .select(())
        .from(schema.order)
        .r#where(eq(schema.order.id, id))
        .all()
        .await
        .map_err(db_err)?;
    let details: Vec<SelectDetail> = conn
        .db
        .select(())
        .from(schema.detail)
        .r#where(eq(schema.detail.order_id, id))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(with_details(orders, into_response(details))))
}

#[debug_handler(state = AppState)]
async fn order_with_details_and_products(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SingleOrderWithDetailsAndProductsResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_ORDERS as i32);
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        let orders = conn
            .raw_query(SQL_ORDER_BY_ID, [id], order_from_row)
            .await?;
        let details = conn
            .raw_query(SQL_ORDER_DETAIL_PRODUCTS, [id], detail_product_from_row)
            .await?;
        return Ok(Json(with_details(orders, details)));
    }

    let schema = state.schema;
    let orders: Vec<SelectOrder> = conn
        .db
        .select(())
        .from(schema.order)
        .r#where(eq(schema.order.id, id))
        .all()
        .await
        .map_err(db_err)?;
    let details: Vec<DetailWithProductRow> = conn
        .db
        .select((
            schema.detail.unit_price,
            schema.detail.quantity,
            schema.detail.discount,
            schema.detail.order_id,
            schema.detail.product_id,
            super::nullable(schema.product.name),
        ))
        .from(schema.detail)
        .left_join((
            schema.product,
            eq(schema.detail.product_id, schema.product.id),
        ))
        .r#where(eq(schema.detail.order_id, id))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(with_details(orders, into_response(details))))
}

#[debug_handler(state = AppState)]
async fn search_customer(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let pattern = format!("%{}%", params.term.as_deref().unwrap_or(""));
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(SQL_SEARCH_CUSTOMER, [pattern], customer_from_row)
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectCustomer> = conn
        .db
        .select(())
        .from(schema.customer)
        .r#where(like(schema.customer.company_name, pattern.as_str()))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}

#[debug_handler(state = AppState)]
async fn search_product(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductResponse>>, StatusCode> {
    let pattern = format!("%{}%", params.term.as_deref().unwrap_or(""));
    let conn = acquire(&state).await?;
    if state.mode.is_raw() {
        return conn
            .raw_query(SQL_SEARCH_PRODUCT, [pattern], product_from_row)
            .await
            .map(Json);
    }

    let schema = state.schema;
    let rows: Vec<SelectProduct> = conn
        .db
        .select(())
        .from(schema.product)
        .r#where(like(schema.product.name, pattern.as_str()))
        .all()
        .await
        .map_err(db_err)?;
    Ok(Json(into_response(rows)))
}
