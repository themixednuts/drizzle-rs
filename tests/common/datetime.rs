/// Dates and times of the `chrono`, `time` and `jiff` crates: each type infers
/// its column type, and decodes the same way in models and selected columns.
/// The braces hold what a dialect adds to the columns to keep fractions of a
/// second.
#[allow(unused_macros)]
macro_rules! shared_datetime_suite {
    (
        $dialect:ident, $table:ident, $schema:ident,
        starts: $starts:tt, local: $local:tt, instant: $instant:tt
    ) => {
        #[cfg(feature = "chrono")]
        $crate::common::datetime::datetime_round_trip!(
            shared_chrono_values, $dialect, $table, $schema, $starts, $local, $instant,
            [chrono::NaiveDate], [chrono::NaiveTime], [chrono::NaiveDateTime],
            [chrono::DateTime<chrono::Utc>],
            {
                let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 23).unwrap();
                let starts = chrono::NaiveTime::from_hms_milli_opt(9, 30, 15, 500).unwrap();
                let local = day.and_hms_milli_opt(9, 30, 15, 250).unwrap();
                (day, starts, local, "2026-09-23T07:30:15.125Z".parse().unwrap())
            }
        );
        #[cfg(feature = "time")]
        $crate::common::datetime::datetime_round_trip!(
            shared_time_values, $dialect, $table, $schema, $starts, $local, $instant,
            [time::Date], [time::Time], [time::PrimitiveDateTime], [time::OffsetDateTime],
            {
                use time::macros::{date, datetime, time};
                (
                    date!(2026 - 09 - 23),
                    time!(9:30:15.5),
                    datetime!(2026-09-23 9:30:15.25),
                    datetime!(2026-09-23 7:30:15.125 UTC),
                )
            }
        );
        #[cfg(feature = "jiff")]
        $crate::common::datetime::datetime_round_trip!(
            shared_jiff_values, $dialect, $table, $schema, $starts, $local, $instant,
            [jiff::civil::Date], [jiff::civil::Time], [jiff::civil::DateTime],
            [jiff::Timestamp],
            {
                let day = jiff::civil::date(2026, 9, 23);
                (
                    day,
                    jiff::civil::time(9, 30, 15, 500_000_000),
                    day.at(9, 30, 15, 250_000_000),
                    "2026-09-23T07:30:15.125Z".parse().unwrap(),
                )
            }
        );
    };
}

// The types are token lists because a `ty` fragment hides its name from the
// table macro.
#[allow(unused_macros)]
macro_rules! datetime_round_trip {
    (
        $module:ident, $dialect:ident, $table:ident, $schema:ident,
        {$($starts:tt)*}, {$($local:tt)*}, {$($instant:tt)*},
        [$($Date:tt)+], [$($Time:tt)+], [$($Local:tt)+], [$($Instant:tt)+],
        $values:expr
    ) => {
        mod $module {
            use super::*;
            use drizzle::core::expr::{and, eq, is_null};

            #[$table(NAME = "shared_datetime_events")]
            struct Event {
                #[column(PRIMARY, DEFAULT = 0)]
                id: i32,
                day: $($Date)+,
                $($starts)*
                starts: $($Time)+,
                $($local)*
                local: $($Local)+,
                $($instant)*
                instant: $($Instant)+,
                $($instant)*
                ends: Option<$($Instant)+>,
            }

            #[derive($schema)]
            struct EventSchema {
                events: Event,
            }

            type Values = ($($Date)+, $($Time)+, $($Local)+, $($Instant)+);

            #[drizzle::test($dialect)]
            fn values_round_trip(db: &mut TestDb<EventSchema>) {
                let EventSchema { events } = schema;
                let values: Values = $values;
                let (day, starts, local, instant) = values;
                db.insert(events)
                    .value(InsertEvent::new(day, starts, local, instant).with_id(1))
                    .execute();
                db.insert(events)
                    .value(
                        InsertEvent::new(day, starts, local, instant)
                            .with_id(2)
                            .with_ends(instant),
                    )
                    .execute();

                let rows: Vec<SelectEvent> = db.select(()).from(events).order_by(events.id).all();
                assert_eq!(rows.len(), 2);
                for row in &rows {
                    assert_eq!((row.day, row.starts, row.local, row.instant), values);
                }
                assert_eq!((rows[0].ends, rows[1].ends), (None, Some(instant)));

                let selected: Option<Values> = db
                    .select((events.day, events.starts, events.local, events.instant))
                    .from(events)
                    .r#where(is_null(events.ends))
                    .get();
                assert_eq!(selected, Some(values));

                // A bound value is written the same way as a stored one.
                let matched: Vec<i32> = db
                    .select(events.id)
                    .from(events)
                    .r#where(and(
                        and(eq(events.day, day), eq(events.starts, starts)),
                        and(eq(events.local, local), eq(events.ends, instant)),
                    ))
                    .all();
                assert_eq!(matched, [2]);
            }
        }
    };
}

#[allow(unused_imports)]
pub(crate) use {datetime_round_trip, shared_datetime_suite};
