//! Embedded JSON keyboard layouts (EN/PL/UA/RU/AR), international layout catalog,
//! user JSON overrides, and the shared media control row.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::keycode::{IconId, KeyCode, KeyRole};

const EN_JSON: &str = include_str!("../layouts/en.json");
const PL_JSON: &str = include_str!("../layouts/pl.json");
const UK_JSON: &str = include_str!("../layouts/uk.json");
const RU_JSON: &str = include_str!("../layouts/ru.json");
const AR_JSON: &str = include_str!("../layouts/ar.json");

/// Default subset of languages enabled in the top Fast Language Switcher on first run.
pub const DEFAULT_VISIBLE_LAYOUT_CODES: &[&str] = &["en", "pl", "uk", "ru", "ar"];

/// Complete built-in international layout catalog (28 languages).
pub const BUILTIN_LAYOUT_CODES: &[&str] = &[
    "en", "gb", "pl", "uk", "ru", "ar", "de", "fr", "es", "it", "pt", "nl", "cs", "sk", "hu", "ro",
    "hr", "tr", "sv", "no", "da", "fi", "el", "bg", "be", "lt", "he", "fa",
];

#[derive(Debug, Error)]
pub enum LayoutError {
    #[error("failed to parse layout JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("unknown keycode name in layout: {0}")]
    UnknownKeyCode(String),
    #[error("failed to read layout file: {0}")]
    Io(#[from] std::io::Error),
}

/// Keyboard geometry style mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyboardStyle {
    #[default]
    Standard,
    CompactTv,
}

/// Active sub-page when in `CompactTv` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompactPage {
    #[default]
    Letters,
    SymbolsNav,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PairLabel {
    pub normal: String,
    pub shift: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CharKeyDef {
    pub code: String,
    pub normal: String,
    pub shift: String,
    #[serde(default)]
    pub altgr: Option<String>,
    #[serde(default)]
    pub altgr_shift: Option<String>,
}

/// Serializable JSON layout definition.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LayoutDefinition {
    pub code: String,
    pub short_label: String,
    pub display_name: String,
    pub xkb_name: String,
    #[serde(default)]
    pub is_rtl: bool,
    pub grave: PairLabel,
    pub digits_shift: Vec<String>,
    pub top_row: Vec<CharKeyDef>,
    pub home_row: Vec<CharKeyDef>,
    pub bottom_row: Vec<CharKeyDef>,
    pub compact_rows: Vec<Vec<String>>,
    #[serde(default)]
    pub altgr: HashMap<String, PairLabel>,
}

/// Action triggered when activating a rendered keycap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// Emit a physical Linux evdev keycode.
    Key(KeyCode),
    /// Toggle between `CompactPage::Letters` (`ABC`) and `CompactPage::SymbolsNav` (`123`).
    ToggleCompactPage,
}

/// True when `shift` is the distinct uppercase equivalent of `normal` (e.g. `a`/`A`, `ä`/`Ä`, `а`/`А`),
/// meaning CapsLock should toggle between `normal` and `shift`.
///
/// Excludes caseless scripts (Arabic, Hebrew), non-uppercase shift pairs (French `ù`/`%`,
/// Italian `è`/`é`), digits, and punctuation.
#[must_use]
pub fn is_case_pair(normal: &str, shift: &str) -> bool {
    !normal.is_empty() && normal != shift && shift == normal.to_uppercase()
}

/// A single keycap ready for layout geometry tiling and rendering.
#[derive(Debug, Clone)]
pub struct KeySpec {
    pub id: String,
    pub action: KeyAction,
    pub role: KeyRole,
    pub weight: f32,
    pub normal: String,
    pub shift: String,
    pub altgr: Option<String>,
    pub altgr_shift: Option<String>,
    pub icon: Option<IconId>,
    /// True if letters should obey CapsLock XOR Shift (vs Shift-only digits/symbols).
    pub is_alphabetic: bool,
    /// True if this key produces a diacritic/alternate symbol when AltGr is active.
    pub has_altgr: bool,
}

impl KeySpec {
    fn media(id: &str, code: KeyCode, label: &str, icon: IconId, weight: f32) -> Self {
        Self {
            id: id.to_owned(),
            action: KeyAction::Key(code),
            role: KeyRole::Media,
            weight,
            normal: label.to_owned(),
            shift: label.to_owned(),
            altgr: None,
            altgr_shift: None,
            icon: Some(icon),
            is_alphabetic: false,
            has_altgr: false,
        }
    }
}

