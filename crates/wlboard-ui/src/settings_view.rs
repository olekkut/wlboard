//! Built-in themed Wayland `xdg_toplevel` **Customize wlboard** Settings & Presets window
//! rendered with the exact same `tiny-skia` + `cosmic-text` + `resvg` engine.

use std::path::PathBuf;

use tiny_skia::{Pixmap, Transform};
use wlboard_core::{
    ACCENT_SWATCHES, AppConfig, AppearanceSettings, Color, ColorSlot, IconId, KeyCode,
    KeyboardState, KeycapStyle, Point, PresetStore, Rect, ThemeBase,
};
use wlboard_platform::{KdeLockscreenStatus, detect_kde_lockscreen_status};

use crate::canvas::{TextAlign, UiRenderer};
pub use crate::text_field::{KeyInputEvent, KeyText};
use crate::text_field::{
    TextField, TextFieldConfig, TextFieldOutcome, TextFieldRender, TextFieldStyle,
    render_text_field,
};

pub const SETTINGS_DEFAULT_WIDTH: u32 = 720;
pub const SETTINGS_DEFAULT_HEIGHT: u32 = 640;

const LANG_PICKER_PAGE_SIZE: usize = 12;

/// Active tab inside the built-in Settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Sizes,
    Layout,
    Behavior,
}

/// Which inline text input currently owns keyboard focus inside Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusedField {
    PresetName,
    HexColor,
    LanguageSearch,
}

/// Interactive slider identifiers across Appearance & Sizes tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderId {
    OutlineWidth,
    KeyBorderWidth,
    Opacity,
    FontScale,
    LetterFontScale,
    SubLabelScale,
    ModifierFontScale,
    MediaIconScale,
    KeyIconScale,
    CornerRadius,
    KeySpacing,
}

/// Interactive toggle identifiers across all Settings tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleId {
    KeycapShadow,
    SystemLayoutSync,
    AutoRegisterKdeLayouts,
    FastSwitcher,
    PanelSwitcher,
    MediaRow,
    AltGrAmberHints,
    StickyModifierLock,
    StartMinimized,
}

/// Action dispatched when the user interacts with a Settings control.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    None,
    Redraw,
    /// User pressed an empty header or background region — initiate native compositor window move.
    StartWindowMove,
    ConfigChanged,
    LayoutChanged(String),
    CopyText(String),
    OpenFolder(PathBuf),
    OpenPanelEditor,
    EnableKdeLockscreen,
    DisableKdeLockscreen,
    DisableKdeMouseOverride,
    EnableSddm,
    DisableSddm,
    CloseSettings,
    QuitApp,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ActiveDrag {
    SvSquare(Rect),
    HueBar(Rect),
    Slider(SliderId, Rect),
}

#[derive(Debug, Clone)]
enum ControlHit {
    Tab(SettingsTab),
    CloseButton,
    SelectPreset(String),
    PresetNameInput,
    CopyPresetName,
    SavePreset,
    DeletePreset,
    OpenFolder(PathBuf),
    ThemeBase(ThemeBase),
    AccentSwatch(Color),
    ColorSlotChip(ColorSlot),
    SvSquare(Rect),
    HueBar(Rect),
    HexInput,
    CopyHex,
    Slider(SliderId, Rect),
    FontWeight(u16),
    Toggle(ToggleId),
    ResetDefaults,
    ResetSizes,
    PanelPill(String),
    OpenPanelEditor,
    KeycapStyle(KeycapStyle),
    LayoutCard(String),
    RemoveLanguage(String),
    MoveVisibleLang(String, isize),
    OpenLangPicker,
    CloseLangPicker,
    LangSearchInput,
    LangPickerToggle(String),
    LangPickerPage(isize),
    EnableKdeLockscreen,
    DisableKdeLockscreen,
    DisableKdeMouseOverride,
    EnableSddm,
    DisableSddm,
    QuitButton,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveSettingsEdit {
    field: FocusedField,
    text: TextField,
}

impl ActiveSettingsEdit {
    fn new(field: FocusedField, initial: String) -> Self {
        let config = match field {
            FocusedField::PresetName => TextFieldConfig::preset_name(),
            FocusedField::HexColor => TextFieldConfig::hex_color(),
            FocusedField::LanguageSearch => TextFieldConfig::language_search(),
        };
        Self {
            field,
            text: TextField::new(initial, config),
        }
    }
}

struct SettingsTextFieldSpec<'a> {
    field: FocusedField,
    rect: Rect,
    placeholder: Option<&'a str>,
    style: TextFieldStyle,
    hit: ControlHit,
}

/// Complete state for the built-in `Customize wlboard` Settings & Presets window.
#[derive(Debug, Clone)]
pub struct SettingsView {
    pub tab: SettingsTab,
    pub selected_slot: ColorSlot,
    pub hsv: (f32, f32, f32),
    pub hex_input: String,
    pub preset_name_input: String,
    pub focused_field: Option<FocusedField>,
    pub selection_all: bool,
    pub status_message: Option<String>,
    pub status_folder: Option<PathBuf>,
    pub display_backend_label: String,
    pub lang_picker_open: bool,
    pub lang_search_input: String,
    pub lang_picker_page: usize,
    pub kde_lockscreen_status: KdeLockscreenStatus,
    pub width: f32,
    pub height: f32,
    active_edit: Option<ActiveSettingsEdit>,
    active_drag: Option<ActiveDrag>,
    hits: Vec<(Rect, ControlHit)>,
}

impl Default for SettingsView {
    fn default() -> Self {
        Self::new(&AppearanceSettings::default())
    }
}

impl SettingsView {
    #[must_use]
    pub fn new(appearance: &AppearanceSettings) -> Self {
        let initial_color = appearance.colors.get(ColorSlot::Accent);
        Self {
            tab: SettingsTab::Appearance,
            selected_slot: ColorSlot::Accent,
            hsv: initial_color.to_hsv(),
            hex_input: initial_color.to_hex(),
            preset_name_input: String::new(),
            focused_field: None,
            selection_all: false,
            status_message: None,
            status_folder: None,
            display_backend_label: "Wayland Layer-Shell (zwlr_layer_shell_v1)".to_owned(),
            lang_picker_open: false,
            lang_search_input: String::new(),
            lang_picker_page: 0,
            kde_lockscreen_status: detect_kde_lockscreen_status(),
            width: SETTINGS_DEFAULT_WIDTH as f32,
            height: SETTINGS_DEFAULT_HEIGHT as f32,
            active_edit: None,
            active_drag: None,
            hits: Vec::new(),
        }
    }

    pub fn refresh_system_status(&mut self) {
        self.kde_lockscreen_status = detect_kde_lockscreen_status();
    }

    pub fn sync_from_appearance(&mut self, appearance: &AppearanceSettings) {
        let color = appearance.colors.get(self.selected_slot);
        self.hsv = color.to_hsv();
        self.hex_input = color.to_hex();
        if let Some(ref mut active) = self.active_edit
            && active.field == FocusedField::HexColor
        {
            active.text.begin_edit(self.hex_input.clone());
        }
    }

    fn field_value(&self, field: FocusedField) -> &str {
        match field {
            FocusedField::PresetName => &self.preset_name_input,
            FocusedField::HexColor => &self.hex_input,
            FocusedField::LanguageSearch => &self.lang_search_input,
        }
    }

    fn field_value_mut(&mut self, field: FocusedField) -> &mut String {
        match field {
            FocusedField::PresetName => &mut self.preset_name_input,
            FocusedField::HexColor => &mut self.hex_input,
            FocusedField::LanguageSearch => &mut self.lang_search_input,
        }
    }

    fn focus_field(&mut self, field: FocusedField) {
        let current = self.field_value(field).to_owned();
        if let Some(ref mut edit) = self.active_edit
            && edit.field == field
            && edit.text.text() == current
        {
            edit.text.clear_selection();
        } else {
            self.active_edit = Some(ActiveSettingsEdit::new(field, current));
        }
        self.sync_edit_to_fields();
    }

    fn clear_focus(&mut self) {
        self.active_edit = None;
        self.focused_field = None;
        self.selection_all = false;
    }

    fn ensure_active_edit(&mut self) -> Option<&mut ActiveSettingsEdit> {
        let field = self.focused_field?;
        let current = self.field_value(field).to_owned();
        let needs_init = self
            .active_edit
            .as_ref()
            .is_none_or(|edit| edit.field != field);
        if needs_init {
            let mut edit = ActiveSettingsEdit::new(field, current);
            if self.selection_all {
                edit.text.select_all();
            }
            self.active_edit = Some(edit);
        } else if let Some(ref mut edit) = self.active_edit {
            if edit.text.text() != current {
                edit.text.set_text(current);
            }
            if self.selection_all && !edit.text.is_all_selected() {
                edit.text.select_all();
            } else if !self.selection_all && edit.text.is_all_selected() {
                edit.text.clear_selection();
            }
        }
        self.active_edit.as_mut()
    }

    fn sync_edit_to_fields(&mut self) {
        if let Some(ref edit) = self.active_edit {
            let field = edit.field;
            let text = edit.text.text().to_owned();
            let all_selected = edit.text.is_all_selected();
            *self.field_value_mut(field) = text;
            self.focused_field = Some(field);
            self.selection_all = all_selected;
        } else {
            self.focused_field = None;
            self.selection_all = false;
        }
    }

    /// Returns true if `p` hovers an empty header area suitable for showing a grab cursor.
    #[must_use]
    pub fn is_header_drag_area(&self, p: Point) -> bool {
        p.y <= 50.0 && !self.hits.iter().any(|(r, _)| r.contains(p))
    }

