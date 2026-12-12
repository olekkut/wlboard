//! Two-way KDE Plasma keyboard layout synchronization over D-Bus (`org.kde.keyboard /Layouts`)
//! with automatic registration of missing XKB layouts in `~/.config/kxkbrc`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_lite::StreamExt;
use tracing::{debug, info, warn};
use wlboard_core::LayoutRegistry;
use zbus::{Connection, proxy};

/// D-Bus proxy for KDE Plasma's `org.kde.keyboard` layout daemon.
#[proxy(
    interface = "org.kde.KeyboardLayouts",
    default_service = "org.kde.keyboard",
    default_path = "/Layouts"
)]
pub trait PlasmaKeyboardLayouts {
    #[zbus(name = "getLayout")]
    fn get_layout(&self) -> zbus::Result<u32>;

    #[zbus(name = "getLayoutsList")]
    fn get_layouts_list(&self) -> zbus::Result<Vec<(String, String, String)>>;

    #[zbus(name = "setLayout")]
    fn set_layout(&self, index: u32) -> zbus::Result<bool>;

    #[zbus(signal, name = "layoutChanged")]
    fn layout_changed(&self, index: u32) -> zbus::Result<()>;

    #[zbus(signal, name = "layoutListChanged")]
    fn layout_list_changed(&self) -> zbus::Result<()>;
}

/// D-Bus proxy for KWin reconfigure (reloads `~/.config/kxkbrc` immediately after adding a layout).
#[proxy(
    interface = "org.kde.KWin",
    default_service = "org.kde.KWin",
    default_path = "/KWin"
)]
trait KWinReconfigure {
    fn reconfigure(&self) -> zbus::Result<()>;
}

/// Snapshot of system keyboard layouts exposed by KDE Plasma.
#[derive(Debug, Clone, Default)]
pub struct PlasmaLayoutSync {
    layouts: Vec<String>,
    connected: bool,
}

impl PlasmaLayoutSync {
    /// Attempt to connect to KDE Plasma's `org.kde.keyboard` service and query the current layout.
    pub async fn connect(conn: &Connection, registry: &LayoutRegistry) -> (Self, Option<String>) {
        let Ok(proxy) = PlasmaKeyboardLayoutsProxy::new(conn).await else {
            return (Self::default(), None);
        };

        let Ok(list) = proxy.get_layouts_list().await else {
            debug!("org.kde.keyboard not active on this session (non-Plasma compositor)");
            return (Self::default(), None);
        };

        let normalized: Vec<String> = list
            .iter()
            .map(|(short, _, _)| {
                registry
                    .normalize_code(short)
                    .unwrap_or_else(|| short.to_lowercase())
            })
            .collect();

        let current_code = proxy
            .get_layout()
            .await
            .ok()
            .and_then(|idx| normalized.get(idx as usize).cloned())
            .and_then(|code| registry.normalize_code(&code));

        info!(
            "KDE Plasma layout sync connected ({} system layouts, active={:?})",
            normalized.len(),
            current_code
        );

        (
            Self {
                layouts: normalized,
                connected: true,
            },
            current_code,
        )
    }

    #[must_use]
    pub const fn is_connected(&self) -> bool {
        self.connected
    }

    #[must_use]
    pub fn status_text(&self) -> String {
        if self.connected {
            format!(
                "KDE Plasma D-Bus Connected ({} layouts)",
                self.layouts.len()
            )
        } else {
            "Local / Virtual Keyboard Layout Switching".to_owned()
        }
    }

