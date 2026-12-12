//! Unified pure application state orchestrating config, layouts, 2D panels, modifiers, presets, and multi-touch input.

use std::time::Instant;

use crate::config::AppConfig;
use crate::keycode::{KeyCode, KeyRole, ModifierKind};
use crate::layout::{CompactPage, KeyboardStyle, LayoutDefinition, LayoutRegistry};
use crate::modifiers::ModifierTracker;
use crate::panel::{
    GridKeyAction, PANEL_COMPACT_TV, PANEL_STANDARD, PanelDefinition, PanelStore, ResolvedGridKey,
    build_compact_tv_panel,
};
use crate::presets::{PresetStore, UserPreset};
use crate::touch::{ActiveContact, ContactId, MultiTouchTracker};

/// Pure input commands emitted by `KeyboardState` for the platform input backend to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputCommand {
    Press(KeyCode),
    Release(KeyCode),
    Tap(KeyCode),
    /// Direct UTF-8 character or snippet commit (used by Wayland Input Method mode & Text Snippets).
    TypeText(String),
    /// Multi-key chord shortcut (press modifiers -> tap key -> release modifiers).
    Shortcut {
        modifiers: Vec<ModifierKind>,
        keycode: KeyCode,
    },
    SyncModifiers {
        depressed: u32,
        locked: u32,
    },
    ReleaseAll,
}

/// Complete pure state for the virtual keyboard overlay.
#[derive(Debug, Clone)]
pub struct KeyboardState {
    pub config: AppConfig,
    pub registry: LayoutRegistry,
    pub panels: Vec<PanelDefinition>,
    pub modifiers: ModifierTracker,
    pub touches: MultiTouchTracker,
    pub compact_page: CompactPage,
    pub hovered_key_id: Option<String>,
    pub visible: bool,
    pub settings_open: bool,
    pub panel_editor_open: bool,
    pub input_method_mode: bool,
    pub presets: Vec<UserPreset>,
    pub input_backend_status: String,
    pub layout_sync_status: String,
    compact_tv_overridden: bool,
}

impl KeyboardState {
    #[must_use]
    pub fn new(
        mut config: AppConfig,
        preset_store: &PresetStore,
        panel_store: &PanelStore,
    ) -> Self {
        let mut registry = LayoutRegistry::new();
        let _ = registry.load_overrides_from(&AppConfig::layouts_dir());

        if let Some(norm) = registry.normalize_code(&config.layout.active) {
            config.layout.active = norm;
        } else {
            config.layout.active = "en".to_owned();
        }
        // Keep style & active_panel consistent if user upgraded from v0.1.0 config
        if config.layout.style == KeyboardStyle::CompactTv
            && config.layout.active_panel == PANEL_STANDARD
        {
            config.layout.active_panel = PANEL_COMPACT_TV.to_owned();
        }
        config.clamp();

        let (panels, overridden_builtins) = panel_store.load_all_with_overrides(registry.get("en"));
        let compact_tv_overridden = overridden_builtins.contains(PANEL_COMPACT_TV);
        if !panels.iter().any(|p| p.id == config.layout.active_panel) {
            config.layout.active_panel = PANEL_STANDARD.to_owned();
        }

        let presets = preset_store.list().unwrap_or_default();
        let visible = !config.behavior.start_minimized;

        Self {
            config,
            registry,
            panels,
            modifiers: ModifierTracker::new(),
            touches: MultiTouchTracker::new(),
            compact_page: CompactPage::Letters,
            hovered_key_id: None,
            visible,
            settings_open: false,
            panel_editor_open: false,
            input_method_mode: false,
            presets,
            input_backend_status: "Initializing...".to_owned(),
            layout_sync_status: "Local layout switching".to_owned(),
            compact_tv_overridden,
        }
    }

    #[must_use]
    pub fn active_layout(&self) -> &LayoutDefinition {
        self.registry.get(&self.config.layout.active)
    }

