//! Logging and crash reports.
//!
//! Kirin logs through the `log` crate (GPUI does too), with `flexi_logger`,
//! to `$XDG_STATE_HOME/kirin/logs/kirin.log`, one line an event. A panic
//! writes a crash report to `$XDG_STATE_HOME/kirin/logs/crashes/`: what
//! failed and where, a backtrace, the versions and this process's latest log
//! lines. The next launch shows reports not yet seen ([`unseen_crashes`]).
//! Nothing leaves the machine.
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};

use flexi_logger::{
    Cleanup, Criterion, DeferredNow, Duplicate, FileSpec, LogSpecification, Logger, LoggerHandle,
    Naming,
};

/// The log is started afresh past this, the old one kept beside it.
const LOG_LIMIT: u64 = 4 << 20;
/// This process's latest log lines in a crash report.
const RECENT: usize = 300;
/// Crash reports kept; older ones are removed.
const REPORTS_KEPT: usize = 20;

fn state_directory() -> Option<PathBuf> {
    kirin_analysis::paths::state()
}

/// Where the log is written.
pub fn logs_directory() -> Option<PathBuf> {
    state_directory().map(|dir| dir.join("logs"))
}

/// Where crash reports are written.
pub fn crashes_directory() -> Option<PathBuf> {
    logs_directory().map(|dir| dir.join("crashes"))
}

/// Kept for the process's lifetime: dropping it stops logging.
static LOGGER: OnceLock<LoggerHandle> = OnceLock::new();

/// Kirin's own crates log their information; others (GPUI, its toolkit)
/// only warnings and errors.
fn specification() -> LogSpecification {
    LogSpecification::builder()
        .default(log::LevelFilter::Warn)
        .module("kirin", log::LevelFilter::Info)
        .build()
}

/// `2026-11-29 17:42:01.123Z WARN  [4242] kirin::engine: message`.
fn line(
    out: &mut dyn std::io::Write,
    now: &mut DeferredNow,
    record: &log::Record,
) -> std::io::Result<()> {
    write_line(out, now, record, false)
}

fn terminal_line(
    out: &mut dyn std::io::Write,
    now: &mut DeferredNow,
    record: &log::Record,
) -> std::io::Result<()> {
    write_line(out, now, record, true)
}

fn write_line(
    out: &mut dyn std::io::Write,
    now: &mut DeferredNow,
    record: &log::Record,
    colored: bool,
) -> std::io::Result<()> {
    write!(out, "{} ", utc(now.now_utc_owned()))?;
    if colored {
        write!(
            out,
            "{}",
            flexi_logger::style(record.level()).paint(format!("{:5}", record.level()))
        )?;
    } else {
        write!(out, "{:5}", record.level())?;
    }
    write!(
        out,
        " [{}] {}: {}",
        std::process::id(),
        record.target(),
        record.args()
    )
}

/// Starts logging and installs the crash-report hook. `echo` also prints
/// each line to standard error. Call once, first thing.
pub fn init(echo: bool) {
    let logger = Logger::with(specification()).format(line);
    let logger = match logs_directory() {
        Some(dir) => logger
            .log_to_file(
                FileSpec::default()
                    .directory(dir)
                    .basename("kirin")
                    .suppress_timestamp(),
            )
            .rotate(
                Criterion::Size(LOG_LIMIT),
                Naming::TimestampsCustomFormat {
                    current_infix: Some(""),
                    format: "%Y-%m-%d_%H-%M-%S",
                },
                Cleanup::KeepLogFiles(1),
            )
            .duplicate_to_stderr(if echo {
                Duplicate::All
            } else {
                Duplicate::None
            }),
        None if echo => logger.log_to_stderr(),
        None => logger.do_not_log(),
    };
    let stderr_format = if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
        line
    } else {
        terminal_line
    };
    if let Ok(handle) = logger.format_for_stderr(stderr_format).start() {
        let _ = LOGGER.set(handle);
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
        kirin_analysis::TESTED_VERSION,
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
    let recent = recent_lines();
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
        kirin_analysis::TESTED_VERSION,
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

/// This process's latest lines in the log, which other processes share.
fn recent_lines() -> Vec<String> {
    let Some(text) = logs_directory().and_then(|dir| std::fs::read(dir.join("kirin.log")).ok())
    else {
        return Vec::new();
    };
    let ours = format!(" [{}] ", std::process::id());
    let lines: Vec<String> = String::from_utf8_lossy(&text)
        .lines()
        .filter(|line| line.contains(&ours))
        .map(str::to_owned)
        .collect();
    lines[lines.len().saturating_sub(RECENT)..].to_vec()
}

fn utc(time: chrono::DateTime<chrono::Utc>) -> String {
    time.format("%Y-%m-%d %H:%M:%S%.3fZ").to_string()
}

/// `time` as UTC, `2026-11-29 17:42:01.123Z`.
pub fn timestamp(time: SystemTime) -> String {
    utc(time.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_colors_do_not_reach_file_logs() {
        let record = log::Record::builder()
            .level(log::Level::Error)
            .target("kirin::test")
            .args(format_args!("test message"))
            .build();
        let mut now = DeferredNow::new();
        let mut file = Vec::new();
        let mut terminal = Vec::new();
        line(&mut file, &mut now, &record).unwrap();
        terminal_line(&mut terminal, &mut now, &record).unwrap();
        let file = String::from_utf8(file).unwrap();
        let terminal = String::from_utf8(terminal).unwrap();
        assert!(!file.contains('\u{1b}'));
        assert!(terminal.contains("\u{1b}["));
        let suffix = format!(" [{}] kirin::test: test message", std::process::id());
        assert!(file.ends_with(&suffix));
        assert!(terminal.ends_with(&suffix));
    }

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
