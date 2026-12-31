//! Date and time values in the text `PostgreSQL` writes and reads.
//!
//! Drivers that bind and decode binary values (`postgres`, `tokio-postgres`)
//! do not use this. Text reaches drizzle from a relational query's JSON
//! (`json_build_object` writes ISO 8601, with `T` between date and time) and
//! from the AWS Data API (ISO `DateStyle`, with a space). Both write:
//!
//! - a year past 9999 with more digits: `10000-01-01`;
//! - a year before 1 AD with a ` BC` suffix: `0001-01-01 BC` is year 0 of
//!   the proleptic Gregorian calendar `chrono`, `time` and `jiff` use, as
//!   `PostgreSQL` numbers no year 0;
//! - an offset of whole hours as `+05`, and one with seconds as `+05:53:28`
//!   (a zone's local mean time before standard time, such as
//!   `Asia/Calcutta` before 1900).
//!
//! Values are written back in the same forms, so a parameter outside years
//! 1 to 9999 reaches the server as the value it is.

use super::FromPostgresText;
use crate::prelude::*;
#[cfg(feature = "aws-data-api")]
use core::fmt::Write as _;
use drizzle_core::error::DrizzleError;

/// A calendar date. `year` is astronomical: 0 is 1 BC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ymd {
    pub(crate) year: i32,
    pub(crate) month: u8,
    pub(crate) day: u8,
}

/// A time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hms {
    pub(crate) hour: u8,
    pub(crate) minute: u8,
    pub(crate) second: u8,
    pub(crate) nanosecond: u32,
}

/// A date and time, with the UTC offset in seconds when the text has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Timestamp {
    pub(crate) date: Ymd,
    pub(crate) time: Hms,
    pub(crate) offset: Option<i32>,
}

fn invalid(text: &str, kind: &str) -> DrizzleError {
    DrizzleError::ConversionError(format!("invalid PostgreSQL {kind} text {text:?}").into())
}

/// Reads ASCII digits off the front of `rest`.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl Cursor<'_> {
    /// Reads `min..=max` digits; `None` when fewer than `min` are there.
    fn number(&mut self, min: usize, max: usize) -> Option<u32> {
        let len = self
            .rest
            .iter()
            .take(max)
            .take_while(|b| b.is_ascii_digit())
            .count();
        if len < min {
            return None;
        }
        let (digits, rest) = self.rest.split_at(len);
        self.rest = rest;
        Some(
            digits
                .iter()
                .fold(0, |n, digit| n * 10 + u32::from(digit - b'0')),
        )
    }

    fn eat(&mut self, byte: u8) -> bool {
        let matched = self.rest.first() == Some(&byte);
        if matched {
            self.rest = &self.rest[1..];
        }
        matched
    }

    fn two_digits(&mut self) -> Option<u8> {
        self.number(2, 2).and_then(|n| u8::try_from(n).ok())
    }

    /// `YYYY-MM-DD`, the year with four or more digits.
    fn date(&mut self) -> Option<(u32, u8, u8)> {
        let year = self.number(4, 7)?;
        if !self.eat(b'-') {
            return None;
        }
        let month = self.two_digits()?;
        if !self.eat(b'-') {
            return None;
        }
        Some((year, month, self.two_digits()?))
    }

    /// `HH:MM:SS[.fraction]`. Digits past nanoseconds are dropped.
    fn time(&mut self) -> Option<Hms> {
        let hour = self.two_digits()?;
        if !self.eat(b':') {
            return None;
        }
        let minute = self.two_digits()?;
        if !self.eat(b':') {
            return None;
        }
        let second = self.two_digits()?;
        let mut nanosecond = 0;
        if self.eat(b'.') {
            let len = self.rest.iter().take_while(|b| b.is_ascii_digit()).count();
            if len == 0 {
                return None;
            }
            let (digits, rest) = self.rest.split_at(len);
            self.rest = rest;
            for (place, digit) in digits.iter().take(9).enumerate() {
                nanosecond += u32::from(digit - b'0') * 10_u32.pow(8 - u32::try_from(place).ok()?);
            }
        }
        Some(Hms {
            hour,
            minute,
            second,
            nanosecond,
        })
    }

    /// `±HH[:MM[:SS]]` in seconds, or `None` when no offset follows.
    fn offset(&mut self) -> Result<Option<i32>, ()> {
        let sign = if self.eat(b'+') {
            1
        } else if self.eat(b'-') {
            -1
        } else {
            return Ok(None);
        };
        let mut seconds = i32::from(self.two_digits().ok_or(())?) * 3600;
        for unit in [60, 1] {
            if !self.eat(b':') {
                break;
            }
            seconds += i32::from(self.two_digits().ok_or(())?) * unit;
        }
        Ok(Some(sign * seconds))
    }
}

