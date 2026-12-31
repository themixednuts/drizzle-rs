//! Columns whose PostgreSQL type follows from the Rust type of an optional
//! crate. `crate::common::columns` covers the plain types.

#![cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]

#[cfg(feature = "geo-types")]
mod geo {
    use drizzle::postgres::prelude::*;
    use geo_types::Point;

    #[PostgresTable(name = "pg_geo_types")]
    struct PgGeoTypes {
        #[column(serial, primary)]
        id: i32,
        point_val: Point<f64>, // -> POINT
    }

    #[derive(PostgresSchema)]
    struct PgGeoTypesSchema {
        geo: PgGeoTypes,
    }

    #[drizzle::test]
    fn geo_point_roundtrip(db: &mut TestDb<PgGeoTypesSchema>) {
        let PgGeoTypesSchema { geo, .. } = schema;

        let point = Point::new(40.7128, -74.0060); // NYC coordinates

        let stmt = db.insert(geo).values([InsertPgGeoTypes::new(point)]);
        stmt.execute();

        let stmt = db.select(()).from(geo);
        let results: Vec<SelectPgGeoTypes> = stmt.all();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].point_val, point);
    }
}

#[cfg(feature = "cidr")]
mod network {
    use cidr::{IpCidr, IpInet};
    use drizzle::postgres::prelude::*;
    use std::str::FromStr;

    // Note: cidr types don't implement Default, so we use Option<T> fields
    #[PostgresTable(name = "pg_network_types")]
    struct PgNetworkTypes {
        #[column(serial, primary)]
        id: i32,
        inet_val: Option<IpInet>, // -> INET (nullable)
        cidr_val: Option<IpCidr>, // -> CIDR (nullable)
    }

    #[derive(PostgresSchema)]
    struct PgNetworkTypesSchema {
        network: PgNetworkTypes,
    }

    #[drizzle::test]
    fn network_types_roundtrip(db: &mut TestDb<PgNetworkTypesSchema>) {
        let PgNetworkTypesSchema { network, .. } = schema;

        let inet = IpInet::from_str("192.168.1.100/24").unwrap();
        let cidr = IpCidr::from_str("10.0.0.0/8").unwrap();

        let stmt = db.insert(network).values([InsertPgNetworkTypes::new()
            .with_inet_val(inet)
            .with_cidr_val(cidr)]);
        stmt.execute();

        let stmt = db.select(()).from(network);
        let results: Vec<SelectPgNetworkTypes> = stmt.all();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].inet_val, Some(inet));
        assert_eq!(results[0].cidr_val, Some(cidr));
    }
}

#[cfg(feature = "bit-vec")]
mod bits {
    use bit_vec::BitVec;
    use drizzle::postgres::prelude::*;

    #[PostgresTable(name = "pg_bitvec_types")]
    struct PgBitVecTypes {
        #[column(serial, primary)]
        id: i32,
        bits: BitVec, // -> BIT VARYING
    }

    #[derive(PostgresSchema)]
    struct PgBitVecTypesSchema {
        bitvec: PgBitVecTypes,
    }

    #[drizzle::test]
    fn bitvec_roundtrip(db: &mut TestDb<PgBitVecTypesSchema>) {
        let PgBitVecTypesSchema { bitvec, .. } = schema;

        let mut bits = BitVec::new();
        bits.push(true);
        bits.push(false);
        bits.push(true);
        bits.push(true);
        bits.push(false);
        bits.push(true);
        bits.push(false);
        bits.push(false);

        let stmt = db
            .insert(bitvec)
            .values([InsertPgBitVecTypes::new(bits.clone())]);
        stmt.execute();

        let stmt = db.select(()).from(bitvec);
        let results: Vec<SelectPgBitVecTypes> = stmt.all();

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].bits, bits);
    }
}
