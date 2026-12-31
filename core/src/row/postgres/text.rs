//! The text `PostgreSQL` prints for a value, from its binary wire format.
//!
//! Some SQL types have no Rust type of their own, or have one only with a
//! feature. They are typed as `String`, and the drivers receive them in binary.

use core::error::Error;
use core::fmt;
use core::fmt::Write as _;

use super::{Kind, Type};
use crate::prelude::*;

type Result<T> = core::result::Result<T, Box<dyn Error + Sync + Send>>;

/// Whether [`text`] reads the type.
pub(super) fn is_readable(ty: &Type) -> bool {
    matches!(ty.kind(), Kind::Enum(_))
        || matches!(
            *ty,
            Type::NUMERIC
                | Type::INTERVAL
                | Type::TIMETZ
                | Type::INET
                | Type::CIDR
                | Type::MACADDR
                | Type::MACADDR8
                | Type::BIT
                | Type::VARBIT
                | Type::POINT
                | Type::LINE
                | Type::LSEG
                | Type::BOX
                | Type::PATH
                | Type::POLYGON
                | Type::CIRCLE
        )
}

/// The value as `PostgreSQL` prints it by default.
pub(super) fn text(ty: &Type, raw: &[u8]) -> Result<String> {
    if matches!(ty.kind(), Kind::Enum(_)) {
        return Ok(core::str::from_utf8(raw)?.into());
    }
    let mut value = Reader(raw);
    let mut out = String::new();
    match *ty {
        Type::NUMERIC => numeric(&mut value, &mut out)?,
        Type::INTERVAL => interval(&mut value, &mut out)?,
        Type::TIMETZ => timetz(&mut value, &mut out)?,
        Type::INET | Type::CIDR => network(&mut value, *ty == Type::CIDR, &mut out)?,
        Type::MACADDR | Type::MACADDR8 => {
            for (index, byte) in value.rest().iter().enumerate() {
                let colon = if index == 0 { "" } else { ":" };
                write!(out, "{colon}{byte:02x}")?;
            }
        }
        Type::BIT | Type::VARBIT => {
            let length = usize::try_from(value.i32()?)?;
            let bytes = value.rest();
            if bytes.len() * 8 < length {
                return Err("a bit string is shorter than its length".into());
            }
            out.extend(
                (0..length).map(|bit| match bytes[bit / 8] >> (7 - bit % 8) & 1 {
                    1 => '1',
                    _ => '0',
                }),
            );
        }
        Type::POINT => value.point(&mut out)?,
        Type::LINE => {
            let (a, b, c) = (value.float()?, value.float()?, value.float()?);
            write!(out, "{{{a},{b},{c}}}")?;
        }
        Type::LSEG => value.points(2, "[", "]", &mut out)?,
        Type::BOX => value.points(2, "", "", &mut out)?,
        Type::PATH => {
            let is_closed = value.array::<1>()? == [1];
            let count = value.i32()?;
            let (open, close) = if is_closed { ("(", ")") } else { ("[", "]") };
            value.points(count, open, close, &mut out)?;
        }
        Type::POLYGON => {
            let count = value.i32()?;
            value.points(count, "(", ")", &mut out)?;
        }
        Type::CIRCLE => {
            out.push('<');
            value.point(&mut out)?;
            write!(out, ",{}>", value.float()?)?;
        }
        _ => return Err(format!("cannot read {ty} as text").into()),
    }
    match value.0 {
        [] => Ok(out),
        _ => Err(format!("a value of {ty} has more bytes than expected").into()),
    }
}

/// A `float8`, written the way the server writes it: in full from 0.0001 to
/// 999999999999999, and as `1e+20` or `1e-10` outside that range.
struct Float(f64);

impl fmt::Display for Float {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(value) = *self;
        if value.is_infinite() {
            return f.write_str(if value > 0.0 { "Infinity" } else { "-Infinity" });
        }
        let digits = format!("{value:e}");
        match digits.split_once('e') {
            Some((digits, exponent)) => match exponent.parse::<i32>() {
                Ok(exponent) if !(-4..15).contains(&exponent) => {
                    write!(f, "{digits}e{exponent:+03}")
                }
                _ => write!(f, "{value}"),
            },
            None => write!(f, "{value}"),
        }
    }
}

/// Big-endian fields, from the front.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (value, rest) = self
            .0
            .split_first_chunk()
            .ok_or("a value has fewer bytes than expected")?;
        self.0 = rest;
        Ok(*value)
    }

    fn i16(&mut self) -> Result<i16> {
        self.array().map(i16::from_be_bytes)
    }

    fn i32(&mut self) -> Result<i32> {
        self.array().map(i32::from_be_bytes)
    }

    fn i64(&mut self) -> Result<i64> {
        self.array().map(i64::from_be_bytes)
    }

    fn float(&mut self) -> Result<Float> {
        self.array().map(f64::from_be_bytes).map(Float)
    }

    fn rest(&mut self) -> &'a [u8] {
        core::mem::take(&mut self.0)
    }

    fn point(&mut self, out: &mut String) -> Result<()> {
        let (x, y) = (self.float()?, self.float()?);
        Ok(write!(out, "({x},{y})")?)
    }

    fn points(&mut self, count: i32, open: &str, close: &str, out: &mut String) -> Result<()> {
        out.push_str(open);
        for index in 0..count {
            if index > 0 {
                out.push(',');
            }
            self.point(out)?;
        }
        out.push_str(close);
        Ok(())
    }
}