/// Splits a trailing ` BC` off `text`.
fn strip_era(text: &str) -> (&str, bool) {
    text.strip_suffix(" BC")
        .map_or((text, false), |text| (text, true))
}

/// The astronomical year of a `PostgreSQL` year: `1 BC` is 0.
fn astronomical_year(year: u32, bc: bool) -> Option<i32> {
    let year = i32::try_from(year).ok()?;
    if bc {
        (year >= 1).then(|| 1 - year)
    } else {
        Some(year)
    }
}

/// Parses a `date`: `YYYY-MM-DD[ BC]`.
pub(crate) fn parse_date(text: &str) -> Result<Ymd, DrizzleError> {
    let (body, bc) = strip_era(text);
    let mut cursor = Cursor {
        rest: body.as_bytes(),
    };
    cursor
        .date()
        .filter(|_| cursor.rest.is_empty())
        .and_then(|(year, month, day)| {
            Some(Ymd {
                year: astronomical_year(year, bc)?,
                month,
                day,
            })
        })
        .ok_or_else(|| invalid(text, "date"))
}

/// Parses a `time` or `timetz`: `HH:MM:SS[.fraction][±HH[:MM[:SS]]]`.
pub(crate) fn parse_time(text: &str) -> Result<(Hms, Option<i32>), DrizzleError> {
    let mut cursor = Cursor {
        rest: text.as_bytes(),
    };
    let time = cursor.time().ok_or_else(|| invalid(text, "time"))?;
    let offset = cursor.offset().map_err(|()| invalid(text, "time"))?;
    if !cursor.rest.is_empty() {
        return Err(invalid(text, "time"));
    }
    Ok((time, offset))
}

/// Parses a `timestamp` or `timestamptz`:
/// `YYYY-MM-DD[ T]HH:MM:SS[.fraction][±HH[:MM[:SS]]][ BC]`.
pub(crate) fn parse_timestamp(text: &str) -> Result<Timestamp, DrizzleError> {
    let (body, bc) = strip_era(text);
    let mut cursor = Cursor {
        rest: body.as_bytes(),
    };
    let parsed = (|| {
        let (year, month, day) = cursor.date()?;
        if !cursor.eat(b' ') && !cursor.eat(b'T') {
            return None;
        }
        let time = cursor.time()?;
        let offset = cursor.offset().ok()?;
        cursor.rest.is_empty().then_some(())?;
        Some(Timestamp {
            date: Ymd {
                year: astronomical_year(year, bc)?,
                month,
                day,
            },
            time,
            offset,
        })
    })();
    parsed.ok_or_else(|| invalid(text, "timestamp"))
}

/// The ` BC` suffix a date in `year` (astronomical) is written with.
#[cfg(feature = "aws-data-api")]
const fn era(year: i32) -> &'static str {
    if year < 1 { " BC" } else { "" }
}

#[cfg(feature = "aws-data-api")]
fn push_date(out: &mut String, date: Ymd) {
    let year = if date.year < 1 {
        1 - i64::from(date.year)
    } else {
        i64::from(date.year)
    };
    let _ = write!(out, "{year:04}-{:02}-{:02}", date.month, date.day);
}

/// Writes `time` as `HH:MM:SS[.fraction]`, trailing zeros of the fraction
/// trimmed.
#[cfg(feature = "aws-data-api")]
pub(crate) fn format_time(time: Hms) -> String {
    let mut out = String::with_capacity(18);
    // chrono keeps a leap second as a nanosecond count past one second;
    // PostgreSQL reads second 60 as the next second.
    let (second, nanosecond) = if time.nanosecond >= 1_000_000_000 {
        (time.second + 1, time.nanosecond - 1_000_000_000)
    } else {
        (time.second, time.nanosecond)
    };
    let _ = write!(out, "{:02}:{:02}:{second:02}", time.hour, time.minute);
    if nanosecond != 0 {
        let fraction = format!("{nanosecond:09}");
        out.push('.');
        out.push_str(fraction.trim_end_matches('0'));
    }
    out
}

/// Writes `date` as `YYYY-MM-DD[ BC]`.
#[cfg(feature = "aws-data-api")]
pub(crate) fn format_date(date: Ymd) -> String {
    let mut out = String::with_capacity(13);
    push_date(&mut out, date);
    out.push_str(era(date.year));
    out
}

/// Writes a date and time as `YYYY-MM-DD HH:MM:SS[.fraction][ BC]`.
#[cfg(feature = "aws-data-api")]
pub(crate) fn format_timestamp(date: Ymd, time: Hms) -> String {
    let mut out = String::with_capacity(32);
    push_date(&mut out, date);
    out.push(' ');
    out.push_str(&format_time(time));
    out.push_str(era(date.year));
    out
}

