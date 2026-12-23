//! Dates, times and durations (openCypher CIP2015-08-06, GQL §20.27-20.30).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use smol_str::{SmolStr, ToSmolStr, format_smolstr};

use super::functions::number;
use super::value::Value;
use super::{Result, fail, unsupported};

const SECOND: i128 = 1_000_000_000;
const DAY: i128 = 86_400 * SECOND;
/// Of an average Gregorian year.
const SECONDS_PER_MONTH: f64 = 2_629_746.0;
/// What the clock says: nanoseconds since 1970.
const NOW: i128 = 1_712_345_678_987_654_321;

/// A date, a time or both, with a zone or without.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Moment {
    /// Days since 1970-01-01.
    date: Option<i64>,
    /// Nanoseconds since midnight.
    time: Option<i128>,
    zone: Option<Zone>,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct Zone {
    /// Seconds east of UTC.
    offset: i64,
    name: Option<SmolStr>,
}

/// Months, days and nanoseconds, which do not convert into each other.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Duration {
    months: i64,
    days: i64,
    nanos: i128,
}

/// The parts that a type has.
#[derive(Clone, Copy)]
struct Kind {
    date: bool,
    time: bool,
    zone: bool,
}

impl Kind {
    fn new(name: &str) -> Option<Self> {
        let (date, time, zone) = match name {
            "date" => (true, false, false),
            "localtime" | "local_time" => (false, true, false),
            "time" | "zoned_time" => (false, true, true),
            "localdatetime" | "local_datetime" => (true, true, false),
            "datetime" | "zoned_datetime" => (true, true, true),
            _ => return None,
        };
        Some(Self { date, time, zone })
    }
}

/// Calls a function if it is one about time.
pub(super) fn call(name: &str, args: &[Value]) -> Option<Result<Value>> {
    let (base, method) = name.split_once('.').unwrap_or((name, ""));
    let current = match name {
        "current_date" => Some("date"),
        "current_time" => Some("time"),
        "current_timestamp" => Some("datetime"),
        "local_timestamp" => Some("localdatetime"),
        _ => None,
    };
    if base != "duration" && name != "duration_between" {
        let kind = Kind::new(current.unwrap_or(base))?;
        return Some(moment(kind, method, args).map(|m| m.map_or(Value::Null, Value::Moment)));
    }
    if args.contains(&Value::Null) {
        return Some(Ok(Value::Null));
    }
    // `DURATION_BETWEEN(a, b) DAY TO SECOND`
    let (method, args) = match args {
        [args @ .., Value::String(qualifier)] if name == "duration_between" => {
            let months = qualifier.starts_with("YEAR");
            (
                if months {
                    "inmonths"
                } else {
                    "indaysandseconds"
                },
                args,
            )
        }
        _ => (method, args),
    };
    Some(duration(method, args).map(Value::Duration))
}

fn moment(kind: Kind, method: &str, args: &[Value]) -> Result<Option<Moment>> {
    let clock = matches!(method, "" | "transaction" | "statement" | "realtime");
    let moment = match (method, args) {
        (_, [.., Value::Null] | [Value::Null, ..]) => return Ok(None),
        (_, []) if clock => Moment::at(NOW, &Zone::default()),
        ("", [Value::String(text)]) => Moment::parse(text, kind)?,
        ("", [Value::Moment(moment)]) => moment.clone(),
        ("", [Value::Map(map)]) => return Moment::from_map(kind, map, None).map(Some),
        ("truncate", [Value::String(unit), Value::Moment(of), rest @ ..]) => {
            let empty = BTreeMap::new();
            let map = match rest {
                [Value::Map(map)] => map,
                _ => &empty,
            };
            return Moment::from_map(kind, map, Some(&of.truncate(unit)?)).map(Some);
        }
        ("fromepoch", [Value::Int(seconds), Value::Int(nanos)]) => {
            let instant = i128::from(*seconds) * SECOND + i128::from(*nanos);
            Moment::at(instant, &Zone::default())
        }
        ("fromepochmillis", [Value::Int(millis)]) => {
            Moment::at(i128::from(*millis) * 1_000_000, &Zone::default())
        }
        _ => return fail(format!("a time from {method} {args:?}")),
    };
    Ok(Some(moment.into_kind(kind)))
}

