//! Strongly-typed Linux evdev keycodes, ASCII/keysym conversions, and key role classifications.

use serde::{Deserialize, Serialize};

/// Linux evdev keycode matching `<linux/input-event-codes.h>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyCode(pub u16);

macro_rules! define_keycodes {
    ($( $const_name:ident => ($code:expr, $evdev_name:literal, $short_name:literal) ),* $(,)?) => {
        impl KeyCode {
            $(
                pub const $const_name: Self = Self($code);
            )*

            /// Raw Linux evdev scan code.
            #[must_use]
            pub const fn raw(self) -> u16 {
                self.0
            }

            /// Resolve a supported `KeyCode` from a raw Linux evdev scan code.
            #[must_use]
            pub const fn from_u16(code: u16) -> Option<Self> {
                match code {
                    $( $code => Some(Self::$const_name), )*
                    _ => None,
                }
            }

            /// Standard `KEY_*` evdev name for this keycode, if supported.
            #[must_use]
            pub const fn name(self) -> Option<&'static str> {
                match self {
                    $( Self::$const_name => Some($evdev_name), )*
                    _ => None,
                }
            }

            /// Resolve a standard `KEY_*` name from a JSON layout file.
            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                Some(match name {
                    $( $evdev_name => Self::$const_name, )*
                    _ => return None,
                })
            }

            /// Human-readable short key name shown in the Panel Editor Inspector.
            #[must_use]
            pub const fn short_name(self) -> &'static str {
                match self {
                    $( Self::$const_name => $short_name, )*
                    _ => "Key",
                }
            }

            /// Complete set of evdev keycodes registered on a virtual uinput device.
            #[must_use]
            pub const fn all_supported() -> &'static [Self] {
                &[
                    $( Self::$const_name, )*
                ]
            }
        }
    };
}

