//! Date and time values from the `chrono`, `time` and `jiff` crates on SQLite:
//! stored as the text SQLite's own `CURRENT_TIMESTAMP` writes, decoded the same
//! way by models, by selected columns and by relational queries.

#![cfg(any(feature = "rusqlite", feature = "turso", feature = "libsql"))]

#[cfg(feature = "jiff")]
mod jiff_values {
    use drizzle::core::expr::*;
    use drizzle::sqlite::prelude::*;
    use jiff::Timestamp;
    use jiff::civil::{Date, DateTime, Time};

    #[SQLiteTable(NAME = "jiff_events")]
    struct JiffEvent {
        #[column(PRIMARY)]
        id: i32,
        day: Date,
        starts: Time,
        local: DateTime,
        instant: Timestamp,
        ends: Option<Timestamp>,
    }

    #[derive(SQLiteSchema)]
    struct JiffSchema {
        events: JiffEvent,
    }

    #[drizzle::test]
    fn jiff_values_round_trip(db: &mut TestDb<JiffSchema>) {
        let JiffSchema { events } = schema;
        let day = jiff::civil::date(2026, 9, 23);
        let starts = jiff::civil::time(9, 30, 15, 500_000_000);
        let local = day.at(9, 30, 15, 0);
        let instant: Timestamp = "2026-09-23T07:30:15Z".parse().unwrap();

        db.insert(events)
            .values([InsertJiffEvent::new(day, starts, local, instant).with_id(1)])
            .execute();

        let row: SelectJiffEvent = db.select(()).from(events).get().expect("a row");
        assert_eq!(
            (row.day, row.starts, row.local, row.instant, row.ends),
            (day, starts, local, instant, None)
        );

        // A selected column decodes on its own too.
        let (selected_day, selected_local, selected_instant): (Date, DateTime, Timestamp) = db
            .select((events.day, events.local, events.instant))
            .from(events)
            .get()
            .expect("a row");
        assert_eq!(
            (selected_day, selected_local, selected_instant),
            (day, local, instant)
        );

        // A bound value is written the same way, so it matches in a filter.
        let matched: Vec<SelectJiffEvent> = db
            .select(())
            .from(events)
            .r#where(and(eq(events.local, local), eq(events.instant, instant)))
            .all();
        assert_eq!(matched.len(), 1);
    }

    #[drizzle::test]
    fn jiff_values_read_sqlite_datetime_text(db: &mut TestDb<JiffSchema>) {
        let JiffSchema { events } = schema;
        // SQLite's own date functions and CURRENT_TIMESTAMP write a space
        // between date and time, and no offset: the time is UTC.
        result!(db.execute(SQL::raw(
            r#"INSERT INTO "jiff_events" ("id", "day", "starts", "local", "instant")
               VALUES (1, '2026-09-23', '09:30:15', '2026-09-23 09:30:15', '2026-09-23 07:30:15')"#
        )))?;

        let row: SelectJiffEvent = db.select(()).from(events).get().expect("a row");
        assert_eq!(row.local, jiff::civil::date(2026, 9, 23).at(9, 30, 15, 0));
        assert_eq!(
            row.instant,
            "2026-09-23T07:30:15Z".parse::<Timestamp>().unwrap()
        );
    }
}

#[cfg(feature = "time")]
mod time_values {
    use drizzle::sqlite::prelude::*;
    use time::macros::{date, datetime, time};

    #[SQLiteTable(NAME = "time_events")]
    struct TimeEvent {
        #[column(PRIMARY)]
        id: i32,
        day: time::Date,
        starts: time::Time,
        local: time::PrimitiveDateTime,
        instant: time::OffsetDateTime,
    }

    #[derive(SQLiteSchema)]
    struct TimeSchema {
        events: TimeEvent,
    }