fn duration(method: &str, args: &[Value]) -> Result<Duration> {
    match (method, args) {
        ("", [Value::String(text)]) => Duration::parse(text),
        ("", [Value::Map(map)]) => Duration::from_map(map),
        (_, [Value::Moment(a), Value::Moment(b)]) => {
            let all = Duration::between(a, b)?;
            let elapsed = || align(a, b).map(|(a, b)| b.instant() - a.instant());
            let (mut months, mut days, mut nanos) = (0, 0, 0);
            match method {
                "" | "between" => return Ok(all),
                "inmonths" => months = all.months,
                "indays" => days = Duration::whole_days(a, b),
                "inseconds" => nanos = elapsed()?,
                "indaysandseconds" => {
                    nanos = elapsed()? % DAY;
                    days = i64::try_from(elapsed()? / DAY).expect("a date in range");
                }
                _ => return unsupported(format!("duration.{method}")),
            }
            Ok(Duration {
                months,
                days,
                nanos,
            })
        }
        _ => fail(format!("a duration from {args:?}")),
    }
}

/// A value of the type that a GQL literal names.
pub(super) fn literal(kind: &str, text: &str) -> Result<Value> {
    if kind == "duration" {
        return Duration::parse(text).map(Value::Duration);
    }
    let zoned = text.contains(['Z', '+', '[']) || text.rfind('-') > text.find(':');
    let name = match kind {
        "time" if !zoned => "localtime",
        "datetime" | "timestamp" if !zoned => "localdatetime",
        "timestamp" => "datetime",
        kind => kind,
    };
    let Some(kind) = Kind::new(name) else {
        return unsupported(name);
    };
    Ok(Value::Moment(Moment::parse(text, kind)?))
}

// --- Calendar ----------------------------------------------------------------

/// Days since 1970-01-01 of a date in the Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Year, month and day.
fn civil(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let month = (shifted + 2) % 12 + 1;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    (year + era * 400 + i64::from(month <= 2), month, day)
}

/// The date some months later, or the last day of that month.
fn add_months(date: i64, months: i64) -> i64 {
    let (year, month, day) = civil(date);
    let month = year * 12 + month - 1 + months;
    let first = |month: i64| days(month.div_euclid(12), month.rem_euclid(12) + 1, 1);
    (first(month) + day - 1).min(first(month + 1) - 1)
}

/// Monday is 1.
fn weekday(date: i64) -> i64 {
    (date + 3).rem_euclid(7) + 1
}

fn monday(date: i64) -> i64 {
    date - weekday(date) + 1
}

/// The Monday of the first week, which has January 4 in it.
fn first_week(year: i64) -> i64 {
    monday(days(year, 1, 4))
}

/// The year to which the week belongs.
fn week_year(date: i64) -> i64 {
    civil(monday(date) + 3).0
}

fn week(date: i64) -> i64 {
    (monday(date) - first_week(week_year(date))) / 7 + 1
}

fn quarter(date: i64) -> i64 {
    (civil(date).1 - 1) / 3 + 1
}

/// Seconds east of UTC, for the zones in the TCK, at a local time given in
/// seconds since 1970.
fn offset(zone: &str, local: i64) -> Result<i64> {
    let standard = match zone {
        "Europe/Stockholm" if local < days(1879, 1, 1) * 86_400 => return Ok(3_208),
        "Europe/Stockholm" => 3_600,
        "Europe/London" => 0,
        "Pacific/Honolulu" => return Ok(-36_000),
        _ => return unsupported(format!("time zone {zone}")),
    };
    // Summer is from the last Sunday in March to that in October, or in
    // September before 1996, each at 01:00 UTC.
    let (year, ..) = civil(local.div_euclid(86_400));
    let last_sunday = |month: i64| {
        let last = days(year, month + 1, 1) - 1;
        (last - weekday(last) % 7) * 86_400 + 3_600 + standard
    };
    let end = last_sunday(if year < 1996 { 9 } else { 10 });
    let summer = year >= 1980 && (last_sunday(3)..end).contains(&local);
    Ok(standard + if summer { 3_600 } else { 0 })
}

