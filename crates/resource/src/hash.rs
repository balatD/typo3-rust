//! `HashService::hmac()` and the date format of HTTP headers.

use hmac::{Hmac, Mac};
use sha3::Sha3_256;

/// `hash_hmac('sha3-256', $data, $secret)`.
pub fn hmac_sha3_256(secret: &str, data: &str) -> String {
    let mut mac =
        Hmac::<Sha3_256>::new_from_slice(secret.as_bytes()).expect("HMAC takes keys of any length");
    mac.update(data.as_bytes());
    crate::driver::local::hex(&mac.finalize().into_bytes())
}

/// `gmdate('D, d M Y H:i:s', $timestamp)`.
pub fn gmdate_rfc(timestamp: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = timestamp.div_euclid(86400);
    let seconds = timestamp.rem_euclid(86400);
    let weekday = DAYS[days.rem_euclid(7) as usize];
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let day_of_era = z.rem_euclid(146097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{weekday}, {day:02} {} {year} {:02}:{:02}:{:02}",
        MONTHS[(month - 1) as usize],
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_http_dates() {
        assert_eq!(gmdate_rfc(0), "Thu, 01 Jan 1970 00:00:00");
        assert_eq!(gmdate_rfc(2000000000), "Wed, 18 May 2033 03:33:20");
    }
}
