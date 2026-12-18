use std::fs;
use std::path::PathBuf;

use tiny_skia::Pixmap;
use wlboard_core::{AppConfig, Color, KeyCode, KeyboardState, PanelStore, Point, PresetStore};
use wlboard_platform::ActiveKeymap;

use crate::canvas::UiRenderer;

use super::*;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const DE_XKB: &str = r#"
xkb_keymap {
xkb_keycodes "evdev" {
    <AD06> = 29; <AD11> = 34; <AB01> = 52; <AE12> = 21;
};
xkb_symbols "pc+de" {
    key <AD06> { symbols[Group1]= [ z, Z ] };
    key <AD11> { symbols[Group1]= [ udiaeresis, Udiaeresis ] };
    key <AB01> { symbols[Group1]= [ y, Y ] };
    key <AE12> { symbols[Group1]= [ dead_acute, dead_grave ] };
};
};
"#;

const FR_XKB: &str = r#"
xkb_keymap {
xkb_keycodes "evdev" {
    <AE01> = 10; <AE02> = 11; <AD01> = 24; <AD02> = 25; <AC01> = 38; <AB01> = 52;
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

#[test]
fn settings_text_fields_decode_german_qwertz_french_azerty_and_us_fallback() {
    let dir = std::env::temp_dir().join(format!(
        "wlboard_settings_keymap_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _cleanup = TempDirGuard(dir.clone());
    let preset_store = PresetStore::with_dir(dir.join("presets"));
    let panel_store = PanelStore::with_dir(dir.join("panels"));
    let mut state = KeyboardState::new(AppConfig::default(), &preset_store, &panel_store);
    let mut view = SettingsView::new(&state.config.appearance);

    // 1. German QWERTZ in PresetName: physical Y->z, Z->y, LEFTBRACE->ü, dead key ignored.
    let de = ActiveKeymap::from_xkb_keymap(DE_XKB);
    view.focused_field = Some(FocusedField::PresetName);
    view.preset_name_input.clear();
    for (kc, shift) in [
        (KeyCode::Y, false),
        (KeyCode::Z, false),
        (KeyCode::LEFTBRACE, false),
        (KeyCode::EQUAL, false), // dead_acute in DE must NOT fall back to US '='
    ] {
        let ev = KeyInputEvent {
            code: kc,
            shift,
            ctrl: false,
            text: KeyText::from_keymap(Some(&de), kc, shift, false, false),
            clipboard_text: None,
        };
        let _ = view.handle_key_event(ev, &mut state, &preset_store);
    }
    assert_eq!(view.preset_name_input, "zyü");

    // 2. French AZERTY in PresetName + HexColor + Ctrl+A on physical KeyCode::Q ('a').
    let fr = ActiveKeymap::from_xkb_keymap(FR_XKB);
    // Ctrl+A on AZERTY is physical KeyCode::Q -> selects all and replaces on next key!
    let ctrl_a = KeyInputEvent {
        code: KeyCode::Q,
        shift: false,
        ctrl: true,
        text: KeyText::from_keymap(Some(&fr), KeyCode::Q, false, false, false),
        clipboard_text: None,
    };
    assert_eq!(
        view.handle_key_event(ctrl_a, &mut state, &preset_store),
        SettingsAction::Redraw
    );
    assert!(view.selection_all);

    for (kc, shift) in [
        (KeyCode::Q, false),     // a
        (KeyCode::A, false),     // q
        (KeyCode::Z, false),     // w
        (KeyCode::W, false),     // z
        (KeyCode::KEY_2, false), // é
        (KeyCode::KEY_1, true),  // 1
    ] {
        let ev = KeyInputEvent {
            code: kc,
            shift,
            ctrl: false,
            text: KeyText::from_keymap(Some(&fr), kc, shift, false, false),
            clipboard_text: None,
        };
        let _ = view.handle_key_event(ev, &mut state, &preset_store);
    }
    assert_eq!(view.preset_name_input, "aqwzé1");

    // HexColor on French AZERTY: Shift+KEY_1 produces '1', physical Q produces 'a' -> 'A'.
    view.focused_field = Some(FocusedField::HexColor);
    view.hex_input = "#".to_owned();
    for (kc, shift) in [
        (KeyCode::KEY_1, true),
        (KeyCode::Q, false),
        (KeyCode::KEY_2, true),
    ] {
        let ev = KeyInputEvent {
            code: kc,
            shift,
            ctrl: false,
            text: KeyText::from_keymap(Some(&fr), kc, shift, false, false),
            clipboard_text: None,
        };
        let _ = view.handle_key_event(ev, &mut state, &preset_store);
    }
    assert_eq!(view.hex_input, "#1A2");

    // 3. FallbackUs when no keymap is present: physical Y->y, Z->z.
    view.focused_field = Some(FocusedField::PresetName);
    view.preset_name_input.clear();
    for kc in [KeyCode::Y, KeyCode::Z] {
        let ev = KeyInputEvent {
            code: kc,
            shift: false,
            ctrl: false,
            text: KeyText::from_keymap(None, kc, false, false, false),
            clipboard_text: None,
        };
        let _ = view.handle_key_event(ev, &mut state, &preset_store);
    }
    assert_eq!(view.preset_name_input, "yz");
}

#[test]
fn settings_text_fields_share_cursor_selection_clipboard_and_escape_revert() {
    let dir = std::env::temp_dir().join(format!(
        "wlboard_settings_tf_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _cleanup = TempDirGuard(dir.clone());
    let preset_store = PresetStore::with_dir(dir.join("presets"));
    let panel_store = PanelStore::with_dir(dir.join("panels"));
    let mut state = KeyboardState::new(AppConfig::default(), &preset_store, &panel_store);
    let mut view = SettingsView::new(&state.config.appearance);

    // 1. PresetName: cursor navigation + Shift+Left selection + Cut/Paste + Escape revert.
    view.preset_name_input = "Midnight".to_owned();
    view.focus_field(FocusedField::PresetName);
    for _ in 0..5 {
        assert_eq!(
            view.handle_key_input(KeyCode::LEFT, true, false, None, &mut state, &preset_store),
            SettingsAction::Redraw
        );
    }
    assert_eq!(
        view.handle_key_input(KeyCode::X, false, true, None, &mut state, &preset_store),
        SettingsAction::CopyText("night".to_owned())
    );
    assert_eq!(view.preset_name_input, "Mid");
    assert_eq!(
        view.handle_key_input(
            KeyCode::V,
            false,
            true,
            Some("day"),
            &mut state,
            &preset_store
        ),
        SettingsAction::Redraw
    );
    assert_eq!(view.preset_name_input, "Midday");
    // Escape reverts back to original "Midnight" and clears focus.
    assert_eq!(
        view.handle_key_input(KeyCode::ESC, false, false, None, &mut state, &preset_store),
        SettingsAction::Redraw
    );
    assert_eq!(view.focused_field, None);
    assert_eq!(view.preset_name_input, "Midnight");

    // 2. HexColor: paste full hex applies config; incomplete draft reverts on Escape.
    view.focus_field(FocusedField::HexColor);
    assert_eq!(
        view.handle_key_input(
            KeyCode::V,
            false,
            true,
            Some("#1e88e5"),
            &mut state,
            &preset_store
        ),
        SettingsAction::ConfigChanged
    );
    assert_eq!(view.hex_input, "#1E88E5");
    assert_eq!(
        state.config.appearance.colors.get(view.selected_slot),
        Color::rgb(0x1E, 0x88, 0xE5)
    );
    // Deleting two digits and pressing Escape reverts to the last applied color "#1E88E5".
    view.handle_key_input(
        KeyCode::BACKSPACE,
        false,
        false,
        None,
        &mut state,
        &preset_store,
    );
    view.handle_key_input(
        KeyCode::BACKSPACE,
        false,
        false,
        None,
        &mut state,
        &preset_store,
    );
    assert_eq!(view.hex_input, "#1E88");
    view.handle_key_input(KeyCode::ESC, false, false, None, &mut state, &preset_store);
    assert_eq!(view.hex_input, "#1E88E5");
}

#[test]
fn renders_all_settings_tabs_and_language_picker_with_interactive_hits() {
    let dir = std::env::temp_dir().join(format!(
        "wlboard_settings_tabs_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _cleanup = TempDirGuard(dir.clone());
    let preset_store = PresetStore::with_dir(dir.join("presets"));
    let panel_store = PanelStore::with_dir(dir.join("panels"));
    let mut state = KeyboardState::new(AppConfig::default(), &preset_store, &panel_store);
    let mut renderer = UiRenderer::new();
    let mut view = SettingsView::new(&state.config.appearance);
    let mut pixmap =
        Pixmap::new(SETTINGS_DEFAULT_WIDTH, SETTINGS_DEFAULT_HEIGHT).expect("valid pixmap");

    // Appearance tab
    view.tab = SettingsTab::Appearance;
    view.render(&mut renderer, &mut pixmap, &state, 1.0);
    assert!(pixmap.data().iter().any(|&b| b > 0));
    assert!(
        view.hits
            .iter()
            .any(|(_, h)| matches!(h, ControlHit::ResetDefaults))
    );

    // Sizes tab
    view.tab = SettingsTab::Sizes;
    view.render(&mut renderer, &mut pixmap, &state, 1.0);
    assert!(
        view.hits
            .iter()
            .any(|(_, h)| matches!(h, ControlHit::ResetSizes))
    );

    // Layout tab (single-row language cards)
    view.tab = SettingsTab::Layout;
    view.render(&mut renderer, &mut pixmap, &state, 1.0);
    let add_lang_rect = view
        .hits
        .iter()
        .find_map(|(r, h)| matches!(h, ControlHit::OpenLangPicker).then_some(*r))
        .expect("Add Language button hit rect");

    // Clicking Add Language opens the searchable language picker overlay
    let action = view.pointer_down(
        Point::new(
            add_lang_rect.x + add_lang_rect.w * 0.5,
            add_lang_rect.y + add_lang_rect.h * 0.5,
        ),
        &mut state,
        &preset_store,
    );
    assert_eq!(action, SettingsAction::Redraw);
    assert!(view.lang_picker_open);
    view.render(&mut renderer, &mut pixmap, &state, 1.0);
    assert!(
        view.hits
            .iter()
            .any(|(_, h)| matches!(h, ControlHit::CloseLangPicker))
    );
    assert!(
        view.hits
            .iter()
            .any(|(_, h)| matches!(h, ControlHit::LangPickerToggle(_)))
    );

    // Layout tab compact 2-row grid (> 6 visible languages)
    view.lang_picker_open = false;
    state.config.layout.visible_languages = vec![
        "en".to_owned(),
        "pl".to_owned(),
        "de".to_owned(),
        "fr".to_owned(),
        "es".to_owned(),
        "it".to_owned(),
        "uk".to_owned(),
    ];
    view.render(&mut renderer, &mut pixmap, &state, 1.0);
    assert!(
        view.hits
            .iter()
            .any(|(_, h)| matches!(h, ControlHit::LayoutCard(c) if c == "uk"))
    );

    // Behavior / System tab
    view.tab = SettingsTab::Behavior;
    view.render(&mut renderer, &mut pixmap, &state, 1.0);
    assert!(
        view.hits
            .iter()
            .any(|(_, h)| matches!(h, ControlHit::QuitButton))
    );
}
