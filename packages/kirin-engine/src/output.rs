//! The frame stream on stdout.
//!
//! Kuna prints notes from deep inside loads and passes. Anything printed on stdout would
//! corrupt the frames, so [`take`] moves the process stdout to stderr and returns the original
//! stdout for frames only.

use std::fs::File;
use std::io::Write;

/// Takes the original stdout for frames and sends everything else written to stdout to stderr.
#[cfg(unix)]
pub fn take() -> File {
    use std::os::fd::FromRawFd;
    std::io::stdout().flush().expect("flush stdout");
    // SAFETY: 1 and 2 are the process's standard descriptors. `dup` returns a new descriptor
    // that this function alone owns.
    unsafe {
        let frames = libc::dup(1);
        assert!(frames >= 0, "duplicate stdout");
        assert!(libc::dup2(2, 1) >= 0, "point stdout at stderr");
        File::from_raw_fd(frames)
    }
}

/// Takes the original stdout for frames and sends everything else written to stdout to stderr.
#[cfg(windows)]
pub fn take() -> File {
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::System::Console::{STD_OUTPUT_HANDLE, SetStdHandle};
    std::io::stdout().flush().expect("flush stdout");
    let stdout = std::io::stdout().as_raw_handle();
    let stderr = std::io::stderr().as_raw_handle();
    // SAFETY: the stdout handle stays open: the returned file owns it from here on, and the
    // process's standard output now names the stderr handle, which std reads on every write.
    unsafe {
        assert!(
            SetStdHandle(STD_OUTPUT_HANDLE, stderr) != 0,
            "point stdout at stderr"
        );
        File::from_raw_handle(stdout)
    }
}

/// Writes `message` as one frame, or exits if Kirin stopped reading.
pub fn send<T: serde::Serialize>(frames: &mut File, message: &T) {
    if kirin_engine_protocol::frame::write(frames, message).is_err() {
        // Kirin closed the pipe, so there is nobody to answer.
        std::process::exit(0);
    }
}
