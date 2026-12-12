//! KDE Plasma Lockscreen & SDDM configuration helpers for `wlboard`.
//!
//! Configures KWin's `[Wayland] InputMethod` in `~/.config/kwinrc` and sets
//! `KWIN_IM_SHOW_ALWAYS=1` in `~/.config/environment.d/70-wlboard-kwin.conf` so the
//! Virtual Keyboard button works on the KDE Plasma Lockscreen even on desktops/VMs
//! without a physical touchscreen.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use tracing::warn;

use crate::process::{CommandTimeoutError, run_command_status_with_timeout};

const KBUILDSYCOCA_TIMEOUT: Duration = Duration::from_secs(5);
const DBUS_NOTIFY_TIMEOUT: Duration = Duration::from_secs(2);

const IM_DESKTOP_PATH: &str = "/usr/share/applications/io.github.olekkut.wlboard-im.desktop";
const PREVIOUS_IM_BACKUP_FILENAME: &str = "previous-kwin-input-method";
const ENV_CONF_FILENAME: &str = "70-wlboard-kwin.conf";
const SDDM_CONF_PATH: &str = "/etc/sddm.conf.d/70-wlboard.conf";
const INSTALLED_SDDM_SCRIPT_PATHS: &[&str] = &["/usr/share/wlboard/scripts/setup-sddm.sh"];

/// Detected KDE Plasma Lockscreen & SDDM integration status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KdeLockscreenStatus {
    pub kwin_im_configured: bool,
    pub kwin_show_always: bool,
    pub sddm_configured: bool,
}

impl KdeLockscreenStatus {
    #[must_use]
    pub fn summary(&self) -> String {
        match (
            self.kwin_im_configured,
            self.kwin_show_always,
            self.sddm_configured,
        ) {
            (true, true, true) => "Lockscreen + Mouse + SDDM Ready".to_owned(),
            (true, true, false) => "Lockscreen Ready (SDDM script optional)".to_owned(),
            (true, false, _) => {
                "Lockscreen Registered (Touch only — click Enable for Mouse)".to_owned()
            }
            (false, _, true) => "SDDM Ready (click Enable for KDE Lockscreen)".to_owned(),
            (false, _, false) => "Not enabled yet — click Enable KDE Lockscreen".to_owned(),
        }
    }
}

fn config_base_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

fn kwinrc_path() -> Option<PathBuf> {
    Some(config_base_dir()?.join("kwinrc"))
}

fn env_d_path() -> Option<PathBuf> {
    Some(
        config_base_dir()?
            .join("environment.d")
            .join(ENV_CONF_FILENAME),
    )
}

/// Inspect current KDE Plasma Lockscreen & SDDM configuration without modifying files.
#[must_use]
pub fn detect_kde_lockscreen_status() -> KdeLockscreenStatus {
    let kwin_im_configured = kwinrc_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .is_some_and(|txt| txt.contains("wlboard-im.desktop"));

    let kwin_show_always = std::env::var("KWIN_IM_SHOW_ALWAYS")
        .map(|v| v == "1")
        .unwrap_or(false)
        || env_d_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .is_some_and(|txt| txt.contains("KWIN_IM_SHOW_ALWAYS=1"))
        || fs::read_to_string("/etc/environment")
            .ok()
            .is_some_and(|txt| txt.contains("KWIN_IM_SHOW_ALWAYS=1"));

    let sddm_configured = Path::new(SDDM_CONF_PATH).exists();

    KdeLockscreenStatus {
        kwin_im_configured,
        kwin_show_always,
        sddm_configured,
    }
}

/// Enable `wlboard Virtual Keyboard` in `~/.config/kwinrc` and write
/// `~/.config/environment.d/70-wlboard-kwin.conf` (`KWIN_IM_SHOW_ALWAYS=1`) so
/// clicking the Lockscreen Virtual Keyboard button works with both touchscreens and mouse!
pub fn enable_kde_lockscreen_support() -> Result<String, String> {
    crate::dev::guard_system_integration()?;
    let kwinrc = kwinrc_path().ok_or_else(|| "Could not locate ~/.config directory".to_owned())?;
    let env_conf =
        env_d_path().ok_or_else(|| "Could not locate ~/.config/environment.d".to_owned())?;

    set_kwin_input_method_in_file(&kwinrc, IM_DESKTOP_PATH)
        .map_err(|e| format!("Failed updating {}: {e}", kwinrc.display()))?;

    if let Some(parent) = env_conf.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating {}: {e}", parent.display()))?;
    }
    fs::write(
        &env_conf,
        "# Managed by wlboard: allows KDE Plasma Lockscreen Virtual Keyboard with mouse/keyboard.\nKWIN_IM_SHOW_ALWAYS=1\n",
    )
    .map_err(|e| format!("Failed writing {}: {e}", env_conf.display()))?;

    // Best-effort KDE cache & KWin reconfigure off the UI thread with bounded timeouts.
    spawn_kde_kwin_reconfigure();

    Ok("Enabled! Log out & back in once for mouse Lockscreen support.".to_owned())
}

