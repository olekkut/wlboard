//! Pure-Rust XKB v1 keymap & X11 keyboard mapping decoder + reverse lookup table.
//!
//! Enables layout-accurate decoding for:
//! - Physical keyboard events into internal Settings & Panel Editor text inputs (Wayland `wl_keyboard::Keymap`
//!   and X11 `GetKeyboardMapping`)
//! - Text Snippet injection (`InputBackend::type_text`) on German QWERTZ, French AZERTY, and all
//!   other non-US layouts, with US QWERTY fallback only when no active keymap is available.

use std::collections::HashMap;

use wlboard_core::{KeyCode, LayoutDefinition};

/// Single evdev keystroke required to type a character under an [`ActiveKeymap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyStroke {
    pub keycode: KeyCode,
    pub shift: bool,
    pub altgr: bool,
}

/// Shift levels for one physical key inside one XKB layout group.
///
/// Indices map to standard XKB levels:
/// - `0`: Base (unshifted)
/// - `1`: Shift
/// - `2`: AltGr (`ISO_Level3_Shift` / `Mod5`)
/// - `3`: AltGr + Shift
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyLevels {
    pub levels: [Option<char>; 4],
    pub caps_sensitive: bool,
}

impl KeyLevels {
    #[must_use]
    pub fn from_levels(levels: [Option<char>; 4]) -> Self {
        let caps_sensitive = is_case_pair_chars(levels[0], levels[1]);
        Self {
            levels,
            caps_sensitive,
        }
    }

    /// Decode the character produced by this key for the given modifier state.
    #[must_use]
    pub fn decode(&self, shift: bool, caps_lock: bool, altgr: bool) -> Option<char> {
        if altgr {
            let alt_caps = is_case_pair_chars(self.levels[2], self.levels[3]);
            let alt_shift = if alt_caps { shift ^ caps_lock } else { shift };
            let alt_ch = if alt_shift {
                self.levels[3].or(self.levels[2])
            } else {
                self.levels[2]
            };
            if alt_ch.is_some() {
                return alt_ch;
            }
        }
        let eff_shift = if self.caps_sensitive {
            shift ^ caps_lock
        } else {
            shift
        };
        if eff_shift {
            self.levels[1].or(self.levels[0])
        } else {
            self.levels[0]
        }
    }
}

/// Active multi-group keyboard mapping supporting both forward (`KeyCode -> char`)
/// and reverse (`char -> KeyStroke`) lookups.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveKeymap {
    groups: Vec<HashMap<KeyCode, KeyLevels>>,
    active_group: usize,
    reverse_groups: Vec<HashMap<char, KeyStroke>>,
}

impl ActiveKeymap {
    /// Build an [`ActiveKeymap`] from parsed per-group key tables.
    fn from_groups(groups: Vec<HashMap<KeyCode, KeyLevels>>) -> Self {
        let reverse_groups = groups.iter().map(build_reverse_index).collect();
        Self {
            groups,
            active_group: 0,
            reverse_groups,
        }
    }

    /// Parse a standard XKB v1 text keymap (as delivered by `wl_keyboard::Event::Keymap`,
    /// `xkbcomp -xkb`, or [`crate::input::xkb_keymap::build_xkb_keymap`]).
    #[must_use]
    pub fn from_xkb_keymap(keymap_text: &str) -> Self {
        let cleaned = strip_xkb_comments(keymap_text);
        let Some(keycodes_body) = extract_xkb_section(&cleaned, "xkb_keycodes") else {
            return Self::default();
        };
        let Some(symbols_body) = extract_xkb_section(&cleaned, "xkb_symbols") else {
            return Self::default();
        };

        let tag_to_evdev = parse_xkb_keycodes_section(keycodes_body);
        if tag_to_evdev.is_empty() {
            return Self::default();
        }
        let groups = parse_xkb_symbols_section(symbols_body, &tag_to_evdev);
        Self::from_groups(groups)
    }

    /// Build an [`ActiveKeymap`] directly from a wlboard [`LayoutDefinition`] (matching the
    /// exact layout uploaded by `build_xkb_keymap`).
    #[must_use]
    pub fn from_layout(layout: &LayoutDefinition) -> Self {
        let mut group = HashMap::new();

        group.insert(
            KeyCode::GRAVE,
            KeyLevels::from_levels([
                first_printable_char(&layout.grave.normal),
                first_printable_char(&layout.grave.shift),
                None,
                None,
            ]),
        );

        let digits: [(KeyCode, char); 12] = [
            (KeyCode::KEY_1, '1'),
            (KeyCode::KEY_2, '2'),
            (KeyCode::KEY_3, '3'),
            (KeyCode::KEY_4, '4'),
            (KeyCode::KEY_5, '5'),
            (KeyCode::KEY_6, '6'),
            (KeyCode::KEY_7, '7'),
            (KeyCode::KEY_8, '8'),
            (KeyCode::KEY_9, '9'),
            (KeyCode::KEY_0, '0'),
            (KeyCode::MINUS, '-'),
            (KeyCode::EQUAL, '='),
        ];
        for (idx, (kc, norm)) in digits.into_iter().enumerate() {
            let shifted = layout
                .digits_shift
                .get(idx)
                .and_then(|s| first_printable_char(s))
                .or(Some(norm));
            group.insert(
                kc,
                KeyLevels::from_levels([Some(norm), shifted, None, None]),
            );
        }

        for key in layout
            .top_row
            .iter()
            .chain(layout.home_row.iter())
            .chain(layout.bottom_row.iter())
        {
            let Some(kc) = KeyCode::from_name(&key.code) else {
                continue;
            };
            let altgr_override = layout.altgr.get(&key.code);
            let l1 = first_printable_char(&key.normal);
            let l2 = first_printable_char(&key.shift);
            let l3 = key
                .altgr
                .as_deref()
                .or_else(|| altgr_override.map(|p| p.normal.as_str()))
                .and_then(first_printable_char);
            let l4 = key
                .altgr_shift
                .as_deref()
                .or_else(|| altgr_override.map(|p| p.shift.as_str()))
                .and_then(first_printable_char)
                .or(l3);
            group.insert(kc, KeyLevels::from_levels([l1, l2, l3, l4]));
        }

        group.insert(
            KeyCode::SPACE,
            KeyLevels::from_levels([Some(' '), Some(' '), None, None]),
        );

        Self::from_groups(vec![group])
    }

