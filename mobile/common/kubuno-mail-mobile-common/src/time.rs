//! Dates and times for the screens: parsing the server's ISO-8601 timestamps and writing them the French way, in the
//! phone's own time zone.
//!
//! The device has no zone database available to the app, so the zone is the one number the C library reports for the
//! moment shown ([`local_offset_secs`]); every formatter takes that offset and "now" as parameters, which keeps them
//! pure and unit-testable.

/// The abbreviated months of a list row (`"mai"`, `"juin"`, `"mars"` and `"août"` are written in full).
const MONTHS_SHORT: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// Seconds since the Unix epoch, now.
pub fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(0))
        .unwrap_or(0)
}

#[cfg(unix)]
extern "C" {
    /// POSIX `tzset`: re-read the zone the system is set to (the `libc` crate does not declare it for Unix targets).
    fn tzset();
}

/// The phone's offset from UTC (seconds, east positive) at the instant `at`, as the C library knows its zone. Zero
/// where the C library cannot tell (and on the host platforms the unit tests run on without a Unix libc).
#[cfg(unix)]
// `time_t` and `tm_gmtoff` are 32 or 64 bits wide depending on the target: the casts are needed on some of them.
#[allow(clippy::unnecessary_cast)]
pub fn local_offset_secs(at: i64) -> i64 {
    let t = at as libc::time_t;
    // SAFETY: `tm` is a plain C struct that is valid all-zero (its zone-name pointer is then null), `localtime_r`
    // only writes into it and into the C library's own zone state, and the app calls this from its UI thread only.
    unsafe {
        tzset();
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// The phone's offset from UTC: unknown here, so UTC.
#[cfg(not(unix))]
pub fn local_offset_secs(_at: i64) -> i64 {
    0
}

/// Days from 1970-01-01 to the civil date `y-m-d` (proleptic Gregorian; Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date `(year, month 1-12, day 1-31)` of a day count since 1970-01-01 (the inverse of
/// [`days_from_civil`]).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// The instant of an ISO-8601 / RFC 3339 timestamp (`2026-10-19T08:12:03.123456Z`, a `+02:00` style zone, a space
/// instead of the `T`, a date alone) as seconds since the epoch. `None` for anything else.
pub fn parse_epoch(iso: &str) -> Option<i64> {
    let b = iso.trim().as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let s = b.get(from..from + len)?;
        if !s.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(s).ok()?.parse().ok()
    };
    let (year, month, day) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || !(1..=12).contains(&month) {
        return None;
    }
    if !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    let mut at = 10;
    let (mut hour, mut minute, mut second) = (0, 0, 0);
    if matches!(b.get(10), Some(b'T' | b' ' | b't')) {
        hour = num(11, 2)?;
        if b.get(13) != Some(&b':') {
            return None;
        }
        minute = num(14, 2)?;
        at = 16;
        if b.get(16) == Some(&b':') {
            second = num(17, 2)?;
            at = 19;
        }
        // Leap second 60 is folded into the next minute by the arithmetic below; anything past it is not a time.
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        if b.get(at) == Some(&b'.') {
            at += 1;
            while b.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
        }
    }
    let zone = match b.get(at) {
        None | Some(b'Z' | b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let (h, m) = (num(at + 1, 2)?, if b.get(at + 3) == Some(&b':') { num(at + 4, 2)? } else { num(at + 3, 2).unwrap_or(0) });
            let secs = h * 3600 + m * 60;
            if *sign == b'-' {
                -secs
            } else {
                secs
            }
        }
        Some(_) => return None,
    };
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - zone)
}

/// The wall-clock parts `(year, month 1-12, day, hour, minute)` of the instant `epoch` at `offset` seconds from UTC.
fn local_parts(epoch: i64, offset: i64) -> (i64, u32, u32, i64, i64) {
    let local = epoch + offset;
    let (y, m, d) = civil_from_days(local.div_euclid(86_400));
    let secs = local.rem_euclid(86_400);
    (y, m, d, secs / 3600, (secs % 3600) / 60)
}

/// The date of a thread in the list, the way the web writes it: the time (`"09:42"`) for today, the day and month
/// (`"12 oct."`) for this year, and the year too (`"12 oct. 2025"`) before. Empty when the timestamp is unreadable.
pub fn fmt_row_date(iso: &str, now: i64, offset: i64) -> String {
    let Some(t) = parse_epoch(iso) else { return String::new() };
    let (y, m, d, hh, mm) = local_parts(t, offset);
    let (ny, nm, nd, ..) = local_parts(now, offset);
    if (y, m, d) == (ny, nm, nd) {
        format!("{hh:02}:{mm:02}")
    } else if y == ny {
        format!("{d} {}", MONTHS_SHORT[m as usize - 1])
    } else {
        format!("{d} {} {y}", MONTHS_SHORT[m as usize - 1])
    }
}

