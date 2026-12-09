//! Developer / debugging overrides, installed once at startup from CLI flags or `WLBOARD_*`
//! environment variables.
//!
//! They exist so a debug build can run on a developer's own desktop without side effects:
//! - `--backend` / `WLBOARD_BACKEND`: pin the input injection backend instead of auto-selecting
//!   (`null` injects nothing, so no uinput permission or `zwp_virtual_keyboard_v1` is needed).
//! - `--force-input-method` / `WLBOARD_FORCE_INPUT_METHOD`: let `--input-method` mode show its panel
//!   on an unlocked desktop instead of only on the Lockscreen / SDDM greeter.
//! - `--no-system-integration` / `WLBOARD_NO_SYSTEM_INTEGRATION`: never write to the desktop's
//!   configuration (`kxkbrc`, `kwinrc`, KDE layout switching, SDDM via `pkexec`).

use std::sync::OnceLock;

use tracing::info;

/// Which input injection backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendOverride {
    /// Pick the best available backend (`zwp_virtual_keyboard_v1`, then `/dev/uinput`, then null).
    #[default]
    Auto,
    /// Inject nothing; key presses are only logged at `debug` level.
    Null,
    /// Always use `/dev/uinput`, even when `zwp_virtual_keyboard_v1` is advertised.
    Uinput,
    /// Only use `zwp_virtual_keyboard_v1`; never fall back to `/dev/uinput`.
    VirtualKeyboard,
}

impl BackendOverride {
    /// Accepted spellings, for help and error messages.
    pub const VALUES: &'static str = "auto, null, uinput, vk";

    /// Parse a user-supplied backend name (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Some(Self::Auto),
            "null" | "none" => Some(Self::Null),
            "uinput" => Some(Self::Uinput),
            "vk" | "virtual-keyboard" | "wayland-vk" => Some(Self::VirtualKeyboard),
            _ => None,
        }
    }
}

/// Process-wide developer overrides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DevOverrides {
    pub backend: BackendOverride,
    pub force_input_method: bool,
    pub no_system_integration: bool,
}

impl DevOverrides {
    /// Read `WLBOARD_BACKEND`, `WLBOARD_FORCE_INPUT_METHOD` and `WLBOARD_NO_SYSTEM_INTEGRATION`.
    /// An unrecognized backend name is ignored (with a warning printed by the caller).
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            backend: std::env::var("WLBOARD_BACKEND")
                .ok()
                .and_then(|v| BackendOverride::parse(&v))
                .unwrap_or_default(),
            force_input_method: env_flag("WLBOARD_FORCE_INPUT_METHOD"),
            no_system_integration: env_flag("WLBOARD_NO_SYSTEM_INTEGRATION"),
        }
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

static OVERRIDES: OnceLock<DevOverrides> = OnceLock::new();

/// Install the overrides for this process. Only the first call has an effect.
pub fn install_dev_overrides(overrides: DevOverrides) {
    if OVERRIDES.set(overrides).is_ok() && !overrides.is_default() {
        info!("Developer overrides active: {overrides:?}");
    }
}

/// The overrides installed at startup (all defaults if none were installed).
#[must_use]
pub fn dev_overrides() -> DevOverrides {
    OVERRIDES.get().copied().unwrap_or_default()
}

/// Message returned by system-integration actions skipped under `--no-system-integration`.
pub(crate) const SYSTEM_INTEGRATION_DISABLED: &str = "Skipped: system integration is disabled (--no-system-integration / WLBOARD_NO_SYSTEM_INTEGRATION).";

/// Returns `Err` with an explanatory message when system integration is disabled.
pub(crate) fn guard_system_integration() -> Result<(), String> {
    if dev_overrides().no_system_integration {
        info!("{SYSTEM_INTEGRATION_DISABLED}");
        Err(SYSTEM_INTEGRATION_DISABLED.to_owned())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_backend_names() {
        assert_eq!(BackendOverride::parse("auto"), Some(BackendOverride::Auto));
        assert_eq!(
            BackendOverride::parse(" NULL "),
            Some(BackendOverride::Null)
        );
        assert_eq!(
            BackendOverride::parse("uinput"),
            Some(BackendOverride::Uinput)
        );
        assert_eq!(
            BackendOverride::parse("vk"),
            Some(BackendOverride::VirtualKeyboard)
        );
        assert_eq!(BackendOverride::parse("bogus"), None);
    }
}
