//! Shared single-line inline text-field widget, XKB-aware key event normalization,
//! and unified `tiny-skia` + `cosmic-text` rendering helper used by both Settings
//! (`settings_view.rs`) and Panel Editor (`panel_editor.rs`).

use tiny_skia::Pixmap;
use wlboard_core::{Color, KeyCode, Point, Rect};
use wlboard_platform::ActiveKeymap;

use crate::canvas::{TextAlign, UiRenderer};

/// Character decoded from an active XKB/X11 keymap or marked for US QWERTY fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyText {
    /// Decoded through the active XKB/X11 keymap (`None` means the key produces no text
    /// in the active keymap and must not fall back to US QWERTY).
    Keymap(Option<char>),
    /// No active keymap was available; fall back to US QWERTY [`evdev_to_ascii`].
    FallbackUs,
}

impl KeyText {
    /// Decode a physical key event through an optional [`ActiveKeymap`], falling back to
    /// [`Self::FallbackUs`] only when no non-empty keymap is available.
    #[must_use]
    pub fn from_keymap(
        keymap: Option<&ActiveKeymap>,
        code: KeyCode,
        shift: bool,
        caps_lock: bool,
        altgr: bool,
    ) -> Self {
        match keymap.filter(|km| !km.is_empty()) {
            Some(km) => Self::Keymap(km.decode_key(code, shift, caps_lock, altgr)),
            None => Self::FallbackUs,
        }
    }

    /// Resolve the printable character to insert into an inline text field.
    #[must_use]
    pub fn resolve_char(self, code: KeyCode, shift: bool) -> Option<char> {
        match self {
            Self::Keymap(Some(ch)) if !ch.is_control() => Some(ch),
            Self::Keymap(_) => None,
            Self::FallbackUs => evdev_to_ascii(code, shift),
        }
    }

    /// Resolve a `Ctrl+<letter>` shortcut letter using the decoded character when available,
    /// falling back to the physical evdev keycode so `Ctrl+A` works on non-US layouts too.
    #[must_use]
    pub fn resolve_ctrl_shortcut(self, code: KeyCode) -> Option<char> {
        if let Self::Keymap(Some(ch)) = self
            && ch.is_ascii_alphabetic()
        {
            return Some(ch.to_ascii_lowercase());
        }
        match code {
            KeyCode::A => Some('a'),
            KeyCode::C => Some('c'),
            KeyCode::V => Some('v'),
            KeyCode::X => Some('x'),
            _ => None,
        }
    }
}

/// Normalized key event routed into Settings and Panel Editor inline text inputs.
#[derive(Debug, Clone, Copy)]
pub struct KeyInputEvent<'a> {
    pub code: KeyCode,
    pub shift: bool,
    pub ctrl: bool,
    pub text: KeyText,
    pub clipboard_text: Option<&'a str>,
}

/// Map standard US-QWERTY ASCII evdev keycodes when no XKB keymap is loaded.
#[must_use]
pub(crate) fn evdev_to_ascii(code: KeyCode, shift: bool) -> Option<char> {
    let ch = match code {
        KeyCode::A => 'a',
        KeyCode::B => 'b',
        KeyCode::C => 'c',
        KeyCode::D => 'd',
        KeyCode::E => 'e',
        KeyCode::F => 'f',
        KeyCode::G => 'g',
        KeyCode::H => 'h',
        KeyCode::I => 'i',
        KeyCode::J => 'j',
        KeyCode::K => 'k',
        KeyCode::L => 'l',
        KeyCode::M => 'm',
        KeyCode::N => 'n',
        KeyCode::O => 'o',
        KeyCode::P => 'p',
        KeyCode::Q => 'q',
        KeyCode::R => 'r',
        KeyCode::S => 's',
        KeyCode::T => 't',
        KeyCode::U => 'u',
        KeyCode::V => 'v',
        KeyCode::W => 'w',
        KeyCode::X => 'x',
        KeyCode::Y => 'y',
        KeyCode::Z => 'z',
        KeyCode::KEY_0 => return Some(if shift { ')' } else { '0' }),
        KeyCode::KEY_1 => return Some(if shift { '!' } else { '1' }),
        KeyCode::KEY_2 => return Some(if shift { '@' } else { '2' }),
        KeyCode::KEY_3 => return Some(if shift { '#' } else { '3' }),
        KeyCode::KEY_4 => return Some(if shift { '$' } else { '4' }),
        KeyCode::KEY_5 => return Some(if shift { '%' } else { '5' }),
        KeyCode::KEY_6 => return Some(if shift { '^' } else { '6' }),
        KeyCode::KEY_7 => return Some(if shift { '&' } else { '7' }),
        KeyCode::KEY_8 => return Some(if shift { '*' } else { '8' }),
        KeyCode::KEY_9 => return Some(if shift { '(' } else { '9' }),
        KeyCode::SPACE => ' ',
        KeyCode::MINUS => return Some(if shift { '_' } else { '-' }),
        KeyCode::EQUAL => return Some(if shift { '+' } else { '=' }),
        KeyCode::COMMA => return Some(if shift { '<' } else { ',' }),
        KeyCode::DOT => return Some(if shift { '>' } else { '.' }),
        KeyCode::SLASH => return Some(if shift { '?' } else { '/' }),
        KeyCode::SEMICOLON => return Some(if shift { ':' } else { ';' }),
        _ => return None,
    };
    Some(if shift && ch.is_ascii_alphabetic() {
        ch.to_ascii_uppercase()
    } else {
        ch
    })
}

