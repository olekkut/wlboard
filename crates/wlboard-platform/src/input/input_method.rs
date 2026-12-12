//! Wayland `zwp_input_method_v1` input backend for KDE Plasma Virtual Keyboard,
//! KDE Plasma Lockscreen (`kscreenlocker`), and SDDM Login Screen.

use std::time::{Duration, Instant};

use tracing::debug;
use wayland_protocols::wp::input_method::zv1::client::zwp_input_method_context_v1::ZwpInputMethodContextV1;
use wlboard_core::{KeyCode, LayoutDefinition, ModifierKind};

use crate::input::keymap::ActiveKeymap;
use crate::input::{InputBackend, InputError, STUCK_KEY_TIMEOUT};

/// Standard modifier map advertised via `zwp_input_method_context_v1::modifiers_map`.
const IM_MODIFIERS_MAP: &[u8] = b"Shift\0Control\0Mod1\0Mod4\0Mod5\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ImKeysymEvent {
    keysym: u32,
    pressed: bool,
    modifiers: u32,
}

#[derive(Debug, Default)]
struct ImKeyTracker {
    held: Vec<(KeyCode, u32, u32, Instant)>,
    depressed_modifiers: u32,
}

impl ImKeyTracker {
    fn sync_xkb_modifiers(&mut self, xkb_depressed: u32) {
        self.depressed_modifiers = xkb_to_im_modifier_mask(xkb_depressed);
    }

    fn record_press(&mut self, code: KeyCode, keysym: u32, now: Instant) -> ImKeysymEvent {
        let modifiers = self.depressed_modifiers;
        if let Some(entry) = self.held.iter_mut().find(|(kc, ..)| *kc == code) {
            entry.1 = keysym;
            entry.2 = modifiers;
            entry.3 = now;
        } else {
            self.held.push((code, keysym, modifiers, now));
        }
        ImKeysymEvent {
            keysym,
            pressed: true,
            modifiers,
        }
    }

    fn record_release(&mut self, code: KeyCode) -> Option<ImKeysymEvent> {
        let pos = self.held.iter().position(|(kc, ..)| *kc == code)?;
        let (_, keysym, modifiers, _) = self.held.remove(pos);
        Some(ImKeysymEvent {
            keysym,
            pressed: false,
            modifiers,
        })
    }

    fn drain_all_releases(&mut self) -> Vec<ImKeysymEvent> {
        self.depressed_modifiers = 0;
        let mut events = Vec::with_capacity(self.held.len());
        while let Some((_, keysym, modifiers, _)) = self.held.pop() {
            events.push(ImKeysymEvent {
                keysym,
                pressed: false,
                modifiers,
            });
        }
        events
    }

    fn drain_stale_releases(
        &mut self,
        active_held: &[KeyCode],
        now: Instant,
        timeout: Duration,
    ) -> Vec<ImKeysymEvent> {
        let mut released = Vec::new();
        let mut idx = 0;
        while idx < self.held.len() {
            let (code, keysym, modifiers, since) = self.held[idx];
            if !active_held.contains(&code) && now.duration_since(since) >= timeout {
                self.held.remove(idx);
                released.push(ImKeysymEvent {
                    keysym,
                    pressed: false,
                    modifiers,
                });
            } else {
                idx += 1;
            }
        }
        released
    }

    fn has_held(&self) -> bool {
        !self.held.is_empty()
    }

    fn has_unaccounted(&self, active_held: &[KeyCode]) -> bool {
        self.held.iter().any(|(kc, ..)| !active_held.contains(kc))
    }
}

const fn xkb_to_im_modifier_mask(xkb_depressed: u32) -> u32 {
    let mut mask = 0u32;
    if (xkb_depressed & ModifierKind::Shift.xkb_mask()) != 0 {
        mask |= 1 << 0;
    }
    if (xkb_depressed & ModifierKind::Ctrl.xkb_mask()) != 0 {
        mask |= 1 << 1;
    }
    if (xkb_depressed & ModifierKind::Alt.xkb_mask()) != 0 {
        mask |= 1 << 2;
    }
    if (xkb_depressed & ModifierKind::Super.xkb_mask()) != 0 {
        mask |= 1 << 3;
    }
    if (xkb_depressed & ModifierKind::AltGr.xkb_mask()) != 0 {
        mask |= 1 << 4;
    }
    mask
}

trait ImContextSink: Send {
    fn set_modifiers_map(&self, map: Vec<u8>);
    fn commit_string(&self, serial: u32, text: String);
    fn keysym(&self, serial: u32, time: u32, sym: u32, state: u32, modifiers: u32);
    fn matches_wayland(&self, ctx: &ZwpInputMethodContextV1) -> bool;
    fn destroy(self: Box<Self>);
}