    #[drizzle::test]
    fn time_values_decode_in_models_and_selected_columns(db: &mut TestDb<TimeSchema>) {
        let TimeSchema { events } = schema;
        let day = date!(2026 - 09 - 23);
        let starts = time!(9:30:15.5);
        let local = datetime!(2026-09-23 9:30:15);
        let instant = datetime!(2026-09-23 7:30:15 UTC);

        db.insert(events)
            .values([InsertTimeEvent::new(day, starts, local, instant).with_id(1)])
            .execute();

        let row: SelectTimeEvent = db.select(()).from(events).get().expect("a row");
        assert_eq!(
            (row.day, row.starts, row.local, row.instant),
            (day, starts, local, instant)
        );

        let (selected_day, selected_local, selected_instant): (
            time::Date,
            time::PrimitiveDateTime,
            time::OffsetDateTime,
        ) = db
            .select((events.day, events.local, events.instant))
            .from(events)
            .get()
            .expect("a row");
        assert_eq!(
            (selected_day, selected_local, selected_instant),
            (day, local, instant)
        );
    }

    #[drizzle::test]
    fn time_values_read_sqlite_datetime_text(db: &mut TestDb<TimeSchema>) {
        let TimeSchema { events } = schema;
        // SQLite's own date and time functions put a space between date and
        // time and write no offset (the time is UTC). Versions before 0.2.0
        // wrote a TIME with ISO 8601's `T` prefix.
        result!(db.execute(SQL::raw(
            r#"INSERT INTO "time_events" ("id", "day", "starts", "local", "instant")
               VALUES (1, '2026-09-23', 'T09:30:15.500000000', '2026-09-23 09:30:15', '2026-09-23 07:30:15')"#
        )))?;

        let row: SelectTimeEvent = db.select(()).from(events).get().expect("a row");
        assert_eq!(
            (row.starts, row.local, row.instant),
            (
                time!(9:30:15.5),
                datetime!(2026-09-23 9:30:15),
                datetime!(2026-09-23 7:30:15 UTC)
            )
        );
    }

    #[drizzle::test]
    fn a_time_is_stored_as_sqlite_writes_it(db: &mut TestDb<TimeSchema>) {
        use drizzle::core::expr::*;

        let TimeSchema { events } = schema;
        let day = date!(2026 - 09 - 23);
        let instant = datetime!(2026-09-23 7:30:15 UTC);
        let starts = [
            (time!(9:30), "09:30:00"),
            (time!(9:30:15.25), "09:30:15.25"),
            (time!(0:00:00.000000001), "00:00:00.000000001"),
        ];
        for (id, (starts, stored)) in (1..).zip(starts) {
            db.insert(events)
                .value(
                    InsertTimeEvent::new(day, starts, datetime!(2026-09-23 9:30), instant)
                        .with_id(id),
                )
                .execute();
            let (text,): (String,) = db
                .select((raw_non_null::<_, drizzle::sqlite::types::Text>("starts"),))
                .from(events)
                .r#where(eq(events.id, id))
                .get()
                .expect("a row");
            assert_eq!(text, stored);
            let row: SelectTimeEvent = db
                .select(())
                .from(events)
                .r#where(eq(events.starts, starts))
                .get()
                .expect("a row");
            assert_eq!((row.id, row.starts), (id, starts));
        }

        // What `time()` and `CURRENT_TIME` write matches a bound value.
        result!(db.execute(SQL::raw(
            r#"UPDATE "time_events" SET "starts" = time('09:30') WHERE "id" = 3"#
        )))?;
        let matched: Vec<SelectTimeEvent> = db
            .select(())
            .from(events)
            .r#where(eq(events.starts, time!(9:30)))
            .all();
        assert_eq!(matched.len(), 2);
    }