define_keycodes! {
    ESC => (1, "KEY_ESC", "ESC"),
    KEY_1 => (2, "KEY_1", "1"),
    KEY_2 => (3, "KEY_2", "2"),
    KEY_3 => (4, "KEY_3", "3"),
    KEY_4 => (5, "KEY_4", "4"),
    KEY_5 => (6, "KEY_5", "5"),
    KEY_6 => (7, "KEY_6", "6"),
    KEY_7 => (8, "KEY_7", "7"),
    KEY_8 => (9, "KEY_8", "8"),
    KEY_9 => (10, "KEY_9", "9"),
    KEY_0 => (11, "KEY_0", "0"),
    MINUS => (12, "KEY_MINUS", "-"),
    EQUAL => (13, "KEY_EQUAL", "="),
    BACKSPACE => (14, "KEY_BACKSPACE", "Backspace"),
    TAB => (15, "KEY_TAB", "Tab"),
    Q => (16, "KEY_Q", "Q"),
    W => (17, "KEY_W", "W"),
    E => (18, "KEY_E", "E"),
    R => (19, "KEY_R", "R"),
    T => (20, "KEY_T", "T"),
    Y => (21, "KEY_Y", "Y"),
    U => (22, "KEY_U", "U"),
    I => (23, "KEY_I", "I"),
    O => (24, "KEY_O", "O"),
    P => (25, "KEY_P", "P"),
    LEFTBRACE => (26, "KEY_LEFTBRACE", "["),
    RIGHTBRACE => (27, "KEY_RIGHTBRACE", "]"),
    ENTER => (28, "KEY_ENTER", "Enter"),
    LEFTCTRL => (29, "KEY_LEFTCTRL", "Ctrl"),
    A => (30, "KEY_A", "A"),
    S => (31, "KEY_S", "S"),
    D => (32, "KEY_D", "D"),
    F => (33, "KEY_F", "F"),
    G => (34, "KEY_G", "G"),
    H => (35, "KEY_H", "H"),
    J => (36, "KEY_J", "J"),
    K => (37, "KEY_K", "K"),
    L => (38, "KEY_L", "L"),
    SEMICOLON => (39, "KEY_SEMICOLON", ";"),
    APOSTROPHE => (40, "KEY_APOSTROPHE", "'"),
    GRAVE => (41, "KEY_GRAVE", "`"),
    LEFTSHIFT => (42, "KEY_LEFTSHIFT", "LShift"),
    BACKSLASH => (43, "KEY_BACKSLASH", "\\"),
    Z => (44, "KEY_Z", "Z"),
    X => (45, "KEY_X", "X"),
    C => (46, "KEY_C", "C"),
    V => (47, "KEY_V", "V"),
    B => (48, "KEY_B", "B"),
    N => (49, "KEY_N", "N"),
    M => (50, "KEY_M", "M"),
    COMMA => (51, "KEY_COMMA", ","),
    DOT => (52, "KEY_DOT", "."),
    SLASH => (53, "KEY_SLASH", "/"),
    RIGHTSHIFT => (54, "KEY_RIGHTSHIFT", "RShift"),
    KPASTERISK => (55, "KEY_KPASTERISK", "KP*"),
    LEFTALT => (56, "KEY_LEFTALT", "Alt"),
    SPACE => (57, "KEY_SPACE", "Space"),
    CAPSLOCK => (58, "KEY_CAPSLOCK", "CapsLock"),
    F1 => (59, "KEY_F1", "F1"),
    F2 => (60, "KEY_F2", "F2"),
    F3 => (61, "KEY_F3", "F3"),
    F4 => (62, "KEY_F4", "F4"),
    F5 => (63, "KEY_F5", "F5"),
    F6 => (64, "KEY_F6", "F6"),
    F7 => (65, "KEY_F7", "F7"),
    F8 => (66, "KEY_F8", "F8"),
    F9 => (67, "KEY_F9", "F9"),
    F10 => (68, "KEY_F10", "F10"),
    NUMLOCK => (69, "KEY_NUMLOCK", "NumLock"),
    KP7 => (71, "KEY_KP7", "KP7"),
    KP8 => (72, "KEY_KP8", "KP8"),
    KP9 => (73, "KEY_KP9", "KP9"),
    KPMINUS => (74, "KEY_KPMINUS", "KP-"),
    KP4 => (75, "KEY_KP4", "KP4"),
    KP5 => (76, "KEY_KP5", "KP5"),
    KP6 => (77, "KEY_KP6", "KP6"),
    KPPLUS => (78, "KEY_KPPLUS", "KP+"),
    KP1 => (79, "KEY_KP1", "KP1"),
    KP2 => (80, "KEY_KP2", "KP2"),
    KP3 => (81, "KEY_KP3", "KP3"),
    KP0 => (82, "KEY_KP0", "KP0"),
    KPDOT => (83, "KEY_KPDOT", "KP."),
    F11 => (87, "KEY_F11", "F11"),
    F12 => (88, "KEY_F12", "F12"),
    KPENTER => (96, "KEY_KPENTER", "KPEnter"),
    RIGHTCTRL => (97, "KEY_RIGHTCTRL", "RCtrl"),
    KPSLASH => (98, "KEY_KPSLASH", "KP/"),
    SYSRQ => (99, "KEY_SYSRQ", "Screenshot"),
    RIGHTALT => (100, "KEY_RIGHTALT", "AltGr"),
    HOME => (102, "KEY_HOME", "Home"),
    UP => (103, "KEY_UP", "Up"),
    PAGEUP => (104, "KEY_PAGEUP", "PgUp"),
    LEFT => (105, "KEY_LEFT", "Left"),
    RIGHT => (106, "KEY_RIGHT", "Right"),
    END => (107, "KEY_END", "End"),
    DOWN => (108, "KEY_DOWN", "Down"),
    PAGEDOWN => (109, "KEY_PAGEDOWN", "PgDn"),
    INSERT => (110, "KEY_INSERT", "Insert"),
    DELETE => (111, "KEY_DELETE", "Delete"),
    MUTE => (113, "KEY_MUTE", "Mute"),
    VOLUMEDOWN => (114, "KEY_VOLUMEDOWN", "Vol-"),
    VOLUMEUP => (115, "KEY_VOLUMEUP", "Vol+"),
    LEFTMETA => (125, "KEY_LEFTMETA", "Super"),
    NEXTSONG => (163, "KEY_NEXTSONG", "MediaNext"),
    PLAYPAUSE => (164, "KEY_PLAYPAUSE", "PlayPause"),
    PREVIOUSSONG => (165, "KEY_PREVIOUSSONG", "MediaPrev"),
    BRIGHTNESSDOWN => (224, "KEY_BRIGHTNESSDOWN", "Bri-"),
    BRIGHTNESSUP => (225, "KEY_BRIGHTNESSUP", "Bri+"),
}