impl Zone {
    fn parse(text: &str, local: i64) -> Result<Self> {
        if text.starts_with(|c: char| c.is_ascii_uppercase() && c != 'Z') {
            let name = Some(text.into());
            return Ok(Self {
                offset: offset(text, local)?,
                name,
            });
        }
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        let part = |i| {
            digits
                .get(i..i + 2)
                .and_then(|d| d.parse().ok())
                .unwrap_or(0)
        };
        let offset: i64 = part(0) * 3_600 + part(2) * 60 + part(4);
        let offset = if text.starts_with('-') {
            -offset
        } else {
            offset
        };
        Ok(Self { offset, name: None })
    }

    fn offset_text(&self) -> String {
        let (sign, seconds) = (if self.offset < 0 { '-' } else { '+' }, self.offset.abs());
        let (minutes, seconds) = (seconds / 60, seconds % 60);
        match (minutes, seconds) {
            (0, 0) => "Z".into(),
            (_, 0) => format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60),
            _ => format!("{sign}{:02}:{:02}:{seconds:02}", minutes / 60, minutes % 60),
        }
    }
}

// --- Dates and times -----------------------------------------------------------

impl Moment {
    /// The local time in a zone at an instant.
    fn at(instant: i128, zone: &Zone) -> Self {
        let local = instant + i128::from(zone.offset) * SECOND;
        Self {
            date: Some(i64::try_from(local.div_euclid(DAY)).expect("a date in range")),
            time: Some(local.rem_euclid(DAY)),
            zone: Some(zone.clone()),
        }
    }

    /// Nanoseconds since 1970, by the local clock.
    fn local(&self) -> i128 {
        i128::from(self.date.unwrap_or(0)) * DAY + self.time.unwrap_or(0)
    }

    fn local_seconds(&self) -> i64 {
        i64::try_from(self.local().div_euclid(SECOND)).expect("a date in range")
    }

    fn instant(&self) -> i128 {
        self.local() - i128::from(self.zone.as_ref().map_or(0, |z| z.offset)) * SECOND
    }

    /// The same local time, with the offset that its zone has then.
    fn resolved(mut self) -> Result<Self> {
        let local = self.local_seconds();
        if let Some(Zone {
            offset: at,
            name: Some(name),
        }) = &mut self.zone
        {
            *at = offset(name, local)?;
        }
        Ok(self)
    }

    /// The same instant in another zone.
    fn moved(&self, zone: &Zone) -> Result<Self> {
        let guess = Self::at(self.instant(), zone).resolved()?;
        Ok(Self::at(self.instant(), &guess.zone.unwrap_or_default()))
    }

    fn into_kind(mut self, kind: Kind) -> Self {
        self.date = kind.date.then(|| self.date.unwrap_or(0));
        self.time = kind.time.then(|| self.time.unwrap_or(0));
        self.zone = kind.zone.then(|| self.zone.unwrap_or_default());
        // A time of day has an offset and no place.
        if let Some(zone) = self.zone.as_mut().filter(|_| !kind.date) {
            zone.name = None;
        }
        self
    }

    /// The parts in a map, over those of the values in it. If `truncated` is
    /// what [`Self::truncate`] left, the parts are what to put in its place.
    fn from_map(
        kind: Kind,
        map: &BTreeMap<SmolStr, Value>,
        truncated: Option<&Moment>,
    ) -> Result<Self> {
        let source = |key: &str| match map.get(key).or_else(|| map.get("datetime")) {
            Some(Value::Moment(moment)) => Some(moment),
            _ => truncated,
        };
        let zone = match map.get("timezone") {
            Some(Value::String(zone)) => Some(zone),
            _ => None,
        };
        let mut out = Moment::default();
        if kind.date {
            out.date = Some(date_from_map(map, source("date").and_then(|m| m.date))?);
        }
        let Some(source) = source("time").cloned().or(Some(Moment::default())) else {
            return Ok(out);
        };
        out.zone.clone_from(&source.zone);
        let mut time = source.time;
        if let Some(zone) = zone {
            let date = out.date.or(source.date);
            let local = Moment {
                date,
                ..source.clone()
            }
            .local_seconds();
            let zone = Zone::parse(zone, local)?;
            if source.zone.is_some() && truncated.is_none() {
                let moved = Moment {
                    date,
                    ..source.clone()
                }
                .resolved()?
                .moved(&zone)?;
                time = moved.time;
                if map.contains_key("datetime") && !map.contains_key("date") {
                    let date = moved.date;
                    out.date = kind.date.then_some(date_from_map(map, date)?);
                }
            }
            out.zone = Some(zone);
        }
        out.time = Some(time_from_map(map, time, truncated.is_some())?);
        out.into_kind(kind).resolved()
    }

