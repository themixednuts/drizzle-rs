//! Types that a `String` reads, against the text the server prints for them,
//! and the types with a Rust value of their own that native drivers send in
//! binary.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

use crate::common::schema::postgres::SimpleSchema;
use drizzle::core::SQL;
use drizzle::postgres::prelude::*;

#[derive(Debug, PostgresFromRow)]
struct Rendered {
    value: String,
    server: String,
}

#[drizzle::test]
fn a_string_reads_what_the_server_prints(db: &mut TestDb<SimpleSchema>) {
    let literals: [(&str, &[&str]); 17] = [
        (
            "numeric",
            &[
                "0",
                "0.00",
                "1",
                "-1.50",
                "10000",
                "12345678901234567890.0001",
                "0.00001234",
                "1e30",
                "-0.5",
                "NaN",
                "Infinity",
                "-Infinity",
                "9999.9999",
                "10000.00010",
            ],
        ),
        (
            "interval",
            &[
                "0",
                "1 day",
                "-1 day",
                "2 days 03:04:05.6",
                "-00:00:01.5",
                "1 year 2 mons",
                "-1 year -2 mons +3 days -04:05:06",
                "1 mon -1 day",
                "25:00:00",
                "00:00:00.000001",
                "100 hours -1 days",
                "-1 mon +1 day",
                "14 mons",
            ],
        ),
        (
            "timetz",
            &[
                "12:34:56+00",
                "01:02:03.004-05:30",
                "23:59:59.999999+14",
                "24:00:00+01",
            ],
        ),
        (
            "inet",
            &[
                "127.0.0.1",
                "10.1.2.3/8",
                "::1",
                "2001:db8::ff00:42:8329/64",
                "0.0.0.0/0",
                "::",
                "::2",
                "::1.2.3.4",
                "::1:0",
                "::ffff:1.2.3.4",
                "2001:db8:0:0:1:0:0:1",
            ],
        ),
        (
            "cidr",
            &["10.0.0.0/8", "192.168.1.1/32", "2001:db8::/32", "::/0"],
        ),
        ("macaddr", &["08:00:2b:01:02:03"]),
        ("macaddr8", &["08:00:2b:01:02:03:04:05"]),
        ("bit(5)", &["10110", "00000"]),
        ("varbit", &["", "1", "101100111", "0000000000000001"]),
        (
            "point",
            &[
                "(1,2)",
                "(-1.5,0.1)",
                "(1e20,1e-10)",
                "(1e15,123456789012345680)",
                "(0.0001,0.00001)",
                "(-0,Infinity)",
                "(NaN,1e16)",
                "(-Infinity,Infinity)",
                "(1e14,1e15)",
                "(0.0001,-0.00001234)",
                "(1.5e300,-0)",
            ],
        ),
        ("line", &["{1,-1,0}", "{0.5,2,3.25}"]),
        ("lseg", &["[(0,0),(1,1.5)]"]),
        ("box", &["(2,3),(0,1)"]),
        ("path", &["((0,0),(1,1),(2,0))", "[(0,0),(1,1)]"]),
        ("polygon", &["((0,0),(1,1),(2,0))"]),
        ("circle", &["<(1,2),3.5>"]),
        ("bpchar(4)", &["ab"]),
    ];
    for (ty, values) in literals {
        for literal in values {
            let rendered: Vec<Rendered> = result!(db.all(SQL::raw(format!(
                "SELECT v AS value, concat(v) AS server FROM (SELECT '{literal}'::{ty} AS v) t"
            ))))
            .unwrap_or_else(|error| panic!("{ty} '{literal}': {error}"));
            let [Rendered { value, server }] = &rendered[..] else {
                panic!("{rendered:?}")
            };
            assert_eq!(value, server, "{ty} '{literal}'");
        }
    }
}

#[cfg(feature = "chrono")]
mod durations {
    use chrono::Duration;
    use drizzle::core::expr::*;
    use drizzle::postgres::prelude::*;

