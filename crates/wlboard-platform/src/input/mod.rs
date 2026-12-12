//! Input injection abstraction with auto-selection
//! (`zwp_input_method_v1` in IM mode, or `zwp_virtual_keyboard_v1` -> `/dev/uinput` -> null)
//! and 250 ms stuck-key watchdog.

pub mod input_method;
pub mod keymap;
pub mod null;
pub mod uinput;
pub mod wayland_vk;
pub mod xkb_keymap;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use thiserror::Error;
use tracing::{info, warn};
use wayland_protocols::wp::input_method::zv1::client::zwp_input_method_context_v1::ZwpInputMethodContextV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wlboard_core::{InputCommand, KeyCode, LayoutDefinition, ModifierKind};

use crate::dev::BackendOverride;

pub use input_method::WaylandInputMethodBackend;
pub use keymap::{
    ActiveKeymap, KeyLevels, KeyStroke, keysym_to_char, resolve_snippet_char,
    xkb_keysym_name_to_char,
};
pub use null::NullInputBackend;
pub use uinput::UInputBackend;
pub use wayland_vk::WaylandVirtualKeyboardBackend;

/// Orphaned held keys without an active contact or modifier lock are forcefully released after 250 ms.
pub const STUCK_KEY_TIMEOUT: Duration = Duration::from_millis(250);

/// Shared staleness predicate: true when `code` is not accounted for in `active_held` and has
/// been held for at least `timeout`.
pub(crate) fn is_key_stale(
    code: KeyCode,
    since: Instant,
    active_held: &[KeyCode],
    now: Instant,
    timeout: Duration,
) -> bool {
    !active_held.contains(&code) && now.saturating_duration_since(since) >= timeout
}

/// Shared held-key timestamp tracker and stuck-key watchdog helper used by evdev-style
/// input backends (`uinput`, Wayland virtual keyboard, and test mocks).
#[derive(Debug, Default)]
pub struct HeldKeyWatchdog {
    pressed: HashMap<KeyCode, Instant>,
}

impl HeldKeyWatchdog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_press(&mut self, code: KeyCode, at: Instant) {
        self.pressed.insert(code, at);
    }

    pub fn record_release(&mut self, code: KeyCode) {
        self.pressed.remove(&code);
    }

    #[must_use]
    pub fn has_held(&self) -> bool {
        !self.pressed.is_empty()
    }

    #[must_use]
    pub fn has_unaccounted(&self, active_held: &[KeyCode]) -> bool {
        self.pressed.keys().any(|kc| !active_held.contains(kc))
    }

    #[must_use]
    pub fn all_held(&self) -> Vec<KeyCode> {
        self.pressed.keys().copied().collect()
    }

    pub fn clear(&mut self) {
        self.pressed.clear();
    }

    #[must_use]
    pub fn stale_keys(&self, active_held: &[KeyCode], now: Instant) -> Vec<KeyCode> {
        self.pressed
            .iter()
            .filter(|(kc, since)| is_key_stale(**kc, **since, active_held, now, STUCK_KEY_TIMEOUT))
            .map(|(kc, _)| *kc)
            .collect()
    }

    /// Release every tracked key not in `active_held` whose hold duration reached
    /// [`STUCK_KEY_TIMEOUT`], removing each key once `release_fn` succeeds.
    pub fn release_stale<F>(
        &mut self,
        active_held: &[KeyCode],
        now: Instant,
        mut release_fn: F,
    ) -> Result<usize, InputError>
    where
        F: FnMut(KeyCode) -> Result<(), InputError>,
    {
        let stale = self.stale_keys(active_held, now);
        let mut released = 0;
        for kc in stale {
            release_fn(kc)?;
            self.pressed.remove(&kc);
            released += 1;
        }
        Ok(released)
    }
}

#[derive(Debug, Error)]
pub enum InputError {
    #[error("I/O error on input backend: {0}")]
    Io(#[from] std::io::Error),
}

/// Unified key injection interface implemented by Wayland virtual keyboard, uinput, input-method, and null backends.
pub trait InputBackend: Send {
    fn name(&self) -> &'static str;

    fn status_detail(&self) -> String {
        self.name().to_owned()
    }

    fn press_key(&mut self, code: KeyCode) -> Result<(), InputError>;
    fn release_key(&mut self, code: KeyCode) -> Result<(), InputError>;

    fn tap_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        self.press_key(code)?;
        self.release_key(code)
    }

