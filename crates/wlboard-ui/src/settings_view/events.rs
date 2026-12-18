//! Pointer, drag, and keyboard event handling for `SettingsView`.

use wlboard_core::{
    AppearanceSettings, Color, ColorSlot, KeyCode, KeyboardState, Point, PresetStore, Rect,
};

use crate::text_field::{KeyInputEvent, KeyText, TextFieldOutcome};

use super::{
    ActiveDrag, ControlHit, FocusedField, LANG_PICKER_PAGE_SIZE, SettingsAction, SettingsTab,
    SettingsView, SliderId, ToggleId,
};

impl SettingsView {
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

    pub(super) fn filtered_languages(&self, state: &KeyboardState) -> Vec<String> {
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
}
