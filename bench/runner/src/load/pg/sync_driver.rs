//! `drizzle-rs-pg-sync`: the blocking `postgres` driver behind the same pool
//! and handlers as every other target.

use super::*;
use drizzle::postgres::expr::ilike;

type PgDb = drizzle::postgres::sync::Drizzle<Schema>;

/// `postgres::Client` owns a runtime, and dropping a runtime inside an async
/// context panics, so the pool's connections are closed on their own thread.
struct PgConn(Option<PgDb>);

impl PgConn {
    fn connect(database_url: &str) -> Result<Self, String> {
        let client = ::postgres::Client::connect(database_url, ::postgres::NoTls)
            .map_err(|err| format!("postgres connect failed: {err}"))?;
        let (db, _) = PgDb::new(client);
        Ok(Self(Some(db)))
    }
}

impl Drop for PgConn {
    fn drop(&mut self) {
        if let Some(db) = self.0.take() {
            let _ = std::thread::spawn(move || drop(db)).join();
        }
    }
}

#[derive(Clone)]
struct AppState {
    dbs: super::pool::AsyncResourcePool<PgConn>,
    schema: Schema,
}

pub async fn serve(seed: u64) -> Result<ServerHandle, Fail> {
    let database_url = pg_url();
    let pool_size = super::configured_pool_size(super::POSTGRES_POOL_SIZE);
    let dbs = tokio::task::spawn_blocking(move || {
        seed_database_url(&database_url, seed)?;
        (0..pool_size)
            .map(|_| PgConn::connect(&database_url))
            .collect::<Result<Vec<_>, String>>()
    })
    .await
    .map_err(|err| Fail::new(Code::RunFail, format!("pg_sync setup panicked: {err}")))?
    .map_err(|msg| Fail::new(Code::RunFail, msg))?;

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
            dbs: super::pool::AsyncResourcePool::new(dbs),
            schema: Schema::new(),
        });
    spawn_server(router).await
}

/// Check a connection out of the pool and run `f` on a blocking thread, the way
/// the rusqlite targets do.
///
/// Only the queries run there. The JSON is encoded by the handler on the
/// server's own worker, which is where every other target pays for it.
async fn with_db<T, F>(state: &AppState, f: F) -> Result<Json<Vec<T>>, StatusCode>
where
    F: FnOnce(&mut PgDb, &Schema) -> drizzle::Result<Vec<T>> + Send + 'static,
    T: Send + 'static,
{
    let mut conn = state.dbs.acquire().await.map_err(db_err)?;
    let schema = state.schema;
    tokio::task::spawn_blocking(move || {
        let db = conn.0.as_mut().expect("connection is open until dropped");
        f(db, &schema)
    })
    .await
    .map_err(db_err)?
    .map(Json)
    .map_err(db_err)
}

/// Convert decoded rows into the response shape.
fn into_response<R, T: From<R>>(rows: Vec<R>) -> Vec<T> {
    rows.into_iter().map(T::from).collect()
}

#[debug_handler(state = AppState)]
async fn customers(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectCustomer> = db
            .select(())
            .from(schema.customer)
            .order_by([asc(schema.customer.id)])
            .limit(limit)
            .offset(offset)
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn customer_by_id(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_CUSTOMERS as i32);
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectCustomer> = db
            .select(())
            .from(schema.customer)
            .r#where(eq(schema.customer.id, id))
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn employees(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<EmployeeResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectEmployee> = db
            .select(())
            .from(schema.employee)
            .order_by([asc(schema.employee.id)])
            .limit(limit)
            .offset(offset)
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn suppliers(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SupplierResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectSupplier> = db
            .select(())
            .from(schema.supplier)
            .order_by([asc(schema.supplier.id)])
            .limit(limit)
            .offset(offset)
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn supplier_by_id(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SupplierResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_SUPPLIERS as i32);
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectSupplier> = db
            .select(())
            .from(schema.supplier)
            .r#where(eq(schema.supplier.id, id))
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn products(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectProduct> = db
            .select(())
            .from(schema.product)
            .order_by([asc(schema.product.id)])
            .limit(limit)
            .offset(offset)
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn employee_with_recipient(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<EmployeeWithRecipientResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_EMPLOYEES as i32);
    with_db(&state, move |db, schema| {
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
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn product_with_supplier(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductWithSupplierResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_PRODUCTS as i32);
    with_db(&state, move |db, schema| {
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
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn orders_with_details(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<OrderWithDetailsResponse>>, StatusCode> {
    let (limit, offset) = (params.limit_or(50), params.offset());
    with_db(&state, move |db, schema| {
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
                    coalesce(sum(schema.detail.quantity * schema.detail.unit_price), 0.0),
                    "total_price",
                ),
            ))
            .from(schema.order)
            .left_join((schema.detail, eq(schema.order.id, schema.detail.order_id)))
            .group_by(schema.order.id)
            .order_by([asc(schema.order.id)])
            .limit(limit)
            .offset(offset)
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn order_with_details(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SingleOrderWithDetailsResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_ORDERS as i32);
    with_db(&state, move |db, schema| {
        let orders: Vec<SelectOrder> = db
            .select(())
            .from(schema.order)
            .r#where(eq(schema.order.id, id))
            .all()?;
        let details: Vec<SelectDetail> = db
            .select(())
            .from(schema.detail)
            .r#where(eq(schema.detail.order_id, id))
            .all()?;
        let details: Vec<OrderDetailResponse> = into_response(details);
        Ok(orders
            .into_iter()
            .map(|order| SingleOrderWithDetailsResponse::new(order, details.clone()))
            .collect())
    })
    .await
}

#[debug_handler(state = AppState)]
async fn order_with_details_and_products(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<SingleOrderWithDetailsAndProductsResponse>>, StatusCode> {
    let id = params.user_id(super::SEED_ORDERS as i32);
    with_db(&state, move |db, schema| {
        let orders: Vec<SelectOrder> = db
            .select(())
            .from(schema.order)
            .r#where(eq(schema.order.id, id))
            .all()?;
        let details: Vec<DetailWithProductRow> = db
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
            .all()?;
        let details: Vec<OrderDetailProductResponse> = into_response(details);
        Ok(orders
            .into_iter()
            .map(|order| SingleOrderWithDetailsAndProductsResponse::new(order, details.clone()))
            .collect())
    })
    .await
}

#[debug_handler(state = AppState)]
async fn search_customer(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<CustomerResponse>>, StatusCode> {
    let pattern = format!("%{}%", params.term.as_deref().unwrap_or(""));
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectCustomer> = db
            .select(())
            .from(schema.customer)
            .r#where(ilike(schema.customer.company_name, pattern.as_str()))
            .all()?;
        Ok(into_response(rows))
    })
    .await
}

#[debug_handler(state = AppState)]
async fn search_product(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<Vec<ProductResponse>>, StatusCode> {
    let pattern = format!("%{}%", params.term.as_deref().unwrap_or(""));
    with_db(&state, move |db, schema| {
        let rows: Vec<SelectProduct> = db
            .select(())
            .from(schema.product)
            .r#where(ilike(schema.product.name, pattern.as_str()))
            .all()?;
        Ok(into_response(rows))
    })
    .await
}