/// Safely disable KDE Plasma Lockscreen virtual keyboard integration for `wlboard`
/// without affecting any other KWin or Plasma settings.
pub fn disable_kde_lockscreen_support() -> Result<String, String> {
    crate::dev::guard_system_integration()?;
    if let Some(kwinrc) = kwinrc_path()
        && kwinrc.exists()
    {
        remove_kwin_input_method_in_file(&kwinrc)
            .map_err(|e| format!("Failed updating {}: {e}", kwinrc.display()))?;
    }
    if let Some(env_conf) = env_d_path()
        && env_conf.exists()
    {
        fs::remove_file(&env_conf)
            .map_err(|e| format!("Failed removing {}: {e}", env_conf.display()))?;
    }

    spawn_kde_kwin_reconfigure();

    Ok("Disabled KDE Lockscreen integration (system restored cleanly).".to_owned())
}

fn spawn_kde_kwin_reconfigure() {
    let _ = thread::Builder::new()
        .name("wlboard-kde-reload".to_owned())
        .spawn(|| {
            if let Err(CommandTimeoutError::TimedOut) =
                run_command_status_with_timeout("kbuildsycoca6", &[], KBUILDSYCOCA_TIMEOUT)
            {
                warn!(
                    "kbuildsycoca6 timed out after {:?} and was terminated",
                    KBUILDSYCOCA_TIMEOUT
                );
            }
            if let Err(CommandTimeoutError::TimedOut) = run_command_status_with_timeout(
                "dbus-send",
                &[
                    "--session",
                    "--type=method_call",
                    "--dest=org.kde.KWin",
                    "/KWin",
                    "org.kde.KWin.reconfigure",
                ],
                DBUS_NOTIFY_TIMEOUT,
            ) {
                warn!(
                    "dbus-send KWin.reconfigure timed out after {:?} and was terminated",
                    DBUS_NOTIFY_TIMEOUT
                );
            }
        });
}

/// Remove the `KWIN_IM_SHOW_ALWAYS=1` override file if the user wants touch-only IM activation.
pub fn disable_kde_lockscreen_mouse_override() -> Result<String, String> {
    crate::dev::guard_system_integration()?;
    let env_conf =
        env_d_path().ok_or_else(|| "Could not locate ~/.config/environment.d".to_owned())?;
    if env_conf.exists() {
        fs::remove_file(&env_conf)
            .map_err(|e| format!("Failed removing {}: {e}", env_conf.display()))?;
    }
    Ok("Removed KWIN_IM_SHOW_ALWAYS override (log out & back in to apply).".to_owned())
}

fn find_sddm_script_in<I, P>(candidates: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    candidates.into_iter().find_map(|candidate| {
        let path = candidate.as_ref();
        let has_parent_dir = path
            .components()
            .any(|component| matches!(component, std::path::Component::ParentDir));
        (path.is_absolute() && !has_parent_dir && path.is_file()).then(|| path.to_path_buf())
    })
}

fn find_sddm_script() -> Option<PathBuf> {
    // Only allow installed absolute paths because the script is executed as root via `pkexec`.
    find_sddm_script_in(INSTALLED_SDDM_SCRIPT_PATHS)
}

/// Enable `wlboard` on the SDDM Wayland login screen via standard GUI Polkit (`pkexec`) prompt.
pub fn enable_sddm_support_gui() -> Result<String, String> {
    crate::dev::guard_system_integration()?;
    let Some(script) = find_sddm_script() else {
        return Err("setup-sddm.sh not found (install the wlboard .deb package first)".to_owned());
    };
    let output = Command::new("pkexec")
        .arg(&script)
        .output()
        .map_err(|e| format!("Could not launch pkexec admin prompt: {e}"))?;
    if output.status.success() {
        Ok("SDDM Login Screen enabled! Reboot or log out to test.".to_owned())
    } else if output.status.code() == Some(126) || output.status.code() == Some(127) {
        Err("Admin authentication canceled.".to_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            "SDDM setup script returned an error.".to_owned()
        } else {
            format!("SDDM setup failed: {stderr}")
        })
    }
}

