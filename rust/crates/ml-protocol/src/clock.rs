//! The time as Python stores it.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970, like `time.time()`.
pub fn now() -> f64 {
    // A clock set before 1970 is the only failure.
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}