/// The UTC date and time of a local date and time `offset` seconds east of
/// UTC. Calendar arithmetic on plain integers, so the result may fall
/// outside the range of the type the value came from (`time` ends at year
/// 9999).
#[cfg(all(feature = "time", feature = "aws-data-api"))]
pub(crate) fn to_utc(date: Ymd, time: Hms, offset: i32) -> (Ymd, Hms) {
    // Days since 1970-01-01 in the proleptic Gregorian calendar, after
    // Howard Hinnant's `days_from_civil`.
    let (month, day) = (i64::from(date.month), i64::from(date.day));
    let year = i64::from(date.year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;

    let seconds = days * 86_400
        + i64::from(time.hour) * 3600
        + i64::from(time.minute) * 60
        + i64::from(time.second)
        - i64::from(offset);
    let (days, second_of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));

    // Hinnant's `civil_from_days`.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    let narrow = |value: i64| u8::try_from(value).expect("a calendar field fits u8");
    (
        Ymd {
            year: i32::try_from(year).expect("a day away from an i32 year fits i32"),
            month: narrow(month),
            day: narrow(day),
        },
        Hms {
            hour: narrow(second_of_day / 3600),
            minute: narrow(second_of_day / 60 % 60),
            second: narrow(second_of_day % 60),
            nanosecond: time.nanosecond,
        },
    )
}

/// Parses an `interval` into `(seconds, nanoseconds)`, both with its sign.
///
/// Reads what [`format_interval`] writes and each `IntervalStyle` of the
/// server: `1 day 02:03:04.5`, `@ 1 day 2 hours ago`, `P1DT2H`, `1 2:03:04`.
/// Years and months are an error, because their length varies.
#[cfg(any(feature = "chrono", feature = "time"))]
pub(crate) fn parse_interval(text: &str) -> Result<(i64, i32), DrizzleError> {
    if matches!(text, "infinity" | "-infinity") {
        return Err(DrizzleError::ConversionError(
            "an infinite interval has no length; read it as `String`".into(),
        ));
    }
    let parsed = match text.strip_prefix('P') {
        Some(iso) => iso_interval(iso),
        None => interval_words(text),
    };
    let Interval { months, nanos } = parsed.ok_or_else(|| invalid(text, "interval"))?;
    if months {
        return Err(DrizzleError::ConversionError(
            "an interval of months or years has no fixed length; read it as `String`".into(),
        ));
    }
    let seconds = i64::try_from(nanos / NANOS).map_err(|_| invalid(text, "interval"))?;
    let nanos = i32::try_from(nanos % NANOS).map_err(|_| invalid(text, "interval"))?;
    Ok((seconds, nanos))
}

/// The nanoseconds in a second.
#[cfg(any(feature = "chrono", feature = "time"))]
const NANOS: i128 = 1_000_000_000;

#[cfg(any(feature = "chrono", feature = "time"))]
#[derive(Default)]
struct Interval {
    /// Whether it has years or months.
    months: bool,
    nanos: i128,
}

#[cfg(any(feature = "chrono", feature = "time"))]
impl Interval {
    /// Adds `count` of `unit`, the count in billionths.
    fn add(&mut self, count: i128, unit: &str) -> Option<()> {
        let seconds = match unit.strip_suffix('s').unwrap_or(unit) {
            "year" | "mon" => {
                self.months |= count != 0;
                0
            }
            "day" => 86_400,
            "hour" => 3600,
            "min" => 60,
            "sec" | "second" => 1,
            _ => return None,
        };
        self.nanos += count * seconds;
        Some(())
    }
}

/// `1 day 02:03:04.5`, `@ 1 day 2 hours ago`, `1 2:03:04` or `+1-2 -3
/// +4:05:06`.
#[cfg(any(feature = "chrono", feature = "time"))]
fn interval_words(text: &str) -> Option<Interval> {
    let mut interval = Interval::default();
    let mut words = text.split_ascii_whitespace().peekable();
    let is_verbose = words.next_if_eq(&"@").is_some();
    // The sign of `-1 2:03:04` is that of the time too.
    let mut is_time_negative = false;
    while let Some(word) = words.next() {
        if is_verbose && word == "ago" {
            interval.nanos = -interval.nanos;
        } else if word.contains(':') {
            let (is_negative, clock) = strip_sign(word);
            let mut clock = clock.split(':');
            let mut nanos = 0;
            for unit in [3600, 60, 1] {
                nanos += decimal(clock.next()?)? * unit;
            }
            if clock.next().is_some() {
                return None;
            }
            let is_negative = is_negative || (is_time_negative && !word.starts_with('+'));
            interval.nanos += if is_negative { -nanos } else { nanos };
        } else if let Some((years, months)) = strip_sign(word).1.split_once('-') {
            interval.add(decimal(years)? + decimal(months)?, "mon")?;
        } else if let Some(unit) =
            words.next_if(|next| next.starts_with(|c: char| c.is_ascii_lowercase()))
        {
            interval.add(signed_decimal(word)?, unit)?;
        } else if words.peek().is_some() {
            is_time_negative = word.starts_with('-');
            interval.add(signed_decimal(word)?, "day")?;
        } else {
            interval.add(signed_decimal(word)?, "sec")?;
        }
    }
    (!text.is_empty()).then_some(interval)
}