/// Safely disable `wlboard` on the SDDM Wayland login screen via GUI Polkit (`pkexec`) prompt.
pub fn disable_sddm_support_gui() -> Result<String, String> {
    crate::dev::guard_system_integration()?;
    let Some(script) = find_sddm_script() else {
        return Err("setup-sddm.sh not found.".to_owned());
    };
    let output = Command::new("pkexec")
        .arg(&script)
        .arg("--remove")
        .output()
        .map_err(|e| format!("Could not launch pkexec admin prompt: {e}"))?;
    if output.status.success() {
        Ok("SDDM Login Screen config removed cleanly.".to_owned())
    } else if output.status.code() == Some(126) || output.status.code() == Some(127) {
        Err("Admin authentication canceled.".to_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            "Failed removing SDDM config.".to_owned()
        } else {
            format!("SDDM removal failed: {stderr}")
        })
    }
}

/// Returns `true` when running inside the SDDM login greeter OR when the desktop
/// lockscreen (`org.freedesktop.ScreenSaver`) is currently active.
///
/// Used by `wlboard --input-method` so it NEVER duplicates over the floating
/// desktop overlay while the user is working on an unlocked desktop.
#[must_use]
pub fn is_lockscreen_or_greeter_active() -> bool {
    if crate::dev::dev_overrides().force_input_method {
        return true;
    }
    if std::env::var("XDG_SESSION_CLASS")
        .map(|v| v.eq_ignore_ascii_case("greeter"))
        .unwrap_or(false)
    {
        return true;
    }
    if std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .map(|u| u == "sddm" || u == "gdm" || u == "greeter")
        .unwrap_or(false)
    {
        return true;
    }
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return true;
    }

    futures_lite::future::block_on(async {
        let Ok(conn) = zbus::Connection::session().await else {
            return true;
        };
        let Ok(proxy) = zbus::Proxy::new(
            &conn,
            "org.freedesktop.ScreenSaver",
            "/ScreenSaver",
            "org.freedesktop.ScreenSaver",
        )
        .await
        else {
            return true;
        };
        proxy
            .call::<_, _, bool>("GetActive", &())
            .await
            .unwrap_or(true)
    })
}

/// Open a local directory in the user's default file manager (Dolphin, Nautilus, etc.) via `xdg-open`.
pub fn open_directory_in_file_manager(dir: &Path) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Failed creating {}: {e}", dir.display()))?;
    Command::new("xdg-open")
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not launch file manager (xdg-open): {e}"))?;
    Ok(format!("Opened {}", dir.display()))
}

fn backup_path_for_kwinrc(kwinrc_path: &Path) -> PathBuf {
    let base = match kwinrc_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    base.join("wlboard").join(PREVIOUS_IM_BACKUP_FILENAME)
}

fn is_input_method_key(trimmed_line: &str) -> bool {
    let Some((key, _)) = trimmed_line.split_once('=') else {
        return false;
    };
    let key = key.trim();
    key == "InputMethod" || (key.starts_with("InputMethod[") && key.ends_with(']'))
}

fn is_wlboard_input_method_line(trimmed_line: &str) -> bool {
    is_input_method_key(trimmed_line)
        && trimmed_line
            .split_once('=')
            .is_some_and(|(_, val)| val.contains("wlboard-im.desktop"))
}

fn non_wlboard_input_method_line(trimmed_line: &str) -> Option<&str> {
    let (_, val) = trimmed_line.split_once('=')?;
    if !is_input_method_key(trimmed_line) {
        return None;
    }
    let val = val.trim();
    if val.is_empty() || val.contains("wlboard-im.desktop") {
        return None;
    }
    Some(trimmed_line)
}