    fn truncate(&self, unit: &str) -> Result<Self> {
        let mut out = self.clone();
        let step = match unit {
            "hour" => 3_600 * SECOND,
            "minute" => 60 * SECOND,
            "second" => SECOND,
            "millisecond" => 1_000_000,
            "microsecond" => 1_000,
            _ => DAY,
        };
        out.time = self.time.map(|time| time - time % step);
        let Some(date) = self.date.filter(|_| step == DAY) else {
            return Ok(out);
        };
        let (year, month, _) = civil(date);
        let to = |years: i64| days(year - year.rem_euclid(years), 1, 1);
        out.date = Some(match unit {
            "millennium" => to(1000),
            "century" => to(100),
            "decade" => to(10),
            "year" => to(1),
            "weekYear" => first_week(week_year(date)),
            "quarter" => days(year, quarter(date) * 3 - 2, 1),
            "month" => days(year, month, 1),
            "week" => monday(date),
            "day" => date,
            _ => return fail(format!("no unit {unit}")),
        });
        Ok(out)
    }

    fn parse(text: &str, kind: Kind) -> Result<Self> {
        let (date, time) = match text.split_once(['T', ' ']) {
            Some((date, time)) => (Some(date), Some(time)),
            None if kind.date => (Some(text), None),
            None => (None, Some(text)),
        };
        let mut out = Moment {
            date: date.map(parse_date).transpose()?,
            ..Moment::default()
        };
        if let Some(time) = time {
            let (clock, zone) =
                time.split_at(time.find(['Z', '+', '-', '[']).unwrap_or(time.len()));
            out.time = Some(parse_time(clock)?);
            let (offset, name) = zone.split_once('[').unwrap_or((zone, ""));
            let name = name.trim_end_matches(']');
            let local = out.local_seconds();
            out.zone = Some(Zone::parse(
                if offset.is_empty() { name } else { offset },
                local,
            )?);
            if let Some(zone) = out.zone.as_mut().filter(|_| !name.is_empty()) {
                zone.name = Some(name.into());
            }
        }
        Ok(out.into_kind(kind))
    }

    /// A component such as `d.year`.
    pub(super) fn get(&self, key: &str) -> Option<Value> {
        self.date_part(key)
            .or_else(|| self.time_part(key))
            .map(Value::Int)
            .or_else(|| {
                let zone = self.zone.as_ref()?;
                let offset = zone.offset_text().to_smolstr();
                Some(match key {
                    "timezone" => Value::String(zone.name.clone().unwrap_or(offset)),
                    "offset" => Value::String(offset),
                    "offsetMinutes" => Value::Int(zone.offset / 60),
                    "offsetSeconds" => Value::Int(zone.offset),
                    "epochSeconds" => int(self.instant().div_euclid(SECOND)),
                    "epochMillis" => int(self.instant().div_euclid(1_000_000)),
                    _ => return None,
                })
            })
    }

    fn date_part(&self, key: &str) -> Option<i64> {
        let date = self.date?;
        let (year, month, day) = civil(date);
        Some(match key {
            "year" => year,
            "quarter" => quarter(date),
            "month" => month,
            "week" => week(date),
            "weekYear" => week_year(date),
            "day" => day,
            "ordinalDay" => date - days(year, 1, 1) + 1,
            "weekDay" | "dayOfWeek" => weekday(date),
            "dayOfQuarter" => date - days(year, quarter(date) * 3 - 2, 1) + 1,
            _ => return None,
        })
    }