    /// Type a UTF-8 string (Text Snippet or direct Unicode commit).
    ///
    /// Translates characters through [`Self::active_keymap`] when available (supporting non-US
    /// layouts, Shift, and AltGr), falling back to US QWERTY `KeyCode::from_ascii` only when no
    /// active keymap is set.
    fn type_text(&mut self, text: &str) -> Result<(), InputError> {
        let keymap = self.active_keymap().cloned();
        type_text_with_keymap(self, keymap.as_ref(), text)
    }

    /// Emit a multi-key shortcut chord cleanly (e.g. `Ctrl+C`, `Alt+Tab`).
    fn send_shortcut(
        &mut self,
        modifiers: &[ModifierKind],
        keycode: KeyCode,
    ) -> Result<(), InputError> {
        for m in modifiers {
            self.press_key(m.keycode())?;
        }
        self.tap_key(keycode)?;
        for m in modifiers.iter().rev() {
            self.release_key(m.keycode())?;
        }
        Ok(())
    }

    fn sync_modifiers(&mut self, _depressed: u32, _locked: u32) -> Result<(), InputError> {
        Ok(())
    }

    fn apply_layout(&mut self, _layout: &LayoutDefinition) -> Result<(), InputError> {
        Ok(())
    }

    /// Return the active keymap used to reverse-map text snippets into evdev keystrokes.
    fn active_keymap(&self) -> Option<&ActiveKeymap> {
        None
    }

    /// Update the OS/compositor physical keymap (used by kernel-level backends such as uinput).
    fn set_system_keymap(&mut self, _keymap: ActiveKeymap) {}

    fn release_all(&mut self) -> Result<(), InputError>;

    /// Returns true if any virtual key is currently tracked as pressed on this backend.
    fn has_held_keys(&self) -> bool {
        false
    }

    /// Returns true if a tracked pressed key is missing from `active_held` (the keys the UI
    /// knows are held on purpose: latched/locked modifiers, the repeating key), i.e. a key the
    /// stuck-key watchdog may need to release. Backends that track pressed keys should
    /// override this; the default is conservative.
    fn has_unaccounted_held_keys(&self, _active_held: &[KeyCode]) -> bool {
        self.has_held_keys()
    }

    fn watchdog_tick(&mut self, active_held: &[KeyCode], now: Instant)
    -> Result<usize, InputError>;
}

/// Auto-selects the best available Wayland input injection backend:
/// 1. `WaylandInputMethodBackend` when launched in KDE Plasma `--input-method` (Lockscreen/Virtual Keyboard) mode.
/// 2. `zwp_virtual_keyboard_v1` if advertised by the compositor (Hyprland, Sway, wlroots).
/// 3. Pure-Rust `/dev/uinput` fallback with 250 ms stuck-key watchdog (KDE Plasma Wayland desktop).
/// 4. Safe read-only `NullInputBackend` reporting setup guidance in Settings.
pub struct InputManager {
    backend: Box<dyn InputBackend>,
    im_backend: Option<WaylandInputMethodBackend>,
    uses_wayland_vk: bool,
}

impl InputManager {
    #[must_use]
    pub fn auto_select(
        wayland_vk: Option<ZwpVirtualKeyboardV1>,
        initial_layout: &LayoutDefinition,
    ) -> Self {
        let forced = crate::dev::dev_overrides().backend;
        let null = |reason: String| Self {
            backend: Box::new(NullInputBackend::new(reason)),
            im_backend: None,
            uses_wayland_vk: false,
        };
        match forced {
            BackendOverride::Null => {
                info!("Selected input backend: null (forced by --backend null)");
                return null("Input disabled by --backend null / WLBOARD_BACKEND=null".to_owned());
            }
            BackendOverride::VirtualKeyboard if wayland_vk.is_none() => {
                return null(
                    "Waiting for zwp_virtual_keyboard_v1 (--backend vk disables uinput fallback)"
                        .to_owned(),
                );
            }
            _ => {}
        }

        if let Some(vk) = wayland_vk.filter(|_| forced != BackendOverride::Uinput) {
            match WaylandVirtualKeyboardBackend::new(vk, initial_layout) {
                Ok(b) => {
                    info!("Selected input backend: {}", b.name());
                    return Self {
                        backend: Box::new(b),
                        im_backend: None,
                        uses_wayland_vk: true,
                    };
                }
                Err(err) if forced == BackendOverride::VirtualKeyboard => {
                    warn!(
                        "Wayland virtual keyboard setup failed ({err}); --backend vk set, not falling back"
                    );
                    return null(format!("zwp_virtual_keyboard_v1 setup failed: {err}"));
                }
                Err(err) => {
                    warn!("Wayland virtual keyboard setup failed ({err}); falling back to uinput");
                }
            }
        }

        match UInputBackend::open() {
            Ok(mut b) => {
                let _ = b.apply_layout(initial_layout);
                info!("Selected input backend: {}", b.name());
                Self {
                    backend: Box::new(b),
                    im_backend: None,
                    uses_wayland_vk: false,
                }
            }
            Err(err) => {
                warn!("Could not open /dev/uinput ({err}); running in read-only fallback mode");
                Self {
                    backend: Box::new(NullInputBackend::new(format!(
                        "Run setup-uinput.sh or grant /dev/uinput access: {err}"
                    ))),
                    im_backend: None,
                    uses_wayland_vk: false,
                }
            }
        }
    }