impl ImContextSink for ZwpInputMethodContextV1 {
    fn set_modifiers_map(&self, map: Vec<u8>) {
        self.modifiers_map(map);
    }

    fn commit_string(&self, serial: u32, text: String) {
        self.commit_string(serial, text);
    }

    fn keysym(&self, serial: u32, time: u32, sym: u32, state: u32, modifiers: u32) {
        self.keysym(serial, time, sym, state, modifiers);
    }

    fn matches_wayland(&self, ctx: &ZwpInputMethodContextV1) -> bool {
        self == ctx
    }

    fn destroy(self: Box<Self>) {
        ZwpInputMethodContextV1::destroy(&self);
    }
}

/// Wayland `zwp_input_method_v1` backend supporting direct Unicode `commit_string`,
/// X11 `keysym` dispatch, and optional fallback backend for media/hardware keys.
pub struct WaylandInputMethodBackend {
    context: Option<Box<dyn ImContextSink>>,
    serial: u32,
    started_at: Instant,
    held_keys: ImKeyTracker,
    fallback: Option<Box<dyn InputBackend>>,
}

impl Default for WaylandInputMethodBackend {
    fn default() -> Self {
        Self::new(None)
    }
}

impl WaylandInputMethodBackend {
    #[must_use]
    pub fn new(fallback: Option<Box<dyn InputBackend>>) -> Self {
        Self {
            context: None,
            serial: 0,
            started_at: Instant::now(),
            held_keys: ImKeyTracker::default(),
            fallback,
        }
    }

    pub fn activate(&mut self, ctx: ZwpInputMethodContextV1) {
        self.activate_sink(Box::new(ctx));
    }

    fn activate_sink(&mut self, ctx: Box<dyn ImContextSink>) {
        if self.context.is_some() {
            self.release_held_im_keys();
            if let Some(old) = self.context.take() {
                old.destroy();
            }
        } else {
            let _ = self.held_keys.drain_all_releases();
        }
        ctx.set_modifiers_map(IM_MODIFIERS_MAP.to_vec());
        self.context = Some(ctx);
        self.serial = 0;
        debug!("Wayland input-method context activated");
    }

    pub fn deactivate(&mut self) {
        self.release_held_im_keys();
        if let Some(old) = self.context.take() {
            old.destroy();
        }
        if let Some(ref mut fb) = self.fallback {
            let _ = fb.release_all();
        }
        debug!("Wayland input-method context deactivated");
    }

    pub fn deactivate_context(&mut self, ctx: &ZwpInputMethodContextV1) -> bool {
        let matched = self
            .context
            .as_ref()
            .is_some_and(|active| active.matches_wayland(ctx));
        self.deactivate();
        matched
    }

    pub fn update_serial(&mut self, serial: u32) {
        self.serial = serial;
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.context.is_some()
    }

    fn timestamp_ms(&self) -> u32 {
        self.started_at.elapsed().as_millis() as u32
    }

    fn emit_im_event(&self, ev: ImKeysymEvent) {
        if let Some(ref ctx) = self.context {
            ctx.keysym(
                self.serial,
                self.timestamp_ms(),
                ev.keysym,
                u32::from(ev.pressed),
                ev.modifiers,
            );
        }
    }

    fn release_held_im_keys(&mut self) {
        let releases = self.held_keys.drain_all_releases();
        for ev in releases {
            self.emit_im_event(ev);
        }
    }

    fn im_modifier_mask(modifiers: &[ModifierKind]) -> u32 {
        let mut mask = 0u32;
        for m in modifiers {
            mask |= match m {
                ModifierKind::Shift => 1 << 0,
                ModifierKind::Ctrl => 1 << 1,
                ModifierKind::Alt => 1 << 2,
                ModifierKind::Super => 1 << 3,
                ModifierKind::AltGr => 1 << 4,
                ModifierKind::CapsLock => 0,
            };
        }
        mask
    }

    /// Commit UTF-8 text directly into the active Wayland text-input / lockscreen password field.
    pub fn commit_text(&mut self, text: &str) -> bool {
        if let Some(ref ctx) = self.context {
            ctx.commit_string(self.serial, text.to_owned());
            return true;
        }
        false
    }

    /// Send an X11 keysym tap with optional modifier bitmask via `zwp_input_method_context_v1::keysym`.
    pub fn send_keysym_tap(&mut self, keycode: KeyCode, modifiers: &[ModifierKind]) -> bool {
        let Some(ref ctx) = self.context else {
            return false;
        };
        let Some(sym) = keycode.to_x11_keysym() else {
            return false;
        };
        let ts = self.timestamp_ms();
        let mask = Self::im_modifier_mask(modifiers);
        ctx.keysym(self.serial, ts, sym, 1, mask);
        ctx.keysym(self.serial, ts.saturating_add(1), sym, 0, mask);
        true
    }
}

