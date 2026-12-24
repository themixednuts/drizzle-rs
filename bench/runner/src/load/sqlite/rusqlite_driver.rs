//! rusqlite benchmark targets.

use super::*;
use ::rusqlite::Result as SqliteResult;
use std::path::Path;

type SqliteDb = drizzle::sqlite::rusqlite::Drizzle<Schema>;

row_decoders!(::rusqlite::Row<'_>, SqliteResult);
order_aggregate_decoder!(::rusqlite::Row<'_>, SqliteResult);

#[derive(Clone)]
struct AppState {
    db: AsyncResourcePool<SqliteDb>,
    mode: SqliteMode,
    // Table ZSTs are `Copy`, so the schema handle is hoisted out of the request
    // path instead of being rebuilt per request.
    schema: Schema,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SqliteMode {
    /// drizzle-rs typed select builder.
    DrizzleSelect,
    /// drizzle-rs relational query API (`db.query(..).with(..)`).
    DrizzleQuery,
    RusqlitePrepared,
    RusqliteUnprepared,
}

// ---------------------------------------------------------------------------
// Server entry point
// ---------------------------------------------------------------------------

pub async fn serve_select(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, SqliteMode::DrizzleSelect).await
}

pub async fn serve_query(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, SqliteMode::DrizzleQuery).await
}

pub async fn serve_raw_rusqlite_prepared(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, SqliteMode::RusqlitePrepared).await
}

pub async fn serve_raw_rusqlite_unprepared(seed: u64) -> Result<ServerHandle, Fail> {
    serve_with_mode(seed, SqliteMode::RusqliteUnprepared).await
}

/// Build the Northwind schema at `path` and seed it deterministically.
///
/// Shared by the built-in rusqlite targets and by the `seed-sqlite`
/// subcommand that the external SQLite targets shell out to, so every
/// SQLite-family target measures byte-identical data. The connection is closed
/// before returning so another process can open the finished file.
pub(in crate::load) fn create_and_seed(path: &Path, seed: u64) -> Result<(), Fail> {
    let seed_conn = ::rusqlite::Connection::open(path)
        .map_err(|err| Fail::new(Code::RunFail, format!("sqlite open failed: {err}")))?;
    // WAL is a persistent property of the file, so targets that attach to the
    // finished database inherit the journal mode set here.
    seed_conn
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;",
        )
        .map_err(|err| Fail::new(Code::RunFail, format!("sqlite pragmas failed: {err}")))?;
    let (db, schema) = drizzle::sqlite::rusqlite::Drizzle::<Schema>::new(seed_conn);

    // Create tables via drizzle
    db.create()
        .map_err(|err| Fail::new(Code::RunFail, format!("sqlite create failed: {err}")))?;

    db.conn().execute_batch(CREATE_INDEXES_SQL).map_err(|err| {
        Fail::new(
            Code::RunFail,
            format!("sqlite create indexes failed: {err}"),
        )
    })?;

    for stmt in seed_statements(&schema, seed) {
        db.execute(stmt)
            .map_err(|err| Fail::new(Code::RunFail, format!("sqlite seed failed: {err}")))?;
    }

    // Without statistics every target plans the same queries from rowid
    // guesses; the ORM comparison would then be measuring plan luck rather
    // than driver overhead.
    db.conn()
        .execute_batch("ANALYZE;")
        .map_err(|err| Fail::new(Code::RunFail, format!("sqlite analyze failed: {err}")))?;

    drop(db);
    Ok(())
}

async fn serve_with_mode(seed: u64, mode: SqliteMode) -> Result<ServerHandle, Fail> {
    if cfg!(feature = "libsql") {
        eprintln!(
            "warning: this build links libSQL's fork of SQLite in place of rusqlite's; \
             measure the rusqlite family with a runner built without --features libsql"
        );
    }

    let temp_dir = tempfile::Builder::new()
        .prefix("drizzle-bench-sqlite-")
        .tempdir()
        .map_err(|err| Fail::new(Code::RunFail, format!("sqlite tempdir failed: {err}")))?;
    let db_path = temp_dir.path().join("bench.sqlite3");
    let pool_size = configured_pool_size(SQLITE_POOL_SIZE);

    let resources = tokio::task::spawn_blocking({
        let db_path = db_path.clone();
        move || -> Result<Vec<SqliteDb>, Fail> {
            create_and_seed(&db_path, seed)?;

            let mut resources = Vec::with_capacity(pool_size);
            for _ in 0..pool_size {
                resources.push(open_sqlite_db(&db_path, mode)?);
            }
            Ok(resources)
        }
    })
    .await
    .map_err(|err| Fail::new(Code::RunFail, format!("sqlite setup panicked: {err}")))??;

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
            db: AsyncResourcePool::new(resources),
            mode,
            schema: Schema::new(),
        });
    let mut handle = spawn_server(router).await?;
    handle.temp_dirs.push(temp_dir);
    Ok(handle)
}

