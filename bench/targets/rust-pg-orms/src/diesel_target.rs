//! Diesel: the typed DSL over libpq. Each connection prepares a statement once
//! and reuses it.

use crate::responses::*;
use crate::{
    DynError, QueryParams, Rows, SEED_CUSTOMERS, SEED_EMPLOYEES, SEED_ORDERS, SEED_PRODUCTS,
    SEED_SUPPLIERS, internal_error,
};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::{Json, Router};
use diesel::dsl::{count, sum};
use diesel::pg::PgConnection;
use diesel::prelude::*;
use diesel::r2d2::{ConnectionManager, Pool};
use diesel::sql_types::{Double, Nullable, SingleValue};
use schema::{customers, employees, order_details, orders, products, suppliers};

pub mod schema {
    diesel::table! {
        customers (id) {
            id -> Integer,
            company_name -> Text,
            contact_name -> Text,
            contact_title -> Text,
            address -> Text,
            city -> Text,
            postal_code -> Nullable<Text>,
            region -> Nullable<Text>,
            country -> Text,
            phone -> Text,
            fax -> Nullable<Text>,
        }
    }

    diesel::table! {
        employees (id) {
            id -> Integer,
            last_name -> Text,
            first_name -> Nullable<Text>,
            title -> Text,
            title_of_courtesy -> Text,
            birth_date -> Date,
            hire_date -> Date,
            address -> Text,
            city -> Text,
            postal_code -> Text,
            country -> Text,
            home_phone -> Text,
            extension -> Integer,
            notes -> Text,
            recipient_id -> Nullable<Integer>,
        }
    }

    diesel::table! {
        suppliers (id) {
            id -> Integer,
            company_name -> Text,
            contact_name -> Text,
            contact_title -> Text,
            address -> Text,
            city -> Text,
            region -> Nullable<Text>,
            postal_code -> Text,
            country -> Text,
            phone -> Text,
        }
    }

    diesel::table! {
        products (id) {
            id -> Integer,
            name -> Text,
            qt_per_unit -> Text,
            unit_price -> Double,
            units_in_stock -> Integer,
            units_on_order -> Integer,
            reorder_level -> Integer,
            discontinued -> Integer,
            supplier_id -> Integer,
        }
    }

    diesel::table! {
        orders (id) {
            id -> Integer,
            order_date -> Date,
            required_date -> Date,
            shipped_date -> Nullable<Date>,
            ship_via -> Integer,
            freight -> Double,
            ship_name -> Text,
            ship_city -> Text,
            ship_region -> Nullable<Text>,
            ship_postal_code -> Nullable<Text>,
            ship_country -> Text,
            customer_id -> Integer,
            employee_id -> Integer,
        }
    }

    // The table has no primary key, but Diesel requires one to be named.
    diesel::table! {
        order_details (order_id, product_id) {
            unit_price -> Double,
            quantity -> Integer,
            discount -> Double,
            order_id -> Integer,
            product_id -> Integer,
        }
    }

    diesel::joinable!(products -> suppliers (supplier_id));
    diesel::joinable!(order_details -> orders (order_id));
    diesel::joinable!(order_details -> products (product_id));
    diesel::allow_tables_to_appear_in_same_query!(orders, order_details, products, suppliers);
}

#[diesel::declare_sql_function]
extern "SQL" {
    fn coalesce<T: SingleValue>(value: Nullable<T>, fallback: T) -> T;
}

type PgPool = Pool<ConnectionManager<PgConnection>>;

pub fn router(database_url: &str, pool_size: usize) -> Result<Router, DynError> {
    // `min_idle` defaults to `max_size`, and `build` waits until they are open.
    let pool = Pool::builder()
        .max_size(pool_size as u32)
        // The default pings the server on every checkout, an extra round trip
        // no other target makes.
        .test_on_check_out(false)
        .build(ConnectionManager::<PgConnection>::new(database_url))?;
    Ok(crate::routes!(pool))
}

/// Diesel blocks, so the queries of one request run together on a blocking
/// thread, holding one connection.
async fn query<T, F>(pool: PgPool, f: F) -> Result<T, StatusCode>
where
    T: Send + 'static,
    F: FnOnce(&mut PgConnection) -> QueryResult<T> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let mut conn = pool.get().map_err(internal_error)?;
        f(&mut conn).map_err(internal_error)
    })
    .await
    .map_err(internal_error)?
}