/// The date of a message in the reader: always the day and the time (`"12 oct., 09:42"`, and the year when it is not
/// this one: `"12 oct. 2025, 09:42"`). Empty when the timestamp is unreadable.
pub fn fmt_message_date(iso: &str, now: i64, offset: i64) -> String {
    let Some(t) = parse_epoch(iso) else { return String::new() };
    let (y, m, d, hh, mm) = local_parts(t, offset);
    let (ny, ..) = local_parts(now, offset);
    let month = MONTHS_SHORT[m as usize - 1];
    if y == ny {
        format!("{d} {month}, {hh:02}:{mm:02}")
    } else {
        format!("{d} {month} {y}, {hh:02}:{mm:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_round_trip_with_the_epoch() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        for days in [-800_000, -1, 0, 59, 60, 365, 11_016, 20_000, 2_932_896] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, i64::from(m), i64::from(d)), days, "day {days}");
        }
    }

    #[test]
    fn timestamps_parse_with_fraction_zone_and_without_time() {
        assert_eq!(parse_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_epoch("2026-10-19T08:12:03.123456Z"), Some(1_792_397_523));
        assert_eq!(parse_epoch("2026-10-19T10:12:03+02:00"), Some(1_792_397_523), "a zone is folded into UTC");
        assert_eq!(parse_epoch("2026-10-19T03:42:03-04:30"), Some(1_792_397_523));
        assert_eq!(parse_epoch("2026-10-19 08:12:03"), Some(1_792_397_523), "a space instead of the T");
        assert_eq!(parse_epoch("2026-10-19T08:12Z"), Some(1_792_397_520), "no seconds");
        assert_eq!(parse_epoch("2026-10-19"), Some(1_792_368_000), "a date alone is midnight UTC");
    }

    #[test]
    fn unreadable_timestamps_are_refused() {
        for bad in ["", "not a date", "2026-13-01T00:00:00Z", "2026-02-30T00:00:00Z", "2026-10-19T25:00:00Z", "2026/10/19", "2026-10-19T08:12:03X"] {
            assert_eq!(parse_epoch(bad), None, "{bad:?}");
        }
        assert!(parse_epoch("2024-02-29T00:00:00Z").is_some(), "2024 is a leap year");
        assert_eq!(parse_epoch("2025-02-29T00:00:00Z"), None, "2025 is not");
    }

    #[test]
    fn a_row_shows_the_time_today_the_day_this_year_and_the_year_before() {
        // "Now" is 2026-10-19 14:00 UTC.
        let now = parse_epoch("2026-10-19T14:00:00Z").unwrap();
        assert_eq!(fmt_row_date("2026-10-19T09:42:11.5Z", now, 0), "09:42");
        assert_eq!(fmt_row_date("2026-10-18T23:59:59Z", now, 0), "18 oct.");
        assert_eq!(fmt_row_date("2026-05-02T08:00:00Z", now, 0), "2 mai");
        assert_eq!(fmt_row_date("2025-12-31T08:00:00Z", now, 0), "31 déc. 2025");
        assert_eq!(fmt_row_date("garbage", now, 0), "");
    }

    #[test]
    fn the_phone_zone_moves_the_day_boundary() {
        // 2026-10-18 23:30 UTC is already the 19th, 01:30, in Paris (UTC+2 in October): "today" there.
        let now = parse_epoch("2026-10-19T08:00:00Z").unwrap();
        let paris = 2 * 3600;
        assert_eq!(fmt_row_date("2026-10-18T23:30:00Z", now, paris), "01:30");
        assert_eq!(fmt_row_date("2026-10-18T23:30:00Z", now, 0), "18 oct.", "but yesterday in UTC");
        // And the other way round, west of Greenwich.
        assert_eq!(fmt_row_date("2026-10-19T01:30:00Z", now, -5 * 3600), "18 oct.");
        // The year follows the zone too.
        let new_year = parse_epoch("2027-01-01T00:30:00Z").unwrap();
        assert_eq!(fmt_row_date("2026-12-31T23:45:00Z", new_year, 0), "31 déc. 2026");
        assert_eq!(fmt_row_date("2026-12-31T23:45:00Z", new_year, 3600), "00:45", "midnight crossed in UTC+1");
    }

    #[test]
    fn a_message_always_shows_its_day_and_time() {
        let now = parse_epoch("2026-10-19T14:00:00Z").unwrap();
        assert_eq!(fmt_message_date("2026-10-19T09:42:11Z", now, 0), "19 oct., 09:42");
        assert_eq!(fmt_message_date("2025-03-04T17:05:00Z", now, 0), "4 mars 2025, 17:05");
        assert_eq!(fmt_message_date("", now, 0), "");
    }

    #[test]
    fn the_local_offset_is_a_plausible_number_of_seconds() {
        let off = local_offset_secs(now_epoch());
        assert!((-14 * 3600..=14 * 3600).contains(&off), "{off}");
        assert!(now_epoch() > 1_700_000_000, "the clock reads a date after 2023");
    }
}
