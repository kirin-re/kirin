//! Bounded, cancellable subprocess execution. Never run this on a rendering thread.
use crate::{Error, Result};
use std::{
    ffi::OsStr,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
const OUTPUT_LIMIT: u64 = 64 * 1024 * 1024;
fn drain(mut stream: impl Read, overflow: Arc<AtomicBool>) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream
        .by_ref()
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        overflow.store(true, Ordering::Relaxed);
    }
    Ok(bytes)
}
pub(crate) fn run(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let output = run_output(executable, args, cancel, timeout)?;
    checked_output(output)
}

pub(crate) fn checked_output(output: std::process::Output) -> Result<Vec<u8>> {
    if !output.status.success() {
        return Err(Error::Engine(format!(
            "Kuna exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

pub(crate) fn run_output(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<std::process::Output> {
    run_output_with_priority(executable, args, cancel, timeout, false)
}

#[derive(Default)]
struct Slots {
    running: usize,
    foreground_waiters: usize,
}
static SLOTS: std::sync::Mutex<Slots> = std::sync::Mutex::new(Slots {
    running: 0,
    foreground_waiters: 0,
});
struct Permit;
impl Drop for Permit {
    fn drop(&mut self) {
        SLOTS.lock().unwrap().running -= 1;
    }
}
pub(crate) fn run_output_with_priority(
    executable: &Path,
    args: &[&OsStr],
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<std::process::Output> {
    if !background {
        SLOTS.lock().unwrap().foreground_waiters += 1;
    }
    let permit = loop {
        let mut slots = SLOTS.lock().unwrap();
        if cancel.is_cancelled() {
            if !background {
                slots.foreground_waiters -= 1;
            }
            return Err(Error::Cancelled);
        }
        if slots.running < 2
            && (!background || (slots.running == 0 && slots.foreground_waiters == 0))
        {
            slots.running += 1;
            if !background {
                slots.foreground_waiters -= 1;
            }
            break Permit;
        }
        drop(slots);
        thread::sleep(Duration::from_millis(10));
    };
    let _permit = permit;
    let mut command = Command::new(executable);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|e| Error::Engine(format!("Cannot start {}: {e}", executable.display())))?;
    let overflow = Arc::new(AtomicBool::new(false));
    let out = child.stdout.take().expect("piped stdout");
    let err = child.stderr.take().expect("piped stderr");
    let stdout_flag = overflow.clone();
    let stderr_flag = overflow.clone();
    let stdout = thread::spawn(move || drain(out, stdout_flag));
    let stderr = thread::spawn(move || drain(err, stderr_flag));
    let started = Instant::now();
    let status = loop {
        if cancel.is_cancelled() || overflow.load(Ordering::Relaxed) || started.elapsed() > timeout
        {
            terminate(&mut child);
            let _ = child.wait();
            break Err(if cancel.is_cancelled() {
                Error::Cancelled
            } else if overflow.load(Ordering::Relaxed) {
                Error::Engine("Kuna output exceeded the query limit".into())
            } else {
                Error::Engine("Kuna query timed out".into())
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => {
                terminate(&mut child);
                let _ = child.wait();
                break Err(Error::Engine(error.to_string()));
            }
        }
    };
    let output = stdout
        .join()
        .map_err(|_| Error::Engine("Output reader failed".into()))??;
    let errors = stderr
        .join()
        .map_err(|_| Error::Engine("Diagnostic reader failed".into()))??;
    let status = status?;
    if overflow.load(Ordering::Relaxed) {
        return Err(Error::Engine("Kuna output exceeded the query limit".into()));
    }
    Ok(std::process::Output {
        status,
        stdout: output,
        stderr: errors,
    })
}

fn terminate(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // The child owns a new process group; descendants must not keep output pipes alive.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill();
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn cancellation_reaps_a_running_process_and_its_descendants() {
        let cancel = Cancellation::default();
        let request = cancel.clone();
        let start = Instant::now();
        let worker = thread::spawn(move || {
            run(
                Path::new("/bin/sh"),
                &[OsStr::new("-c"), OsStr::new("sleep 20 & wait")],
                &request,
                Duration::from_secs(30),
            )
        });
        thread::sleep(Duration::from_millis(100));
        cancel.cancel();
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
