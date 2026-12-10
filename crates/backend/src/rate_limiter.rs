//! `RateLimiterFactory::createLoginRateLimiter()` with Symfony's sliding window policy; the
//! windows live in the backend's storage like in the "ratelimiter" cache.

/// Symfony's `SlidingWindow`.
#[derive(Debug, Clone, PartialEq)]
pub struct SlidingWindow {
    hit_count: i64,
    hit_count_for_last_window: i64,
    interval: f64,
    window_end_at: f64,
}

impl SlidingWindow {
    fn new(interval: f64, now: f64) -> Self {
        Self {
            hit_count: 0,
            hit_count_for_last_window: 0,
            interval,
            window_end_at: now + interval,
        }
    }

    /// `createFromPreviousWindow()`.
    fn from_previous(window: &SlidingWindow, interval: f64, now: f64) -> Self {
        let mut new = Self::new(interval, now);
        let window_end_at = window.window_end_at + interval;
        if now < window_end_at {
            new.hit_count_for_last_window = window.hit_count;
            new.window_end_at = window_end_at;
        }
        new
    }

    fn is_expired(&self, now: f64) -> bool {
        now > self.window_end_at
    }

    fn hit_count(&self, now: f64) -> i64 {
        let start = self.window_end_at - self.interval;
        let percent = ((now - start) / self.interval).min(1.0);
        (self.hit_count_for_last_window as f64 * (1.0 - percent) + self.hit_count as f64).floor()
            as i64
    }

    /// `calculateTimeForTokens()`.
    fn time_for_tokens(&self, max_size: i64, tokens: i64, now: f64) -> f64 {
        let remaining = max_size - self.hit_count(now);
        if remaining >= tokens {
            return 0.0;
        }
        let start = self.window_end_at - self.interval;
        let time_passed = now - start;
        let window_passed = (time_passed / self.interval).min(1.0);
        let releasable = (max_size as f64
            - (self.hit_count_for_last_window as f64 * (1.0 - window_passed)).floor())
        .max(1.0);
        let remaining_window = self.interval - time_passed;
        let needed = (tokens - remaining) as f64;
        if releasable >= needed {
            return needed * (remaining_window / releasable.max(1.0));
        }
        (self.window_end_at - now) + (needed - releasable) * (self.interval / max_size as f64)
    }
}

/// The outcome of `consume()`: accepted, or rejected with the time to retry after.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RateLimit {
    Accepted,
    Rejected { retry_after: i64 },
}

/// `SlidingWindowLimiter::consume(1)` on the stored window of `id`.
pub(crate) fn consume(
    storage: &mut std::collections::HashMap<String, SlidingWindow>,
    id: &str,
    limit: i64,
    interval: f64,
    now: f64,
) -> RateLimit {
    let window = match storage.get(id) {
        None => SlidingWindow::new(interval, now),
        Some(window) if window.is_expired(now) => {
            SlidingWindow::from_previous(window, interval, now)
        }
        Some(window) => window.clone(),
    };
    let mut window = window;
    let available = limit - window.hit_count(now);
    let result = if available >= 1 {
        window.hit_count += 1;
        RateLimit::Accepted
    } else {
        let wait = window.time_for_tokens(limit, 1, now);
        RateLimit::Rejected {
            retry_after: (now + wait) as i64,
        }
    };
    storage.insert(id.to_string(), window);
    result
}

/// `DateInterval::createFromDateString()` in seconds, for the forms the configuration uses.
pub(crate) fn interval_seconds(interval: &str) -> f64 {
    let mut seconds = 0.0;
    let parts: Vec<&str> = interval.split_whitespace().collect();
    for pair in parts.chunks(2) {
        let amount: f64 = pair[0].trim_start_matches('+').parse().unwrap_or(0.0);
        let unit = pair.get(1).copied().unwrap_or("").to_ascii_lowercase();
        let factor = match unit.trim_end_matches('s') {
            "sec" | "second" => 1.0,
            "min" | "minute" => 60.0,
            "hour" => 3600.0,
            "day" => 86400.0,
            "week" => 604800.0,
            _ => 0.0,
        };
        seconds += amount * factor;
    }
    seconds
}