/// `P1DT2H3M4.5S`, without the `P`. Each count has its own sign.
#[cfg(any(feature = "chrono", feature = "time"))]
fn iso_interval(text: &str) -> Option<Interval> {
    let mut interval = Interval::default();
    let (date, time) = text.split_once('T').unwrap_or((text, ""));
    for (mut rest, units) in [
        (date, &[('Y', "year"), ('M', "mon"), ('D', "day")]),
        (time, &[('H', "hour"), ('M', "min"), ('S', "sec")]),
    ] {
        while let Some(at) = rest.find(|c: char| c.is_ascii_uppercase()) {
            let (count, after) = rest.split_at(at);
            let designator = after.chars().next()?;
            let (_, unit) = units.iter().find(|(unit, _)| *unit == designator)?;
            interval.add(signed_decimal(count)?, unit)?;
            rest = &after[1..];
        }
        if !rest.is_empty() {
            return None;
        }
    }
    (!text.is_empty()).then_some(interval)
}

/// Whether a number is negative, and the number without its sign.
#[cfg(any(feature = "chrono", feature = "time"))]
fn strip_sign(text: &str) -> (bool, &str) {
    text.strip_prefix('-').map_or_else(
        || (false, text.strip_prefix('+').unwrap_or(text)),
        |text| (true, text),
    )
}

#[cfg(any(feature = "chrono", feature = "time"))]
fn signed_decimal(text: &str) -> Option<i128> {
    let (is_negative, text) = strip_sign(text);
    decimal(text).map(|value| if is_negative { -value } else { value })
}

/// `4.5` in billionths, without further digits.
#[cfg(any(feature = "chrono", feature = "time"))]
fn decimal(text: &str) -> Option<i128> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let is_digits = |digits: &str| digits.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !is_digits(whole) || !is_digits(fraction) {
        return None;
    }
    let mut value = i128::from(whole.parse::<u64>().ok()?);
    for place in 0..9 {
        let digit = fraction
            .as_bytes()
            .get(place)
            .map_or(0, |digit| digit - b'0');
        value = value * 10 + i128::from(digit);
    }
    Some(value)
}

/// Formats `(seconds, nanoseconds)` (same sign) as the `{n}[.fffffffff]
/// seconds` text [`parse_interval`] reads back.
#[cfg(any(feature = "chrono", feature = "time"))]
pub(crate) fn format_interval(secs: i64, nanos: i32) -> String {
    let negative = secs < 0 || nanos < 0;
    let sign = if negative { "-" } else { "" };
    let (secs, nanos) = (secs.unsigned_abs(), nanos.unsigned_abs());
    if nanos == 0 {
        format!("{sign}{secs} seconds")
    } else {
        format!("{sign}{secs}.{nanos:09} seconds")
    }
}

fn out_of_range(text: &str, target: &str) -> DrizzleError {
    DrizzleError::ConversionError(format!("{text:?} is out of range for {target}").into())
}

/// A time of day read with an offset (a `timetz`) would lose the offset.
fn reject_offset(text: &str, offset: Option<i32>, target: &str) -> Result<(), DrizzleError> {
    match offset {
        None => Ok(()),
        Some(_) => Err(DrizzleError::ConversionError(
            format!("{text:?} has a UTC offset, which {target} cannot hold").into(),
        )),
    }
}