/// System & Media controls strip shown when `show_media_row` is enabled.
#[must_use]
pub fn media_control_row() -> Vec<KeySpec> {
    vec![
        KeySpec::media(
            "KEY_BRIGHTNESSDOWN",
            KeyCode::BRIGHTNESSDOWN,
            "Bri-",
            IconId::BrightnessDown,
            1.0,
        ),
        KeySpec::media(
            "KEY_BRIGHTNESSUP",
            KeyCode::BRIGHTNESSUP,
            "Bri+",
            IconId::BrightnessUp,
            1.0,
        ),
        KeySpec::media(
            "KEY_PREVIOUSSONG",
            KeyCode::PREVIOUSSONG,
            "Prev",
            IconId::MediaPrev,
            1.0,
        ),
        KeySpec::media(
            "KEY_PLAYPAUSE",
            KeyCode::PLAYPAUSE,
            "Play",
            IconId::MediaPlayPause,
            1.15,
        ),
        KeySpec::media(
            "KEY_NEXTSONG",
            KeyCode::NEXTSONG,
            "Next",
            IconId::MediaNext,
            1.0,
        ),
        KeySpec::media("KEY_MUTE", KeyCode::MUTE, "Mute", IconId::AudioMute, 1.0),
        KeySpec::media(
            "KEY_VOLUMEDOWN",
            KeyCode::VOLUMEDOWN,
            "Vol-",
            IconId::AudioLow,
            1.0,
        ),
        KeySpec::media(
            "KEY_VOLUMEUP",
            KeyCode::VOLUMEUP,
            "Vol+",
            IconId::AudioHigh,
            1.0,
        ),
        KeySpec::media("KEY_SYSRQ", KeyCode::SYSRQ, "Shot", IconId::Screenshot, 1.0),
    ]
}

/// Registry holding built-in layouts and optional `~/.config/wlboard/layouts/*.json` overrides.
#[derive(Debug, Clone)]
pub struct LayoutRegistry {
    layouts: HashMap<String, LayoutDefinition>,
    order: Vec<String>,
}

impl Default for LayoutRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LayoutRegistry {
    /// Load all 28 built-in layouts (5 core JSON layouts + 23 extended international layouts).
    #[must_use]
    pub fn new() -> Self {
        let mut reg = Self {
            layouts: HashMap::new(),
            order: Vec::new(),
        };
        for raw in [EN_JSON, PL_JSON, UK_JSON, RU_JSON, AR_JSON] {
            let def: LayoutDefinition =
                serde_json::from_str(raw).expect("built-in layout JSON must be valid");
            reg.insert(def);
        }
        for def in crate::catalog::extended_builtin_layouts() {
            reg.insert(def);
        }
        reg
    }

