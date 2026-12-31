use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_COMMAND_OUTPUT_BYTES: u64 = 16 * 1024 * 1024;
const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(unix)]
const PIPE_POLL_INTERVAL_MS: i32 = 50;

struct PipeReader {
    buf: Arc<Mutex<Option<Vec<u8>>>>,
    cancel: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
}

#[cfg(unix)]
fn wait_pipe_readable(
    fd: std::os::unix::io::RawFd,
    timeout_ms: i32,
) -> Result<bool, std::io::Error> {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    const POLLIN: i16 = 0x0001;
    const POLLERR: i16 = 0x0008;
    const POLLHUP: i16 = 0x0010;
    const POLLNVAL: i16 = 0x0020;

    extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }

    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let rc = unsafe { poll(&mut pfd, 1, timeout_ms) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(err);
    }
    if rc == 0 {
        return Ok(false);
    }
    if (pfd.revents & POLLNVAL) != 0 {
        return Err(std::io::Error::from_raw_os_error(9));
    }
    Ok((pfd.revents & (POLLIN | POLLHUP | POLLERR)) != 0)
}

fn read_pipe_with_limit<R: Read, F>(
    mut pipe: R,
    max_bytes: u64,
    buf: &Mutex<Option<Vec<u8>>>,
    cancel: &AtomicBool,
    mut wait_readable: F,
) where
    F: FnMut() -> std::io::Result<bool>,
{
    let mut chunk = [0u8; 8192];
    let mut remaining = max_bytes;
    loop {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        match wait_readable() {
            Ok(false) => continue,
            Ok(true) => {}
            Err(_) => break,
        }
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                if remaining > 0 {
                    let to_copy = (n as u64).min(remaining) as usize;
                    match buf.lock() {
                        Ok(mut guard) => match guard.as_mut() {
                            Some(data) => data.extend_from_slice(&chunk[..to_copy]),
                            None => break,
                        },
                        Err(_) => break,
                    }
                    remaining -= to_copy as u64;
                }
                // When remaining == 0, keep draining without buffering so child cannot stall on a full pipe.
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

#[cfg(unix)]
fn spawn_pipe_reader_with_limit<R: Read + std::os::unix::io::AsRawFd + Send + 'static>(
    pipe: Option<R>,
    max_bytes: u64,
) -> PipeReader {
    let buf = Arc::new(Mutex::new(Some(Vec::new())));
    let buf_clone = Arc::clone(&buf);
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        if let Some(pipe) = pipe {
            let fd = pipe.as_raw_fd();
            read_pipe_with_limit(pipe, max_bytes, &buf_clone, &cancel_clone, || {
                wait_pipe_readable(fd, PIPE_POLL_INTERVAL_MS)
            });
        }
        let _ = tx.send(());
    });
    PipeReader {
        buf,
        cancel,
        done: rx,
    }
}

/// Spawn a bounded pipe-draining reader thread for non-Unix targets.
///
/// Note: `localats-core` does not depend on `windows-sys`, so anonymous pipes
/// on Windows are not polled via `PeekNamedPipe` or aborted via `CancelIoEx`.
/// Cancellation is checked both before and immediately after each `read()` call
/// so noisy grandchildren exit promptly; however, a silent grandchild holding
/// stdout or stderr open after timeout can still keep this reader thread
/// blocked in `pipe.read()` until the pipe closes (typically when the
/// grandchild exits).
#[cfg(not(unix))]
fn spawn_pipe_reader_with_limit<R: Read + Send + 'static>(
    pipe: Option<R>,
    max_bytes: u64,
) -> PipeReader {
    let buf = Arc::new(Mutex::new(Some(Vec::new())));
    let buf_clone = Arc::clone(&buf);
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        if let Some(pipe) = pipe {
            read_pipe_with_limit(pipe, max_bytes, &buf_clone, &cancel_clone, || Ok(true));
        }
        let _ = tx.send(());
    });
    PipeReader {
        buf,
        cancel,
        done: rx,
    }
}