#[cfg(feature = "chrono")]
mod chrono_impls {
    use super::{
        DrizzleError, FromPostgresText, Hms, Timestamp, Ymd, out_of_range, parse_date, parse_time,
        parse_timestamp, reject_offset,
    };
    use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};
    #[cfg(feature = "aws-data-api")]
    use chrono::{Datelike, Timelike};

    #[cfg(feature = "aws-data-api")]
    pub(crate) fn ymd(date: NaiveDate) -> Ymd {
        Ymd {
            year: date.year(),
            month: u8::try_from(date.month()).expect("a month fits u8"),
            day: u8::try_from(date.day()).expect("a day fits u8"),
        }
    }

    #[cfg(feature = "aws-data-api")]
    pub(crate) fn hms(time: NaiveTime) -> Hms {
        Hms {
            hour: u8::try_from(time.hour()).expect("an hour fits u8"),
            minute: u8::try_from(time.minute()).expect("a minute fits u8"),
            second: u8::try_from(time.second()).expect("a second fits u8"),
            nanosecond: time.nanosecond(),
        }
    }

    fn date(text: &str, date: Ymd) -> Result<NaiveDate, DrizzleError> {
        NaiveDate::from_ymd_opt(date.year, date.month.into(), date.day.into())
            .ok_or_else(|| out_of_range(text, "chrono::NaiveDate"))
    }

    fn time(text: &str, time: Hms) -> Result<NaiveTime, DrizzleError> {
        NaiveTime::from_hms_nano_opt(
            time.hour.into(),
            time.minute.into(),
            time.second.into(),
            time.nanosecond,
        )
        .ok_or_else(|| out_of_range(text, "chrono::NaiveTime"))
    }

    fn zoned(text: &str, value: Timestamp) -> Result<DateTime<FixedOffset>, DrizzleError> {
        let local = NaiveDateTime::new(date(text, value.date)?, time(text, value.time)?);
        FixedOffset::east_opt(value.offset.unwrap_or(0))
            .and_then(|offset| local.and_local_timezone(offset).single())
            .ok_or_else(|| out_of_range(text, "chrono::DateTime"))
    }

    impl FromPostgresText for NaiveDate {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            date(text, parse_date(text)?)
        }
    }

    impl FromPostgresText for NaiveTime {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let (value, offset) = parse_time(text)?;
            reject_offset(text, offset, "chrono::NaiveTime")?;
            time(text, value)
        }
    }

    impl FromPostgresText for NaiveDateTime {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let value = parse_timestamp(text)?;
            reject_offset(text, value.offset, "chrono::NaiveDateTime")?;
            Ok(Self::new(date(text, value.date)?, time(text, value.time)?))
        }
    }

    impl FromPostgresText for chrono::Duration {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let (seconds, nanoseconds) = super::parse_interval(text)?;
            Self::try_seconds(seconds)
                .and_then(|whole| whole.checked_add(&Self::nanoseconds(nanoseconds.into())))
                .ok_or_else(|| out_of_range(text, "chrono::Duration"))
        }
    }

    impl FromPostgresText for DateTime<FixedOffset> {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            zoned(text, parse_timestamp(text)?)
        }
    }

    /// Text without an offset is UTC.
    impl FromPostgresText for DateTime<Utc> {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            zoned(text, parse_timestamp(text)?).map(|value| value.with_timezone(&Utc))
        }
    }
}

#[cfg(all(feature = "chrono", feature = "aws-data-api"))]
pub(crate) use chrono_impls::{hms as chrono_hms, ymd as chrono_ymd};

#[cfg(feature = "time")]
mod time_impls {
    use super::{
        DrizzleError, FromPostgresText, Hms, Timestamp, Ymd, out_of_range, parse_date, parse_time,
        parse_timestamp, reject_offset,
    };
    use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

    #[cfg(feature = "aws-data-api")]
    pub(crate) fn ymd(date: Date) -> Ymd {
        Ymd {
            year: date.year(),
            month: u8::from(date.month()),
            day: date.day(),
        }
    }

    #[cfg(feature = "aws-data-api")]
    pub(crate) fn hms(time: Time) -> Hms {
        Hms {
            hour: time.hour(),
            minute: time.minute(),
            second: time.second(),
            nanosecond: time.nanosecond(),
        }
    }

    fn date(text: &str, date: Ymd) -> Result<Date, DrizzleError> {
        Month::try_from(date.month)
            .ok()
            .and_then(|month| Date::from_calendar_date(date.year, month, date.day).ok())
            .ok_or_else(|| out_of_range(text, "time::Date"))
    }

    fn time(text: &str, time: Hms) -> Result<Time, DrizzleError> {
        Time::from_hms_nano(time.hour, time.minute, time.second, time.nanosecond)
            .map_err(|_| out_of_range(text, "time::Time"))
    }

    fn primitive(text: &str, value: Timestamp) -> Result<PrimitiveDateTime, DrizzleError> {
        Ok(PrimitiveDateTime::new(
            date(text, value.date)?,
            time(text, value.time)?,
        ))
    }

    impl FromPostgresText for Date {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            date(text, parse_date(text)?)
        }
    }

    impl FromPostgresText for Time {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let (value, offset) = parse_time(text)?;
            reject_offset(text, offset, "time::Time")?;
            time(text, value)
        }
    }

    impl FromPostgresText for PrimitiveDateTime {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let value = parse_timestamp(text)?;
            reject_offset(text, value.offset, "time::PrimitiveDateTime")?;
            primitive(text, value)
        }
    }

    impl FromPostgresText for time::Duration {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            super::parse_interval(text).map(|(seconds, nanos)| Self::new(seconds, nanos))
        }
    }

    impl FromPostgresText for OffsetDateTime {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let value = parse_timestamp(text)?;
            let offset = UtcOffset::from_whole_seconds(value.offset.unwrap_or(0))
                .map_err(|_| out_of_range(text, "time::OffsetDateTime"))?;
            Ok(primitive(text, value)?.assume_offset(offset))
        }
    }
}