    #[drizzle::test]
    fn time_values_compare_in_filters(db: &mut TestDb<TimeSchema>) {
        let TimeSchema { events } = schema;
        let day = date!(2026 - 09 - 23);
        let instant = datetime!(2026-09-23 7:30:15 UTC);
        db.insert(events)
            .values([
                InsertTimeEvent::new(day, time!(9:30), datetime!(2026-09-23 9:30), instant)
                    .with_id(1),
            ])
            .execute();

        let matched: Vec<SelectTimeEvent> = db
            .select(())
            .from(events)
            .r#where(drizzle::core::expr::and(
                drizzle::core::expr::eq(events.day, day),
                drizzle::core::expr::eq(events.instant, instant),
            ))
            .all();
        assert_eq!(matched.len(), 1);
    }
}

#[cfg(feature = "chrono")]
mod chrono_values {
    use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};
    use drizzle::core::expr::*;
    use drizzle::sqlite::prelude::*;

    #[SQLiteTable(NAME = "chrono_events")]
    struct ChronoEvent {
        #[column(PRIMARY)]
        id: i32,
        day: NaiveDate,
        starts: NaiveTime,
        local: NaiveDateTime,
        zoned: DateTime<FixedOffset>,
        instant: DateTime<Utc>,
    }

    #[derive(SQLiteSchema)]
    struct ChronoSchema {
        events: ChronoEvent,
    }

    fn values() -> (
        NaiveDate,
        NaiveTime,
        NaiveDateTime,
        DateTime<FixedOffset>,
        DateTime<Utc>,
    ) {
        let day = NaiveDate::from_ymd_opt(2026, 9, 23).unwrap();
        let starts = NaiveTime::from_hms_milli_opt(9, 30, 15, 500).unwrap();
        let local = day.and_hms_milli_opt(9, 30, 15, 250).unwrap();
        let zoned = DateTime::parse_from_rfc3339("2026-09-23T09:30:15+02:00").unwrap();
        let instant = zoned.with_timezone(&Utc);
        (day, starts, local, zoned, instant)
    }

    #[drizzle::test]
    fn chrono_values_round_trip(db: &mut TestDb<ChronoSchema>) {
        let ChronoSchema { events } = schema;
        let (day, starts, local, zoned, instant) = values();

        db.insert(events)
            .values([InsertChronoEvent::new(day, starts, local, zoned, instant).with_id(1)])
            .execute();

        // A NaiveDateTime is stored with a space between date and time, which
        // chrono's own parser rejected.
        let row: SelectChronoEvent = db.select(()).from(events).get().expect("a row");
        assert_eq!(
            (row.day, row.starts, row.local, row.zoned, row.instant),
            (day, starts, local, zoned, instant)
        );

        let (selected_day, selected_starts, selected_local, selected_instant): (
            NaiveDate,
            NaiveTime,
            NaiveDateTime,
            DateTime<Utc>,
        ) = db
            .select((events.day, events.starts, events.local, events.instant))
            .from(events)
            .get()
            .expect("a row");
        assert_eq!(
            (
                selected_day,
                selected_starts,
                selected_local,
                selected_instant
            ),
            (day, starts, local, instant)
        );

        // A bound value is written the same way, so it matches in a filter.
        let matched: Vec<SelectChronoEvent> = db
            .select(())
            .from(events)
            .r#where(and(eq(events.local, local), eq(events.instant, instant)))
            .all();
        assert_eq!(matched.len(), 1);
    }

    #[drizzle::test]
    fn chrono_values_read_sqlite_datetime_text(db: &mut TestDb<ChronoSchema>) {
        let ChronoSchema { events } = schema;
        // SQLite's own date functions and CURRENT_TIMESTAMP write a space
        // between date and time, and no offset: the time is UTC.
        result!(db.execute(SQL::raw(
            r#"INSERT INTO "chrono_events" ("id", "day", "starts", "local", "zoned", "instant")
               VALUES (1, '2026-09-23', '09:30:15', '2026-09-23 09:30:15', '2026-09-23 07:30:15', '2026-09-23 07:30:15')"#
        )))?;

        let local = NaiveDate::from_ymd_opt(2026, 9, 23)
            .unwrap()
            .and_hms_opt(9, 30, 15)
            .unwrap();
        let instant = DateTime::parse_from_rfc3339("2026-09-23T07:30:15Z").unwrap();

        let row: SelectChronoEvent = db.select(()).from(events).get().expect("a row");
        assert_eq!(
            (row.local, row.zoned, row.instant),
            (local, instant, instant.with_timezone(&Utc))
        );

        let (selected_local, selected_instant): (NaiveDateTime, DateTime<Utc>) = db
            .select((events.local, events.instant))
            .from(events)
            .get()
            .expect("a row");
        assert_eq!(
            (selected_local, selected_instant),
            (local, instant.with_timezone(&Utc))
        );
    }
}

