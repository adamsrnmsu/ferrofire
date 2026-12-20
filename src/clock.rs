//! The wall clock, in one place.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Wall clock as the time since the Unix epoch (zero if the clock is set before 1970).
pub fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_clock_is_unix_time() {
        assert!(super::now().as_millis() > 1_700_000_000_000);
    }
}