/// Pure INI transformation updating `[Wayland]` inside `kwinrc` to use `desktop_path` and
/// `VirtualKeyboardEnabled=true` while preserving all other sections and keys.
///
/// Returns `(updated_content, existing_input_method_line)` where `existing_input_method_line`
/// is the trimmed `InputMethod*=` line previously present in `[Wayland]`, if any.
#[must_use]
pub fn apply_kwin_input_method(content: &str, desktop_path: &str) -> (String, Option<String>) {
    let mut lines: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
    let mut in_wayland = false;
    let mut found_section = false;
    let mut found_im = false;
    let mut found_vk_enabled = false;
    let mut existing_im_line: Option<String> = None;
    let mut section_start_idx = 0;
    let mut section_end_idx = lines.len();

    for (idx, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_wayland {
                section_end_idx = idx;
                in_wayland = false;
            }
            if trimmed == "[Wayland]" {
                in_wayland = true;
                found_section = true;
                section_start_idx = idx;
            }
            continue;
        }
        if !in_wayland || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if is_input_method_key(trimmed) {
            if existing_im_line.is_none() {
                existing_im_line = Some(trimmed.to_owned());
            }
            *line = format!("InputMethod[$e]={desktop_path}");
            found_im = true;
        } else if trimmed.starts_with("VirtualKeyboardEnabled=") {
            *line = "VirtualKeyboardEnabled=true".to_owned();
            found_vk_enabled = true;
        }
    }

    if !found_section {
        if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
            lines.push(String::new());
        }
        lines.push("[Wayland]".to_owned());
        lines.push(format!("InputMethod[$e]={desktop_path}"));
        lines.push("VirtualKeyboardEnabled=true".to_owned());
    } else {
        while section_end_idx > section_start_idx + 1
            && lines[section_end_idx - 1].trim().is_empty()
        {
            section_end_idx -= 1;
        }
        let mut insert_pos = section_end_idx;
        if !found_im {
            lines.insert(insert_pos, format!("InputMethod[$e]={desktop_path}"));
            insert_pos += 1;
        }
        if !found_vk_enabled {
            lines.insert(insert_pos, "VirtualKeyboardEnabled=true".to_owned());
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    (out, existing_im_line)
}

/// Pure INI transformation removing `wlboard-im.desktop` from `[Wayland]` inside `kwinrc`
/// and restoring any saved non-wlboard `previous_input_method` line in its place.
#[must_use]
pub fn restore_kwin_input_method(content: &str, previous_input_method: Option<&str>) -> String {
    let restore_line =
        previous_input_method.and_then(|raw| non_wlboard_input_method_line(raw.trim()));
    let mut out_lines = Vec::new();
    let mut in_wayland = false;
    let mut restored_once = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_wayland = trimmed == "[Wayland]";
            out_lines.push(line.to_owned());
            continue;
        }
        if in_wayland {
            if is_wlboard_input_method_line(trimmed) {
                if !restored_once && let Some(prev) = restore_line {
                    out_lines.push(prev.to_owned());
                    restored_once = true;
                }
                continue;
            }
            if trimmed == "VirtualKeyboardEnabled=true" {
                continue;
            }
        }
        out_lines.push(line.to_owned());
    }

    let mut out = out_lines.join("\n");
    out.push('\n');
    out
}

/// Safely update `[Wayland]` inside `kwinrc`, setting `InputMethod[$e]` and
/// `VirtualKeyboardEnabled=true` while preserving all other sections and keys.
///
/// Saves any prior non-wlboard `InputMethod` entry in a companion backup file so disabling
/// restores it cleanly. Re-enabling while `wlboard` is already active preserves that backup.
pub fn set_kwin_input_method_in_file(path: &Path, desktop_path: &str) -> std::io::Result<()> {
    let backup = backup_path_for_kwinrc(path);
    set_kwin_input_method_with_backup(path, &backup, desktop_path)
}

fn set_kwin_input_method_with_backup(
    path: &Path,
    backup_path: &Path,
    desktop_path: &str,
) -> std::io::Result<()> {
    let content = if path.exists() {
        fs::read_to_string(path)?
    } else {
        String::new()
    };

    let (out, existing_im) = apply_kwin_input_method(&content, desktop_path);

    match existing_im.as_deref() {
        Some(line) if is_wlboard_input_method_line(line) => {
            // Already enabled with wlboard: keep any saved previous InputMethod intact.
        }
        Some(line) => {
            if let Some(prev) = non_wlboard_input_method_line(line) {
                let mut payload = prev.to_owned();
                payload.push('\n');
                wlboard_core::atomic_write(backup_path, payload.as_bytes())?;
            } else {
                let _ = fs::remove_file(backup_path);
            }
        }
        None => {
            let _ = fs::remove_file(backup_path);
        }
    }

    wlboard_core::atomic_write(path, out.as_bytes())
}

/// Safely remove `wlboard-im.desktop` from `[Wayland]` inside `kwinrc` while restoring any
/// previously saved non-wlboard `InputMethod` and preserving every other KWin section and setting.
pub fn remove_kwin_input_method_in_file(path: &Path) -> std::io::Result<()> {
    let backup = backup_path_for_kwinrc(path);
    remove_kwin_input_method_with_backup(path, &backup)
}