    /// Languages enabled in the Fast Language Switcher in the user's chosen order.
    #[must_use]
    pub fn visible_layouts(&self) -> Vec<&LayoutDefinition> {
        let mut out = Vec::new();
        for code in &self.config.layout.visible_languages {
            if let Some(norm) = self.registry.normalize_code(code) {
                let def = self.registry.get(&norm);
                if !out.iter().any(|d: &&LayoutDefinition| d.code == def.code) {
                    out.push(def);
                }
            }
        }
        if out.is_empty() {
            out.push(self.registry.get("en"));
        }
        out
    }

    /// Add a language to the keyboard's active/visible language list (idempotent).
    pub fn add_visible_language(&mut self, code: &str) -> bool {
        let Some(norm) = self.registry.normalize_code(code) else {
            return false;
        };
        if self.config.layout.visible_languages.contains(&norm) {
            return false;
        }
        self.config.layout.visible_languages.push(norm);
        true
    }

    /// Delete/remove a language from the keyboard's active/visible language list (always keeps at least 1).
    pub fn remove_visible_language(&mut self, code: &str) -> bool {
        let Some(norm) = self.registry.normalize_code(code) else {
            return false;
        };
        if self.config.layout.visible_languages.len() <= 1 {
            return false;
        }
        if let Some(pos) = self
            .config
            .layout
            .visible_languages
            .iter()
            .position(|c| c == &norm)
        {
            self.config.layout.visible_languages.remove(pos);
            if self.config.layout.active == norm
                && let Some(first) = self.config.layout.visible_languages.first()
            {
                self.config.layout.active = first.clone();
            }
            return true;
        }
        false
    }

    /// Toggle whether a language appears in the top Fast Language Switcher bar (keeps at least 1 enabled).
    pub fn toggle_visible_language(&mut self, code: &str) -> bool {
        let Some(norm) = self.registry.normalize_code(code) else {
            return false;
        };
        if self.config.layout.visible_languages.contains(&norm) {
            self.remove_visible_language(&norm)
        } else {
            self.add_visible_language(&norm)
        }
    }

    /// Move a visible language left (`delta = -1`) or right (`delta = 1`) in the Fast Switcher order.
    pub fn move_visible_language(&mut self, code: &str, delta: isize) -> bool {
        let Some(pos) = self
            .config
            .layout
            .visible_languages
            .iter()
            .position(|c| c == code)
        else {
            return false;
        };
        let target = pos as isize + delta;
        if target < 0 || target as usize >= self.config.layout.visible_languages.len() {
            return false;
        }
        self.config
            .layout
            .visible_languages
            .swap(pos, target as usize);
        true
    }

    /// Return the active 2D `PanelDefinition` (dynamically selecting `Compact TV` `ABC`/`123` unless customized).
    #[must_use]
    pub fn active_panel_def(&self) -> PanelDefinition {
        let id = &self.config.layout.active_panel;
        if id == PANEL_COMPACT_TV && !self.compact_tv_overridden {
            // If the user has not customized compact_tv, dynamically rebuild for the active language's alpha rows & page
            if self.compact_page == CompactPage::SymbolsNav {
                return build_compact_tv_panel(self.active_layout(), CompactPage::SymbolsNav);
            }
            return build_compact_tv_panel(self.active_layout(), CompactPage::Letters);
        }
        self.panels
            .iter()
            .find(|p| &p.id == id)
            .cloned()
            .or_else(|| self.panels.first().cloned())
            .unwrap_or_else(crate::panel::build_standard_panel)
    }

    /// Return resolved language-aware 2D grid keys for the active panel.
    #[must_use]
    pub fn active_resolved_keys(&self) -> (PanelDefinition, Vec<ResolvedGridKey>) {
        let panel = self.active_panel_def();
        let layout = self.active_layout();
        let resolved = panel
            .keys
            .iter()
            .cloned()
            .map(|k| ResolvedGridKey::resolve(k, layout))
            .collect();
        (panel, resolved)
    }

