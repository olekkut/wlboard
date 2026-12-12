//! JSON User Presets manager (`~/.config/wlboard/presets/*.json`).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::AppConfig;
use crate::theme::AppearanceSettings;

#[derive(Debug, Error)]
pub enum PresetError {
    #[error("preset name cannot be empty")]
    EmptyName,
    #[error("preset '{0}' not found")]
    NotFound(String),
    #[error("I/O error accessing preset: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid preset JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// A named user-saved appearance preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    pub appearance: AppearanceSettings,
}

/// Manages CRUD operations for user appearance presets on disk.
#[derive(Debug, Clone)]
pub struct PresetStore {
    dir: PathBuf,
}

impl PresetStore {
    #[must_use]
    pub fn default_store() -> Self {
        Self {
            dir: AppConfig::presets_dir(),
        }
    }

    #[must_use]
    pub fn with_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Convert a display name into a safe, portable lowercase ASCII slug without path separators.
    ///
    /// Preserves underscores so built-in panel IDs (`compact_tv`, `numpad_nav`, `shortcuts_media`)
    /// round-trip identically. Non-ASCII names receive a deterministic FNV-1a hex slug/suffix so
    /// distinct Unicode names remain non-empty, stable, and filesystem-safe.
    #[must_use]
    pub fn sanitize_slug(name: &str) -> String {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return String::new();
        }