fn open_sqlite_db(path: &Path, mode: SqliteMode) -> Result<SqliteDb, Fail> {
    let conn = ::rusqlite::Connection::open(path)
        .map_err(|err| Fail::new(Code::RunFail, format!("sqlite pool open failed: {err}")))?;
    conn.execute_batch(&format!(
        "PRAGMA query_only = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -{READ_CACHE_KIB};
         PRAGMA mmap_size = {READ_MMAP_BYTES};",
    ))
    .map_err(|err| Fail::new(Code::RunFail, format!("sqlite pool pragmas failed: {err}")))?;
    verify_read_tuning(&conn)?;
    if mode == SqliteMode::RusqliteUnprepared {
        conn.set_prepared_statement_cache_capacity(0);
    }
    Ok(drizzle::sqlite::rusqlite::Drizzle::<Schema>::new(conn).0)
}

/// Confirm the engine honoured the tuning rather than trusting that it did.
///
/// SQLite reports success for a pragma it clamps or ignores — `mmap_size` in
/// particular is capped by the compile-time `SQLITE_MAX_MMAP_SIZE` and is 0 in a
/// build without mmap support. Every target spec in these families *declares*
/// this tuning to the reader, so a silent clamp would publish a claim about the
/// run that is not true of it. Fail instead.
fn verify_read_tuning(conn: &::rusqlite::Connection) -> Result<(), Fail> {
    let read = |pragma: &str| -> Result<i64, Fail> {
        conn.query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
            .map_err(|err| Fail::new(Code::RunFail, format!("sqlite {pragma} readback: {err}")))
    };

    let cache = read("cache_size")?;
    if cache != -READ_CACHE_KIB {
        return Err(Fail::new(
            Code::RunFail,
            format!("sqlite cache_size is {cache}, expected -{READ_CACHE_KIB}"),
        ));
    }

    let mmap = read("mmap_size")?;
    if mmap != READ_MMAP_BYTES {
        return Err(Fail::new(
            Code::RunFail,
            format!(
                "sqlite mmap_size is {mmap}, expected {READ_MMAP_BYTES}; the build caps or \
                 disables mmap, so the declared tuning would be false for this run"
            ),
        ));
    }

    Ok(())
}

/// Check a connection out of the pool and run `f` on a blocking thread.
///
/// rusqlite is synchronous: running it inline on a tokio worker stalls the
/// whole reactor, and with `BENCH_WORKERS=1` (the declared fairness setting)
/// that serialises every in-flight request behind one query.
async fn with_db<T, F>(state: &AppState, f: F) -> Result<T, StatusCode>
where
    F: FnOnce(&SqliteDb, &Schema) -> Result<T, StatusCode> + Send + 'static,
    T: Send + 'static,
{
    let db: PooledResource<SqliteDb> = state
        .db
        .acquire()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let schema = state.schema;
    tokio::task::spawn_blocking(move || f(&db, &schema))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

// ---------------------------------------------------------------------------
// Route handlers — one per endpoint, dispatching on the target's mode
// ---------------------------------------------------------------------------

// GET /customers?limit=50&offset=0
#[debug_handler(state = AppState)]
async fn customers(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let (limit, offset, mode) = (params.limit_or(50), params.offset(), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.customer)
            .order_by([asc(schema.customer.id)])
            .limit(limit)
            .offset(offset)
            .all::<SelectCustomer, _>()
            .map_err(db_err)?
            .into_iter()
            .map(CustomerResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.customer)
            .order_by(asc(schema.customer.id))
            .limit(limit)
            .offset(offset)
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(CustomerResponse::from)
            .collect()),
        _ => raw_query(
            db,
            SQL_CUSTOMERS,
            &[&(limit as i64), &(offset as i64)],
            customer_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /customer-by-id?id=1
#[debug_handler(state = AppState)]
async fn customer_by_id(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let (id, mode) = (params.user_id(super::SEED_CUSTOMERS as i32), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.customer)
            .r#where(eq(schema.customer.id, id))
            .all::<SelectCustomer, _>()
            .map_err(db_err)?
            .into_iter()
            .map(CustomerResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.customer)
            .r#where(eq(schema.customer.id, id))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(CustomerResponse::from)
            .collect()),
        _ => raw_query(db, SQL_CUSTOMER_BY_ID, &[&id], customer_from_row),
    })
    .await
    .map(Json)
}