#[cfg(all(feature = "time", feature = "aws-data-api"))]
pub(crate) use time_impls::{hms as time_hms, ymd as time_ymd};

#[cfg(feature = "jiff")]
mod jiff_impls {
    use super::{
        DrizzleError, FromPostgresText, Hms, Ymd, out_of_range, parse_date, parse_time,
        parse_timestamp, reject_offset,
    };
    use jiff::civil::{Date, DateTime, Time};
    use jiff::tz::Offset;

    #[cfg(feature = "aws-data-api")]
    pub(crate) fn ymd(date: Date) -> Ymd {
        Ymd {
            year: i32::from(date.year()),
            month: u8::try_from(date.month()).expect("a month is positive"),
            day: u8::try_from(date.day()).expect("a day is positive"),
        }
    }

    #[cfg(feature = "aws-data-api")]
    pub(crate) fn hms(time: Time) -> Hms {
        Hms {
            hour: u8::try_from(time.hour()).expect("an hour is not negative"),
            minute: u8::try_from(time.minute()).expect("a minute is not negative"),
            second: u8::try_from(time.second()).expect("a second is not negative"),
            nanosecond: u32::try_from(time.subsec_nanosecond())
                .expect("a nanosecond is not negative"),
        }
    }

    fn date(text: &str, date: Ymd) -> Result<Date, DrizzleError> {
        let year = i16::try_from(date.year).map_err(|_| out_of_range(text, "jiff::civil::Date"))?;
        Date::new(year, date.month.cast_signed(), date.day.cast_signed())
            .map_err(|_| out_of_range(text, "jiff::civil::Date"))
    }

    fn time(text: &str, time: Hms) -> Result<Time, DrizzleError> {
        Time::new(
            time.hour.cast_signed(),
            time.minute.cast_signed(),
            time.second.cast_signed(),
            i32::try_from(time.nanosecond).map_err(|_| out_of_range(text, "jiff::civil::Time"))?,
        )
        .map_err(|_| out_of_range(text, "jiff::civil::Time"))
    }

    impl FromPostgresText for Date {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            date(text, parse_date(text)?)
        }
    }

    impl FromPostgresText for Time {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let (value, offset) = parse_time(text)?;
            reject_offset(text, offset, "jiff::civil::Time")?;
            time(text, value)
        }
    }

    impl FromPostgresText for DateTime {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let value = parse_timestamp(text)?;
            reject_offset(text, value.offset, "jiff::civil::DateTime")?;
            Ok(Self::from_parts(
                date(text, value.date)?,
                time(text, value.time)?,
            ))
        }
    }

    /// Text without an offset is UTC.
    impl FromPostgresText for jiff::Timestamp {
        fn from_postgres_text(text: &str) -> Result<Self, DrizzleError> {
            let value = parse_timestamp(text)?;
            let civil = DateTime::from_parts(date(text, value.date)?, time(text, value.time)?);
            Offset::from_seconds(value.offset.unwrap_or(0))
                .and_then(|offset| offset.to_timestamp(civil))
                .map_err(|_| out_of_range(text, "jiff::Timestamp"))
        }
    }
}

#[cfg(all(feature = "jiff", feature = "aws-data-api"))]
pub(crate) use jiff_impls::{hms as jiff_hms, ymd as jiff_ymd};

#[cfg(test)]
mod tests {
    use super::*;

    const fn ymd(year: i32, month: u8, day: u8) -> Ymd {
        Ymd { year, month, day }
    }

    const fn hms(hour: u8, minute: u8, second: u8, nanosecond: u32) -> Hms {
        Hms {
            hour,
            minute,
            second,
            nanosecond,
        }
    }

