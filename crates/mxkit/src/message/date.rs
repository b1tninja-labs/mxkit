//! Date and time values (RFC 5322 section 3.3), with the obsolete years, zones and spacing of section 4.3 and
//! erratum 6639, which allows white space before an obsolete zone.
//!
//! The value is parsed and written, not compared with a clock: this crate has none, so a date to write comes
//! from the caller, as [`DateTime::new`] or [`DateTime::from_unix_seconds`]. Its `Display` is the field body.

use core::fmt;

use crate::message::structured::{self, StructuredError};

/// Longest field body accepted, in octets. A date and its comments need far less.
const MAX_DATE: usize = 4096;

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
/// The obsolete zones with a known meaning, in hours from UTC (section 4.3).
const ZONES: [(&str, i32); 10] = [
    ("UT", 0),
    ("GMT", 0),
    ("EDT", -4),
    ("EST", -5),
    ("CDT", -5),
    ("CST", -6),
    ("MDT", -6),
    ("MST", -7),
    ("PDT", -7),
    ("PST", -8),
];

/// The largest offset the four digits of a zone can say: 99 hours and 59 minutes.
const MAX_OFFSET: i32 = 99 * 60 + 59;

/// A date and time as a `Date` field gives it: local time and its offset from UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    year: u16,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    offset_minutes: i32,
    zone_unknown: bool,
    weekday_mismatch: bool,
}

impl DateTime {
    /// A date and local time to write, with its offset from UTC in minutes.
    ///
    /// ```
    /// use mxkit::message::date::DateTime;
    ///
    /// let date = DateTime::new(2026, 12, 28, 9, 5, 0, -300).unwrap();
    /// assert_eq!(date.to_string(), "Mon, 28 Dec 2026 09:05:00 -0500");
    /// ```
    ///
    /// # Errors
    ///
    /// [`StructuredError::Range`] for a year before 1900 or after 9999, a month, day or time that does not exist,
    /// or an offset of more than 99 hours 59 minutes.
    pub fn new(
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        offset_minutes: i32,
    ) -> Result<Self, StructuredError> {
        if !(1900..=9999).contains(&year)
            || !(1..=12).contains(&month)
            || day == 0
            || day > month_length(year, month)
            || hour > 23
            || minute > 59
            || second > 60
            || !(-MAX_OFFSET..=MAX_OFFSET).contains(&offset_minutes)
        {
            return Err(StructuredError::Range);
        }
        Ok(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            offset_minutes,
            zone_unknown: false,
            weekday_mismatch: false,
        })
    }

    /// The date of a time in seconds since 1970-01-01T00:00:00 UTC, as seen `offset_minutes` from UTC.
    ///
    /// # Errors
    ///
    /// [`StructuredError::Range`], as for [`new`](Self::new).
    pub fn from_unix_seconds(seconds: i64, offset_minutes: i32) -> Result<Self, StructuredError> {
        let local = seconds
            .checked_add(i64::from(offset_minutes) * 60)
            .ok_or(StructuredError::Range)?;
        let (days, time) = (local.div_euclid(86_400), local.rem_euclid(86_400));
        // Beyond the year 9999 either way, and small enough that nothing below overflows.
        if !(-30_000..=3_000_000).contains(&days) {
            return Err(StructuredError::Range);
        }
        // The inverse of `days`: 400 year eras of 146 097 days, years counted from March.
        let from_era = days + 719_468;
        let era = from_era.div_euclid(146_097);
        let day_of_era = from_era.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let from_march = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * from_march + 2) / 5 + 1;
        let month = (from_march + 2) % 12 + 1;
        let year = era * 400 + year_of_era + i64::from(month <= 2);
        let narrow = |n: i64| u8::try_from(n).map_err(|_| StructuredError::Range);
        Self::new(
            u16::try_from(year).map_err(|_| StructuredError::Range)?,
            narrow(month)?,
            narrow(day)?,
            narrow(time / 3600)?,
            narrow(time / 60 % 60)?,
            narrow(time % 60)?,
            offset_minutes,
        )
    }

    /// The year, 1900 to 9999.
    #[must_use]
    pub fn year(&self) -> u16 {
        self.year
    }

    /// The month, 1 to 12.
    #[must_use]
    pub fn month(&self) -> u8 {
        self.month
    }

    /// The day of the month, from 1.
    #[must_use]
    pub fn day(&self) -> u8 {
        self.day
    }

    /// The hour, 0 to 23.
    #[must_use]
    pub fn hour(&self) -> u8 {
        self.hour
    }

    /// The minute, 0 to 59.
    #[must_use]
    pub fn minute(&self) -> u8 {
        self.minute
    }

    /// The second, 0 to 60: 60 is a leap second, which is not checked against any table.
    #[must_use]
    pub fn second(&self) -> u8 {
        self.second
    }

    /// Local time minus UTC, in minutes.
    #[must_use]
    pub fn offset_minutes(&self) -> i32 {
        self.offset_minutes
    }

    /// The field said nothing about the local zone: `-0000`, a military letter or a zone name this crate does
    /// not know. The time is then UTC.
    #[must_use]
    pub fn zone_unknown(&self) -> bool {
        self.zone_unknown
    }

    /// The day of the week the date implies, 0 for Sunday to 6 for Saturday.
    #[must_use]
    pub fn weekday(&self) -> u8 {
        // 1970-01-01 was a Thursday.
        let day = (self.days() + 4).rem_euclid(7);
        u8::try_from(day).unwrap_or_default()
    }

    /// The field named a day of the week other than [`weekday`](Self::weekday). RFC 5322 section 3.3 forbids
    /// that; the date is still the one written.
    #[must_use]
    pub fn weekday_mismatch(&self) -> bool {
        self.weekday_mismatch
    }

    /// Seconds since 1970-01-01T00:00:00 UTC, leap seconds not counted.
    #[must_use]
    pub fn unix_seconds(&self) -> i64 {
        let minutes =
            i64::from(self.hour) * 60 + i64::from(self.minute) - i64::from(self.offset_minutes);
        self.days() * 86_400 + minutes * 60 + i64::from(self.second)
    }

    /// Days since 1970-01-01 in the Gregorian calendar, counting years from March.
    fn days(&self) -> i64 {
        let month = i64::from(self.month);
        let year = i64::from(self.year) - i64::from(month <= 2);
        let from_march = (month + 9) % 12;
        let day_of_year = (153 * from_march + 2) / 5 + i64::from(self.day) - 1;
        year * 365 + year / 4 - year / 100 + year / 400 + day_of_year - 719_468
    }
}