        let mut slug = String::with_capacity(trimmed.len());
        let mut prev_dash = false;
        let mut has_non_ascii = false;
        for ch in trimmed.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                slug.push(ch.to_ascii_lowercase());
                prev_dash = false;
            } else if (ch.is_whitespace() || ch == '-') && !prev_dash && !slug.is_empty() {
                slug.push('-');
                prev_dash = true;
            } else if !ch.is_ascii() {
                has_non_ascii = true;
            }
        }
        let slug = slug.trim_end_matches('-');

        if has_non_ascii {
            let normalized = trimmed.to_lowercase();
            let hash = fnv1a_64(normalized.as_bytes());
            if slug.is_empty() {
                format!("item-{hash:016x}")
            } else {
                format!("{slug}-{hash:016x}")
            }
        } else {
            slug.to_owned()
        }
    }

    fn path_for_name(&self, name: &str) -> Result<PathBuf, PresetError> {
        let slug = Self::sanitize_slug(name);
        if slug.is_empty() {
            return Err(PresetError::EmptyName);
        }
        Ok(self.dir.join(format!("{slug}.json")))
    }

    /// List all saved user presets sorted alphabetically by display name.
    pub fn list(&self) -> Result<Vec<UserPreset>, PresetError> {
        if !self.dir.exists() {
            return Ok(Vec::new());
        }
        let mut items = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json")
                && let Ok(raw) = fs::read_to_string(&path)
                && let Ok(mut preset) = serde_json::from_str::<UserPreset>(&raw)
            {
                preset.appearance.clamp();
                items.push(preset);
            }
        }
        items.sort_by_key(|a| a.name.to_lowercase());
        Ok(items)
    }

    /// Save (create or overwrite) a user preset atomically.
    pub fn save(
        &self,
        name: &str,
        appearance: &AppearanceSettings,
    ) -> Result<UserPreset, PresetError> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err(PresetError::EmptyName);
        }
        let path = self.path_for_name(clean_name)?;

        let mut clamped = appearance.clone();
        clamped.clamp();
        let preset = UserPreset {
            name: clean_name.to_owned(),
            appearance: clamped,
        };
        let serialized = serde_json::to_string_pretty(&preset)?;
        crate::fs_util::atomic_write(&path, serialized.as_bytes())?;
        Ok(preset)
    }

    /// Load a single preset by display name.
    pub fn load(&self, name: &str) -> Result<UserPreset, PresetError> {
        let path = self.path_for_name(name)?;
        if !path.exists() {
            return Err(PresetError::NotFound(name.to_owned()));
        }
        let raw = fs::read_to_string(&path)?;
        let mut preset: UserPreset = serde_json::from_str(&raw)?;
        preset.appearance.clamp();
        Ok(preset)
    }

    /// Delete a saved preset by display name.
    pub fn delete(&self, name: &str) -> Result<(), PresetError> {
        let path = self.path_for_name(name)?;
        if !path.exists() {
            return Err(PresetError::NotFound(name.to_owned()));
        }
        fs::remove_file(&path)?;
        Ok(())
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Color;

    #[test]
    fn sanitizes_unsafe_preset_names() {
        assert_eq!(PresetStore::sanitize_slug("Midnight Cyan"), "midnight-cyan");
        assert_eq!(PresetStore::sanitize_slug("../../etc/passwd"), "etcpasswd");
        assert_eq!(
            PresetStore::sanitize_slug("  TV   High_Contrast! "),
            "tv-high_contrast"
        );
        assert_eq!(PresetStore::sanitize_slug("!!!"), "");
    }

    #[test]
    fn preset_crud_round_trip() {
        let dir = std::env::temp_dir().join(format!("wlboard_presets_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = PresetStore::with_dir(&dir);

        assert!(store.list().expect("empty list").is_empty());

        let mut app = AppearanceSettings::default();
        app.colors.window_bg = Color::rgb(0x0D, 0x13, 0x24);
        app.colors.accent = Color::rgb(0x0E, 0xA5, 0xE9);
        app.colors.window_outline = Color::rgb(0x38, 0xBD, 0xF8);

        store.save("Midnight Cyan", &app).expect("save preset");
        let list = store.list().expect("list presets");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Midnight Cyan");

        let loaded = store.load("Midnight Cyan").expect("load preset");
        assert_eq!(
            loaded.appearance.colors.accent,
            Color::rgb(0x0E, 0xA5, 0xE9)
        );

        store.delete("Midnight Cyan").expect("delete preset");
        assert!(store.list().expect("empty after delete").is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_slug_preserves_underscores_and_hashes_non_ascii_deterministically() {
        for builtin_id in ["standard", "compact_tv", "numpad_nav", "shortcuts_media"] {
            assert_eq!(PresetStore::sanitize_slug(builtin_id), builtin_id);
        }

        let unicode_names = [
            "Українська",
            "日本語",
            "العربية",
            "🎹",
            "🎨",
            "Українська 2",
            "Русский 2",
        ];
        let mut slugs = std::collections::HashSet::new();
        for name in unicode_names {
            let slug = PresetStore::sanitize_slug(name);
            assert!(
                !slug.is_empty(),
                "non-ASCII name {name:?} must produce a non-empty slug"
            );
            assert!(
                slug.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'),
                "slug {slug:?} for {name:?} must be filesystem-safe lowercase ASCII"
            );
            assert_eq!(
                PresetStore::sanitize_slug(name),
                slug,
                "slug for {name:?} must be deterministic"
            );
            assert_eq!(
                PresetStore::sanitize_slug(&slug),
                slug,
                "sanitize_slug must be idempotent for {slug:?}"
            );
            assert!(
                slugs.insert(slug.clone()),
                "distinct non-ASCII name {name:?} collided on slug {slug:?}"
            );
        }

        // Round-trip two distinct non-ASCII presets in PresetStore without colliding.
        let dir = std::env::temp_dir().join(format!(
            "wlboard_presets_unicode_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let store = PresetStore::with_dir(&dir);
        let app = AppearanceSettings::default();
        store.save("Українська", &app).expect("save Ukrainian");
        store.save("日本語", &app).expect("save Japanese");
        assert_eq!(store.list().expect("list unicode presets").len(), 2);
        assert_eq!(
            store.load("Українська").expect("load Ukrainian").name,
            "Українська"
        );
        assert_eq!(store.load("日本語").expect("load Japanese").name, "日本語");
        let _ = fs::remove_dir_all(&dir);
    }
}