    /// Load user JSON overrides from `~/.config/wlboard/layouts/*.json`.
    pub fn load_overrides_from(&mut self, dir: &Path) -> Result<usize, LayoutError> {
        if !dir.exists() {
            return Ok(0);
        }
        let mut count = 0usize;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                let raw = fs::read_to_string(&path)?;
                let def: LayoutDefinition = serde_json::from_str(&raw)?;
                self.insert(def);
                count += 1;
            }
        }
        Ok(count)
    }

    fn insert(&mut self, def: LayoutDefinition) {
        let code = def.code.to_lowercase();
        if !self.order.contains(&code) {
            self.order.push(code.clone());
        }
        self.layouts.insert(code, def);
    }

    /// Normalize external XKB/Plasma layout codes (e.g., `"ara"` -> `"ar"`, `"ua"` -> `"uk"`,
    /// `"us"` -> `"en"`, `"cz"` -> `"cs"`, `"se"` -> `"sv"`, `"dk"` -> `"da"`, `"gr"` -> `"el"`).
    #[must_use]
    pub fn normalize_code(&self, external: &str) -> Option<String> {
        let trimmed = external.trim().to_lowercase();
        let base = trimmed
            .split(['-', '_', '(', ':', ' '])
            .next()
            .unwrap_or("");
        let mapped = match base {
            "us" | "en" | "eng" => "en",
            "gb" | "en_gb" => "gb",
            "pl" | "pol" => "pl",
            "ua" | "uk" | "ukr" => "uk",
            "ru" | "rus" => "ru",
            "ar" | "ara" | "arb" => "ar",
            "de" | "deu" | "ger" => "de",
            "fr" | "fra" | "fre" => "fr",
            "es" | "spa" => "es",
            "it" | "ita" => "it",
            "pt" | "por" => "pt",
            "nl" | "nld" | "dut" => "nl",
            "cz" | "cs" | "ces" => "cs",
            "sk" | "slk" => "sk",
            "hu" | "hun" => "hu",
            "ro" | "ron" => "ro",
            "hr" | "hrv" => "hr",
            "tr" | "tur" => "tr",
            "se" | "sv" | "swe" => "sv",
            "no" | "nor" | "nb" => "no",
            "dk" | "da" | "dan" => "da",
            "fi" | "fin" => "fi",
            "gr" | "el" | "ell" => "el",
            "bg" | "bul" => "bg",
            "by" | "be" | "bel" => "be",
            "lt" | "lit" => "lt",
            "il" | "he" | "heb" => "he",
            "ir" | "fa" | "fas" => "fa",
            other => other,
        };
        if self.layouts.contains_key(mapped) {
            Some(mapped.to_owned())
        } else {
            None
        }
    }

    #[must_use]
    pub fn get(&self, code: &str) -> &LayoutDefinition {
        self.layouts
            .get(code)
            .or_else(|| self.layouts.get("en"))
            .expect("built-in 'en' layout must always exist")
    }

    #[must_use]
    pub fn available(&self) -> Vec<&LayoutDefinition> {
        self.order
            .iter()
            .filter_map(|code| self.layouts.get(code))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{
        GridKeyAction, ResolvedGridKey, build_compact_tv_panel, build_standard_panel,
    };

    #[test]
    fn loads_all_builtin_layouts() {
        let reg = LayoutRegistry::new();
        assert_eq!(reg.available().len(), BUILTIN_LAYOUT_CODES.len());
        assert_eq!(reg.available().len(), 28);
        assert_eq!(reg.get("en").short_label, "EN");
        assert_eq!(reg.get("gb").short_label, "UK");
        assert_eq!(reg.get("pl").short_label, "PL");
        assert_eq!(reg.get("uk").short_label, "UA");
        assert_eq!(reg.get("ru").short_label, "RU");
        assert_eq!(reg.get("ar").short_label, "AR");
        assert_eq!(reg.get("de").short_label, "DE");
        assert_eq!(reg.get("fr").short_label, "FR");
        assert_eq!(reg.get("el").short_label, "EL");
        assert!(reg.get("ar").is_rtl);
        assert!(reg.get("he").is_rtl);
        assert!(reg.get("fa").is_rtl);
    }

    #[test]
    fn normalizes_xkb_and_plasma_codes() {
        let reg = LayoutRegistry::new();
        assert_eq!(reg.normalize_code("ara"), Some("ar".to_owned()));
        assert_eq!(reg.normalize_code("ua"), Some("uk".to_owned()));
        assert_eq!(reg.normalize_code("us"), Some("en".to_owned()));
        assert_eq!(reg.normalize_code("gb"), Some("gb".to_owned()));
        assert_eq!(reg.normalize_code("pl(qwertz)"), Some("pl".to_owned()));
        assert_eq!(reg.normalize_code("ru"), Some("ru".to_owned()));
        assert_eq!(reg.normalize_code("cz"), Some("cs".to_owned()));
        assert_eq!(reg.normalize_code("gr"), Some("el".to_owned()));
        assert_eq!(reg.normalize_code("il"), Some("he".to_owned()));
        assert_eq!(reg.normalize_code("se"), Some("sv".to_owned()));
        assert_eq!(reg.normalize_code("nonexistent"), None);
    }

    #[test]
    fn polish_layout_marks_all_diacritic_altgr_keys() {
        let reg = LayoutRegistry::new();
        let pl = reg.get("pl");
        let panel = build_standard_panel();
        let resolved: Vec<_> = panel
            .keys
            .into_iter()
            .map(|k| ResolvedGridKey::resolve(k, pl))
            .collect();
        let altgr_keys: Vec<_> = resolved
            .iter()
            .filter(|k| k.has_altgr)
            .map(|k| (k.normal.as_str(), k.altgr.as_deref().unwrap_or("")))
            .collect();
        assert!(altgr_keys.contains(&("a", "ą")));
        assert!(altgr_keys.contains(&("c", "ć")));
        assert!(altgr_keys.contains(&("e", "ę")));
        assert!(altgr_keys.contains(&("l", "ł")));
        assert!(altgr_keys.contains(&("n", "ń")));
        assert!(altgr_keys.contains(&("o", "ó")));
        assert!(altgr_keys.contains(&("s", "ś")));
        assert!(altgr_keys.contains(&("x", "ź")));
        assert!(altgr_keys.contains(&("z", "ż")));
    }

    #[test]
    fn standard_panel_has_balanced_rows_and_resolves_all_builtin_layouts() {
        let reg = LayoutRegistry::new();
        let panel = build_standard_panel();
        assert!((panel.cols - 15.5).abs() < f32::EPSILON);
        assert!((panel.rows - 5.0).abs() < f32::EPSILON);

        for row_idx in 0..4 {
            let row_y = row_idx as f32;
            let row_width: f32 = panel
                .keys
                .iter()
                .filter(|k| (k.y - row_y).abs() < f32::EPSILON)
                .map(|k| k.w)
                .sum();
            assert!(
                (row_width - panel.cols).abs() < 0.01,
                "standard panel row {row_idx} has unbalanced width {row_width}"
            );
        }
        // Bottom row (row 4) spans the full 15.5u along its baseline (y + h == 5.0).
        let bottom_width: f32 = panel
            .keys
            .iter()
            .filter(|k| ((k.y + k.h) - panel.rows).abs() < f32::EPSILON)
            .map(|k| k.w)
            .sum();
        assert!(
            (bottom_width - panel.cols).abs() < 0.01,
            "standard panel bottom row has unbalanced baseline width {bottom_width}"
        );

        for code in BUILTIN_LAYOUT_CODES {
            let def = reg.get(code);
            assert_eq!(def.top_row.len(), 13, "top_row length mismatch for {code}");
            assert_eq!(
                def.home_row.len(),
                11,
                "home_row length mismatch for {code}"
            );
            assert_eq!(
                def.bottom_row.len(),
                10,
                "bottom_row length mismatch for {code}"
            );
            for k in def
                .top_row
                .iter()
                .chain(def.home_row.iter())
                .chain(def.bottom_row.iter())
            {
                assert!(
                    KeyCode::from_name(&k.code).is_some(),
                    "unknown keycode {} in layout {code}",
                    k.code
                );
            }
            for spec in &panel.keys {
                let resolved = ResolvedGridKey::resolve(spec.clone(), def);
                assert!(
                    !resolved.normal.is_empty(),
                    "empty resolved normal label for {} in {code}",
                    spec.id
                );
            }
        }
    }

    #[test]
    fn compact_tv_pages_include_toggle_and_all_letters() {
        let reg = LayoutRegistry::new();
        for code in BUILTIN_LAYOUT_CODES {
            let def = reg.get(code);
            let alpha = build_compact_tv_panel(def, CompactPage::Letters);
            assert!((alpha.rows - 4.0).abs() < f32::EPSILON);
            assert!(
                alpha
                    .keys
                    .iter()
                    .any(|k| k.action == GridKeyAction::ToggleCompactPage && k.label == "123"),
                "Compact TV alpha page missing 123 toggle for {code}"
            );
            for row in &def.compact_rows {
                for key_code in row {
                    let spec = alpha
                        .keys
                        .iter()
                        .find(|k| k.id == *key_code)
                        .unwrap_or_else(|| {
                            panic!("Compact TV alpha page missing {key_code} for {code}")
                        });
                    let resolved = ResolvedGridKey::resolve(spec.clone(), def);
                    assert!(
                        !resolved.normal.is_empty(),
                        "empty resolved compact letter {key_code} in {code}"
                    );
                }
            }

            let sym = build_compact_tv_panel(def, CompactPage::SymbolsNav);
            assert!((sym.rows - 4.0).abs() < f32::EPSILON);
            assert!(
                sym.keys
                    .iter()
                    .any(|k| k.action == GridKeyAction::ToggleCompactPage && k.label == "ABC"),
                "Compact TV symbols page missing ABC toggle for {code}"
            );
        }
    }
}