    /// Push a layout change from `wlboard` back to KDE Plasma (`setLayout`), optionally adding
    /// the missing XKB layout into `~/.config/kxkbrc` and reconfiguring KWin so typing works immediately!
    pub async fn set_system_layout(
        &mut self,
        conn: &Connection,
        registry: &LayoutRegistry,
        code: &str,
        auto_register_missing: bool,
    ) -> bool {
        if !self.connected {
            return false;
        }
        let Some(target) = registry.normalize_code(code) else {
            return false;
        };
        let Ok(proxy) = PlasmaKeyboardLayoutsProxy::new(conn).await else {
            return false;
        };

        self.refresh_list(&proxy, registry).await;

        if let Some(idx) = self.layouts.iter().position(|c| c == &target) {
            return match proxy.set_layout(idx as u32).await {
                Ok(ok) => ok,
                Err(err) => {
                    warn!("Plasma setLayout({idx}) failed: {err}");
                    false
                }
            };
        }

        // Layout not yet added in KDE System Settings: auto-register it cleanly when enabled!
        if !auto_register_missing {
            debug!("Layout '{target}' not present in KDE system layouts (auto-register disabled)");
            return false;
        }

        let xkb_name = registry.get(&target).xkb_name.as_str();
        if let Some(kxkbrc) = default_kxkbrc_path() {
            let existing_xkb: Vec<&str> = self
                .layouts
                .iter()
                .map(|c| registry.get(c).xkb_name.as_str())
                .collect();
            match ensure_layout_in_kxkbrc_with_fallback(&kxkbrc, xkb_name, &existing_xkb) {
                Ok(true) => {
                    info!(
                        "Auto-added XKB layout '{xkb_name}' to {} — reloading KDE Keyboard",
                        kxkbrc.display()
                    );
                    reload_kde_keyboard_config(conn).await;
                    // Give KWin a brief moment to reload the updated layout table before selecting it.
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    self.refresh_list(&proxy, registry).await;
                    if let Some(idx) = self.layouts.iter().position(|c| c == &target) {
                        return proxy.set_layout(idx as u32).await.unwrap_or(false);
                    }
                }
                Ok(false) => {}
                Err(err) => warn!("Failed updating kxkbrc for '{xkb_name}': {err}"),
            }
        }
        false
    }

    async fn refresh_list(
        &mut self,
        proxy: &PlasmaKeyboardLayoutsProxy<'_>,
        registry: &LayoutRegistry,
    ) {
        if let Ok(list) = proxy.get_layouts_list().await {
            self.layouts = list
                .iter()
                .map(|(short, _, _)| {
                    registry
                        .normalize_code(short)
                        .unwrap_or_else(|| short.to_lowercase())
                })
                .collect();
        }
    }

    /// Resolve a `layoutChanged(index)` signal into a normalized `wlboard` layout code.
    pub async fn resolve_index(
        &mut self,
        conn: &Connection,
        registry: &LayoutRegistry,
        index: u32,
    ) -> Option<String> {
        if let Some(code) = self.layouts.get(index as usize)
            && let Some(norm) = registry.normalize_code(code)
        {
            return Some(norm);
        }
        if let Ok(proxy) = PlasmaKeyboardLayoutsProxy::new(conn).await {
            self.refresh_list(&proxy, registry).await;
            return self
                .layouts
                .get(index as usize)
                .and_then(|c| registry.normalize_code(c));
        }
        None
    }
}

fn default_kxkbrc_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("kxkbrc"))
}