    /// Construct an InputManager prioritizing Wayland `zwp_input_method_v1` with optional uinput fallback.
    #[must_use]
    pub fn for_input_method() -> Self {
        // `--backend null` also disables the uinput fallback used for raw keycodes in IM mode.
        let fallback: Option<Box<dyn InputBackend>> =
            if crate::dev::dev_overrides().backend == BackendOverride::Null {
                None
            } else {
                UInputBackend::open()
                    .ok()
                    .map(|b| Box::new(b) as Box<dyn InputBackend>)
            };
        let im = WaylandInputMethodBackend::new(fallback);
        info!("Initialized Wayland Input Method mode (Lockscreen / Plasma Virtual Keyboard)");
        Self {
            backend: Box::new(NullInputBackend::new("Input Method idle")),
            im_backend: Some(im),
            uses_wayland_vk: false,
        }
    }

    #[must_use]
    pub fn with_backend(backend: Box<dyn InputBackend>, uses_wayland_vk: bool) -> Self {
        Self {
            backend,
            im_backend: None,
            uses_wayland_vk,
        }
    }

    pub fn activate_input_method(&mut self, ctx: ZwpInputMethodContextV1) {
        if let Some(ref mut im) = self.im_backend {
            im.activate(ctx);
        }
    }

    pub fn deactivate_input_method(&mut self) {
        if let Some(ref mut im) = self.im_backend {
            im.deactivate();
        }
    }

    /// Deactivate the active input-method context, releasing all held keysyms before destroying it.
    /// Returns `true` if `ctx` matched and was destroyed by this call.
    pub fn deactivate_input_method_context(&mut self, ctx: &ZwpInputMethodContextV1) -> bool {
        if let Some(ref mut im) = self.im_backend {
            im.deactivate_context(ctx)
        } else {
            false
        }
    }

    pub fn update_input_method_serial(&mut self, serial: u32) {
        if let Some(ref mut im) = self.im_backend {
            im.update_serial(serial);
        }
    }

    #[must_use]
    pub fn status_detail(&self) -> String {
        if let Some(ref im) = self.im_backend {
            im.status_detail()
        } else {
            self.backend.status_detail()
        }
    }

    #[must_use]
    pub fn uses_wayland_vk(&self) -> bool {
        self.uses_wayland_vk
    }

    pub fn execute(&mut self, commands: &[InputCommand]) {
        let target: &mut dyn InputBackend = if let Some(ref mut im) = self.im_backend {
            im
        } else {
            self.backend.as_mut()
        };

        for cmd in commands {
            let res = match cmd {
                InputCommand::Press(kc) => target.press_key(*kc),
                InputCommand::Release(kc) => target.release_key(*kc),
                InputCommand::Tap(kc) => target.tap_key(*kc),
                InputCommand::TypeText(text) => target.type_text(text),
                InputCommand::Shortcut { modifiers, keycode } => {
                    target.send_shortcut(modifiers, *keycode)
                }
                InputCommand::SyncModifiers { depressed, locked } => {
                    target.sync_modifiers(*depressed, *locked)
                }
                InputCommand::ReleaseAll => target.release_all(),
            };
            if let Err(err) = res {
                warn!("input backend command {cmd:?} failed: {err}");
            }
        }
    }