impl PipeReader {
    fn finish(self, deadline: Instant) -> Vec<u8> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            let _ = self.done.recv_timeout(remaining);
        } else {
            let _ = self.done.try_recv();
        }
        self.cancel.store(true, Ordering::Release);
        match self.buf.lock() {
            Ok(mut guard) => guard.take().unwrap_or_default(),
            Err(poisoned) => poisoned.into_inner().take().unwrap_or_default(),
        }
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Ok(mut guard) = self.buf.lock() {
            guard.take();
        }
    }
}

pub(super) fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

pub(super) fn find_cli_binary(name: &str) -> Option<PathBuf> {
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let exe_name = if !exe_suffix.is_empty() && !name.ends_with(exe_suffix) {
        Some(format!("{name}{exe_suffix}"))
    } else {
        None
    };

    let find_in_dir = |dir: &Path| -> Option<PathBuf> {
        let cand = dir.join(name);
        if is_executable_file(&cand) {
            return Some(cand);
        }
        if let Some(ref exe) = exe_name {
            let exe_cand = dir.join(exe);
            if is_executable_file(&exe_cand) {
                return Some(exe_cand);
            }
        }
        None
    };

    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            if let Some(found) = find_in_dir(&dir) {
                return Some(found);
            }
        }
    }
    if let Some(home) = dirs::home_dir() {
        let local_bin = home.join(".local").join("bin");
        if let Some(found) = find_in_dir(&local_bin) {
            return Some(found);
        }
    }
    None
}

pub(super) fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(unix)]
fn send_sigkill(pid: i32) {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const SIGKILL: i32 = 9;
    unsafe { kill(pid, SIGKILL) };
}

pub(super) fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> anyhow::Result<Output> {
    run_command_with_limits(cmd, timeout, PIPE_DRAIN_TIMEOUT, MAX_COMMAND_OUTPUT_BYTES)
}

#[cfg(test)]
fn run_command_with_timeout_and_drain(
    cmd: &mut Command,
    timeout: Duration,
    drain_timeout: Duration,
) -> anyhow::Result<Output> {
    run_command_with_limits(cmd, timeout, drain_timeout, MAX_COMMAND_OUTPUT_BYTES)
}