/// Instants compare with what SQLite writes itself, are read by relational
/// queries, and old ISO 8601 values convert with the README's statements.
///
/// The types are token lists because a `ty` fragment hides its name from the
/// table macro.
macro_rules! instant_suite {
    (
        $module:ident, $feature:literal,
        instant: [$($Instant:tt)+], local: [$($Local:tt)+],
        now: $now:expr, minutes: $minutes:expr,
        values: $values:expr, stored: $stored:expr, legacy: $legacy:expr
    ) => {
        #[cfg(feature = $feature)]
        mod $module {
            use drizzle::core::expr::*;
            use drizzle::sqlite::prelude::*;

            #[SQLiteTable(NAME = "instant_logs")]
            struct InstantLog {
                #[column(PRIMARY)]
                id: i32,
                #[column(default = CURRENT_TIMESTAMP)]
                created_at: $($Instant)+,
            }

            #[SQLiteTable(NAME = "instant_entries")]
            struct InstantEntry {
                #[column(PRIMARY)]
                id: i32,
                #[column(REFERENCES = InstantLog::id, RELATION = "entries")]
                log_id: i32,
                instant: $($Instant)+,
                local: $($Local)+,
                ends: Option<$($Instant)+>,
            }

            #[derive(SQLiteSchema)]
            struct InstantSchema {
                log: InstantLog,
                entry: InstantEntry,
            }

            #[drizzle::test]
            fn default_compares_with_bound_values(db: &mut TestDb<InstantSchema>) {
                let InstantSchema { log, .. } = schema;
                db.insert(log).value(InsertInstantLog::new().with_id(1)).execute();

                let now: $($Instant)+ = $now;
                let minutes = $minutes;
                let after: Vec<SelectInstantLog> = db
                    .select(())
                    .from(log)
                    .r#where(and(
                        gt(log.created_at, now - minutes(5)),
                        lt(log.created_at, now + minutes(5)),
                    ))
                    .all();
                assert_eq!(after.len(), 1);

                // Used to delete the row that was just created.
                db.delete(log)
                    .r#where(lt(log.created_at, now - minutes(5)))
                    .execute();
                let rows: Vec<SelectInstantLog> = db.select(()).from(log).all();
                assert_eq!(rows.len(), 1);

                // A value from Rust compares with SQLite's clock too.
                db.update(log)
                    .set(UpdateInstantLog::default().with_created_at(now - minutes(5)))
                    .r#where(eq(log.id, 1))
                    .execute();
                let past: Vec<SelectInstantLog> = db
                    .select(())
                    .from(log)
                    .r#where(lt(log.created_at, current_timestamp()))
                    .all();
                assert_eq!(past.len(), 1);
            }

            #[drizzle::test]
            fn stored_text_is_sqlites_own(db: &mut TestDb<InstantSchema>) {
                let InstantSchema { log, entry } = schema;
                db.insert(log).value(InsertInstantLog::new().with_id(1)).execute();
                let values: Vec<($($Instant)+, $($Local)+)> = $values;
                for (id, (instant, local)) in (1..).zip(values) {
                    db.insert(entry)
                        .value(InsertInstantEntry::new(1, instant, local).with_id(id))
                        .execute();
                    let (stored, stored_local): (String, String) = db
                        .select((
                            raw_non_null::<_, drizzle::sqlite::types::Text>("instant"),
                            raw_non_null::<_, drizzle::sqlite::types::Text>("local"),
                        ))
                        .from(entry)
                        .r#where(eq(entry.id, id))
                        .get()
                        .expect("a row");
                    let expected: [(&str, &str); 2] = $stored;
                    let expected = expected[usize::try_from(id - 1).unwrap()];
                    assert_eq!((stored.as_str(), stored_local.as_str()), expected);

                    let row: SelectInstantEntry = db
                        .select(())
                        .from(entry)
                        .r#where(eq(entry.id, id))
                        .get()
                        .expect("a row");
                    assert_eq!((row.instant, row.local), (instant, local));
                }

                // As text, `15Z` sorted after `15.25Z`.
                let ids: Vec<(i32,)> = db
                    .select((entry.id,))
                    .from(entry)
                    .order_by(drizzle::core::asc(entry.instant))
                    .all();
                assert_eq!(ids, [(1,), (2,)]);
            }

            #[cfg(feature = "query")]
            #[drizzle::test]
            fn relational_queries_read_every_stored_form(db: &mut TestDb<InstantSchema>) {
                let InstantSchema { log, entry } = schema;
                db.insert(log).value(InsertInstantLog::new().with_id(1)).execute();
                let values: Vec<($($Instant)+, $($Local)+)> = $values;
                let (instant, local) = values[1];
                db.insert(entry)
                    .value(
                        InsertInstantEntry::new(1, instant, local)
                            .with_id(1)
                            .with_ends(instant),
                    )
                    .execute();
                let legacy: [&str; 2] = $legacy;
                for (id, (instant, local)) in [
                    (2, ("2026-09-23 07:30:15", "2026-09-23 09:30:15")),
                    (3, (legacy[0], legacy[1])),
                ] {
                    result!(db.execute(SQL::raw(format!(
                        r#"INSERT INTO "instant_entries" ("id", "log_id", "instant", "local")
                           VALUES ({id}, 1, '{instant}', '{local}')"#
                    ))))?;
                }

                let row = db
                    .query(log)
                    .with(log.entries())
                    .find_first()
                    .expect("a row");
                let selected: Vec<SelectInstantEntry> = db.select(()).from(entry).all();
                assert_eq!(row.entries.len(), 3);
                for (nested, plain) in row.entries.iter().zip(&selected) {
                    assert_eq!(
                        (nested.id, nested.instant, nested.local, nested.ends),
                        (plain.id, plain.instant, plain.local, plain.ends)
                    );
                }
                assert_eq!(row.entries[0].ends, Some(instant));
                assert_eq!(row.entries[1].ends, None);
            }

            #[drizzle::test]
            fn old_values_convert_with_the_readme_statements(db: &mut TestDb<InstantSchema>) {
                let InstantSchema { log, entry } = schema;
                db.insert(log).value(InsertInstantLog::new().with_id(1)).execute();
                let legacy: [&str; 2] = $legacy;
                result!(db.execute(SQL::raw(format!(
                    r#"INSERT INTO "instant_entries" ("id", "log_id", "instant", "local")
                       VALUES (1, 1, '{}', '{}')"#,
                    legacy[0], legacy[1]
                ))))?;
                let before: SelectInstantEntry =
                    db.select(()).from(entry).get().expect("a row");

                for statement in include_str!("../../README.md")
                    .split_once("-- Values ending in an offset")
                    .and_then(|(_, rest)| rest.split_once("```"))
                    .expect("the README's statements")
                    .0
                    .split(';')
                    .filter_map(|part| part.find("UPDATE").map(|at| &part[at..]))
                {
                    let statement = statement
                        .replace("events", "instant_entries")
                        .replace("created_at", "instant")
                        .replace("starts_at", "local");
                    // Twice: a converted value is left alone.
                    result!(db.execute(SQL::raw(statement.clone())))?;
                    result!(db.execute(SQL::raw(statement)))?;
                }

                // The converted text is exactly what a bound value is.
                let matched: Vec<SelectInstantEntry> = db
                    .select(())
                    .from(entry)
                    .r#where(and(
                        eq(entry.instant, before.instant),
                        eq(entry.local, before.local),
                    ))
                    .all();
                assert_eq!(matched, [before]);
            }
        }
    };
}