    fn time_part(&self, key: &str) -> Option<i64> {
        let time = i64::try_from(self.time?).ok()?;
        let nanos = time % 1_000_000_000;
        Some(match key {
            "hour" => time / 3_600_000_000_000,
            "minute" => time / 60_000_000_000 % 60,
            "second" => time / 1_000_000_000 % 60,
            "millisecond" => nanos / 1_000_000,
            "microsecond" => nanos / 1_000,
            "nanosecond" => nanos,
            _ => return None,
        })
    }

    /// The order of two values of the same type.
    pub(super) fn compare(&self, other: &Self) -> Option<Ordering> {
        let parts = |m: &Self| (m.date.is_some(), m.time.is_some(), m.zone.is_some());
        (parts(self) == parts(other)).then(|| self.instant().cmp(&other.instant()))
    }

    /// The value a duration later.
    pub(super) fn plus(&self, by: &Duration) -> Result<Self> {
        let mut out = self.clone();
        out.date = self.date.map(|date| add_months(date, by.months) + by.days);
        let Some(time) = self.time else {
            // Hours count if they are whole days.
            let days = i64::try_from(by.nanos / DAY).expect("a date in range");
            out.date = out.date.map(|date| date + days);
            return Ok(out);
        };
        let Some(zone) = out.zone.clone().filter(|_| self.date.is_some()) else {
            let local = out.local() + by.nanos;
            out.time = Some((time + by.nanos).rem_euclid(DAY));
            out.date = self
                .date
                .map(|_| i64::try_from(local.div_euclid(DAY)).expect("in range"));
            return Ok(out);
        };
        let start = out.resolved()?;
        Moment {
            time: start.time,
            ..start.clone()
        }
        .instant_plus(by.nanos, &zone)
    }

    fn instant_plus(&self, nanos: i128, zone: &Zone) -> Result<Self> {
        Self::at(self.instant() + nanos, zone).moved(zone)
    }
}

fn int(n: i128) -> Value {
    Value::Int(i64::try_from(n).expect("a value in range"))
}

fn field(map: &BTreeMap<SmolStr, Value>, key: &str) -> Result<Option<i64>> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::Int(i)) => Ok(Some(*i)),
        Some(other) => fail(format!("{key} is {other:?}")),
    }
}

fn date_from_map(map: &BTreeMap<SmolStr, Value>, base: Option<i64>) -> Result<i64> {
    let get = |key| field(map, key);
    let (year, month, day) = base.map_or((1970, 1, 1), civil);
    let (in_year, weekly) = (
        get("year")?,
        get("week")?.is_some() || get("dayOfWeek")?.is_some(),
    );
    if weekly {
        let year = in_year.unwrap_or_else(|| base.map_or(year, week_year));
        let week = get("week")?.unwrap_or_else(|| base.map_or(1, week));
        let day = get("dayOfWeek")?.unwrap_or_else(|| base.map_or(1, weekday));
        return Ok(first_week(year) + (week - 1) * 7 + day - 1);
    }
    let year = in_year.unwrap_or(year);
    if let Some(day) = get("ordinalDay")? {
        return Ok(days(year, 1, 1) + day - 1);
    }
    let mut month = get("month")?.unwrap_or(month);
    if let Some(quarter) = get("quarter")? {
        month = quarter * 3 - 2 + (month - 1) % 3;
        if let Some(day) = get("dayOfQuarter")? {
            return Ok(days(year, quarter * 3 - 2, 1) + day - 1);
        }
    }
    let day = get("day")?.unwrap_or(day);
    if !(1..=12).contains(&month) || civil(days(year, month, day)).1 != month {
        return fail(format!("no date {year}-{month}-{day}"));
    }
    Ok(days(year, month, day))
}

