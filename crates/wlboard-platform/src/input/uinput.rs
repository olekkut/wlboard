//! Pure-Rust Linux `/dev/uinput` backend with 250 ms stuck-key watchdog and release-all safety.

use std::time::Instant;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode as EvdevKeyCode};
use tracing::{debug, warn};
use wlboard_core::{KeyCode, LayoutDefinition};

use crate::input::keymap::ActiveKeymap;
use crate::input::{HeldKeyWatchdog, InputBackend, InputError};

pub struct UInputBackend {
    device: VirtualDevice,
    pressed: HeldKeyWatchdog,
    system_keymap: Option<ActiveKeymap>,
    layout_keymap: Option<ActiveKeymap>,
}

impl UInputBackend {
    /// Open `/dev/uinput` and create a virtual keyboard supporting all standard, nav, numpad, and media keys.
    pub fn open() -> Result<Self, InputError> {
        let mut keys = AttributeSet::<EvdevKeyCode>::new();
        for kc in KeyCode::all_supported() {
            keys.insert(EvdevKeyCode::new(kc.raw()));
        }
        let device = VirtualDevice::builder()?
            .name("wlboard Virtual Keyboard")
            .with_keys(&keys)?
            .build()?;

        Ok(Self {
            device,
            pressed: HeldKeyWatchdog::new(),
            system_keymap: None,
            layout_keymap: None,
        })
    }

    fn emit_key_on(
        device: &mut VirtualDevice,
        code: KeyCode,
        value: i32,
    ) -> Result<(), InputError> {
        let event = InputEvent::new(EventType::KEY.0, code.raw(), value);
        device.emit(&[event])?;
        Ok(())
    }

    fn emit_key(&mut self, code: KeyCode, value: i32) -> Result<(), InputError> {
        Self::emit_key_on(&mut self.device, code, value)
    }
}

impl InputBackend for UInputBackend {
    fn name(&self) -> &'static str {
        "Linux uinput (/dev/uinput) + 250 ms watchdog"
    }

    fn press_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        self.emit_key(code, 1)?;
        self.pressed.record_press(code, Instant::now());
        Ok(())
    }

    fn release_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        self.emit_key(code, 0)?;
        self.pressed.record_release(code);
        Ok(())
    }

    fn apply_layout(&mut self, layout: &LayoutDefinition) -> Result<(), InputError> {
        self.layout_keymap = Some(ActiveKeymap::from_layout(layout));
        Ok(())
    }

    fn active_keymap(&self) -> Option<&ActiveKeymap> {
        self.system_keymap
            .as_ref()
            .filter(|km| !km.is_empty())
            .or(self.layout_keymap.as_ref())
    }

    fn set_system_keymap(&mut self, keymap: ActiveKeymap) {
        if !keymap.is_empty() {
            self.system_keymap = Some(keymap);
        }
    }

    fn release_all(&mut self) -> Result<(), InputError> {
        for kc in self.pressed.all_held() {
            if let Err(err) = self.emit_key(kc, 0) {
                warn!("failed releasing key {:?} on uinput: {err}", kc);
            }
        }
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
            device, pressed, ..
        } = self;
        pressed.release_stale(active_held, now, |kc| {
            debug!("uinput watchdog releasing orphaned key {:?}", kc);
            Self::emit_key_on(device, kc, 0)
        })
    }
}

impl Drop for UInputBackend {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    fn collect_rules_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries =
            fs::read_dir(dir).unwrap_or_else(|e| panic!("failed reading {}: {e}", dir.display()));
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                collect_rules_files(&path, out);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rules") {
                out.push(path);
            }
        }
    }

    #[test]
    fn packaged_uinput_udev_rules_use_uaccess_only_without_input_group_or_broad_mode() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace root");
        let packaging_dir = workspace_root.join("packaging");
        let canonical_rule = packaging_dir.join("deb/70-wlboard-uinput.rules");
        assert!(
            canonical_rule.is_file(),
            "expected udev rule at {}",
            canonical_rule.display()
        );

        let mut rules_files = Vec::new();
        collect_rules_files(&packaging_dir, &mut rules_files);
        rules_files.sort();
        assert!(
            rules_files.contains(&canonical_rule),
            "canonical udev rule missing from discovered rules: {rules_files:?}"
        );

        for rule_path in rules_files {
            let content = fs::read_to_string(&rule_path)
                .unwrap_or_else(|e| panic!("failed reading {}: {e}", rule_path.display()));
            let active_lines: Vec<&str> = content
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect();
            assert!(
                !active_lines.is_empty(),
                "udev rule file {} must contain at least one rule",
                rule_path.display()
            );

            let mut saw_uinput_uaccess = false;
            for line in active_lines {
                let tokens: Vec<&str> = line.split(',').map(str::trim).collect();
                assert!(
                    !tokens.iter().any(|t| t.starts_with("GROUP=")),
                    "udev rule {} must not set GROUP= (found in `{line}`)",
                    rule_path.display()
                );
                assert!(
                    !tokens.iter().any(|t| t.starts_with("GROUP+=")),
                    "udev rule {} must not append GROUP+= (found in `{line}`)",
                    rule_path.display()
                );
                assert!(
                    !tokens.iter().any(|t| t.starts_with("MODE=")),
                    "udev rule {} must not override MODE= (found in `{line}`)",
                    rule_path.display()
                );
                assert!(
                    !line.contains("0660"),
                    "udev rule {} must not contain MODE 0660 (found in `{line}`)",
                    rule_path.display()
                );
                if tokens.contains(&r#"KERNEL=="uinput""#)
                    && tokens.contains(&r#"SUBSYSTEM=="misc""#)
                    && tokens.contains(&r#"TAG+="uaccess""#)
                {
                    saw_uinput_uaccess = true;
                }
            }

            assert!(
                saw_uinput_uaccess,
                "udev rule {} must grant /dev/uinput access via TAG+=\"uaccess\"",
                rule_path.display()
            );
        }
    }
}