/// Pure INI transformation adding `xkb_code` to `[Layout] LayoutList=` in `kxkbrc`
/// while preserving existing layouts, aligning `VariantList`/`DisplayNames` when present,
/// and preserving every unrelated section, key, and comment.
///
/// When `LayoutList` is missing or empty, seeds from `fallback_layouts` (defaulting to `"us"`)
/// before appending `xkb_code` so auto-registering a layout never collapses to a single layout.
#[must_use]
pub fn update_kxkbrc_content(
    content: &str,
    xkb_code: &str,
    fallback_layouts: &[&str],
) -> (String, bool) {
    let xkb_code = xkb_code.trim();
    if xkb_code.is_empty() {
        return (content.to_owned(), false);
    }

    let mut lines: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
    let mut in_layout = false;
    let mut found_section = false;
    let mut layout_list_idx: Option<usize> = None;
    let mut variant_list_idx: Option<usize> = None;
    let mut display_names_idx: Option<usize> = None;
    let mut use_idx: Option<usize> = None;
    let mut section_start_idx = 0;
    let mut section_end_idx = lines.len();

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_layout {
                section_end_idx = idx;
                in_layout = false;
            }
            if trimmed == "[Layout]" {
                in_layout = true;
                found_section = true;
                section_start_idx = idx;
            }
            continue;
        }
        if !in_layout || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if trimmed.starts_with("LayoutList=") && layout_list_idx.is_none() {
            layout_list_idx = Some(idx);
        } else if trimmed.starts_with("VariantList=") && variant_list_idx.is_none() {
            variant_list_idx = Some(idx);
        } else if trimmed.starts_with("DisplayNames=") && display_names_idx.is_none() {
            display_names_idx = Some(idx);
        } else if trimmed.starts_with("Use=") && use_idx.is_none() {
            use_idx = Some(idx);
        }
    }

    let mut items: Vec<String> = layout_list_idx
        .and_then(|idx| lines[idx].trim().strip_prefix("LayoutList="))
        .map(|rest| {
            rest.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut list_changed = false;
    if items.is_empty() {
        let seeds: &[&str] = if fallback_layouts.is_empty() {
            &["us"]
        } else {
            fallback_layouts
        };
        for &seed in seeds {
            let seed = seed.trim();
            if !seed.is_empty() && !items.iter().any(|item| item.eq_ignore_ascii_case(seed)) {
                items.push(seed.to_owned());
            }
        }
        list_changed = true;
    }

    if !items.iter().any(|item| item.eq_ignore_ascii_case(xkb_code)) {
        items.push(xkb_code.to_owned());
        list_changed = true;
    }

    let mut changed = false;
    let target_len = items.len();

    if !found_section {
        if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
            lines.push(String::new());
        }
        lines.push("[Layout]".to_owned());
        lines.push(format!("LayoutList={}", items.join(",")));
        lines.push("Use=true".to_owned());
        changed = true;
    } else {
        while section_end_idx > section_start_idx + 1
            && lines[section_end_idx - 1].trim().is_empty()
        {
            section_end_idx -= 1;
        }

        if let Some(idx) = layout_list_idx {
            if list_changed {
                lines[idx] = format!("LayoutList={}", items.join(","));
                changed = true;
            }
        } else {
            lines.insert(section_end_idx, format!("LayoutList={}", items.join(",")));
            section_end_idx += 1;
            changed = true;
        }

        if let Some(idx) = use_idx {
            if lines[idx].trim() != "Use=true" {
                lines[idx] = "Use=true".to_owned();
                changed = true;
            }
        } else {
            lines.insert(section_end_idx, "Use=true".to_owned());
            changed = true;
        }

        for (prefix, maybe_idx) in [
            ("VariantList=", variant_list_idx),
            ("DisplayNames=", display_names_idx),
        ] {
            if let Some(idx) = maybe_idx
                && let Some(rest) = lines[idx].trim().strip_prefix(prefix)
                && let Some(padded) = pad_csv_slots(rest, target_len)
            {
                lines[idx] = format!("{prefix}{padded}");
                changed = true;
            }
        }
    }

    if !changed {
        return (content.to_owned(), false);
    }

    let mut out = lines.join("\n");
    out.push('\n');
    (out, true)
}

fn pad_csv_slots(rest: &str, target_len: usize) -> Option<String> {
    if target_len == 0 {
        return None;
    }
    let mut slots: Vec<&str> = rest.split(',').collect();
    if slots.len() >= target_len {
        return None;
    }
    slots.resize(target_len, "");
    Some(slots.join(","))
}

/// Safely add `xkb_code` (e.g. `"us"`, `"pl"`, `"ua"`, `"ru"`, `"ara"`) to `[Layout] LayoutList=`
/// inside KDE's `kxkbrc` while preserving every unrelated line and setting.
pub fn ensure_layout_in_kxkbrc(path: &Path, xkb_code: &str) -> std::io::Result<bool> {
    ensure_layout_in_kxkbrc_with_fallback(path, xkb_code, &["us"])
}

fn ensure_layout_in_kxkbrc_with_fallback(
    path: &Path,
    xkb_code: &str,
    fallback_layouts: &[&str],
) -> std::io::Result<bool> {
    let content = if path.exists() {
        fs::read_to_string(path)?
    } else {
        String::new()
    };

    let (out, changed) = update_kxkbrc_content(&content, xkb_code, fallback_layouts);
    if changed {
        wlboard_core::atomic_write(path, out.as_bytes())?;
    }

    Ok(changed)
}

async fn reload_kde_keyboard_config(conn: &Connection) {
    // 1. Trigger KWin D-Bus reconfigure (reloads kxkbrc on Plasma 6 Wayland)
    if let Ok(kwin) = KWinReconfigureProxy::new(conn).await {
        let _ = kwin.reconfigure().await;
    }
    // 2. Also emit KDE's keyboard config-changed D-Bus signal off-thread with a bounded timeout.
    crate::process::spawn_command_with_timeout(
        "dbus-send",
        &[
            "--session",
            "--type=signal",
            "/Layouts",
            "org.kde.keyboard.reloadConfig",
        ],
        Duration::from_secs(2),
    );
}

