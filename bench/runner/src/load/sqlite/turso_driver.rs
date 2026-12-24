//! turso benchmark targets.
//!
//! Every turso target answers `/orders-with-details` with an order page plus a
//! range fetch summed in Rust, not one `GROUP BY`: toasty, in the same family,
//! can express nothing else. The specs' `sql_variant` says so.

use super::*;
use ::turso::Result as TursoResult;
use drizzle::core::expr::{and, gte, lte};
use std::collections::BTreeMap;
use std::path::Path;

const TURSO_POOL_SIZE: usize = 4;

/// Journal mode every turso target runs under.
///
/// turso's MVCC engine is what the project is actually shipping, so measuring
/// the legacy journal would benchmark a mode nobody runs. The mode is a
/// persistent property of the file, so setting it once on the setup connection
/// covers the pooled connections opened afterwards.
const TURSO_JOURNAL_MODE: &str = "mvcc";

/// `temp_store = MEMORY` reads back as SQLite's numeric code for it.
const TEMP_STORE_MEMORY: i64 = 2;

async fn apply_read_tuning(conn: &::turso::Connection) -> Result<(), Fail> {
    // This family declared `temp_store=MEMORY` for a long time without anything
    // setting it. Applying it is the fix rather than dropping the claim: the
    // other embedded families all run with it, and the declaration is what a
    // reader uses to decide the three are comparable.
    conn.pragma_update("temp_store", "MEMORY".to_string())
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso temp_store failed: {err}")))?;
    conn.pragma_update("cache_size", format!("-{READ_CACHE_KIB}"))
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso cache_size failed: {err}")))?;

    // Same reason as `enable_mvcc`: a pragma that does not apply is reported as
    // success with the old value still in effect.
    expect_pragma(conn, "temp_store", TEMP_STORE_MEMORY).await?;
    expect_pragma(conn, "cache_size", -READ_CACHE_KIB).await?;
    Ok(())
}

async fn expect_pragma(conn: &::turso::Connection, name: &str, want: i64) -> Result<(), Fail> {
    let mut observed = None;
    conn.pragma_query(name, |row| {
        if observed.is_none() {
            observed = row.get::<i64>(0).ok();
        }
        Ok(())
    })
    .await
    .map_err(|err| {
        Fail::new(
            Code::RunFail,
            format!("turso {name} read-back failed: {err}"),
        )
    })?;

    if observed != Some(want) {
        return Err(Fail::new(
            Code::RunFail,
            format!(
                "turso {name} is {observed:?}, expected {want}; the declared tuning would be \
                 false for this run"
            ),
        ));
    }
    Ok(())
}

async fn enable_mvcc(conn: &::turso::Connection) -> Result<(), Fail> {
    conn.pragma_update("journal_mode", format!("'{TURSO_JOURNAL_MODE}'"))
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso journal_mode failed: {err}")))?;

    // A pragma that does not apply is reported as success with the old value
    // still in effect, so the read-back is the only real confirmation.
    let mut observed = None;
    conn.pragma_query("journal_mode", |row| {
        if observed.is_none() {
            observed = row.get::<String>(0).ok();
        }
        Ok(())
    })
    .await
    .map_err(|err| {
        Fail::new(
            Code::RunFail,
            format!("turso journal_mode read-back failed: {err}"),
        )
    })?;

    match observed.as_deref() {
        Some(mode) if mode.eq_ignore_ascii_case(TURSO_JOURNAL_MODE) => Ok(()),
        other => Err(Fail::new(
            Code::RunFail,
            format!(
                "turso journal_mode is {other:?}, expected {TURSO_JOURNAL_MODE:?}; \
                 the target would benchmark a different storage engine than declared"
            ),
        )),
    }
}

row_decoders!(::turso::Row, TursoResult);

const SQL_ORDER_HEADERS: &str = "SELECT id, shipped_date, ship_name, ship_city, ship_country FROM orders ORDER BY id LIMIT ?1 OFFSET ?2";
const SQL_ORDER_DETAILS_IN_RANGE: &str = "SELECT order_id, product_id, quantity, unit_price FROM order_details WHERE order_id >= ?1 AND order_id <= ?2";