    /// Build an [`ActiveKeymap`] from an X11 `GetKeyboardMapping` reply (`min_keycode`,
    /// `keysyms_per_keycode`, and the flat `keysyms` table).
    #[must_use]
    pub fn from_x11_mapping(min_keycode: u8, keysyms_per_keycode: u8, keysyms: &[u32]) -> Self {
        let per = usize::from(keysyms_per_keycode);
        if per == 0 || keysyms.is_empty() {
            return Self::default();
        }

        let mut group0 = HashMap::new();
        let mut group1 = HashMap::new();
        let key_count = keysyms.len() / per;

        for idx in 0..key_count {
            let x11_code = usize::from(min_keycode) + idx;
            if x11_code < 8 || x11_code > usize::from(u16::MAX) {
                continue;
            }
            let evdev = KeyCode((x11_code - 8) as u16);
            let row = &keysyms[idx * per..(idx + 1) * per];

            let (g0_l0, g0_l1) = decode_x11_pair(row.first().copied(), row.get(1).copied());
            let (g0_l2, g0_l3) = if per >= 5 {
                decode_x11_pair(row.get(4).copied(), row.get(5).copied())
            } else if per >= 3 && (row.get(2) != row.first() || row.get(3) != row.get(1)) {
                decode_x11_pair(row.get(2).copied(), row.get(3).copied())
            } else {
                (None, None)
            };
            if g0_l0.is_some() || g0_l1.is_some() || g0_l2.is_some() || g0_l3.is_some() {
                group0.insert(evdev, KeyLevels::from_levels([g0_l0, g0_l1, g0_l2, g0_l3]));
            }

            if per >= 4 {
                let (g1_l0, g1_l1) = decode_x11_pair(row.get(2).copied(), row.get(3).copied());
                let (g1_l2, g1_l3) = if per >= 7 {
                    decode_x11_pair(row.get(6).copied(), row.get(7).copied())
                } else {
                    (None, None)
                };
                if g1_l0.is_some() || g1_l1.is_some() || g1_l2.is_some() || g1_l3.is_some() {
                    group1.insert(evdev, KeyLevels::from_levels([g1_l0, g1_l1, g1_l2, g1_l3]));
                }
            }
        }

        let mut groups = Vec::new();
        if !group0.is_empty() {
            groups.push(group0);
            if !group1.is_empty() {
                groups.push(group1);
            }
        }
        Self::from_groups(groups)
    }

    /// True if no key mappings were loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(HashMap::is_empty)
    }

    /// Current 0-based active layout group.
    #[must_use]
    pub fn active_group(&self) -> usize {
        self.active_group
    }

    /// Update the active 0-based layout group (from `wl_keyboard::Modifiers.group` or X11 state).
    pub fn set_active_group(&mut self, group: usize) {
        self.active_group = group;
    }

    fn effective_group_idx(&self, requested: usize) -> Option<usize> {
        if self.groups.is_empty() {
            return None;
        }
        if requested < self.groups.len() && !self.groups[requested].is_empty() {
            Some(requested)
        } else if !self.groups[0].is_empty() {
            Some(0)
        } else {
            self.groups.iter().position(|g| !g.is_empty())
        }
    }

    /// Decode a physical evdev `code` under the active layout group.
    #[must_use]
    pub fn decode_key(
        &self,
        code: KeyCode,
        shift: bool,
        caps_lock: bool,
        altgr: bool,
    ) -> Option<char> {
        self.decode_key_in_group(self.active_group, code, shift, caps_lock, altgr)
    }

    /// Decode a physical evdev `code` under an explicit 0-based layout `group`.
    #[must_use]
    pub fn decode_key_in_group(
        &self,
        group: usize,
        code: KeyCode,
        shift: bool,
        caps_lock: bool,
        altgr: bool,
    ) -> Option<char> {
        let g = self.effective_group_idx(group)?;
        self.groups[g]
            .get(&code)
            .and_then(|levels| levels.decode(shift, caps_lock, altgr))
    }

    /// Reverse-lookup the evdev [`KeyStroke`] needed to emit `ch` under the active layout group.
    #[must_use]
    pub fn lookup_char(&self, ch: char) -> Option<KeyStroke> {
        self.lookup_char_in_group(self.active_group, ch)
    }

    /// Reverse-lookup the evdev [`KeyStroke`] needed to emit `ch` under an explicit layout `group`.
    #[must_use]
    pub fn lookup_char_in_group(&self, group: usize, ch: char) -> Option<KeyStroke> {
        match ch {
            '\n' => {
                return Some(KeyStroke {
                    keycode: KeyCode::ENTER,
                    shift: false,
                    altgr: false,
                });
            }
            '\t' => {
                return Some(KeyStroke {
                    keycode: KeyCode::TAB,
                    shift: false,
                    altgr: false,
                });
            }
            _ => {}
        }

        let g = self.effective_group_idx(group)?;
        if let Some(&stroke) = self.reverse_groups[g].get(&ch) {
            return Some(stroke);
        }
        if ch == ' ' {
            return Some(KeyStroke {
                keycode: KeyCode::SPACE,
                shift: false,
                altgr: false,
            });
        }
        None
    }
}

/// Resolve a snippet character to an evdev [`KeyStroke`] via `keymap` when available,
/// falling back to US QWERTY [`KeyCode::from_ascii`] only when no active keymap is present.
#[must_use]
pub fn resolve_snippet_char(keymap: Option<&ActiveKeymap>, ch: char) -> Option<KeyStroke> {
    if let Some(km) = keymap.filter(|k| !k.is_empty()) {
        return km.lookup_char(ch);
    }
    KeyCode::from_ascii(ch).map(|(keycode, shift)| KeyStroke {
        keycode,
        shift,
        altgr: false,
    })
}