// GET /employees?limit=20&offset=0
#[debug_handler(state = AppState)]
async fn employees(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<EmployeeResponse>>, StatusCode> {
    let (limit, offset, mode) = (params.limit_or(50), params.offset(), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.employee)
            .order_by([asc(schema.employee.id)])
            .limit(limit)
            .offset(offset)
            .all::<SelectEmployee, _>()
            .map_err(db_err)?
            .into_iter()
            .map(EmployeeResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.employee)
            .order_by(asc(schema.employee.id))
            .limit(limit)
            .offset(offset)
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(EmployeeResponse::from)
            .collect()),
        _ => raw_query(
            db,
            SQL_EMPLOYEES,
            &[&(limit as i64), &(offset as i64)],
            employee_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /suppliers?limit=50&offset=0
#[debug_handler(state = AppState)]
async fn suppliers(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SupplierResponse>>, StatusCode> {
    let (limit, offset, mode) = (params.limit_or(50), params.offset(), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.supplier)
            .order_by([asc(schema.supplier.id)])
            .limit(limit)
            .offset(offset)
            .all::<SelectSupplier, _>()
            .map_err(db_err)?
            .into_iter()
            .map(SupplierResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.supplier)
            .order_by(asc(schema.supplier.id))
            .limit(limit)
            .offset(offset)
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(SupplierResponse::from)
            .collect()),
        _ => raw_query(
            db,
            SQL_SUPPLIERS,
            &[&(limit as i64), &(offset as i64)],
            supplier_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /supplier-by-id?id=1
#[debug_handler(state = AppState)]
async fn supplier_by_id(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SupplierResponse>>, StatusCode> {
    let (id, mode) = (params.user_id(super::SEED_SUPPLIERS as i32), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.supplier)
            .r#where(eq(schema.supplier.id, id))
            .all::<SelectSupplier, _>()
            .map_err(db_err)?
            .into_iter()
            .map(SupplierResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.supplier)
            .r#where(eq(schema.supplier.id, id))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(SupplierResponse::from)
            .collect()),
        _ => raw_query(db, SQL_SUPPLIER_BY_ID, &[&id], supplier_from_row),
    })
    .await
    .map(Json)
}

// GET /products?limit=50&offset=0
#[debug_handler(state = AppState)]
async fn products(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductResponse>>, StatusCode> {
    let (limit, offset, mode) = (params.limit_or(50), params.offset(), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.product)
            .order_by([asc(schema.product.id)])
            .limit(limit)
            .offset(offset)
            .all::<SelectProduct, _>()
            .map_err(db_err)?
            .into_iter()
            .map(ProductResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.product)
            .order_by(asc(schema.product.id))
            .limit(limit)
            .offset(offset)
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(ProductResponse::from)
            .collect()),
        _ => raw_query(
            db,
            SQL_PRODUCTS,
            &[&(limit as i64), &(offset as i64)],
            product_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /employee-with-recipient?id=1 — employees LEFT JOIN themselves.
#[debug_handler(state = AppState)]
async fn employee_with_recipient(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<EmployeeWithRecipientResponse>>, StatusCode> {
    let (id, mode) = (params.user_id(super::SEED_EMPLOYEES as i32), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => {
            let recipient = Employee::alias::<super::RecipientAlias>();
            let rows: Vec<EmployeeWithRecipientRow> = db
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
                .map_err(db_err)?;
            Ok(into_response(rows))
        }
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.employee)
            .with(schema.employee.recipient())
            .r#where(eq(schema.employee.id, id))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(|row| {
                let recipient = row.recipient;
                let employee = row.inner;
                EmployeeWithRecipientResponse {
                    recipient_last_name: recipient.as_ref().map(|r| r.last_name.clone()),
                    recipient_first_name: recipient.and_then(|r| r.first_name),
                    id: employee.id,
                    last_name: employee.last_name,
                    first_name: employee.first_name,
                    title: employee.title,
                    title_of_courtesy: employee.title_of_courtesy,
                    birth_date: employee.birth_date,
                    hire_date: employee.hire_date,
                    address: employee.address,
                    city: employee.city,
                    postal_code: employee.postal_code,
                    country: employee.country,
                    home_phone: employee.home_phone,
                    extension: employee.extension,
                    notes: employee.notes,
                    recipient_id: employee.recipient_id,
                }
            })
            .collect()),
        _ => raw_query(
            db,
            SQL_EMPLOYEE_WITH_RECIPIENT,
            &[&id],
            employee_with_recipient_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /product-with-supplier?id=1 — products INNER JOIN suppliers.
#[debug_handler(state = AppState)]
async fn product_with_supplier(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductWithSupplierResponse>>, StatusCode> {
    let (id, mode) = (params.user_id(super::SEED_PRODUCTS as i32), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => {
            let rows: Vec<ProductWithSupplierRow> = db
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
                .map_err(db_err)?;
            Ok(into_response(rows))
        }
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.product)
            .with(schema.product.supplier())
            .r#where(eq(schema.product.id, id))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(|row| {
                let supplier = SupplierResponse::from(row.supplier);
                let product = row.inner;
                ProductWithSupplierResponse {
                    id: product.id,
                    name: product.name,
                    qt_per_unit: product.qt_per_unit,
                    unit_price: product.unit_price,
                    units_in_stock: product.units_in_stock,
                    units_on_order: product.units_on_order,
                    reorder_level: product.reorder_level,
                    discontinued: product.discontinued,
                    supplier_id: product.supplier_id,
                    supplier,
                }
            })
            .collect()),
        _ => raw_query(
            db,
            SQL_PRODUCT_WITH_SUPPLIER,
            &[&id],
            product_with_supplier_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /orders-with-details?limit=50&offset=0 — per-order detail aggregates.
#[debug_handler(state = AppState)]
async fn orders_with_details(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<OrderWithDetailsResponse>>, StatusCode> {
    let (limit, offset, mode) = (params.limit_or(50), params.offset(), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => {
            let rows: Vec<OrderAggregateRow> = db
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
                .map_err(db_err)?;
            Ok(into_response(rows))
        }
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.order)
            .with(schema.order.details())
            .order_by(asc(schema.order.id))
            .limit(limit)
            .offset(offset)
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(|row| {
                let details = row.details;
                let order = row.inner;
                OrderWithDetailsResponse {
                    id: order.id,
                    shipped_date: order.shipped_date,
                    ship_name: order.ship_name,
                    ship_city: order.ship_city,
                    ship_country: order.ship_country,
                    products_count: details.len() as i32,
                    quantity_sum: details.iter().map(|d| f64::from(d.quantity)).sum(),
                    total_price: details
                        .iter()
                        .map(|d| f64::from(d.quantity) * d.unit_price)
                        .sum(),
                }
            })
            .collect()),
        _ => raw_query(
            db,
            SQL_ORDERS_WITH_DETAILS,
            &[&(limit as i64), &(offset as i64)],
            order_aggregate_from_row,
        ),
    })
    .await
    .map(Json)
}

// GET /order-with-details?id=1
#[debug_handler(state = AppState)]
async fn order_with_details(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SingleOrderWithDetailsResponse>>, StatusCode> {
    let (id, mode) = (params.user_id(super::SEED_ORDERS as i32), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => {
            let orders: Vec<SelectOrder> = db
                .select(())
                .from(schema.order)
                .r#where(eq(schema.order.id, id))
                .all()
                .map_err(db_err)?;
            let details: Vec<SelectDetail> = db
                .select(())
                .from(schema.detail)
                .r#where(eq(schema.detail.order_id, id))
                .all()
                .map_err(db_err)?;
            Ok(with_details(orders, into_response(details)))
        }
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.order)
            .with(schema.order.details())
            .r#where(eq(schema.order.id, id))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(|row| {
                let details = row.details.into_iter().map(OrderDetailResponse::from);
                SingleOrderResponse::new(row.inner, details.collect())
            })
            .collect()),
        _ => {
            let orders = raw_query(db, SQL_ORDER_BY_ID, &[&id], order_from_row)?;
            let details = raw_query(db, SQL_ORDER_DETAILS, &[&id], detail_from_row)?;
            Ok(with_details(orders, details))
        }
    })
    .await
    .map(Json)
}

