//! Dynamic XKB keymap string generator from any `LayoutDefinition`
//! for Wayland `zwp_virtual_keyboard_v1` (Hyprland, Sway, wlroots compositors).

use std::collections::HashMap;
use std::fmt::Write as _;

use wlboard_core::{KeyCode, LayoutDefinition, is_case_pair};

/// Convert a single UTF-8 display string into an XKB keysym name (`UXXXX` or standard name).
fn label_to_xkb_sym(label: &str) -> String {
    // Handle multi-character Arabic lam-alef ligatures cleanly via standard Unicode isolated ligature keysyms.
    match label {
        "لا" => return "UFEFB".to_owned(),
        "لأ" => return "UFEF7".to_owned(),
        "لإ" => return "UFEF9".to_owned(),
        "لآ" => return "UFEF5".to_owned(),
        _ => {}
    }

    let Some(ch) = label.chars().next() else {
        return "NoSymbol".to_owned();
    };
    let code = ch as u32;
    if code < 0x20 {
        return "NoSymbol".to_owned();
    }
    format!("U{code:04X}")
}

/// Generate a complete, valid, standalone XKB v1 keymap for the given `LayoutDefinition`.
///
/// The resulting string is NUL-free and ready to be uploaded with a trailing `\0` byte
/// over `zwp_virtual_keyboard_v1::keymap`.
#[must_use]
pub fn build_xkb_keymap(layout: &LayoutDefinition) -> String {
    let mut out = String::with_capacity(8192);
    out.push_str(
        r#"xkb_keymap {
xkb_keycodes "wlboard_evdev" {
    minimum = 8;
    maximum = 255;
    <ESC>  = 9;
    <AE01> = 10; <AE02> = 11; <AE03> = 12; <AE04> = 13; <AE05> = 14; <AE06> = 15;
    <AE07> = 16; <AE08> = 17; <AE09> = 18; <AE10> = 19; <AE11> = 20; <AE12> = 21;
    <BKSP> = 22;
    <TAB>  = 23;
    <AD01> = 24; <AD02> = 25; <AD03> = 26; <AD04> = 27; <AD05> = 28; <AD06> = 29;
    <AD07> = 30; <AD08> = 31; <AD09> = 32; <AD10> = 33; <AD11> = 34; <AD12> = 35;
    <RTRN> = 36;
    <LCTL> = 37;
    <AC01> = 38; <AC02> = 39; <AC03> = 40; <AC04> = 41; <AC05> = 42; <AC06> = 43;
    <AC07> = 44; <AC08> = 45; <AC09> = 46; <AC10> = 47; <AC11> = 48;
    <TLDE> = 49;
    <LFSH> = 50;
    <BKSL> = 51;
    <AB01> = 52; <AB02> = 53; <AB03> = 54; <AB04> = 55; <AB05> = 56; <AB06> = 57;
    <AB07> = 58; <AB08> = 59; <AB09> = 60; <AB10> = 61;
    <RTSH> = 62;
    <KPMU> = 63;
    <LALT> = 64;
    <SPCE> = 65;
    <CAPS> = 66;
    <FK01> = 67; <FK02> = 68; <FK03> = 69; <FK04> = 70; <FK05> = 71; <FK06> = 72;
    <FK07> = 73; <FK08> = 74; <FK09> = 75; <FK10> = 76;
    <NMLK> = 77;
    <KP7>  = 79; <KP8>  = 80; <KP9>  = 81; <KPSU> = 82;
    <KP4>  = 83; <KP5>  = 84; <KP6>  = 85; <KPAD> = 86;
    <KP1>  = 87; <KP2>  = 88; <KP3>  = 89; <KP0>  = 90; <KPDL> = 91;
    <FK11> = 95; <FK12> = 96;
    <KPEN> = 104;
    <RCTL> = 105;
    <KPDV> = 106;
    <PRSC> = 107;
    <RALT> = 108;
    <HOME> = 110;
    <UP>   = 111;
    <PGUP> = 112;
    <LEFT> = 113;
    <RGHT> = 114;
    <END>  = 115;
    <DOWN> = 116;
    <PGDN> = 117;
    <INS>  = 118;
    <DELE> = 119;
    <MUTE> = 121;
    <VOL-> = 122;
    <VOL+> = 123;
    <LWIN> = 133;
    <I171> = 171;
    <I172> = 172;
    <I173> = 173;
    <I232> = 232;
    <I233> = 233;
};

xkb_types "wlboard_types" {
    virtual_modifiers LevelThree, Alt, Super, NumLock;
    type "ONE_LEVEL" {
        modifiers = none;
        level_name[Level1] = "Any";
    };
    type "TWO_LEVEL" {
        modifiers = Shift;
        map[Shift] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
    };
    type "ALPHABETIC" {
        modifiers = Shift+Lock;
        map[Shift] = Level2;
        map[Lock] = Level2;
        level_name[Level1] = "Base";
        level_name[Level2] = "Caps";
    };
    type "FOUR_LEVEL" {
        modifiers = Shift+LevelThree;
        map[Shift] = Level2;
        map[LevelThree] = Level3;
        map[Shift+LevelThree] = Level4;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
        level_name[Level3] = "AltGr";
        level_name[Level4] = "AltGr+Shift";
    };
    type "FOUR_LEVEL_SEMIALPHABETIC" {
        modifiers = Shift+Lock+LevelThree;
        map[Shift] = Level2;
        map[Lock] = Level2;
        map[LevelThree] = Level3;
        map[Shift+LevelThree] = Level4;
        map[Lock+LevelThree] = Level3;
        map[Shift+Lock+LevelThree] = Level4;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
        level_name[Level3] = "AltGr";
        level_name[Level4] = "AltGr+Shift";
    };
    type "FOUR_LEVEL_ALPHABETIC" {
        modifiers = Shift+Lock+LevelThree;
        map[Shift] = Level2;
        map[Lock] = Level2;
        map[LevelThree] = Level3;
        map[Shift+LevelThree] = Level4;
        map[Lock+LevelThree] = Level4;
        map[Shift+Lock+LevelThree] = Level3;
        level_name[Level1] = "Base";
        level_name[Level2] = "Shift";
        level_name[Level3] = "AltGr";
        level_name[Level4] = "AltGr+Shift";
    };
};

xkb_compatibility "wlboard_compat" {
    virtual_modifiers LevelThree, Alt, Super, NumLock;
    interpret Shift_L { action = SetMods(modifiers=Shift); };
    interpret Shift_R { action = SetMods(modifiers=Shift); };
    interpret Control_L { action = SetMods(modifiers=Control); };
    interpret Control_R { action = SetMods(modifiers=Control); };
    interpret Caps_Lock { action = LockMods(modifiers=Lock); };
    interpret Num_Lock {
        virtualModifier = NumLock;
        action = LockMods(modifiers=modMapMods);
    };
    interpret Alt_L {
        virtualModifier = Alt;
        action = SetMods(modifiers=modMapMods);
    };
    interpret Super_L {
        virtualModifier = Super;
        action = SetMods(modifiers=modMapMods);
    };
    interpret ISO_Level3_Shift {
        virtualModifier = LevelThree;
        action = SetMods(modifiers=modMapMods);
    };
};

xkb_symbols "wlboard_symbols" {
"#,
    );

    let _ = writeln!(
        out,
        "    name[group1] = \"{}\";",
        layout.display_name.replace('"', "")
    );

    // Grave key
    let _ = writeln!(
        out,
        "    key <TLDE> {{ type = \"TWO_LEVEL\", [ {}, {} ] }};",
        label_to_xkb_sym(&layout.grave.normal),
        label_to_xkb_sym(&layout.grave.shift)
    );

    // Digits 1..0 - =
    let digit_tags = [
        ("<AE01>", "1"),
        ("<AE02>", "2"),
        ("<AE03>", "3"),
        ("<AE04>", "4"),
        ("<AE05>", "5"),
        ("<AE06>", "6"),
        ("<AE07>", "7"),
        ("<AE08>", "8"),
        ("<AE09>", "9"),
        ("<AE10>", "0"),
        ("<AE11>", "-"),
        ("<AE12>", "="),
    ];
    for (idx, (tag, norm)) in digit_tags.iter().enumerate() {
        let sh = layout
            .digits_shift
            .get(idx)
            .map(String::as_str)
            .unwrap_or(norm);
        let _ = writeln!(
            out,
            "    key {tag} {{ type = \"TWO_LEVEL\", [ {}, {} ] }};",
            label_to_xkb_sym(norm),
            label_to_xkb_sym(sh)
        );
    }

    // Character keycode -> XKB tag lookup
    let tag_map = keycode_to_xkb_tag();
    for key in layout
        .top_row
        .iter()
        .chain(layout.home_row.iter())
        .chain(layout.bottom_row.iter())
    {
        let Some(kc) = KeyCode::from_name(&key.code) else {
            continue;
        };
        let Some(&tag) = tag_map.get(&kc) else {
            continue;
        };
        let altgr_override = layout.altgr.get(&key.code);
        let l1 = label_to_xkb_sym(&key.normal);
        let l2 = label_to_xkb_sym(&key.shift);
        let altgr_raw = key
            .altgr
            .as_deref()
            .or_else(|| altgr_override.map(|p| p.normal.as_str()));
        let altgr_shift_raw = key
            .altgr_shift
            .as_deref()
            .or_else(|| altgr_override.map(|p| p.shift.as_str()));
        let base_cased = is_case_pair(&key.normal, &key.shift);

        if let Some(raw_l3) = altgr_raw {
            let a3 = label_to_xkb_sym(raw_l3);
            let a4 = altgr_shift_raw
                .map(label_to_xkb_sym)
                .unwrap_or_else(|| a3.clone());
            let altgr_cased = altgr_shift_raw.is_some_and(|raw_l4| is_case_pair(raw_l3, raw_l4));
            let ktype = match (base_cased, altgr_cased) {
                (true, true) => "FOUR_LEVEL_ALPHABETIC",
                (true, false) => "FOUR_LEVEL_SEMIALPHABETIC",
                (false, _) => "FOUR_LEVEL",
            };
            let _ = writeln!(
                out,
                "    key {tag} {{ type = \"{ktype}\", [ {l1}, {l2}, {a3}, {a4} ] }};"
            );
        } else {
            let ktype = if base_cased {
                "ALPHABETIC"
            } else {
                "TWO_LEVEL"
            };
            let _ = writeln!(
                out,
                "    key {tag} {{ type = \"{ktype}\", [ {l1}, {l2} ] }};"
            );
        }
    }

    // Action, modifier, navigation, function, and media keys
    out.push_str(
        r#"    key <ESC>  { [ Escape ] };
    key <BKSP> { [ BackSpace ] };
    key <TAB>  { [ Tab ] };
    key <RTRN> { [ Return ] };
    key <SPCE> { [ space ] };
    key <LFSH> { [ Shift_L ] };
    key <RTSH> { [ Shift_R ] };
    key <LCTL> { [ Control_L ] };
    key <RCTL> { [ Control_R ] };
    key <CAPS> { [ Caps_Lock ] };
    key <LALT> { [ Alt_L ] };
    key <RALT> { [ ISO_Level3_Shift ] };
    key <LWIN> { [ Super_L ] };
    key <PRSC> { [ Print ] };
    key <HOME> { [ Home ] };
    key <UP>   { [ Up ] };
    key <PGUP> { [ Prior ] };
    key <LEFT> { [ Left ] };
    key <RGHT> { [ Right ] };
    key <END>  { [ End ] };
    key <DOWN> { [ Down ] };
    key <PGDN> { [ Next ] };
    key <INS>  { [ Insert ] };
    key <DELE> { [ Delete ] };
    key <FK01> { [ F1 ] };
    key <FK02> { [ F2 ] };
    key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] };
    key <FK05> { [ F5 ] };
    key <FK06> { [ F6 ] };
    key <FK07> { [ F7 ] };
    key <FK08> { [ F8 ] };
    key <FK09> { [ F9 ] };
    key <FK10> { [ F10 ] };
    key <FK11> { [ F11 ] };
    key <FK12> { [ F12 ] };
    key <NMLK> { [ Num_Lock ] };
    key <KPDV> { [ KP_Divide ] };
    key <KPMU> { [ KP_Multiply ] };
    key <KPSU> { [ KP_Subtract ] };
    key <KPAD> { [ KP_Add ] };
    key <KPEN> { [ KP_Enter ] };
    key <KP7>  { [ KP_7 ] };
    key <KP8>  { [ KP_8 ] };
    key <KP9>  { [ KP_9 ] };
    key <KP4>  { [ KP_4 ] };
    key <KP5>  { [ KP_5 ] };
    key <KP6>  { [ KP_6 ] };
    key <KP1>  { [ KP_1 ] };
    key <KP2>  { [ KP_2 ] };
    key <KP3>  { [ KP_3 ] };
    key <KP0>  { [ KP_0 ] };
    key <KPDL> { [ KP_Decimal ] };
    key <MUTE> { [ XF86AudioMute ] };
    key <VOL-> { [ XF86AudioLowerVolume ] };
    key <VOL+> { [ XF86AudioRaiseVolume ] };
    key <I171> { [ XF86AudioNext ] };
    key <I172> { [ XF86AudioPlay ] };
    key <I173> { [ XF86AudioPrev ] };
    key <I232> { [ XF86MonBrightnessDown ] };
    key <I233> { [ XF86MonBrightnessUp ] };

    modifier_map Shift   { <LFSH>, <RTSH> };
    modifier_map Lock    { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1    { <LALT> };
    modifier_map Mod2    { <NMLK> };
    modifier_map Mod4    { <LWIN> };
    modifier_map Mod5    { <RALT> };
};
};
"#,
    );

    out
}