instant_suite!(
    chrono_instants, "chrono",
    instant: [chrono::DateTime<chrono::Utc>], local: [chrono::NaiveDateTime],
    now: chrono::Utc::now(), minutes: chrono::Duration::minutes,
    values: ["2026-09-23T07:30:15Z", "2026-09-23T07:30:15.250001Z"]
        .map(|text| text.parse::<chrono::DateTime<chrono::Utc>>().unwrap())
        .map(|instant| (instant, instant.naive_utc()))
        .to_vec(),
    stored: [
        ("2026-09-23 07:30:15", "2026-09-23 07:30:15"),
        ("2026-09-23 07:30:15.250001", "2026-09-23 07:30:15.250001"),
    ],
    legacy: ["2026-09-23T07:30:15.999999999+00:00", "2026-09-23 09:30:15.250"]
);

instant_suite!(
    chrono_offset_instants, "chrono",
    instant: [chrono::DateTime<chrono::FixedOffset>], local: [chrono::NaiveDateTime],
    now: chrono::Utc::now().fixed_offset(), minutes: chrono::Duration::minutes,
    values: ["2026-09-23T01:30:15-06:00", "2026-09-23T09:30:15.250+02:00"]
        .map(|text| chrono::DateTime::parse_from_rfc3339(text).unwrap())
        .map(|instant| (instant, instant.naive_utc()))
        .to_vec(),
    stored: [
        ("2026-09-23 07:30:15", "2026-09-23 07:30:15"),
        ("2026-09-23 07:30:15.250", "2026-09-23 07:30:15.250"),
    ],
    legacy: ["2026-09-23T01:30:15.250-06:00", "2026-09-23 09:30:15"]
);

