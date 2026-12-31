/// `db.count(table)`: run on its own, and used as a scalar subquery, which is
/// an `Option` as a column.
macro_rules! shared_count_suite {
    ($dialect:ident, $table:ident, $schema:ident, $config:expr) => {
        mod shared_count {
            use super::*;
            use crate::common::helpers::sql_shape;
            use drizzle::core::expr::{alias, eq, gt, lt};

            #[$table(NAME = "count_shops")]
            struct Shop {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                name: String,
            }

            #[$table(NAME = "count_sales")]
            struct Sale {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                shop_id: i32,
            }

            #[derive($schema)]
            struct CountSchema {
                shops: Shop,
                sales: Sale,
            }

            #[drizzle::test($dialect)]
            fn count_runs_alone_and_filtered(db: &mut TestDb<CountSchema>) {
                let CountSchema { shops, .. } = schema;
                db.insert(shops)
                    .values([
                        InsertShop::new("a").with_id(1),
                        InsertShop::new("b").with_id(2),
                        InsertShop::new("c").with_id(3),
                    ])
                    .execute();

                let all = db.count(shops);
                assert_eq!(
                    sql_shape(&all.to_sql().sql()),
                    "SELECTCOUNT(*)FROMcount_shops"
                );
                let total: i64 = all.get();
                assert_eq!(total, 3);

                let filtered = db.count(shops).r#where(gt(shops.id, 1));
                assert_eq!(
                    sql_shape(&filtered.to_sql().sql()),
                    "SELECTCOUNT(*)FROMcount_shopsWHEREcount_shops.id>?"
                );
                let above_one: i64 = filtered.get();
                assert_eq!(above_one, 2);
                let none: i64 = db.count(shops).r#where(gt(shops.id, 10)).get();
                assert_eq!(none, 0);
            }

            #[drizzle::test($dialect)]
            fn count_nests_as_a_subquery(db: &mut TestDb<CountSchema>) {
                let CountSchema { shops, sales } = schema;
                db.insert(shops)
                    .values([
                        InsertShop::new("a").with_id(1),
                        InsertShop::new("b").with_id(2),
                        InsertShop::new("c").with_id(3),
                    ])
                    .execute();
                db.insert(sales)
                    .values([InsertSale::new(1).with_id(1), InsertSale::new(1).with_id(2)])
                    .execute();

                // Not every driver lends the handle twice; a transaction does.
                result!(db.transaction($config, |tx| {
                    let alone: i64 = result!(tx.count(shops).get())?;
                    assert_eq!(alone, 3);

                    let totals = tx
                        .select((
                            shops.id,
                            tx.count(sales),
                            alias(tx.count(sales).r#where(eq(sales.shop_id, shops.id)), "sold"),
                        ))
                        .from(shops)
                        .order_by(shops.id);
                    assert_eq!(
                        sql_shape(&totals.to_sql().sql()),
                        "SELECTcount_shops.id,(SELECTCOUNT(*)FROMcount_sales),\
                         (SELECTCOUNT(*)FROMcount_salesWHEREcount_sales.shop_id=count_shops.id)\
                         ASsoldFROMcount_shopsORDERBYcount_shops.id"
                    );
                    let rows: Vec<(i32, Option<i64>, Option<i64>)> = result!(totals.all())?;
                    assert_eq!(
                        rows,
                        [
                            (1, Some(2), Some(2)),
                            (2, Some(2), Some(0)),
                            (3, Some(2), Some(0)),
                        ]
                    );

                    let names: Vec<String> = result!(
                        tx.select(shops.name)
                            .from(shops)
                            .r#where(lt(shops.id, tx.count(shops)))
                            .order_by(shops.id)
                            .all()
                    )?;
                    assert_eq!(names, ["a", "b"]);
                    Ok(())
                }))?;
            }
        }
    };
}

pub(crate) use shared_count_suite;