    pub fn apply_layout(&mut self, layout: &LayoutDefinition) {
        if let Some(ref mut im) = self.im_backend
            && let Err(err) = im.apply_layout(layout)
        {
            warn!(
                "failed applying layout '{}' to IM input backend: {err}",
                layout.code
            );
        }
        if let Err(err) = self.backend.apply_layout(layout) {
            warn!(
                "failed applying layout '{}' to input backend: {err}",
                layout.code
            );
        }
    }

    /// Provide the live OS/compositor keymap (Wayland `wl_keyboard::Keymap` or X11
    /// `GetKeyboardMapping`) so kernel-level snippet typing uses the actual active system layout.
    pub fn set_system_keymap(&mut self, keymap: ActiveKeymap) {
        if let Some(ref mut im) = self.im_backend {
            im.set_system_keymap(keymap.clone());
        }
        self.backend.set_system_keymap(keymap);
    }

    pub fn release_all(&mut self) {
        if let Some(ref mut im) = self.im_backend {
            let _ = im.release_all();
        }
        let _ = self.backend.release_all();
    }

    #[must_use]
    pub fn has_held_keys(&self) -> bool {
        if let Some(ref im) = self.im_backend {
            im.has_held_keys()
        } else {
            self.backend.has_held_keys()
        }
    }

    /// True when the stuck-key watchdog has something to check: a pressed key that is not in
    /// `active_held`. Latched or locked modifiers alone do not need the watchdog timer.
    #[must_use]
    pub fn has_unaccounted_held_keys(&self, active_held: &[KeyCode]) -> bool {
        if let Some(ref im) = self.im_backend {
            im.has_unaccounted_held_keys(active_held)
        } else {
            self.backend.has_unaccounted_held_keys(active_held)
        }
    }

    pub fn watchdog_tick(&mut self, active_held: &[KeyCode], now: Instant) -> usize {
        if let Some(ref mut im) = self.im_backend {
            im.watchdog_tick(active_held, now).unwrap_or(0)
        } else {
            self.backend.watchdog_tick(active_held, now).unwrap_or(0)
        }
    }
}

/// Emit `text` as evdev keystrokes on `backend` using `keymap` (falling back to US QWERTY when
/// `keymap` is `None` or empty).
pub fn type_text_with_keymap<B: InputBackend + ?Sized>(
    backend: &mut B,
    keymap: Option<&ActiveKeymap>,
    text: &str,
) -> Result<(), InputError> {
    for ch in text.chars() {
        if let Some(stroke) = resolve_snippet_char(keymap, ch) {
            emit_key_stroke(backend, stroke)?;
        }
    }
    Ok(())
}