    #[PostgresTable(name = "pg_shifts")]
    struct Shift {
        #[column(primary)]
        id: i32,
        length: Duration,
        pause: Option<Duration>,
        breaks: Vec<Duration>,
    }

    #[PostgresTable(name = "pg_shift_notes")]
    struct ShiftNote {
        #[column(primary)]
        id: i32,
        #[column(references = Shift::id)]
        shift_id: i32,
        after: Duration,
    }

    #[derive(PostgresSchema)]
    struct ShiftSchema {
        shifts: Shift,
        notes: ShiftNote,
    }

    fn lengths() -> [Duration; 5] {
        [
            Duration::zero(),
            Duration::microseconds(1),
            Duration::microseconds(-1_500_000),
            Duration::days(3) + Duration::microseconds(4_000_005),
            Duration::hours(100_000),
        ]
    }

    #[drizzle::test]
    fn durations_round_trip_as_intervals(db: &mut TestDb<ShiftSchema>) {
        let ShiftSchema { shifts, .. } = schema;
        let lengths = lengths();
        db.insert(shifts)
            .values((1..).zip(lengths).map(|(id, length)| {
                InsertShift::new(id, length, lengths.to_vec()).with_pause(length)
            }))
            .execute();

        let rows: Vec<SelectShift> = db.select(()).from(shifts).order_by(shifts.id).all();
        for (row, length) in rows.iter().zip(lengths) {
            assert_eq!((row.length, row.pause), (length, Some(length)));
            assert_eq!(row.breaks, lengths);
        }
        assert_eq!(rows.len(), lengths.len());

        let ids: Vec<i32> = db
            .select(shifts.id)
            .from(shifts)
            .r#where(gt(shifts.length, Duration::days(1)))
            .order_by(shifts.id)
            .all();
        assert_eq!(ids, [4, 5]);
    }

    #[drizzle::test]
    fn months_and_infinity_have_no_duration(db: &mut TestDb<ShiftSchema>) {
        let ShiftSchema { shifts, .. } = schema;
        db.insert(shifts)
            .values([InsertShift::new(1, Duration::zero(), vec![])])
            .execute();
        let month = raw_non_null::<_, drizzle::postgres::types::Interval>("interval '1 month'");
        let months: drizzle::Result<Vec<Duration>> = result!(db.select(month).from(shifts).all());
        let error = months.expect_err("a month has no fixed length").to_string();
        assert!(error.contains("month"), "{error}");
        let forever = raw_non_null::<_, drizzle::postgres::types::Interval>("interval 'infinity'");
        let forever: drizzle::Result<Vec<Duration>> =
            result!(db.select(forever).from(shifts).all());
        let error = forever.expect_err("it has no length").to_string();
        assert!(error.contains("infinite"), "{error}");
    }

    #[cfg(feature = "query")]
    #[drizzle::test]
    fn durations_are_read_from_related_rows(db: &mut TestDb<ShiftSchema>) {
        let ShiftSchema { shifts, notes } = schema;
        let lengths = lengths();
        db.insert(shifts)
            .values([InsertShift::new(1, lengths[3], lengths.to_vec())])
            .execute();
        db.insert(notes)
            .values(
                (1..)
                    .zip(lengths)
                    .map(|(id, after)| InsertShiftNote::new(id, 1, after)),
            )
            .execute();

        // The session decides how the server writes an interval.
        for style in ["iso_8601", "postgres_verbose", "sql_standard", "postgres"] {
            db.execute(SQL::raw(format!("SET intervalstyle = {style}")));
            let rows = db.query(notes).with(notes.shift()).find_many();
            assert_eq!(rows.len(), lengths.len());
            for (row, after) in rows.iter().zip(lengths) {
                assert_eq!(row.after, after, "{style}");
                assert_eq!(row.shift.length, lengths[3], "{style}");
                assert_eq!(row.shift.breaks, lengths, "{style}");
            }
        }
    }
}