    /// Switch active layout and return whether it actually changed.
    pub fn set_layout(&mut self, code: &str) -> bool {
        let Some(norm) = self.registry.normalize_code(code) else {
            return false;
        };
        if self.config.layout.active == norm {
            return false;
        }
        self.config.layout.active = norm;
        true
    }

    pub fn set_style(&mut self, style: KeyboardStyle) {
        self.config.layout.style = style;
        self.compact_page = CompactPage::Letters;
        self.config.layout.active_panel = match style {
            KeyboardStyle::Standard => PANEL_STANDARD.to_owned(),
            KeyboardStyle::CompactTv => PANEL_COMPACT_TV.to_owned(),
        };
    }

    pub fn set_panel(&mut self, panel_id: &str) -> bool {
        if !self.panels.iter().any(|p| p.id == panel_id) {
            return false;
        }
        self.config.layout.active_panel = panel_id.to_owned();
        if panel_id == PANEL_COMPACT_TV {
            self.config.layout.style = KeyboardStyle::CompactTv;
            self.compact_page = CompactPage::Letters;
        } else if panel_id == PANEL_STANDARD {
            self.config.layout.style = KeyboardStyle::Standard;
        }
        true
    }

    /// Cycle cleanly to the next panel in the collection (for top-bar Panel Switcher click).
    pub fn cycle_panel(&mut self) {
        if self.panels.is_empty() {
            return;
        }
        let cur = self
            .panels
            .iter()
            .position(|p| p.id == self.config.layout.active_panel)
            .unwrap_or(0);
        let next_id = self.panels[(cur + 1) % self.panels.len()].id.clone();
        self.set_panel(&next_id);
    }

    pub fn toggle_compact_page(&mut self) {
        self.compact_page = match self.compact_page {
            CompactPage::Letters => CompactPage::SymbolsNav,
            CompactPage::SymbolsNav => CompactPage::Letters,
        };
    }

    fn consume_one_shot_before_emission(&mut self, cmds: &mut Vec<InputCommand>) {
        let consumed = self.modifiers.consume_one_shot();
        if !consumed.release_codes.is_empty() {
            for c in consumed.release_codes {
                cmds.push(InputCommand::Release(c));
            }
            let (depressed, locked) = self.modifiers.xkb_masks();
            cmds.push(InputCommand::SyncModifiers { depressed, locked });
        }
    }