impl KeyCode {
    /// Map a printable ASCII character to `(evdev KeyCode, requires_shift)` for typing Text Snippets via uinput.
    #[must_use]
    pub const fn from_ascii(ch: char) -> Option<(Self, bool)> {
        Some(match ch {
            'a' => (Self::A, false),
            'A' => (Self::A, true),
            'b' => (Self::B, false),
            'B' => (Self::B, true),
            'c' => (Self::C, false),
            'C' => (Self::C, true),
            'd' => (Self::D, false),
            'D' => (Self::D, true),
            'e' => (Self::E, false),
            'E' => (Self::E, true),
            'f' => (Self::F, false),
            'F' => (Self::F, true),
            'g' => (Self::G, false),
            'G' => (Self::G, true),
            'h' => (Self::H, false),
            'H' => (Self::H, true),
            'i' => (Self::I, false),
            'I' => (Self::I, true),
            'j' => (Self::J, false),
            'J' => (Self::J, true),
            'k' => (Self::K, false),
            'K' => (Self::K, true),
            'l' => (Self::L, false),
            'L' => (Self::L, true),
            'm' => (Self::M, false),
            'M' => (Self::M, true),
            'n' => (Self::N, false),
            'N' => (Self::N, true),
            'o' => (Self::O, false),
            'O' => (Self::O, true),
            'p' => (Self::P, false),
            'P' => (Self::P, true),
            'q' => (Self::Q, false),
            'Q' => (Self::Q, true),
            'r' => (Self::R, false),
            'R' => (Self::R, true),
            's' => (Self::S, false),
            'S' => (Self::S, true),
            't' => (Self::T, false),
            'T' => (Self::T, true),
            'u' => (Self::U, false),
            'U' => (Self::U, true),
            'v' => (Self::V, false),
            'V' => (Self::V, true),
            'w' => (Self::W, false),
            'W' => (Self::W, true),
            'x' => (Self::X, false),
            'X' => (Self::X, true),
            'y' => (Self::Y, false),
            'Y' => (Self::Y, true),
            'z' => (Self::Z, false),
            'Z' => (Self::Z, true),
            '1' => (Self::KEY_1, false),
            '!' => (Self::KEY_1, true),
            '2' => (Self::KEY_2, false),
            '@' => (Self::KEY_2, true),
            '3' => (Self::KEY_3, false),
            '#' => (Self::KEY_3, true),
            '4' => (Self::KEY_4, false),
            '$' => (Self::KEY_4, true),
            '5' => (Self::KEY_5, false),
            '%' => (Self::KEY_5, true),
            '6' => (Self::KEY_6, false),
            '^' => (Self::KEY_6, true),
            '7' => (Self::KEY_7, false),
            '&' => (Self::KEY_7, true),
            '8' => (Self::KEY_8, false),
            '*' => (Self::KEY_8, true),
            '9' => (Self::KEY_9, false),
            '(' => (Self::KEY_9, true),
            '0' => (Self::KEY_0, false),
            ')' => (Self::KEY_0, true),
            '-' => (Self::MINUS, false),
            '_' => (Self::MINUS, true),
            '=' => (Self::EQUAL, false),
            '+' => (Self::EQUAL, true),
            '[' => (Self::LEFTBRACE, false),
            '{' => (Self::LEFTBRACE, true),
            ']' => (Self::RIGHTBRACE, false),
            '}' => (Self::RIGHTBRACE, true),
            '\\' => (Self::BACKSLASH, false),
            '|' => (Self::BACKSLASH, true),
            ';' => (Self::SEMICOLON, false),
            ':' => (Self::SEMICOLON, true),
            '\'' => (Self::APOSTROPHE, false),
            '"' => (Self::APOSTROPHE, true),
            '`' => (Self::GRAVE, false),
            '~' => (Self::GRAVE, true),
            ',' => (Self::COMMA, false),
            '<' => (Self::COMMA, true),
            '.' => (Self::DOT, false),
            '>' => (Self::DOT, true),
            '/' => (Self::SLASH, false),
            '?' => (Self::SLASH, true),
            ' ' => (Self::SPACE, false),
            '\n' => (Self::ENTER, false),
            '\t' => (Self::TAB, false),
            _ => return None,
        })
    }