type OrderHeaderRow = (i32, Option<i64>, String, String, String);

type DetailAggregateRow = (i32, i32, i32, f64);

fn order_header_from_row(row: &::turso::Row) -> TursoResult<OrderHeaderRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

fn detail_aggregate_from_row(row: &::turso::Row) -> TursoResult<DetailAggregateRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

/// Fold the detail rows of an id range into per-order aggregates.
fn aggregate_details(details: Vec<DetailAggregateRow>) -> BTreeMap<i32, (i32, f64, f64)> {
    let mut aggregates: BTreeMap<i32, (i32, f64, f64)> = BTreeMap::new();
    for (order_id, _product_id, quantity, unit_price) in details {
        let entry = aggregates.entry(order_id).or_insert((0, 0.0, 0.0));
        entry.0 += 1;
        entry.1 += f64::from(quantity);
        entry.2 += f64::from(quantity) * unit_price;
    }
    aggregates
}

fn order_with_details_response(
    header: OrderHeaderRow,
    aggregates: &BTreeMap<i32, (i32, f64, f64)>,
) -> OrderWithDetailsResponse {
    let (id, shipped_date, ship_name, ship_city, ship_country) = header;
    let (products_count, quantity_sum, total_price) =
        aggregates.get(&id).copied().unwrap_or_default();
    OrderWithDetailsResponse {
        id,
        shipped_date,
        ship_name,
        ship_city,
        ship_country,
        products_count,
        quantity_sum,
        total_price,
    }
}

type TursoDb = drizzle::sqlite::turso::Drizzle<Schema>;

/// One pooled connection.
struct TursoConn {
    db: TursoDb,
    mode: TursoMode,
}

impl TursoConn {
    /// Run one raw query and decode its rows. The prepared baseline goes through
    /// the driver's statement cache, as drizzle does; the unprepared one compiles
    /// the SQL afresh on every call.
    async fn raw_query<T>(
        &self,
        sql: &'static str,
        params: impl ::turso::IntoParams,
        decode: fn(&::turso::Row) -> TursoResult<T>,
    ) -> Result<Vec<T>, StatusCode> {
        let conn = self.db.conn();
        let mut rows = if self.mode == TursoMode::RawPrepared {
            let mut stmt = conn.prepare_cached(sql).await.map_err(db_err)?;
            stmt.query(params).await
        } else {
            conn.query(sql, params).await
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
    pool: AsyncResourcePool<TursoConn>,
    mode: TursoMode,
    // Table ZSTs are `Copy`; the schema handle is built once at startup.
    schema: Schema,
}

async fn acquire(state: &AppState) -> Result<PooledResource<TursoConn>, StatusCode> {
    state.pool.acquire().await.map_err(db_err)
}

pub async fn serve(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, TursoMode::Drizzle).await
}

pub async fn serve_raw_prepared(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, TursoMode::RawPrepared).await
}

pub async fn serve_raw_unprepared(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, TursoMode::RawUnprepared).await
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TursoMode {
    Drizzle,
    RawPrepared,
    RawUnprepared,
}

impl TursoMode {
    fn is_raw(self) -> bool {
        matches!(self, Self::RawPrepared | Self::RawUnprepared)
    }
}

async fn open_database(path: &Path) -> Result<::turso::Database, Fail> {
    let path = path
        .to_str()
        .ok_or_else(|| Fail::new(Code::RunFail, "turso database path is not utf-8"))?;
    ::turso::Builder::new_local(path)
        .build()
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso build failed: {err}")))
}

fn connect(database: &::turso::Database) -> Result<::turso::Connection, Fail> {
    database
        .connect()
        .map_err(|err| Fail::new(Code::RunFail, format!("turso connect failed: {err}")))
}