    /// Handle key press on a resolved 2D grid key and emit pure `InputCommand`s.
    pub fn press_grid_key(
        &mut self,
        contact: ContactId,
        resolved: &ResolvedGridKey,
        right_click: bool,
    ) -> Vec<InputCommand> {
        let mut cmds = Vec::new();
        let spec = &resolved.grid;

        match &spec.action {
            GridKeyAction::ToggleCompactPage => {
                self.touches.insert(
                    contact,
                    ActiveContact {
                        key_id: spec.id.clone(),
                        keycode: None,
                        modifier: None,
                        right_click_shift: false,
                        chording_used: false,
                    },
                );
                self.toggle_compact_page();
            }
            GridKeyAction::SwitchPanel { panel_id } => {
                self.touches.insert(
                    contact,
                    ActiveContact {
                        key_id: spec.id.clone(),
                        keycode: None,
                        modifier: None,
                        right_click_shift: false,
                        chording_used: false,
                    },
                );
                self.set_panel(panel_id);
            }
            GridKeyAction::TextSnippet { text } => {
                self.touches.insert(
                    contact,
                    ActiveContact {
                        key_id: spec.id.clone(),
                        keycode: None,
                        modifier: None,
                        right_click_shift: false,
                        chording_used: false,
                    },
                );
                self.consume_one_shot_before_emission(&mut cmds);
                cmds.push(InputCommand::TypeText(text.clone()));
            }
            GridKeyAction::Shortcut { modifiers, keycode } => {
                self.touches.insert(
                    contact,
                    ActiveContact {
                        key_id: spec.id.clone(),
                        keycode: None,
                        modifier: None,
                        right_click_shift: false,
                        chording_used: false,
                    },
                );
                self.consume_one_shot_before_emission(&mut cmds);
                cmds.push(InputCommand::Shortcut {
                    modifiers: modifiers.clone(),
                    keycode: *keycode,
                });
            }
            GridKeyAction::LayoutKey { keycode } | GridKeyAction::FixedKey { keycode } => {
                let kc = *keycode;
                if let KeyRole::Modifier(mod_kind) = spec.role {
                    let tr = self.modifiers.begin_hold(mod_kind);
                    for c in tr.press_codes {
                        cmds.push(InputCommand::Press(c));
                    }
                    self.touches.insert(
                        contact,
                        ActiveContact {
                            key_id: spec.id.clone(),
                            keycode: Some(kc),
                            modifier: Some(mod_kind),
                            right_click_shift: false,
                            chording_used: false,
                        },
                    );
                } else if self.input_method_mode
                    && spec.role == KeyRole::Character
                    && !self.modifiers.is_active(ModifierKind::Ctrl)
                    && !self.modifiers.is_active(ModifierKind::Alt)
                    && !self.modifiers.is_active(ModifierKind::Super)
                {
                    // In Wayland Input Method mode (e.g. Lockscreen / Plasma Virtual Keyboard),
                    // commit exact UTF-8 glyph directly so ANY language works regardless of KDE layout!
                    let shift = self.modifiers.effective_shift() || right_click;
                    let upper = self.modifiers.effective_uppercase() || right_click;
                    let altgr = self.modifiers.effective_altgr();
                    let (text, _) = resolved.display_labels(shift, upper, altgr);
                    cmds.push(InputCommand::TypeText(text.to_owned()));
                    self.touches.insert(
                        contact,
                        ActiveContact {
                            key_id: spec.id.clone(),
                            keycode: None,
                            modifier: None,
                            right_click_shift: false,
                            chording_used: false,
                        },
                    );
                    let consumed = self.modifiers.consume_one_shot();
                    for c in consumed.release_codes {
                        cmds.push(InputCommand::Release(c));
                    }
                } else {
                    let use_rc_shift = right_click
                        && spec.role == KeyRole::Character
                        && !self.modifiers.effective_shift();
                    if use_rc_shift {
                        cmds.push(InputCommand::Press(KeyCode::LEFTSHIFT));
                    }
                    cmds.push(InputCommand::Press(kc));
                    self.touches.insert(
                        contact,
                        ActiveContact {
                            key_id: spec.id.clone(),
                            keycode: Some(kc),
                            modifier: None,
                            right_click_shift: use_rc_shift,
                            chording_used: false,
                        },
                    );
                }
            }
        }

        let (depressed, locked) = self.modifiers.xkb_masks();
        cmds.push(InputCommand::SyncModifiers { depressed, locked });
        cmds
    }

    /// Handle pointer or touch release and emit pure `InputCommand`s.
    pub fn release_contact(&mut self, contact: ContactId, now: Instant) -> Vec<InputCommand> {
        let Some(active) = self.touches.remove(contact) else {
            return Vec::new();
        };

        let mut cmds = Vec::new();
        if let Some(mod_kind) = active.modifier {
            let tr = self.modifiers.end_hold(
                mod_kind,
                active.chording_used,
                self.config.behavior.sticky_modifier_lock,
                now,
            );
            for c in tr.tap_codes {
                cmds.push(InputCommand::Tap(c));
            }
            for c in tr.release_codes {
                cmds.push(InputCommand::Release(c));
            }
        } else if let Some(kc) = active.keycode {
            if !self.touches.has_other_contact_holding_keycode(kc) {
                cmds.push(InputCommand::Release(kc));
            }
            if active.right_click_shift {
                cmds.push(InputCommand::Release(KeyCode::LEFTSHIFT));
            }
            let consumed = self.modifiers.consume_one_shot();
            for c in consumed.release_codes {
                cmds.push(InputCommand::Release(c));
            }
        }

        let (depressed, locked) = self.modifiers.xkb_masks();
        cmds.push(InputCommand::SyncModifiers { depressed, locked });
        cmds
    }