    /// Map a special/control evdev keycode to its standard X11 keysym for `zwp_input_method_context_v1::keysym`.
    #[must_use]
    pub const fn to_x11_keysym(self) -> Option<u32> {
        Some(match self {
            Self::BACKSPACE => 0xff08,
            Self::TAB => 0xff09,
            Self::ENTER | Self::KPENTER => 0xff0d,
            Self::ESC => 0xff1b,
            Self::DELETE => 0xffff,
            Self::HOME => 0xff50,
            Self::LEFT => 0xff51,
            Self::UP => 0xff52,
            Self::RIGHT => 0xff53,
            Self::DOWN => 0xff54,
            Self::PAGEUP => 0xff55,
            Self::PAGEDOWN => 0xff56,
            Self::END => 0xff57,
            Self::INSERT => 0xff63,
            Self::F1 => 0xffbe,
            Self::F2 => 0xffbf,
            Self::F3 => 0xffc0,
            Self::F4 => 0xffc1,
            Self::F5 => 0xffc2,
            Self::F6 => 0xffc3,
            Self::F7 => 0xffc4,
            Self::F8 => 0xffc5,
            Self::F9 => 0xffc6,
            Self::F10 => 0xffc7,
            Self::F11 => 0xffc8,
            Self::F12 => 0xffc9,
            Self::SPACE => 0x0020,
            Self::A => b'a' as u32,
            Self::B => b'b' as u32,
            Self::C => b'c' as u32,
            Self::D => b'd' as u32,
            Self::E => b'e' as u32,
            Self::F => b'f' as u32,
            Self::G => b'g' as u32,
            Self::H => b'h' as u32,
            Self::I => b'i' as u32,
            Self::J => b'j' as u32,
            Self::K => b'k' as u32,
            Self::L => b'l' as u32,
            Self::M => b'm' as u32,
            Self::N => b'n' as u32,
            Self::O => b'o' as u32,
            Self::P => b'p' as u32,
            Self::Q => b'q' as u32,
            Self::R => b'r' as u32,
            Self::S => b's' as u32,
            Self::T => b't' as u32,
            Self::U => b'u' as u32,
            Self::V => b'v' as u32,
            Self::W => b'w' as u32,
            Self::X => b'x' as u32,
            Self::Y => b'y' as u32,
            Self::Z => b'z' as u32,
            _ => return None,
        })
    }
}

/// Logical modifier keys supported by `wlboard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModifierKind {
    Shift,
    CapsLock,
    Ctrl,
    Alt,
    AltGr,
    Super,
}

impl ModifierKind {
    /// Modifiers whose key stays pressed while latched or locked (everything except CapsLock,
    /// which is a toggle tap). The stuck-key watchdog must not release these while active.
    pub const WATCHDOG_KINDS: [Self; 5] =
        [Self::Shift, Self::Ctrl, Self::Alt, Self::AltGr, Self::Super];

    /// Primary Linux evdev scan code for this modifier.
    #[must_use]
    pub const fn keycode(self) -> KeyCode {
        match self {
            Self::Shift => KeyCode::LEFTSHIFT,
            Self::CapsLock => KeyCode::CAPSLOCK,
            Self::Ctrl => KeyCode::LEFTCTRL,
            Self::Alt => KeyCode::LEFTALT,
            Self::AltGr => KeyCode::RIGHTALT,
            Self::Super => KeyCode::LEFTMETA,
        }
    }

    /// Standard XKB modifier bitmask bit for Wayland virtual keyboard protocol.
    #[must_use]
    pub const fn xkb_mask(self) -> u32 {
        match self {
            Self::Shift => 1 << 0,
            Self::CapsLock => 1 << 1,
            Self::Ctrl => 1 << 2,
            Self::Alt => 1 << 3,
            Self::Super => 1 << 6,
            Self::AltGr => 1 << 7,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Shift => "Shift",
            Self::CapsLock => "Caps",
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::AltGr => "AltGr",
            Self::Super => "Super",
        }
    }
}