    /// Handle pointer press inside the Settings window.
    pub fn pointer_down(
        &mut self,
        p: Point,
        state: &mut KeyboardState,
        preset_store: &PresetStore,
    ) -> SettingsAction {
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, h)| h.clone());

        let Some(hit) = hit else {
            self.clear_focus();
            return SettingsAction::StartWindowMove;
        };

        self.status_message = None;
        self.status_folder = None;
        if let Some(ref mut edit) = self.active_edit {
            edit.text.clear_selection();
        }
        self.selection_all = false;

        match hit {
            ControlHit::Tab(t) => {
                self.tab = t;
                self.lang_picker_open = false;
                self.clear_focus();
                if t == SettingsTab::Behavior {
                    self.refresh_system_status();
                }
                SettingsAction::Redraw
            }
            ControlHit::CloseButton => SettingsAction::CloseSettings,
            ControlHit::SelectPreset(name) => {
                if let Ok(preset) = preset_store.load(&name) {
                    state.config.appearance = preset.appearance;
                    state.config.active_preset = Some(preset.name.clone());
                    self.preset_name_input = preset.name.clone();
                    if let Some(ref mut edit) = self.active_edit
                        && edit.field == FocusedField::PresetName
                    {
                        edit.text.begin_edit(self.preset_name_input.clone());
                    }
                    self.sync_from_appearance(&state.config.appearance);
                    self.status_message = Some(format!("Loaded preset \"{}\"", preset.name));
                    return SettingsAction::ConfigChanged;
                }
                SettingsAction::Redraw
            }
            ControlHit::PresetNameInput => {
                self.focus_field(FocusedField::PresetName);
                SettingsAction::Redraw
            }
            ControlHit::CopyPresetName => {
                let text = self.preset_name_input.clone();
                if text.is_empty() {
                    self.status_message = Some("Preset name field is empty".to_owned());
                    SettingsAction::Redraw
                } else {
                    self.status_message = Some(format!("Copied \"{text}\" to clipboard"));
                    SettingsAction::CopyText(text)
                }
            }
            ControlHit::SavePreset => {
                let name = self.preset_name_input.trim().to_owned();
                if name.is_empty() {
                    self.status_message = Some("Enter a preset name first".to_owned());
                    self.focus_field(FocusedField::PresetName);
                    return SettingsAction::Redraw;
                }
                match preset_store.save(&name, &state.config.appearance) {
                    Ok(saved) => {
                        state.config.active_preset = Some(saved.name.clone());
                        state.reload_presets(preset_store);
                        let slug = PresetStore::sanitize_slug(&saved.name);
                        self.status_message = Some(format!(
                            "Saved \"{slug}.json\" in {}",
                            preset_store.dir().display()
                        ));
                        self.status_folder = Some(preset_store.dir().to_path_buf());
                        SettingsAction::ConfigChanged
                    }
                    Err(err) => {
                        self.status_message = Some(format!("Save error: {err}"));
                        SettingsAction::Redraw
                    }
                }
            }
            ControlHit::DeletePreset => {
                let target = if !self.preset_name_input.trim().is_empty() {
                    self.preset_name_input.trim().to_owned()
                } else if let Some(ref active) = state.config.active_preset {
                    active.clone()
                } else {
                    String::new()
                };
                if target.is_empty() {
                    self.status_message = Some("Select a preset to delete".to_owned());
                    return SettingsAction::Redraw;
                }
                match preset_store.delete(&target) {
                    Ok(()) => {
                        if state.config.active_preset.as_deref() == Some(target.as_str()) {
                            state.config.active_preset = None;
                        }
                        self.preset_name_input.clear();
                        state.reload_presets(preset_store);
                        self.status_message = Some(format!("Deleted preset \"{target}\""));
                        SettingsAction::ConfigChanged
                    }
                    Err(_) => {
                        self.status_message = Some(format!("Preset \"{target}\" not found"));
                        SettingsAction::Redraw
                    }
                }
            }
            ControlHit::OpenFolder(dir) => SettingsAction::OpenFolder(dir),
            ControlHit::ThemeBase(base) => {
                state.config.appearance.apply_base(base);
                state.config.active_preset = None;
                self.sync_from_appearance(&state.config.appearance);
                SettingsAction::ConfigChanged
            }
            ControlHit::AccentSwatch(color) => {
                state.config.appearance.colors.accent = color;
                state.config.active_preset = None;
                if self.selected_slot == ColorSlot::Accent {
                    self.sync_from_appearance(&state.config.appearance);
                }
                SettingsAction::ConfigChanged
            }
            ControlHit::ColorSlotChip(slot) => {
                self.selected_slot = slot;
                self.clear_focus();
                self.sync_from_appearance(&state.config.appearance);
                SettingsAction::Redraw
            }
            ControlHit::SvSquare(rect) => {
                self.clear_focus();
                self.active_drag = Some(ActiveDrag::SvSquare(rect));
                self.apply_sv_drag(p, rect, state);
                SettingsAction::ConfigChanged
            }
            ControlHit::HueBar(rect) => {
                self.clear_focus();
                self.active_drag = Some(ActiveDrag::HueBar(rect));
                self.apply_hue_drag(p, rect, state);
                SettingsAction::ConfigChanged
            }
            ControlHit::HexInput => {
                self.focus_field(FocusedField::HexColor);
                SettingsAction::Redraw
            }
            ControlHit::CopyHex => {
                let text = self.hex_input.clone();
                self.status_message = Some(format!("Copied \"{text}\" to clipboard"));
                SettingsAction::CopyText(text)
            }
            ControlHit::Slider(id, rect) => {
                self.clear_focus();
                self.active_drag = Some(ActiveDrag::Slider(id, rect));
                self.apply_slider_drag(id, p, rect, state);
                SettingsAction::ConfigChanged
            }
            ControlHit::FontWeight(w) => {
                state.config.appearance.font_weight = w;
                state.config.active_preset = None;
                SettingsAction::ConfigChanged
            }
            ControlHit::Toggle(id) => {
                match id {
                    ToggleId::KeycapShadow => {
                        state.config.appearance.keycap_shadow =
                            !state.config.appearance.keycap_shadow;
                        state.config.active_preset = None;
                    }
                    ToggleId::SystemLayoutSync => {
                        state.config.layout.system_layout_sync =
                            !state.config.layout.system_layout_sync;
                    }
                    ToggleId::AutoRegisterKdeLayouts => {
                        state.config.layout.auto_register_kde_layouts =
                            !state.config.layout.auto_register_kde_layouts;
                    }
                    ToggleId::FastSwitcher => {
                        state.config.layout.show_fast_switcher =
                            !state.config.layout.show_fast_switcher;
                    }
                    ToggleId::PanelSwitcher => {
                        state.config.layout.show_panel_switcher =
                            !state.config.layout.show_panel_switcher;
                    }
                    ToggleId::MediaRow => {
                        state.config.layout.show_media_row = !state.config.layout.show_media_row;
                    }
                    ToggleId::AltGrAmberHints => {
                        state.config.layout.altgr_amber_hints =
                            !state.config.layout.altgr_amber_hints;
                    }
                    ToggleId::StickyModifierLock => {
                        state.config.behavior.sticky_modifier_lock =
                            !state.config.behavior.sticky_modifier_lock;
                    }
                    ToggleId::StartMinimized => {
                        state.config.behavior.start_minimized =
                            !state.config.behavior.start_minimized;
                    }
                }
                SettingsAction::ConfigChanged
            }
            ControlHit::ResetDefaults => {
                state.config.appearance = AppearanceSettings::default();
                state.config.active_preset = None;
                self.sync_from_appearance(&state.config.appearance);
                self.status_message = Some("Reset to Graphite Dark defaults".to_owned());
                SettingsAction::ConfigChanged
            }
            ControlHit::ResetSizes => {
                state.config.appearance.reset_sizes();
                state.config.active_preset = None;
                self.status_message = Some("Reset all font & icon sizes to 100%".to_owned());
                SettingsAction::ConfigChanged
            }
            ControlHit::PanelPill(pid) => {
                state.set_panel(&pid);
                SettingsAction::ConfigChanged
            }
            ControlHit::OpenPanelEditor => SettingsAction::OpenPanelEditor,
            ControlHit::KeycapStyle(style) => {
                state.config.layout.keycap_style = style;
                SettingsAction::ConfigChanged
            }
            ControlHit::LayoutCard(code) => {
                if state.set_layout(&code) {
                    SettingsAction::LayoutChanged(code)
                } else {
                    SettingsAction::Redraw
                }
            }
            ControlHit::RemoveLanguage(code) => {
                let was_active = state.config.layout.active == code;
                if state.remove_visible_language(&code) {
                    let active = state.config.layout.active.clone();
                    self.status_message = Some(format!(
                        "Removed {} from keyboard",
                        state.registry.get(&code).display_name
                    ));
                    if was_active {
                        SettingsAction::LayoutChanged(active)
                    } else {
                        SettingsAction::ConfigChanged
                    }
                } else {
                    self.status_message =
                        Some("At least one language must remain on the keyboard".to_owned());
                    SettingsAction::Redraw
                }
            }
            ControlHit::MoveVisibleLang(code, delta) => {
                if state.move_visible_language(&code, delta) {
                    SettingsAction::ConfigChanged
                } else {
                    SettingsAction::Redraw
                }
            }
            ControlHit::OpenLangPicker => {
                self.lang_picker_open = true;
                self.lang_search_input.clear();
                self.lang_picker_page = 0;
                self.focus_field(FocusedField::LanguageSearch);
                SettingsAction::Redraw
            }
            ControlHit::CloseLangPicker => {
                self.lang_picker_open = false;
                self.clear_focus();
                SettingsAction::Redraw
            }
            ControlHit::LangSearchInput => {
                self.focus_field(FocusedField::LanguageSearch);
                SettingsAction::Redraw
            }
            ControlHit::LangPickerToggle(code) => {
                let already = state.config.layout.visible_languages.contains(&code);
                if already {
                    let was_active = state.config.layout.active == code;
                    if state.remove_visible_language(&code) {
                        self.status_message = Some(format!(
                            "Removed {}",
                            state.registry.get(&code).display_name
                        ));
                        if was_active {
                            return SettingsAction::LayoutChanged(
                                state.config.layout.active.clone(),
                            );
                        }
                        return SettingsAction::ConfigChanged;
                    }
                    self.status_message =
                        Some("At least one language must remain active".to_owned());
                    SettingsAction::Redraw
                } else if state.add_visible_language(&code) {
                    state.set_layout(&code);
                    self.status_message = Some(format!(
                        "Added {} to keyboard",
                        state.registry.get(&code).display_name
                    ));
                    SettingsAction::LayoutChanged(code)
                } else {
                    SettingsAction::Redraw
                }
            }
            ControlHit::LangPickerPage(delta) => {
                let filtered_len = self.filtered_languages(state).len();
                let total_pages = filtered_len.div_ceil(LANG_PICKER_PAGE_SIZE).max(1);
                let next = (self.lang_picker_page as isize + delta)
                    .clamp(0, total_pages.saturating_sub(1) as isize)
                    as usize;
                self.lang_picker_page = next;
                SettingsAction::Redraw
            }
            ControlHit::EnableKdeLockscreen => SettingsAction::EnableKdeLockscreen,
            ControlHit::DisableKdeLockscreen => SettingsAction::DisableKdeLockscreen,
            ControlHit::DisableKdeMouseOverride => SettingsAction::DisableKdeMouseOverride,
            ControlHit::EnableSddm => SettingsAction::EnableSddm,
            ControlHit::DisableSddm => SettingsAction::DisableSddm,
            ControlHit::QuitButton => SettingsAction::QuitApp,
        }
    }

    pub fn pointer_motion(&mut self, p: Point, state: &mut KeyboardState) -> SettingsAction {
        let Some(drag) = self.active_drag else {
            return SettingsAction::None;
        };
        match drag {
            ActiveDrag::SvSquare(rect) => self.apply_sv_drag(p, rect, state),
            ActiveDrag::HueBar(rect) => self.apply_hue_drag(p, rect, state),
            ActiveDrag::Slider(id, rect) => self.apply_slider_drag(id, p, rect, state),
        }
        SettingsAction::ConfigChanged
    }

    pub fn pointer_up(&mut self) {
        self.active_drag = None;
    }

    /// Return the current text of whichever inline input is focused.
    #[must_use]
    pub fn focused_field_text(&self) -> Option<&str> {
        match self.focused_field? {
            FocusedField::PresetName => Some(&self.preset_name_input),
            FocusedField::HexColor => Some(&self.hex_input),
            FocusedField::LanguageSearch => Some(&self.lang_search_input),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_key_input(
        &mut self,
        code: KeyCode,
        shift: bool,
        ctrl: bool,
        clipboard_text: Option<&str>,
        state: &mut KeyboardState,
        preset_store: &PresetStore,
    ) -> SettingsAction {
        self.handle_key_event(
            KeyInputEvent {
                code,
                shift,
                ctrl,
                text: KeyText::FallbackUs,
                clipboard_text,
            },
            state,
            preset_store,
        )
    }

    pub fn handle_key_event(
        &mut self,
        event: KeyInputEvent<'_>,
        state: &mut KeyboardState,
        preset_store: &PresetStore,
    ) -> SettingsAction {
        if event.code == KeyCode::ESC && self.lang_picker_open {
            self.lang_picker_open = false;
            self.clear_focus();
            return SettingsAction::Redraw;
        }
        let Some(field) = self.focused_field else {
            return SettingsAction::None;
        };
        let Some(edit) = self.ensure_active_edit() else {
            return SettingsAction::None;
        };
        let outcome = edit.text.handle_key_event(event);
        self.sync_edit_to_fields();

        match outcome {
            TextFieldOutcome::Ignored => SettingsAction::None,
            TextFieldOutcome::CursorOrSelectionChanged => SettingsAction::Redraw,
            TextFieldOutcome::Copy(txt) => {
                if !txt.is_empty() {
                    self.status_message = Some(format!("Copied \"{txt}\" to clipboard"));
                    SettingsAction::CopyText(txt)
                } else {
                    SettingsAction::None
                }
            }
            TextFieldOutcome::Cut(txt) => {
                if field == FocusedField::LanguageSearch {
                    self.lang_picker_page = 0;
                }
                if !txt.is_empty() {
                    self.status_message = Some(format!("Cut \"{txt}\" to clipboard"));
                    SettingsAction::CopyText(txt)
                } else {
                    SettingsAction::Redraw
                }
            }
            TextFieldOutcome::TextChanged => match field {
                FocusedField::PresetName => SettingsAction::Redraw,
                FocusedField::LanguageSearch => {
                    self.lang_picker_page = 0;
                    SettingsAction::Redraw
                }
                FocusedField::HexColor => {
                    if self.hex_input.len() == 7
                        && let Some(col) = Color::from_hex(&self.hex_input)
                    {
                        state.config.appearance.colors.set(self.selected_slot, col);
                        state.config.active_preset = None;
                        self.hsv = col.to_hsv();
                        self.hex_input = col.to_hex();
                        if let Some(ref mut active) = self.active_edit
                            && active.field == FocusedField::HexColor
                        {
                            if active.text.text() != self.hex_input {
                                active.text.set_text(self.hex_input.clone());
                            }
                            active.text.commit_snapshot();
                        }
                        return SettingsAction::ConfigChanged;
                    }
                    SettingsAction::Redraw
                }
            },
            TextFieldOutcome::Commit => self.commit_focused_field(field, state, preset_store),
            TextFieldOutcome::Cancel => {
                if let Some(mut edit) = self.active_edit.take() {
                    let reverted = edit.text.revert();
                    *self.field_value_mut(edit.field) = reverted;
                    if edit.field == FocusedField::LanguageSearch {
                        self.lang_picker_page = 0;
                    }
                }
                self.clear_focus();
                SettingsAction::Redraw
            }
        }
    }

    fn commit_focused_field(
        &mut self,
        field: FocusedField,
        state: &mut KeyboardState,
        preset_store: &PresetStore,
    ) -> SettingsAction {
        match field {
            FocusedField::PresetName => {
                let name = self.preset_name_input.trim().to_owned();
                if !name.is_empty()
                    && let Ok(saved) = preset_store.save(&name, &state.config.appearance)
                {
                    state.config.active_preset = Some(saved.name.clone());
                    state.reload_presets(preset_store);
                    let slug = PresetStore::sanitize_slug(&saved.name);
                    self.status_message = Some(format!(
                        "Saved \"{slug}.json\" in {}",
                        preset_store.dir().display()
                    ));
                    self.status_folder = Some(preset_store.dir().to_path_buf());
                    self.preset_name_input = name;
                    self.clear_focus();
                    return SettingsAction::ConfigChanged;
                }
                SettingsAction::Redraw
            }
            FocusedField::HexColor => {
                if let Some(col) = Color::from_hex(&self.hex_input) {
                    state.config.appearance.colors.set(self.selected_slot, col);
                    state.config.active_preset = None;
                    self.hsv = col.to_hsv();
                    self.hex_input = col.to_hex();
                    self.clear_focus();
                    return SettingsAction::ConfigChanged;
                }
                SettingsAction::Redraw
            }
            FocusedField::LanguageSearch => {
                self.clear_focus();
                SettingsAction::Redraw
            }
        }
    }

    fn draw_text_field(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        spec: SettingsTextFieldSpec<'_>,
        scale: f32,
    ) -> Rect {
        let fallback = self.field_value(spec.field);
        let focused = self.focused_field == Some(spec.field);
        let active = self
            .active_edit
            .as_ref()
            .filter(|edit| focused && edit.field == spec.field && edit.text.text() == fallback)
            .map(|edit| &edit.text);
        let render = TextFieldRender::from_active_or_fallback(
            spec.rect,
            fallback,
            active,
            focused,
            self.selection_all,
            spec.placeholder,
            spec.style,
        );
        let hit_rect = render_text_field(renderer, pixmap, &render, scale);
        self.hits.push((hit_rect, spec.hit));
        hit_rect
    }

    fn filtered_languages(&self, state: &KeyboardState) -> Vec<String> {
        let q = self.lang_search_input.trim().to_lowercase();
        state
            .registry
            .available()
            .into_iter()
            .filter(|def| {
                q.is_empty()
                    || def.display_name.to_lowercase().contains(&q)
                    || def.short_label.to_lowercase().contains(&q)
                    || def.code.to_lowercase().contains(&q)
                    || def.xkb_name.to_lowercase().contains(&q)
            })
            .map(|def| def.code.clone())
            .collect()
    }

    fn apply_sv_drag(&mut self, p: Point, rect: Rect, state: &mut KeyboardState) {
        let s = ((p.x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
        let v = (1.0 - (p.y - rect.y) / rect.h.max(1.0)).clamp(0.0, 1.0);
        self.hsv.1 = s;
        self.hsv.2 = v;
        let col = Color::from_hsv(self.hsv.0, s, v);
        state.config.appearance.colors.set(self.selected_slot, col);
        state.config.active_preset = None;
        self.hex_input = col.to_hex();
    }

    fn apply_hue_drag(&mut self, p: Point, rect: Rect, state: &mut KeyboardState) {
        let h = ((p.x - rect.x) / rect.w.max(1.0)).clamp(0.0, 0.999) * 360.0;
        self.hsv.0 = h;
        let col = Color::from_hsv(h, self.hsv.1, self.hsv.2);
        state.config.appearance.colors.set(self.selected_slot, col);
        state.config.active_preset = None;
        self.hex_input = col.to_hex();
    }

    fn apply_slider_drag(&mut self, id: SliderId, p: Point, rect: Rect, state: &mut KeyboardState) {
        let t = ((p.x - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
        let app = &mut state.config.appearance;
        match id {
            SliderId::OutlineWidth => app.outline_width = (t * 4.0 * 2.0).round() / 2.0,
            SliderId::KeyBorderWidth => app.key_border_width = (t * 3.0 * 2.0).round() / 2.0,
            SliderId::Opacity => app.opacity = 0.30 + t * 0.70,
            SliderId::FontScale => app.font_scale = 0.75 + t * 0.85,
            SliderId::LetterFontScale => app.letter_font_scale = 0.60 + t * 1.20,
            SliderId::SubLabelScale => app.sub_label_scale = 0.60 + t * 1.20,
            SliderId::ModifierFontScale => app.modifier_font_scale = 0.60 + t * 1.20,
            SliderId::MediaIconScale => app.media_icon_scale = 0.60 + t * 1.20,
            SliderId::KeyIconScale => app.key_icon_scale = 0.60 + t * 1.20,
            SliderId::CornerRadius => app.corner_radius = (t * 16.0).round(),
            SliderId::KeySpacing => app.key_spacing = 1.0 + (t * 7.0).round(),
        }
        app.clamp();
        state.config.active_preset = None;
    }

    /// Render the complete themed `Customize wlboard` window and populate exact hit rects.
    pub fn render(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        scale: f32,
    ) {
        self.hits.clear();

        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let w = self.width;
        let h = self.height;

        let card_bg = if pal.is_light {
            pal.colors.window_bg.adjust_brightness(0.35)
        } else {
            pal.colors.window_bg.adjust_brightness(0.05)
        };
        let card_border = pal.colors.key_border.with_alpha(0.65);

        UiRenderer::fill_rounded_rect(
            pixmap,
            Rect::new(0.0, 0.0, w, h),
            0.0,
            pal.colors.window_bg,
            scale,
        );

        let header_h = 50.0;
        UiRenderer::fill_rounded_rect(
            pixmap,
            Rect::new(0.0, 0.0, w, header_h),
            0.0,
            pal.toolbar_bg,
            scale,
        );
        UiRenderer::draw_hline(pixmap, 0.0, w, header_h, 1.0, card_border, scale);

        renderer.draw_icon(
            pixmap,
            IconId::Settings,
            Rect::new(14.0, 13.0, 24.0, 24.0),
            19.0,
            pal.colors.accent,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Customize wlboard",
            Rect::new(44.0, 0.0, 178.0, header_h),
            16.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let close_rect = Rect::new(w - 40.0, 11.0, 28.0, 28.0);
        UiRenderer::fill_rounded_rect(pixmap, close_rect, 7.0, pal.colors.modifier_bg, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Close,
            close_rect,
            14.0,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((close_rect, ControlHit::CloseButton));

        let tabs = [
            (SettingsTab::Appearance, "Appearance", 92.0),
            (SettingsTab::Sizes, "Sizes & Fonts", 104.0),
            (SettingsTab::Layout, "Layout & Panels", 112.0),
            (SettingsTab::Behavior, "System", 66.0),
        ];
        let tabs_start_x =
            close_rect.x - 10.0 - tabs.iter().map(|(_, _, tw)| tw + 5.0).sum::<f32>();

        // Centered drag-handle pill inside the empty header gap between title and tabs
        let gap_left = 202.0;
        if tabs_start_x - gap_left >= 44.0 {
            let grip_w = 34.0;
            let grip_x = gap_left + (tabs_start_x - gap_left - grip_w) * 0.5;
            UiRenderer::fill_rounded_rect(
                pixmap,
                Rect::new(grip_x, (header_h - 4.0) * 0.5, grip_w, 4.0),
                2.0,
                pal.muted_text.with_alpha(0.45),
                scale,
            );
        }

        let mut tx = tabs_start_x;
        for (tab_id, label, tw) in tabs {
            let r = Rect::new(tx, 10.0, tw, 30.0);
            let active = self.tab == tab_id;
            let bg = if active {
                pal.colors.accent
            } else {
                pal.colors.modifier_bg
            };
            let fg = if active {
                pal.accent_text
            } else {
                pal.colors.text_icon
            };
            UiRenderer::fill_rounded_rect(pixmap, r, 7.0, bg, scale);
            renderer.draw_text(
                pixmap,
                label,
                r,
                11.5,
                if active { 700 } else { 500 },
                fg,
                TextAlign::Center,
                scale,
            );
            self.hits.push((r, ControlHit::Tab(tab_id)));
            tx += tw + 5.0;
        }

        let content_x = 16.0;
        let content_w = (w - 32.0).max(200.0);
        let mut y = header_h + 10.0;

        if self.lang_picker_open && self.tab == SettingsTab::Layout {
            self.render_language_picker(
                renderer,
                pixmap,
                state,
                Rect::new(content_x, y, content_w, (h - y - 28.0).max(320.0)),
                card_bg,
                card_border,
                scale,
            );
        } else {
            match self.tab {
                SettingsTab::Appearance => {
                    self.render_appearance_tab(
                        renderer,
                        pixmap,
                        state,
                        content_x,
                        content_w,
                        &mut y,
                        card_bg,
                        card_border,
                        scale,
                    );
                }
                SettingsTab::Sizes => {
                    self.render_sizes_tab(
                        renderer,
                        pixmap,
                        state,
                        content_x,
                        content_w,
                        &mut y,
                        card_bg,
                        card_border,
                        scale,
                    );
                }
                SettingsTab::Layout => {
                    self.render_layout_tab(
                        renderer,
                        pixmap,
                        state,
                        content_x,
                        content_w,
                        &mut y,
                        card_bg,
                        card_border,
                        scale,
                    );
                }
                SettingsTab::Behavior => {
                    self.render_behavior_tab(
                        renderer,
                        pixmap,
                        state,
                        content_x,
                        content_w,
                        &mut y,
                        card_bg,
                        card_border,
                        scale,
                    );
                }
            }
        }

        if let Some(ref msg) = self.status_message {
            let folder_btn_w = if self.status_folder.is_some() {
                104.0
            } else {
                0.0
            };
            renderer.draw_text(
                pixmap,
                msg,
                Rect::new(
                    content_x,
                    h - 24.0,
                    (content_w - folder_btn_w - 8.0).max(80.0),
                    20.0,
                ),
                10.5,
                500,
                pal.colors.accent,
                TextAlign::Left,
                scale,
            );
            if let Some(ref dir) = self.status_folder {
                let open_r = Rect::new(content_x + content_w - 102.0, h - 25.0, 102.0, 21.0);
                UiRenderer::fill_rounded_rect(pixmap, open_r, 5.0, pal.colors.modifier_bg, scale);
                UiRenderer::stroke_rounded_rect(pixmap, open_r, 5.0, 1.0, card_border, scale);
                renderer.draw_icon(
                    pixmap,
                    IconId::Folder,
                    Rect::new(open_r.x + 6.0, open_r.y, 14.0, open_r.h),
                    11.5,
                    pal.colors.text_icon,
                    scale,
                );
                renderer.draw_text(
                    pixmap,
                    "Open Folder",
                    Rect::new(open_r.x + 22.0, open_r.y, open_r.w - 26.0, open_r.h),
                    10.0,
                    600,
                    pal.colors.text_icon,
                    TextAlign::Center,
                    scale,
                );
                self.hits
                    .push((open_r, ControlHit::OpenFolder(dir.clone())));
            }
        }

        UiRenderer::stroke_rounded_rect(
            pixmap,
            Rect::new(0.0, 0.0, w, h),
            0.0,
            1.5,
            pal.colors.window_outline.with_alpha(0.55),
            scale,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn render_appearance_tab(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        x: f32,
        w: f32,
        y: &mut f32,
        card_bg: Color,
        card_border: Color,
        scale: f32,
    ) {
        let app = &state.config.appearance;
        let pal = app.resolved_palette();

        // Card 1: My Presets
        let preset_card = Rect::new(x, *y, w, 92.0);
        UiRenderer::fill_rounded_rect(pixmap, preset_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, preset_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "My Presets",
            Rect::new(x + 12.0, *y + 8.0, 140.0, 18.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let open_presets_r = Rect::new(x + w - 114.0, *y + 6.0, 102.0, 21.0);
        UiRenderer::fill_rounded_rect(pixmap, open_presets_r, 5.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, open_presets_r, 5.0, 1.0, card_border, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Folder,
            Rect::new(
                open_presets_r.x + 6.0,
                open_presets_r.y,
                14.0,
                open_presets_r.h,
            ),
            12.0,
            pal.colors.text_icon,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Open Folder",
            Rect::new(
                open_presets_r.x + 22.0,
                open_presets_r.y,
                open_presets_r.w - 26.0,
                open_presets_r.h,
            ),
            10.0,
            600,
            pal.colors.text_icon,
            TextAlign::Center,
            scale,
        );
        self.hits.push((
            open_presets_r,
            ControlHit::OpenFolder(AppConfig::presets_dir()),
        ));

        let mut px = x + 12.0;
        let py = *y + 30.0;
        if state.presets.is_empty() {
            renderer.draw_text(
                pixmap,
                "No saved presets yet — customize colors below and save your own preset.",
                Rect::new(px, py, w - 24.0, 22.0),
                11.5,
                400,
                pal.muted_text,
                TextAlign::Left,
                scale,
            );
        } else {
            for preset in &state.presets {
                let pw = (preset.name.len() as f32 * 7.5 + 22.0).clamp(64.0, 150.0);
                if px + pw > x + w - 12.0 {
                    break;
                }
                let pr = Rect::new(px, py, pw, 22.0);
                let active = state.config.active_preset.as_deref() == Some(preset.name.as_str());
                UiRenderer::fill_rounded_rect(
                    pixmap,
                    pr,
                    6.0,
                    if active {
                        pal.colors.accent
                    } else {
                        pal.colors.key_bg
                    },
                    scale,
                );
                renderer.draw_text(
                    pixmap,
                    &preset.name,
                    pr.inset(2.0),
                    11.0,
                    if active { 700 } else { 500 },
                    if active {
                        pal.accent_text
                    } else {
                        pal.colors.text_icon
                    },
                    TextAlign::Center,
                    scale,
                );
                self.hits
                    .push((pr, ControlHit::SelectPreset(preset.name.clone())));
                px += pw + 6.0;
            }
        }

        let row_y = *y + 57.0;
        let copy_w = 28.0;
        let save_w = 68.0;
        let del_w = 68.0;
        let input_w = (w - 24.0 - copy_w - save_w - del_w - 20.0).max(120.0);
        let input_rect = self.draw_text_field(
            renderer,
            pixmap,
            SettingsTextFieldSpec {
                field: FocusedField::PresetName,
                rect: Rect::new(x + 12.0, row_y, input_w, 26.0),
                placeholder: Some("Preset name (e.g. Midnight Cyan)"),
                style: TextFieldStyle {
                    bg: pal.colors.window_bg,
                    border: card_border,
                    focused_border: pal.colors.accent,
                    selection_bg: pal.colors.accent.mix(pal.colors.window_bg, 0.55),
                    text_color: pal.colors.text_icon,
                    placeholder_color: pal.muted_text,
                    corner_radius: 6.0,
                    border_width: 1.0,
                    focused_border_width: 1.8,
                    font_size: 11.5,
                    font_weight: 400,
                    placeholder_weight: 400,
                    padding_left: 8.0,
                    padding_right: 4.0,
                    full_box_selection_tint: true,
                },
                hit: ControlHit::PresetNameInput,
            },
            scale,
        );

        let copy_name_r = Rect::new(input_rect.x + input_rect.w + 6.0, row_y, copy_w, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, copy_name_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, copy_name_r, 6.0, 1.0, card_border, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Copy,
            copy_name_r,
            13.5,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((copy_name_r, ControlHit::CopyPresetName));

        let save_rect = Rect::new(copy_name_r.x + copy_name_r.w + 7.0, row_y, save_w, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, save_rect, 6.0, pal.colors.accent, scale);
        renderer.draw_text(
            pixmap,
            "Save",
            save_rect,
            11.5,
            700,
            pal.accent_text,
            TextAlign::Center,
            scale,
        );
        self.hits.push((save_rect, ControlHit::SavePreset));

        let del_rect = Rect::new(save_rect.x + save_rect.w + 7.0, row_y, del_w, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, del_rect, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, del_rect, 6.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Delete",
            del_rect,
            11.5,
            500,
            pal.colors.text_icon,
            TextAlign::Center,
            scale,
        );
        self.hits.push((del_rect, ControlHit::DeletePreset));

        *y += preset_card.h + 10.0;

        // Card 2: Theme Base & Quick Accents
        let base_card = Rect::new(x, *y, w, 92.0);
        UiRenderer::fill_rounded_rect(pixmap, base_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, base_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Theme Base & Accent",
            Rect::new(x + 12.0, *y + 8.0, 200.0, 18.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let base_w = (w - 24.0 - 18.0) / 4.0;
        for (idx, &base) in ThemeBase::ALL.iter().enumerate() {
            let br = Rect::new(
                x + 12.0 + idx as f32 * (base_w + 6.0),
                *y + 30.0,
                base_w,
                26.0,
            );
            let active = app.base == base;
            UiRenderer::fill_rounded_rect(
                pixmap,
                br,
                6.0,
                if active {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                base.label(),
                br,
                11.0,
                if active { 700 } else { 500 },
                if active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );
            self.hits.push((br, ControlHit::ThemeBase(base)));
        }

        renderer.draw_text(
            pixmap,
            "Accent:",
            Rect::new(x + 12.0, *y + 62.0, 56.0, 22.0),
            11.5,
            500,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );
        for (idx, sw) in ACCENT_SWATCHES.iter().enumerate() {
            let cx = x + 82.0 + idx as f32 * 30.0;
            let cy = *y + 73.0;
            let sr = Rect::new(cx - 10.0, cy - 10.0, 20.0, 20.0);
            UiRenderer::fill_circle(pixmap, cx, cy, 9.5, sw.color, scale);
            if app.colors.accent == sw.color {
                UiRenderer::stroke_rounded_rect(
                    pixmap,
                    Rect::new(cx - 12.0, cy - 12.0, 24.0, 24.0),
                    12.0,
                    2.0,
                    pal.colors.text_icon,
                    scale,
                );
            }
            self.hits.push((sr, ControlHit::AccentSwatch(sw.color)));
        }

        *y += base_card.h + 10.0;

        // Card 3: 7 Custom Color Slots + Inline HSV/Hex Picker
        let color_card = Rect::new(x, *y, w, 174.0);
        UiRenderer::fill_rounded_rect(pixmap, color_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, color_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Custom Palette (7 Color Slots)",
            Rect::new(x + 12.0, *y + 8.0, 260.0, 18.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let slot_w = (w - 24.0 - 6.0 * 5.0) / 7.0;
        for (idx, &slot) in ColorSlot::ALL.iter().enumerate() {
            let sr = Rect::new(
                x + 12.0 + idx as f32 * (slot_w + 5.0),
                *y + 30.0,
                slot_w,
                36.0,
            );
            let selected = self.selected_slot == slot;
            UiRenderer::fill_rounded_rect(
                pixmap,
                sr,
                6.0,
                if selected {
                    pal.colors.key_bg
                } else {
                    pal.colors.modifier_bg
                },
                scale,
            );
            UiRenderer::stroke_rounded_rect(
                pixmap,
                sr,
                6.0,
                if selected { 1.8 } else { 1.0 },
                if selected {
                    pal.colors.accent
                } else {
                    card_border
                },
                scale,
            );
            let swatch = Rect::new(sr.x + 6.0, sr.y + 5.0, sr.w - 12.0, 12.0);
            UiRenderer::fill_rounded_rect(pixmap, swatch, 3.0, app.colors.get(slot), scale);
            UiRenderer::stroke_rounded_rect(pixmap, swatch, 3.0, 0.8, card_border, scale);
            renderer.draw_text(
                pixmap,
                slot.label(),
                Rect::new(sr.x + 2.0, sr.y + 19.0, sr.w - 4.0, 15.0),
                9.5,
                if selected { 700 } else { 500 },
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits.push((sr, ControlHit::ColorSlotChip(slot)));
        }

        let sv_rect = Rect::new(x + 12.0, *y + 74.0, 240.0, 68.0);
        render_hsv_sv_square(pixmap, sv_rect, self.hsv.0, scale);
        UiRenderer::stroke_rounded_rect(pixmap, sv_rect, 4.0, 1.0, card_border, scale);
        let sv_hx = sv_rect.x + self.hsv.1 * sv_rect.w;
        let sv_hy = sv_rect.y + (1.0 - self.hsv.2) * sv_rect.h;
        UiRenderer::fill_circle(pixmap, sv_hx, sv_hy, 5.5, Color::rgb(255, 255, 255), scale);
        UiRenderer::fill_circle(
            pixmap,
            sv_hx,
            sv_hy,
            3.5,
            app.colors.get(self.selected_slot),
            scale,
        );
        self.hits.push((sv_rect, ControlHit::SvSquare(sv_rect)));

        let hue_rect = Rect::new(x + 12.0, *y + 148.0, 240.0, 16.0);
        render_hsv_hue_bar(pixmap, hue_rect, scale);
        UiRenderer::stroke_rounded_rect(pixmap, hue_rect, 4.0, 1.0, card_border, scale);
        let hue_hx = hue_rect.x + (self.hsv.0 / 360.0) * hue_rect.w;
        UiRenderer::fill_circle(
            pixmap,
            hue_hx,
            hue_rect.y + hue_rect.h * 0.5,
            7.0,
            Color::rgb(255, 255, 255),
            scale,
        );
        UiRenderer::fill_circle(
            pixmap,
            hue_hx,
            hue_rect.y + hue_rect.h * 0.5,
            4.5,
            Color::from_hsv(self.hsv.0, 1.0, 1.0),
            scale,
        );
        self.hits.push((hue_rect, ControlHit::HueBar(hue_rect)));

        let info_x = sv_rect.x + sv_rect.w + 18.0;
        let info_w = (x + w - 12.0 - info_x).max(120.0);
        let active_color = app.colors.get(self.selected_slot);
        renderer.draw_text(
            pixmap,
            &format!("Editing: {}", self.selected_slot.label()),
            Rect::new(info_x, *y + 76.0, info_w, 20.0),
            12.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        let preview_box = Rect::new(info_x, *y + 100.0, 56.0, 28.0);
        UiRenderer::fill_rounded_rect(pixmap, preview_box, 6.0, active_color, scale);
        UiRenderer::stroke_rounded_rect(pixmap, preview_box, 6.0, 1.2, card_border, scale);

        let hex_rect = self.draw_text_field(
            renderer,
            pixmap,
            SettingsTextFieldSpec {
                field: FocusedField::HexColor,
                rect: Rect::new(info_x + 66.0, *y + 100.0, (info_w - 102.0).min(126.0), 28.0),
                placeholder: None,
                style: TextFieldStyle {
                    bg: pal.colors.window_bg,
                    border: card_border,
                    focused_border: pal.colors.accent,
                    selection_bg: pal.colors.accent.mix(pal.colors.window_bg, 0.55),
                    text_color: pal.colors.text_icon,
                    placeholder_color: pal.muted_text,
                    corner_radius: 6.0,
                    border_width: 1.0,
                    focused_border_width: 1.8,
                    font_size: 12.0,
                    font_weight: 600,
                    placeholder_weight: 400,
                    padding_left: 8.0,
                    padding_right: 4.0,
                    full_box_selection_tint: true,
                },
                hit: ControlHit::HexInput,
            },
            scale,
        );

        let copy_hex_r = Rect::new(hex_rect.x + hex_rect.w + 6.0, *y + 100.0, 28.0, 28.0);
        UiRenderer::fill_rounded_rect(pixmap, copy_hex_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, copy_hex_r, 6.0, 1.0, card_border, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Copy,
            copy_hex_r,
            13.5,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((copy_hex_r, ControlHit::CopyHex));

        renderer.draw_text(
            pixmap,
            "Drag square/hue, click Copy, or Ctrl+C / Ctrl+V.",
            Rect::new(info_x, *y + 136.0, info_w, 26.0),
            10.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        *y += color_card.h + 10.0;

        // Card 4: Borders & Window Geometry (font/icon sliders moved to dedicated Sizes & Fonts tab)
        let geom_card = Rect::new(x, *y, w, 152.0);
        UiRenderer::fill_rounded_rect(pixmap, geom_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, geom_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Borders & Window Geometry",
            Rect::new(x + 12.0, *y + 8.0, 260.0, 18.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let col_w = (w - 36.0) * 0.5;
        let col1_x = x + 12.0;
        let col2_x = col1_x + col_w + 12.0;

        let sliders = [
            (
                col1_x,
                *y + 32.0,
                SliderId::OutlineWidth,
                "Outline Border",
                format!("{:.1} px", app.outline_width),
                app.outline_width / 4.0,
            ),
            (
                col2_x,
                *y + 32.0,
                SliderId::KeyBorderWidth,
                "Key Border",
                format!("{:.1} px", app.key_border_width),
                app.key_border_width / 3.0,
            ),
            (
                col1_x,
                *y + 72.0,
                SliderId::Opacity,
                "Window Opacity",
                format!("{}%", (app.opacity * 100.0).round() as u32),
                (app.opacity - 0.30) / 0.70,
            ),
            (
                col2_x,
                *y + 72.0,
                SliderId::CornerRadius,
                "Corner Radius",
                format!("{} px", app.corner_radius.round() as u32),
                app.corner_radius / 16.0,
            ),
        ];

        for (sx, sy, id, label, value_str, frac) in sliders {
            self.draw_slider(
                renderer,
                pixmap,
                state,
                Rect::new(sx, sy, col_w, 34.0),
                id,
                label,
                &value_str,
                frac,
                scale,
            );
        }

        let bot_y = *y + 114.0;
        self.draw_slider(
            renderer,
            pixmap,
            state,
            Rect::new(col1_x, bot_y - 4.0, col_w, 34.0),
            SliderId::KeySpacing,
            "Key Spacing",
            &format!("{} px", app.key_spacing.round() as u32),
            (app.key_spacing - 1.0) / 7.0,
            scale,
        );

        renderer.draw_text(
            pixmap,
            "Keycap Shadow",
            Rect::new(col2_x, bot_y + 2.0, 108.0, 24.0),
            11.5,
            500,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        let sh_switch = Rect::new(col2_x + 108.0, bot_y + 4.0, 40.0, 20.0);
        draw_toggle_pill(
            pixmap,
            sh_switch,
            app.keycap_shadow,
            pal.colors.accent,
            pal.colors.modifier_bg,
            scale,
        );
        self.hits
            .push((sh_switch, ControlHit::Toggle(ToggleId::KeycapShadow)));

        let reset_rect = Rect::new(x + w - 122.0, bot_y + 2.0, 110.0, 24.0);
        UiRenderer::fill_rounded_rect(pixmap, reset_rect, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, reset_rect, 6.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Reset Defaults",
            reset_rect,
            11.0,
            600,
            pal.colors.text_icon,
            TextAlign::Center,
            scale,
        );
        self.hits.push((reset_rect, ControlHit::ResetDefaults));

        *y += geom_card.h + 10.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sizes_tab(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        x: f32,
        w: f32,
        y: &mut f32,
        card_bg: Color,
        card_border: Color,
        scale: f32,
    ) {
        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let inner_w = w - 28.0;

        // Card 1: Independent Font & Label Sizes
        let font_card = Rect::new(x, *y, w, 214.0);
        UiRenderer::fill_rounded_rect(pixmap, font_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, font_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Font & Label Sizes",
            Rect::new(x + 14.0, *y + 8.0, 260.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let font_sliders = [
            (
                *y + 34.0,
                SliderId::LetterFontScale,
                "Letter & Number Keys",
                format!("{}%", (app.letter_font_scale * 100.0).round() as u32),
                (app.letter_font_scale - 0.60) / 1.20,
            ),
            (
                *y + 78.0,
                SliderId::SubLabelScale,
                "Shift & AltGr Sub-Labels (Corner Hints)",
                format!("{}%", (app.sub_label_scale * 100.0).round() as u32),
                (app.sub_label_scale - 0.60) / 1.20,
            ),
            (
                *y + 122.0,
                SliderId::ModifierFontScale,
                "Modifier, Action & Toolbar Labels (Ctrl, Shift, ESC, EN/PL)",
                format!("{}%", (app.modifier_font_scale * 100.0).round() as u32),
                (app.modifier_font_scale - 0.60) / 1.20,
            ),
        ];
        for (sy, id, label, value_str, frac) in font_sliders {
            self.draw_slider(
                renderer,
                pixmap,
                state,
                Rect::new(x + 14.0, sy, inner_w, 36.0),
                id,
                label,
                &value_str,
                frac,
                scale,
            );
        }

        let wt_y = *y + 172.0;
        renderer.draw_text(
            pixmap,
            "Font Weight:",
            Rect::new(x + 14.0, wt_y, 86.0, 26.0),
            11.5,
            500,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );
        for (idx, (wt, name)) in [
            (400u16, "400 Regular"),
            (500u16, "500 Medium"),
            (600u16, "600 SemiBold"),
            (700u16, "700 Bold"),
        ]
        .iter()
        .enumerate()
        {
            let bw = ((inner_w - 94.0) - 18.0) / 4.0;
            let wr = Rect::new(x + 104.0 + idx as f32 * (bw + 6.0), wt_y, bw, 26.0);
            let active = app.font_weight == *wt;
            UiRenderer::fill_rounded_rect(
                pixmap,
                wr,
                6.0,
                if active {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                name,
                wr,
                10.5,
                *wt,
                if active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );
            self.hits.push((wr, ControlHit::FontWeight(*wt)));
        }

        *y += font_card.h + 12.0;

        // Card 2: Independent Icon Sizes
        let icon_card = Rect::new(x, *y, w, 150.0);
        UiRenderer::fill_rounded_rect(pixmap, icon_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, icon_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Icon Sizes",
            Rect::new(x + 14.0, *y + 8.0, 220.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let icon_sliders = [
            (
                *y + 34.0,
                SliderId::MediaIconScale,
                "System & Media Controls Row Icons (Brightness, Audio, Playback)",
                format!("{}%", (app.media_icon_scale * 100.0).round() as u32),
                (app.media_icon_scale - 0.60) / 1.20,
            ),
            (
                *y + 78.0,
                SliderId::KeyIconScale,
                "Keycap & Toolbar Icons (Backspace, Delete, Arrows, Symbols, Options)",
                format!("{}%", (app.key_icon_scale * 100.0).round() as u32),
                (app.key_icon_scale - 0.60) / 1.20,
            ),
        ];
        for (sy, id, label, value_str, frac) in icon_sliders {
            self.draw_slider(
                renderer,
                pixmap,
                state,
                Rect::new(x + 14.0, sy, inner_w, 36.0),
                id,
                label,
                &value_str,
                frac,
                scale,
            );
        }
        renderer.draw_text(
            pixmap,
            "Each category scales independently and clamps cleanly inside its keycap bounds.",
            Rect::new(x + 14.0, *y + 122.0, inner_w, 18.0),
            10.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        *y += icon_card.h + 12.0;

        // Card 3: Global Master Scale & Reset
        let master_card = Rect::new(x, *y, w, 108.0);
        UiRenderer::fill_rounded_rect(pixmap, master_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, master_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Master Typography Scale",
            Rect::new(x + 14.0, *y + 8.0, 260.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        self.draw_slider(
            renderer,
            pixmap,
            state,
            Rect::new(x + 14.0, *y + 34.0, inner_w, 36.0),
            SliderId::FontScale,
            "Overall Text Multiplier",
            &format!("{}%", (app.font_scale * 100.0).round() as u32),
            (app.font_scale - 0.75) / 0.85,
            scale,
        );
        let reset_sz_r = Rect::new(x + w - 184.0, *y + 72.0, 170.0, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, reset_sz_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, reset_sz_r, 6.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Reset All Sizes to 100%",
            reset_sz_r,
            11.0,
            600,
            pal.colors.text_icon,
            TextAlign::Center,
            scale,
        );
        self.hits.push((reset_sz_r, ControlHit::ResetSizes));
    }

    #[allow(clippy::too_many_arguments)]
    fn render_layout_tab(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        x: f32,
        w: f32,
        y: &mut f32,
        card_bg: Color,
        card_border: Color,
        scale: f32,
    ) {
        let pal = state.config.appearance.resolved_palette();

        // --- Card 1: Panels & Keycap Label Style ---
        let panel_card = Rect::new(x, *y, w, 118.0);
        UiRenderer::fill_rounded_rect(pixmap, panel_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, panel_card, 10.0, 1.0, card_border, scale);

        renderer.draw_text(
            pixmap,
            "Active Panel & Visual Layout Editor",
            Rect::new(x + 14.0, *y + 8.0, 280.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let editor_btn = Rect::new(x + w - 198.0, *y + 6.0, 184.0, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, editor_btn, 7.0, pal.colors.accent, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Panels,
            Rect::new(editor_btn.x + 10.0, editor_btn.y, 18.0, 26.0),
            13.5,
            pal.accent_text,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Open Panel Editor...",
            Rect::new(editor_btn.x + 28.0, editor_btn.y, editor_btn.w - 34.0, 26.0),
            11.5,
            700,
            pal.accent_text,
            TextAlign::Center,
            scale,
        );
        self.hits.push((editor_btn, ControlHit::OpenPanelEditor));

        let panels_dir_btn = Rect::new(editor_btn.x - 36.0, *y + 6.0, 28.0, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, panels_dir_btn, 7.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, panels_dir_btn, 7.0, 1.0, card_border, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Folder,
            panels_dir_btn,
            13.5,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((
            panels_dir_btn,
            ControlHit::OpenFolder(AppConfig::panels_dir()),
        ));

        // Panel selector pills
        let mut px = x + 14.0;
        let py = *y + 40.0;
        for panel in &state.panels {
            let pw = (panel.name.len() as f32 * 7.6 + 26.0).clamp(76.0, 158.0);
            if px + pw > x + w - 14.0 {
                break;
            }
            let pr = Rect::new(px, py, pw, 26.0);
            let active = state.config.layout.active_panel == panel.id;
            UiRenderer::fill_rounded_rect(
                pixmap,
                pr,
                6.0,
                if active {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                &panel.name,
                pr,
                11.0,
                if active { 700 } else { 500 },
                if active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );
            self.hits
                .push((pr, ControlHit::PanelPill(panel.id.clone())));
            px += pw + 8.0;
        }

        // Keycap Style segmented toggle (Text vs Monochrome Symbols)
        let ks_y = *y + 78.0;
        renderer.draw_text(
            pixmap,
            "Modifier & Action Keycaps:",
            Rect::new(x + 14.0, ks_y, 185.0, 26.0),
            11.5,
            600,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        let styles = [
            (KeycapStyle::Text, "Text Labels (Tab, Shift, Del)"),
            (KeycapStyle::Symbols, "Monochrome SVG Symbols"),
        ];
        let sw_w = (w - 220.0) * 0.5;
        for (idx, (st, lbl)) in styles.iter().enumerate() {
            let r = Rect::new(x + 204.0 + idx as f32 * (sw_w + 8.0), ks_y, sw_w, 26.0);
            let active = state.config.layout.keycap_style == *st;
            UiRenderer::fill_rounded_rect(
                pixmap,
                r,
                6.0,
                if active {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                lbl,
                r,
                11.0,
                if active { 700 } else { 500 },
                if active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );
            self.hits.push((r, ControlHit::KeycapStyle(*st)));
        }

        *y += panel_card.h + 8.0;

        // --- Card 2: Keyboard Languages (Add / Delete / Reorder any of 28+ built-in languages) ---
        let lang_card = Rect::new(x, *y, w, 146.0);
        UiRenderer::fill_rounded_rect(pixmap, lang_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, lang_card, 10.0, 1.0, card_border, scale);

        let vis_list = state.config.layout.visible_languages.clone();
        let total_avail = state.registry.available().len();
        renderer.draw_text(
            pixmap,
            &format!(
                "Keyboard Languages ({} added / {} available)",
                vis_list.len(),
                total_avail
            ),
            Rect::new(x + 14.0, *y + 8.0, w - 180.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let add_lang_btn = Rect::new(x + w - 156.0, *y + 6.0, 142.0, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, add_lang_btn, 7.0, pal.colors.accent, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Plus,
            Rect::new(add_lang_btn.x + 8.0, add_lang_btn.y, 16.0, 26.0),
            13.0,
            pal.accent_text,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Add Language",
            Rect::new(
                add_lang_btn.x + 24.0,
                add_lang_btn.y,
                add_lang_btn.w - 30.0,
                26.0,
            ),
            11.0,
            700,
            pal.accent_text,
            TextAlign::Center,
            scale,
        );
        self.hits.push((add_lang_btn, ControlHit::OpenLangPicker));

        let can_delete = vis_list.len() > 1;
        let grid_y = *y + 40.0;
        let inner_w = w - 28.0;

        if vis_list.len() <= 6 {
            // Single generous row: click tile to activate; bottom strip has < | Trash | >
            let cols = vis_list.len().clamp(1, 6);
            let gap = 8.0;
            let tile_w =
                ((inner_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32).min(138.0);
            for (pos, code) in vis_list.iter().enumerate() {
                let def = state.registry.get(code);
                let tx = x + 14.0 + pos as f32 * (tile_w + gap);
                let is_active = state.config.layout.active == def.code;

                let top_r = Rect::new(tx, grid_y, tile_w, 54.0);
                UiRenderer::fill_rounded_rect(
                    pixmap,
                    top_r,
                    7.0,
                    if is_active {
                        pal.colors.accent
                    } else {
                        pal.colors.key_bg
                    },
                    scale,
                );
                let fg = if is_active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                };
                renderer.draw_text(
                    pixmap,
                    &def.short_label,
                    Rect::new(top_r.x, top_r.y + 8.0, top_r.w, 20.0),
                    14.0,
                    700,
                    fg,
                    TextAlign::Center,
                    scale,
                );
                let short_name = def
                    .display_name
                    .split(' ')
                    .next()
                    .unwrap_or(&def.display_name);
                renderer.draw_text(
                    pixmap,
                    short_name,
                    Rect::new(top_r.x + 2.0, top_r.y + 30.0, top_r.w - 4.0, 16.0),
                    10.0,
                    400,
                    if is_active {
                        pal.accent_text.with_alpha(0.88)
                    } else {
                        pal.muted_text
                    },
                    TextAlign::Center,
                    scale,
                );
                self.hits
                    .push((top_r, ControlHit::LayoutCard(def.code.clone())));

                // Bottom action strip: [<] [Delete] [>]
                let bar_r = Rect::new(tx, grid_y + 60.0, tile_w, 26.0);
                UiRenderer::fill_rounded_rect(pixmap, bar_r, 6.0, pal.colors.modifier_bg, scale);
                UiRenderer::stroke_rounded_rect(pixmap, bar_r, 6.0, 1.0, card_border, scale);

                let btn_w = tile_w / 3.0;
                let left_r = Rect::new(tx, bar_r.y, btn_w, bar_r.h);
                let del_r = Rect::new(tx + btn_w, bar_r.y, btn_w, bar_r.h);
                let right_r = Rect::new(tx + btn_w * 2.0, bar_r.y, btn_w, bar_r.h);

                if pos > 0 {
                    renderer.draw_icon(
                        pixmap,
                        IconId::ArrowLeft,
                        left_r,
                        11.5,
                        pal.colors.text_icon,
                        scale,
                    );
                    self.hits
                        .push((left_r, ControlHit::MoveVisibleLang(def.code.clone(), -1)));
                }
                if can_delete {
                    renderer.draw_icon(
                        pixmap,
                        IconId::Trash,
                        del_r,
                        12.0,
                        Color::rgb(0xEF, 0x44, 0x44),
                        scale,
                    );
                    self.hits
                        .push((del_r, ControlHit::RemoveLanguage(def.code.clone())));
                }
                if pos + 1 < vis_list.len() {
                    renderer.draw_icon(
                        pixmap,
                        IconId::ArrowRight,
                        right_r,
                        11.5,
                        pal.colors.text_icon,
                        scale,
                    );
                    self.hits
                        .push((right_r, ControlHit::MoveVisibleLang(def.code.clone(), 1)));
                }
            }
        } else {
            // Compact 2-row grid for 7..=12+ added languages
            let cols = 4usize;
            let gap_x = 8.0;
            let gap_y = 6.0;
            let tile_w = (inner_w - gap_x * (cols - 1) as f32) / cols as f32;
            let tile_h = 42.0;
            for (pos, code) in vis_list.iter().take(8).enumerate() {
                let def = state.registry.get(code);
                let row = pos / cols;
                let col = pos % cols;
                let tx = x + 14.0 + col as f32 * (tile_w + gap_x);
                let ty = grid_y + row as f32 * (tile_h + gap_y);
                let is_active = state.config.layout.active == def.code;

                let tile_r = Rect::new(tx, ty, tile_w, tile_h);
                UiRenderer::fill_rounded_rect(
                    pixmap,
                    tile_r,
                    6.0,
                    if is_active {
                        pal.colors.accent
                    } else {
                        pal.colors.key_bg
                    },
                    scale,
                );
                let fg = if is_active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                };

                let main_r = Rect::new(tx, ty, tile_w - 58.0, tile_h);
                let short_name = def
                    .display_name
                    .split(' ')
                    .next()
                    .unwrap_or(&def.display_name);
                renderer.draw_text(
                    pixmap,
                    &def.short_label,
                    Rect::new(tx + 8.0, ty + 4.0, main_r.w - 8.0, 17.0),
                    11.5,
                    700,
                    fg,
                    TextAlign::Left,
                    scale,
                );
                renderer.draw_text(
                    pixmap,
                    short_name,
                    Rect::new(tx + 8.0, ty + 21.0, main_r.w - 8.0, 15.0),
                    9.5,
                    400,
                    if is_active {
                        pal.accent_text.with_alpha(0.85)
                    } else {
                        pal.muted_text
                    },
                    TextAlign::Left,
                    scale,
                );
                self.hits
                    .push((main_r, ControlHit::LayoutCard(def.code.clone())));

                let left_r = Rect::new(tx + tile_w - 58.0, ty, 18.0, tile_h);
                let right_r = Rect::new(tx + tile_w - 40.0, ty, 18.0, tile_h);
                let del_r = Rect::new(tx + tile_w - 22.0, ty, 20.0, tile_h);
                if pos > 0 {
                    renderer.draw_icon(pixmap, IconId::ArrowLeft, left_r, 10.0, fg, scale);
                    self.hits
                        .push((left_r, ControlHit::MoveVisibleLang(def.code.clone(), -1)));
                }
                if pos + 1 < vis_list.len() {
                    renderer.draw_icon(pixmap, IconId::ArrowRight, right_r, 10.0, fg, scale);
                    self.hits
                        .push((right_r, ControlHit::MoveVisibleLang(def.code.clone(), 1)));
                }
                if can_delete {
                    renderer.draw_icon(
                        pixmap,
                        IconId::Close,
                        del_r,
                        10.5,
                        if is_active {
                            pal.accent_text
                        } else {
                            Color::rgb(0xEF, 0x44, 0x44)
                        },
                        scale,
                    );
                    self.hits
                        .push((del_r, ControlHit::RemoveLanguage(def.code.clone())));
                }
            }
        }

        *y += lang_card.h + 8.0;

        // --- Card 3: Toolbars & KDE Integration ---
        let tb_card = Rect::new(x, *y, w, 232.0);
        UiRenderer::fill_rounded_rect(pixmap, tb_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, tb_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Toolbars & KDE Plasma Integration",
            Rect::new(x + 14.0, *y + 8.0, 280.0, 18.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let toggles = [
            (
                ToggleId::SystemLayoutSync,
                "KDE Plasma Two-Way Layout Sync",
                "Keep active language synchronized with Plasma desktop keyboard indicator",
                state.config.layout.system_layout_sync,
            ),
            (
                ToggleId::AutoRegisterKdeLayouts,
                "Auto-Add Missing Languages to KDE Settings",
                "Automatically register unconfigured layouts in kxkbrc when switching",
                state.config.layout.auto_register_kde_layouts,
            ),
            (
                ToggleId::FastSwitcher,
                "Show Fast Language Switcher Bar",
                "Display your selected languages in the top control bar",
                state.config.layout.show_fast_switcher,
            ),
            (
                ToggleId::PanelSwitcher,
                "Show Panel Switcher Pill",
                "Quick 1-click button to cycle between Standard, Compact TV, Numpad & custom panels",
                state.config.layout.show_panel_switcher,
            ),
            (
                ToggleId::MediaRow,
                "System & Media Controls Row",
                "Display Brightness, Media Playback, Volume & Screenshot row",
                state.config.layout.show_media_row,
            ),
            (
                ToggleId::AltGrAmberHints,
                "AltGr Diacritic Amber Hints",
                "Highlight Polish & alternate diacritic keys in warm amber",
                state.config.layout.altgr_amber_hints,
            ),
        ];

        for (idx, (id, title, subtitle, value)) in toggles.into_iter().enumerate() {
            let ry = *y + 30.0 + idx as f32 * 33.0;
            self.draw_toggle_row(
                renderer,
                pixmap,
                state,
                Rect::new(x + 14.0, ry, w - 28.0, 31.0),
                id,
                title,
                subtitle,
                value,
                scale,
            );
        }

        *y += tb_card.h + 8.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn render_language_picker(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        area: Rect,
        card_bg: Color,
        card_border: Color,
        scale: f32,
    ) {
        let pal = state.config.appearance.resolved_palette();
        UiRenderer::fill_rounded_rect(pixmap, area, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, area, 10.0, 1.0, card_border, scale);

        let all_codes = self.filtered_languages(state);
        let total_pages = all_codes.len().div_ceil(LANG_PICKER_PAGE_SIZE).max(1);
        if self.lang_picker_page >= total_pages {
            self.lang_picker_page = total_pages.saturating_sub(1);
        }

        renderer.draw_text(
            pixmap,
            &format!("Add or Remove Languages ({} matching)", all_codes.len()),
            Rect::new(area.x + 14.0, area.y + 10.0, area.w - 130.0, 24.0),
            13.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let done_btn = Rect::new(area.x + area.w - 94.0, area.y + 10.0, 80.0, 26.0);
        UiRenderer::fill_rounded_rect(pixmap, done_btn, 6.0, pal.colors.accent, scale);
        renderer.draw_text(
            pixmap,
            "Done",
            done_btn,
            11.5,
            700,
            pal.accent_text,
            TextAlign::Center,
            scale,
        );
        self.hits.push((done_btn, ControlHit::CloseLangPicker));

        // Search filter input
        let _ = self.draw_text_field(
            renderer,
            pixmap,
            SettingsTextFieldSpec {
                field: FocusedField::LanguageSearch,
                rect: Rect::new(area.x + 14.0, area.y + 44.0, area.w - 28.0, 30.0),
                placeholder: Some(
                    "Filter languages (e.g. German, French, Spanish, Greek, Hebrew)...",
                ),
                style: TextFieldStyle {
                    bg: pal.colors.window_bg,
                    border: card_border,
                    focused_border: pal.colors.accent,
                    selection_bg: pal.colors.accent.mix(pal.colors.window_bg, 0.55),
                    text_color: pal.colors.text_icon,
                    placeholder_color: pal.muted_text,
                    corner_radius: 7.0,
                    border_width: 1.0,
                    focused_border_width: 1.8,
                    font_size: 11.5,
                    font_weight: 400,
                    placeholder_weight: 400,
                    padding_left: 10.0,
                    padding_right: 10.0,
                    full_box_selection_tint: true,
                },
                hit: ControlHit::LangSearchInput,
            },
            scale,
        );

        // 2-column paginated grid (6 rows x 2 cols = 12 languages per page)
        let list_y = area.y + 84.0;
        let col_gap = 10.0;
        let row_gap = 8.0;
        let col_w = (area.w - 28.0 - col_gap) * 0.5;
        let row_h = 54.0;

        let start = self.lang_picker_page * LANG_PICKER_PAGE_SIZE;
        let page_slice = all_codes.iter().skip(start).take(LANG_PICKER_PAGE_SIZE);

        for (i, code) in page_slice.enumerate() {
            let def = state.registry.get(code);
            let col = i % 2;
            let row = i / 2;
            let rx = area.x + 14.0 + col as f32 * (col_w + col_gap);
            let ry = list_y + row as f32 * (row_h + row_gap);
            let item_r = Rect::new(rx, ry, col_w, row_h);
            let added = state.config.layout.visible_languages.contains(&def.code);

            UiRenderer::fill_rounded_rect(pixmap, item_r, 8.0, pal.colors.key_bg, scale);
            UiRenderer::stroke_rounded_rect(
                pixmap,
                item_r,
                8.0,
                if added { 1.5 } else { 1.0 },
                if added {
                    pal.colors.accent
                } else {
                    card_border
                },
                scale,
            );

            // Language code badge
            let badge_r = Rect::new(rx + 8.0, ry + 11.0, 38.0, 32.0);
            UiRenderer::fill_rounded_rect(
                pixmap,
                badge_r,
                6.0,
                if added {
                    pal.colors.accent
                } else {
                    pal.colors.modifier_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                &def.short_label,
                badge_r,
                12.0,
                700,
                if added {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );

            // Display name + XKB code
            let text_x = rx + 54.0;
            let text_w = (col_w - 144.0).max(80.0);
            renderer.draw_text(
                pixmap,
                &def.display_name,
                Rect::new(text_x, ry + 9.0, text_w, 19.0),
                11.5,
                600,
                pal.colors.text_icon,
                TextAlign::Left,
                scale,
            );
            renderer.draw_text(
                pixmap,
                &format!(
                    "XKB: {}{}",
                    def.xkb_name,
                    if def.is_rtl { "  (RTL)" } else { "" }
                ),
                Rect::new(text_x, ry + 28.0, text_w, 16.0),
                9.5,
                400,
                pal.muted_text,
                TextAlign::Left,
                scale,
            );

            // Add / Remove action button
            let act_r = Rect::new(rx + col_w - 82.0, ry + 13.0, 74.0, 28.0);
            UiRenderer::fill_rounded_rect(
                pixmap,
                act_r,
                6.0,
                if added {
                    pal.colors.modifier_bg
                } else {
                    pal.colors.accent
                },
                scale,
            );
            if added {
                UiRenderer::stroke_rounded_rect(
                    pixmap,
                    act_r,
                    6.0,
                    1.0,
                    Color::rgb(0xEF, 0x44, 0x44),
                    scale,
                );
            }
            renderer.draw_text(
                pixmap,
                if added { "Remove" } else { "+ Add" },
                act_r,
                10.5,
                700,
                if added {
                    Color::rgb(0xEF, 0x44, 0x44)
                } else {
                    pal.accent_text
                },
                TextAlign::Center,
                scale,
            );
            self.hits
                .push((act_r, ControlHit::LangPickerToggle(def.code.clone())));
        }

        // Pagination footer
        let foot_y = area.y + area.h - 38.0;
        let prev_r = Rect::new(area.x + 14.0, foot_y, 84.0, 26.0);
        let next_r = Rect::new(area.x + area.w - 98.0, foot_y, 84.0, 26.0);
        if self.lang_picker_page > 0 {
            UiRenderer::fill_rounded_rect(pixmap, prev_r, 6.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(pixmap, prev_r, 6.0, 1.0, card_border, scale);
            renderer.draw_text(
                pixmap,
                "< Prev",
                prev_r,
                11.0,
                600,
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits.push((prev_r, ControlHit::LangPickerPage(-1)));
        }
        renderer.draw_text(
            pixmap,
            &format!("Page {} of {}", self.lang_picker_page + 1, total_pages),
            Rect::new(area.x + 110.0, foot_y, area.w - 220.0, 26.0),
            11.0,
            600,
            pal.muted_text,
            TextAlign::Center,
            scale,
        );
        if self.lang_picker_page + 1 < total_pages {
            UiRenderer::fill_rounded_rect(pixmap, next_r, 6.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(pixmap, next_r, 6.0, 1.0, card_border, scale);
            renderer.draw_text(
                pixmap,
                "Next >",
                next_r,
                11.0,
                600,
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits.push((next_r, ControlHit::LangPickerPage(1)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_behavior_tab(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        x: f32,
        w: f32,
        y: &mut f32,
        card_bg: Color,
        card_border: Color,
        scale: f32,
    ) {
        let pal = state.config.appearance.resolved_palette();

        // Card 1: Typing Behavior
        let beh_card = Rect::new(x, *y, w, 114.0);
        UiRenderer::fill_rounded_rect(pixmap, beh_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, beh_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Input & Startup Behavior",
            Rect::new(x + 14.0, *y + 8.0, 240.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        self.draw_toggle_row(
            renderer,
            pixmap,
            state,
            Rect::new(x + 14.0, *y + 32.0, w - 28.0, 36.0),
            ToggleId::StickyModifierLock,
            "Sticky Modifier Lock (Double-Tap)",
            "Double-tap Shift, Ctrl, Alt, or AltGr to lock active until tapped again",
            state.config.behavior.sticky_modifier_lock,
            scale,
        );
        self.draw_toggle_row(
            renderer,
            pixmap,
            state,
            Rect::new(x + 14.0, *y + 72.0, w - 28.0, 36.0),
            ToggleId::StartMinimized,
            "Start Minimized to System Tray",
            "Launch quietly into the StatusNotifier tray until toggled",
            state.config.behavior.start_minimized,
            scale,
        );
        *y += beh_card.h + 10.0;

        // Card 2: Display, KDE Lockscreen & SDDM Login Screen (1-Click Safe Setup)
        let diag_card = Rect::new(x, *y, w, 224.0);
        UiRenderer::fill_rounded_rect(pixmap, diag_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, diag_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "Display, KDE Lockscreen & SDDM Login Screen",
            Rect::new(x + 14.0, *y + 8.0, 420.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let lock_summary = self.kde_lockscreen_status.summary();
        let sddm_summary = if self.kde_lockscreen_status.sddm_configured {
            "Enabled (/etc/sddm.conf.d/70-wlboard.conf)"
        } else {
            "Not enabled — click Enable SDDM Login below (GUI admin prompt)"
        };
        let rows = [
            ("Display:", self.display_backend_label.as_str()),
            ("Input Backend:", state.input_backend_status.as_str()),
            ("Layout Sync:", state.layout_sync_status.as_str()),
            ("Lockscreen:", lock_summary.as_str()),
            ("SDDM Login:", sddm_summary),
        ];
        for (idx, (k, v)) in rows.iter().enumerate() {
            let ry = *y + 34.0 + idx as f32 * 25.0;
            renderer.draw_text(
                pixmap,
                k,
                Rect::new(x + 14.0, ry, 114.0, 20.0),
                11.0,
                600,
                pal.muted_text,
                TextAlign::Left,
                scale,
            );
            renderer.draw_text(
                pixmap,
                v,
                Rect::new(x + 130.0, ry, w - 144.0, 20.0),
                11.0,
                500,
                pal.colors.text_icon,
                TextAlign::Left,
                scale,
            );
        }

        // 1-Click Safe & Reversible Lockscreen + SDDM controls
        let btn_y = *y + 176.0;
        let mut bx = x + 14.0;
        if !self.kde_lockscreen_status.kwin_im_configured
            || !self.kde_lockscreen_status.kwin_show_always
        {
            let enable_r = Rect::new(bx, btn_y, 204.0, 30.0);
            UiRenderer::fill_rounded_rect(pixmap, enable_r, 7.0, pal.colors.accent, scale);
            renderer.draw_text(
                pixmap,
                "Enable KDE Lockscreen",
                enable_r,
                11.0,
                700,
                pal.accent_text,
                TextAlign::Center,
                scale,
            );
            self.hits.push((enable_r, ControlHit::EnableKdeLockscreen));
            bx += enable_r.w + 8.0;
        } else {
            let dis_lock_r = Rect::new(bx, btn_y, 166.0, 30.0);
            UiRenderer::fill_rounded_rect(pixmap, dis_lock_r, 7.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(pixmap, dis_lock_r, 7.0, 1.0, card_border, scale);
            renderer.draw_text(
                pixmap,
                "Disable Lockscreen",
                dis_lock_r,
                11.0,
                600,
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits
                .push((dis_lock_r, ControlHit::DisableKdeLockscreen));
            bx += dis_lock_r.w + 8.0;
        }

        if !self.kde_lockscreen_status.sddm_configured {
            let en_sddm_r = Rect::new(bx, btn_y, 178.0, 30.0);
            UiRenderer::fill_rounded_rect(pixmap, en_sddm_r, 7.0, pal.colors.accent, scale);
            renderer.draw_text(
                pixmap,
                "Enable SDDM Login",
                en_sddm_r,
                11.0,
                700,
                pal.accent_text,
                TextAlign::Center,
                scale,
            );
            self.hits.push((en_sddm_r, ControlHit::EnableSddm));
            bx += en_sddm_r.w + 8.0;
        } else {
            let dis_sddm_r = Rect::new(bx, btn_y, 166.0, 30.0);
            UiRenderer::fill_rounded_rect(pixmap, dis_sddm_r, 7.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(pixmap, dis_sddm_r, 7.0, 1.0, card_border, scale);
            renderer.draw_text(
                pixmap,
                "Disable SDDM Login",
                dis_sddm_r,
                11.0,
                600,
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits.push((dis_sddm_r, ControlHit::DisableSddm));
            bx += dis_sddm_r.w + 8.0;
        }

        if self.kde_lockscreen_status.kwin_im_configured
            && self.kde_lockscreen_status.kwin_show_always
        {
            let touch_r = Rect::new(bx, btn_y, 108.0, 30.0);
            UiRenderer::fill_rounded_rect(pixmap, touch_r, 7.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(pixmap, touch_r, 7.0, 1.0, card_border, scale);
            renderer.draw_text(
                pixmap,
                "Touch-Only",
                touch_r,
                11.0,
                600,
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits
                .push((touch_r, ControlHit::DisableKdeMouseOverride));
        }

        *y += diag_card.h + 10.0;

        // Card 3: About, Config Folder & Quit
        let about_card = Rect::new(x, *y, w, 114.0);
        UiRenderer::fill_rounded_rect(pixmap, about_card, 10.0, card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, about_card, 10.0, 1.0, card_border, scale);
        renderer.draw_text(
            pixmap,
            "About wlboard",
            Rect::new(x + 14.0, *y + 8.0, 200.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "wlboard v0.4.0 — Native Wayland & X11 virtual keyboard, 28 languages & Panel Editor in Rust",
            Rect::new(x + 14.0, *y + 32.0, w - 28.0, 20.0),
            11.2,
            500,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Author: Aleksander Kutycki (olekkut)   |   License: GPL-3.0-or-later   |   github.com/olekkut/wlboard",
            Rect::new(x + 14.0, *y + 52.0, w - 28.0, 18.0),
            10.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        let open_cfg_r = Rect::new(x + 14.0, *y + 76.0, 152.0, 28.0);
        UiRenderer::fill_rounded_rect(pixmap, open_cfg_r, 7.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, open_cfg_r, 7.0, 1.0, card_border, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Folder,
            Rect::new(open_cfg_r.x + 10.0, open_cfg_r.y, 16.0, open_cfg_r.h),
            13.5,
            pal.colors.text_icon,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Open Config Folder",
            Rect::new(
                open_cfg_r.x + 28.0,
                open_cfg_r.y,
                open_cfg_r.w - 34.0,
                open_cfg_r.h,
            ),
            11.0,
            600,
            pal.colors.text_icon,
            TextAlign::Center,
            scale,
        );
        self.hits
            .push((open_cfg_r, ControlHit::OpenFolder(AppConfig::config_dir())));

        let quit_rect = Rect::new(x + w - 134.0, *y + 76.0, 120.0, 28.0);
        let danger = Color::rgb(0xDC, 0x26, 0x26);
        UiRenderer::fill_rounded_rect(pixmap, quit_rect, 7.0, danger, scale);
        renderer.draw_text(
            pixmap,
            "Quit wlboard",
            quit_rect,
            11.5,
            700,
            Color::rgb(255, 255, 255),
            TextAlign::Center,
            scale,
        );
        self.hits.push((quit_rect, ControlHit::QuitButton));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        rect: Rect,
        id: SliderId,
        label: &str,
        value_str: &str,
        fraction: f32,
        scale: f32,
    ) {
        let pal = state.config.appearance.resolved_palette();
        let frac = fraction.clamp(0.0, 1.0);

        renderer.draw_text(
            pixmap,
            label,
            Rect::new(rect.x, rect.y, rect.w * 0.65, 16.0),
            11.0,
            500,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        renderer.draw_text(
            pixmap,
            value_str,
            Rect::new(rect.x + rect.w * 0.65, rect.y, rect.w * 0.35, 16.0),
            11.0,
            600,
            pal.colors.accent,
            TextAlign::Right,
            scale,
        );

        let track = Rect::new(rect.x, rect.y + 21.0, rect.w, 6.0);
        UiRenderer::fill_rounded_rect(pixmap, track, 3.0, pal.colors.modifier_bg, scale);
        let filled = Rect::new(track.x, track.y, (track.w * frac).max(6.0), track.h);
        UiRenderer::fill_rounded_rect(pixmap, filled, 3.0, pal.colors.accent, scale);

        let knob_x = track.x + track.w * frac;
        let knob_y = track.y + track.h * 0.5;
        UiRenderer::fill_circle(pixmap, knob_x, knob_y, 7.0, pal.colors.text_icon, scale);
        UiRenderer::fill_circle(pixmap, knob_x, knob_y, 4.5, pal.colors.accent, scale);

        let hit_rect = Rect::new(track.x - 4.0, track.y - 8.0, track.w + 8.0, 22.0);
        self.hits.push((hit_rect, ControlHit::Slider(id, track)));
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_toggle_row(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        rect: Rect,
        id: ToggleId,
        title: &str,
        subtitle: &str,
        value: bool,
        scale: f32,
    ) {
        let pal = state.config.appearance.resolved_palette();
        renderer.draw_text(
            pixmap,
            title,
            Rect::new(rect.x, rect.y, rect.w - 58.0, 17.0),
            11.5,
            600,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        renderer.draw_text(
            pixmap,
            subtitle,
            Rect::new(rect.x, rect.y + 17.0, rect.w - 58.0, 15.0),
            10.0,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        let switch_rect = Rect::new(rect.x + rect.w - 44.0, rect.y + 6.0, 42.0, 20.0);
        draw_toggle_pill(
            pixmap,
            switch_rect,
            value,
            pal.colors.accent,
            pal.colors.modifier_bg,
            scale,
        );
        self.hits.push((rect, ControlHit::Toggle(id)));
    }
}

fn draw_toggle_pill(
    pixmap: &mut Pixmap,
    rect: Rect,
    enabled: bool,
    accent: Color,
    off_bg: Color,
    scale: f32,
) {
    let r = rect.h * 0.5;
    UiRenderer::fill_rounded_rect(
        pixmap,
        rect,
        r,
        if enabled { accent } else { off_bg },
        scale,
    );
    let knob_x = if enabled {
        rect.x + rect.w - r
    } else {
        rect.x + r
    };
    let knob_y = rect.y + r;
    UiRenderer::fill_circle(
        pixmap,
        knob_x,
        knob_y,
        (r - 2.5).max(4.0),
        Color::rgb(255, 255, 255),
        scale,
    );
}

fn render_hsv_sv_square(pixmap: &mut Pixmap, rect: Rect, hue: f32, scale: f32) {
    let w = (rect.w * scale).round().max(1.0) as u32;
    let h = (rect.h * scale).round().max(1.0) as u32;
    let Some(mut sub) = Pixmap::new(w, h) else {
        return;
    };
    let data = sub.data_mut();
    for py in 0..h {
        let v = 1.0 - (py as f32 / (h.saturating_sub(1).max(1)) as f32);
        for px in 0..w {
            let s = px as f32 / (w.saturating_sub(1).max(1)) as f32;
            let c = Color::from_hsv(hue, s, v);
            let idx = ((py * w + px) * 4) as usize;
            data[idx] = c.r;
            data[idx + 1] = c.g;
            data[idx + 2] = c.b;
            data[idx + 3] = 255;
        }
    }
    pixmap.draw_pixmap(
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        sub.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

fn render_hsv_hue_bar(pixmap: &mut Pixmap, rect: Rect, scale: f32) {
    let w = (rect.w * scale).round().max(1.0) as u32;
    let h = (rect.h * scale).round().max(1.0) as u32;
    let Some(mut sub) = Pixmap::new(w, h) else {
        return;
    };
    let data = sub.data_mut();
    for px in 0..w {
        let hue = (px as f32 / (w.saturating_sub(1).max(1)) as f32) * 360.0;
        let c = Color::from_hsv(hue, 1.0, 1.0);
        for py in 0..h {
            let idx = ((py * w + px) * 4) as usize;
            data[idx] = c.r;
            data[idx + 1] = c.g;
            data[idx + 2] = c.b;
            data[idx + 3] = 255;
        }
    }
    pixmap.draw_pixmap(
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        sub.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use wlboard_core::{AppConfig, PanelStore};
    use wlboard_platform::ActiveKeymap;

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
}