/// Subscribe to KDE Plasma `layoutChanged` signals and forward normalized codes via callback.
pub async fn watch_plasma_layouts<F>(
    conn: Connection,
    registry: LayoutRegistry,
    mut sync: PlasmaLayoutSync,
    mut on_change: F,
) where
    F: FnMut(String) + Send + 'static,
{
    let Ok(proxy) = PlasmaKeyboardLayoutsProxy::new(&conn).await else {
        return;
    };
    let Ok(mut stream) = proxy.receive_layout_changed().await else {
        return;
    };

    while let Some(signal) = stream.next().await {
        if let Ok(args) = signal.args()
            && let Some(code) = sync.resolve_index(&conn, &registry, args.index).await
        {
            debug!("KDE Plasma switched layout -> {code}");
            on_change(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_missing_layout_to_kxkbrc_preserving_existing_entries() {
        let dir = std::env::temp_dir().join(format!("wlboard_kxkb_test_{}", std::process::id()));
        let path = dir.join("kxkbrc");
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(
            &path,
            "[Layout]\nDisplayNames=,\nLayoutList=ua,pl\nUse=true\nVariantList=,\n",
        )
        .expect("write initial kxkbrc");

        assert!(ensure_layout_in_kxkbrc(&path, "us").expect("add us"));
        // Calling a second time must be a no-op
        assert!(!ensure_layout_in_kxkbrc(&path, "us").expect("idempotent"));

        let updated = fs::read_to_string(&path).expect("read updated");
        assert!(updated.contains("LayoutList=ua,pl,us"));
        assert!(updated.contains("VariantList=,"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kxkbrc_preserves_existing_layouts_and_aligns_parallel_lists() {
        let dir =
            std::env::temp_dir().join(format!("wlboard_kxkb_b13_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");

        // 1. Existing LayoutList + parallel VariantList & DisplayNames + comments + other section
        let path1 = dir.join("kxkbrc_full");
        fs::write(
            &path1,
            "# user comment\n[General]\nShowFlag=true\n\n[Layout]\nDisplayNames=EN,DE\nLayoutList=us,de\nUse=true\nVariantList=altgr-intl,nodeadkeys\n",
        )
        .expect("write full kxkbrc");

        assert!(ensure_layout_in_kxkbrc(&path1, "ua").expect("append ua"));
        assert!(!ensure_layout_in_kxkbrc(&path1, "ua").expect("ua idempotent"));
        assert!(!ensure_layout_in_kxkbrc(&path1, "DE").expect("case-insensitive dedup"));

        let out1 = fs::read_to_string(&path1).expect("read full kxkbrc");
        assert!(out1.contains("# user comment"));
        assert!(out1.contains("[General]\nShowFlag=true"));
        assert!(out1.contains("LayoutList=us,de,ua\n"), "got:\n{out1}");
        assert!(
            out1.contains("VariantList=altgr-intl,nodeadkeys,\n"),
            "VariantList must stay aligned with LayoutList, got:\n{out1}"
        );
        assert!(
            out1.contains("DisplayNames=EN,DE,\n"),
            "DisplayNames must stay aligned with LayoutList, got:\n{out1}"
        );

        // 2. [Layout] exists without LayoutList=: must not leave only one layout
        let path2 = dir.join("kxkbrc_missing_list");
        fs::write(&path2, "[Layout]\nUse=true\n").expect("write missing-list kxkbrc");
        assert!(ensure_layout_in_kxkbrc(&path2, "ua").expect("add ua"));
        let out2 = fs::read_to_string(&path2).expect("read missing-list kxkbrc");
        assert!(
            out2.contains("LayoutList=us,ua\n"),
            "missing LayoutList should retain default us layout, got:\n{out2}"
        );

        // 3. [Layout] exists with empty LayoutList=: must not leave only one layout
        let path3 = dir.join("kxkbrc_empty_list");
        fs::write(&path3, "[Layout]\nLayoutList=\nUse=true\n").expect("write empty-list kxkbrc");
        assert!(ensure_layout_in_kxkbrc(&path3, "ua").expect("add ua"));
        let out3 = fs::read_to_string(&path3).expect("read empty-list kxkbrc");
        assert!(
            out3.contains("LayoutList=us,ua\n"),
            "empty LayoutList should retain default us layout, got:\n{out3}"
        );

        // 4. Empty file adding "us" must not duplicate "us,us"
        let path4 = dir.join("kxkbrc_new_us");
        assert!(ensure_layout_in_kxkbrc(&path4, "us").expect("add us"));
        let out4 = fs::read_to_string(&path4).expect("read new-us kxkbrc");
        assert!(
            out4.contains("LayoutList=us\n"),
            "adding us to empty kxkbrc must not duplicate us, got:\n{out4}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
