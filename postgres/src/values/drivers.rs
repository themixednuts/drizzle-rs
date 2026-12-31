//! Driver `ToSql`/`FromSql` implementations for [`PostgresValue`](super::PostgresValue).

#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
use super::PostgresValue;

#[cfg(any(feature = "postgres-sync", feature = "tokio-postgres"))]
mod postgres_tosql_impl {
    use super::PostgresValue;

    use super::super::wire::{Kind, ToSql, Type, array_type_of, type_of};
    #[cfg(feature = "postgres-sync")]
    use postgres::types::{Format, IsNull};
    #[cfg(not(feature = "postgres-sync"))]
    use tokio_postgres::types::{Format, IsNull};

    use bytes::BytesMut;

    fn array_encode_error(
        ty: &Type,
        value: &PostgresValue<'_>,
    ) -> Box<dyn std::error::Error + Sync + Send> {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "cannot encode {value:?} as an element of PostgreSQL array {}",
                ty.name()
            ),
        )
        .into()
    }

    fn array_to_sql(
        arr: &[PostgresValue<'_>],
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        if ty.oid() == UNSPECIFIED {
            write_array_literal(arr, out)?;
            return Ok(IsNull::No);
        }
        let Kind::Array(member) = ty.kind() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("cannot encode PostgreSQL array value as {}", ty.name()),
            )
            .into());
        };

        if let Some(other) = arr.iter().find(|value| !is_element(value, member)) {
            return Err(array_encode_error(ty, other));
        }
        arr.to_sql(ty, out)
    }

    /// Whether a value is written as an element of type `member` expects.
    /// Text and enum labels fit every type but those that other values have.
    fn is_element(value: &PostgresValue<'_>, member: &Type) -> bool {
        match value {
            PostgresValue::Null => true,
            PostgresValue::Text(_) | PostgresValue::Enum(_) => array_type_of(member).is_none(),
            #[cfg(feature = "serde")]
            PostgresValue::Json(_) | PostgresValue::Jsonb(_) => {
                matches!(*member, Type::JSON | Type::JSONB)
            }
            #[cfg(feature = "bit-vec")]
            PostgresValue::BitVec(_) => matches!(*member, Type::BIT | Type::VARBIT),
            other => type_of(other).as_ref() == Some(member),
        }
    }

    /// The OID of a parameter whose type the server infers, which an unnamed
    /// statement declares for values with no type of their own.
    const UNSPECIFIED: u32 = 0;

    /// Writes an array of text, enum labels and `NULL`s (nested to any depth)
    /// as an array literal, for a parameter of unspecified type: the server
    /// parses it as the array type it infers.
    fn write_array_literal(
        arr: &[PostgresValue<'_>],
        out: &mut BytesMut,
    ) -> Result<(), Box<dyn std::error::Error + Sync + Send>> {
        out.extend_from_slice(b"{");
        for (index, value) in arr.iter().enumerate() {
            if index > 0 {
                out.extend_from_slice(b",");
            }
            let text = match value {
                PostgresValue::Null => {
                    out.extend_from_slice(b"NULL");
                    continue;
                }
                PostgresValue::Array(inner) => {
                    write_array_literal(inner, out)?;
                    continue;
                }
                PostgresValue::Text(text) => text.as_ref(),
                PostgresValue::Enum(value) => value.variant_name(),
                other => {
                    return Err(format!(
                        "cannot encode {other:?} as an element of an array of unspecified type"
                    )
                    .into());
                }
            };
            out.extend_from_slice(b"\"");
            for byte in text.bytes() {
                if matches!(byte, b'"' | b'\\') {
                    out.extend_from_slice(b"\\");
                }
                out.extend_from_slice(&[byte]);
            }
            out.extend_from_slice(b"\"");
        }
        out.extend_from_slice(b"}");
        Ok(())
    }

    /// Writes bytes for a BYTEA, MACADDR or MACADDR8 parameter: the column's
    /// declared type decides, and the binary format of all three is the
    /// bytes themselves (MAC types checked for length).
    fn bytes_to_sql(
        bytes: &[u8],
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        let expected = match *ty {
            Type::MACADDR => 6,
            Type::MACADDR8 => 8,
            _ => return bytes.to_sql(ty, out),
        };
        if bytes.len() != expected {
            return Err(
                format!("{} takes {expected} bytes, got {}", ty.name(), bytes.len()).into(),
            );
        }
        out.extend_from_slice(bytes);
        Ok(IsNull::No)
    }

    /// An INTERVAL parameter takes microseconds, days and months; a text
    /// parameter takes `1.5 seconds`.
    #[cfg(any(feature = "chrono", feature = "time"))]
    fn interval_to_sql(
        seconds: i64,
        nanoseconds: i32,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        if *ty != Type::INTERVAL {
            return super::super::temporal_text::format_interval(seconds, nanoseconds)
                .to_sql(ty, out);
        }
        let micros = seconds
            .checked_mul(1_000_000)
            .and_then(|micros| micros.checked_add(i64::from(nanoseconds / 1000)))
            .ok_or("the interval does not fit in 64 bits of microseconds")?;
        out.extend_from_slice(&micros.to_be_bytes());
        // No days and no months.
        out.extend_from_slice(&[0; 8]);
        Ok(IsNull::No)
    }

    #[cfg(feature = "cidr")]
    fn mac_to_sql(
        mac: &[u8],
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        if matches!(*ty, Type::MACADDR | Type::MACADDR8) {
            return bytes_to_sql(mac, ty, out);
        }
        let text = mac
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(":");
        text.to_sql(ty, out)
    }

    impl ToSql for PostgresValue<'_> {
        fn to_sql(
            &self,
            ty: &Type,
            out: &mut BytesMut,
        ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
            match self {
                PostgresValue::Null => Ok(IsNull::Yes),
                PostgresValue::Smallint(i) => i.to_sql(ty, out),
                PostgresValue::Integer(i) => i.to_sql(ty, out),
                PostgresValue::Bigint(i) => i.to_sql(ty, out),
                PostgresValue::Real(f) => f.to_sql(ty, out),
                PostgresValue::DoublePrecision(f) => f.to_sql(ty, out),
                #[cfg(feature = "rust-decimal")]
                PostgresValue::Numeric(d) => d.to_sql(ty, out),
                PostgresValue::Text(cow) => cow.as_ref().to_sql(ty, out),
                PostgresValue::Bytea(cow) => bytes_to_sql(cow, ty, out),
                PostgresValue::Boolean(b) => b.to_sql(ty, out),
                #[cfg(feature = "uuid")]
                PostgresValue::Uuid(uuid) => uuid.to_sql(ty, out),
                #[cfg(feature = "serde")]
                PostgresValue::Json(json) => json.to_sql(ty, out),
                #[cfg(feature = "serde")]
                PostgresValue::Jsonb(json) => json.to_sql(ty, out),
                #[cfg(feature = "chrono")]
                PostgresValue::Timestamp(ts) => ts.to_sql(ty, out),
                #[cfg(feature = "chrono")]
                PostgresValue::Date(date) => date.to_sql(ty, out),
                #[cfg(feature = "chrono")]
                PostgresValue::Time(time) => time.to_sql(ty, out),
                #[cfg(feature = "chrono")]
                PostgresValue::TimestampTz(ts) => ts.to_sql(ty, out),
                #[cfg(feature = "chrono")]
                PostgresValue::Interval(dur) => {
                    interval_to_sql(dur.num_seconds(), dur.subsec_nanos(), ty, out)
                }
                #[cfg(feature = "time")]
                PostgresValue::TimeDate(date) => date.to_sql(ty, out),
                #[cfg(feature = "time")]
                PostgresValue::TimeTime(time) => time.to_sql(ty, out),
                #[cfg(feature = "time")]
                PostgresValue::TimeTimestamp(ts) => ts.to_sql(ty, out),
                #[cfg(feature = "time")]
                PostgresValue::TimeTimestampTz(ts) => ts.to_sql(ty, out),
                #[cfg(feature = "time")]
                PostgresValue::TimeInterval(dur) => {
                    interval_to_sql(dur.whole_seconds(), dur.subsec_nanoseconds(), ty, out)
                }
                #[cfg(feature = "jiff")]
                PostgresValue::JiffDate(date) => date.to_sql(ty, out),
                #[cfg(feature = "jiff")]
                PostgresValue::JiffTime(time) => time.to_sql(ty, out),
                #[cfg(feature = "jiff")]
                PostgresValue::JiffDateTime(ts) => ts.to_sql(ty, out),
                #[cfg(feature = "jiff")]
                PostgresValue::JiffTimestamp(ts) => ts.to_sql(ty, out),
                #[cfg(feature = "cidr")]
                PostgresValue::Inet(ip) => ip.to_sql(ty, out),
                #[cfg(feature = "cidr")]
                PostgresValue::Cidr(ip) => ip.to_sql(ty, out),
                // MACADDR / MACADDR8 parameters take the raw bytes; a text
                // parameter takes the `aa:bb:..` form.
                #[cfg(feature = "cidr")]
                PostgresValue::MacAddr(mac) => mac_to_sql(mac, ty, out),
                #[cfg(feature = "cidr")]
                PostgresValue::MacAddr8(mac) => mac_to_sql(mac, ty, out),
                #[cfg(feature = "geo-types")]
                PostgresValue::Point(p) => p.to_sql(ty, out),
                #[cfg(feature = "geo-types")]
                PostgresValue::LineString(ls) => ls.to_sql(ty, out),
                #[cfg(feature = "geo-types")]
                PostgresValue::Rect(rect) => rect.to_sql(ty, out),
                #[cfg(feature = "bit-vec")]
                PostgresValue::BitVec(bits) => bits.to_sql(ty, out),
                PostgresValue::Enum(enum_val) => enum_val.variant_name().to_sql(ty, out),
                PostgresValue::Array(arr) => array_to_sql(arr, ty, out),
            }
        }

        fn accepts(_ty: &Type) -> bool {
            // `to_sql` converts each value to the parameter's type where it can.
            true
        }

        /// Binary, except for a parameter of unspecified type: the server
        /// reads it as the type it infers, and only the text format fits any
        /// type. (A `NULL` and an enum label are the same bytes in either.)
        fn encode_format(&self, ty: &Type) -> Format {
            if ty.oid() == UNSPECIFIED {
                Format::Text
            } else {
                Format::Binary
            }
        }

        #[cfg(feature = "postgres-sync")]
        postgres::types::to_sql_checked!();

        #[cfg(all(feature = "tokio-postgres", not(feature = "postgres-sync")))]
        tokio_postgres::types::to_sql_checked!();
    }
}