    #[cfg(any(feature = "chrono", feature = "time"))]
    #[test]
    fn intervals_of_every_style() {
        const DAY: i64 = 86_400;
        let half = 500_000_000;
        for (texts, expected) in [
            (
                &[
                    "1 day 02:00:00.5",
                    "@ 1 day 2 hours 0.5 secs",
                    "P1DT2H0.5S",
                    "1 2:00:00.5",
                ][..],
                (DAY + 7200, half),
            ),
            (&["00:00:00", "@ 0", "PT0S", "0", "0 seconds"], (0, 0)),
            (
                &[
                    "-1 days -02:00:00",
                    "@ 1 day 2 hours ago",
                    "P-1DT-2H",
                    "-1 2:00:00",
                ],
                (-DAY - 7200, 0),
            ),
            (
                &[
                    "1 day -02:00:00",
                    "@ 1 day -2 hours",
                    "P1DT-2H",
                    "+0-0 +1 -2:00:00",
                ],
                (DAY - 7200, 0),
            ),
            (
                &[
                    "-1 days +02:00:00",
                    "@ 1 day -2 hours ago",
                    "P-1DT2H",
                    "+0-0 -1 +2:00:00",
                ],
                (7200 - DAY, 0),
            ),
            (
                &[
                    "-00:00:00.5",
                    "@ 0.5 secs ago",
                    "PT-0.5S",
                    "-0:00:00.5",
                    "-0.5 seconds",
                ],
                (0, -half),
            ),
            (
                &["-3 days", "@ 3 days ago", "P-3D", "-3 0:00:00"],
                (-3 * DAY, 0),
            ),
            (&["1 day -00:00:00.5"], (DAY - 1, half)),
            (
                &[
                    "00:01:00",
                    "@ 1 min",
                    "PT1M",
                    "0:01:00",
                    "60.0000000009 seconds",
                ],
                (60, 0),
            ),
        ] {
            for text in texts {
                assert_eq!(parse_interval(text).unwrap(), expected, "{text}");
            }
        }
        for text in [
            "1 mon",
            "@ 1 year -3 days ago",
            "P1M",
            "0-1",
            "-1-0 -3 +0:00:00",
        ] {
            let error = parse_interval(text).unwrap_err().to_string();
            assert!(error.contains("months"), "{text}: {error}");
        }
        for text in ["infinity", "-infinity"] {
            let error = parse_interval(text).unwrap_err().to_string();
            assert!(error.contains("infinite"), "{text}: {error}");
        }
        for text in [
            "", "P", "ago", "1:2", "1:2:3:4", "P1H", "P1", "1 week", "1.5.5", "é",
        ] {
            assert!(parse_interval(text).is_err(), "{text}");
        }
        assert_eq!(format_interval(-1, -500_000_000), "-1.500000000 seconds");
        assert_eq!(format_interval(0, -250_000_000), "-0.250000000 seconds");
        assert_eq!(format_interval(3, 0), "3 seconds");
    }

    #[test]
    fn dates_outside_years_1_to_9999_round_trip() {
        for (text, date) in [
            ("0001-01-01", ymd(1, 1, 1)),
            ("0099-12-31", ymd(99, 12, 31)),
            ("9999-12-31", ymd(9999, 12, 31)),
            ("10000-01-01", ymd(10000, 1, 1)),
            ("0001-01-01 BC", ymd(0, 1, 1)),
            ("0044-03-15 BC", ymd(-43, 3, 15)),
        ] {
            assert_eq!(parse_date(text).unwrap(), date, "{text}");
            #[cfg(feature = "aws-data-api")]
            assert_eq!(format_date(date), text);
        }
        for text in [
            "+10000-01-01",
            "-0001-01-01",
            "0000-01-01 BC",
            "01-01-01",
            "2020-1-01",
        ] {
            assert!(parse_date(text).is_err(), "{text}");
        }
    }

    #[test]
    fn timestamps_read_both_separators_offsets_and_eras() {
        let parsed = parse_timestamp("0001-01-01T00:17:30+00:17:30 BC").unwrap();
        assert_eq!(
            parsed,
            Timestamp {
                date: ymd(0, 1, 1),
                time: hms(0, 17, 30, 0),
                offset: Some(17 * 60 + 30),
            }
        );
        let parsed = parse_timestamp("1800-01-01 05:53:28.25+05:53:28").unwrap();
        assert_eq!(parsed.time, hms(5, 53, 28, 250_000_000));
        assert_eq!(parsed.offset, Some(5 * 3600 + 53 * 60 + 28));
        assert_eq!(
            parse_timestamp("2020-01-01 00:00:00-08").unwrap().offset,
            Some(-8 * 3600)
        );
        assert_eq!(
            parse_timestamp("10000-01-01T01:02:03.000004").unwrap(),
            Timestamp {
                date: ymd(10000, 1, 1),
                time: hms(1, 2, 3, 4_000),
                offset: None,
            }
        );
        for text in [
            "2020-01-01",
            "2020-01-01 1:02:03",
            "2020-01-01 01:02:03Z",
            "2020-01-01 01:02:03.",
        ] {
            assert!(parse_timestamp(text).is_err(), "{text}");
        }
    }

    #[cfg(feature = "aws-data-api")]
    #[test]
    fn times_pad_fields_and_trim_fractions() {
        assert_eq!(format_time(hms(1, 2, 3, 4_000)), "01:02:03.000004");
        assert_eq!(format_time(hms(23, 59, 59, 500_000_000)), "23:59:59.5");
        assert_eq!(format_time(hms(0, 0, 0, 0)), "00:00:00");
        assert_eq!(
            format_timestamp(ymd(-43, 3, 15), hms(12, 0, 0, 250_000_000)),
            "0044-03-15 12:00:00.25 BC"
        );
        assert_eq!(
            parse_time("12:34:56.5+05:30").unwrap(),
            (hms(12, 34, 56, 500_000_000), Some(5 * 3600 + 30 * 60))
        );
        assert_eq!(parse_time("01:02:03").unwrap(), (hms(1, 2, 3, 0), None));
    }