async fn customers(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    query(pool, move |conn| {
        customers::table
            .order(customers::id)
            .limit(params.limit())
            .offset(params.offset())
            .select(CustomerResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn customer_by_id(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    query(pool, move |conn| {
        customers::table
            .filter(customers::id.eq(params.id_mod(SEED_CUSTOMERS)))
            .select(CustomerResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn employees(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<EmployeeResponse> {
    query(pool, move |conn| {
        employees::table
            .order(employees::id)
            .limit(params.limit())
            .offset(params.offset())
            .select(EmployeeResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn suppliers(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SupplierResponse> {
    query(pool, move |conn| {
        suppliers::table
            .order(suppliers::id)
            .limit(params.limit())
            .offset(params.offset())
            .select(SupplierResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn supplier_by_id(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SupplierResponse> {
    query(pool, move |conn| {
        suppliers::table
            .filter(suppliers::id.eq(params.id_mod(SEED_SUPPLIERS)))
            .select(SupplierResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn products(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductResponse> {
    query(pool, move |conn| {
        products::table
            .order(products::id)
            .limit(params.limit())
            .offset(params.offset())
            .select(ProductResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn employee_with_recipient(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<EmployeeWithRecipientResponse> {
    query(pool, move |conn| {
        let recipient = diesel::alias!(employees as recipient);
        employees::table
            .left_join(
                recipient.on(employees::recipient_id.eq(recipient.field(employees::id).nullable())),
            )
            .filter(employees::id.eq(params.id_mod(SEED_EMPLOYEES)))
            .select((
                employees::id,
                employees::last_name,
                employees::first_name,
                employees::title,
                employees::title_of_courtesy,
                employees::birth_date,
                employees::hire_date,
                employees::address,
                employees::city,
                employees::postal_code,
                employees::country,
                employees::home_phone,
                employees::extension,
                employees::notes,
                employees::recipient_id,
                recipient.field(employees::last_name).nullable(),
                recipient.field(employees::first_name).nullable(),
            ))
            .load(conn)
    })
    .await
    .map(Json)
}

async fn product_with_supplier(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductWithSupplierResponse> {
    let rows = query(pool, move |conn| {
        products::table
            .inner_join(suppliers::table)
            .filter(products::id.eq(params.id_mod(SEED_PRODUCTS)))
            .select((ProductResponse::as_select(), SupplierResponse::as_select()))
            .load::<(ProductResponse, SupplierResponse)>(conn)
    })
    .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn orders_with_details(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<OrderWithDetailsResponse> {
    query(pool, move |conn| {
        orders::table
            .left_join(order_details::table)
            .group_by(orders::id)
            .order(orders::id)
            .limit(params.limit())
            .offset(params.offset())
            .select((
                orders::id,
                orders::shipped_date,
                orders::ship_name,
                orders::ship_city,
                orders::ship_country,
                count(order_details::product_id.nullable()),
                coalesce(
                    sum(order_details::quantity.nullable()).cast::<Nullable<Double>>(),
                    0.0,
                ),
                coalesce(
                    sum(order_details::quantity
                        .nullable()
                        .cast::<Nullable<Double>>()
                        * order_details::unit_price.nullable()),
                    0.0,
                ),
            ))
            .load(conn)
    })
    .await
    .map(Json)
}

fn order_by_id(conn: &mut PgConnection, id: i32) -> QueryResult<Vec<OrderBase>> {
    orders::table
        .filter(orders::id.eq(id))
        .select(OrderBase::as_select())
        .load(conn)
}

async fn order_with_details(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<SingleOrderWithDetailsResponse> {
    let id = params.id_mod(SEED_ORDERS);
    let (orders, details) = query(pool, move |conn| {
        let orders = order_by_id(conn, id)?;
        let details = order_details::table
            .filter(order_details::order_id.eq(id))
            .select(OrderDetailResponse::as_select())
            .load(conn)?;
        Ok((orders, details))
    })
    .await?;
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
    let (orders, details) = query(pool, move |conn| {
        let orders = order_by_id(conn, id)?;
        let details = order_details::table
            .left_join(products::table)
            .filter(order_details::order_id.eq(id))
            .select((
                order_details::unit_price,
                order_details::quantity,
                order_details::discount,
                order_details::order_id,
                order_details::product_id,
                products::name.assume_not_null(),
            ))
            .load::<OrderDetailProductResponse>(conn)?;
        Ok((orders, details))
    })
    .await?;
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
    query(pool, move |conn| {
        customers::table
            .filter(customers::company_name.ilike(params.pattern()))
            .select(CustomerResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}

async fn search_product(
    State(pool): State<PgPool>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductResponse> {
    query(pool, move |conn| {
        products::table
            .filter(products::name.ilike(params.pattern()))
            .select(ProductResponse::as_select())
            .load(conn)
    })
    .await
    .map(Json)
}