/// Semantic icon keys rendered via embedded monochrome SVG icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IconId {
    Menu,
    Settings,
    Backspace,
    ForwardDelete,
    Tab,
    CapsLock,
    Shift,
    Return,
    SuperKey,
    Close,
    ResizeGrip,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    BrightnessDown,
    BrightnessUp,
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    AudioMute,
    AudioLow,
    AudioHigh,
    Screenshot,
    Panels,
    Plus,
    Trash,
    Copy,
    Folder,
}

/// Functional category of a keycap (controls visual styling & behavior).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyRole {
    Character,
    Space,
    Modifier(ModifierKind),
    Action,
    Media,
    LayerToggle,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn all_supported_keycodes_round_trip_without_duplicates() {
        let supported = KeyCode::all_supported();
        assert_eq!(supported.len(), 108);

        let mut seen_raw = HashSet::new();
        let mut seen_names = HashSet::new();

        for &kc in supported {
            assert!(
                seen_raw.insert(kc.raw()),
                "duplicate evdev scan code {} for {kc:?}",
                kc.raw()
            );
            assert_eq!(KeyCode::from_u16(kc.raw()), Some(kc));

            let name = kc
                .name()
                .unwrap_or_else(|| panic!("supported keycode {kc:?} missing evdev name"));
            assert!(
                name.starts_with("KEY_"),
                "expected KEY_* name, got {name:?}"
            );
            assert!(seen_names.insert(name), "duplicate evdev key name {name:?}");
            assert_eq!(KeyCode::from_name(name), Some(kc));

            let short = kc.short_name();
            assert!(!short.is_empty());
            assert_ne!(
                short, "Key",
                "supported keycode {name} fell back to generic 'Key' short_name"
            );
        }

        // Spot-check representative codes, names, and short labels.
        assert_eq!(KeyCode::ESC.raw(), 1);
        assert_eq!(KeyCode::ESC.name(), Some("KEY_ESC"));
        assert_eq!(KeyCode::ESC.short_name(), "ESC");
        assert_eq!(KeyCode::KPASTERISK.raw(), 55);
        assert_eq!(KeyCode::NUMLOCK.raw(), 69);
        assert_eq!(KeyCode::KPENTER.raw(), 96);
        assert_eq!(KeyCode::KPSLASH.raw(), 98);
        assert_eq!(KeyCode::SYSRQ.short_name(), "Screenshot");
        assert_eq!(KeyCode::LEFTMETA.raw(), 125);
        assert_eq!(KeyCode::BRIGHTNESSUP.raw(), 225);

        // Unknown codes and names fall back cleanly.
        assert_eq!(KeyCode::from_u16(0), None);
        assert_eq!(KeyCode::from_u16(9999), None);
        assert_eq!(KeyCode(9999).name(), None);
        assert_eq!(KeyCode(9999).short_name(), "Key");
        assert_eq!(KeyCode::from_name("KEY_UNKNOWN"), None);
        assert_eq!(KeyCode::from_name(""), None);
    }

    #[test]
    fn from_ascii_maps_printable_ascii_to_supported_keycodes() {
        let supported: HashSet<KeyCode> = KeyCode::all_supported().iter().copied().collect();
        for ch in ('a'..='z').chain('A'..='Z').chain('0'..='9') {
            let (kc, shift) = KeyCode::from_ascii(ch).expect("alphanumeric ASCII must map");
            assert!(supported.contains(&kc));
            assert_eq!(shift, ch.is_ascii_uppercase());
        }
        assert_eq!(KeyCode::from_ascii(' '), Some((KeyCode::SPACE, false)));
        assert_eq!(KeyCode::from_ascii('\n'), Some((KeyCode::ENTER, false)));
        assert_eq!(KeyCode::from_ascii('\t'), Some((KeyCode::TAB, false)));
        assert_eq!(KeyCode::from_ascii('!'), Some((KeyCode::KEY_1, true)));
        assert_eq!(KeyCode::from_ascii('€'), None);
    }
}