#[cfg(all(feature = "time", feature = "chrono"))]
mod time_beside_chrono {
    use drizzle::postgres::prelude::*;
    use time::macros::{date, datetime};

    #[PostgresTable(name = "pg_time_lists")]
    struct TimeList {
        #[column(primary)]
        id: i32,
        length: time::Duration,
        days: Vec<time::Date>,
        instants: Vec<time::OffsetDateTime>,
        lengths: Vec<time::Duration>,
    }

    #[derive(PostgresSchema)]
    struct TimeListSchema {
        lists: TimeList,
    }

    #[drizzle::test]
    fn arrays_of_time_values_round_trip(db: &mut TestDb<TimeListSchema>) {
        let TimeListSchema { lists } = schema;
        let length = time::Duration::seconds_f64(-90_061.25);
        let days = vec![date!(2026 - 09 - 23), date!(1969 - 12 - 31)];
        let instants = vec![datetime!(2026-09-23 7:30:15.125 UTC)];
        let lengths = vec![length, time::Duration::ZERO];
        db.insert(lists)
            .values([InsertTimeList::new(
                1,
                length,
                days.clone(),
                instants.clone(),
                lengths.clone(),
            )])
            .execute();

        let row: SelectTimeList = db.select(()).from(lists).get().expect("a row");
        assert_eq!((row.length, row.days), (length, days));
        assert_eq!((row.instants, row.lengths), (instants, lengths));
    }
}

#[cfg(feature = "cidr")]
mod addresses {
    use core::net::IpAddr;
    use drizzle::core::expr::*;
    use drizzle::postgres::prelude::*;

    #[PostgresTable(name = "pg_hosts")]
    struct Host {
        #[column(primary)]
        id: i32,
        address: IpAddr,
        backup: Option<IpAddr>,
        seen: Vec<IpAddr>,
    }

    #[derive(Debug, PostgresFromRow)]
    struct Address {
        #[expect(dead_code)]
        address: IpAddr,
    }

    #[derive(Debug, PostgresFromRow)]
    struct Network {
        address: cidr::IpInet,
    }

    #[derive(PostgresSchema)]
    struct HostSchema {
        hosts: Host,
    }

    #[drizzle::test]
    fn addresses_round_trip(db: &mut TestDb<HostSchema>) {
        let HostSchema { hosts } = schema;
        let v4: IpAddr = "10.1.2.3".parse().unwrap();
        let v6: IpAddr = "2001:db8::1".parse().unwrap();
        db.insert(hosts)
            .values([
                InsertHost::new(1, v4, vec![v4, v6]).with_backup(v6),
                InsertHost::new(2, v6, vec![]).with_backup(v4),
            ])
            .execute();

        let row: SelectHost = db
            .select(())
            .from(hosts)
            .r#where(eq(hosts.address, v4))
            .get()
            .expect("a row");
        assert_eq!((row.id, row.address, row.backup), (1, v4, Some(v6)));
        assert_eq!(row.seen, [v4, v6]);
    }

    #[drizzle::test]
    fn an_address_with_a_netmask_is_not_an_ip_address(db: &mut TestDb<HostSchema>) {
        let network = || SQL::raw("SELECT inet '10.1.2.3/8' AS address");
        let address: drizzle::Result<Vec<Address>> = result!(db.all(network()));
        let error = address.expect_err("the netmask has no place").to_string();
        assert!(error.contains("netmask"), "{error}");
        let whole: Vec<Network> = result!(db.all(network())).unwrap();
        assert_eq!(whole[0].address.to_string(), "10.1.2.3/8");
    }
}

#[drizzle::test]
fn an_integer_past_bigint_is_refused_rather_than_changed(db: &mut TestDb<SimpleSchema>) {
    let sent: drizzle::Result<Vec<Rendered>> = result!(
        db.all(
            SQL::raw("SELECT ''::text AS value, ''::text AS server WHERE 1::bigint = ")
                .append(SQL::param(PostgresValue::from(u64::MAX)))
        )
    );
    assert!(sent.is_err(), "{sent:?}");
}

