//! Text formatting and parsing for the interface.
//!
//! Kirin formats numbers, sizes, paths, and times for the interface, and parses hexadecimal numbers
//! as people type them.

use std::path::Path;
use std::time::SystemTime;

/// Parses a hexadecimal number, with or without a `0x` or `0X` prefix.
pub fn parse_hex(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u64::from_str_radix(digits, 16).ok()
}

/// Formats a byte count as bytes below 1 KiB and as KiB or MiB with one decimal place above that.
pub fn byte_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.),
    }
}

/// Formats a byte count exactly. A multiple of a KiB or MiB is written in whole KiB or MiB.
///
/// A single byte is shown as `1 byte`. For other counts, the exact value in hexadecimal is shown as
/// well.
pub fn exact_size(bytes: u64) -> String {
    match bytes {
        1 => "1 byte".into(),
        n if n >= 1 << 20 && n.is_multiple_of(1 << 20) => {
            format!("{} MiB (0x{n:x} bytes)", n >> 20)
        }
        n if n >= 1 << 10 && n.is_multiple_of(1 << 10) => {
            format!("{} KiB (0x{n:x} bytes)", n >> 10)
        }
        n => format!("{n} bytes (0x{n:x})"),
    }
}

/// Strips the `sha256:` prefix from a content hash and returns the first twelve characters.
pub fn short_id(id: &str) -> &str {
    let hash = id.strip_prefix("sha256:").unwrap_or(id);
    &hash[..hash.len().min(12)]
}

/// Returns the last component of `path`, or the whole path when it has none.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Formats `path` with a leading `~` if it is under the home folder.
pub fn tilde(path: &Path) -> String {
    match dirs::home_dir() {
        Some(home) if path.starts_with(&home) => {
            format!("~/{}", path.strip_prefix(&home).unwrap_or(path).display())
        }
        _ => path.display().to_string(),
    }
}

/// Formats a count of `n` things. The noun is `one` for a single thing and `many` otherwise.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Returns how long ago `time` was (e.g. "2 hours ago").
///
/// A time less than a minute ago, or a time in the future, is shown as "just now".
pub fn ago(time: SystemTime) -> String {
    let seconds = SystemTime::now()
        .duration_since(time)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (count, unit) = match seconds {
        0..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn times_read_as_people_say_them() {
        let before = |seconds| SystemTime::now() - Duration::from_secs(seconds);
        assert_eq!(ago(before(5)), "just now");
        assert_eq!(ago(before(60)), "1 minute ago");
        assert_eq!(ago(before(7300)), "2 hours ago");
        assert_eq!(ago(before(3 * 86_400 + 10)), "3 days ago");
    }

    #[test]
    fn sizes_name_whole_units() {
        assert_eq!(exact_size(1), "1 byte");
        assert_eq!(exact_size(0x2000), "8 KiB (0x2000 bytes)");
        assert_eq!(exact_size(0x300000), "3 MiB (0x300000 bytes)");
        assert_eq!(exact_size(100), "100 bytes (0x64)");
        assert_eq!(byte_size(1000), "1000 bytes");
        assert_eq!(byte_size(1536), "1.5 KiB");
    }

    #[test]
    fn hex_takes_an_optional_prefix() {
        assert_eq!(parse_hex(" 0x2800 "), Some(0x2800));
        assert_eq!(parse_hex("ffffffffffffffff"), Some(u64::MAX));
        assert_eq!(parse_hex("0X1f"), Some(0x1f));
        assert_eq!(parse_hex("zz"), None);
        assert_eq!(short_id("sha256:0123456789abcdef"), "0123456789ab");
    }
}
