//! Logging setup: stderr plus a persistent log file, and a panic hook that records a backtrace.
//!
//! wlboard usually runs from autostart, the tray, KWin's input-method launcher or the SDDM
//! greeter, where stderr goes nowhere. The log file makes bug reports possible:
//! `$XDG_STATE_HOME/wlboard/wlboard.log` (default `~/.local/state/wlboard/wlboard.log`),
//! rotated to `wlboard.log.1` once it grows past 1 MiB.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt;
use tracing_subscriber::prelude::*;

const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Where to write the log file.
pub enum LogFile {
    /// `$XDG_STATE_HOME/wlboard/wlboard.log`.
    Default,
    Path(PathBuf),
    Disabled,
}

impl LogFile {
    /// Interpret `--log-file`, falling back to `WLBOARD_LOG_FILE`. `-` or `none` disables the file.
    pub fn from_cli(arg: Option<PathBuf>) -> Self {
        let raw = arg.or_else(|| std::env::var_os("WLBOARD_LOG_FILE").map(PathBuf::from));
        match raw {
            None => Self::Default,
            Some(p) if p.as_os_str() == "-" || p.as_os_str() == "none" => Self::Disabled,
            Some(p) => Self::Path(p),
        }
    }

    fn resolve(self) -> Option<PathBuf> {
        match self {
            Self::Disabled => None,
            Self::Path(p) => Some(p),
            Self::Default => {
                let state = std::env::var_os("XDG_STATE_HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .or_else(|| {
                        std::env::var_os("HOME")
                            .map(|h| PathBuf::from(h).join(".local").join("state"))
                    })?;
                Some(state.join("wlboard").join("wlboard.log"))
            }
        }
    }
}

/// Install the global tracing subscriber. Returns the log file path if one was opened.
pub fn init(log_file: LogFile) -> Option<PathBuf> {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("wlboard=info"));

    let opened = log_file
        .resolve()
        .and_then(|path| open_rotated(&path).map(|file| (path, file)));

    let stderr_layer = fmt::layer().with_target(false);
    let file_layer = opened.as_ref().and_then(|(_, file)| {
        let file = file.try_clone().ok()?;
        Some(
            fmt::layer()
                .with_target(false)
                .with_ansi(false)
                .with_writer(Mutex::new(file)),
        )
    });

    tracing_subscriber::registry()
        .with(filter)
        .with(stderr_layer)
        .with(file_layer)
        .init();

    opened.map(|(path, _)| path)
}

/// Open `path` for appending, first moving it to `<path>.1` if it is larger than 1 MiB.
/// Any failure (read-only home, missing `$HOME` under a greeter…) just disables the file.
fn open_rotated(path: &Path) -> Option<File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).ok()?;
    }
    if fs::metadata(path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let mut rotated = path.as_os_str().to_owned();
        rotated.push(".1");
        let _ = fs::rename(path, rotated);
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Log every panic (with a backtrace) through tracing, so it lands in the log file as well
/// as on stderr. Release builds use `panic = "abort"`; this hook still runs before the abort.
/// Held virtual keys are released by the kernel (uinput device teardown) or the compositor
/// (virtual-keyboard object destroyed with the connection) when the process dies.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        let backtrace = std::backtrace::Backtrace::force_capture();
        tracing::error!("panic in thread '{name}': {info}\nbacktrace:\n{backtrace}");
    }));
}
