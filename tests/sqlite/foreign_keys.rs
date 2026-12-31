use drizzle::sqlite::connection::TransactionConfig;
use drizzle::sqlite::prelude::*;

#[SQLiteTable]
struct DeferredParent {
    #[column(primary)]
    id: i32,
}

#[SQLiteTable]
struct DeferredChild {
    #[column(primary)]
    id: i32,
    #[column(references = DeferredParent::id, initially_deferred)]
    parent_id: i32,
}

#[derive(SQLiteSchema)]
struct DeferredSchema {
    parents: DeferredParent,
    children: DeferredChild,
}

/// The check waits for the commit, so a row can be written before its parent.
#[drizzle::test]
fn initially_deferred_waits_for_the_commit(db: &mut TestDb<DeferredSchema>) {
    let DeferredSchema { parents, children } = schema;
    assert!(
        DeferredChild::ddl_sql().contains("DEFERRABLE INITIALLY DEFERRED"),
        "{}",
        DeferredChild::ddl_sql()
    );

    result!(db.transaction(TransactionConfig::Deferred, |tx| {
        result!(
            tx.insert(children)
                .value(InsertDeferredChild::new(7).with_id(1))
                .execute()
        )?;
        result!(
            tx.insert(parents)
                .value(InsertDeferredParent::new().with_id(7))
                .execute()
        )?;
        Ok(())
    }))
    .unwrap();
    let rows: Vec<i32> = db.select(children.parent_id).from(children).all();
    assert_eq!(rows, [7]);
}