/// Create and seed the turso database file at `path`.
///
/// Shared by the built-in turso targets and the `seed-turso` subcommand the
/// external toasty target shells out to. The connection is closed before
/// returning so another process can open the finished file.
pub(in crate::load) async fn create_and_seed(path: &Path, seed: u64) -> Result<(), Fail> {
    let database = open_database(path).await?;
    let conn = connect(&database)?;
    enable_mvcc(&conn).await?;
    let (db, schema) = drizzle::sqlite::turso::Drizzle::<Schema>::new(conn);
    db.create()
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso create failed: {err}")))?;
    db.conn()
        .execute_batch(CREATE_INDEXES_SQL)
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso create indexes failed: {err}")))?;

    for stmt in seed_statements(&schema, seed) {
        db.execute(stmt)
            .await
            .map_err(|err| Fail::new(Code::RunFail, format!("turso seed failed: {err}")))?;
    }

    // Statistics, so the planner picks the indexes just created rather than
    // guessing from rowid counts.
    db.conn()
        .execute_batch("ANALYZE;")
        .await
        .map_err(|err| Fail::new(Code::RunFail, format!("turso analyze failed: {err}")))
}

async fn serve_with_mode(seed: u64, mode: TursoMode) -> Result<ServerHandle, Fail> {
    // File-backed, like the rusqlite family: an in-memory database would let
    // the embedded turso targets skip the storage costs their SQLite
    // counterparts pay, and the two families are ranked against each other.
    let temp_dir = tempfile::Builder::new()
        .prefix("drizzle-bench-turso-")
        .tempdir()
        .map_err(|err| Fail::new(Code::RunFail, format!("turso tempdir failed: {err}")))?;
    let db_path = temp_dir.path().join("bench.sqlite3");
    create_and_seed(&db_path, seed).await?;

    let database = open_database(&db_path).await?;
    let pool_size = super::configured_pool_size(TURSO_POOL_SIZE);
    let mut connections = Vec::with_capacity(pool_size);
    for _ in 0..pool_size {
        let conn = connect(&database)?;
        apply_read_tuning(&conn).await?;
        let (db, _) = drizzle::sqlite::turso::Drizzle::<Schema>::new(conn);
        connections.push(TursoConn { db, mode });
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
            pool: AsyncResourcePool::new(connections),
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
    let schema = state.schema;

    // One page of orders, then the detail rows of its id range, summed below.
    let orders: Vec<OrderHeaderRow> = if state.mode.is_raw() {
        conn.raw_query(
            SQL_ORDER_HEADERS,
            (limit as i64, offset as i64),
            order_header_from_row,
        )
        .await?
    } else {
        conn.db
            .select((
                schema.order.id,
                schema.order.shipped_date,
                schema.order.ship_name,
                schema.order.ship_city,
                schema.order.ship_country,
            ))
            .from(schema.order)
            .order_by([asc(schema.order.id)])
            .limit(limit)
            .offset(offset)
            .all()
            .await
            .map_err(db_err)?
    };
    let (Some(first), Some(last)) = (orders.first(), orders.last()) else {
        return Ok(Json(Vec::new()));
    };
    let (min_id, max_id) = (first.0, last.0);

    let details: Vec<DetailAggregateRow> = if state.mode.is_raw() {
        conn.raw_query(
            SQL_ORDER_DETAILS_IN_RANGE,
            (min_id, max_id),
            detail_aggregate_from_row,
        )
        .await?
    } else {
        conn.db
            .select((
                schema.detail.order_id,
                schema.detail.product_id,
                schema.detail.quantity,
                schema.detail.unit_price,
            ))
            .from(schema.detail)
            .r#where(and(
                gte(schema.detail.order_id, min_id),
                lte(schema.detail.order_id, max_id),
            ))
            .all()
            .await
            .map_err(db_err)?
    };

    let aggregates = aggregate_details(details);
    Ok(Json(
        orders
            .into_iter()
            .map(|header| order_with_details_response(header, &aggregates))
            .collect(),
    ))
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