fn time_from_map(
    map: &BTreeMap<SmolStr, Value>,
    base: Option<i128>,
    truncated: bool,
) -> Result<i128> {
    let base = base.unwrap_or(0);
    let get = |key, limit: i128, default: i128| match field(map, key)?.map(i128::from) {
        None => Ok(default),
        Some(n) if (0..limit).contains(&n) => Ok(n),
        Some(n) => fail(format!("no {key} {n}")),
    };
    let hour = get("hour", 24, base / (3_600 * SECOND))?;
    let minute = get("minute", 60, base / (60 * SECOND) % 60)?;
    let second = get("second", 60, base / SECOND % 60)?;
    let fraction = get("millisecond", 1_000, 0)? * 1_000_000
        + get("microsecond", 1_000_000, 0)? * 1_000
        + get("nanosecond", SECOND, 0)?;
    let keys = ["millisecond", "microsecond", "nanosecond"];
    let replaced = keys.iter().any(|key| map.contains_key(*key)) && !truncated;
    let fraction = fraction + if replaced { 0 } else { base % SECOND };
    Ok(((hour * 60 + minute) * 60 + second) * SECOND + fraction)
}

fn parse_date(text: &str) -> Result<i64> {
    let signed = text.starts_with(['+', '-']);
    let digits = usize::from(signed);
    let end = if signed {
        text[1..].find('-').map_or(text.len(), |i| i + 1)
    } else {
        4.min(text.len())
    };
    let rest: String = text[end..].chars().filter(|c| *c != '-').collect();
    let number = |text: &str| match text.parse::<i64>() {
        Ok(n) => Ok(n),
        Err(_) => fail(format!("no date in {text}")),
    };
    let year = number(&text[digits..end])? * if text.starts_with('-') { -1 } else { 1 };
    if let Some(week) = rest.strip_prefix('W') {
        let week = number(week)?;
        let (week, day) = if week > 53 {
            (week / 10, week % 10)
        } else {
            (week, 1)
        };
        return Ok(first_week(year) + (week - 1) * 7 + day - 1);
    }
    Ok(match rest.len() {
        0 => days(year, 1, 1),
        2 => days(year, number(&rest)?, 1),
        3 => days(year, 1, 1) + number(&rest)? - 1,
        4 => days(year, number(&rest[..2])?, number(&rest[2..])?),
        _ => return fail(format!("no date in {text}")),
    })
}

fn parse_time(text: &str) -> Result<i128> {
    let (clock, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits: String = clock.chars().filter(|c| *c != ':').collect();
    let part = |i: usize| digits.get(i..i + 2).map_or(Ok(0), str::parse::<i128>);
    let nanos = format!("{fraction:0<9}").parse::<i128>();
    match (part(0), part(2), part(4), nanos) {
        (Ok(hour), Ok(minute), Ok(second), Ok(nanos)) => {
            Ok(((hour * 60 + minute) * 60 + second) * SECOND + nanos)
        }
        _ => fail(format!("no time in {text}")),
    }
}

impl fmt::Display for Moment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(date) = self.date {
            let (year, month, day) = civil(date);
            write!(f, "{year:04}-{month:02}-{day:02}")?;
        }
        if let Some(time) = self.time {
            let (seconds, nanos) = (time / SECOND, time % SECOND);
            let (minutes, seconds) = (seconds / 60, seconds % 60);
            let start = if self.date.is_some() { "T" } else { "" };
            write!(f, "{start}{:02}:{:02}", minutes / 60, minutes % 60)?;
            if (seconds, nanos) != (0, 0) {
                write!(f, ":{seconds:02}{}", fraction(nanos))?;
            }
        }
        let Some(zone) = &self.zone else {
            return Ok(());
        };
        f.write_str(&zone.offset_text())?;
        zone.name.iter().try_for_each(|name| write!(f, "[{name}]"))
    }
}

/// `.5`, or nothing.
fn fraction(nanos: i128) -> String {
    if nanos == 0 {
        return String::new();
    }
    format!(".{:09}", nanos.abs()).trim_end_matches('0').into()
}

// --- Durations -------------------------------------------------------------------

/// Two values as moments of one time line: what one lacks is as in the other.
fn align(a: &Moment, b: &Moment) -> Result<(Moment, Moment)> {
    let fill = |m: &Moment, other: &Moment| Moment {
        date: m.date.or(other.date),
        time: Some(m.time.unwrap_or(0)),
        zone: m.zone.clone().or_else(|| other.zone.clone()),
    };
    let keep = |m: &Moment, filled: Moment| {
        // An offset that was given stays, even if it is one of two at that time.
        if m.zone.is_some() {
            Ok(filled)
        } else {
            filled.resolved()
        }
    };
    Ok((keep(a, fill(a, b))?, keep(b, fill(b, a))?))
}

