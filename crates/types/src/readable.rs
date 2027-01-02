//! `size`, `time`: sizes and durations for people: `1.95 GB`, and the two biggest units of `1h 1m`.

#[must_use]
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let value = format!("{value:.2}");
    format!("{} {}", value.trim_end_matches('0').trim_end_matches('.'), UNITS[unit])
}

#[must_use]
pub fn time(seconds: u64) -> String {
    let (mut left, mut parts) = (seconds, Vec::new());
    for (name, period) in [("d", 86_400), ("h", 3_600), ("m", 60), ("s", 1)] {
        if left >= period {
            parts.push(format!("{}{name}", left / period));
            left %= period;
        }
    }
    parts.truncate(2);
    if parts.is_empty() { "0s".into() } else { parts.join(" ") }
}