    #[cfg(all(feature = "time", feature = "aws-data-api"))]
    #[test]
    fn utc_shifts_across_days_months_and_eras() {
        assert_eq!(
            to_utc(ymd(2020, 3, 1), hms(0, 30, 0, 7), 3600),
            (ymd(2020, 2, 29), hms(23, 30, 0, 7))
        );
        assert_eq!(
            to_utc(ymd(1, 1, 1), hms(0, 0, 0, 0), 3600),
            (ymd(0, 12, 31), hms(23, 0, 0, 0))
        );
        assert_eq!(
            to_utc(ymd(9999, 12, 31), hms(23, 0, 0, 0), -5 * 3600),
            (ymd(10000, 1, 1), hms(4, 0, 0, 0))
        );
        assert_eq!(
            to_utc(ymd(1800, 1, 1), hms(5, 53, 28, 0), 5 * 3600 + 53 * 60 + 28),
            (ymd(1800, 1, 1), hms(0, 0, 0, 0))
        );
    }

    #[cfg(feature = "chrono")]
    #[test]
    fn chrono_reads_postgres_text() {
        use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Utc};

        assert_eq!(
            NaiveDate::from_postgres_text("10000-01-01").unwrap(),
            NaiveDate::from_ymd_opt(10000, 1, 1).unwrap()
        );
        assert_eq!(
            NaiveDate::from_postgres_text("0001-01-01 BC").unwrap(),
            NaiveDate::from_ymd_opt(0, 1, 1).unwrap()
        );
        assert_eq!(
            NaiveDate::from_postgres_text("0099-12-31").unwrap(),
            NaiveDate::from_ymd_opt(99, 12, 31).unwrap()
        );
        assert_eq!(
            NaiveDateTime::from_postgres_text("0001-01-01T00:00:00.25 BC").unwrap(),
            NaiveDate::from_ymd_opt(0, 1, 1)
                .unwrap()
                .and_hms_milli_opt(0, 0, 0, 250)
                .unwrap()
        );
        let lmt =
            DateTime::<FixedOffset>::from_postgres_text("1800-01-01T05:53:28+05:53:28").unwrap();
        assert_eq!(lmt.offset().local_minus_utc(), 5 * 3600 + 53 * 60 + 28);
        assert_eq!(
            DateTime::<Utc>::from_postgres_text("1800-01-01T05:53:28+05:53:28").unwrap(),
            "1800-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
        assert_eq!(
            DateTime::<Utc>::from_postgres_text("2020-01-01 00:00:00").unwrap(),
            "2020-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap()
        );
        assert!(NaiveTime::from_postgres_text("12:34:56+05").is_err());
        assert!(NaiveDateTime::from_postgres_text("2020-01-01T00:00:00+05").is_err());
        assert!(NaiveDate::from_postgres_text("2020-02-30").is_err());
    }

    #[cfg(feature = "time")]
    #[test]
    fn time_reads_postgres_text() {
        use time::macros::{date, datetime, time};
        use time::{Date, OffsetDateTime, PrimitiveDateTime, Time};

        assert_eq!(
            Date::from_postgres_text("0001-01-01 BC").unwrap(),
            date!(0000 - 01 - 01)
        );
        assert_eq!(
            PrimitiveDateTime::from_postgres_text("0099-06-01T12:00:00").unwrap(),
            datetime!(0099-06-01 12:00)
        );
        assert_eq!(
            OffsetDateTime::from_postgres_text("1800-01-01T05:53:28+05:53:28").unwrap(),
            datetime!(1800-01-01 0:00 UTC)
        );
        assert_eq!(
            Time::from_postgres_text("01:02:03.000004").unwrap(),
            time!(1:02:03.000004)
        );
        assert!(Time::from_postgres_text("12:34:56+05").is_err());
    }

    #[cfg(feature = "jiff")]
    #[test]
    fn jiff_reads_postgres_text() {
        use jiff::civil::{Date, DateTime, Time, date};

        assert_eq!(
            Date::from_postgres_text("0001-01-01 BC").unwrap(),
            date(0, 1, 1)
        );
        assert_eq!(
            DateTime::from_postgres_text("0099-12-31T23:59:59.5").unwrap(),
            date(99, 12, 31).at(23, 59, 59, 500_000_000)
        );
        assert_eq!(
            jiff::Timestamp::from_postgres_text("1800-01-01T05:53:28+05:53:28").unwrap(),
            "1800-01-01T00:00:00Z".parse::<jiff::Timestamp>().unwrap()
        );
        // jiff holds years -9999 to 9999.
        assert!(Date::from_postgres_text("10000-01-01").is_err());
        // A `timetz` read as a time of day would drop its offset.
        assert!(Time::from_postgres_text("12:34:56+05").is_err());
    }
}