fn is_case_pair_chars(normal: Option<char>, shifted: Option<char>) -> bool {
    let (Some(n), Some(s)) = (normal, shifted) else {
        return false;
    };
    if n == s {
        return false;
    }
    let mut upper = n.to_uppercase();
    upper.next() == Some(s) && upper.next().is_none()
}

fn first_printable_char(label: &str) -> Option<char> {
    let mut chars = label.chars();
    let ch = chars.next()?;
    if chars.next().is_some() || ch.is_control() {
        return None;
    }
    Some(ch)
}

fn is_keypad_keycode(kc: KeyCode) -> bool {
    matches!(
        kc,
        KeyCode::KP0
            | KeyCode::KP1
            | KeyCode::KP2
            | KeyCode::KP3
            | KeyCode::KP4
            | KeyCode::KP5
            | KeyCode::KP6
            | KeyCode::KP7
            | KeyCode::KP8
            | KeyCode::KP9
            | KeyCode::KPDOT
            | KeyCode::KPPLUS
            | KeyCode::KPMINUS
            | KeyCode::KPASTERISK
            | KeyCode::KPSLASH
            | KeyCode::KPENTER
    )
}

fn stroke_rank(stroke: KeyStroke) -> (u8, u8, u16) {
    let keypad_penalty = u8::from(is_keypad_keycode(stroke.keycode));
    let mod_cost = match (stroke.shift, stroke.altgr) {
        (false, false) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (true, true) => 3,
    };
    (keypad_penalty, mod_cost, stroke.keycode.raw())
}

fn build_reverse_index(group: &HashMap<KeyCode, KeyLevels>) -> HashMap<char, KeyStroke> {
    let mut rev: HashMap<char, KeyStroke> = HashMap::new();
    for (&keycode, key_levels) in group {
        let level_mods = [
            (0usize, false, false),
            (1, true, false),
            (2, false, true),
            (3, true, true),
        ];
        for (idx, shift, altgr) in level_mods {
            let Some(ch) = key_levels.levels[idx] else {
                continue;
            };
            let candidate = KeyStroke {
                keycode,
                shift,
                altgr,
            };
            let replace = match rev.get(&ch) {
                Some(&existing) => stroke_rank(candidate) < stroke_rank(existing),
                None => true,
            };
            if replace {
                rev.insert(ch, candidate);
            }
        }
    }
    rev
}

fn decode_x11_pair(sym0: Option<u32>, sym1: Option<u32>) -> (Option<char>, Option<char>) {
    let c0 = sym0.filter(|&s| s != 0).and_then(keysym_to_char);
    let raw1 = sym1.unwrap_or(0);
    let c1 = if raw1 != 0 {
        keysym_to_char(raw1)
    } else if let Some(base) = c0 {
        // Per X11 ICCCM/core keymap rules, a single-keysym lowercase alphabetic key implies uppercase on Shift.
        let mut upper = base.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(u), None) if u != base => Some(u),
            _ => None,
        }
    } else {
        None
    };
    (c0, c1)
}

