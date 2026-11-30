//! Logging and crash reports.
//!
//! Kirin logs through the `log` crate (GPUI does too) to
//! `$XDG_STATE_HOME/kirin/logs/kirin.log`, one line an event, and keeps the
//! latest lines in memory. A panic writes a crash report to
//! `$XDG_STATE_HOME/kirin/logs/crashes/`: what failed and where, a backtrace,
//! the versions and those recent lines. The next launch shows reports not
//! yet seen ([`unseen_crashes`]). Nothing leaves the machine.
use std::{
    collections::VecDeque,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

/// A log is started afresh (the old one kept as `kirin.1.log`) past this.
const LOG_LIMIT: u64 = 4 << 20;
/// Lines kept in memory for a crash report.
const RECENT: usize = 300;
/// Crash reports kept; older ones are removed.
const REPORTS_KEPT: usize = 20;

fn state_directory() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .map(|base| base.join("kirin"))
}

/// Where the log is written.
pub fn logs_directory() -> Option<PathBuf> {
    state_directory().map(|dir| dir.join("logs"))
}

/// Where crash reports are written.
pub fn crashes_directory() -> Option<PathBuf> {
    logs_directory().map(|dir| dir.join("crashes"))
}

struct Logger {
    file: Mutex<Option<std::fs::File>>,
    recent: Mutex<VecDeque<String>>,
    echo: bool,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= level_for(metadata.target())
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {:5} [{}] {}: {}",
            timestamp(SystemTime::now()),
            record.level(),
            std::process::id(),
            record.target(),
            record.args()
        );
        if self.echo {
            eprintln!("{line}");
        }
        if let Some(file) = self.file.lock().unwrap().as_mut() {
            let _ = writeln!(file, "{line}");
        }
        let mut recent = self.recent.lock().unwrap();
        if recent.len() == RECENT {
            recent.pop_front();
        }
        recent.push_back(line);
    }
    fn flush(&self) {
        if let Some(file) = self.file.lock().unwrap().as_mut() {
            let _ = file.flush();
        }
    }
}

/// Kirin's own crates log their information; others (GPUI, its toolkit)
/// only warnings and errors.
fn level_for(target: &str) -> log::LevelFilter {
    if target.starts_with("kirin") {
        log::LevelFilter::Info
    } else {
        log::LevelFilter::Warn
    }
}

/// Starts logging and installs the crash-report hook. `echo` also prints
/// each line to standard error. Call once, first thing.
pub fn init(echo: bool) {
    let file = logs_directory().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("kirin.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
            let _ = std::fs::rename(&path, dir.join("kirin.1.log"));
        }
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    let logger = LOGGER.get_or_init(|| Logger {
        file: Mutex::new(file),
        recent: Mutex::new(VecDeque::with_capacity(RECENT)),
        echo,
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let path = write_report(info);
        match &path {
            Some(path) => {
                log::error!(target: "kirin", "Crashed; report written to {}", path.display())
            }
            None => log::error!(target: "kirin", "Crashed; the report could not be written"),
        }
        log::logger().flush();
        previous(info);
    }));
    log::info!(
        target: "kirin",
        "Kirin {} started (engine {}, {})",
        env!("CARGO_PKG_VERSION"),
        kirin_kuna::TESTED_VERSION,
        system()
    );
}

/// The operating system, as a person would name it.
fn system() -> String {
    let pretty = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|name| name.trim_matches('"').to_owned())
        });
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .ok()
        .map(|release| release.trim().to_owned());
    match (pretty, kernel) {
        (Some(name), Some(kernel)) => format!("{name}, Linux {kernel}"),
        (Some(name), None) => name,
        (None, Some(kernel)) => format!("Linux {kernel}"),
        (None, None) => format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
    }
}