/// The body of a `Date` field (RFC 5322 section 3.3), such as `Mon, 28 Dec 2026 09:05:00 -0500`, with the day of
/// the week the date implies. UTC is `+0000`, and `-0000` when [`zone_unknown`](DateTime::zone_unknown).
impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name =
            |names: &[&'static str], at: u8| names.get(usize::from(at)).copied().unwrap_or("");
        let sign = if self.offset_minutes < 0 || self.zone_unknown {
            '-'
        } else {
            '+'
        };
        let offset = self.offset_minutes.unsigned_abs();
        write!(
            f,
            "{}, {} {} {} {:02}:{:02}:{:02} {sign}{:02}{:02}",
            name(&DAYS, self.weekday()),
            self.day,
            name(&MONTHS, self.month.saturating_sub(1)),
            self.year,
            self.hour,
            self.minute,
            self.second,
            offset / 60,
            offset % 60,
        )
    }
}

fn month_length(year: u16, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    /// Skip white space and comments, saying whether there were any.
    fn cfws(&mut self) -> Result<bool, StructuredError> {
        let start = self.at;
        self.at = structured::skip_cfws(self.text, start)?;
        Ok(self.at > start)
    }

    fn run(&mut self, keep: fn(&u8) -> bool) -> &'a str {
        let rest = &self.text[self.at..];
        let n = rest.bytes().take_while(keep).count();
        self.at += n;
        &rest[..n]
    }

    fn alpha(&mut self) -> &'a str {
        self.run(u8::is_ascii_alphabetic)
    }

    /// A number of `min` to `max` digits.
    fn number(&mut self, min: usize, max: usize) -> Result<u16, StructuredError> {
        let digits = self.run(u8::is_ascii_digit);
        if digits.len() < min || digits.len() > max {
            return Err(StructuredError::Syntax);
        }
        digits.parse().map_err(|_| StructuredError::Syntax)
    }

    fn two_digits(&mut self) -> Result<u8, StructuredError> {
        u8::try_from(self.number(2, 2)?).map_err(|_| StructuredError::Syntax)
    }

    fn eat(&mut self, wanted: u8) -> bool {
        let found = self.text.as_bytes().get(self.at) == Some(&wanted);
        self.at += usize::from(found);
        found
    }

    fn name(&mut self, names: &[&str]) -> Result<u8, StructuredError> {
        let word = self.alpha();
        names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(word))
            .and_then(|i| u8::try_from(i).ok())
            .ok_or(StructuredError::Syntax)
    }

    /// `year`, with the two and three digit forms of section 4.3.
    fn year(&mut self) -> Result<u16, StructuredError> {
        let digits = self.run(u8::is_ascii_digit);
        if digits.len() < 2 {
            return Err(StructuredError::Syntax);
        }
        let number: u16 = digits.parse().map_err(|_| StructuredError::Range)?;
        let year = match digits.len() {
            2 if number < 50 => 2000 + number,
            2 | 3 => 1900 + number,
            _ => number,
        };
        if (1900..=9999).contains(&year) {
            Ok(year)
        } else {
            Err(StructuredError::Range)
        }
    }

    /// The offset in minutes and whether the local zone is unknown. `spaced` says that white space or a comment
    /// came before, which a numeric zone needs.
    fn zone(&mut self, spaced: bool) -> Result<(i32, bool), StructuredError> {
        let sign = if self.eat(b'+') {
            1
        } else if self.eat(b'-') {
            -1
        } else {
            let name = self.alpha();
            if let Some((_, hours)) = ZONES.iter().find(|(z, _)| z.eq_ignore_ascii_case(name)) {
                return Ok((hours * 60, false));
            }
            // `J` is no military zone, and no other single letter or name has a meaning to go by.
            return if name.is_empty() || name.eq_ignore_ascii_case("j") {
                Err(StructuredError::Syntax)
            } else {
                Ok((0, true))
            };
        };
        if !spaced {
            return Err(StructuredError::Syntax);
        }
        let number = i32::from(self.number(4, 4)?);
        if number % 100 > 59 {
            return Err(StructuredError::Range);
        }
        let offset = sign * (number / 100 * 60 + number % 100);
        Ok((offset, sign < 0 && number == 0))
    }
}