fn strip_xkb_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;

    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if ch == '\\'
                && let Some(escaped) = chars.next()
            {
                out.push(escaped);
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
            out.push(ch);
        } else if ch == '/' && chars.peek() == Some(&'/') {
            chars.next();
            for c in chars.by_ref() {
                if c == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if ch == '/' && chars.peek() == Some(&'*') {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn extract_xkb_section<'a>(text: &'a str, section_name: &str) -> Option<&'a str> {
    let start = text.find(section_name)?;
    let brace_rel = text[start..].find('{')?;
    let body_start = start + brace_rel + 1;
    let mut depth = 1usize;
    let mut in_string = false;
    let mut prev_backslash = false;

    for (rel_idx, ch) in text[body_start..].char_indices() {
        if in_string {
            if ch == '"' && !prev_backslash {
                in_string = false;
            }
            prev_backslash = ch == '\\' && !prev_backslash;
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                prev_backslash = false;
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[body_start..body_start + rel_idx]);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_xkb_keycodes_section(section: &str) -> HashMap<String, KeyCode> {
    let mut tag_to_evdev = HashMap::new();
    let mut aliases: Vec<(String, String)> = Vec::new();

    for stmt in section.split(';') {
        let stmt = stmt.trim();
        if let Some(rest) = stmt.strip_prefix("alias") {
            if let Some((lhs, rhs)) = rest.split_once('=') {
                let alias_tag = lhs.trim();
                let target_tag = rhs.trim();
                if is_xkb_tag(alias_tag) && is_xkb_tag(target_tag) {
                    aliases.push((alias_tag.to_owned(), target_tag.to_owned()));
                }
            }
        } else if let Some((lhs, rhs)) = stmt.split_once('=') {
            let tag = lhs.trim();
            if is_xkb_tag(tag)
                && let Ok(xkb_code) = rhs.trim().parse::<u16>()
                && xkb_code >= 8
            {
                tag_to_evdev.insert(tag.to_owned(), KeyCode(xkb_code - 8));
            }
        }
    }

    for (alias_tag, target_tag) in aliases {
        if let Some(&evdev) = tag_to_evdev.get(&target_tag) {
            tag_to_evdev.entry(alias_tag).or_insert(evdev);
        }
    }

    tag_to_evdev
}

fn is_xkb_tag(token: &str) -> bool {
    token.starts_with('<') && token.ends_with('>') && token.len() > 2
}

fn parse_xkb_symbols_section(
    section: &str,
    tag_to_evdev: &HashMap<String, KeyCode>,
) -> Vec<HashMap<KeyCode, KeyLevels>> {
    let mut groups: Vec<HashMap<KeyCode, KeyLevels>> = Vec::new();
    let bytes = section.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let Some(rel_key) = section[i..].find("key") else {
            break;
        };
        let key_pos = i + rel_key;
        let prev_ok = key_pos == 0 || {
            let prev = bytes[key_pos - 1];
            !prev.is_ascii_alphanumeric() && prev != b'_'
        };
        let after_key = key_pos + 3;
        let next_ok = after_key < bytes.len() && bytes[after_key].is_ascii_whitespace();
        if !prev_ok || !next_ok {
            i = after_key;
            continue;
        }

        let rest = &section[after_key..];
        let trimmed = rest.trim_start();
        let ws_len = rest.len() - trimmed.len();
        let tag_start = after_key + ws_len;
        if !trimmed.starts_with('<') {
            i = tag_start;
            continue;
        }
        let Some(tag_end_rel) = trimmed.find('>') else {
            break;
        };
        let tag = &trimmed[..=tag_end_rel];
        let after_tag = tag_start + tag_end_rel + 1;

        let after_tag_str = section[after_tag..].trim_start();
        let brace_offset = after_tag + (section[after_tag..].len() - after_tag_str.len());
        if !after_tag_str.starts_with('{') {
            i = brace_offset;
            continue;
        }

        let body_start = brace_offset + 1;
        let Some(body_len) = find_matching_brace(&section[body_start..]) else {
            break;
        };
        let body = &section[body_start..body_start + body_len];
        i = body_start + body_len + 1;

        let Some(&evdev) = tag_to_evdev.get(tag) else {
            continue;
        };

        let mut positional_group = 0usize;
        for item in split_top_level(body, ',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            if let Some((lhs, rhs)) = item.split_once('=') {
                let lhs_trim = lhs.trim();
                let lhs_lower = lhs_trim.to_ascii_lowercase();
                if lhs_lower.starts_with("symbols") {
                    let group_idx = parse_group_index(lhs_trim).unwrap_or(0);
                    let rhs_trim = rhs.trim();
                    if let Some(levels) = parse_xkb_symbol_bracket(rhs_trim) {
                        ensure_group_slot(&mut groups, group_idx).insert(evdev, levels);
                    }
                }
            } else if item.starts_with('[') && item.ends_with(']') {
                if let Some(levels) = parse_xkb_symbol_bracket(item) {
                    ensure_group_slot(&mut groups, positional_group).insert(evdev, levels);
                }
                positional_group += 1;
            }
        }
    }

    groups
}

fn ensure_group_slot(
    groups: &mut Vec<HashMap<KeyCode, KeyLevels>>,
    group_idx: usize,
) -> &mut HashMap<KeyCode, KeyLevels> {
    if groups.len() <= group_idx {
        groups.resize_with(group_idx + 1, HashMap::new);
    }
    &mut groups[group_idx]
}

fn find_matching_brace(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_string = false;
    let mut prev_backslash = false;

    for (idx, ch) in s.char_indices() {
        if in_string {
            if ch == '"' && !prev_backslash {
                in_string = false;
            }
            prev_backslash = ch == '\\' && !prev_backslash;
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                prev_backslash = false;
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level(s: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut in_string = false;
    let mut prev_backslash = false;

    for (idx, ch) in s.char_indices() {
        if in_string {
            if ch == '"' && !prev_backslash {
                in_string = false;
            }
            prev_backslash = ch == '\\' && !prev_backslash;
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                prev_backslash = false;
            }
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            c if c == delim && brace_depth == 0 && bracket_depth == 0 && paren_depth == 0 => {
                parts.push(&s[start..idx]);
                start = idx + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn parse_group_index(lhs: &str) -> Option<usize> {
    let start = lhs.find('[')?;
    let end = lhs[start + 1..].find(']')? + start + 1;
    let inner = lhs[start + 1..end].trim();
    let num_str = inner
        .strip_prefix("Group")
        .or_else(|| inner.strip_prefix("group"))
        .unwrap_or(inner);
    let one_based = num_str.trim().parse::<usize>().ok()?;
    one_based.checked_sub(1)
}

fn parse_xkb_symbol_bracket(bracket_expr: &str) -> Option<KeyLevels> {
    let inner = bracket_expr.strip_prefix('[')?.strip_suffix(']')?;
    let mut levels = [None; 4];
    for (idx, entry) in split_top_level(inner, ',').into_iter().take(4).enumerate() {
        let mut sym = entry.trim();
        if let Some(multi) = sym.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            sym = multi.split(',').next().unwrap_or("").trim();
        }
        levels[idx] = xkb_keysym_name_to_char(sym);
    }
    if levels.iter().any(Option::is_some) {
        Some(KeyLevels::from_levels(levels))
    } else {
        None
    }
}

/// Convert a numeric X11/XKB keysym (`u32`) to its printable Unicode character, if any.
#[must_use]
pub fn keysym_to_char(keysym: u32) -> Option<char> {
    // Direct Unicode keysyms (0x0100_0000 | codepoint)
    if (0x0100_0100..=0x0110_FFFF).contains(&keysym) {
        let ch = char::from_u32(keysym & 0x00FF_FFFF)?;
        return (!ch.is_control()).then_some(ch);
    }
    // ASCII printable + Latin-1 Supplement
    if (0x0020..=0x007E).contains(&keysym) || (0x00A0..=0x00FF).contains(&keysym) {
        return char::from_u32(keysym);
    }

    // Keypad printable characters
    let kp = match keysym {
        0xFF80 => Some(' '),
        0xFFAA => Some('*'),
        0xFFAB => Some('+'),
        0xFFAC => Some(','),
        0xFFAD => Some('-'),
        0xFFAE => Some('.'),
        0xFFAF => Some('/'),
        0xFFB0..=0xFFB9 => char::from_u32((keysym - 0xFFB0) + u32::from(b'0')),
        0xFFBD => Some('='),
        _ => None,
    };
    if kp.is_some() {
        return kp;
    }

    // Common non-Latin-1 X11 keysyms (EuroSign, Latin-2/Polish/Czech, Cyrillic, Greek, Hebrew, Arabic)
    match keysym {
        0x20AC => Some('€'),
        0x13BC => Some('Œ'),
        0x13BD => Some('œ'),
        0x13BE => Some('Ÿ'),
        // Latin-2 (Polish, Czech, Slovak, Hungarian, Croatian, Romanian)
        0x01A1 => Some('Ą'),
        0x01A3 => Some('Ł'),
        0x01A5 => Some('Ľ'),
        0x01A6 => Some('Ś'),
        0x01A9 => Some('Š'),
        0x01AA => Some('Ş'),
        0x01AB => Some('Ť'),
        0x01AC => Some('Ź'),
        0x01AE => Some('Ž'),
        0x01AF => Some('Ż'),
        0x01B1 => Some('ą'),
        0x01B3 => Some('ł'),
        0x01B5 => Some('ľ'),
        0x01B6 => Some('ś'),
        0x01B9 => Some('š'),
        0x01BA => Some('ş'),
        0x01BB => Some('ť'),
        0x01BC => Some('ź'),
        0x01BE => Some('ž'),
        0x01BF => Some('ż'),
        0x01C0 => Some('Ŕ'),
        0x01C3 => Some('Ă'),
        0x01C5 => Some('Ĺ'),
        0x01C6 => Some('Ć'),
        0x01C8 => Some('Č'),
        0x01CA => Some('Ę'),
        0x01CC => Some('Ě'),
        0x01CF => Some('Ď'),
        0x01D0 => Some('Đ'),
        0x01D1 => Some('Ń'),
        0x01D2 => Some('Ň'),
        0x01D5 => Some('Ő'),
        0x01D8 => Some('Ř'),
        0x01D9 => Some('Ů'),
        0x01DB => Some('Ű'),
        0x01DE => Some('Ţ'),
        0x01E0 => Some('ŕ'),
        0x01E3 => Some('ă'),
        0x01E5 => Some('ĺ'),
        0x01E6 => Some('ć'),
        0x01E8 => Some('č'),
        0x01EA => Some('ę'),
        0x01EC => Some('ě'),
        0x01EF => Some('ď'),
        0x01F0 => Some('đ'),
        0x01F1 => Some('ń'),
        0x01F2 => Some('ň'),
        0x01F5 => Some('ő'),
        0x01F8 => Some('ř'),
        0x01F9 => Some('ů'),
        0x01FB => Some('ű'),
        0x01FE => Some('ţ'),
        // Cyrillic (Ukrainian, Russian, Belarusian, Bulgarian)
        0x06A3 => Some('ё'),
        0x06A4 => Some('є'),
        0x06A6 => Some('і'),
        0x06A7 => Some('ї'),
        0x06AE => Some('ў'),
        0x06B3 => Some('Ё'),
        0x06B4 => Some('Є'),
        0x06B6 => Some('І'),
        0x06B7 => Some('Ї'),
        0x06BE => Some('Ў'),
        0x06C0 => Some('ю'),
        0x06C1 => Some('а'),
        0x06C2 => Some('б'),
        0x06C3 => Some('ц'),
        0x06C4 => Some('д'),
        0x06C5 => Some('е'),
        0x06C6 => Some('ф'),
        0x06C7 => Some('г'),
        0x06C8 => Some('х'),
        0x06C9 => Some('и'),
        0x06CA => Some('й'),
        0x06CB => Some('к'),
        0x06CC => Some('л'),
        0x06CD => Some('м'),
        0x06CE => Some('н'),
        0x06CF => Some('о'),
        0x06D0 => Some('п'),
        0x06D1 => Some('я'),
        0x06D2 => Some('р'),
        0x06D3 => Some('с'),
        0x06D4 => Some('т'),
        0x06D5 => Some('у'),
        0x06D6 => Some('ж'),
        0x06D7 => Some('в'),
        0x06D8 => Some('ь'),
        0x06D9 => Some('ы'),
        0x06DA => Some('з'),
        0x06DB => Some('ш'),
        0x06DC => Some('э'),
        0x06DD => Some('щ'),
        0x06DE => Some('ч'),
        0x06DF => Some('ъ'),
        0x06E0 => Some('Ю'),
        0x06E1 => Some('А'),
        0x06E2 => Some('Б'),
        0x06E3 => Some('Ц'),
        0x06E4 => Some('Д'),
        0x06E5 => Some('Е'),
        0x06E6 => Some('Ф'),
        0x06E7 => Some('Г'),
        0x06E8 => Some('Х'),
        0x06E9 => Some('И'),
        0x06EA => Some('Й'),
        0x06EB => Some('К'),
        0x06EC => Some('Л'),
        0x06ED => Some('М'),
        0x06EE => Some('Н'),
        0x06EF => Some('О'),
        0x06F0 => Some('П'),
        0x06F1 => Some('Я'),
        0x06F2 => Some('Р'),
        0x06F3 => Some('С'),
        0x06F4 => Some('Т'),
        0x06F5 => Some('У'),
        0x06F6 => Some('Ж'),
        0x06F7 => Some('В'),
        0x06F8 => Some('Ь'),
        0x06F9 => Some('Ы'),
        0x06FA => Some('З'),
        0x06FB => Some('Ш'),
        0x06FC => Some('Э'),
        0x06FD => Some('Щ'),
        0x06FE => Some('Ч'),
        0x06FF => Some('Ъ'),
        _ => None,
    }
}

/// Convert an XKB keysym name (as emitted in XKB keymap files) into a printable Unicode character.
#[must_use]
pub fn xkb_keysym_name_to_char(name: &str) -> Option<char> {
    let name = name.trim();
    if name.is_empty() || name == "NoSymbol" || name == "VoidSymbol" || name == "any" {
        return None;
    }

    // Single ASCII alphanumeric character (e.g., "a", "Z", "0".."9")
    let mut chars = name.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return (ch.is_ascii_alphanumeric()).then_some(ch);
    }

    // Unicode keysym name: UXXXX / UXXXXXX
    if let Some(hex) = name.strip_prefix('U')
        && (4..=6).contains(&hex.len())
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(cp) = u32::from_str_radix(hex, 16)
        && let Some(ch) = char::from_u32(cp)
    {
        return (!ch.is_control()).then_some(ch);
    }

    // Hex numeric keysym: 0x...
    if let Some(hex) = name.strip_prefix("0x").or_else(|| name.strip_prefix("0X"))
        && let Ok(sym) = u32::from_str_radix(hex, 16)
    {
        return keysym_to_char(sym);
    }

    // Standard XKB keysym names
    Some(match name {
        // ASCII punctuation & whitespace
        "space" | "KP_Space" => ' ',
        "exclam" => '!',
        "quotedbl" => '"',
        "numbersign" => '#',
        "dollar" => '$',
        "percent" => '%',
        "ampersand" => '&',
        "apostrophe" | "quoteright" => '\'',
        "parenleft" => '(',
        "parenright" => ')',
        "asterisk" | "KP_Multiply" => '*',
        "plus" | "KP_Add" => '+',
        "comma" | "KP_Separator" => ',',
        "minus" | "KP_Subtract" => '-',
        "period" | "KP_Decimal" => '.',
        "slash" | "KP_Divide" => '/',
        "colon" => ':',
        "semicolon" => ';',
        "less" => '<',
        "equal" | "KP_Equal" => '=',
        "greater" => '>',
        "question" => '?',
        "at" => '@',
        "bracketleft" => '[',
        "backslash" => '\\',
        "bracketright" => ']',
        "asciicircum" => '^',
        "underscore" => '_',
        "grave" | "quoteleft" => '`',
        "braceleft" => '{',
        "bar" => '|',
        "braceright" => '}',
        "asciitilde" => '~',
        // Keypad digits
        "KP_0" => '0',
        "KP_1" => '1',
        "KP_2" => '2',
        "KP_3" => '3',
        "KP_4" => '4',
        "KP_5" => '5',
        "KP_6" => '6',
        "KP_7" => '7',
        "KP_8" => '8',
        "KP_9" => '9',
        // Latin-1 & European symbols
        "EuroSign" => '€',
        "exclamdown" => '¡',
        "cent" => '¢',
        "sterling" => '£',
        "currency" => '¤',
        "yen" => '¥',
        "brokenbar" => '¦',
        "section" => '§',
        "diaeresis" => '¨',
        "copyright" => '©',
        "ordfeminine" => 'ª',
        "guillemotleft" => '«',
        "notsign" => '¬',
        "registered" => '®',
        "degree" => '°',
        "plusminus" => '±',
        "twosuperior" => '²',
        "threesuperior" => '³',
        "acute" => '´',
        "mu" => 'µ',
        "paragraph" => '¶',
        "periodcentered" => '·',
        "cedilla" => '¸',
        "onesuperior" => '¹',
        "masculine" => 'º',
        "guillemotright" => '»',
        "questiondown" => '¿',
        "Agrave" => 'À',
        "Aacute" => 'Á',
        "Acircumflex" => 'Â',
        "Atilde" => 'Ã',
        "Adiaeresis" => 'Ä',
        "Aring" => 'Å',
        "AE" => 'Æ',
        "Ccedilla" => 'Ç',
        "Egrave" => 'È',
        "Eacute" => 'É',
        "Ecircumflex" => 'Ê',
        "Ediaeresis" => 'Ë',
        "Igrave" => 'Ì',
        "Iacute" => 'Í',
        "Icircumflex" => 'Î',
        "Idiaeresis" => 'Ï',
        "Ntilde" => 'Ñ',
        "Ograve" => 'Ò',
        "Oacute" => 'Ó',
        "Ocircumflex" => 'Ô',
        "Otilde" => 'Õ',
        "Odiaeresis" => 'Ö',
        "multiply" => '×',
        "Oslash" | "Ooblique" => 'Ø',
        "Ugrave" => 'Ù',
        "Uacute" => 'Ú',
        "Ucircumflex" => 'Û',
        "Udiaeresis" => 'Ü',
        "Yacute" => 'Ý',
        "ssharp" => 'ß',
        "agrave" => 'à',
        "aacute" => 'á',
        "acircumflex" => 'â',
        "atilde" => 'ã',
        "adiaeresis" => 'ä',
        "aring" => 'å',
        "ae" => 'æ',
        "ccedilla" => 'ç',
        "egrave" => 'è',
        "eacute" => 'é',
        "ecircumflex" => 'ê',
        "ediaeresis" => 'ë',
        "igrave" => 'ì',
        "iacute" => 'í',
        "icircumflex" => 'î',
        "idiaeresis" => 'ï',
        "ntilde" => 'ñ',
        "ograve" => 'ò',
        "oacute" => 'ó',
        "ocircumflex" => 'ô',
        "otilde" => 'õ',
        "odiaeresis" => 'ö',
        "division" => '÷',
        "oslash" | "ooblique" => 'ø',
        "ugrave" => 'ù',
        "uacute" => 'ú',
        "ucircumflex" => 'û',
        "udiaeresis" => 'ü',
        "yacute" => 'ý',
        "ydiaeresis" => 'ÿ',
        "Ydiaeresis" => 'Ÿ',
        "OE" => 'Œ',
        "oe" => 'œ',
        // Latin-2 (Polish, Czech, Slovak, Hungarian, Croatian, Romanian)
        "Aogonek" => 'Ą',
        "aogonek" => 'ą',
        "Cacute" => 'Ć',
        "cacute" => 'ć',
        "Eogonek" => 'Ę',
        "eogonek" => 'ę',
        "Lstroke" => 'Ł',
        "lstroke" => 'ł',
        "Nacute" => 'Ń',
        "nacute" => 'ń',
        "Sacute" => 'Ś',
        "sacute" => 'ś',
        "Zacute" => 'Ź',
        "zacute" => 'ź',
        "Zabovedot" => 'Ż',
        "zabovedot" => 'ż',
        "Ccaron" => 'Č',
        "ccaron" => 'č',
        "Scaron" => 'Š',
        "scaron" => 'š',
        "Zcaron" => 'Ž',
        "zcaron" => 'ž',
        "Ecaron" => 'Ě',
        "ecaron" => 'ě',
        "Rcaron" => 'Ř',
        "rcaron" => 'ř',
        "Uring" => 'Ů',
        "uring" => 'ů',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use wlboard_core::LayoutRegistry;

    use super::*;
    use crate::input::xkb_keymap::build_xkb_keymap;

    const GERMAN_XKB_FIXTURE: &str = r#"
xkb_keymap {
xkb_keycodes "evdev" {
    <AE01> = 10; <AE02> = 11; <AE07> = 16;
    <AD01> = 24; <AD03> = 26; <AD06> = 29; <AD11> = 34;
    <AC01> = 38; <AC10> = 47; <AC11> = 48;
    <AB01> = 52; <AB10> = 61;
    <SPCE> = 65;
};
xkb_symbols "pc+de" {
    key <AE01> { symbols[Group1]= [ 1, exclam ] };
    key <AE02> { symbols[Group1]= [ 2, quotedbl ] };
    key <AE07> { symbols[Group1]= [ 7, slash, braceleft ] };
    key <AD01> { symbols[Group1]= [ q, Q, at, Greek_OMEGA ] };
    key <AD03> { symbols[Group1]= [ e, E, EuroSign ] };
    key <AD06> { symbols[Group1]= [ z, Z ] };
    key <AD11> { symbols[Group1]= [ udiaeresis, Udiaeresis ] };
    key <AC01> { symbols[Group1]= [ a, A ] };
    key <AC10> { symbols[Group1]= [ odiaeresis, Odiaeresis ] };
    key <AC11> { symbols[Group1]= [ adiaeresis, Adiaeresis ] };
    key <AB01> { symbols[Group1]= [ y, Y ] };
    key <AB10> { symbols[Group1]= [ minus, underscore ] };
    key <SPCE> { symbols[Group1]= [ space ] };
};
};
"#;

    const FRENCH_XKB_FIXTURE: &str = r#"
xkb_keymap {
xkb_keycodes "evdev" {
    <AE01> = 10; <AE02> = 11; <AE06> = 15; <AE09> = 18; <AE10> = 19;
    <AD01> = 24; <AD02> = 25; <AD03> = 26;
    <AC01> = 38; <AC10> = 47; <AC11> = 48;
    <AB01> = 52; <AB07> = 58;
    <SPCE> = 65;
};
xkb_symbols "pc+fr" {
    key <AE01> { symbols[Group1]= [ ampersand, 1 ] };
    key <AE02> { symbols[Group1]= [ eacute, 2, asciitilde ] };
    key <AE06> { symbols[Group1]= [ minus, 6, bar ] };
    key <AE09> { symbols[Group1]= [ ccedilla, 9, asciicircum ] };
    key <AE10> { symbols[Group1]= [ agrave, 0, at ] };
    key <AD01> { symbols[Group1]= [ a, A ] };
    key <AD02> { symbols[Group1]= [ z, Z ] };
    key <AD03> { symbols[Group1]= [ e, E, EuroSign ] };
    key <AC01> { symbols[Group1]= [ q, Q ] };
    key <AC10> { symbols[Group1]= [ m, M ] };
    key <AC11> { symbols[Group1]= [ ugrave, percent ] };
    key <AB01> { symbols[Group1]= [ w, W ] };
    key <AB07> { symbols[Group1]= [ comma, question ] };
    key <SPCE> { symbols[Group1]= [ space ] };
};
};
"#;

    #[test]
    fn german_qwertz_xkb_forward_and_reverse_decoding() {
        let km = ActiveKeymap::from_xkb_keymap(GERMAN_XKB_FIXTURE);
        assert!(!km.is_empty());

        // Forward decoding (physical key -> char)
        assert_eq!(km.decode_key(KeyCode::Y, false, false, false), Some('z'));
        assert_eq!(km.decode_key(KeyCode::Y, true, false, false), Some('Z'));
        assert_eq!(km.decode_key(KeyCode::Z, false, false, false), Some('y'));
        assert_eq!(
            km.decode_key(KeyCode::LEFTBRACE, false, false, false),
            Some('ü')
        );
        assert_eq!(km.decode_key(KeyCode::Q, false, false, true), Some('@'));
        assert_eq!(km.decode_key(KeyCode::E, false, false, true), Some('€'));
        assert_eq!(km.decode_key(KeyCode::KEY_7, true, false, false), Some('/'));

        // Reverse lookup (snippet char -> evdev KeyStroke)
        assert_eq!(
            resolve_snippet_char(Some(&km), 'z'),
            Some(KeyStroke {
                keycode: KeyCode::Y,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), 'y'),
            Some(KeyStroke {
                keycode: KeyCode::Z,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), 'ü'),
            Some(KeyStroke {
                keycode: KeyCode::LEFTBRACE,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), '@'),
            Some(KeyStroke {
                keycode: KeyCode::Q,
                shift: false,
                altgr: true,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), '/'),
            Some(KeyStroke {
                keycode: KeyCode::KEY_7,
                shift: true,
                altgr: false,
            })
        );
    }

    #[test]
    fn french_azerty_xkb_forward_and_reverse_decoding() {
        let km = ActiveKeymap::from_xkb_keymap(FRENCH_XKB_FIXTURE);
        assert!(!km.is_empty());

        // Forward: a/q/w/z swaps, shifted digits, unshifted accents, CapsLock on non-cased key
        assert_eq!(km.decode_key(KeyCode::Q, false, false, false), Some('a'));
        assert_eq!(km.decode_key(KeyCode::A, false, false, false), Some('q'));
        assert_eq!(km.decode_key(KeyCode::Z, false, false, false), Some('w'));
        assert_eq!(km.decode_key(KeyCode::W, false, false, false), Some('z'));
        assert_eq!(
            km.decode_key(KeyCode::KEY_1, false, false, false),
            Some('&')
        );
        assert_eq!(km.decode_key(KeyCode::KEY_1, true, false, false), Some('1'));
        assert_eq!(km.decode_key(KeyCode::KEY_1, false, true, false), Some('&'));
        assert_eq!(
            km.decode_key(KeyCode::KEY_2, false, false, false),
            Some('é')
        );
        assert_eq!(km.decode_key(KeyCode::KEY_2, true, false, false), Some('2'));
        assert_eq!(
            km.decode_key(KeyCode::APOSTROPHE, false, true, false),
            Some('ù')
        );
        assert_eq!(
            km.decode_key(KeyCode::APOSTROPHE, true, false, false),
            Some('%')
        );

        // Reverse: snippet chars under AZERTY
        assert_eq!(
            resolve_snippet_char(Some(&km), 'a'),
            Some(KeyStroke {
                keycode: KeyCode::Q,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), 'q'),
            Some(KeyStroke {
                keycode: KeyCode::A,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), 'w'),
            Some(KeyStroke {
                keycode: KeyCode::Z,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), 'z'),
            Some(KeyStroke {
                keycode: KeyCode::W,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), '1'),
            Some(KeyStroke {
                keycode: KeyCode::KEY_1,
                shift: true,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), '&'),
            Some(KeyStroke {
                keycode: KeyCode::KEY_1,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), 'é'),
            Some(KeyStroke {
                keycode: KeyCode::KEY_2,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(Some(&km), '@'),
            Some(KeyStroke {
                keycode: KeyCode::KEY_0,
                shift: false,
                altgr: true,
            })
        );
    }

    #[test]
    fn x11_keyboard_mapping_decodes_non_us_and_us_fallback_when_absent() {
        // Minimal X11 GetKeyboardMapping table (min_keycode=8, 6 keysyms per keycode)
        // encoding German QWERTZ on Y (evdev 21 -> X11 29), Z (evdev 44 -> X11 52), Q (evdev 16 -> X11 24).
        let min_kc: u8 = 8;
        let per: usize = 6;
        let mut table = vec![0u32; 60 * per];

        // X11 24 (evdev Q = 16): q, Q, q, Q, @, 0
        let q_idx = (24 - usize::from(min_kc)) * per;
        table[q_idx] = u32::from(b'q');
        table[q_idx + 1] = u32::from(b'Q');
        table[q_idx + 4] = u32::from(b'@');

        // X11 29 (evdev Y = 21): z, Z (Group1), y, Y (Group2)
        let y_idx = (29 - usize::from(min_kc)) * per;
        table[y_idx] = u32::from(b'z');
        table[y_idx + 1] = u32::from(b'Z');
        table[y_idx + 2] = u32::from(b'y');
        table[y_idx + 3] = u32::from(b'Y');

        // X11 52 (evdev Z = 44): y, Y (Group1), z, Z (Group2)
        let z_idx = (52 - usize::from(min_kc)) * per;
        table[z_idx] = u32::from(b'y');
        table[z_idx + 1] = u32::from(b'Y');
        table[z_idx + 2] = u32::from(b'z');
        table[z_idx + 3] = u32::from(b'Z');

        let km = ActiveKeymap::from_x11_mapping(min_kc, per as u8, &table);
        assert_eq!(
            km.decode_key_in_group(0, KeyCode::Y, false, false, false),
            Some('z')
        );
        assert_eq!(
            km.decode_key_in_group(0, KeyCode::Z, false, false, false),
            Some('y')
        );
        assert_eq!(
            km.decode_key_in_group(0, KeyCode::Q, false, false, true),
            Some('@')
        );
        assert_eq!(
            km.decode_key_in_group(1, KeyCode::Y, false, false, false),
            Some('y')
        );
        assert_eq!(
            km.decode_key_in_group(1, KeyCode::Z, false, false, false),
            Some('z')
        );

        // US QWERTY fallback when no keymap is available
        assert_eq!(
            resolve_snippet_char(None, 'z'),
            Some(KeyStroke {
                keycode: KeyCode::Z,
                shift: false,
                altgr: false,
            })
        );
        assert_eq!(
            resolve_snippet_char(None, '@'),
            Some(KeyStroke {
                keycode: KeyCode::KEY_2,
                shift: true,
                altgr: false,
            })
        );
    }

    #[test]
    fn from_layout_matches_generated_xkb_keymap_and_real_xkbcomp_de_fr() {
        let reg = LayoutRegistry::new();
        for code in ["en", "de", "fr", "pl"] {
            let def = reg.get(code);
            let from_def = ActiveKeymap::from_layout(def);
            let from_xkb = ActiveKeymap::from_xkb_keymap(&build_xkb_keymap(def));
            assert_eq!(
                from_def.lookup_char('z'),
                from_xkb.lookup_char('z'),
                "mismatch for 'z' in layout {code}"
            );
            assert_eq!(
                from_def.lookup_char('a'),
                from_xkb.lookup_char('a'),
                "mismatch for 'a' in layout {code}"
            );
        }

        // Also parse real xkbcomp-compiled German and French XKB keymaps when xkbcomp is installed.
        if Command::new("xkbcomp").arg("-version").output().is_err() {
            return;
        }
        for (xkb_layout, expected_q, expected_y, expected_1_base, expected_1_shift) in
            [("de", 'q', 'z', '1', '!'), ("fr", 'a', 'y', '&', '1')]
        {
            let spec = format!(
                "xkb_keymap {{\n\
                 xkb_keycodes {{ include \"evdev\" }};\n\
                 xkb_types {{ include \"complete\" }};\n\
                 xkb_compat {{ include \"complete\" }};\n\
                 xkb_symbols {{ include \"pc+{xkb_layout}+inet(evdev)\" }};\n\
                 }};\n"
            );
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
                .write_all(spec.as_bytes())
                .expect("write spec");
            let out = child.wait_with_output().expect("wait xkbcomp");
            if !out.status.success() {
                continue;
            }
            let compiled = String::from_utf8_lossy(&out.stdout);
            let km = ActiveKeymap::from_xkb_keymap(&compiled);
            assert_eq!(
                km.decode_key(KeyCode::Q, false, false, false),
                Some(expected_q),
                "xkbcomp {xkb_layout} Q"
            );
            assert_eq!(
                km.decode_key(KeyCode::Y, false, false, false),
                Some(expected_y),
                "xkbcomp {xkb_layout} Y"
            );
            assert_eq!(
                km.decode_key(KeyCode::KEY_1, false, false, false),
                Some(expected_1_base),
                "xkbcomp {xkb_layout} KEY_1 base"
            );
            assert_eq!(
                km.decode_key(KeyCode::KEY_1, true, false, false),
                Some(expected_1_shift),
                "xkbcomp {xkb_layout} KEY_1 shift"
            );
        }
    }
}