impl InputBackend for WaylandInputMethodBackend {
    fn name(&self) -> &'static str {
        "Wayland Input Method (zwp_input_method_v1 — Lockscreen Ready)"
    }

    fn press_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        if self.context.is_some()
            && let Some(sym) = code.to_x11_keysym()
        {
            let ev = self.held_keys.record_press(code, sym, Instant::now());
            self.emit_im_event(ev);
            return Ok(());
        }
        if let Some(ref mut fb) = self.fallback {
            return fb.press_key(code);
        }
        Ok(())
    }

    fn release_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        if let Some(ev) = self.held_keys.record_release(code) {
            self.emit_im_event(ev);
            return Ok(());
        }
        if self.context.is_some() && code.to_x11_keysym().is_some() {
            return Ok(());
        }
        if let Some(ref mut fb) = self.fallback {
            return fb.release_key(code);
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Result<(), InputError> {
        if self.commit_text(text) {
            return Ok(());
        }
        if let Some(ref mut fb) = self.fallback {
            return fb.type_text(text);
        }
        Ok(())
    }

    fn send_shortcut(
        &mut self,
        modifiers: &[ModifierKind],
        keycode: KeyCode,
    ) -> Result<(), InputError> {
        if self.send_keysym_tap(keycode, modifiers) {
            return Ok(());
        }
        if let Some(ref mut fb) = self.fallback {
            return fb.send_shortcut(modifiers, keycode);
        }
        Ok(())
    }

    fn sync_modifiers(&mut self, depressed: u32, locked: u32) -> Result<(), InputError> {
        self.held_keys.sync_xkb_modifiers(depressed);
        if let Some(ref mut fb) = self.fallback {
            return fb.sync_modifiers(depressed, locked);
        }
        Ok(())
    }

    fn apply_layout(&mut self, layout: &LayoutDefinition) -> Result<(), InputError> {
        if let Some(ref mut fb) = self.fallback {
            return fb.apply_layout(layout);
        }
        Ok(())
    }

    fn set_system_keymap(&mut self, keymap: ActiveKeymap) {
        if let Some(ref mut fb) = self.fallback {
            fb.set_system_keymap(keymap);
        }
    }

    fn release_all(&mut self) -> Result<(), InputError> {
        self.release_held_im_keys();
        if let Some(ref mut fb) = self.fallback {
            fb.release_all()?;
        }
        Ok(())
    }

    fn has_held_keys(&self) -> bool {
        self.held_keys.has_held() || self.fallback.as_ref().is_some_and(|fb| fb.has_held_keys())
    }

    fn has_unaccounted_held_keys(&self, active_held: &[KeyCode]) -> bool {
        self.held_keys.has_unaccounted(active_held)
            || self
                .fallback
                .as_ref()
                .is_some_and(|fb| fb.has_unaccounted_held_keys(active_held))
    }

    fn watchdog_tick(
        &mut self,
        active_held: &[KeyCode],
        now: Instant,
    ) -> Result<usize, InputError> {
        let stale = self
            .held_keys
            .drain_stale_releases(active_held, now, STUCK_KEY_TIMEOUT);
        let im_count = stale.len();
        for ev in stale {
            self.emit_im_event(ev);
        }
        let fb_count = if let Some(ref mut fb) = self.fallback {
            fb.watchdog_tick(active_held, now)?
        } else {
            0
        };
        Ok(im_count + fb_count)
    }
}