fn run_command_with_limits(
    cmd: &mut Command,
    timeout: Duration,
    drain_timeout: Duration,
    max_output_bytes: u64,
) -> anyhow::Result<Output> {
    no_window(cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let stdout_reader = spawn_pipe_reader_with_limit(child.stdout.take(), max_output_bytes);
    let stderr_reader = spawn_pipe_reader_with_limit(child.stderr.take(), max_output_bytes);

    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            let drain_deadline = Instant::now() + drain_timeout;
            let stdout = stdout_reader.finish(drain_deadline);
            let stderr = stderr_reader.finish(drain_deadline);
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        let now = Instant::now();
        if now >= deadline {
            #[cfg(unix)]
            {
                extern "C" {
                    fn getpgid(pid: i32) -> i32;
                }
                if let Ok(child_pid) = i32::try_from(child.id()) {
                    // Only signal the process group when the child is its own group leader.
                    let pgid = unsafe { getpgid(child_pid) };
                    if pgid == child_pid && pgid > 1 {
                        send_sigkill(-pgid);
                    }
                }
                let _ = child.kill();
            }
            #[cfg(not(unix))]
            {
                let _ = child.kill();
            }
            let _ = child.wait();
            drop(stdout_reader);
            drop(stderr_reader);
            return Err(anyhow::anyhow!("Command timed out after {:?}", timeout));
        }
        let remaining = deadline - now;
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn run_command_with_timeout_fast_command_succeeds() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("echo hello");
        let output = run_command_with_timeout(&mut cmd, Duration::from_secs(2)).unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "hello");
    }

    #[cfg(unix)]
    #[test]
    fn run_command_with_timeout_slow_command_times_out() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("sleep 2");
        let err = run_command_with_timeout(&mut cmd, Duration::from_millis(50)).unwrap_err();
        assert!(
            err.to_string().contains("timed out"),
            "unexpected error: {err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_command_with_timeout_and_drain_does_not_hang_on_grandchild_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg("echo before-exit; sleep 30 & echo $! > \"$1\"")
            .arg("sh")
            .arg(&pid_file);

        let start = Instant::now();
        let output = run_command_with_timeout_and_drain(
            &mut cmd,
            Duration::from_secs(2),
            Duration::from_millis(100),
        )
        .unwrap();
        let elapsed = start.elapsed();

        if let Ok(pid_str) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                if pid > 1 {
                    send_sigkill(pid);
                }
            }
        }

        assert!(output.status.success());
        assert!(
            elapsed < Duration::from_secs(2),
            "expected bounded drain wait, took {elapsed:?}"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            "before-exit"
        );
    }

    #[cfg(unix)]
    #[test]
    fn is_executable_file_checks_unix_mode_bits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tool");
        std::fs::write(&file, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_executable_file(&file));

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable_file(&file));
    }

    #[cfg(unix)]
    #[test]
    fn run_command_with_limits_drains_output_past_cap_without_stalling() {
        let mut cmd = Command::new("sh");
        // Emit 256 KiB (> typical OS pipe buffer) while capping buffered capture to 1 KiB.
        cmd.arg("-c")
            .arg("dd if=/dev/zero bs=1024 count=256 2>/dev/null");
        let output = run_command_with_limits(
            &mut cmd,
            Duration::from_secs(5),
            Duration::from_secs(1),
            1024,
        )
        .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 1024);
    }

    #[cfg(unix)]
    #[test]
    fn pipe_reader_cancel_exits_thread_on_silent_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("silent_grandchild.pid");
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg("sleep 30 & echo $! > \"$1\"")
            .arg("sh")
            .arg(&pid_file);

        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout_reader = spawn_pipe_reader_with_limit(child.stdout.take(), 1024);
        let done_rx = &stdout_reader.done;
        let cancel = Arc::clone(&stdout_reader.cancel);
        let buf = Arc::clone(&stdout_reader.buf);
        let _ = child.wait();

        // Simulate PipeReader::drop / finish cancellation while grandchild still holds stdout open.
        cancel.store(true, Ordering::Release);
        if let Ok(mut guard) = buf.lock() {
            guard.take();
        }
        let exited = done_rx.recv_timeout(Duration::from_secs(1)).is_ok();
        drop(stdout_reader);

        if let Ok(pid_str) = std::fs::read_to_string(&pid_file) {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                if pid > 1 {
                    send_sigkill(pid);
                }
            }
        }
        assert!(exited, "expected reader thread to exit after cancel");
    }

    #[test]
    fn read_pipe_with_limit_stops_before_and_after_read_when_cancelled() {
        struct CancelingReader {
            cancel: Arc<AtomicBool>,
            calls: usize,
        }

        impl Read for CancelingReader {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.calls += 1;
                let data = b"after-cancel";
                buf[..data.len()].copy_from_slice(data);
                self.cancel.store(true, Ordering::Release);
                Ok(data.len())
            }
        }

        // Pre-canceled: must not read any bytes.
        let pre_cancel = Arc::new(AtomicBool::new(true));
        let pre_buf = Mutex::new(Some(Vec::new()));
        read_pipe_with_limit(&b"ignored"[..], 1024, &pre_buf, &pre_cancel, || Ok(true));
        assert!(pre_buf.lock().unwrap().as_ref().unwrap().is_empty());

        // Canceled while read() returns: must stop immediately without buffering the returned chunk.
        let mid_cancel = Arc::new(AtomicBool::new(false));
        let mid_buf = Mutex::new(Some(Vec::new()));
        let reader = CancelingReader {
            cancel: Arc::clone(&mid_cancel),
            calls: 0,
        };
        read_pipe_with_limit(reader, 1024, &mid_buf, &mid_cancel, || Ok(true));
        assert!(mid_buf.lock().unwrap().as_ref().unwrap().is_empty());
    }
}