fn write_report(info: &std::panic::PanicHookInfo) -> Option<PathBuf> {
    let dir = crashes_directory()?;
    std::fs::create_dir_all(&dir).ok()?;
    let now = SystemTime::now();
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".to_owned());
    let location = info.location().map_or_else(
        || "unknown".to_owned(),
        |l| format!("{}:{}", l.file(), l.line()),
    );
    let thread = std::thread::current();
    let recent = LOGGER
        .get()
        .map(|logger| {
            logger
                .recent
                .lock()
                .map(|r| r.iter().cloned().collect::<Vec<_>>())
        })
        .and_then(Result::ok)
        .unwrap_or_default();
    let report = format!(
        "Kirin crash report\n\
         \n\
         Time: {}\n\
         Kirin: {}\n\
         Engine: {}\n\
         System: {} ({})\n\
         Thread: {}\n\
         Location: {location}\n\
         \n\
         {message}\n\
         \n\
         Backtrace:\n{}\n\
         Recent log:\n{}\n",
        timestamp(now),
        env!("CARGO_PKG_VERSION"),
        kirin_kuna::TESTED_VERSION,
        system(),
        std::env::consts::ARCH,
        thread.name().unwrap_or("unnamed"),
        std::backtrace::Backtrace::force_capture(),
        recent.join("\n"),
    );
    let seconds = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = dir.join(format!("crash-{seconds}-{}.txt", std::process::id()));
    std::fs::write(&path, report).ok()?;
    prune(&dir);
    Some(path)
}

/// Keeps the newest reports.
fn prune(dir: &Path) {
    let mut reports = reports_in(dir);
    if reports.len() <= REPORTS_KEPT {
        return;
    }
    reports.sort_by_key(|report| std::cmp::Reverse(report.time));
    for report in &reports[REPORTS_KEPT..] {
        let _ = std::fs::remove_file(&report.path);
        let _ = std::fs::remove_file(seen_marker(&report.path));
    }
}

/// A crash report on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrashReport {
    pub path: PathBuf,
    pub time: SystemTime,
    /// The panic message: the line after the header.
    pub message: String,
}

impl CrashReport {
    /// The whole report.
    pub fn text(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap_or_default()
    }
}

fn seen_marker(report: &Path) -> PathBuf {
    report.with_extension("seen")
}

fn reports_in(dir: &Path) -> Vec<CrashReport> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "txt")
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("crash-"))
        })
        .filter_map(|path| {
            let time = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
            let text = std::fs::read_to_string(&path).ok()?;
            // The message follows the first blank line after the header.
            let message = text
                .split("\n\n")
                .nth(2)
                .unwrap_or_default()
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            Some(CrashReport {
                path,
                time,
                message,
            })
        })
        .collect()
}

/// Crash reports the user has not been shown, newest first.
pub fn unseen_crashes() -> Vec<CrashReport> {
    let Some(dir) = crashes_directory() else {
        return Vec::new();
    };
    let mut reports: Vec<_> = reports_in(&dir)
        .into_iter()
        .filter(|report| !seen_marker(&report.path).exists())
        .collect();
    reports.sort_by_key(|report| std::cmp::Reverse(report.time));
    reports
}

/// Marks `report` as shown, so later launches do not show it again.
pub fn mark_seen(report: &CrashReport) {
    let _ = std::fs::write(seen_marker(&report.path), b"");
}

/// `time` as UTC, `2026-11-29 17:42:01.123Z`.
pub fn timestamp(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil(days as i64);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        since.subsec_millis()
    )
}

/// The date `days` after 1970-01-01 (Howard Hinnant's algorithm).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_utc_dates() {
        let time = UNIX_EPOCH + std::time::Duration::from_millis(1_795_967_321_123);
        assert_eq!(timestamp(time), "2026-11-29 15:48:41.123Z");
        assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01 00:00:00.000Z");
        // A leap day.
        let leap = UNIX_EPOCH + std::time::Duration::from_secs(951_782_400);
        assert!(timestamp(leap).starts_with("2000-02-29"));
    }

    #[test]
    fn unseen_reports_are_listed_once_marked() {
        let dir = std::env::temp_dir().join(format!("kirin-crashes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let report = dir.join("crash-1-2.txt");
        std::fs::write(
            &report,
            "Kirin crash report\n\nTime: x\n\nindex out of bounds\n\n",
        )
        .unwrap();
        let found = reports_in(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].message, "index out of bounds");
        mark_seen(&found[0]);
        assert!(seen_marker(&report).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