impl Drop for WaylandInputMethodBackend {
    fn drop(&mut self) {
        self.deactivate();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum MockImOp {
        Keysym {
            sym: u32,
            state: u32,
            modifiers: u32,
        },
        Destroy,
    }

    #[derive(Clone, Default)]
    struct MockImLog(Arc<Mutex<Vec<MockImOp>>>);

    impl MockImLog {
        fn ops(&self) -> Vec<MockImOp> {
            self.0.lock().expect("lock log").clone()
        }
    }

    struct MockImContext {
        log: MockImLog,
    }

    impl ImContextSink for MockImContext {
        fn set_modifiers_map(&self, _map: Vec<u8>) {}

        fn commit_string(&self, _serial: u32, _text: String) {}

        fn keysym(&self, _serial: u32, _time: u32, sym: u32, state: u32, modifiers: u32) {
            self.log.0.lock().expect("lock log").push(MockImOp::Keysym {
                sym,
                state,
                modifiers,
            });
        }

        fn matches_wayland(&self, _ctx: &ZwpInputMethodContextV1) -> bool {
            false
        }

        fn destroy(self: Box<Self>) {
            self.log.0.lock().expect("lock log").push(MockImOp::Destroy);
        }
    }

    #[test]
    fn deactivate_releases_all_held_keysyms_once_and_clears_state() {
        let log = MockImLog::default();
        let mut im = WaylandInputMethodBackend::new(None);
        im.activate_sink(Box::new(MockImContext { log: log.clone() }));

        im.press_key(KeyCode::BACKSPACE).expect("press backspace");
        im.press_key(KeyCode::LEFT).expect("press left");
        assert!(im.has_held_keys());

        im.deactivate();
        assert!(!im.has_held_keys());

        let bs = KeyCode::BACKSPACE.to_x11_keysym().expect("bs sym");
        let left = KeyCode::LEFT.to_x11_keysym().expect("left sym");
        assert_eq!(
            log.ops(),
            vec![
                MockImOp::Keysym {
                    sym: bs,
                    state: 1,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: left,
                    state: 1,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: left,
                    state: 0,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: bs,
                    state: 0,
                    modifiers: 0,
                },
                MockImOp::Destroy,
            ]
        );

        // Repeated deactivate must be an idempotent no-op.
        let count_after_first = log.ops().len();
        im.deactivate();
        assert_eq!(log.ops().len(), count_after_first);
    }

    #[test]
    fn releasing_key_before_deactivate_prevents_double_release() {
        let log = MockImLog::default();
        let mut im = WaylandInputMethodBackend::new(None);
        im.activate_sink(Box::new(MockImContext { log: log.clone() }));

        im.press_key(KeyCode::BACKSPACE).expect("press backspace");
        im.press_key(KeyCode::LEFT).expect("press left");
        im.release_key(KeyCode::BACKSPACE)
            .expect("release backspace");
        im.deactivate();

        let bs = KeyCode::BACKSPACE.to_x11_keysym().expect("bs sym");
        let left = KeyCode::LEFT.to_x11_keysym().expect("left sym");
        assert_eq!(
            log.ops(),
            vec![
                MockImOp::Keysym {
                    sym: bs,
                    state: 1,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: left,
                    state: 1,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: bs,
                    state: 0,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: left,
                    state: 0,
                    modifiers: 0,
                },
                MockImOp::Destroy,
            ]
        );
    }

    #[test]
    fn release_all_activate_replacement_and_watchdog_release_held_im_keysyms() {
        let log1 = MockImLog::default();
        let mut im = WaylandInputMethodBackend::new(None);
        im.activate_sink(Box::new(MockImContext { log: log1.clone() }));

        // Sync Shift+Ctrl via XKB mask -> IM mask Shift (1<<0) | Control (1<<1) = 0b11.
        let xkb_shift_ctrl = ModifierKind::Shift.xkb_mask() | ModifierKind::Ctrl.xkb_mask();
        im.sync_modifiers(xkb_shift_ctrl, 0).expect("sync mods");
        im.press_key(KeyCode::A).expect("press a");
        im.release_all().expect("release_all");
        assert!(!im.has_held_keys());

        let sym_a = KeyCode::A.to_x11_keysym().expect("a sym");
        assert_eq!(
            log1.ops(),
            vec![
                MockImOp::Keysym {
                    sym: sym_a,
                    state: 1,
                    modifiers: 0b11,
                },
                MockImOp::Keysym {
                    sym: sym_a,
                    state: 0,
                    modifiers: 0b11,
                },
            ]
        );

        // Watchdog releases orphaned IM keys while preserving active_held keys.
        im.press_key(KeyCode::LEFT).expect("press left");
        im.press_key(KeyCode::RIGHT).expect("press right");
        let released = im
            .watchdog_tick(&[KeyCode::RIGHT], Instant::now() + Duration::from_secs(1))
            .expect("watchdog");
        assert_eq!(released, 1);
        assert!(im.has_held_keys());

        // Activating a new context releases remaining held keys on the old context before destroy.
        let log2 = MockImLog::default();
        im.activate_sink(Box::new(MockImContext { log: log2.clone() }));
        let sym_left = KeyCode::LEFT.to_x11_keysym().expect("left sym");
        let sym_right = KeyCode::RIGHT.to_x11_keysym().expect("right sym");
        assert_eq!(
            log1.ops(),
            vec![
                MockImOp::Keysym {
                    sym: sym_a,
                    state: 1,
                    modifiers: 0b11,
                },
                MockImOp::Keysym {
                    sym: sym_a,
                    state: 0,
                    modifiers: 0b11,
                },
                MockImOp::Keysym {
                    sym: sym_left,
                    state: 1,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: sym_right,
                    state: 1,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: sym_left,
                    state: 0,
                    modifiers: 0,
                },
                MockImOp::Keysym {
                    sym: sym_right,
                    state: 0,
                    modifiers: 0,
                },
                MockImOp::Destroy,
            ]
        );
        assert!(log2.ops().is_empty());
    }
}