/// Geometric values and bit strings, alone, in arrays and in related rows,
/// where they are read from text inside JSON.
#[cfg(all(
    feature = "geo-types",
    feature = "bit-vec",
    feature = "cidr",
    feature = "jiff"
))]
mod shapes {
    use bit_vec::BitVec;
    use drizzle::core::expr::{and, eq};
    use drizzle::postgres::prelude::*;
    use geo_types::{LineString, Point, Rect};
    use std::net::IpAddr;

    #[PostgresTable(name = "pg_areas")]
    struct Area {
        #[column(primary)]
        id: i32,
        center: Point<f64>,
        bounds: Option<Rect<f64>>,
        outline: LineString<f64>,
        flags: BitVec,
        gateway: IpAddr,
        network: cidr::IpCidr,
        corners: Vec<Point<f64>>,
        rows: Vec<Option<BitVec>>,
        gateways: Vec<IpAddr>,
        visits: Vec<jiff::Timestamp>,
    }

    #[PostgresTable(name = "pg_area_names")]
    struct AreaName {
        #[column(primary)]
        id: i32,
        #[column(references = Area::id)]
        area_id: i32,
    }

    #[derive(PostgresSchema)]
    struct AreaSchema {
        areas: Area,
        names: AreaName,
    }

    fn bits(text: &str) -> BitVec {
        text.chars().map(|bit| bit == '1').collect()
    }

    macro_rules! assert_area {
        ($area:expr) => {
            let area = $area;
            assert_eq!(area.center, Point::new(1.5, -2.0));
            assert_eq!(area.bounds, Some(Rect::new((0.0, 1.0), (1e20, 0.1))));
            assert_eq!(area.outline, LineString::from(vec![(0.0, 0.0), (1.0, 1.5)]));
            assert_eq!(area.flags, bits("10110"));
            assert_eq!(area.gateway.to_string(), "10.0.0.1");
            assert_eq!(area.network.to_string(), "10.0.0.0/8");
            assert_eq!(area.corners, [Point::new(0.0, 0.0), Point::new(-1.0, 2.0)]);
            assert_eq!(area.rows, [Some(bits("1")), None, Some(bits(""))]);
            assert_eq!(area.gateways, ["::1".parse::<IpAddr>().unwrap()]);
            assert_eq!(area.visits, ["2026-09-23T07:30:15.125Z".parse().unwrap()]);
        };
    }

    #[drizzle::test]
    fn shapes_round_trip(db: &mut TestDb<AreaSchema>) {
        let AreaSchema { areas, names } = schema;
        db.insert(areas)
            .values([InsertArea::new(
                1,
                Point::new(1.5, -2.0),
                LineString::from(vec![(0.0, 0.0), (1.0, 1.5)]),
                bits("10110"),
                "10.0.0.1".parse::<IpAddr>().unwrap(),
                "10.0.0.0/8".parse::<cidr::IpCidr>().unwrap(),
                vec![Point::new(0.0, 0.0), Point::new(-1.0, 2.0)],
                vec![Some(bits("1")), None, Some(bits(""))],
                vec!["::1".parse::<IpAddr>().unwrap()],
                vec![
                    "2026-09-23T07:30:15.125Z"
                        .parse::<jiff::Timestamp>()
                        .unwrap(),
                ],
            )
            .with_bounds(Rect::new((0.0, 1.0), (1e20, 0.1)))])
            .execute();
        db.insert(names)
            .values([InsertAreaName::new(1, 1)])
            .execute();

        let area: SelectArea = db
            .select(())
            .from(areas)
            .r#where(and(
                eq(areas.flags, bits("10110")),
                eq(areas.network, "10.0.0.0/8".parse::<cidr::IpCidr>().unwrap()),
            ))
            .get()
            .expect("a row");
        assert_area!(area);

        #[cfg(feature = "query")]
        {
            let rows = db.query(names).with(names.area()).find_many();
            assert_area!(&rows[0].area);
        }
    }
}

