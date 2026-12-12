//! Pure-Rust Linux `/dev/uinput` backend with 250 ms stuck-key watchdog and release-all safety.

use std::collections::HashMap;
use std::time::Instant;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode as EvdevKeyCode};
use tracing::{debug, warn};
use wlboard_core::{KeyCode, LayoutDefinition};

use crate::input::keymap::ActiveKeymap;
use crate::input::{InputBackend, InputError, STUCK_KEY_TIMEOUT};

pub struct UInputBackend {
    device: VirtualDevice,
    pressed: HashMap<KeyCode, Instant>,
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
            pressed: HashMap::new(),
            system_keymap: None,
            layout_keymap: None,
        })
    }

    fn emit_key(&mut self, code: KeyCode, value: i32) -> Result<(), InputError> {
        let event = InputEvent::new(EventType::KEY.0, code.raw(), value);
        self.device.emit(&[event])?;
        Ok(())
    }
}

impl InputBackend for UInputBackend {
    fn name(&self) -> &'static str {
        "Linux uinput (/dev/uinput) + 250 ms watchdog"
    }

    fn press_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        self.emit_key(code, 1)?;
        self.pressed.insert(code, Instant::now());
        Ok(())
    }

    fn release_key(&mut self, code: KeyCode) -> Result<(), InputError> {
        self.emit_key(code, 0)?;
        self.pressed.remove(&code);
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
        let keys: Vec<KeyCode> = self.pressed.keys().copied().collect();
        for kc in keys {
            if let Err(err) = self.emit_key(kc, 0) {
                warn!("failed releasing key {:?} on uinput: {err}", kc);
            }
        }
        self.pressed.clear();
        Ok(())
    }

    fn has_held_keys(&self) -> bool {
        !self.pressed.is_empty()
    }

    fn has_unaccounted_held_keys(&self, active_held: &[KeyCode]) -> bool {
        self.pressed.keys().any(|kc| !active_held.contains(kc))
    }

    fn watchdog_tick(
        &mut self,
        active_held: &[KeyCode],
        now: Instant,
    ) -> Result<usize, InputError> {
        let stale: Vec<KeyCode> = self
            .pressed
            .iter()
            .filter(|(kc, since)| {
                !active_held.contains(kc) && now.duration_since(**since) >= STUCK_KEY_TIMEOUT
            })
            .map(|(kc, _)| *kc)
            .collect();
        let count = stale.len();
        for kc in stale {
            debug!("uinput watchdog releasing orphaned key {:?}", kc);
            self.release_key(kc)?;
        }
        Ok(count)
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