fn remove_kwin_input_method_with_backup(path: &Path, backup_path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        let _ = fs::remove_file(backup_path);
        return Ok(());
    }
    let content = fs::read_to_string(path)?;
    let previous = fs::read_to_string(backup_path).ok();
    let out = restore_kwin_input_method(&content, previous.as_deref());
    wlboard_core::atomic_write(path, out.as_bytes())?;
    let _ = fs::remove_file(backup_path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    static CWD_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct CwdRestore {
        original: PathBuf,
        temp_dir: PathBuf,
    }

    impl Drop for CwdRestore {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.original);
            let _ = fs::remove_dir_all(&self.temp_dir);
        }
    }

    #[test]
    fn find_sddm_script_never_returns_cwd_relative_fallback() {
        let _cwd_guard = CWD_TEST_LOCK.lock().expect("lock cwd");
        let original_cwd = std::env::current_dir().expect("read cwd");
        let dir = std::env::temp_dir().join(format!(
            "wlboard_sddm_cwd_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let rel_script = Path::new("packaging/deb/setup-sddm.sh");
        let full_script = dir.join(rel_script);
        fs::create_dir_all(full_script.parent().expect("script parent")).expect("mkdir");
        fs::write(&full_script, "#!/bin/sh\nexit 0\n").expect("write fake script");

        let _restore = CwdRestore {
            original: original_cwd,
            temp_dir: dir.clone(),
        };

        std::env::set_current_dir(&dir).expect("chdir to temp dir");
        assert!(rel_script.is_file(), "test fixture should exist in CWD");

        let found = find_sddm_script();
        assert!(
            found.as_deref().is_none_or(Path::is_absolute),
            "find_sddm_script must never return a relative path, got: {found:?}"
        );
        assert_ne!(found.as_deref(), Some(rel_script));
        if !INSTALLED_SDDM_SCRIPT_PATHS
            .iter()
            .any(|p| Path::new(p).is_file())
        {
            assert_eq!(found, None);
        }
    }

    #[test]
    fn find_sddm_script_in_only_accepts_absolute_regular_files() {
        let _cwd_guard = CWD_TEST_LOCK.lock().expect("lock cwd");
        let original_cwd = std::env::current_dir().expect("read cwd");
        let dir = std::env::temp_dir().join(format!(
            "wlboard_sddm_candidates_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let rel_script = Path::new("packaging/deb/setup-sddm.sh");
        let full_rel_script = dir.join(rel_script);
        let abs_script = dir.join("installed/setup-sddm.sh");
        fs::create_dir_all(full_rel_script.parent().expect("rel parent")).expect("mkdir rel");
        fs::create_dir_all(abs_script.parent().expect("abs parent")).expect("mkdir abs");
        fs::write(&full_rel_script, "#!/bin/sh\nexit 0\n").expect("write rel script");
        fs::write(&abs_script, "#!/bin/sh\nexit 0\n").expect("write abs script");

        let _restore = CwdRestore {
            original: original_cwd,
            temp_dir: dir.clone(),
        };

        std::env::set_current_dir(&dir).expect("chdir to temp dir");
        assert!(rel_script.is_file(), "relative fixture should exist in CWD");

        let dot_rel = Path::new("./packaging/deb/setup-sddm.sh");
        let traversal = dir.join("installed/../packaging/deb/setup-sddm.sh");

        assert_eq!(find_sddm_script_in([rel_script, dot_rel]), None);
        assert_eq!(
            find_sddm_script_in([dir.as_path(), traversal.as_path()]),
            None
        );
        assert_eq!(
            find_sddm_script_in([rel_script, dir.as_path(), abs_script.as_path()]),
            Some(abs_script)
        );
    }

    #[test]
    fn updates_and_removes_kwinrc_wayland_section_without_clobbering_other_settings() {
        let dir = std::env::temp_dir().join(format!("wlboard_kwinrc_test_{}", std::process::id()));
        let path = dir.join("kwinrc");
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(
            &path,
            "[Compositing]\nLatencyPolicy=Low\n\n[Wayland]\nEnablePrimarySelection=true\nInputMethod[$e]=/usr/share/applications/org.kde.plasma.keyboard.desktop\n\n[Windows]\nFocusPolicy=ClickToFocus\n",
        )
        .expect("write kwinrc");

        set_kwin_input_method_in_file(&path, IM_DESKTOP_PATH).expect("update kwinrc");
        let updated = fs::read_to_string(&path).expect("read updated");

        assert!(updated.contains("LatencyPolicy=Low"));
        assert!(updated.contains("EnablePrimarySelection=true"));
        assert!(updated.contains(&format!("InputMethod[$e]={IM_DESKTOP_PATH}")));
        assert!(updated.contains("VirtualKeyboardEnabled=true"));
        assert!(updated.contains("FocusPolicy=ClickToFocus"));
        assert!(!updated.contains("plasma.keyboard.desktop"));

        remove_kwin_input_method_in_file(&path).expect("remove from kwinrc");
        let cleaned = fs::read_to_string(&path).expect("read cleaned");
        assert!(cleaned.contains("LatencyPolicy=Low"));
        assert!(cleaned.contains("EnablePrimarySelection=true"));
        assert!(cleaned.contains("FocusPolicy=ClickToFocus"));
        assert!(!cleaned.contains("wlboard-im.desktop"));
        assert!(!cleaned.contains("VirtualKeyboardEnabled=true"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kwinrc_saves_and_restores_previous_input_method_without_clobbering_on_reenable() {
        let dir = std::env::temp_dir().join(format!(
            "wlboard_kwinrc_restore_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("kwinrc");
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(
            &path,
            "[Compositing]\nLatencyPolicy=Low\n\n[Wayland]\nEnablePrimarySelection=true\nInputMethod=/usr/share/applications/org.kde.maliit.desktop\n",
        )
        .expect("write initial kwinrc");

        set_kwin_input_method_in_file(&path, IM_DESKTOP_PATH).expect("first enable");
        let after_first = fs::read_to_string(&path).expect("read after first enable");
        assert!(after_first.contains(&format!("InputMethod[$e]={IM_DESKTOP_PATH}")));
        assert!(!after_first.contains("org.kde.maliit.desktop"));

        // Re-enabling while wlboard is already active must NOT clobber the saved maliit backup.
        set_kwin_input_method_in_file(&path, IM_DESKTOP_PATH).expect("second enable");
        let after_second = fs::read_to_string(&path).expect("read after second enable");
        assert!(after_second.contains(&format!("InputMethod[$e]={IM_DESKTOP_PATH}")));

        // Disabling must restore the original InputMethod line verbatim.
        remove_kwin_input_method_in_file(&path).expect("disable");
        let restored = fs::read_to_string(&path).expect("read restored");
        assert!(
            restored.contains("InputMethod=/usr/share/applications/org.kde.maliit.desktop"),
            "expected previous maliit InputMethod to be restored, got:\n{restored}"
        );
        assert!(!restored.contains("wlboard-im.desktop"));
        assert!(!restored.contains("VirtualKeyboardEnabled=true"));
        assert!(restored.contains("LatencyPolicy=Low"));
        assert!(restored.contains("EnablePrimarySelection=true"));
        assert!(
            !backup_path_for_kwinrc(&path).exists(),
            "backup file must be cleaned up after restoring"
        );

        // A second disable must leave the restored non-wlboard InputMethod untouched.
        remove_kwin_input_method_in_file(&path).expect("second disable");
        let after_second_disable = fs::read_to_string(&path).expect("read after second disable");
        assert!(
            after_second_disable
                .contains("InputMethod=/usr/share/applications/org.kde.maliit.desktop")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kwinrc_removes_input_method_cleanly_when_no_prior_input_method_existed() {
        let dir = std::env::temp_dir().join(format!(
            "wlboard_kwinrc_no_prior_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("kwinrc");
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(&path, "[Wayland]\nEnablePrimarySelection=true\n").expect("write initial");

        set_kwin_input_method_in_file(&path, IM_DESKTOP_PATH).expect("enable");
        let enabled = fs::read_to_string(&path).expect("read enabled");
        assert!(enabled.contains(&format!("InputMethod[$e]={IM_DESKTOP_PATH}")));

        remove_kwin_input_method_in_file(&path).expect("disable");
        let disabled = fs::read_to_string(&path).expect("read disabled");
        assert!(!disabled.contains("InputMethod"));
        assert!(!disabled.contains("VirtualKeyboardEnabled=true"));
        assert!(disabled.contains("EnablePrimarySelection=true"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sddm_and_im_scripts_have_no_hardcoded_usr_paths() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let scripts = [
            "packaging/deb/setup-sddm.sh",
            "packaging/deb/wlboard-sddm-kwin",
            "packaging/deb/wlboard-im",
        ];
        let forbidden = ["/usr/bin/wlboard", "/usr/share/wlboard", "/usr/lib/wlboard"];

        for rel in scripts {
            let path = workspace_root.join(rel);
            let content = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()));
            for needle in forbidden {
                assert!(
                    !content.contains(needle),
                    "{rel} must derive prefix dynamically instead of hard-coding `{needle}`"
                );
            }
        }
    }

    #[test]
    fn tarball_install_and_sddm_scripts_work_under_non_usr_prefixes() {
        use std::os::unix::fs::PermissionsExt;

        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let root = std::env::temp_dir().join(format!(
            "wlboard_prefix_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let _cleanup = TempDirGuard(root.clone());

        let tarball_dir = root.join("tarball");
        fs::create_dir_all(&tarball_dir).expect("mkdir tarball");

        // Stage a mock tarball matching packaging/build-packages.sh::build_tarball().
        let mock_wlboard = tarball_dir.join("wlboard");
        fs::write(&mock_wlboard, "#!/bin/sh\necho \"WLBOARD:$0:$*\"\n")
            .expect("write mock wlboard");
        fs::set_permissions(&mock_wlboard, fs::Permissions::from_mode(0o755)).expect("chmod mock");

        let copies = [
            ("packaging/deb/wlboard-im", "wlboard-im"),
            (
                "packaging/deb/io.github.olekkut.wlboard.desktop",
                "io.github.olekkut.wlboard.desktop",
            ),
            (
                "packaging/deb/io.github.olekkut.wlboard-im.desktop",
                "io.github.olekkut.wlboard-im.desktop",
            ),
            (
                "assets/io.github.olekkut.wlboard.svg",
                "io.github.olekkut.wlboard.svg",
            ),
            (
                "packaging/deb/70-wlboard-uinput.rules",
                "70-wlboard-uinput.rules",
            ),
            (
                "packaging/common/wlboard-uinput.conf",
                "wlboard-uinput.conf",
            ),
            ("packaging/deb/setup-uinput.sh", "setup-uinput.sh"),
            ("packaging/deb/setup-sddm.sh", "setup-sddm.sh"),
            ("packaging/deb/wlboard-sddm-kwin", "wlboard-sddm-kwin"),
            ("LICENSE", "LICENSE"),
            ("packaging/tarball/install.sh", "install.sh"),
            ("packaging/tarball/uninstall.sh", "uninstall.sh"),
        ];
        for (src, dst) in copies {
            fs::copy(workspace_root.join(src), tarball_dir.join(dst))
                .unwrap_or_else(|e| panic!("copy {src} -> {dst}: {e}"));
        }

        let fake_bin = root.join("fake-bin");
        fs::create_dir_all(&fake_bin).expect("mkdir fake-bin");
        let fake_sudo = fake_bin.join("sudo");
        fs::write(
            &fake_sudo,
            "#!/bin/sh\necho 'ERROR: test must not invoke sudo' >&2\nexit 99\n",
        )
        .expect("write fake sudo");
        fs::set_permissions(&fake_sudo, fs::Permissions::from_mode(0o755))
            .expect("chmod fake sudo");
        let orig_path = std::env::var("PATH").unwrap_or_default();
        let test_path = format!("{}:{orig_path}", fake_bin.display());

        // Sub-case A: install to /usr/local under a staging DESTDIR.
        let stage_root = root.join("stage");
        let install_usr_local = Command::new("sh")
            .arg(tarball_dir.join("install.sh"))
            .arg("--prefix=/usr/local")
            .arg(format!("--destdir={}", stage_root.display()))
            .output()
            .expect("run install.sh /usr/local");
        assert!(
            install_usr_local.status.success(),
            "install.sh for /usr/local failed: {}",
            String::from_utf8_lossy(&install_usr_local.stderr)
        );

        let desktop = fs::read_to_string(
            stage_root.join("usr/local/share/applications/io.github.olekkut.wlboard.desktop"),
        )
        .expect("read installed desktop");
        assert!(desktop.contains("Exec=/usr/local/bin/wlboard --toggle"));
        assert!(!desktop.contains("/usr/bin/wlboard"));

        let im_desktop = fs::read_to_string(
            stage_root.join("usr/local/share/applications/io.github.olekkut.wlboard-im.desktop"),
        )
        .expect("read installed im desktop");
        assert!(im_desktop.contains("Exec=/usr/local/bin/wlboard-im"));
        assert!(!im_desktop.contains("/usr/bin/wlboard-im"));

        let staged_setup = stage_root.join("usr/local/share/wlboard/scripts/setup-sddm.sh");
        let out = Command::new("bash")
            .arg(&staged_setup)
            .env("DESTDIR", &stage_root)
            .env("PATH", &test_path)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run staged setup-sddm.sh");
        assert!(
            out.status.success(),
            "setup-sddm.sh failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let conf_path = stage_root.join("etc/sddm.conf.d/70-wlboard.conf");
        let conf = fs::read_to_string(&conf_path).expect("read staged 70-wlboard.conf");
        assert!(
            conf.contains("CompositorCommand=/usr/local/share/wlboard/scripts/wlboard-sddm-kwin"),
            "expected /usr/local CompositorCommand, got:\n{conf}"
        );
        assert!(
            !conf.contains("/usr/share/wlboard"),
            "staged /usr/local config must not reference /usr/share/wlboard:\n{conf}"
        );

        let rm_out = Command::new("bash")
            .arg(&staged_setup)
            .arg("--remove")
            .env("DESTDIR", &stage_root)
            .env("PATH", &test_path)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run staged setup-sddm.sh --remove");
        assert!(rm_out.status.success(), "setup-sddm.sh --remove failed");
        assert!(!conf_path.exists(), "70-wlboard.conf should be removed");

        // Sub-case B: install to an arbitrary custom prefix and execute wlboard-im & wlboard-sddm-kwin.
        let custom_prefix = root.join("custom-prefix");
        let install_custom = Command::new("sh")
            .arg(tarball_dir.join("install.sh"))
            .arg(format!("--prefix={}", custom_prefix.display()))
            .output()
            .expect("run install.sh custom prefix");
        assert!(
            install_custom.status.success(),
            "install.sh for custom prefix failed: {}",
            String::from_utf8_lossy(&install_custom.stderr)
        );

        let im_out = Command::new(custom_prefix.join("bin/wlboard-im"))
            .arg("--probe")
            .output()
            .expect("run installed wlboard-im");
        assert!(im_out.status.success(), "wlboard-im failed");
        let expected_im = format!(
            "WLBOARD:{}:--input-method --probe",
            custom_prefix.join("bin/wlboard").display()
        );
        assert_eq!(String::from_utf8_lossy(&im_out.stdout).trim(), expected_im);

        let fake_kwin = fake_bin.join("kwin_wayland");
        fs::write(&fake_kwin, "#!/bin/sh\necho \"KWIN:$*\"\n").expect("write mock kwin_wayland");
        fs::set_permissions(&fake_kwin, fs::Permissions::from_mode(0o755)).expect("chmod kwin");
        let kwin_out = Command::new(custom_prefix.join("share/wlboard/scripts/wlboard-sddm-kwin"))
            .arg("--extra")
            .env("PATH", &test_path)
            .output()
            .expect("run installed wlboard-sddm-kwin");
        assert!(
            kwin_out.status.success(),
            "wlboard-sddm-kwin failed: {}",
            String::from_utf8_lossy(&kwin_out.stderr)
        );
        let kwin_stdout = String::from_utf8_lossy(&kwin_out.stdout);
        let expected_im_arg = format!(
            "--inputmethod {}",
            custom_prefix.join("bin/wlboard-im").display()
        );
        assert!(
            kwin_stdout.contains(&expected_im_arg),
            "wlboard-sddm-kwin must pass custom-prefix wlboard-im, got: {kwin_stdout}"
        );
        assert!(!kwin_stdout.contains("/usr/bin/wlboard-im"));

        let etc_root = root.join("etc-root");
        let custom_setup = custom_prefix.join("share/wlboard/scripts/setup-sddm.sh");
        let custom_out = Command::new("bash")
            .arg(&custom_setup)
            .env("DESTDIR", &etc_root)
            .env("PATH", &test_path)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run custom-prefix setup-sddm.sh");
        assert!(custom_out.status.success());
        let custom_conf_path = etc_root.join("etc/sddm.conf.d/70-wlboard.conf");
        let custom_conf = fs::read_to_string(&custom_conf_path).expect("read custom conf");
        assert!(custom_conf.contains(&format!(
            "CompositorCommand={}",
            custom_prefix
                .join("share/wlboard/scripts/wlboard-sddm-kwin")
                .display()
        )));
        let custom_rm = Command::new("bash")
            .arg(&custom_setup)
            .arg("--remove")
            .env("DESTDIR", &etc_root)
            .env("PATH", &test_path)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("run custom-prefix setup-sddm.sh --remove");
        assert!(custom_rm.status.success());
        assert!(!custom_conf_path.exists());

        let uninst = Command::new("sh")
            .arg(tarball_dir.join("uninstall.sh"))
            .arg(format!("--prefix={}", custom_prefix.display()))
            .output()
            .expect("run uninstall.sh");
        assert!(
            uninst.status.success(),
            "uninstall.sh failed: {}",
            String::from_utf8_lossy(&uninst.stderr)
        );
        assert!(!custom_prefix.join("bin/wlboard").exists());
        assert!(
            !custom_prefix
                .join("share/wlboard/scripts/setup-sddm.sh")
                .exists()
        );
    }
}