/// Numbers that JSON has no way to write, read from related rows.
#[cfg(all(feature = "query", feature = "rust-decimal", feature = "uuid"))]
mod numbers {
    use drizzle::error::DrizzleError;
    use drizzle::postgres::prelude::*;
    use drizzle::postgres::values::PostgresValue;
    use rust_decimal::Decimal;
    use uuid::Uuid;

    /// A column type of the test's own.
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Price(Decimal);

    impl DrizzlePostgresColumn for Price {
        type SQLType = drizzle::postgres::types::Numeric;
        const SQL_TYPE: &'static str = "NUMERIC(40, 10)";

        fn decode(row: &drizzle::postgres::Row, idx: usize) -> Result<Self, DrizzleError> {
            row.try_get(idx)
                .map(Self)
                .map_err(|error| DrizzleError::ConversionError(error.to_string().into()))
        }

        fn decode_json(value: &serde_json::Value) -> Result<Self, DrizzleError> {
            value
                .as_str()
                .and_then(|text| text.parse().ok())
                .map(Self)
                .ok_or_else(|| DrizzleError::ConversionError(format!("{value}").into()))
        }

        fn encode(&self) -> PostgresValue<'_> {
            self.0.into()
        }
    }

    #[cfg(feature = "aws-data-api")]
    impl drizzle::core::FromDrizzleRow<drizzle::postgres::aws_data_api::Row> for Price {
        const COLUMN_COUNT: usize = 1;

        fn from_row_at(
            row: &drizzle::postgres::aws_data_api::Row,
            offset: usize,
        ) -> Result<Self, DrizzleError> {
            Decimal::from_row_at(row, offset).map(Self)
        }
    }

    #[PostgresTable(name = "pg_amounts")]
    struct Amount {
        #[column(primary)]
        id: Uuid,
        exact: Decimal,
        price: Price,
        parts: Vec<Decimal>,
        rate: f64,
        rates: Vec<f64>,
        small: Vec<Option<f32>>,
        links: Vec<Uuid>,
    }

    #[PostgresTable(name = "pg_amount_notes")]
    struct AmountNote {
        #[column(primary)]
        id: i32,
        #[column(references = Amount::id)]
        amount_id: Uuid,
    }

    #[derive(PostgresSchema)]
    struct AmountSchema {
        amounts: Amount,
        notes: AmountNote,
    }

    #[drizzle::test]
    fn relations_read_numbers_exactly(db: &mut TestDb<AmountSchema>) {
        let AmountSchema { amounts, notes } = schema;
        let exact: Decimal = "12345678901234567890.123456789".parse().unwrap();
        let id = Uuid::from_u128(7);
        let rates = [0.1 + 0.2, f64::INFINITY, f64::NEG_INFINITY, 1e300];
        db.insert(amounts)
            .values([InsertAmount::new(
                id,
                exact,
                Price(exact),
                vec![exact, Decimal::ONE],
                f64::NAN,
                rates.to_vec(),
                vec![Some(0.1), None, Some(f32::INFINITY)],
                vec![id, Uuid::nil()],
            )])
            .execute();
        db.insert(notes)
            .values([InsertAmountNote::new(1, id)])
            .execute();
        let rows = db.query(notes).with(notes.amount()).find_many();
        let amount = &rows[0].amount;
        assert_eq!((amount.id, amount.exact), (id, exact));
        assert_eq!(amount.price, Price(exact));
        assert_eq!(amount.parts, [exact, Decimal::ONE]);
        assert!(amount.rate.is_nan());
        assert_eq!(amount.rates, rates);
        assert_eq!(amount.small, [Some(0.1), None, Some(f32::INFINITY)]);
        assert_eq!(amount.links, [id, Uuid::nil()]);
    }
}