fn keycode_to_xkb_tag() -> HashMap<KeyCode, &'static str> {
    HashMap::from([
        (KeyCode::Q, "<AD01>"),
        (KeyCode::W, "<AD02>"),
        (KeyCode::E, "<AD03>"),
        (KeyCode::R, "<AD04>"),
        (KeyCode::T, "<AD05>"),
        (KeyCode::Y, "<AD06>"),
        (KeyCode::U, "<AD07>"),
        (KeyCode::I, "<AD08>"),
        (KeyCode::O, "<AD09>"),
        (KeyCode::P, "<AD10>"),
        (KeyCode::LEFTBRACE, "<AD11>"),
        (KeyCode::RIGHTBRACE, "<AD12>"),
        (KeyCode::BACKSLASH, "<BKSL>"),
        (KeyCode::A, "<AC01>"),
        (KeyCode::S, "<AC02>"),
        (KeyCode::D, "<AC03>"),
        (KeyCode::F, "<AC04>"),
        (KeyCode::G, "<AC05>"),
        (KeyCode::H, "<AC06>"),
        (KeyCode::J, "<AC07>"),
        (KeyCode::K, "<AC08>"),
        (KeyCode::L, "<AC09>"),
        (KeyCode::SEMICOLON, "<AC10>"),
        (KeyCode::APOSTROPHE, "<AC11>"),
        (KeyCode::Z, "<AB01>"),
        (KeyCode::X, "<AB02>"),
        (KeyCode::C, "<AB03>"),
        (KeyCode::V, "<AB04>"),
        (KeyCode::B, "<AB05>"),
        (KeyCode::N, "<AB06>"),
        (KeyCode::M, "<AB07>"),
        (KeyCode::COMMA, "<AB08>"),
        (KeyCode::DOT, "<AB09>"),
        (KeyCode::SLASH, "<AB10>"),
    ])
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::Write;
    use std::process::{Command, Stdio};

    use wlboard_core::{
        BUILTIN_LAYOUT_CODES, GridKeyAction, KeyCode, LayoutRegistry, build_numpad_nav_panel,
    };

    use super::*;

    fn parse_xkb_keycodes(keymap: &str) -> HashMap<u16, String> {
        let start = keymap
            .find("xkb_keycodes")
            .expect("xkb_keycodes section must exist");
        let body_start = start + keymap[start..].find('{').expect("keycodes open brace") + 1;
        let body_end = body_start + keymap[body_start..].find("};").expect("keycodes close");
        let section = &keymap[body_start..body_end];

        let mut map = HashMap::new();
        for stmt in section.split(';') {
            let stmt = stmt.trim();
            if let Some((lhs, rhs)) = stmt.split_once('=') {
                let tag = lhs.trim();
                if tag.starts_with('<')
                    && tag.ends_with('>')
                    && let Ok(code) = rhs.trim().parse::<u16>()
                {
                    map.insert(code, tag.to_owned());
                }
            }
        }
        map
    }

    #[test]
    fn generated_xkb_keymap_maps_all_numpad_and_supported_keycodes() {
        let reg = LayoutRegistry::new();
        let keymap = build_xkb_keymap(reg.get("en"));
        let keycodes = parse_xkb_keycodes(&keymap);
        let symbols_start = keymap
            .find("xkb_symbols")
            .expect("xkb_symbols section must exist");
        let symbols_section = &keymap[symbols_start..];

        let expected_keypad = [
            (KeyCode::NUMLOCK, "<NMLK>", "Num_Lock"),
            (KeyCode::KPSLASH, "<KPDV>", "KP_Divide"),
            (KeyCode::KPASTERISK, "<KPMU>", "KP_Multiply"),
            (KeyCode::KPMINUS, "<KPSU>", "KP_Subtract"),
            (KeyCode::KPPLUS, "<KPAD>", "KP_Add"),
            (KeyCode::KPENTER, "<KPEN>", "KP_Enter"),
            (KeyCode::KP7, "<KP7>", "KP_7"),
            (KeyCode::KP8, "<KP8>", "KP_8"),
            (KeyCode::KP9, "<KP9>", "KP_9"),
            (KeyCode::KP4, "<KP4>", "KP_4"),
            (KeyCode::KP5, "<KP5>", "KP_5"),
            (KeyCode::KP6, "<KP6>", "KP_6"),
            (KeyCode::KP1, "<KP1>", "KP_1"),
            (KeyCode::KP2, "<KP2>", "KP_2"),
            (KeyCode::KP3, "<KP3>", "KP_3"),
            (KeyCode::KP0, "<KP0>", "KP_0"),
            (KeyCode::KPDOT, "<KPDL>", "KP_Decimal"),
        ];

        for (kc, expected_tag, expected_sym) in expected_keypad {
            let xkb_code = kc.raw() + 8;
            assert_eq!(
                keycodes.get(&xkb_code).map(String::as_str),
                Some(expected_tag),
                "missing or mismatched xkb_keycodes entry for {kc:?} (XKB {xkb_code})"
            );
            let has_mapping = symbols_section.lines().any(|line| {
                line.contains(&format!("key {expected_tag}"))
                    && line.contains(&format!("[ {expected_sym} ]"))
            });
            assert!(
                has_mapping,
                "missing xkb_symbols mapping {expected_tag} -> {expected_sym}"
            );
        }

        // Every keycode used by the Numpad & Nav panel and every supported evdev keycode
        // must have both an xkb_keycodes entry (evdev + 8) and a symbol mapping.
        let numpad = build_numpad_nav_panel();
        for key in &numpad.keys {
            let kc = match key.action {
                GridKeyAction::FixedKey { keycode }
                | GridKeyAction::LayoutKey { keycode }
                | GridKeyAction::Shortcut { keycode, .. } => Some(keycode),
                _ => None,
            };
            if let Some(kc) = kc {
                let xkb_code = kc.raw() + 8;
                let tag = keycodes
                    .get(&xkb_code)
                    .unwrap_or_else(|| panic!("numpad key {} missing XKB code {xkb_code}", key.id));
                assert!(
                    symbols_section.contains(&format!("key {tag}")),
                    "numpad key {} tag {tag} missing from xkb_symbols",
                    key.id
                );
            }
        }

        for &kc in KeyCode::all_supported() {
            let xkb_code = kc.raw() + 8;
            let tag = keycodes
                .get(&xkb_code)
                .unwrap_or_else(|| panic!("supported keycode {kc:?} missing XKB code {xkb_code}"));
            assert!(
                symbols_section.contains(&format!("key {tag}")),
                "supported keycode {kc:?} tag {tag} missing from xkb_symbols"
            );
        }

        assert!(symbols_section.contains("modifier_map Mod2"));
    }

    #[test]
    fn xkb_keymap_uses_two_level_for_caseless_and_non_case_paired_keys() {
        let reg = LayoutRegistry::new();

        let key_line = |layout: &str, tag: &str| -> String {
            let keymap = build_xkb_keymap(reg.get(layout));
            let symbols_start = keymap.find("xkb_symbols").expect("xkb_symbols");
            keymap[symbols_start..]
                .lines()
                .find(|l| l.contains(&format!("key {tag}")))
                .unwrap_or_else(|| panic!("missing key {tag} in {layout}"))
                .to_owned()
        };

        // Caseless scripts and non-case-paired keys must NOT be ALPHABETIC (CapsLock-sensitive).
        assert!(
            key_line("ar", "<AD01>").contains("\"TWO_LEVEL\""),
            "Arabic KEY_Q must be TWO_LEVEL, got: {}",
            key_line("ar", "<AD01>")
        );
        assert!(
            key_line("he", "<AD03>").contains("\"FOUR_LEVEL\""),
            "Hebrew KEY_E (with AltGr €) must be FOUR_LEVEL, got: {}",
            key_line("he", "<AD03>")
        );
        assert!(
            key_line("he", "<AD04>").contains("\"TWO_LEVEL\""),
            "Hebrew KEY_R must be TWO_LEVEL, got: {}",
            key_line("he", "<AD04>")
        );
        assert!(
            key_line("fr", "<AC11>").contains("\"TWO_LEVEL\""),
            "French ù/% must be TWO_LEVEL, got: {}",
            key_line("fr", "<AC11>")
        );

        // True case pairs must stay ALPHABETIC (or FOUR_LEVEL_ALPHABETIC / FOUR_LEVEL_SEMIALPHABETIC).
        assert!(key_line("en", "<AC01>").contains("\"ALPHABETIC\""));
        assert!(key_line("uk", "<AC01>").contains("\"ALPHABETIC\""));
        assert!(key_line("pl", "<AC01>").contains("\"FOUR_LEVEL_ALPHABETIC\""));
        assert!(key_line("de", "<AD01>").contains("\"FOUR_LEVEL_SEMIALPHABETIC\""));
    }

    #[test]
    fn xkbcomp_preserves_keypad_keycodes_and_symbols() {
        let has_xkbcomp = Command::new("xkbcomp").arg("-version").output().is_ok();
        if !has_xkbcomp {
            return;
        }

        let reg = LayoutRegistry::new();
        let keymap = build_xkb_keymap(reg.get("en"));
        let mut child = Command::new("xkbcomp")
            .args(["-w", "0", "-xkb", "-", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn xkbcomp");
        child
            .stdin
            .as_mut()
            .expect("stdin")
            .write_all(keymap.as_bytes())
            .expect("write keymap");
        let out = child.wait_with_output().expect("wait xkbcomp");
        assert!(
            out.status.success(),
            "xkbcomp -xkb failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let compiled = String::from_utf8_lossy(&out.stdout);
        for sym in [
            "Num_Lock",
            "KP_Divide",
            "KP_Multiply",
            "KP_Subtract",
            "KP_Add",
            "KP_Enter",
            "KP_0",
            "KP_1",
            "KP_2",
            "KP_3",
            "KP_4",
            "KP_5",
            "KP_6",
            "KP_7",
            "KP_8",
            "KP_9",
            "KP_Decimal",
        ] {
            assert!(
                compiled.contains(sym),
                "compiled XKB output missing keypad keysym {sym}"
            );
        }
    }

    #[test]
    fn generated_xkb_keymaps_compile_with_xkbcomp() {
        let reg = LayoutRegistry::new();
        let has_xkbcomp = Command::new("xkbcomp").arg("-version").output().is_ok();
        for code in BUILTIN_LAYOUT_CODES {
            let keymap = build_xkb_keymap(reg.get(code));
            assert!(keymap.contains("xkb_keymap"));
            assert!(!keymap.contains('\0'));

            if has_xkbcomp {
                let out_path = std::env::temp_dir().join(format!(
                    "wlboard_xkb_test_{}_{code}.xkm",
                    std::process::id()
                ));
                let mut child = Command::new("xkbcomp")
                    .args(["-w", "0", "-"])
                    .arg(&out_path)
                    .stdin(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("spawn xkbcomp");
                child
                    .stdin
                    .as_mut()
                    .expect("stdin")
                    .write_all(keymap.as_bytes())
                    .expect("write keymap");
                let out = child.wait_with_output().expect("wait xkbcomp");
                let _ = std::fs::remove_file(&out_path);
                assert!(
                    out.status.success(),
                    "xkbcomp failed for {code}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
        }
    }
}