fn emit_key_stroke<B: InputBackend + ?Sized>(
    backend: &mut B,
    stroke: KeyStroke,
) -> Result<(), InputError> {
    let mut mod_mask = 0u32;
    if stroke.altgr {
        mod_mask |= ModifierKind::AltGr.xkb_mask();
        backend.press_key(KeyCode::RIGHTALT)?;
    }
    if stroke.shift {
        mod_mask |= ModifierKind::Shift.xkb_mask();
        backend.press_key(KeyCode::LEFTSHIFT)?;
    }
    if mod_mask != 0 {
        backend.sync_modifiers(mod_mask, 0)?;
    }
    backend.tap_key(stroke.keycode)?;
    if stroke.shift {
        backend.release_key(KeyCode::LEFTSHIFT)?;
    }
    if stroke.altgr {
        backend.release_key(KeyCode::RIGHTALT)?;
    }
    if mod_mask != 0 {
        backend.sync_modifiers(0, 0)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockBackend {
        pressed: HeldKeyWatchdog,
        events: Vec<(KeyCode, bool)>,
        keymap: Option<ActiveKeymap>,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                pressed: HeldKeyWatchdog::new(),
                events: Vec::new(),
                keymap: None,
            }
        }
    }

    impl InputBackend for MockBackend {
        fn name(&self) -> &'static str {
            "mock"
        }

        fn press_key(&mut self, code: KeyCode) -> Result<(), InputError> {
            self.pressed
                .record_press(code, Instant::now() - Duration::from_millis(300));
            self.events.push((code, true));
            Ok(())
        }

        fn release_key(&mut self, code: KeyCode) -> Result<(), InputError> {
            self.pressed.record_release(code);
            self.events.push((code, false));
            Ok(())
        }

        fn apply_layout(&mut self, layout: &LayoutDefinition) -> Result<(), InputError> {
            self.keymap = Some(ActiveKeymap::from_layout(layout));
            Ok(())
        }

        fn active_keymap(&self) -> Option<&ActiveKeymap> {
            self.keymap.as_ref()
        }

        fn set_system_keymap(&mut self, keymap: ActiveKeymap) {
            self.keymap = Some(keymap);
        }

        fn release_all(&mut self) -> Result<(), InputError> {
            self.pressed.clear();
            Ok(())
        }

        fn has_held_keys(&self) -> bool {
            self.pressed.has_held()
        }

        fn has_unaccounted_held_keys(&self, active_held: &[KeyCode]) -> bool {
            self.pressed.has_unaccounted(active_held)
        }

        fn watchdog_tick(
            &mut self,
            active_held: &[KeyCode],
            now: Instant,
        ) -> Result<usize, InputError> {
            let Self {
                pressed, events, ..
            } = self;
            pressed.release_stale(active_held, now, |kc| {
                events.push((kc, false));
                Ok(())
            })
        }
    }

    #[test]
    fn held_key_watchdog_ignores_fresh_keys_and_releases_stale_unheld_keys() {
        let t0 = Instant::now();
        let mut watchdog = HeldKeyWatchdog::new();
        watchdog.record_press(KeyCode::A, t0);
        watchdog.record_press(KeyCode::B, t0 + Duration::from_millis(200));

        // Before STUCK_KEY_TIMEOUT (250ms), nothing is released.
        let mut released = Vec::new();
        let count = watchdog
            .release_stale(&[], t0 + Duration::from_millis(249), |kc| {
                released.push(kc);
                Ok(())
            })
            .expect("fresh tick");
        assert_eq!(count, 0);
        assert!(released.is_empty());
        assert!(watchdog.has_held());

        // At exactly 250ms, A expires while B (50ms old) stays held.
        let count = watchdog
            .release_stale(&[], t0 + STUCK_KEY_TIMEOUT, |kc| {
                released.push(kc);
                Ok(())
            })
            .expect("boundary tick");
        assert_eq!(count, 1);
        assert_eq!(released, vec![KeyCode::A]);
        assert!(watchdog.has_held());

        // Repeating the tick immediately releases nothing further.
        let repeat = watchdog
            .release_stale(&[], t0 + STUCK_KEY_TIMEOUT, |kc| {
                released.push(kc);
                Ok(())
            })
            .expect("repeat tick");
        assert_eq!(repeat, 0);

        // Once B reaches 250ms, B is released and tracker becomes empty.
        let count = watchdog
            .release_stale(&[], t0 + Duration::from_millis(450), |kc| {
                released.push(kc);
                Ok(())
            })
            .expect("second key expiry");
        assert_eq!(count, 1);
        assert_eq!(released, vec![KeyCode::A, KeyCode::B]);
        assert!(!watchdog.has_held());
    }

    #[test]
    fn held_key_watchdog_preserves_active_held_and_retains_key_on_error() {
        let t0 = Instant::now();
        let mut watchdog = HeldKeyWatchdog::new();
        watchdog.record_press(KeyCode::LEFTSHIFT, t0);
        watchdog.record_press(KeyCode::A, t0);

        assert!(watchdog.has_unaccounted(&[KeyCode::LEFTSHIFT]));
        assert!(!watchdog.has_unaccounted(&[KeyCode::LEFTSHIFT, KeyCode::A]));

        // Non-monotonic timestamp before press does not panic or release.
        let early = watchdog
            .release_stale(&[], t0 - Duration::from_millis(10), |_| Ok(()))
            .expect("early tick");
        assert_eq!(early, 0);

        // Active-held Shift is preserved even well past timeout; orphaned A is released.
        let mut released = Vec::new();
        let count = watchdog
            .release_stale(&[KeyCode::LEFTSHIFT], t0 + Duration::from_secs(5), |kc| {
                released.push(kc);
                Ok(())
            })
            .expect("tick preserving shift");
        assert_eq!(count, 1);
        assert_eq!(released, vec![KeyCode::A]);
        assert!(watchdog.has_held());
        assert!(!watchdog.has_unaccounted(&[KeyCode::LEFTSHIFT]));

        // If release_fn returns an error, the key remains tracked for a later retry.
        watchdog.record_press(KeyCode::C, t0);
        let err =
            watchdog.release_stale(&[KeyCode::LEFTSHIFT], t0 + Duration::from_secs(5), |_| {
                Err(InputError::Io(std::io::Error::other("injected failure")))
            });
        assert!(err.is_err());
        assert!(watchdog.has_unaccounted(&[KeyCode::LEFTSHIFT]));

        let retry = watchdog
            .release_stale(&[KeyCode::LEFTSHIFT], t0 + Duration::from_secs(5), |kc| {
                released.push(kc);
                Ok(())
            })
            .expect("retry tick");
        assert_eq!(retry, 1);
        assert_eq!(released, vec![KeyCode::A, KeyCode::C]);
        assert!(!watchdog.has_unaccounted(&[KeyCode::LEFTSHIFT]));
    }

    #[test]
    fn watchdog_releases_orphaned_keys_but_preserves_actively_held_keys() {
        let mock = MockBackend::new();
        let mut mgr = InputManager::with_backend(Box::new(mock), false);
        mgr.execute(&[
            InputCommand::Press(KeyCode::A),
            InputCommand::Press(KeyCode::LEFTSHIFT),
        ]);

        let released = mgr.watchdog_tick(&[KeyCode::LEFTSHIFT], Instant::now());
        assert_eq!(released, 1);
    }

    #[test]
    fn type_text_respects_german_qwertz_layout() {
        let reg = wlboard_core::LayoutRegistry::new();
        let mut direct = MockBackend::new();
        direct.apply_layout(reg.get("de")).expect("apply de");
        direct.type_text("zyü@").expect("type German snippet");
        assert_eq!(
            direct.events,
            vec![
                (KeyCode::Y, true),
                (KeyCode::Y, false),
                (KeyCode::Z, true),
                (KeyCode::Z, false),
                (KeyCode::LEFTBRACE, true),
                (KeyCode::LEFTBRACE, false),
                (KeyCode::RIGHTALT, true),
                (KeyCode::Q, true),
                (KeyCode::Q, false),
                (KeyCode::RIGHTALT, false),
            ],
            "German QWERTZ must map z->Y, y->Z, ü->LEFTBRACE, @->AltGr+Q"
        );
    }

    #[test]
    fn type_text_respects_french_azerty_xkb_keymap_and_falls_back_to_us_when_unset() {
        let fr_xkb = r#"
xkb_keymap {
xkb_keycodes "evdev" {
    <AE01> = 10; <AE02> = 11;
    <AD01> = 24; <AD02> = 25;
    <AC01> = 38; <AB01> = 52;
};
xkb_symbols "pc+fr" {
    key <AE01> { symbols[Group1]= [ ampersand, 1 ] };
    key <AE02> { symbols[Group1]= [ eacute, 2 ] };
    key <AD01> { symbols[Group1]= [ a, A ] };
    key <AD02> { symbols[Group1]= [ z, Z ] };
    key <AC01> { symbols[Group1]= [ q, Q ] };
    key <AB01> { symbols[Group1]= [ w, W ] };
};
};
"#;
        let mut fr = MockBackend::new();
        fr.set_system_keymap(ActiveKeymap::from_xkb_keymap(fr_xkb));
        fr.type_text("aqwz1&é").expect("type AZERTY snippet");
        assert_eq!(
            fr.events,
            vec![
                (KeyCode::Q, true),
                (KeyCode::Q, false),
                (KeyCode::A, true),
                (KeyCode::A, false),
                (KeyCode::Z, true),
                (KeyCode::Z, false),
                (KeyCode::W, true),
                (KeyCode::W, false),
                (KeyCode::LEFTSHIFT, true),
                (KeyCode::KEY_1, true),
                (KeyCode::KEY_1, false),
                (KeyCode::LEFTSHIFT, false),
                (KeyCode::KEY_1, true),
                (KeyCode::KEY_1, false),
                (KeyCode::KEY_2, true),
                (KeyCode::KEY_2, false),
            ]
        );

        // No keymap -> US QWERTY fallback
        let mut us = MockBackend::new();
        us.type_text("zZ").expect("type US fallback");
        assert_eq!(
            us.events,
            vec![
                (KeyCode::Z, true),
                (KeyCode::Z, false),
                (KeyCode::LEFTSHIFT, true),
                (KeyCode::Z, true),
                (KeyCode::Z, false),
                (KeyCode::LEFTSHIFT, false),
            ]
        );
    }
}
