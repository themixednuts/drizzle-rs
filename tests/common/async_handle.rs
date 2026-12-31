/// One handle of an async driver under timeouts, panics and other tasks. The
/// arguments are the module's name and the driver's setup module.
macro_rules! shared_async_handle_suite {
    ($name:ident, $setup:ident, $dialect:ident) => {
        mod $name {
            use drizzle::core::expr::like;
            use futures_util::FutureExt as _;
            use std::panic::AssertUnwindSafe;
            use std::time::Duration;
            use $crate::common::helpers::$setup;
            use $crate::common::schema::$dialect::{InsertSimple, SimpleSchema, UpdateSimple};

            #[tokio::test]
            async fn a_handle_outlives_timeouts_and_panics() {
                let (db, SimpleSchema { simple }) = $setup::setup_db::<SimpleSchema>().await;
                let names = async || -> Vec<String> {
                    db.select(simple.name)
                        .from(simple)
                        .order_by(simple.id)
                        .all()
                        .await
                        .unwrap()
                };
                let insert = async |id: i32, name: String| {
                    db.insert(simple)
                        .values([InsertSimple::new(name).with_id(id)])
                        .execute()
                        .await
                };
                for id in 1..=20 {
                    insert(id, format!("user_{id}")).await.unwrap();
                }

                let found = tokio::time::timeout(Duration::from_secs(5), names()).await;
                assert_eq!(found.expect("in time").len(), 20);
                tokio::select! {
                    found = names() => assert_eq!(found.len(), 20),
                    () = tokio::time::sleep(Duration::from_secs(10)) => panic!("too slow"),
                }

                let panicked = AssertUnwindSafe(async {
                    assert_eq!(names().await.len(), 20);
                    panic!("intentional test panic")
                })
                .catch_unwind()
                .await;
                assert!(panicked.is_err());
                insert(1, "duplicate id".to_string())
                    .await
                    .expect_err("the id is taken");

                db.update(simple)
                    .set(UpdateSimple::default().with_name("updated"))
                    .r#where(like(simple.name, "user_%"))
                    .execute()
                    .await
                    .unwrap();
                assert_eq!(names().await, vec!["updated"; 20]);
            }

            #[tokio::test]
            async fn a_clone_works_in_another_task() {
                let (db, SimpleSchema { simple }) = $setup::setup_db::<SimpleSchema>().await;
                db.insert(simple)
                    .values([InsertSimple::new("initial").with_id(1)])
                    .execute()
                    .await
                    .unwrap();

                let clone = db.db.clone();
                let seen: Vec<String> = tokio::spawn(async move {
                    clone
                        .insert(simple)
                        .values([InsertSimple::new("from_spawn").with_id(2)])
                        .execute()
                        .await
                        .unwrap();
                    clone
                        .select(simple.name)
                        .from(simple)
                        .order_by(simple.id)
                        .all()
                        .await
                        .unwrap()
                })
                .await
                .unwrap();
                assert_eq!(seen, ["initial", "from_spawn"]);

                let names: Vec<String> = db
                    .select(simple.name)
                    .from(simple)
                    .order_by(simple.id)
                    .all()
                    .await
                    .unwrap();
                assert_eq!(names, seen);
            }
        }
    };
}

pub(crate) use shared_async_handle_suite;