// GET /order-with-details-and-products?id=1
#[debug_handler(state = AppState)]
async fn order_with_details_and_products(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SingleOrderWithDetailsAndProductsResponse>>, StatusCode> {
    let (id, mode) = (params.user_id(super::SEED_ORDERS as i32), state.mode);
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => {
            let orders: Vec<SelectOrder> = db
                .select(())
                .from(schema.order)
                .r#where(eq(schema.order.id, id))
                .all()
                .map_err(db_err)?;
            let rows: Vec<DetailWithProductRow> = db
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
                .map_err(db_err)?;
            Ok(with_details(orders, into_response(rows)))
        }
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.order)
            .with(schema.order.details().with(schema.detail.product()))
            .r#where(eq(schema.order.id, id))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(|row| {
                let details = row
                    .details
                    .into_iter()
                    .map(|detail| {
                        let product_name = detail.product.name;
                        let detail = detail.inner;
                        OrderDetailProductResponse {
                            unit_price: detail.unit_price,
                            quantity: detail.quantity,
                            discount: detail.discount,
                            order_id: detail.order_id,
                            product_id: detail.product_id,
                            product_name,
                        }
                    })
                    .collect();
                SingleOrderResponse::new(row.inner, details)
            })
            .collect()),
        _ => {
            let orders = raw_query(db, SQL_ORDER_BY_ID, &[&id], order_from_row)?;
            let details = raw_query(
                db,
                SQL_ORDER_DETAIL_PRODUCTS,
                &[&id],
                detail_product_from_row,
            )?;
            Ok(with_details(orders, details))
        }
    })
    .await
    .map(Json)
}

