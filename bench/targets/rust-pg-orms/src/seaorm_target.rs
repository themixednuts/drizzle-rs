//! SeaORM: entities and the select builder over SQLx's PostgreSQL driver, which
//! caches prepared statements per connection.

use crate::responses::*;
use crate::{
    DynError, QueryParams, Rows, SEED_CUSTOMERS, SEED_EMPLOYEES, SEED_ORDERS, SEED_PRODUCTS,
    SEED_SUPPLIERS, internal_error,
};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::{Json, Router};
use sea_orm::sea_query::{Expr, ExprTrait, Func, extension::postgres::PgExpr};
use sea_orm::{
    ColumnTrait, ConnectOptions, Database, DatabaseConnection, EntityTrait, FromQueryResult,
    JoinType, QueryFilter, QueryOrder, QuerySelect, RelationTrait, Select,
};

mod customer {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "customers")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub company_name: String,
        pub contact_name: String,
        pub contact_title: String,
        pub address: String,
        pub city: String,
        pub postal_code: Option<String>,
        pub region: Option<String>,
        pub country: String,
        pub phone: String,
        pub fax: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod employee {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "employees")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub last_name: String,
        pub first_name: Option<String>,
        pub title: String,
        pub title_of_courtesy: String,
        pub birth_date: Date,
        pub hire_date: Date,
        pub address: String,
        pub city: String,
        pub postal_code: String,
        pub country: String,
        pub home_phone: String,
        pub extension: i32,
        pub notes: String,
        pub recipient_id: Option<i32>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(belongs_to = "Entity", from = "Column::RecipientId", to = "Column::Id")]
        Recipient,
    }

    impl ActiveModelBehavior for ActiveModel {}
}

mod supplier {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "suppliers")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub company_name: String,
        pub contact_name: String,
        pub contact_title: String,
        pub address: String,
        pub city: String,
        pub region: Option<String>,
        pub postal_code: String,
        pub country: String,
        pub phone: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod product {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "products")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub name: String,
        pub qt_per_unit: String,
        pub unit_price: f64,
        pub units_in_stock: i32,
        pub units_on_order: i32,
        pub reorder_level: i32,
        pub discontinued: i32,
        pub supplier_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::supplier::Entity",
            from = "Column::SupplierId",
            to = "super::supplier::Column::Id"
        )]
        Supplier,
    }

    impl Related<super::supplier::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Supplier.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

mod order {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "orders")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub order_date: Date,
        pub required_date: Date,
        pub shipped_date: Option<Date>,
        pub ship_via: i32,
        pub freight: f64,
        pub ship_name: String,
        pub ship_city: String,
        pub ship_region: Option<String>,
        pub ship_postal_code: Option<String>,
        pub ship_country: String,
        pub customer_id: i32,
        pub employee_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(has_many = "super::order_detail::Entity")]
        Details,
    }

    impl Related<super::order_detail::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Details.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

// The table has no primary key, but SeaORM requires one to be named.
mod order_detail {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "order_details")]
    pub struct Model {
        pub unit_price: f64,
        pub quantity: i32,
        pub discount: f64,
        #[sea_orm(primary_key, auto_increment = false)]
        pub order_id: i32,
        #[sea_orm(primary_key, auto_increment = false)]
        pub product_id: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {
        #[sea_orm(
            belongs_to = "super::order::Entity",
            from = "Column::OrderId",
            to = "super::order::Column::Id"
        )]
        Order,
        #[sea_orm(
            belongs_to = "super::product::Entity",
            from = "Column::ProductId",
            to = "super::product::Column::Id"
        )]
        Product,
    }

    impl Related<super::order::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Order.def()
        }
    }

    impl Related<super::product::Entity> for Entity {
        fn to() -> RelationDef {
            Relation::Product.def()
        }
    }

    impl ActiveModelBehavior for ActiveModel {}
}

pub async fn router(database_url: String, pool_size: usize) -> Result<Router, DynError> {
    let mut options = ConnectOptions::new(database_url);
    options
        .max_connections(pool_size as u32)
        .min_connections(pool_size as u32)
        // The default pings the server on every checkout, an extra round trip
        // no other target makes.
        .test_before_acquire(false)
        .sqlx_logging(false);
    let db = Database::connect(options).await?;

    // `min_connections` fills in the background; hold them all once to be sure.
    let pool = db.get_postgres_connection_pool();
    let mut warm = Vec::with_capacity(pool_size);
    for _ in 0..pool_size {
        warm.push(pool.acquire().await?);
    }
    drop(warm);
    Ok(crate::routes!(db))
}

/// Run a select and decode its rows into a response type.
async fn load<E, T>(db: &DatabaseConnection, select: Select<E>) -> Result<Vec<T>, StatusCode>
where
    E: EntityTrait,
    T: FromQueryResult + Send + Sync,
{
    select
        .into_model::<T>()
        .all(db)
        .await
        .map_err(internal_error)
}

async fn customers(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    let select = customer::Entity::find()
        .order_by_asc(customer::Column::Id)
        .limit(params.limit() as u64)
        .offset(params.offset() as u64);
    load(&db, select).await.map(Json)
}