/// Character acceptance and normalization rules for an inline [`TextField`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharFilter {
    /// Any non-control Unicode scalar value (Panel Editor names, labels, snippets).
    AnyNonControl,
    /// Preset names: Unicode alphanumeric, space, `-`, or `_`.
    PresetName,
    /// Language search filter: Unicode alphanumeric or space.
    LanguageSearch,
    /// Hex color digits (`0-9`, `A-F`), automatically uppercased.
    HexDigitUpper,
}

impl CharFilter {
    /// Validate and optionally transform a single candidate character.
    #[must_use]
    pub fn accept(self, ch: char) -> Option<char> {
        match self {
            Self::AnyNonControl => (!ch.is_control()).then_some(ch),
            Self::PresetName => {
                (ch.is_alphanumeric() || ch == ' ' || ch == '-' || ch == '_').then_some(ch)
            }
            Self::LanguageSearch => (ch.is_alphanumeric() || ch == ' ').then_some(ch),
            Self::HexDigitUpper => {
                let upper = ch.to_ascii_uppercase();
                upper.is_ascii_hexdigit().then_some(upper)
            }
        }
    }
}

/// Static editing constraints for a [`TextField`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFieldConfig {
    /// Maximum number of Unicode scalar values (`char`s) allowed, including any `locked_prefix`.
    pub max_chars: usize,
    /// Optional non-deletable leading prefix (e.g. `Some('#')` for hex color codes).
    pub locked_prefix: Option<char>,
    /// Character acceptance and normalization rule.
    pub filter: CharFilter,
    /// When `true`, [`TextField::commit`] trims whitespace and reverts to `original` if empty.
    pub trim_non_empty_on_commit: bool,
}

impl TextFieldConfig {
    /// Panel Editor panel-name field: up to 48 non-control chars, trimmed & non-empty on commit.
    #[must_use]
    pub const fn panel_name() -> Self {
        Self {
            max_chars: 48,
            locked_prefix: None,
            filter: CharFilter::AnyNonControl,
            trim_non_empty_on_commit: true,
        }
    }

    /// Panel Editor key label / shift label / snippet field: up to 48 non-control chars, verbatim on commit.
    #[must_use]
    pub const fn panel_key_text() -> Self {
        Self {
            max_chars: 48,
            locked_prefix: None,
            filter: CharFilter::AnyNonControl,
            trim_non_empty_on_commit: false,
        }
    }

    /// Settings preset-name input: up to 28 alphanumeric/space/`-`/`_` chars, trimmed on commit.
    #[must_use]
    pub const fn preset_name() -> Self {
        Self {
            max_chars: 28,
            locked_prefix: None,
            filter: CharFilter::PresetName,
            trim_non_empty_on_commit: true,
        }
    }

    /// Settings hex color input: `#` followed by up to 6 uppercase ASCII hex digits.
    #[must_use]
    pub const fn hex_color() -> Self {
        Self {
            max_chars: 7,
            locked_prefix: Some('#'),
            filter: CharFilter::HexDigitUpper,
            trim_non_empty_on_commit: false,
        }
    }

    /// Settings language search filter: up to 28 alphanumeric/space chars.
    #[must_use]
    pub const fn language_search() -> Self {
        Self {
            max_chars: 28,
            locked_prefix: None,
            filter: CharFilter::LanguageSearch,
            trim_non_empty_on_commit: false,
        }
    }
}

/// Result of committing a [`TextField`] draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitResult {
    /// Draft committed cleanly (`changed` is `true` iff `value != original`).
    Committed { value: String, changed: bool },
    /// Field requires a non-empty trimmed value, so the draft was reverted to `original`.
    RevertedEmpty { original: String },
}

/// Outcome of routing a [`KeyInputEvent`] into a [`TextField`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFieldOutcome {
    /// Key event was ignored (no state change).
    Ignored,
    /// Draft text content was modified (insert, backspace, delete, paste).
    TextChanged,
    /// Cursor position or selection changed without changing the text content.
    CursorOrSelectionChanged,
    /// User pressed `Ctrl+C` (contains selected text, or full text when nothing is selected).
    Copy(String),
    /// User pressed `Ctrl+X` (contains cut text, which may be empty if the field was empty).
    Cut(String),
    /// User pressed `Enter` / `KPENTER`.
    Commit,
    /// User pressed `Escape`.
    Cancel,
}

/// Shared single-line inline text-field state with draft buffering, Unicode-safe cursor,
/// range selection, clipboard shortcuts (`Ctrl+A`/`C`/`X`/`V`), and character filtering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextField {
    config: TextFieldConfig,
    original: String,
    draft: String,
    /// Caret position as a Unicode scalar (`char`) index in `0..=self.char_len()`.
    cursor: usize,
    /// Optional selection anchor as a `char` index. When `Some(a)` with `a != cursor`,
    /// the selected range is `a.min(cursor)..a.max(cursor)`.
    anchor: Option<usize>,
}

impl TextField {
    /// Create a new buffered text field initialized with `initial` and caret at the end.
    #[must_use]
    pub fn new(initial: String, config: TextFieldConfig) -> Self {
        let cursor = initial.chars().count();
        Self {
            config,
            original: initial.clone(),
            draft: initial,
            cursor,
            anchor: None,
        }
    }