    /// Release every held contact and active modifier (called on hide/cancel/shutdown).
    pub fn release_all(&mut self) -> Vec<InputCommand> {
        self.touches.clear();
        let _ = self.modifiers.clear_all();
        vec![
            InputCommand::ReleaseAll,
            InputCommand::SyncModifiers {
                depressed: 0,
                locked: 0,
            },
        ]
    }

    /// Refresh cached user presets from disk.
    pub fn reload_presets(&mut self, store: &PresetStore) {
        self.presets = store.list().unwrap_or_default();
    }

    /// Refresh cached panels from disk.
    pub fn reload_panels(&mut self, store: &PanelStore) {
        let (panels, overridden_builtins) = store.load_all_with_overrides(self.registry.get("en"));
        self.panels = panels;
        self.compact_tv_overridden = overridden_builtins.contains(PANEL_COMPACT_TV);
        if !self
            .panels
            .iter()
            .any(|p| p.id == self.config.layout.active_panel)
        {
            self.config.layout.active_panel = PANEL_STANDARD.to_owned();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_click_character_wraps_with_temporary_shift() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_empty"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_empty"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        let (_, keys) = state.active_resolved_keys();
        let key_a = keys
            .iter()
            .find(|k| k.grid.id == "KEY_A")
            .expect("KEY_A present")
            .clone();

        let press = state.press_grid_key(ContactId::Pointer, &key_a, true);
        assert!(press.contains(&InputCommand::Press(KeyCode::LEFTSHIFT)));
        assert!(press.contains(&InputCommand::Press(KeyCode::A)));

        let release = state.release_contact(ContactId::Pointer, Instant::now());
        assert!(release.contains(&InputCommand::Release(KeyCode::A)));
        assert!(release.contains(&InputCommand::Release(KeyCode::LEFTSHIFT)));
    }

    #[test]
    fn visible_languages_can_be_filtered_and_reordered() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_empty2"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_empty2"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);

        assert!(state.toggle_visible_language("ar"));
        assert!(state.toggle_visible_language("ru"));
        let codes: Vec<_> = state
            .visible_layouts()
            .into_iter()
            .map(|l| l.code.as_str())
            .collect();
        assert_eq!(codes, vec!["en", "pl", "uk"]);

