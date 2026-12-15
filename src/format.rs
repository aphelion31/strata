//! Purpose: Human formats for sizes, times and durations, as the original React UI shows them.
//! Caller: every page module.
//! Dependencies: chrono.
//! Main functions: bytes, time, duration.
//! Side effects: None.

use chrono::{DateTime, FixedOffset};

/// Same steps as the original `formatBytes`: 1024 based, whole B and KB, one decimal above.
pub fn bytes(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        return "—".into();
    }
    if n < 1024.0 {
        return format!("{} B", n.round());
    }
    let kb = n / 1024.0;
    if kb < 1024.0 {
        return format!("{} KB", kb.round());
    }
    let mut value = kb / 1024.0;
    for unit in ["MB", "GB"] {
        if value < 1024.0 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.1} TB")
}

/// The server's users read Jakarta time (UTC+7), written like `toLocaleString()` in en-US.
pub fn time(rfc3339: &str) -> String {
    let Ok(t) = DateTime::parse_from_rfc3339(rfc3339) else {
        return "—".into();
    };
    let wib = FixedOffset::east_opt(7 * 3600).expect("valid offset");
    t.with_timezone(&wib)
        .format("%-m/%-d/%Y, %-I:%M:%S %p")
        .to_string()
}

/// Same as the original `formatDuration`: `<1s`, `5s`, `2m 5s`, `1h 2m 5s`.
pub fn duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 1.0 {
        return "<1s".into();
    }
    let total = seconds as u64;
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}h {m}m {s}s")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(bytes(0.0), "0 B");
        assert_eq!(bytes(1536.0), "2 KB");
        assert_eq!(bytes(5.5 * 1024.0 * 1024.0), "5.5 MB");
        assert_eq!(bytes(3.0 * 1024f64.powi(4)), "3.0 TB");
    }

    #[test]
    fn times() {
        assert_eq!(time("2026-12-15T06:47:09Z"), "12/15/2026, 1:47:09 PM");
        assert_eq!(time("nope"), "—");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(0.4), "<1s");
        assert_eq!(duration(125.0), "2m 5s");
        assert_eq!(duration(3725.0), "1h 2m 5s");
    }
}