    /// Return the live draft text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.draft
    }

    /// Return the original committed snapshot (restored on [`Self::revert`]).
    #[must_use]
    pub fn original(&self) -> &str {
        &self.original
    }

    /// Return the field configuration.
    #[must_use]
    pub const fn config(&self) -> TextFieldConfig {
        self.config
    }

    /// Return the number of Unicode scalar values (`char`s) in the live draft.
    #[must_use]
    pub fn char_len(&self) -> usize {
        self.draft.chars().count()
    }

    /// Return the current caret `char` index (`0..=self.char_len()`).
    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor.min(self.char_len())
    }

    /// Return the active non-empty selection range `(start, end)` in `char` indices, if any.
    #[must_use]
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let len = self.char_len();
        let anchor = self.anchor?.min(len);
        let cursor = self.cursor.min(len);
        if anchor == cursor {
            None
        } else {
            Some((anchor.min(cursor), anchor.max(cursor)))
        }
    }

    /// Return the currently selected slice, or `None` if no range is selected.
    #[must_use]
    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection_range()?;
        let b0 = char_to_byte(&self.draft, start);
        let b1 = char_to_byte(&self.draft, end);
        Some(&self.draft[b0..b1])
    }

    /// True if the entire non-empty draft is selected.
    #[must_use]
    pub fn is_all_selected(&self) -> bool {
        let len = self.char_len();
        len > 0 && self.selection_range() == Some((0, len))
    }

    /// True if the draft currently differs from the original snapshot.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.draft != self.original
    }

    /// Replace the draft text externally (moving the caret to the end and clearing selection).
    pub fn set_text(&mut self, text: String) {
        self.cursor = text.chars().count();
        self.draft = text;
        self.anchor = None;
    }

    /// Begin a fresh edit session from `initial`, resetting `original`, caret, and selection.
    pub fn begin_edit(&mut self, initial: String) {
        self.cursor = initial.chars().count();
        self.original = initial.clone();
        self.draft = initial;
        self.anchor = None;
    }

    /// Advance `original` to the current draft without moving the cursor or clearing focus.
    pub fn commit_snapshot(&mut self) {
        self.original.clone_from(&self.draft);
    }

    /// Select the entire draft text.
    pub fn select_all(&mut self) {
        let len = self.char_len();
        self.anchor = Some(0);
        self.cursor = len;
        if len == 0 {
            self.anchor = None;
        }
    }

    /// Clear any active selection without moving the cursor.
    pub fn clear_selection(&mut self) {
        self.anchor = None;
    }

    /// Commit the live draft according to [`TextFieldConfig::trim_non_empty_on_commit`].
    pub fn commit(&mut self) -> CommitResult {
        let value = if self.config.trim_non_empty_on_commit {
            let trimmed = self.draft.trim().to_owned();
            if trimmed.is_empty() {
                self.draft.clone_from(&self.original);
                self.cursor = self.char_len();
                self.anchor = None;
                return CommitResult::RevertedEmpty {
                    original: self.original.clone(),
                };
            }
            trimmed
        } else {
            self.draft.clone()
        };

        let changed = value != self.original;
        self.draft.clone_from(&value);
        self.original.clone_from(&value);
        self.cursor = self.char_len();
        self.anchor = None;
        CommitResult::Committed { value, changed }
    }

    /// Discard the live draft, restore `original`, reset caret to end, and return `original`.
    pub fn revert(&mut self) -> String {
        self.draft.clone_from(&self.original);
        self.cursor = self.char_len();
        self.anchor = None;
        self.original.clone()
    }

    /// Copy the active selection (or the entire non-empty draft when nothing is selected).
    #[must_use]
    pub fn copy(&self) -> Option<String> {
        if let Some(sel) = self.selected_text() {
            Some(sel.to_owned())
        } else if !self.draft.is_empty() {
            Some(self.draft.clone())
        } else {
            None
        }
    }

    /// Cut the active selection (or the entire draft when nothing is selected), preserving any
    /// `locked_prefix`, and return the cut text.
    pub fn cut(&mut self) -> String {
        if let Some((start, end)) = self.selection_range() {
            let b0 = char_to_byte(&self.draft, start);
            let b1 = char_to_byte(&self.draft, end);
            let copied = self.draft[b0..b1].to_owned();
            let _ = self.delete_selection();
            return copied;
        }

        let copied = self.draft.clone();
        if let Some(prefix) = self.config.locked_prefix {
            self.draft.clear();
            self.draft.push(prefix);
            self.cursor = 1;
        } else {
            self.draft.clear();
            self.cursor = 0;
        }
        self.anchor = None;
        copied
    }

    /// Route a normalized [`KeyInputEvent`] into this text field.
    pub fn handle_key_event(&mut self, event: KeyInputEvent<'_>) -> TextFieldOutcome {
        let code = event.code;
        let shift = event.shift;
        let ctrl = event.ctrl;

        if ctrl {
            return match event.text.resolve_ctrl_shortcut(code) {
                Some('a') => {
                    self.select_all();
                    TextFieldOutcome::CursorOrSelectionChanged
                }
                Some('c') => match self.copy() {
                    Some(txt) => TextFieldOutcome::Copy(txt),
                    None => TextFieldOutcome::Ignored,
                },
                Some('x') => TextFieldOutcome::Cut(self.cut()),
                Some('v') => match event.clipboard_text {
                    Some(clip) => self.paste(clip),
                    None => TextFieldOutcome::Ignored,
                },
                _ => TextFieldOutcome::Ignored,
            };
        }

        match code {
            KeyCode::ENTER | KeyCode::KPENTER => {
                self.anchor = None;
                TextFieldOutcome::Commit
            }
            KeyCode::ESC => TextFieldOutcome::Cancel,
            KeyCode::BACKSPACE => self.backspace(),
            KeyCode::DELETE => self.delete_forward(),
            KeyCode::LEFT => self.move_left(shift),
            KeyCode::RIGHT => self.move_right(shift),
            KeyCode::HOME => self.move_home(shift),
            KeyCode::END => self.move_end(shift),
            _ => match event.text.resolve_char(code, shift) {
                Some(ch) => self.insert_char(ch),
                None => TextFieldOutcome::Ignored,
            },
        }
    }

    /// Insert a single candidate character at the caret (replacing any active selection).
    pub fn insert_char(&mut self, ch: char) -> TextFieldOutcome {
        let Some(accepted) = self.config.filter.accept(ch) else {
            return TextFieldOutcome::Ignored;
        };
        if self.config.locked_prefix.is_some() {
            self.ensure_prefix();
        }
        let deleted_sel = self.delete_selection();
        let min_pos = self.min_editable_cursor();
        let insert_pos = self.cursor.max(min_pos).min(self.char_len());
        if self.char_len() < self.config.max_chars {
            let byte_idx = char_to_byte(&self.draft, insert_pos);
            self.draft.insert(byte_idx, accepted);
            self.cursor = insert_pos + 1;
            self.anchor = None;
            TextFieldOutcome::TextChanged
        } else if deleted_sel {
            TextFieldOutcome::TextChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    /// Paste `clip` at the caret (replacing any active selection), enforcing filter & `max_chars`.
    pub fn paste(&mut self, clip: &str) -> TextFieldOutcome {
        let filtered: Vec<char> = clip
            .chars()
            .filter_map(|c| self.config.filter.accept(c))
            .collect();
        if filtered.is_empty() {
            return TextFieldOutcome::Ignored;
        }

        if self.config.locked_prefix.is_some() {
            self.ensure_prefix();
        }

        // For hex color fields with no partial selection, pasting a full `#RRGGBB` or a string
        // that would exceed 6 hex digits replaces the whole value (preserving `#`) just like
        // copying a color from another app and pressing Ctrl+V directly into the hex box.
        if self.config.filter == CharFilter::HexDigitUpper
            && let Some(prefix) = self.config.locked_prefix
            && self.selection_range().is_none()
        {
            let max_digits = self.config.max_chars.saturating_sub(1);
            let cur_digits = self.char_len().saturating_sub(1);
            if clip.trim().starts_with(prefix) || cur_digits + filtered.len() > max_digits {
                self.draft.clear();
                self.draft.push(prefix);
                for &ch in filtered.iter().take(max_digits) {
                    self.draft.push(ch);
                }
                self.cursor = self.char_len();
                self.anchor = None;
                return TextFieldOutcome::TextChanged;
            }
        }

        let deleted_sel = self.delete_selection();
        let available = self.config.max_chars.saturating_sub(self.char_len());
        let to_insert = &filtered[..filtered.len().min(available)];
        if !to_insert.is_empty() {
            let min_pos = self.min_editable_cursor();
            let insert_pos = self.cursor.max(min_pos).min(self.char_len());
            let byte_idx = char_to_byte(&self.draft, insert_pos);
            let inserted: String = to_insert.iter().collect();
            self.draft.insert_str(byte_idx, &inserted);
            self.cursor = insert_pos + to_insert.len();
            self.anchor = None;
            TextFieldOutcome::TextChanged
        } else if deleted_sel {
            TextFieldOutcome::TextChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    /// Delete the active selection or the single character immediately before the caret.
    pub fn backspace(&mut self) -> TextFieldOutcome {
        if self.selection_range().is_some() {
            return if self.delete_selection() {
                TextFieldOutcome::TextChanged
            } else {
                TextFieldOutcome::CursorOrSelectionChanged
            };
        }
        let min_pos = self.min_editable_cursor();
        let pos = self.cursor.min(self.char_len());
        if pos > min_pos {
            let b0 = char_to_byte(&self.draft, pos - 1);
            let b1 = char_to_byte(&self.draft, pos);
            self.draft.replace_range(b0..b1, "");
            self.cursor = pos - 1;
            TextFieldOutcome::TextChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    /// Delete the active selection or the single character immediately after the caret.
    pub fn delete_forward(&mut self) -> TextFieldOutcome {
        if self.selection_range().is_some() {
            return if self.delete_selection() {
                TextFieldOutcome::TextChanged
            } else {
                TextFieldOutcome::CursorOrSelectionChanged
            };
        }
        let len = self.char_len();
        let pos = self.cursor.max(self.min_editable_cursor()).min(len);
        if pos < len {
            let b0 = char_to_byte(&self.draft, pos);
            let b1 = char_to_byte(&self.draft, pos + 1);
            self.draft.replace_range(b0..b1, "");
            self.cursor = pos;
            TextFieldOutcome::TextChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    fn move_left(&mut self, extend_selection: bool) -> TextFieldOutcome {
        let min_pos = self.min_editable_cursor();
        let len = self.char_len();
        self.cursor = self.cursor.min(len);
        let prev = (self.cursor, self.anchor);

        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = self.cursor.saturating_sub(1).max(min_pos);
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else if let Some((start, _end)) = self.selection_range() {
            self.cursor = start.max(min_pos);
            self.anchor = None;
        } else {
            self.cursor = self.cursor.saturating_sub(1).max(min_pos);
            self.anchor = None;
        }

        if (self.cursor, self.anchor) != prev {
            TextFieldOutcome::CursorOrSelectionChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    fn move_right(&mut self, extend_selection: bool) -> TextFieldOutcome {
        let len = self.char_len();
        self.cursor = self.cursor.min(len);
        let prev = (self.cursor, self.anchor);

        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = (self.cursor + 1).min(len);
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else if let Some((_start, end)) = self.selection_range() {
            self.cursor = end;
            self.anchor = None;
        } else {
            self.cursor = (self.cursor + 1).min(len);
            self.anchor = None;
        }

        if (self.cursor, self.anchor) != prev {
            TextFieldOutcome::CursorOrSelectionChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    fn move_home(&mut self, extend_selection: bool) -> TextFieldOutcome {
        let target = self.min_editable_cursor();
        let len = self.char_len();
        self.cursor = self.cursor.min(len);
        let prev = (self.cursor, self.anchor);

        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = target;
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = target;
            self.anchor = None;
        }

        if (self.cursor, self.anchor) != prev {
            TextFieldOutcome::CursorOrSelectionChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    fn move_end(&mut self, extend_selection: bool) -> TextFieldOutcome {
        let target = self.char_len();
        self.cursor = self.cursor.min(target);
        let prev = (self.cursor, self.anchor);

        if extend_selection {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
            self.cursor = target;
            if self.anchor == Some(self.cursor) {
                self.anchor = None;
            }
        } else {
            self.cursor = target;
            self.anchor = None;
        }

        if (self.cursor, self.anchor) != prev {
            TextFieldOutcome::CursorOrSelectionChanged
        } else {
            TextFieldOutcome::Ignored
        }
    }

    fn min_editable_cursor(&self) -> usize {
        if let Some(prefix) = self.config.locked_prefix
            && self.draft.starts_with(prefix)
        {
            1
        } else {
            0
        }
    }

    fn ensure_prefix(&mut self) {
        if let Some(prefix) = self.config.locked_prefix
            && !self.draft.starts_with(prefix)
        {
            self.draft.insert(0, prefix);
            let len = self.char_len();
            self.cursor = (self.cursor + 1).min(len);
            if let Some(ref mut a) = self.anchor {
                *a = (*a + 1).min(len);
            }
        }
    }

    fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        let min_pos = self.min_editable_cursor();
        let eff_start = start.max(min_pos);
        self.anchor = None;
        if eff_start < end {
            let b0 = char_to_byte(&self.draft, eff_start);
            let b1 = char_to_byte(&self.draft, end);
            self.draft.replace_range(b0..b1, "");
            self.cursor = eff_start;
            true
        } else {
            self.cursor = eff_start.min(self.char_len());
            false
        }
    }
}

/// Convert a Unicode scalar (`char`) index to a guaranteed valid UTF-8 byte offset in `s`.
#[must_use]
pub(crate) fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map_or(s.len(), |(byte_idx, _)| byte_idx)
}

/// Format `text` with an inline caret `|` inserted at the UTF-8-safe `cursor` char index.
#[must_use]
pub fn format_with_caret(text: &str, cursor: usize) -> String {
    let byte_idx = char_to_byte(text, cursor);
    let mut out = String::with_capacity(text.len() + 1);
    out.push_str(&text[..byte_idx]);
    out.push('|');
    out.push_str(&text[byte_idx..]);
    out
}

/// Visual styling parameters for [`render_text_field`].
#[derive(Debug, Clone, Copy)]
pub struct TextFieldStyle {
    pub bg: Color,
    pub border: Color,
    pub focused_border: Color,
    pub selection_bg: Color,
    pub text_color: Color,
    pub placeholder_color: Color,
    pub corner_radius: f32,
    pub border_width: f32,
    pub focused_border_width: f32,
    pub font_size: f32,
    pub font_weight: u16,
    pub placeholder_weight: u16,
    pub padding_left: f32,
    pub padding_right: f32,
    /// When `true`, full-field selection tints the entire rounded input background (Settings style);
    /// when `false`, draws an inset rounded highlight inside the input box (Panel Editor style).
    pub full_box_selection_tint: bool,
}

/// Optional caption label rendered above a text field via [`render_labeled_text_field`].
#[derive(Debug, Clone, Copy)]
pub struct TextFieldLabel<'a> {
    pub text: &'a str,
    pub rect: Rect,
    pub color: Color,
    pub font_size: f32,
    pub font_weight: u16,
}

/// Borrowed view state passed into [`render_text_field`].
#[derive(Debug, Clone, Copy)]
pub struct TextFieldRender<'a> {
    pub rect: Rect,
    pub text: &'a str,
    pub placeholder: Option<&'a str>,
    pub focused: bool,
    /// Caret position as a `char` index (`0..=text.chars().count()`).
    pub cursor: usize,
    /// Optional selected `char` index range `(start, end)` with `start < end`.
    pub selection: Option<(usize, usize)>,
    pub style: TextFieldStyle,
}

impl<'a> TextFieldRender<'a> {
    /// Build a [`TextFieldRender`] from an active [`TextField`] if focused, or fallback text otherwise.
    #[must_use]
    pub fn from_active_or_fallback(
        rect: Rect,
        fallback_text: &'a str,
        active: Option<&'a TextField>,
        fallback_focused: bool,
        fallback_selection_all: bool,
        placeholder: Option<&'a str>,
        style: TextFieldStyle,
    ) -> Self {
        if let Some(field) = active {
            Self {
                rect,
                text: field.text(),
                placeholder,
                focused: true,
                cursor: field.cursor(),
                selection: field.selection_range(),
                style,
            }
        } else {
            let len = fallback_text.chars().count();
            Self {
                rect,
                text: fallback_text,
                placeholder,
                focused: fallback_focused,
                cursor: len,
                selection: (fallback_focused && fallback_selection_all && len > 0)
                    .then_some((0, len)),
                style,
            }
        }
    }

    /// True if logical pointer coordinate `p` falls inside this text field's hit box.
    #[must_use]
    pub fn hit_test(&self, p: Point) -> bool {
        self.rect.contains(p)
    }
}

/// Render a single-line text field (box, selection highlight, focus ring, caret or placeholder)
/// and return its interactive hit [`Rect`].
pub fn render_text_field(
    renderer: &mut UiRenderer,
    pixmap: &mut Pixmap,
    field: &TextFieldRender<'_>,
    scale: f32,
) -> Rect {
    let char_len = field.text.chars().count();
    let selection = if field.focused {
        field.selection.and_then(|(s, e)| {
            let s = s.min(char_len);
            let e = e.min(char_len);
            (s < e).then_some((s, e))
        })
    } else {
        None
    };
    let is_full_selection = selection == Some((0, char_len)) && char_len > 0;
    let style = field.style;

    // 1. Input box background (with optional full-box tint on Select All).
    let box_fill = if is_full_selection && style.full_box_selection_tint {
        style.selection_bg
    } else {
        style.bg
    };
    UiRenderer::fill_rounded_rect(pixmap, field.rect, style.corner_radius, box_fill, scale);

    // 2. Selection highlight overlay (inset full-selection box or measured partial range).
    let text_rect = Rect::new(
        field.rect.x + style.padding_left,
        field.rect.y,
        (field.rect.w - style.padding_left - style.padding_right).max(1.0),
        field.rect.h,
    );
    if let Some((start, end)) = selection {
        if is_full_selection && !style.full_box_selection_tint {
            UiRenderer::fill_rounded_rect(
                pixmap,
                field.rect.inset(3.0),
                (style.corner_radius - 2.0).max(2.0),
                style.selection_bg,
                scale,
            );
        } else if !is_full_selection {
            let b0 = char_to_byte(field.text, start);
            let b1 = char_to_byte(field.text, end);
            let x0 = renderer.measure_text_width(
                &field.text[..b0],
                style.font_size,
                style.font_weight,
                scale,
            );
            let x1 = renderer.measure_text_width(
                &field.text[..b1],
                style.font_size,
                style.font_weight,
                scale,
            );
            let max_x = text_rect.x + text_rect.w;
            let hl_x0 = (text_rect.x + x0).clamp(text_rect.x, max_x);
            let hl_x1 = (text_rect.x + x1).clamp(hl_x0, max_x);
            let hl_w = (hl_x1 - hl_x0).max(3.0).min(max_x - hl_x0);
            if hl_w > 0.5 && field.rect.h > 6.0 {
                UiRenderer::fill_rounded_rect(
                    pixmap,
                    Rect::new(hl_x0, field.rect.y + 3.0, hl_w, field.rect.h - 6.0),
                    2.5,
                    style.selection_bg,
                    scale,
                );
            }
        }
    }

    // 3. Focus or idle border stroke.
    UiRenderer::stroke_rounded_rect(
        pixmap,
        field.rect,
        style.corner_radius,
        if field.focused {
            style.focused_border_width
        } else {
            style.border_width
        },
        if field.focused {
            style.focused_border
        } else {
            style.border
        },
        scale,
    );

    // 4. Text content, inline caret, or placeholder.
    let (display, fg, weight) = if !field.focused && field.text.is_empty() {
        if let Some(ph) = field.placeholder {
            (
                ph.to_owned(),
                style.placeholder_color,
                style.placeholder_weight,
            )
        } else {
            (String::new(), style.text_color, style.font_weight)
        }
    } else if field.focused && selection.is_none() {
        (
            format_with_caret(field.text, field.cursor.min(char_len)),
            style.text_color,
            style.font_weight,
        )
    } else {
        (field.text.to_owned(), style.text_color, style.font_weight)
    };

    renderer.draw_text(
        pixmap,
        &display,
        text_rect,
        style.font_size,
        weight,
        fg,
        TextAlign::Left,
        scale,
    );

    field.rect
}

/// Render a caption label above a single-line text field and return the interactive input [`Rect`].
pub fn render_labeled_text_field(
    renderer: &mut UiRenderer,
    pixmap: &mut Pixmap,
    label: TextFieldLabel<'_>,
    field: &TextFieldRender<'_>,
    scale: f32,
) -> Rect {
    renderer.draw_text(
        pixmap,
        label.text,
        label.rect,
        label.font_size,
        label.font_weight,
        label.color,
        TextAlign::Left,
        scale,
    );
    render_text_field(renderer, pixmap, field, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_ev(code: KeyCode, shift: bool, ctrl: bool) -> KeyInputEvent<'static> {
        KeyInputEvent {
            code,
            shift,
            ctrl,
            text: KeyText::FallbackUs,
            clipboard_text: None,
        }
    }

    fn paste_ev(clip: &str) -> KeyInputEvent<'_> {
        KeyInputEvent {
            code: KeyCode::V,
            shift: false,
            ctrl: true,
            text: KeyText::FallbackUs,
            clipboard_text: Some(clip),
        }
    }

    fn char_ev(ch: char) -> KeyInputEvent<'static> {
        KeyInputEvent {
            code: KeyCode::A,
            shift: false,
            ctrl: false,
            text: KeyText::Keymap(Some(ch)),
            clipboard_text: None,
        }
    }

    #[test]
    fn cursor_movement_mid_insert_backspace_and_delete() {
        let mut f = TextField::new("Hello".to_owned(), TextFieldConfig::panel_key_text());
        assert_eq!(f.cursor(), 5);

        // Move left twice ("Hel|lo") and insert "X" -> "HelXlo" (cursor 4).
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::LEFT, false, false)),
            TextFieldOutcome::CursorOrSelectionChanged
        );
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::LEFT, false, false)),
            TextFieldOutcome::CursorOrSelectionChanged
        );
        assert_eq!(f.cursor(), 3);
        assert_eq!(format_with_caret(f.text(), f.cursor()), "Hel|lo");

        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::X, true, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "HelXlo");
        assert_eq!(f.cursor(), 4);

        // Delete forward removes 'l' -> "HelXo" (cursor stays 4).
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::DELETE, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "HelXo");
        assert_eq!(f.cursor(), 4);

        // Home moves to 0; Delete removes 'H'; End moves to end; Backspace removes 'o'.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::HOME, false, false)),
            TextFieldOutcome::CursorOrSelectionChanged
        );
        assert_eq!(f.cursor(), 0);
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::LEFT, false, false)),
            TextFieldOutcome::Ignored
        );
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::DELETE, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "elXo");
        assert_eq!(f.cursor(), 0);

        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::END, false, false)),
            TextFieldOutcome::CursorOrSelectionChanged
        );
        assert_eq!(f.cursor(), 4);
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::DELETE, false, false)),
            TextFieldOutcome::Ignored
        );
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::BACKSPACE, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "elX");
        assert_eq!(f.cursor(), 3);
    }

    #[test]
    fn shift_selection_copy_cut_paste_and_collapse() {
        let mut f = TextField::new("Alpha Beta".to_owned(), TextFieldConfig::panel_key_text());

        // Shift+Left x 4 selects "Beta".
        for _ in 0..4 {
            assert_eq!(
                f.handle_key_event(key_ev(KeyCode::LEFT, true, false)),
                TextFieldOutcome::CursorOrSelectionChanged
            );
        }
        assert_eq!(f.selection_range(), Some((6, 10)));
        assert_eq!(f.selected_text(), Some("Beta"));
        assert!(!f.is_all_selected());

        // Ctrl+C copies only the active selection.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::C, false, true)),
            TextFieldOutcome::Copy("Beta".to_owned())
        );

        // Ctrl+X cuts only the active selection.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::X, false, true)),
            TextFieldOutcome::Cut("Beta".to_owned())
        );
        assert_eq!(f.text(), "Alpha ");
        assert_eq!(f.cursor(), 6);
        assert_eq!(f.selection_range(), None);

        // Paste inserts at caret.
        assert_eq!(
            f.handle_key_event(paste_ev("Gamma")),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "Alpha Gamma");
        assert_eq!(f.cursor(), 11);

        // Home, Shift+Right x 5 selects "Alpha"; Left collapses to start (0).
        f.handle_key_event(key_ev(KeyCode::HOME, false, false));
        for _ in 0..5 {
            f.handle_key_event(key_ev(KeyCode::RIGHT, true, false));
        }
        assert_eq!(f.selected_text(), Some("Alpha"));
        f.handle_key_event(key_ev(KeyCode::LEFT, false, false));
        assert_eq!(f.selection_range(), None);
        assert_eq!(f.cursor(), 0);

        // Shift+End selects entire text -> is_all_selected() == true; Right collapses to end.
        f.handle_key_event(key_ev(KeyCode::END, true, false));
        assert!(f.is_all_selected());
        f.handle_key_event(key_ev(KeyCode::RIGHT, false, false));
        assert_eq!(f.selection_range(), None);
        assert_eq!(f.cursor(), 11);

        // Ctrl+A + typing replaces whole field cleanly.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::A, false, true)),
            TextFieldOutcome::CursorOrSelectionChanged
        );
        assert!(f.is_all_selected());
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::Z, true, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "Z");
        assert_eq!(f.cursor(), 1);
    }

    #[test]
    fn hex_color_preserves_hash_prefix_across_backspace_cut_select_all_and_paste() {
        let mut f = TextField::new("#1E88E5".to_owned(), TextFieldConfig::hex_color());

        // Ctrl+C without selection copies full hex string.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::C, false, true)),
            TextFieldOutcome::Copy("#1E88E5".to_owned())
        );

        // Home stops after '#' so leading '#' is never editable.
        f.handle_key_event(key_ev(KeyCode::HOME, false, false));
        assert_eq!(f.cursor(), 1);
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::BACKSPACE, false, false)),
            TextFieldOutcome::Ignored
        );
        assert_eq!(f.text(), "#1E88E5");

        // Ctrl+A + Ctrl+X copies full "#1E88E5" and leaves "#".
        f.handle_key_event(key_ev(KeyCode::A, false, true));
        assert!(f.is_all_selected());
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::X, false, true)),
            TextFieldOutcome::Cut("#1E88E5".to_owned())
        );
        assert_eq!(f.text(), "#");
        assert_eq!(f.cursor(), 1);

        // Non-hex chars are ignored; valid hex chars are uppercased.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::G, false, false)),
            TextFieldOutcome::Ignored
        );
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::A, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "#A");

        // Pasting full "#ff00aa" replaces cleanly and uppercases to "#FF00AA".
        assert_eq!(
            f.handle_key_event(paste_ev("#ff00aa")),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "#FF00AA");

        // Partial selection of last 2 hex digits + paste replaces only those digits.
        f.handle_key_event(key_ev(KeyCode::LEFT, true, false));
        f.handle_key_event(key_ev(KeyCode::LEFT, true, false));
        assert_eq!(f.selected_text(), Some("AA"));
        assert_eq!(
            f.handle_key_event(paste_ev("33")),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "#FF0033");

        // Pasting non-hex garbage is ignored without clobbering the valid hex.
        assert_eq!(
            f.handle_key_event(paste_ev("xyz-!!!")),
            TextFieldOutcome::Ignored
        );
        assert_eq!(f.text(), "#FF0033");
    }

    #[test]
    fn draft_commit_trim_and_escape_revert() {
        let mut f = TextField::new("Original".to_owned(), TextFieldConfig::panel_name());
        f.handle_key_event(key_ev(KeyCode::A, false, true));
        f.handle_key_event(paste_ev("  Renamed Panel  "));
        assert!(f.is_dirty());
        assert_eq!(f.text(), "  Renamed Panel  ");

        // Escape signals Cancel; revert restores Original.
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::ESC, false, false)),
            TextFieldOutcome::Cancel
        );
        assert_eq!(f.revert(), "Original");
        assert_eq!(f.text(), "Original");
        assert!(!f.is_dirty());

        // Whitespace-only commit on trim_non_empty_on_commit reverts cleanly.
        f.handle_key_event(key_ev(KeyCode::A, false, true));
        f.handle_key_event(paste_ev("   "));
        assert_eq!(
            f.commit(),
            CommitResult::RevertedEmpty {
                original: "Original".to_owned()
            }
        );
        assert_eq!(f.text(), "Original");

        // Valid padded draft trims and commits.
        f.handle_key_event(key_ev(KeyCode::A, false, true));
        f.handle_key_event(paste_ev("  New Name  "));
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::ENTER, false, false)),
            TextFieldOutcome::Commit
        );
        assert_eq!(
            f.commit(),
            CommitResult::Committed {
                value: "New Name".to_owned(),
                changed: true,
            }
        );
        assert_eq!(f.text(), "New Name");
        assert_eq!(f.original(), "New Name");
        assert!(!f.is_dirty());
    }

    #[test]
    fn unicode_multibyte_cursor_selection_and_editing_never_panic() {
        // Mix of 1-byte ASCII, 2-byte ü/é, 3-byte €/日, and 4-byte emoji 🚀.
        let initial = "Büro € 日本🚀".to_owned();
        let mut f = TextField::new(initial, TextFieldConfig::panel_key_text());
        assert_eq!(f.char_len(), 10);
        assert_eq!(f.cursor(), 10);

        // Walk cursor left across emoji, CJK, Euro, umlaut without panicking.
        for _ in 0..5 {
            f.handle_key_event(key_ev(KeyCode::LEFT, false, false));
        }
        assert_eq!(f.cursor(), 5);
        assert_eq!(format_with_caret(f.text(), f.cursor()), "Büro |€ 日本🚀");

        // Select "€ 日" (3 chars: '€', ' ', '日') via Shift+Right x 3 and copy/cut.
        for _ in 0..3 {
            f.handle_key_event(key_ev(KeyCode::RIGHT, true, false));
        }
        assert_eq!(f.selected_text(), Some("€ 日"));
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::C, false, true)),
            TextFieldOutcome::Copy("€ 日".to_owned())
        );
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::X, false, true)),
            TextFieldOutcome::Cut("€ 日".to_owned())
        );
        assert_eq!(f.text(), "Büro 本🚀");
        assert_eq!(f.cursor(), 5);

        // Insert multi-byte 'é' at middle cursor, Backspace, Delete over 4-byte emoji.
        assert_eq!(
            f.handle_key_event(char_ev('é')),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "Büro é本🚀");
        assert_eq!(f.cursor(), 6);

        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::DELETE, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "Büro é🚀");
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::DELETE, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "Büro é");
        assert_eq!(
            f.handle_key_event(key_ev(KeyCode::BACKSPACE, false, false)),
            TextFieldOutcome::TextChanged
        );
        assert_eq!(f.text(), "Büro ");
    }

    #[test]
    fn render_text_field_handles_placeholder_mid_caret_and_partial_selection() {
        let mut renderer = UiRenderer::new();
        let style = TextFieldStyle {
            bg: Color::rgb(24, 24, 30),
            border: Color::rgb(80, 80, 95),
            focused_border: Color::rgb(56, 189, 248),
            selection_bg: Color::rgba(56, 189, 248, 90),
            text_color: Color::rgb(240, 240, 245),
            placeholder_color: Color::rgb(140, 145, 160),
            corner_radius: 6.0,
            border_width: 1.0,
            focused_border_width: 1.8,
            font_size: 11.5,
            font_weight: 500,
            placeholder_weight: 400,
            padding_left: 8.0,
            padding_right: 6.0,
            full_box_selection_tint: false,
        };
        let rect = Rect::new(10.0, 10.0, 200.0, 28.0);

        // 1. Unfocused placeholder
        let mut pm = Pixmap::new(220, 48).expect("pixmap");
        let empty = TextFieldRender::from_active_or_fallback(
            rect,
            "",
            None,
            false,
            false,
            Some("Enter name..."),
            style,
        );
        assert_eq!(render_text_field(&mut renderer, &mut pm, &empty, 1.0), rect);
        assert!(empty.hit_test(Point::new(20.0, 20.0)));
        assert!(!empty.hit_test(Point::new(2.0, 2.0)));
        assert!(pm.data().iter().any(|&b| b != 0));

        // 2. Focused with mid-string caret on Unicode text
        let mut field = TextField::new("Büro €".to_owned(), TextFieldConfig::preset_name());
        field.handle_key_event(key_ev(KeyCode::LEFT, false, false));
        field.handle_key_event(key_ev(KeyCode::LEFT, false, false));
        let mut pm_caret = Pixmap::new(220, 48).expect("pixmap");
        let with_caret = TextFieldRender::from_active_or_fallback(
            rect,
            "",
            Some(&field),
            true,
            false,
            None,
            style,
        );
        render_text_field(&mut renderer, &mut pm_caret, &with_caret, 1.0);
        assert!(pm_caret.data().iter().any(|&b| b != 0));

        // 3. Focused with partial selection
        field.handle_key_event(key_ev(KeyCode::LEFT, true, false));
        field.handle_key_event(key_ev(KeyCode::LEFT, true, false));
        assert_eq!(field.selection_range(), Some((2, 4)));
        let mut pm_sel = Pixmap::new(220, 48).expect("pixmap");
        let with_sel = TextFieldRender::from_active_or_fallback(
            rect,
            "",
            Some(&field),
            true,
            false,
            None,
            style,
        );
        render_text_field(&mut renderer, &mut pm_sel, &with_sel, 1.0);
        assert_ne!(pm_caret.data(), pm_sel.data());
    }
}
