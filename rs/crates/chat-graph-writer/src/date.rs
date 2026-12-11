//! UTC calendar arithmetic without a date dependency (proleptic Gregorian, days from 1970-01-01).

/// Latest instant rendered: 9999-12-31T23:59:59Z. Values outside 1970..=9999 are clamped.
const MAX_MS: i64 = 253_402_300_799_999;

/// `(year, month, day, hour, minute, second)` in UTC.
fn utc_parts(ms: i64) -> (i64, u32, u32, u32, u32, u32) {
    let ms = ms.clamp(0, MAX_MS);
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = u32::try_from(secs.rem_euclid(86_400)).unwrap_or(0);
    // Days to civil date (the well-known era/day-of-era decomposition).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// `2026-11-18T02:25:00Z`.
pub(crate) fn iso(ms: i64) -> String {
    let (y, mo, d, h, mi, s) = utc_parts(ms);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `2026_11_18`: the journal file stem of the UTC day.
pub fn journal_stem(ms: i64) -> String {
    let (y, mo, d, ..) = utc_parts(ms);
    format!("{y:04}_{mo:02}_{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_instants() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_794_968_700_000), "2026-11-18T02:25:00Z");
        assert_eq!(journal_stem(951_782_400_000), "2000_02_29");
        assert_eq!(journal_stem(-5), "1970_01_01");
        assert_eq!(journal_stem(i64::MAX), "9999_12_31");
    }
}