async fn customer_by_id(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    let select =
        customer::Entity::find().filter(customer::Column::Id.eq(params.id_mod(SEED_CUSTOMERS)));
    load(&db, select).await.map(Json)
}

async fn employees(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<EmployeeResponse> {
    let select = employee::Entity::find()
        .order_by_asc(employee::Column::Id)
        .limit(params.limit() as u64)
        .offset(params.offset() as u64);
    load(&db, select).await.map(Json)
}

async fn suppliers(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<SupplierResponse> {
    let select = supplier::Entity::find()
        .order_by_asc(supplier::Column::Id)
        .limit(params.limit() as u64)
        .offset(params.offset() as u64);
    load(&db, select).await.map(Json)
}

async fn supplier_by_id(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<SupplierResponse> {
    let select =
        supplier::Entity::find().filter(supplier::Column::Id.eq(params.id_mod(SEED_SUPPLIERS)));
    load(&db, select).await.map(Json)
}

async fn products(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductResponse> {
    let select = product::Entity::find()
        .order_by_asc(product::Column::Id)
        .limit(params.limit() as u64)
        .offset(params.offset() as u64);
    load(&db, select).await.map(Json)
}

async fn employee_with_recipient(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<EmployeeWithRecipientResponse> {
    let select = employee::Entity::find()
        .join_as(
            JoinType::LeftJoin,
            employee::Relation::Recipient.def(),
            "recipient",
        )
        .tbl_col_as(
            ("recipient", employee::Column::LastName),
            "recipient_last_name",
        )
        .tbl_col_as(
            ("recipient", employee::Column::FirstName),
            "recipient_first_name",
        )
        .filter(employee::Column::Id.eq(params.id_mod(SEED_EMPLOYEES)));
    load(&db, select).await.map(Json)
}

async fn product_with_supplier(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductWithSupplierResponse> {
    let rows = product::Entity::find()
        .filter(product::Column::Id.eq(params.id_mod(SEED_PRODUCTS)))
        .find_both_related(supplier::Entity)
        .into_model::<ProductResponse, SupplierResponse>()
        .all(&db)
        .await
        .map_err(internal_error)?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn orders_with_details(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<OrderWithDetailsResponse> {
    let select = order::Entity::find()
        .select_only()
        .columns([
            order::Column::Id,
            order::Column::ShippedDate,
            order::Column::ShipName,
            order::Column::ShipCity,
            order::Column::ShipCountry,
        ])
        .expr_as(order_detail::Column::ProductId.count(), "products_count")
        .expr_as(
            Func::coalesce([
                order_detail::Column::Quantity.sum().cast_as("float8"),
                Expr::val(0.0),
            ]),
            "quantity_sum",
        )
        .expr_as(
            Func::coalesce([
                order_detail::Column::Quantity
                    .into_expr()
                    .mul(order_detail::Column::UnitPrice.into_expr())
                    .sum(),
                Expr::val(0.0),
            ]),
            "total_price",
        )
        .left_join(order_detail::Entity)
        .group_by(order::Column::Id)
        .order_by_asc(order::Column::Id)
        .limit(params.limit() as u64)
        .offset(params.offset() as u64);
    load(&db, select).await.map(Json)
}

// SeaORM checks a connection out per query and offers no way to hold one outside
// a transaction, so the two routes below take two checkouts.
fn order_by_id(id: i32) -> Select<order::Entity> {
    order::Entity::find().filter(order::Column::Id.eq(id))
}

async fn order_with_details(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<SingleOrderWithDetailsResponse> {
    let id = params.id_mod(SEED_ORDERS);
    let orders: Vec<OrderBase> = load(&db, order_by_id(id)).await?;
    let details: Vec<OrderDetailResponse> = load(
        &db,
        order_detail::Entity::find().filter(order_detail::Column::OrderId.eq(id)),
    )
    .await?;
    Ok(Json(
        orders
            .into_iter()
            .map(|order| order.with_details(details.clone()))
            .collect(),
    ))
}

async fn order_with_details_and_products(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<SingleOrderWithDetailsAndProductsResponse> {
    let id = params.id_mod(SEED_ORDERS);
    let orders: Vec<OrderBase> = load(&db, order_by_id(id)).await?;
    let details: Vec<OrderDetailProductResponse> = load(
        &db,
        order_detail::Entity::find()
            .left_join(product::Entity)
            .column_as(product::Column::Name, "product_name")
            .filter(order_detail::Column::OrderId.eq(id)),
    )
    .await?;
    Ok(Json(
        orders
            .into_iter()
            .map(|order| order.with_detail_products(details.clone()))
            .collect(),
    ))
}

async fn search_customer(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<CustomerResponse> {
    let select = customer::Entity::find().filter(
        Expr::col((customer::Entity, customer::Column::CompanyName)).ilike(params.pattern()),
    );
    load(&db, select).await.map(Json)
}

async fn search_product(
    State(db): State<DatabaseConnection>,
    Query(params): Query<QueryParams>,
) -> Rows<ProductResponse> {
    let select = product::Entity::find()
        .filter(Expr::col((product::Entity, product::Column::Name)).ilike(params.pattern()));
    load(&db, select).await.map(Json)
}