/// Groups of four decimal digits, the first of which counts `10000^weight`.
fn numeric(value: &mut Reader<'_>, out: &mut String) -> Result<()> {
    let count = value.i16()?;
    let weight = i32::from(value.i16()?);
    let sign = value.array::<2>()?;
    let scale = usize::try_from(value.i16()?)?;
    match u16::from_be_bytes(sign) {
        0 => {}
        0x4000 => out.push('-'),
        0xC000 => out.push_str("NaN"),
        0xD000 => out.push_str("Infinity"),
        0xF000 => out.push_str("-Infinity"),
        sign => return Err(format!("unknown numeric sign {sign:#x}").into()),
    }
    if sign[0] >= 0xC0 {
        return Ok(());
    }
    let groups = (0..count)
        .map(|_| value.i16())
        .collect::<Result<Vec<_>>>()?;
    let group = |position: i32| {
        usize::try_from(weight - position)
            .ok()
            .and_then(|index| groups.get(index))
            .copied()
            .unwrap_or(0)
    };
    write!(out, "{}", group(weight.max(0)))?;
    for position in (0..weight).rev() {
        write!(out, "{:04}", group(position))?;
    }
    if scale > 0 {
        out.push('.');
        let end = out.len() + scale;
        for position in 1.. {
            if out.len() >= end {
                break;
            }
            write!(out, "{:04}", group(-position))?;
        }
        out.truncate(end);
    }
    Ok(())
}

/// `1 year 2 mons 3 days 04:05:06.7`. Each part has its own sign.
fn interval(value: &mut Reader<'_>, out: &mut String) -> Result<()> {
    let (micros, days, months) = (value.i64()?, value.i32()?, value.i32()?);
    match (micros, days, months) {
        (i64::MAX, i32::MAX, i32::MAX) => out.push_str("infinity"),
        (i64::MIN, i32::MIN, i32::MIN) => out.push_str("-infinity"),
        _ => {}
    }
    if !out.is_empty() {
        return Ok(());
    }
    let mut is_after_negative = false;
    for (count, unit) in [(months / 12, "year"), (months % 12, "mon"), (days, "day")] {
        if count != 0 {
            let space = if out.is_empty() { "" } else { " " };
            let plus = if is_after_negative && count > 0 {
                "+"
            } else {
                ""
            };
            let plural = if count == 1 { "" } else { "s" };
            write!(out, "{space}{plus}{count} {unit}{plural}")?;
            is_after_negative = count < 0;
        }
    }
    if micros != 0 || out.is_empty() {
        let space = if out.is_empty() { "" } else { " " };
        let sign = match micros < 0 {
            true => "-",
            false if is_after_negative => "+",
            false => "",
        };
        write!(out, "{space}{sign}")?;
        clock(micros.unsigned_abs(), out)?;
    }
    Ok(())
}

/// `04:05:06.7+02`. The binary offset counts seconds west of UTC.
fn timetz(value: &mut Reader<'_>, out: &mut String) -> Result<()> {
    clock(value.i64()?.unsigned_abs(), out)?;
    let west = value.i32()?;
    let offset = west.unsigned_abs();
    let sign = if west > 0 { '-' } else { '+' };
    write!(out, "{sign}{:02}", offset / 3600)?;
    if !offset.is_multiple_of(3600) {
        write!(out, ":{:02}", offset / 60 % 60)?;
    }
    if !offset.is_multiple_of(60) {
        write!(out, ":{:02}", offset % 60)?;
    }
    Ok(())
}

/// `HH:MM:SS`, with the digits of a second that are not zero.
fn clock(micros: u64, out: &mut String) -> Result<()> {
    let seconds = micros / 1_000_000;
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);
    write!(out, "{hours:02}:{minutes:02}:{:02}", seconds % 60)?;
    let fraction = micros % 1_000_000;
    if fraction != 0 {
        write!(out, ".{fraction:06}")?;
        out.truncate(out.trim_end_matches('0').len());
    }
    Ok(())
}

/// The address and its netmask, which an `inet` of one host leaves out.
fn network(value: &mut Reader<'_>, is_cidr: bool, out: &mut String) -> Result<()> {
    let [_family, bits, _is_cidr, length] = value.array()?;
    match length {
        4 => write!(out, "{}", core::net::Ipv4Addr::from(value.array::<4>()?))?,
        16 => {
            let address = core::net::Ipv6Addr::from(value.array::<16>()?);
            match address.segments() {
                // PostgreSQL writes the IPv4 address of `::1.2.3.4` so.
                [0, 0, 0, 0, 0, 0, high, _] if high != 0 => {
                    let [.., a, b, c, d] = address.octets();
                    write!(out, "::{}", core::net::Ipv4Addr::new(a, b, c, d))?;
                }
                _ => write!(out, "{address}")?,
            }
        }
        _ => return Err(format!("an address of {length} bytes").into()),
    }
    if is_cidr || u32::from(bits) != u32::from(length) * 8 {
        write!(out, "/{bits}")?;
    }
    Ok(())
}