// GET /search-customer?term=er
#[debug_handler(state = AppState)]
async fn search_customer(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let pattern = format!("%{}%", params.term.as_deref().unwrap_or(""));
    let mode = state.mode;
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.customer)
            .r#where(like(schema.customer.company_name, pattern.as_str()))
            .all::<SelectCustomer, _>()
            .map_err(db_err)?
            .into_iter()
            .map(CustomerResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.customer)
            .r#where(like(schema.customer.company_name, pattern.as_str()))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(CustomerResponse::from)
            .collect()),
        _ => raw_query(db, SQL_SEARCH_CUSTOMER, &[&pattern], customer_from_row),
    })
    .await
    .map(Json)
}

// GET /search-product?term=er
#[debug_handler(state = AppState)]
async fn search_product(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductResponse>>, StatusCode> {
    let pattern = format!("%{}%", params.term.as_deref().unwrap_or(""));
    let mode = state.mode;
    with_db(&state, move |db, schema| match mode {
        SqliteMode::DrizzleSelect => Ok(db
            .select(())
            .from(schema.product)
            .r#where(like(schema.product.name, pattern.as_str()))
            .all::<SelectProduct, _>()
            .map_err(db_err)?
            .into_iter()
            .map(ProductResponse::from)
            .collect()),
        SqliteMode::DrizzleQuery => Ok(db
            .query(schema.product)
            .r#where(like(schema.product.name, pattern.as_str()))
            .find_many()
            .map_err(db_err)?
            .into_iter()
            .map(ProductResponse::from)
            .collect()),
        _ => raw_query(db, SQL_SEARCH_PRODUCT, &[&pattern], product_from_row),
    })
    .await
    .map(Json)
}

// ---------------------------------------------------------------------------
// Raw rusqlite baselines
// ---------------------------------------------------------------------------

/// Run one cached-prepared query and collect its rows.
///
/// `prepare_cached` is the whole point of the prepared baseline; the unprepared
/// baseline gets the same call path with the connection's statement cache
/// capacity set to zero.
fn raw_query<T>(
    db: &SqliteDb,
    sql: &str,
    params: &[&dyn ::rusqlite::ToSql],
    decode: fn(&::rusqlite::Row<'_>) -> SqliteResult<T>,
) -> Result<Vec<T>, StatusCode> {
    let conn = db.conn();
    let mut stmt = conn.prepare_cached(sql).map_err(db_err)?;
    let rows = stmt
        .query_map(params, decode)
        .map_err(db_err)?
        .collect::<::rusqlite::Result<Vec<T>>>()
        .map_err(db_err)?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The declared tuning is only honest if the engine actually applied it, and
    /// `mmap_size` is the one that can silently come back clamped — it is capped
    /// by `SQLITE_MAX_MMAP_SIZE` and reports 0 in a build without mmap. This runs
    /// on every platform the SQLite family is measured on, so a build that cannot
    /// honour the declaration fails here rather than publishing it as fact.
    #[test]
    fn a_pooled_connection_honours_the_declared_read_tuning() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("tuning.db");
        ::rusqlite::Connection::open(&path)
            .expect("create db")
            .execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY)")
            .expect("seed schema");

        let conn = ::rusqlite::Connection::open(&path).expect("reopen");
        conn.execute_batch(&format!(
            "PRAGMA query_only = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -{READ_CACHE_KIB};
             PRAGMA mmap_size = {READ_MMAP_BYTES};",
        ))
        .expect("apply pragmas");

        verify_read_tuning(&conn).expect("engine honoured the declared read tuning");
    }
}
