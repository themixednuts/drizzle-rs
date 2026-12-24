//! SQLx: hand-written SQL with `query_as`. Statements are prepared once per
//! connection and cached by the driver.

use crate::responses::*;
use crate::{
    DynError, QueryParams, Rows, SEED_CUSTOMERS, SEED_EMPLOYEES, SEED_ORDERS, SEED_PRODUCTS,
    SEED_SUPPLIERS, internal_error,
};
use axum::extract::{Query, State};
use axum::{Json, Router};
use sqlx::ConnectOptions;
use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};

const SELECT_CUSTOMERS: &str = "\
SELECT id, company_name, contact_name, contact_title, address, city, postal_code, region, country, phone, fax
FROM customers ORDER BY id LIMIT $1 OFFSET $2";
const SELECT_CUSTOMER_BY_ID: &str = "\
SELECT id, company_name, contact_name, contact_title, address, city, postal_code, region, country, phone, fax
FROM customers WHERE id = $1";
const SELECT_EMPLOYEES: &str = "\
SELECT id, last_name, first_name, title, title_of_courtesy, birth_date, hire_date, address, city, postal_code, country, home_phone, extension, notes, recipient_id
FROM employees ORDER BY id LIMIT $1 OFFSET $2";
const SELECT_SUPPLIERS: &str = "\
SELECT id, company_name, contact_name, contact_title, address, city, region, postal_code, country, phone
FROM suppliers ORDER BY id LIMIT $1 OFFSET $2";
const SELECT_SUPPLIER_BY_ID: &str = "\
SELECT id, company_name, contact_name, contact_title, address, city, region, postal_code, country, phone
FROM suppliers WHERE id = $1";
const SELECT_PRODUCTS: &str = "\
SELECT id, name, qt_per_unit, unit_price, units_in_stock, units_on_order, reorder_level, discontinued, supplier_id
FROM products ORDER BY id LIMIT $1 OFFSET $2";
const SELECT_EMPLOYEE_WITH_RECIPIENT: &str = "\
SELECT e.id, e.last_name, e.first_name, e.title, e.title_of_courtesy, e.birth_date, e.hire_date,
       e.address, e.city, e.postal_code, e.country, e.home_phone, e.extension, e.notes, e.recipient_id,
       r.last_name AS recipient_last_name, r.first_name AS recipient_first_name
FROM employees e LEFT JOIN employees r ON e.recipient_id = r.id WHERE e.id = $1";
const SELECT_PRODUCT_WITH_SUPPLIER: &str = "\
SELECT p.id, p.name, p.qt_per_unit, p.unit_price, p.units_in_stock, p.units_on_order, p.reorder_level,
       p.discontinued, p.supplier_id, s.id AS s_id, s.company_name AS s_company_name,
       s.contact_name AS s_contact_name, s.contact_title AS s_contact_title, s.address AS s_address,
       s.city AS s_city, s.region AS s_region, s.postal_code AS s_postal_code, s.country AS s_country,
       s.phone AS s_phone
FROM products p INNER JOIN suppliers s ON p.supplier_id = s.id WHERE p.id = $1";
const SELECT_ORDERS_WITH_DETAILS: &str = "\
SELECT o.id, o.shipped_date, o.ship_name, o.ship_city, o.ship_country,
       count(d.product_id) AS products_count,
       COALESCE(sum(d.quantity)::float8, 0) AS quantity_sum,
       COALESCE(sum(d.quantity::float8 * d.unit_price), 0) AS total_price
FROM orders o LEFT JOIN order_details d ON o.id = d.order_id
GROUP BY o.id ORDER BY o.id LIMIT $1 OFFSET $2";
const SELECT_ORDER_BASE: &str = "\
SELECT id, order_date, required_date, shipped_date, ship_via, freight, ship_name, ship_city,
       ship_region, ship_postal_code, ship_country, customer_id, employee_id
FROM orders WHERE id = $1";
const SELECT_ORDER_DETAILS: &str = "\
SELECT unit_price, quantity, discount, order_id, product_id
FROM order_details WHERE order_id = $1";
const SELECT_ORDER_DETAIL_PRODUCTS: &str = "\
SELECT d.unit_price, d.quantity, d.discount, d.order_id, d.product_id, p.name AS product_name
FROM order_details d LEFT JOIN products p ON d.product_id = p.id WHERE d.order_id = $1";
const SEARCH_CUSTOMERS: &str = "\
SELECT id, company_name, contact_name, contact_title, address, city, postal_code, region, country, phone, fax
FROM customers WHERE company_name ILIKE $1";
const SEARCH_PRODUCTS: &str = "\
SELECT id, name, qt_per_unit, unit_price, units_in_stock, units_on_order, reorder_level, discontinued, supplier_id
FROM products WHERE name ILIKE $1";

