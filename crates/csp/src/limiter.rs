//! Limits for the reporting endpoint, which anybody can call. The original has none.

use std::cell::RefCell;
use std::collections::HashMap;

const WINDOW: i64 = 60;
const PER_ADDRESS: u32 = 100;
const PER_WINDOW: u32 = 1000;
/// The number of stored reports after which no others are.
pub const MAX_STORED_REPORTS: i64 = 50_000;

#[derive(Debug, Default)]
struct Window {
    number: i64,
    total: u32,
    addresses: HashMap<String, u32>,
}

/// Counts the reports of the current minute.
#[derive(Debug, Default)]
pub struct ReportLimiter(RefCell<Window>);

impl ReportLimiter {
    /// Whether a report from this address is accepted now.
    pub fn accept(&self, address: &str, now: i64) -> bool {
        let mut window = self.0.borrow_mut();
        if window.number != now / WINDOW {
            *window = Window {
                number: now / WINDOW,
                ..Window::default()
            };
        }
        if window.total >= PER_WINDOW {
            return false;
        }
        let count = window.addresses.entry(address.to_string()).or_default();
        if *count >= PER_ADDRESS {
            return false;
        }
        *count += 1;
        window.total += 1;
        true
    }
}

/// `IpAnonymizationUtility::anonymizeIp()` with the setting `SYS/ipAnonymization`.
pub fn anonymize_ip(address: &str, mask: i64) -> String {
    let groups = match mask {
        0 => return address.to_string(),
        1 => 1,
        _ => 2,
    };
    match address.parse() {
        Ok(std::net::IpAddr::V4(address)) => {
            let mut octets = address.octets();
            octets[4 - groups..].fill(0);
            std::net::Ipv4Addr::from(octets).to_string()
        }
        Ok(std::net::IpAddr::V6(address)) => {
            let mut segments = address.segments();
            segments[5 - groups..].fill(0);
            std::net::Ipv6Addr::from(segments).to_string()
        }
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_of_a_minute() {
        let limiter = ReportLimiter::default();
        let accepted = |address: &str, now: i64, count: usize| {
            (0..count).filter(|_| limiter.accept(address, now)).count()
        };
        assert_eq!(accepted("192.0.2.0", 600, 150), 100);
        assert_eq!(accepted("192.0.2.0", 659, 1), 0);
        assert_eq!(accepted("198.51.100.0", 659, 1), 1);
        assert_eq!(accepted("192.0.2.0", 660, 1), 1);
        let others: usize = (0..200)
            .map(|number| accepted(&format!("10.0.{number}.0"), 720, 10))
            .sum();
        assert_eq!(others, 1000);
    }

    #[test]
    fn addresses() {
        assert_eq!(anonymize_ip("192.0.2.77", 0), "192.0.2.77");
        assert_eq!(anonymize_ip("192.0.2.77", 1), "192.0.2.0");
        assert_eq!(anonymize_ip("192.0.2.77", 2), "192.0.0.0");
        assert_eq!(anonymize_ip("2001:db8:1:2:3:4:5:6", 1), "2001:db8:1:2::");
        assert_eq!(anonymize_ip("2001:db8:1:2:3:4:5:6", 2), "2001:db8:1::");
        assert_eq!(anonymize_ip("text", 1), "");
    }
}