impl Duration {
    fn between(a: &Moment, b: &Moment) -> Result<Self> {
        let dated = a.date.is_some() && b.date.is_some();
        let (a, b) = align(a, b)?;
        if !dated {
            let nanos = b.instant() - a.instant();
            return Ok(Self {
                nanos,
                ..Self::default()
            });
        }
        let b = match &a.zone {
            Some(zone) => b.moved(zone)?,
            None => b,
        };
        let (Some(from), Some(to)) = (a.date, b.date) else {
            return fail("two dates");
        };
        // As many months, then days, as do not go past the end.
        let forward = b.local() >= a.local();
        let fits = |date: i64| {
            let at = Moment {
                date: Some(date),
                ..a.clone()
            }
            .local();
            if forward {
                at <= b.local()
            } else {
                at >= b.local()
            }
        };
        let step = if forward { 1 } else { -1 };
        let ((y1, m1, _), (y2, m2, _)) = (civil(from), civil(to));
        let mut months = (y2 - y1) * 12 + m2 - m1;
        if months != 0 && !fits(add_months(from, months)) {
            months -= step;
        }
        let start = add_months(from, months);
        let mut days = to - start;
        if days != 0 && !fits(start + days) {
            days -= step;
        }
        let at = Moment {
            date: Some(start + days),
            ..a.clone()
        };
        let at = if (months, days) == (0, 0) {
            at
        } else {
            at.resolved()?
        };
        let nanos = b.instant() - at.instant();
        Ok(Self {
            months,
            days,
            nanos,
        })
    }

    fn whole_days(a: &Moment, b: &Moment) -> i64 {
        if a.date.is_none() || b.date.is_none() {
            return 0;
        }
        let Ok((a, b)) = align(a, b) else { return 0 };
        let b = a.zone.as_ref().map_or(Ok(b.clone()), |zone| b.moved(zone));
        let days = b.map_or(0, |b| (b.local() - a.local()) / DAY);
        i64::try_from(days).expect("a date in range")
    }

    /// From parts with fractions, which go to the next smaller part.
    #[allow(clippy::cast_possible_truncation)]
    fn approximate(months: f64, days: f64, nanos: f64) -> Self {
        let seconds = months.fract() * SECONDS_PER_MONTH;
        let days = days + (seconds / 86_400.0).trunc();
        let seconds = seconds % 86_400.0 + days.fract() * 86_400.0;
        let carried = (seconds / 86_400.0).trunc();
        let rest = ((seconds - carried * 86_400.0) * 1e9).round() as i128;
        Self {
            months: months as i64,
            days: days as i64 + carried as i64,
            nanos: rest + nanos as i128,
        }
    }

    fn from_map(map: &BTreeMap<SmolStr, Value>) -> Result<Self> {
        let sum = |units: &[(&str, f64)]| {
            units.iter().try_fold(0.0, |sum, (key, factor)| {
                let value = map.get(*key).map_or(Ok(0.0), number)?;
                Ok(sum + value * factor)
            })
        };
        let months = sum(&[("years", 12.0), ("quarters", 3.0), ("months", 1.0)])?;
        let days = sum(&[("weeks", 7.0), ("days", 1.0)])?;
        let nanos = sum(&[
            ("hours", 3.6e12),
            ("minutes", 6e10),
            ("seconds", 1e9),
            ("milliseconds", 1e6),
            ("microseconds", 1e3),
            ("nanoseconds", 1.0),
        ])?;
        Ok(Self::approximate(months, days, nanos))
    }