/// Parse the body of a `Date` or `Resent-Date` field.
///
/// # Errors
///
/// [`StructuredError::Syntax`] for what the grammar does not allow, [`StructuredError::Range`] for a day, time,
/// zone or year that does not exist, and [`TooLong`](StructuredError::TooLong) past 4096 octets. A wrong day of
/// the week is not an error: see [`DateTime::weekday_mismatch`].
pub fn parse_date_time(body: &[u8]) -> Result<DateTime, StructuredError> {
    let mut c = Cursor {
        text: structured::text(body, MAX_DATE)?,
        at: 0,
    };
    c.cfws()?;
    let mut named_day = None;
    if c.text
        .as_bytes()
        .get(c.at)
        .is_some_and(u8::is_ascii_alphabetic)
    {
        named_day = Some(c.name(&DAYS)?);
        c.cfws()?;
        if !c.eat(b',') {
            return Err(StructuredError::Syntax);
        }
        c.cfws()?;
    }
    let day = c.number(1, 2)?;
    c.cfws()?;
    let month = c.name(&MONTHS)? + 1;
    c.cfws()?;
    let year = c.year()?;
    c.cfws()?;
    let hour = c.two_digits()?;
    c.cfws()?;
    if !c.eat(b':') {
        return Err(StructuredError::Syntax);
    }
    c.cfws()?;
    let minute = c.two_digits()?;
    let mut spaced = c.cfws()?;
    let mut second = 0;
    if c.eat(b':') {
        c.cfws()?;
        second = c.two_digits()?;
        spaced = c.cfws()?;
    }
    let (offset_minutes, zone_unknown) = c.zone(spaced)?;
    c.cfws()?;
    if c.at < c.text.len() {
        return Err(StructuredError::Syntax);
    }

    let day = u8::try_from(day).map_err(|_| StructuredError::Range)?;
    if day == 0 || day > month_length(year, month) || hour > 23 || minute > 59 || second > 60 {
        return Err(StructuredError::Range);
    }
    let mut date = DateTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        offset_minutes,
        zone_unknown,
        weekday_mismatch: false,
    };
    date.weekday_mismatch = named_day.is_some_and(|d| d != date.weekday());
    Ok(date)
}