instant_suite!(
    time_instants, "time",
    instant: [time::OffsetDateTime], local: [time::PrimitiveDateTime],
    now: time::OffsetDateTime::now_utc(), minutes: time::Duration::minutes,
    values: vec![
        (
            time::macros::datetime!(2026-09-23 1:30:15 -6),
            time::macros::datetime!(2026-09-23 7:30:15),
        ),
        (
            time::macros::datetime!(2026-09-23 7:30:15.25 UTC),
            time::macros::datetime!(0026-09-23 7:30:15.000000001),
        ),
    ],
    stored: [
        ("2026-09-23 07:30:15", "2026-09-23 07:30:15"),
        ("2026-09-23 07:30:15.25", "0026-09-23 07:30:15.000000001"),
    ],
    legacy: ["2026-09-23T09:30:15.25+02:00", "2026-09-23T09:30:10.000000000"]
);

instant_suite!(
    jiff_instants, "jiff",
    instant: [jiff::Timestamp], local: [jiff::civil::DateTime],
    now: {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap();
        jiff::Timestamp::from_second(now.as_secs().try_into().unwrap()).unwrap()
    },
    minutes: jiff::SignedDuration::from_mins,
    values: vec![
        (
            "2026-09-23T07:30:15Z".parse().unwrap(),
            jiff::civil::date(2026, 9, 23).at(7, 30, 15, 0),
        ),
        (
            "2026-09-23T07:30:15.25Z".parse().unwrap(),
            jiff::civil::date(2026, 9, 23).at(7, 30, 15, 500_000_000),
        ),
    ],
    stored: [
        ("2026-09-23 07:30:15", "2026-09-23 07:30:15"),
        ("2026-09-23 07:30:15.25", "2026-09-23 07:30:15.5"),
    ],
    legacy: ["2026-09-23T07:30:15.25Z", "2026-09-23 09:30:10"]
);