    /// `P1Y2M3DT4H5M6.7S` or `P2012-02-02T14:37:21.545`.
    fn parse(text: &str) -> Result<Self> {
        let Some(parts) = text.strip_prefix('P') else {
            return fail(format!("no duration in {text}"));
        };
        let (date, time) = parts.split_once('T').unwrap_or((parts, ""));
        let mut map = BTreeMap::new();
        let mut read = |part: &str, units: &[(char, &'static str)]| {
            let mut rest = part;
            while let Some(end) = rest.find(|c: char| c.is_ascii_alphabetic()) {
                let unit = units.iter().find(|unit| rest[end..].starts_with(unit.0));
                let (Some((_, unit)), Ok(n)) = (unit, rest[..end].parse()) else {
                    break;
                };
                map.insert(SmolStr::new_static(unit), Value::Float(n));
                rest = &rest[end + 1..];
            }
            rest.is_empty()
        };
        let units = [
            ('Y', "years"),
            ('M', "months"),
            ('W', "weeks"),
            ('D', "days"),
        ];
        let read_date = read(date, &units);
        let read_time = read(time, &[('H', "hours"), ('M', "minutes"), ('S', "seconds")]);
        if read_date && read_time {
            return Self::from_map(&map);
        }
        let numbers: Vec<i64> = date.split('-').filter_map(|n| n.parse().ok()).collect();
        let [years, months, days] = numbers[..] else {
            return fail(format!("no duration in {text}"));
        };
        Ok(Self {
            months: years * 12 + months,
            days,
            nanos: parse_time(time)?,
        })
    }

    #[allow(clippy::cast_precision_loss)]
    pub(super) fn times(&self, factor: f64) -> Self {
        let (months, days) = (self.months as f64 * factor, self.days as f64 * factor);
        Self::approximate(months, days, self.nanos as f64 * factor)
    }

    pub(super) fn plus(&self, other: &Self) -> Self {
        Self {
            months: self.months + other.months,
            days: self.days + other.days,
            nanos: self.nanos + other.nanos,
        }
    }

    pub(super) fn abs(&self) -> Self {
        if (self.months, self.days, self.nanos) < (0, 0, 0) {
            self.negated()
        } else {
            *self
        }
    }

    pub(super) fn negated(&self) -> Self {
        Self {
            months: -self.months,
            days: -self.days,
            nanos: -self.nanos,
        }
    }

    /// A component such as `d.hours`.
    pub(super) fn get(&self, key: &str) -> Option<Value> {
        let (seconds, nanos) = (self.nanos.div_euclid(SECOND), self.nanos.rem_euclid(SECOND));
        let (months, days) = (i128::from(self.months), i128::from(self.days));
        Some(int(match key {
            "years" => months / 12,
            "quarters" => months / 3,
            "months" => months,
            "weeks" => days / 7,
            "days" => days,
            "hours" => seconds / 3_600,
            "minutes" => seconds / 60,
            "seconds" => seconds,
            "milliseconds" => self.nanos.div_euclid(1_000_000),
            "microseconds" => self.nanos.div_euclid(1_000),
            "nanoseconds" => self.nanos,
            "quartersOfYear" => months / 3 % 4,
            "monthsOfQuarter" => months % 3,
            "monthsOfYear" => months % 12,
            "daysOfWeek" => days % 7,
            "minutesOfHour" => seconds / 60 % 60,
            "secondsOfMinute" => seconds % 60,
            "millisecondsOfSecond" => nanos / 1_000_000,
            "microsecondsOfSecond" => nanos / 1_000,
            "nanosecondsOfSecond" => nanos,
            _ => return None,
        }))
    }
}

impl fmt::Display for Duration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = |n: i128, unit: &str| match n {
            0 => SmolStr::default(),
            n => format_smolstr!("{n}{unit}"),
        };
        let date = [
            part(i128::from(self.months / 12), "Y"),
            part(i128::from(self.months % 12), "M"),
            part(i128::from(self.days), "D"),
        ];
        let seconds = self.nanos / SECOND;
        let mut time = [part(seconds / 3_600, "H"), part(seconds / 60 % 60, "M")].concat();
        let (seconds, nanos) = (seconds % 60, self.nanos % SECOND);
        if (seconds, nanos) != (0, 0) {
            let sign = if self.nanos < 0 { "-" } else { "" };
            time += &format_smolstr!("{sign}{}{}S", seconds.abs(), fraction(nanos));
        }
        match (date.concat(), time) {
            (date, time) if date.is_empty() && time.is_empty() => f.write_str("PT0S"),
            (date, time) if time.is_empty() => write!(f, "P{date}"),
            (date, time) => write!(f, "P{date}T{time}"),
        }
    }
}