        assert!(state.move_visible_language("uk", -1));
        let reordered: Vec<_> = state
            .visible_layouts()
            .into_iter()
            .map(|l| l.code.as_str())
            .collect();
        assert_eq!(reordered, vec!["en", "uk", "pl"]);
    }

    #[test]
    fn input_method_mode_commits_unicode_text_directly() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_empty3"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_empty3"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        state.input_method_mode = true;
        state.set_layout("pl");
        let now = Instant::now();
        state.modifiers.begin_hold(ModifierKind::AltGr);
        state
            .modifiers
            .end_hold(ModifierKind::AltGr, false, true, now);

        let (_, keys) = state.active_resolved_keys();
        let key_a = keys
            .iter()
            .find(|k| k.grid.id == "KEY_A")
            .expect("KEY_A")
            .clone();
        let cmds = state.press_grid_key(ContactId::Pointer, &key_a, false);
        assert!(cmds.contains(&InputCommand::TypeText("ą".to_owned())));
    }

    #[test]
    fn compact_tv_and_builtin_panel_overrides_are_honored_by_state() {
        let base = std::env::temp_dir().join(format!(
            "wlboard_state_override_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let pstore = PresetStore::with_dir(base.join("presets"));
        let panstore = PanelStore::with_dir(base.join("panels"));
        let reg = LayoutRegistry::new();

        let mut custom_compact = build_compact_tv_panel(reg.get("en"), CompactPage::Letters);
        custom_compact.name = "My Compact TV".to_owned();
        custom_compact.keys.push(crate::panel::GridKeySpec {
            id: "custom_tv_btn".to_owned(),
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            action: GridKeyAction::TextSnippet {
                text: "TV!".to_owned(),
            },
            role: KeyRole::Action,
            label: "TV!".to_owned(),
            shift_label: String::new(),
            icon: None,
            symbol_icon: None,
            color_override: None,
        });
        panstore
            .save(&custom_compact)
            .expect("save compact_tv override");

        let mut custom_numpad = crate::panel::build_numpad_nav_panel();
        custom_numpad.name = "My Numpad".to_owned();
        panstore
            .save(&custom_numpad)
            .expect("save numpad_nav override");

        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        assert_eq!(state.panels.len(), 4);

        assert!(state.set_panel(PANEL_COMPACT_TV));
        let active_tv = state.active_panel_def();
        assert_eq!(active_tv.id, PANEL_COMPACT_TV);
        assert_eq!(active_tv.name, "My Compact TV");
        assert!(active_tv.keys.iter().any(|k| k.id == "custom_tv_btn"));

        assert!(state.set_panel(crate::panel::PANEL_NUMPAD_NAV));
        let active_num = state.active_panel_def();
        assert_eq!(active_num.id, crate::panel::PANEL_NUMPAD_NAV);
        assert_eq!(active_num.name, "My Numpad");

        // Deleting the compact_tv override restores dynamic Compact TV behavior.
        panstore
            .delete(PANEL_COMPACT_TV)
            .expect("delete compact_tv override");
        state.reload_panels(&panstore);
        assert!(state.set_panel(PANEL_COMPACT_TV));
        let restored = state.active_panel_def();
        assert_eq!(restored.name, "Compact TV");
        assert!(!restored.keys.iter().any(|k| k.id == "custom_tv_btn"));

        state.toggle_compact_page();
        let sym_page = state.active_panel_def();
        assert!(sym_page.keys.iter().any(|k| k.label == "ABC"));

        let _ = std::fs::remove_dir_all(&base);
    }

    fn latch_one_shot(state: &mut KeyboardState, kind: ModifierKind, at: Instant) {
        state.modifiers.begin_hold(kind);
        state.modifiers.end_hold(kind, false, true, at);
        assert_eq!(state.modifiers.level(kind), crate::ModifierLevel::OneShot);
    }

    fn make_resolved_action_key(id: &str, action: GridKeyAction) -> ResolvedGridKey {
        let reg = LayoutRegistry::new();
        ResolvedGridKey::resolve(
            crate::panel::GridKeySpec {
                id: id.to_owned(),
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
                action,
                role: KeyRole::Action,
                label: id.to_owned(),
                shift_label: String::new(),
                icon: None,
                symbol_icon: None,
                color_override: None,
            },
            reg.get("en"),
        )
    }

    #[test]
    fn shortcut_consumes_and_releases_latched_one_shot_modifiers_before_emitting() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_b10_empty1"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_b10_empty1"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        let copy_key = make_resolved_action_key(
            "copy",
            GridKeyAction::Shortcut {
                modifiers: vec![ModifierKind::Ctrl],
                keycode: KeyCode::C,
            },
        );

        let t0 = Instant::now();
        for kind in [
            ModifierKind::Shift,
            ModifierKind::Ctrl,
            ModifierKind::Alt,
            ModifierKind::AltGr,
            ModifierKind::Super,
        ] {
            latch_one_shot(&mut state, kind, t0);
            let cmds = state.press_grid_key(ContactId::Pointer, &copy_key, false);

            let shortcut_pos = cmds
                .iter()
                .position(|c| {
                    matches!(
                        c,
                        InputCommand::Shortcut {
                            modifiers,
                            keycode: KeyCode::C
                        } if modifiers == &[ModifierKind::Ctrl]
                    )
                })
                .expect("Shortcut command must be emitted");
            let release_pos = cmds
                .iter()
                .position(|c| *c == InputCommand::Release(kind.keycode()))
                .unwrap_or_else(|| {
                    panic!(
                        "expected Release({:?}) for latched {kind:?}",
                        kind.keycode()
                    )
                });
            let sync_pos = cmds
                .iter()
                .position(|c| {
                    *c == InputCommand::SyncModifiers {
                        depressed: 0,
                        locked: 0,
                    }
                })
                .expect("expected SyncModifiers clearing depressed mask before Shortcut");

            assert!(
                release_pos < shortcut_pos,
                "Release({:?}) must occur before Shortcut",
                kind.keycode()
            );
            assert!(
                sync_pos < shortcut_pos,
                "SyncModifiers(0, 0) must occur before Shortcut"
            );
            assert_eq!(state.modifiers.level(kind), crate::ModifierLevel::Off);
            assert!(!state.modifiers.is_active(kind));

            let _ = state.release_contact(ContactId::Pointer, t0);
            assert_eq!(state.modifiers.level(kind), crate::ModifierLevel::Off);
        }
    }

    #[test]
    fn text_snippet_consumes_and_releases_latched_one_shot_modifiers_before_emitting() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_b10_empty2"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_b10_empty2"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        let snippet_key = make_resolved_action_key(
            "email",
            GridKeyAction::TextSnippet {
                text: "hello@example.com".to_owned(),
            },
        );

        let t0 = Instant::now();
        latch_one_shot(&mut state, ModifierKind::Shift, t0);
        latch_one_shot(&mut state, ModifierKind::AltGr, t0);

        let cmds = state.press_grid_key(ContactId::Pointer, &snippet_key, false);
        let type_pos = cmds
            .iter()
            .position(|c| *c == InputCommand::TypeText("hello@example.com".to_owned()))
            .expect("TypeText command must be emitted");
        let shift_rel_pos = cmds
            .iter()
            .position(|c| *c == InputCommand::Release(KeyCode::LEFTSHIFT))
            .expect("latched Shift must be released");
        let altgr_rel_pos = cmds
            .iter()
            .position(|c| *c == InputCommand::Release(KeyCode::RIGHTALT))
            .expect("latched AltGr must be released");
        let sync_pos = cmds
            .iter()
            .position(|c| {
                *c == InputCommand::SyncModifiers {
                    depressed: 0,
                    locked: 0,
                }
            })
            .expect("SyncModifiers must clear depressed modifiers before TypeText");

        assert!(shift_rel_pos < type_pos);
        assert!(altgr_rel_pos < type_pos);
        assert!(sync_pos < type_pos);
        assert_eq!(
            state.modifiers.level(ModifierKind::Shift),
            crate::ModifierLevel::Off
        );
        assert_eq!(
            state.modifiers.level(ModifierKind::AltGr),
            crate::ModifierLevel::Off
        );

        let _ = state.release_contact(ContactId::Pointer, t0);
        assert!(!state.modifiers.is_active(ModifierKind::Shift));
        assert!(!state.modifiers.is_active(ModifierKind::AltGr));
    }

    #[test]
    fn shortcut_and_text_snippet_preserve_locked_modifiers_while_clearing_one_shot() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_b10_empty3"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_b10_empty3"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        let t0 = Instant::now();

        // Double-tap Shift into Locked state, and single-tap Alt into OneShot state.
        state.modifiers.begin_hold(ModifierKind::Shift);
        state
            .modifiers
            .end_hold(ModifierKind::Shift, false, true, t0);
        state.modifiers.begin_hold(ModifierKind::Shift);
        state.modifiers.end_hold(
            ModifierKind::Shift,
            false,
            true,
            t0 + std::time::Duration::from_millis(100),
        );
        assert_eq!(
            state.modifiers.level(ModifierKind::Shift),
            crate::ModifierLevel::Locked
        );
        latch_one_shot(&mut state, ModifierKind::Alt, t0);

        let copy_key = make_resolved_action_key(
            "copy",
            GridKeyAction::Shortcut {
                modifiers: vec![ModifierKind::Ctrl],
                keycode: KeyCode::C,
            },
        );
        let cmds = state.press_grid_key(ContactId::Pointer, &copy_key, false);
        assert!(cmds.contains(&InputCommand::Release(KeyCode::LEFTALT)));
        assert!(!cmds.contains(&InputCommand::Release(KeyCode::LEFTSHIFT)));
        assert_eq!(
            state.modifiers.level(ModifierKind::Alt),
            crate::ModifierLevel::Off
        );
        assert_eq!(
            state.modifiers.level(ModifierKind::Shift),
            crate::ModifierLevel::Locked
        );
        let _ = state.release_contact(ContactId::Pointer, t0);

        // Also check TextSnippet keeps Locked Shift intact while releasing OneShot Ctrl.
        latch_one_shot(&mut state, ModifierKind::Ctrl, t0);
        let snippet_key = make_resolved_action_key(
            "greet",
            GridKeyAction::TextSnippet {
                text: "hi".to_owned(),
            },
        );
        let cmds = state.press_grid_key(ContactId::Pointer, &snippet_key, false);
        assert!(cmds.contains(&InputCommand::Release(KeyCode::LEFTCTRL)));
        assert!(!cmds.contains(&InputCommand::Release(KeyCode::LEFTSHIFT)));
        assert_eq!(
            state.modifiers.level(ModifierKind::Ctrl),
            crate::ModifierLevel::Off
        );
        assert_eq!(
            state.modifiers.level(ModifierKind::Shift),
            crate::ModifierLevel::Locked
        );
    }

    #[test]
    fn input_method_mode_capslock_respects_case_pairs_for_arabic_hebrew_french_and_latin() {
        let pstore = PresetStore::with_dir(std::env::temp_dir().join("wlboard_state_b11_empty"));
        let panstore = PanelStore::with_dir(std::env::temp_dir().join("wlboard_panels_b11_empty"));
        let mut state = KeyboardState::new(AppConfig::default(), &pstore, &panstore);
        state.input_method_mode = true;

        let t0 = Instant::now();
        // Turn CapsLock ON
        state
            .modifiers
            .end_hold(ModifierKind::CapsLock, false, true, t0);
        assert!(state.modifiers.is_active(ModifierKind::CapsLock));

        let tap_key = |state: &mut KeyboardState, layout: &str, key_id: &str| -> String {
            state.set_layout(layout);
            let (_, keys) = state.active_resolved_keys();
            let key = keys
                .iter()
                .find(|k| k.grid.id == key_id)
                .unwrap_or_else(|| panic!("{key_id} missing in {layout}"))
                .clone();
            let cmds = state.press_grid_key(ContactId::Pointer, &key, false);
            let _ = state.release_contact(ContactId::Pointer, t0);
            cmds.into_iter()
                .find_map(|c| match c {
                    InputCommand::TypeText(s) => Some(s),
                    _ => None,
                })
                .expect("expected TypeText in IM mode")
        };

        // CapsLock ON alone: Arabic, Hebrew, French 'ù' stay unshifted; Latin 'a' uppercases.
        assert_eq!(tap_key(&mut state, "ar", "KEY_Q"), "ض");
        assert_eq!(tap_key(&mut state, "he", "KEY_E"), "ק");
        assert_eq!(tap_key(&mut state, "fr", "KEY_APOSTROPHE"), "ù");
        assert_eq!(tap_key(&mut state, "en", "KEY_A"), "A");

        // CapsLock ON + Shift: Arabic & French 'ù' emit shift glyph; Latin 'a' inverts to lowercase.
        latch_one_shot(&mut state, ModifierKind::Shift, t0);
        assert_eq!(tap_key(&mut state, "ar", "KEY_Q"), "َ");

        latch_one_shot(&mut state, ModifierKind::Shift, t0);
        assert_eq!(tap_key(&mut state, "fr", "KEY_APOSTROPHE"), "%");

        latch_one_shot(&mut state, ModifierKind::Shift, t0);
        assert_eq!(tap_key(&mut state, "en", "KEY_A"), "a");
    }
}