pub async fn router(database_url: &str, pool_size: usize) -> Result<Router, DynError> {
    let options = database_url
        .parse::<PgConnectOptions>()?
        .disable_statement_logging();
    let pool = PgPoolOptions::new()
        .max_connections(pool_size as u32)
        .min_connections(pool_size as u32)
        // The default pings the server on every checkout, an extra round trip
        // no other target makes.
        .test_before_acquire(false)
        .connect_with(options)
        .await?;
    // `min_connections` fills in the background; hold them all once to be sure.
    let mut warm = Vec::with_capacity(pool_size);
    for _ in 0..pool_size {
        warm.push(pool.acquire().await?);
    }
    drop(warm);
    Ok(crate::routes!(pool))
}

async fn customers(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    sqlx::query_as(SELECT_CUSTOMERS)
        .bind(params.limit())
        .bind(params.offset())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn customer_by_id(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    sqlx::query_as(SELECT_CUSTOMER_BY_ID)
        .bind(params.id_mod(SEED_CUSTOMERS))
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn employees(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<EmployeeResponse> {
    sqlx::query_as(SELECT_EMPLOYEES)
        .bind(params.limit())
        .bind(params.offset())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn suppliers(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SupplierResponse> {
    sqlx::query_as(SELECT_SUPPLIERS)
        .bind(params.limit())
        .bind(params.offset())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn supplier_by_id(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SupplierResponse> {
    sqlx::query_as(SELECT_SUPPLIER_BY_ID)
        .bind(params.id_mod(SEED_SUPPLIERS))
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn products(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductResponse> {
    sqlx::query_as(SELECT_PRODUCTS)
        .bind(params.limit())
        .bind(params.offset())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn employee_with_recipient(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<EmployeeWithRecipientResponse> {
    sqlx::query_as(SELECT_EMPLOYEE_WITH_RECIPIENT)
        .bind(params.id_mod(SEED_EMPLOYEES))
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn product_with_supplier(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductWithSupplierResponse> {
    let rows: Vec<ProductWithSupplierRow> = sqlx::query_as(SELECT_PRODUCT_WITH_SUPPLIER)
        .bind(params.id_mod(SEED_PRODUCTS))
        .fetch_all(&pool)
        .await
        .map_err(internal_error)?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn orders_with_details(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<OrderWithDetailsResponse> {
    sqlx::query_as(SELECT_ORDERS_WITH_DETAILS)
        .bind(params.limit())
        .bind(params.offset())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn order_with_details(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SingleOrderWithDetailsResponse> {
    let id = params.id_mod(SEED_ORDERS);
    // Both queries share one checkout, like the other targets.
    let mut conn = pool.acquire().await.map_err(internal_error)?;
    let orders: Vec<OrderBase> = sqlx::query_as(SELECT_ORDER_BASE)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(internal_error)?;
    let details: Vec<OrderDetailResponse> = sqlx::query_as(SELECT_ORDER_DETAILS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(internal_error)?;
    Ok(Json(
        orders
            .into_iter()
            .map(|order| order.with_details(details.clone()))
            .collect(),
    ))
}

async fn order_with_details_and_products(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SingleOrderWithDetailsAndProductsResponse> {
    let id = params.id_mod(SEED_ORDERS);
    // Both queries share one checkout, like the other targets.
    let mut conn = pool.acquire().await.map_err(internal_error)?;
    let orders: Vec<OrderBase> = sqlx::query_as(SELECT_ORDER_BASE)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(internal_error)?;
    let details: Vec<OrderDetailProductResponse> = sqlx::query_as(SELECT_ORDER_DETAIL_PRODUCTS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(internal_error)?;
    Ok(Json(
        orders
            .into_iter()
            .map(|order| order.with_detail_products(details.clone()))
            .collect(),
    ))
}

async fn search_customer(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    sqlx::query_as(SEARCH_CUSTOMERS)
        .bind(params.pattern())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}

async fn search_product(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductResponse> {
    sqlx::query_as(SEARCH_PRODUCTS)
        .bind(params.pattern())
        .fetch_all(&pool)
        .await
        .map(Json)
        .map_err(internal_error)
}
