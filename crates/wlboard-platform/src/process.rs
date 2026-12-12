//! Bounded-timeout subprocess helpers that terminate and reap hung child processes.
//!
//! Used by desktop reload notifications (`kbuildsycoca6`, `dbus-send`) and clipboard CLI helpers
//! (`wl-paste`, `wl-copy`, `xclip`, `xsel`) so external tools can never freeze the UI event loop
//! or leave zombie processes behind.

use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tracing::warn;

/// Upper bound on captured stdout per timed command to prevent unbounded memory growth.
pub const MAX_CAPTURED_STDOUT_BYTES: usize = 1024 * 1024;

/// Failure returned by bounded-timeout subprocess helpers.
#[derive(Debug)]
pub enum CommandTimeoutError {
    /// Failed to spawn or query the child process.
    Io(io::Error),
    /// The child exceeded the configured timeout and was killed and reaped.
    TimedOut,
}

/// Captured exit status and stdout from [`run_command_output_with_timeout`].
#[derive(Debug)]
pub struct TimedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
}

/// Wait for `child` to exit within `timeout`; if it exceeds `timeout`, kill and reap it.
pub fn wait_child_with_timeout(
    child: &mut Child,
    timeout: Duration,
) -> Result<ExitStatus, CommandTimeoutError> {
    let deadline = Instant::now() + timeout;
    let mut poll_delay = Duration::from_millis(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CommandTimeoutError::Io(err));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(CommandTimeoutError::TimedOut);
        }
        thread::sleep(poll_delay.min(deadline - now));
        poll_delay = (poll_delay * 2).min(Duration::from_millis(20));
    }
}

/// Run a command with null stdio and return its [`ExitStatus`] within `timeout`.
pub fn run_command_status_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<ExitStatus, CommandTimeoutError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(CommandTimeoutError::Io)?;
    wait_child_with_timeout(&mut child, timeout)
}

/// Run a command and capture up to [`MAX_CAPTURED_STDOUT_BYTES`] of stdout within `timeout`.
///
/// Stdout is drained concurrently on a helper thread so large outputs cannot deadlock the pipe
/// buffer, and hung children are killed and reaped on timeout.
pub fn run_command_output_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<TimedOutput, CommandTimeoutError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(CommandTimeoutError::Io)?;

    let reader = child.stdout.take().map(|mut pipe| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let remaining = MAX_CAPTURED_STDOUT_BYTES.saturating_sub(buf.len());
                        if remaining > 0 {
                            buf.extend_from_slice(&chunk[..n.min(remaining)]);
                        }
                    }
                }
            }
            buf
        })
    });

    match wait_child_with_timeout(&mut child, timeout) {
        Ok(status) => {
            let stdout = reader
                .and_then(|handle| handle.join().ok())
                .unwrap_or_default();
            Ok(TimedOutput { status, stdout })
        }
        Err(err) => {
            // Child is already killed and reaped; do not block joining if a grandchild kept stdout open.
            drop(reader);
            Err(err)
        }
    }
}

/// Run a command, write `input` to its stdin asynchronously, and wait up to `timeout`.
pub fn run_command_with_stdin_timeout(
    program: &str,
    args: &[&str],
    input: &[u8],
    timeout: Duration,
) -> Result<ExitStatus, CommandTimeoutError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(CommandTimeoutError::Io)?;

    if let Some(mut stdin) = child.stdin.take() {
        let payload = input.to_vec();
        let _writer = thread::spawn(move || {
            let _ = stdin.write_all(&payload);
        });
    }

    wait_child_with_timeout(&mut child, timeout)
}

/// Execute a fire-and-forget external command on a background thread with a bounded timeout,
/// killing and reaping the child if it hangs so it never blocks the caller or leaks zombies.
pub fn spawn_command_with_timeout(program: &str, args: &[&str], timeout: Duration) {
    let program_owned = program.to_owned();
    let args_owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let _ = thread::Builder::new()
        .name(format!("wlboard-cmd-{program_owned}"))
        .spawn(move || {
            let arg_refs: Vec<&str> = args_owned.iter().map(String::as_str).collect();
            if let Err(CommandTimeoutError::TimedOut) =
                run_command_status_with_timeout(&program_owned, &arg_refs, timeout)
            {
                warn!(
                    "External command `{program_owned}` timed out after {:?} and was terminated",
                    timeout
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn fast_command_returns_stdout_and_exit_status() {
        let out = run_command_output_with_timeout(
            "sh",
            &["-c", "printf 'hello wlboard'"],
            Duration::from_secs(2),
        )
        .expect("fast command should succeed");
        assert!(out.status.success());
        assert_eq!(out.stdout, b"hello wlboard");
    }

    #[test]
    fn hanging_command_times_out_promptly_and_kills_and_reaps_child() {
        let mut child = Command::new("sleep")
            .arg("10")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let pid = child.id();

        let started = Instant::now();
        let result = wait_child_with_timeout(&mut child, Duration::from_millis(120));
        let elapsed = started.elapsed();

        assert!(
            matches!(result, Err(CommandTimeoutError::TimedOut)),
            "expected TimedOut, got: {result:?}"
        );
        assert!(
            elapsed < Duration::from_millis(800),
            "timeout took too long: {elapsed:?}"
        );
        // Because `wait_child_with_timeout` killed and reaped the child, its /proc entry is gone
        // (neither alive nor lingering as a zombie).
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "child pid {pid} should be killed and reaped"
        );
    }

    #[test]
    fn hanging_output_and_stdin_commands_time_out_promptly() {
        let started = Instant::now();
        let out_res = run_command_output_with_timeout("sleep", &["10"], Duration::from_millis(120));
        assert!(matches!(out_res, Err(CommandTimeoutError::TimedOut)));
        assert!(started.elapsed() < Duration::from_millis(800));

        let ok_stdin = run_command_with_stdin_timeout(
            "cat",
            &[],
            b"clipboard payload",
            Duration::from_secs(2),
        )
        .expect("cat should finish quickly");
        assert!(ok_stdin.success());

        let started = Instant::now();
        let stdin_res = run_command_with_stdin_timeout(
            "sleep",
            &["10"],
            b"ignored",
            Duration::from_millis(120),
        );
        assert!(matches!(stdin_res, Err(CommandTimeoutError::TimedOut)));
        assert!(started.elapsed() < Duration::from_millis(800));
    }
}
