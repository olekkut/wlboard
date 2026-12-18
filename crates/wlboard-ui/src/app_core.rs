//! Display-server-agnostic application state machine ([`AppCore`]), side-effect descriptors
//! ([`AppEffect`]), and thin [`PlatformBackend`] trait shared by the X11 and Wayland runtimes.
//!
//! All domain/UI state transitions (IPC/tray commands, keyboard hits, inline text routing,
//! Settings & Panel Editor actions, layout switching, repeat/watchdog/debounced-save timers,
//! and window lifecycle bookkeeping) live here as pure transitions returning `Vec<AppEffect>`
//! so they can be unit-tested without any Wayland, X11, D-Bus, or uinput dependencies.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};
use wlboard_core::{
    AppConfig, ContactId, GridKeyAction, InputCommand, KeyCode, KeyRole, KeyboardState,
    KeyboardStyle, LayoutDefinition, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, ModifierKind,
    OutputBounds, PanelStore, Point, PresetStore,
};
use wlboard_platform::{ActiveKeymap, PlatformEvent, TrayState};

use crate::keyboard_view::{KeyboardHit, KeyboardViewLayout};
use crate::panel_editor::{
    PANEL_EDITOR_DEFAULT_HEIGHT, PANEL_EDITOR_DEFAULT_WIDTH, PanelEditorAction, PanelEditorView,
};
use crate::settings_view::{
    SETTINGS_DEFAULT_HEIGHT, SETTINGS_DEFAULT_WIDTH, SettingsAction, SettingsView,
};
use crate::text_field::{KeyInputEvent, KeyText};
use crate::wayland::LaunchOptions;

pub const REPEAT_INITIAL_DELAY: Duration = Duration::from_millis(420);
pub const REPEAT_INTERVAL: Duration = Duration::from_millis(55);
pub const WATCHDOG_CHECK_DELAY: Duration = Duration::from_millis(400);
pub const CONFIG_SAVE_DEBOUNCE: Duration = Duration::from_millis(250);

/// Which logical UI window/surface is targeted by a redraw or status-message update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceTarget {
    Keyboard,
    Settings,
    Editor,
}

/// Snapshot of which top-level / overlay windows are currently mapped on the display server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenWindows {
    pub keyboard: bool,
    pub settings: bool,
    pub editor: bool,
}

/// Tray menu payload published to [`PlatformBackend::sync_tray`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraySnapshot {
    pub visible: bool,
    pub style: KeyboardStyle,
    pub active_layout: String,
    pub active_panel: String,
    pub panels: Vec<(String, String)>,
    pub languages: Vec<(String, String)>,
}

/// Synchronous KDE Plasma lockscreen setup operations triggered from Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KdeLockscreenAction {
    Enable,
    Disable,
    DisableMouseOverride,
}

/// Asynchronous privileged SDDM setup operations triggered from Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SddmAction {
    Enable,
    Disable,
}

/// Side effects produced by [`AppCore`] state transitions and executed by [`execute_effects`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEffect {
    /// Inject virtual keyboard / input-method commands.
    ExecuteInput(Vec<InputCommand>),
    /// Apply the currently active keyboard layout to the input injector.
    ApplyInputLayout,
    /// Synchronize the active layout code to KDE / system layout configuration.
    SyncSystemLayout {
        code: String,
        auto_register_kde: bool,
    },
    /// Publish updated system-tray menu & IPC status.
    SyncTray(TraySnapshot),
    /// Show/create the floating keyboard surface/window.
    ShowKeyboard,
    /// Hide/destroy the floating keyboard surface/window.
    HideKeyboard,
    /// Open/create the Settings window.
    OpenSettings,
    /// Close/destroy the Settings window.
    CloseSettings,
    /// Open/create the Panel Editor window.
    OpenEditor,
    /// Close/destroy the Panel Editor window.
    CloseEditor,
    /// Schedule a redraw of `target`.
    MarkDirty(SurfaceTarget),
    /// Copy `text` into the desktop clipboard.
    CopyClipboard(String),
    /// Open `path` in the system file manager; failures update the status bar on `source`.
    OpenFolder {
        path: PathBuf,
        source: SurfaceTarget,
    },
    /// Execute a KDE lockscreen configuration update and report status in Settings.
    RunKdeLockscreenAction(KdeLockscreenAction),
    /// Request an asynchronous privileged SDDM action via the platform handle.
    RunSddmAction(SddmAction),
    /// Run the stuck-key watchdog against keys the UI is not intentionally holding.
    RunWatchdog {
        active_held: Vec<KeyCode>,
        now: Instant,
    },
    /// Persist `AppConfig` to disk immediately.
    SaveConfigNow,
    /// Terminate the runtime cleanly.
    Quit,
}

/// Result of a pointer-down inside Settings or Panel Editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerDownOutcome {
    /// True if the user pressed an empty header/chrome region that should initiate a native WM move.
    pub start_window_move: bool,
    pub effects: Vec<AppEffect>,
}

/// Context for routing a non-drag [`KeyboardHit`] press into [`AppCore::handle_keyboard_hit`].
#[derive(Debug, Clone, Copy)]
pub struct KeyboardHitContext {
    pub contact: ContactId,
    pub right_click: bool,
    /// Physical Ctrl held alongside an on-screen tap (used on Wayland when typing into inline fields).
    pub physical_ctrl: bool,
    pub open: OpenWindows,
    pub now: Instant,
}

#[derive(Debug, Clone, Copy)]
struct RepeatState {
    keycode: KeyCode,
    next_fire: Instant,
}

/// Pure, display-server-agnostic runtime state machine shared across X11 and Wayland backends.
pub struct AppCore {
    pub state: KeyboardState,
    pub preset_store: PresetStore,
    pub panel_store: PanelStore,
    pub settings_view: SettingsView,
    pub editor_view: PanelEditorView,
    pub hovered_toolbar: Option<KeyboardHit>,
    pub output_bounds: OutputBounds,
    pub input_method_mode: bool,
    pub running: bool,
    repeat: Option<RepeatState>,
    config_dirty_since: Option<Instant>,
    watchdog_deadline: Option<Instant>,
}

impl AppCore {
    /// Construct an [`AppCore`] directly from explicit stores and state (ideal for unit tests).
    #[must_use]
    pub fn new(
        state: KeyboardState,
        preset_store: PresetStore,
        panel_store: PanelStore,
        display_backend_label: String,
        output_bounds: OutputBounds,
        input_method_mode: bool,
    ) -> Self {
        let mut settings_view = SettingsView::new(&state.config.appearance);
        settings_view.display_backend_label = display_backend_label;
        let editor_view = PanelEditorView::new(&state);
        Self {
            state,
            preset_store,
            panel_store,
            settings_view,
            editor_view,
            hovered_toolbar: None,
            output_bounds,
            input_method_mode,
            running: true,
            repeat: None,
            config_dirty_since: None,
            watchdog_deadline: None,
        }
    }

    /// Load default config/preset/panel stores and apply CLI [`LaunchOptions`].
    #[must_use]
    pub fn from_launch_options(
        options: &LaunchOptions,
        output_bounds: OutputBounds,
        input_method_mode: bool,
        display_backend_label: String,
    ) -> Self {
        let config = AppConfig::load_default();
        let preset_store = PresetStore::default_store();
        let panel_store = PanelStore::default_store();
        let mut kb_state = KeyboardState::new(config, &preset_store, &panel_store);
        kb_state.input_method_mode = input_method_mode;
        kb_state.config.window.clamp_to_output(output_bounds);
        if let Some(ref pid) = options.initial_panel {
            kb_state.set_panel(pid);
        }
        if input_method_mode {
            kb_state.visible = false;
        } else if options.force_show {
            kb_state.visible = true;
        }
        if options.open_settings {
            kb_state.settings_open = true;
        }
        if options.open_panel_editor {
            kb_state.panel_editor_open = true;
        }
        Self::new(
            kb_state,
            preset_store,
            panel_store,
            display_backend_label,
            output_bounds,
            input_method_mode,
        )
    }

    /// Build the initial [`TrayState`] passed to `PlatformHandle::spawn`.
    #[must_use]
    pub fn initial_tray_state(&self) -> TrayState {
        let snap = self.tray_snapshot();
        TrayState {
            visible: snap.visible,
            style: snap.style,
            active_layout: snap.active_layout,
            active_panel: snap.active_panel,
            panels: snap.panels,
            languages: snap.languages,
            revision: 1,
        }
    }

    /// Build a [`TraySnapshot`] reflecting current visibility, style, layout, and panels.
    #[must_use]
    pub fn tray_snapshot(&self) -> TraySnapshot {
        TraySnapshot {
            visible: self.state.visible,
            style: self.state.config.layout.style,
            active_layout: self.state.config.layout.active.clone(),
            active_panel: self.state.config.layout.active_panel.clone(),
            panels: self
                .state
                .panels
                .iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect(),
            languages: self
                .state
                .visible_layouts()
                .into_iter()
                .map(|l| (l.code.clone(), l.display_name.clone()))
                .collect(),
        }
    }

    /// Emit initial window-creation effects requested by startup config / [`LaunchOptions`].
    #[must_use]
    pub fn startup_effects(&self) -> Vec<AppEffect> {
        let mut effects = Vec::new();
        if self.state.visible {
            effects.push(AppEffect::ShowKeyboard);
        }
        if self.state.settings_open {
            effects.push(AppEffect::OpenSettings);
        }
        if self.state.panel_editor_open {
            effects.push(AppEffect::OpenEditor);
        }
        effects
    }

    /// Emit clean-shutdown effects: release all held virtual keys and persist config immediately.
    pub fn shutdown_effects(&mut self) -> Vec<AppEffect> {
        self.repeat = None;
        self.config_dirty_since = None;
        let cmds = self.state.release_all();
        vec![AppEffect::ExecuteInput(cmds), AppEffect::SaveConfigNow]
    }

    /// Cancel all in-flight pointer/touch interactions (used on Wayland `wl_touch::cancel`).
    pub fn cancel_all_interactions(&mut self) -> Vec<AppEffect> {
        self.repeat = None;
        let cmds = self.state.release_all();
        self.settings_view.pointer_up();
        self.editor_view.cancel_drag();
        vec![
            AppEffect::ExecuteInput(cmds),
            AppEffect::MarkDirty(SurfaceTarget::Keyboard),
        ]
    }

    /// Reload user config, presets, and panels when Wayland `zwp_input_method_v1::Activate`
    /// fires so Lockscreen/SDDM reflects the user's latest desktop appearance & layouts.
    pub fn reload_for_input_method_activation(&mut self, input_backend_status: String) {
        let latest_cfg = AppConfig::load_default();
        let mut refreshed = KeyboardState::new(latest_cfg, &self.preset_store, &self.panel_store);
        refreshed.input_method_mode = true;
        refreshed.input_backend_status = input_backend_status;
        self.state = refreshed;
    }

    /// Mark configuration dirty for debounced disk persistence.
    pub fn mark_config_dirty(&mut self, now: Instant) {
        self.config_dirty_since = Some(now);
    }

    /// Clear the pending debounced config-save timestamp after a save runs.
    pub fn clear_config_dirty(&mut self) {
        self.config_dirty_since = None;
    }

    /// Record a keyboard window resize reported by the display server.
    pub fn on_keyboard_resized(&mut self, width: u32, height: u32, now: Instant) {
        self.state.config.window.width = width.max(MIN_WINDOW_WIDTH);
        self.state.config.window.height = height.max(MIN_WINDOW_HEIGHT);
        self.mark_config_dirty(now);
    }

    /// Record that the keyboard surface/window was created & mapped.
    pub fn on_keyboard_opened(&mut self) -> Vec<AppEffect> {
        self.state.visible = true;
        vec![AppEffect::SyncTray(self.tray_snapshot())]
    }

    /// Record that the keyboard surface/window was hidden/destroyed; releases held keys & syncs tray.
    pub fn on_keyboard_closed(&mut self) -> Vec<AppEffect> {
        self.repeat = None;
        self.hovered_toolbar = None;
        self.state.hovered_key_id = None;
        self.state.visible = false;
        let cmds = self.state.release_all();
        vec![
            AppEffect::ExecuteInput(cmds),
            AppEffect::SyncTray(self.tray_snapshot()),
        ]
    }

    /// Reload presets/panels, sync appearance/system status, and return clamped `(width, height)`
    /// for opening the Settings window.
    pub fn prepare_open_settings(&mut self) -> (u32, u32) {
        self.state.reload_presets(&self.preset_store);
        self.state.reload_panels(&self.panel_store);
        self.settings_view
            .sync_from_appearance(&self.state.config.appearance);
        self.settings_view.refresh_system_status();

        let max_w = self.output_bounds.width.saturating_sub(32).max(640);
        let max_h = self.output_bounds.height.saturating_sub(64).max(540);
        let init_w = SETTINGS_DEFAULT_WIDTH.min(max_w);
        let init_h = SETTINGS_DEFAULT_HEIGHT.min(max_h);
        self.settings_view.width = init_w as f32;
        self.settings_view.height = init_h as f32;
        (init_w, init_h)
    }

    /// Record that the Settings window was created & mapped.
    pub fn on_settings_opened(&mut self) -> Vec<AppEffect> {
        self.state.settings_open = true;
        vec![AppEffect::MarkDirty(SurfaceTarget::Keyboard)]
    }

    /// Record that the Settings window was closed/destroyed.
    pub fn on_settings_closed(&mut self) -> Vec<AppEffect> {
        self.state.settings_open = false;
        self.settings_view.focused_field = None;
        self.settings_view.pointer_up();
        vec![AppEffect::MarkDirty(SurfaceTarget::Keyboard)]
    }

    /// Reload panels, load the active panel into `editor_view`, and return clamped `(width, height)`
    /// for opening the Panel Editor window.
    pub fn prepare_open_editor(&mut self) -> (u32, u32) {
        self.state.reload_panels(&self.panel_store);
        self.editor_view.load_panel(self.state.active_panel_def());

        let max_w = self.output_bounds.width.saturating_sub(32).max(780);
        let max_h = self.output_bounds.height.saturating_sub(64).max(500);
        let init_w = PANEL_EDITOR_DEFAULT_WIDTH.min(max_w);
        let init_h = PANEL_EDITOR_DEFAULT_HEIGHT.min(max_h);
        self.editor_view.width = init_w as f32;
        self.editor_view.height = init_h as f32;
        (init_w, init_h)
    }

    /// Record that the Panel Editor window was created & mapped.
    pub fn on_editor_opened(&mut self) -> Vec<AppEffect> {
        self.state.panel_editor_open = true;
        vec![AppEffect::MarkDirty(SurfaceTarget::Keyboard)]
    }

    /// Record that the Panel Editor window was closed/destroyed; commits any pending text edit.
    pub fn on_editor_closed(&mut self, now: Instant) -> Vec<AppEffect> {
        if self
            .editor_view
            .commit_text_edit(&mut self.state, &self.panel_store)
            == PanelEditorAction::PanelsChanged
        {
            self.mark_config_dirty(now);
        }
        self.state.panel_editor_open = false;
        self.editor_view.cancel_drag();
        vec![
            AppEffect::SyncTray(self.tray_snapshot()),
            AppEffect::MarkDirty(SurfaceTarget::Settings),
            AppEffect::MarkDirty(SurfaceTarget::Keyboard),
        ]
    }

    /// Keys the UI holds down on purpose (active modifiers and the repeating key), which the
    /// stuck-key watchdog must never release.
    #[must_use]
    pub fn watchdog_active_keys(&self) -> Vec<KeyCode> {
        let mut active_held: Vec<_> = ModifierKind::WATCHDOG_KINDS
            .into_iter()
            .filter(|kind| self.state.modifiers.is_active(*kind))
            .map(ModifierKind::keycode)
            .collect();
        if let Some(ref rep) = self.repeat {
            active_held.push(rep.keycode);
        }
        active_held
    }

    /// Compute the earliest dynamic timer deadline across key-repeat, debounced config save,
    /// and the stuck-key watchdog (`None` => 0 wakeups/sec while idle).
    pub fn next_timer_deadline(
        &mut self,
        has_unaccounted_held_keys: bool,
        now: Instant,
    ) -> Option<Instant> {
        let repeat_at = self.repeat.map(|r| r.next_fire);
        let save_at = self.config_dirty_since.map(|t| t + CONFIG_SAVE_DEBOUNCE);
        // Latched/locked modifiers and the repeating key are held on purpose; only arm the
        // watchdog when some other key is pressed, so a locked Shift costs 0 wakeups/sec.
        let watchdog_at = if has_unaccounted_held_keys {
            Some(
                *self
                    .watchdog_deadline
                    .get_or_insert_with(|| now + WATCHDOG_CHECK_DELAY),
            )
        } else {
            self.watchdog_deadline = None;
            None
        };

        [repeat_at, save_at, watchdog_at]
            .into_iter()
            .flatten()
            .min()
    }

    /// Update the next watchdog deadline after a watchdog tick ran on the backend.
    pub fn set_watchdog_pending(&mut self, still_unaccounted: bool, now: Instant) {
        self.watchdog_deadline = if still_unaccounted {
            Some(now + WATCHDOG_CHECK_DELAY)
        } else {
            None
        };
    }

    /// Advance repeat, watchdog, and debounced config-save timers at `now`.
    pub fn periodic_tick(&mut self, has_held_keys: bool, now: Instant) -> Vec<AppEffect> {
        let mut effects = Vec::new();

        if let Some(ref mut rep) = self.repeat
            && now >= rep.next_fire
        {
            effects.push(AppEffect::ExecuteInput(vec![InputCommand::Tap(
                rep.keycode,
            )]));
            rep.next_fire = now + REPEAT_INTERVAL;
        }

        if has_held_keys {
            effects.push(AppEffect::RunWatchdog {
                active_held: self.watchdog_active_keys(),
                now,
            });
        } else {
            self.watchdog_deadline = None;
        }

        if let Some(since) = self.config_dirty_since
            && now.duration_since(since) >= CONFIG_SAVE_DEBOUNCE
        {
            self.config_dirty_since = None;
            effects.push(AppEffect::SaveConfigNow);
        }

        effects
    }

    /// Dispatch a tray / IPC / layout-watcher [`PlatformEvent`].
    pub fn handle_platform_event(
        &mut self,
        ev: PlatformEvent,
        open: OpenWindows,
        now: Instant,
    ) -> Vec<AppEffect> {
        match ev {
            PlatformEvent::ToggleVisible => {
                if open.keyboard {
                    vec![AppEffect::HideKeyboard]
                } else {
                    vec![AppEffect::ShowKeyboard]
                }
            }
            PlatformEvent::Show => vec![AppEffect::ShowKeyboard],
            PlatformEvent::Hide => vec![AppEffect::HideKeyboard],
            PlatformEvent::OpenSettings => vec![AppEffect::OpenSettings],
            PlatformEvent::OpenPanelEditor => vec![AppEffect::OpenEditor],
            PlatformEvent::ToggleCompactStyle => {
                let next = match self.state.config.layout.style {
                    KeyboardStyle::Standard => KeyboardStyle::CompactTv,
                    KeyboardStyle::CompactTv => KeyboardStyle::Standard,
                };
                self.state.set_style(next);
                self.mark_config_dirty(now);
                self.broadcast_visual_sync()
            }
            PlatformEvent::SetLayout(code) => self.apply_layout_change(&code, true, now),
            PlatformEvent::SetPanel(pid) => {
                if self.state.set_panel(&pid) {
                    self.mark_config_dirty(now);
                    self.broadcast_visual_sync()
                } else {
                    Vec::new()
                }
            }
            PlatformEvent::ExternalLayoutChanged(code) => {
                if self.state.config.layout.system_layout_sync {
                    self.apply_layout_change(&code, false, now)
                } else {
                    Vec::new()
                }
            }
            PlatformEvent::LayoutSyncStatus(status) => {
                self.state.layout_sync_status = status;
                vec![AppEffect::MarkDirty(SurfaceTarget::Settings)]
            }
            PlatformEvent::SystemActionFinished(msg) => {
                self.settings_view.status_message = Some(msg);
                self.settings_view.status_folder = None;
                self.settings_view.refresh_system_status();
                vec![AppEffect::MarkDirty(SurfaceTarget::Settings)]
            }
            PlatformEvent::Quit => vec![AppEffect::Quit],
        }
    }

    /// Dispatch a non-drag hit on the floating keyboard surface.
    ///
    /// Drag hits (`KeyboardHit::Resize` and `KeyboardHit::DragHeader`) are handled directly by the
    /// display backend and are a no-op here.
    pub fn handle_keyboard_hit(
        &mut self,
        hit: KeyboardHit,
        layout: &KeyboardViewLayout,
        ctx: KeyboardHitContext,
        read_clipboard: impl FnOnce() -> Option<String>,
    ) -> Vec<AppEffect> {
        match hit {
            KeyboardHit::Resize(_) | KeyboardHit::DragHeader => Vec::new(),
            KeyboardHit::ToolbarEsc => {
                let esc = KeyboardViewLayout::esc_key_spec();
                let cmds = self.state.press_grid_key(ctx.contact, &esc, false);
                vec![
                    AppEffect::ExecuteInput(cmds),
                    AppEffect::MarkDirty(SurfaceTarget::Keyboard),
                ]
            }
            KeyboardHit::ToolbarLang(code) => self.apply_layout_change(&code, true, ctx.now),
            KeyboardHit::ToolbarPanelCycle => {
                if ctx.right_click && !self.input_method_mode {
                    vec![AppEffect::OpenEditor]
                } else {
                    self.state.cycle_panel();
                    self.mark_config_dirty(ctx.now);
                    self.broadcast_visual_sync()
                }
            }
            KeyboardHit::ToolbarOptions => {
                if self.input_method_mode {
                    Vec::new()
                } else if ctx.open.settings {
                    vec![AppEffect::CloseSettings]
                } else {
                    vec![AppEffect::OpenSettings]
                }
            }
            KeyboardHit::ToolbarHide => vec![AppEffect::HideKeyboard],
            KeyboardHit::Key(idx) => {
                let Some(resolved) = layout.keys.get(idx).map(|k| k.resolved.clone()) else {
                    return Vec::new();
                };

                // Allow wlboard itself to type (and Ctrl+A/C/X/V) into focused inline Settings or Panel Editor fields.
                if let GridKeyAction::LayoutKey { keycode: kc }
                | GridKeyAction::FixedKey { keycode: kc } = resolved.grid.action
                    && !matches!(resolved.grid.role, KeyRole::Modifier(_))
                {
                    let settings_focused =
                        ctx.open.settings && self.settings_view.focused_field.is_some();
                    let editor_focused =
                        ctx.open.editor && self.editor_view.focused_field.is_some();

                    if settings_focused || editor_focused {
                        let shift =
                            self.state.modifiers.is_active(ModifierKind::Shift) || ctx.right_click;
                        let caps_lock = self.state.modifiers.is_active(ModifierKind::CapsLock);
                        let altgr = self.state.modifiers.is_active(ModifierKind::AltGr);
                        let ctrl =
                            self.state.modifiers.is_active(ModifierKind::Ctrl) || ctx.physical_ctrl;
                        let layout_keymap = ActiveKeymap::from_layout(self.state.active_layout());
                        let text =
                            KeyText::from_keymap(Some(&layout_keymap), kc, shift, caps_lock, altgr);
                        let effective_shift =
                            self.state.modifiers.effective_uppercase() || ctx.right_click;
                        if settings_focused {
                            return self.handle_settings_key_event(
                                kc,
                                effective_shift,
                                ctrl,
                                text,
                                ctx.now,
                                read_clipboard,
                            );
                        }
                        return self.handle_editor_key_event(
                            kc,
                            effective_shift,
                            ctrl,
                            text,
                            ctx.now,
                            read_clipboard,
                        );
                    }
                }

                let cmds = self
                    .state
                    .press_grid_key(ctx.contact, &resolved, ctx.right_click);
                if let GridKeyAction::LayoutKey { keycode: kc }
                | GridKeyAction::FixedKey { keycode: kc } = resolved.grid.action
                    && !matches!(resolved.grid.role, KeyRole::Modifier(_))
                    && (!self.input_method_mode || resolved.grid.role != KeyRole::Character)
                {
                    self.repeat = Some(RepeatState {
                        keycode: kc,
                        next_fire: ctx.now + REPEAT_INITIAL_DELAY,
                    });
                }
                vec![
                    AppEffect::ExecuteInput(cmds),
                    AppEffect::SyncTray(self.tray_snapshot()),
                    AppEffect::MarkDirty(SurfaceTarget::Keyboard),
                ]
            }
        }
    }

    /// Handle pointer/touch release on the keyboard surface.
    pub fn handle_keyboard_release(
        &mut self,
        contact: ContactId,
        was_dragging: bool,
        now: Instant,
    ) -> Vec<AppEffect> {
        if was_dragging {
            self.mark_config_dirty(now);
        }
        self.repeat = None;
        let cmds = self.state.release_contact(contact, now);
        vec![
            AppEffect::ExecuteInput(cmds),
            AppEffect::MarkDirty(SurfaceTarget::Keyboard),
        ]
    }

    /// Handle pointer leave on the keyboard surface (when no drag is active).
    pub fn handle_keyboard_leave(&mut self, now: Instant) -> Vec<AppEffect> {
        self.state.hovered_key_id = None;
        self.hovered_toolbar = None;
        self.repeat = None;
        let cmds = self.state.release_contact(ContactId::Pointer, now);
        vec![
            AppEffect::ExecuteInput(cmds),
            AppEffect::MarkDirty(SurfaceTarget::Keyboard),
        ]
    }

    /// Update keyboard hover highlight state from a layout hit test; emits `MarkDirty(Keyboard)` if changed.
    pub fn update_keyboard_hover(
        &mut self,
        hit: Option<&KeyboardHit>,
        layout: &KeyboardViewLayout,
    ) -> Vec<AppEffect> {
        let new_hover_key = match hit {
            Some(KeyboardHit::Key(idx)) => {
                layout.keys.get(*idx).map(|k| k.resolved.grid.id.clone())
            }
            _ => None,
        };
        let new_hover_tb = match hit {
            Some(
                h @ (KeyboardHit::ToolbarEsc
                | KeyboardHit::ToolbarLang(_)
                | KeyboardHit::ToolbarPanelCycle
                | KeyboardHit::ToolbarOptions
                | KeyboardHit::ToolbarHide),
            ) => Some(h.clone()),
            _ => None,
        };
        if new_hover_key != self.state.hovered_key_id || new_hover_tb != self.hovered_toolbar {
            self.state.hovered_key_id = new_hover_key;
            self.hovered_toolbar = new_hover_tb;
            vec![AppEffect::MarkDirty(SurfaceTarget::Keyboard)]
        } else {
            Vec::new()
        }
    }

    /// Route a pointer press into `SettingsView`.
    pub fn settings_pointer_down(&mut self, p: Point, now: Instant) -> PointerDownOutcome {
        let prev_focus = self.settings_view.focused_field;
        let action = self
            .settings_view
            .pointer_down(p, &mut self.state, &self.preset_store);
        let start_window_move = action == SettingsAction::StartWindowMove;
        let mut effects = self.handle_settings_action(action, now);
        if start_window_move && prev_focus != self.settings_view.focused_field {
            effects.push(AppEffect::MarkDirty(SurfaceTarget::Settings));
        }
        PointerDownOutcome {
            start_window_move,
            effects,
        }
    }

    /// Route a pointer motion into `SettingsView`.
    pub fn settings_pointer_motion(&mut self, p: Point, now: Instant) -> Vec<AppEffect> {
        let action = self.settings_view.pointer_motion(p, &mut self.state);
        self.handle_settings_action(action, now)
    }

    /// Route a pointer release into `SettingsView`.
    pub fn settings_pointer_up(&mut self) {
        self.settings_view.pointer_up();
    }

    /// Route a physical or virtual key event into `SettingsView`.
    pub fn handle_settings_key_event(
        &mut self,
        code: KeyCode,
        shift: bool,
        ctrl: bool,
        text: KeyText,
        now: Instant,
        read_clipboard: impl FnOnce() -> Option<String>,
    ) -> Vec<AppEffect> {
        let clip = if ctrl && text.resolve_ctrl_shortcut(code) == Some('v') {
            read_clipboard()
        } else {
            None
        };
        let key_event = KeyInputEvent {
            code,
            shift,
            ctrl,
            text,
            clipboard_text: clip.as_deref(),
        };
        let action =
            self.settings_view
                .handle_key_event(key_event, &mut self.state, &self.preset_store);
        self.handle_settings_action(action, now)
    }

    /// Route a pointer press into `PanelEditorView`.
    pub fn editor_pointer_down(&mut self, p: Point, now: Instant) -> PointerDownOutcome {
        let prev_focus = self.editor_view.focused_field;
        let action = self
            .editor_view
            .pointer_down(p, &mut self.state, &self.panel_store);
        let start_window_move = action == PanelEditorAction::StartWindowMove;
        let mut effects = self.handle_editor_action(action, now);
        if start_window_move && prev_focus != self.editor_view.focused_field {
            effects.extend(self.broadcast_visual_sync());
        }
        PointerDownOutcome {
            start_window_move,
            effects,
        }
    }

    /// Route a pointer motion into `PanelEditorView`.
    pub fn editor_pointer_motion(&mut self, p: Point, now: Instant) -> Vec<AppEffect> {
        let action = self.editor_view.pointer_motion(p);
        self.handle_editor_action(action, now)
    }

    /// Route a pointer release into `PanelEditorView`.
    pub fn editor_pointer_up(&mut self, now: Instant) -> Vec<AppEffect> {
        let action = self
            .editor_view
            .pointer_up(&mut self.state, &self.panel_store);
        self.handle_editor_action(action, now)
    }

    /// Commit any buffered inline text edit when the Panel Editor window loses focus.
    pub fn editor_focus_out(&mut self, now: Instant) -> Vec<AppEffect> {
        if !self.editor_view.has_active_text_edit() {
            return Vec::new();
        }
        let action = self
            .editor_view
            .commit_text_edit(&mut self.state, &self.panel_store);
        self.handle_editor_action(action, now)
    }

    /// Route a physical or virtual key event into `PanelEditorView`.
    pub fn handle_editor_key_event(
        &mut self,
        code: KeyCode,
        shift: bool,
        ctrl: bool,
        text: KeyText,
        now: Instant,
        read_clipboard: impl FnOnce() -> Option<String>,
    ) -> Vec<AppEffect> {
        let clip = if ctrl && text.resolve_ctrl_shortcut(code) == Some('v') {
            read_clipboard()
        } else {
            None
        };
        let key_event = KeyInputEvent {
            code,
            shift,
            ctrl,
            text,
            clipboard_text: clip.as_deref(),
        };
        let action =
            self.editor_view
                .handle_key_event(key_event, &mut self.state, &self.panel_store);
        self.handle_editor_action(action, now)
    }

    /// Translate a [`SettingsAction`] into [`AppEffect`]s.
    pub fn handle_settings_action(
        &mut self,
        action: SettingsAction,
        now: Instant,
    ) -> Vec<AppEffect> {
        match action {
            SettingsAction::None | SettingsAction::StartWindowMove => Vec::new(),
            SettingsAction::Redraw => vec![AppEffect::MarkDirty(SurfaceTarget::Settings)],
            SettingsAction::ConfigChanged => {
                self.mark_config_dirty(now);
                self.broadcast_visual_sync()
            }
            SettingsAction::LayoutChanged(code) => self.apply_layout_change(&code, true, now),
            SettingsAction::CopyText(txt) => vec![
                AppEffect::CopyClipboard(txt),
                AppEffect::MarkDirty(SurfaceTarget::Settings),
            ],
            SettingsAction::OpenFolder(path) => vec![
                AppEffect::OpenFolder {
                    path,
                    source: SurfaceTarget::Settings,
                },
                AppEffect::MarkDirty(SurfaceTarget::Settings),
            ],
            SettingsAction::OpenPanelEditor => vec![AppEffect::OpenEditor],
            SettingsAction::EnableKdeLockscreen => {
                vec![AppEffect::RunKdeLockscreenAction(
                    KdeLockscreenAction::Enable,
                )]
            }
            SettingsAction::DisableKdeLockscreen => {
                vec![AppEffect::RunKdeLockscreenAction(
                    KdeLockscreenAction::Disable,
                )]
            }
            SettingsAction::DisableKdeMouseOverride => {
                vec![AppEffect::RunKdeLockscreenAction(
                    KdeLockscreenAction::DisableMouseOverride,
                )]
            }
            SettingsAction::EnableSddm => {
                self.settings_view.status_message =
                    Some("Requesting administrator permission for SDDM setup...".to_owned());
                self.settings_view.status_folder = None;
                vec![
                    AppEffect::RunSddmAction(SddmAction::Enable),
                    AppEffect::MarkDirty(SurfaceTarget::Settings),
                ]
            }
            SettingsAction::DisableSddm => {
                self.settings_view.status_message =
                    Some("Requesting administrator permission to disable SDDM...".to_owned());
                self.settings_view.status_folder = None;
                vec![
                    AppEffect::RunSddmAction(SddmAction::Disable),
                    AppEffect::MarkDirty(SurfaceTarget::Settings),
                ]
            }
            SettingsAction::CloseSettings => vec![AppEffect::CloseSettings],
            SettingsAction::QuitApp => vec![AppEffect::Quit],
        }
    }

    /// Translate a [`PanelEditorAction`] into [`AppEffect`]s.
    pub fn handle_editor_action(
        &mut self,
        action: PanelEditorAction,
        now: Instant,
    ) -> Vec<AppEffect> {
        match action {
            PanelEditorAction::None | PanelEditorAction::StartWindowMove => Vec::new(),
            PanelEditorAction::Redraw => vec![AppEffect::MarkDirty(SurfaceTarget::Editor)],
            PanelEditorAction::PanelsChanged => {
                self.mark_config_dirty(now);
                self.broadcast_visual_sync()
            }
            PanelEditorAction::CopyText(txt) => vec![
                AppEffect::CopyClipboard(txt),
                AppEffect::MarkDirty(SurfaceTarget::Editor),
            ],
            PanelEditorAction::OpenFolder(path) => vec![
                AppEffect::OpenFolder {
                    path,
                    source: SurfaceTarget::Editor,
                },
                AppEffect::MarkDirty(SurfaceTarget::Editor),
            ],
            PanelEditorAction::CloseEditor => vec![AppEffect::CloseEditor],
        }
    }

    /// Switch the active keyboard layout and emit input/KDE-sync/tray/redraw effects.
    pub fn apply_layout_change(
        &mut self,
        code: &str,
        push_to_system: bool,
        now: Instant,
    ) -> Vec<AppEffect> {
        if !self.state.set_layout(code) {
            return Vec::new();
        }
        self.mark_config_dirty(now);
        let mut effects = vec![AppEffect::ApplyInputLayout];
        if push_to_system && !self.input_method_mode && self.state.config.layout.system_layout_sync
        {
            effects.push(AppEffect::SyncSystemLayout {
                code: self.state.config.layout.active.clone(),
                auto_register_kde: self.state.config.layout.auto_register_kde_layouts,
            });
        }
        effects.extend(self.broadcast_visual_sync());
        effects
    }

    fn broadcast_visual_sync(&self) -> Vec<AppEffect> {
        vec![
            AppEffect::SyncTray(self.tray_snapshot()),
            AppEffect::MarkDirty(SurfaceTarget::Keyboard),
            AppEffect::MarkDirty(SurfaceTarget::Settings),
            AppEffect::MarkDirty(SurfaceTarget::Editor),
        ]
    }
}

/// Thin platform backend trait implemented by X11, Wayland, and unit-test mocks.
pub trait PlatformBackend {
    fn open_windows(&self) -> OpenWindows;
    fn execute_input(&mut self, cmds: &[InputCommand]);
    fn apply_input_layout(&mut self, layout: &LayoutDefinition);
    fn has_held_keys(&self) -> bool;
    fn has_unaccounted_held_keys(&self, active_held: &[KeyCode]) -> bool;
    fn run_watchdog(&mut self, active_held: &[KeyCode], now: Instant) -> usize;
    fn sync_system_layout(&mut self, code: String, auto_register_kde: bool);
    fn sync_tray(&mut self, snapshot: TraySnapshot);
    fn show_keyboard(&mut self, core: &mut AppCore);
    fn hide_keyboard(&mut self, core: &mut AppCore);
    fn open_settings(&mut self, core: &mut AppCore);
    fn close_settings(&mut self, core: &mut AppCore);
    fn open_editor(&mut self, core: &mut AppCore);
    fn close_editor(&mut self, core: &mut AppCore);
    fn mark_dirty(&mut self, target: SurfaceTarget);
    fn copy_clipboard(&mut self, text: &str);
    fn paste_clipboard(&mut self) -> Option<String>;
    fn open_folder(&mut self, path: &Path) -> Result<(), String>;
    fn run_kde_lockscreen_action(&mut self, action: KdeLockscreenAction) -> Result<String, String>;
    fn run_sddm_action(&mut self, action: SddmAction);
    fn save_config(&mut self, config: &AppConfig) -> Result<(), String>;
}

/// Execute a batch of [`AppEffect`]s emitted by [`AppCore`] against a [`PlatformBackend`].
pub fn execute_effects(
    core: &mut AppCore,
    backend: &mut impl PlatformBackend,
    effects: Vec<AppEffect>,
) {
    for effect in effects {
        match effect {
            AppEffect::ExecuteInput(cmds) => backend.execute_input(&cmds),
            AppEffect::ApplyInputLayout => {
                let layout = core.state.active_layout().clone();
                backend.apply_input_layout(&layout);
            }
            AppEffect::SyncSystemLayout {
                code,
                auto_register_kde,
            } => backend.sync_system_layout(code, auto_register_kde),
            AppEffect::SyncTray(snapshot) => backend.sync_tray(snapshot),
            AppEffect::ShowKeyboard => backend.show_keyboard(core),
            AppEffect::HideKeyboard => backend.hide_keyboard(core),
            AppEffect::OpenSettings => backend.open_settings(core),
            AppEffect::CloseSettings => backend.close_settings(core),
            AppEffect::OpenEditor => backend.open_editor(core),
            AppEffect::CloseEditor => backend.close_editor(core),
            AppEffect::MarkDirty(target) => backend.mark_dirty(target),
            AppEffect::CopyClipboard(txt) => backend.copy_clipboard(&txt),
            AppEffect::OpenFolder { path, source } => {
                if let Err(err) = backend.open_folder(&path) {
                    warn!("Failed opening folder {}: {err}", path.display());
                    let msg = format!("Open folder failed: {err}");
                    match source {
                        SurfaceTarget::Settings => core.settings_view.status_message = Some(msg),
                        SurfaceTarget::Editor => core.editor_view.status_message = Some(msg),
                        SurfaceTarget::Keyboard => {}
                    }
                    backend.mark_dirty(source);
                }
            }
            AppEffect::RunKdeLockscreenAction(action) => {
                let result = backend.run_kde_lockscreen_action(action);
                match result {
                    Ok(msg) => {
                        info!("KDE lockscreen action succeeded: {msg}");
                        core.settings_view.status_message = Some(msg);
                    }
                    Err(err) => {
                        warn!("KDE lockscreen action failed: {err}");
                        let prefix = match action {
                            KdeLockscreenAction::Enable => "Setup failed",
                            KdeLockscreenAction::Disable => "Disable failed",
                            KdeLockscreenAction::DisableMouseOverride => "Update failed",
                        };
                        core.settings_view.status_message = Some(format!("{prefix}: {err}"));
                    }
                }
                core.settings_view.status_folder = None;
                core.settings_view.refresh_system_status();
                backend.mark_dirty(SurfaceTarget::Settings);
            }
            AppEffect::RunSddmAction(action) => backend.run_sddm_action(action),
            AppEffect::RunWatchdog { active_held, now } => {
                let released = backend.run_watchdog(&active_held, now);
                if released > 0 {
                    debug!("Stuck-key watchdog released {released} orphaned key(s)");
                }
                let still_unaccounted = backend.has_unaccounted_held_keys(&active_held);
                core.set_watchdog_pending(still_unaccounted, now);
            }
            AppEffect::SaveConfigNow => {
                core.clear_config_dirty();
                if let Err(err) = backend.save_config(&core.state.config) {
                    warn!("Failed saving config.toml: {err}");
                }
            }
            AppEffect::Quit => core.running = false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use wlboard_core::{PANEL_NUMPAD_NAV, PANEL_STANDARD};

    use super::*;

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_core_fixture(name: &str) -> (TempDirGuard, AppCore) {
        let dir = std::env::temp_dir().join(format!(
            "wlboard_app_core_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let preset_store = PresetStore::with_dir(dir.join("presets"));
        let panel_store = PanelStore::with_dir(dir.join("panels"));
        let state = KeyboardState::new(AppConfig::default(), &preset_store, &panel_store);
        let core = AppCore::new(
            state,
            preset_store,
            panel_store,
            "Mock Test Backend".to_owned(),
            OutputBounds {
                width: 1920,
                height: 1080,
            },
            false,
        );
        (TempDirGuard(dir), core)
    }

    #[derive(Default)]
    struct MockBackend {
        open: OpenWindows,
        executed_inputs: Vec<Vec<InputCommand>>,
        applied_layouts: Vec<String>,
        synced_system_layouts: Vec<(String, bool)>,
        tray_snapshots: Vec<TraySnapshot>,
        dirty_marks: Vec<SurfaceTarget>,
        copied: Vec<String>,
        clipboard_paste: Option<String>,
        opened_folders: Vec<PathBuf>,
        kde_actions: Vec<KdeLockscreenAction>,
        sddm_actions: Vec<SddmAction>,
        saved_configs: usize,
        held_keys: bool,
        unaccounted_held_keys: bool,
        watchdog_calls: Vec<Vec<KeyCode>>,
    }

    impl PlatformBackend for MockBackend {
        fn open_windows(&self) -> OpenWindows {
            self.open
        }

        fn execute_input(&mut self, cmds: &[InputCommand]) {
            self.executed_inputs.push(cmds.to_vec());
        }

        fn apply_input_layout(&mut self, layout: &LayoutDefinition) {
            self.applied_layouts.push(layout.code.clone());
        }

        fn has_held_keys(&self) -> bool {
            self.held_keys
        }

        fn has_unaccounted_held_keys(&self, _active_held: &[KeyCode]) -> bool {
            self.unaccounted_held_keys
        }

        fn run_watchdog(&mut self, active_held: &[KeyCode], _now: Instant) -> usize {
            self.watchdog_calls.push(active_held.to_vec());
            self.unaccounted_held_keys = false;
            self.held_keys = false;
            1
        }

        fn sync_system_layout(&mut self, code: String, auto_register_kde: bool) {
            self.synced_system_layouts.push((code, auto_register_kde));
        }

        fn sync_tray(&mut self, snapshot: TraySnapshot) {
            self.tray_snapshots.push(snapshot);
        }

        fn show_keyboard(&mut self, core: &mut AppCore) {
            if self.open.keyboard {
                return;
            }
            self.open.keyboard = true;
            let effects = core.on_keyboard_opened();
            execute_effects(core, self, effects);
        }

        fn hide_keyboard(&mut self, core: &mut AppCore) {
            self.open.keyboard = false;
            let effects = core.on_keyboard_closed();
            execute_effects(core, self, effects);
        }

        fn open_settings(&mut self, core: &mut AppCore) {
            if self.open.settings {
                return;
            }
            let _ = core.prepare_open_settings();
            self.open.settings = true;
            let effects = core.on_settings_opened();
            execute_effects(core, self, effects);
        }

        fn close_settings(&mut self, core: &mut AppCore) {
            self.open.settings = false;
            let effects = core.on_settings_closed();
            execute_effects(core, self, effects);
        }

        fn open_editor(&mut self, core: &mut AppCore) {
            if self.open.editor {
                return;
            }
            let _ = core.prepare_open_editor();
            self.open.editor = true;
            let effects = core.on_editor_opened();
            execute_effects(core, self, effects);
        }

        fn close_editor(&mut self, core: &mut AppCore) {
            self.open.editor = false;
            let effects = core.on_editor_closed(Instant::now());
            execute_effects(core, self, effects);
        }

        fn mark_dirty(&mut self, target: SurfaceTarget) {
            self.dirty_marks.push(target);
        }

        fn copy_clipboard(&mut self, text: &str) {
            self.copied.push(text.to_owned());
        }

        fn paste_clipboard(&mut self) -> Option<String> {
            self.clipboard_paste.clone()
        }

        fn open_folder(&mut self, path: &Path) -> Result<(), String> {
            self.opened_folders.push(path.to_path_buf());
            Ok(())
        }

        fn run_kde_lockscreen_action(
            &mut self,
            action: KdeLockscreenAction,
        ) -> Result<String, String> {
            self.kde_actions.push(action);
            Ok("KDE updated".to_owned())
        }

        fn run_sddm_action(&mut self, action: SddmAction) {
            self.sddm_actions.push(action);
        }

        fn save_config(&mut self, _config: &AppConfig) -> Result<(), String> {
            self.saved_configs += 1;
            Ok(())
        }
    }

    #[test]
    fn platform_events_drive_visibility_layout_panel_style_and_quit_via_mock_backend() {
        let (_tmp, mut core) = make_core_fixture("platform_events");
        let mut backend = MockBackend::default();
        let t0 = Instant::now();

        // ToggleVisible when hidden -> ShowKeyboard -> opens keyboard & syncs tray.
        let fx = core.handle_platform_event(PlatformEvent::ToggleVisible, backend.open, t0);
        assert_eq!(fx, vec![AppEffect::ShowKeyboard]);
        execute_effects(&mut core, &mut backend, fx);
        assert!(backend.open.keyboard);
        assert!(core.state.visible);
        assert_eq!(backend.tray_snapshots.len(), 1);

        // ToggleVisible when open -> HideKeyboard -> closes keyboard, releases keys & syncs tray.
        let fx = core.handle_platform_event(PlatformEvent::ToggleVisible, backend.open, t0);
        assert_eq!(fx, vec![AppEffect::HideKeyboard]);
        execute_effects(&mut core, &mut backend, fx);
        assert!(!backend.open.keyboard);
        assert!(!core.state.visible);

        // SetLayout switches active layout, applies to injector, and pushes to system sync when enabled.
        core.state.config.layout.system_layout_sync = true;
        let fx =
            core.handle_platform_event(PlatformEvent::SetLayout("de".to_owned()), backend.open, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(core.state.config.layout.active, "de");
        assert_eq!(backend.applied_layouts, vec!["de"]);
        assert_eq!(backend.synced_system_layouts.len(), 1);
        assert_eq!(backend.synced_system_layouts[0].0, "de");

        // ExternalLayoutChanged updates active layout WITHOUT re-pushing to system sync (no loop).
        let fx = core.handle_platform_event(
            PlatformEvent::ExternalLayoutChanged("fr".to_owned()),
            backend.open,
            t0,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(core.state.config.layout.active, "fr");
        assert_eq!(backend.applied_layouts, vec!["de", "fr"]);
        assert_eq!(backend.synced_system_layouts.len(), 1);

        // SetPanel & ToggleCompactStyle update state and emit tray + dirty sync.
        let fx = core.handle_platform_event(
            PlatformEvent::SetPanel(PANEL_NUMPAD_NAV.to_owned()),
            backend.open,
            t0,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(core.state.config.layout.active_panel, PANEL_NUMPAD_NAV);

        let prev_style = core.state.config.layout.style;
        let fx = core.handle_platform_event(PlatformEvent::ToggleCompactStyle, backend.open, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert_ne!(core.state.config.layout.style, prev_style);

        // Quit sets running = false.
        assert!(core.running);
        let fx = core.handle_platform_event(PlatformEvent::Quit, backend.open, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert!(!core.running);
    }

    #[test]
    fn settings_and_editor_actions_emit_expected_effects_and_update_status() {
        let (_tmp, mut core) = make_core_fixture("actions");
        let mut backend = MockBackend::default();
        let t0 = Instant::now();

        // CopyText copies to clipboard and marks Settings dirty.
        let fx = core.handle_settings_action(SettingsAction::CopyText("#1E88E5".to_owned()), t0);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(backend.copied, vec!["#1E88E5"]);
        assert!(backend.dirty_marks.contains(&SurfaceTarget::Settings));

        // OpenPanelEditor opens editor via backend and marks Keyboard dirty.
        let fx = core.handle_settings_action(SettingsAction::OpenPanelEditor, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert!(backend.open.editor);
        assert!(core.state.panel_editor_open);

        // KDE lockscreen and SDDM actions route through PlatformBackend.
        let fx = core.handle_settings_action(SettingsAction::EnableKdeLockscreen, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(backend.kde_actions, vec![KdeLockscreenAction::Enable]);
        assert_eq!(
            core.settings_view.status_message.as_deref(),
            Some("KDE updated")
        );

        let fx = core.handle_settings_action(SettingsAction::EnableSddm, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(backend.sddm_actions, vec![SddmAction::Enable]);

        // Closing Panel Editor commits pending draft edits and updates tray & views.
        core.editor_view.begin_text_edit(
            crate::panel_editor::EditorField::PanelName,
            &mut core.state,
            &core.panel_store,
        );
        let _ =
            core.handle_editor_key_event(KeyCode::A, false, true, KeyText::FallbackUs, t0, || None);
        backend.clipboard_paste = Some("  Edited Panel  ".to_owned());
        let _ =
            core.handle_editor_key_event(KeyCode::V, false, true, KeyText::FallbackUs, t0, || {
                backend.paste_clipboard()
            });
        let fx = core.handle_editor_action(PanelEditorAction::CloseEditor, t0);
        execute_effects(&mut core, &mut backend, fx);
        assert!(!backend.open.editor);
        assert!(!core.state.panel_editor_open);
        assert_eq!(core.editor_view.editing_panel.name, "Edited Panel");
    }

    #[test]
    fn debounced_save_repeat_and_watchdog_timers_advance_deterministically() {
        let (_tmp, mut core) = make_core_fixture("timers");
        let mut backend = MockBackend::default();
        let t0 = Instant::now();

        // Idle: no deadline (0 wakeups/sec).
        assert_eq!(core.next_timer_deadline(false, t0), None);

        // Geometry resize marks config dirty with 250ms debounce.
        core.on_keyboard_resized(900, 320, t0);
        assert_eq!(core.state.config.window.width, 900);
        assert_eq!(core.state.config.window.height, 320);
        assert_eq!(
            core.next_timer_deadline(false, t0),
            Some(t0 + CONFIG_SAVE_DEBOUNCE)
        );

        // Before 250ms: no save yet.
        let fx = core.periodic_tick(false, t0 + Duration::from_millis(100));
        assert!(fx.is_empty());

        // At 250ms: emits SaveConfigNow and clears dirty timer.
        let fx = core.periodic_tick(false, t0 + CONFIG_SAVE_DEBOUNCE);
        assert_eq!(fx, vec![AppEffect::SaveConfigNow]);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(backend.saved_configs, 1);
        assert_eq!(
            core.next_timer_deadline(false, t0 + CONFIG_SAVE_DEBOUNCE),
            None
        );

        // Virtual key press arms repeat timer (420ms) and executes press commands.
        let layout = KeyboardViewLayout::compute(&core.state, 900.0, 320.0);
        let letter_idx = layout
            .keys
            .iter()
            .position(|k| {
                matches!(k.resolved.grid.action, GridKeyAction::LayoutKey { .. })
                    && !matches!(k.resolved.grid.role, KeyRole::Modifier(_))
            })
            .expect("letter key in standard panel");
        let expected_kc = match layout.keys[letter_idx].resolved.grid.action {
            GridKeyAction::LayoutKey { keycode } => keycode,
            _ => unreachable!(),
        };
        let fx = core.handle_keyboard_hit(
            KeyboardHit::Key(letter_idx),
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: false,
                physical_ctrl: false,
                open: OpenWindows {
                    keyboard: true,
                    settings: false,
                    editor: false,
                },
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(
            core.next_timer_deadline(false, t0),
            Some(t0 + REPEAT_INITIAL_DELAY)
        );

        // At repeat deadline: emits Tap(expected_kc) and reschedules at +55ms.
        let t_rep = t0 + REPEAT_INITIAL_DELAY;
        let fx = core.periodic_tick(false, t_rep);
        assert_eq!(
            fx,
            vec![AppEffect::ExecuteInput(vec![InputCommand::Tap(
                expected_kc
            )])]
        );
        assert_eq!(
            core.next_timer_deadline(false, t_rep),
            Some(t_rep + REPEAT_INTERVAL)
        );

        // Releasing contact cancels repeat timer cleanly.
        let fx = core.handle_keyboard_release(ContactId::Pointer, false, t_rep);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(core.next_timer_deadline(false, t_rep), None);

        // Unaccounted held key arms watchdog; periodic_tick runs watchdog and clears deadline once released.
        backend.held_keys = true;
        backend.unaccounted_held_keys = true;
        assert_eq!(
            core.next_timer_deadline(true, t_rep),
            Some(t_rep + WATCHDOG_CHECK_DELAY)
        );
        let fx = core.periodic_tick(true, t_rep + WATCHDOG_CHECK_DELAY);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(backend.watchdog_calls.len(), 1);
        assert_eq!(
            core.next_timer_deadline(false, t_rep + WATCHDOG_CHECK_DELAY),
            None
        );

        // Ensure default panel stays valid after test transitions.
        assert_eq!(core.state.config.layout.active_panel, PANEL_STANDARD);
    }

    #[test]
    fn keyboard_hits_route_toolbar_actions_inline_typing_hover_and_shutdown() {
        let (_tmp, mut core) = make_core_fixture("kb_hits");
        let mut backend = MockBackend::default();
        let t0 = Instant::now();

        // Startup with visible keyboard opens it via MockBackend.
        core.state.visible = true;
        let fx = core.startup_effects();
        execute_effects(&mut core, &mut backend, fx);
        assert!(backend.open.keyboard);

        let layout = KeyboardViewLayout::compute(&core.state, 900.0, 320.0);

        // Hovering a toolbar item updates hovered_toolbar and marks keyboard dirty once.
        let fx = core.update_keyboard_hover(Some(&KeyboardHit::ToolbarOptions), &layout);
        assert_eq!(fx, vec![AppEffect::MarkDirty(SurfaceTarget::Keyboard)]);
        assert_eq!(core.hovered_toolbar, Some(KeyboardHit::ToolbarOptions));
        assert!(
            core.update_keyboard_hover(Some(&KeyboardHit::ToolbarOptions), &layout)
                .is_empty()
        );

        // ToolbarOptions toggles Settings open, then closed.
        let fx = core.handle_keyboard_hit(
            KeyboardHit::ToolbarOptions,
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: false,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert!(backend.open.settings);

        // Virtual keyboard key typed while Settings PresetName is focused routes into SettingsView
        // instead of emitting virtual key injection commands!
        core.settings_view.focused_field = Some(crate::settings_view::FocusedField::PresetName);
        core.settings_view.preset_name_input.clear();
        let key_a_idx = layout
            .keys
            .iter()
            .position(|k| {
                matches!(
                    k.resolved.grid.action,
                    GridKeyAction::LayoutKey {
                        keycode: KeyCode::A
                    }
                )
            })
            .expect("A key in standard panel");
        let prev_input_count = backend.executed_inputs.len();
        let fx = core.handle_keyboard_hit(
            KeyboardHit::Key(key_a_idx),
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: false,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(core.settings_view.preset_name_input, "a");
        assert_eq!(
            backend.executed_inputs.len(),
            prev_input_count,
            "inline typing must not inject into external apps"
        );

        // Right-clicking ToolbarPanelCycle opens Panel Editor; left-clicking cycles panel.
        let fx = core.handle_keyboard_hit(
            KeyboardHit::ToolbarPanelCycle,
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: true,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert!(backend.open.editor);

        let before_panel = core.state.config.layout.active_panel.clone();
        let fx = core.handle_keyboard_hit(
            KeyboardHit::ToolbarPanelCycle,
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: false,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert_ne!(core.state.config.layout.active_panel, before_panel);

        // Leave clears hover state and emits release + redraw; shutdown releases & saves config.
        let fx = core.handle_keyboard_leave(t0);
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(core.hovered_toolbar, None);
        assert_eq!(core.state.hovered_key_id, None);

        let fx = core.shutdown_effects();
        execute_effects(&mut core, &mut backend, fx);
        assert_eq!(backend.saved_configs, 1);
    }

    #[test]
    fn input_method_mode_and_touch_cancel_preserve_wayland_invariants() {
        let (_tmp, mut core) = make_core_fixture("im_mode");
        let mut backend = MockBackend::default();
        let t0 = Instant::now();

        // Enable input-method mode (lockscreen/SDDM).
        core.input_method_mode = true;
        core.state.input_method_mode = true;
        let layout = KeyboardViewLayout::compute(&core.state, 900.0, 320.0);

        // ToolbarOptions must be suppressed in IM mode (no Settings window on lockscreen).
        let fx = core.handle_keyboard_hit(
            KeyboardHit::ToolbarOptions,
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: false,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        assert!(fx.is_empty());

        // Right-clicking ToolbarPanelCycle in IM mode cycles panels instead of opening Editor.
        let prev_panel = core.state.config.layout.active_panel.clone();
        let fx = core.handle_keyboard_hit(
            KeyboardHit::ToolbarPanelCycle,
            &layout,
            KeyboardHitContext {
                contact: ContactId::Pointer,
                right_click: true,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        assert!(!fx.contains(&AppEffect::OpenEditor));
        assert_ne!(core.state.config.layout.active_panel, prev_panel);

        // Character key press in IM mode does NOT arm key-repeat (only non-Character keys repeat).
        let char_idx = layout
            .keys
            .iter()
            .position(|k| {
                matches!(k.resolved.grid.action, GridKeyAction::LayoutKey { .. })
                    && k.resolved.grid.role == KeyRole::Character
            })
            .expect("character key");
        let fx = core.handle_keyboard_hit(
            KeyboardHit::Key(char_idx),
            &layout,
            KeyboardHitContext {
                contact: ContactId::Touch(1),
                right_click: false,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert!(core.repeat.is_none());

        // Backspace (Action role) DOES arm repeat in IM mode, and cancel_all_interactions clears it.
        let bksp_idx = layout
            .keys
            .iter()
            .position(|k| {
                matches!(
                    k.resolved.grid.action,
                    GridKeyAction::FixedKey {
                        keycode: KeyCode::BACKSPACE
                    }
                )
            })
            .expect("backspace key");
        let fx = core.handle_keyboard_hit(
            KeyboardHit::Key(bksp_idx),
            &layout,
            KeyboardHitContext {
                contact: ContactId::Touch(2),
                right_click: false,
                physical_ctrl: false,
                open: backend.open,
                now: t0,
            },
            || None,
        );
        execute_effects(&mut core, &mut backend, fx);
        assert!(core.repeat.is_some());

        let cancel_fx = core.cancel_all_interactions();
        assert!(cancel_fx.contains(&AppEffect::MarkDirty(SurfaceTarget::Keyboard)));
        execute_effects(&mut core, &mut backend, cancel_fx);
        assert!(core.repeat.is_none());

        // Settings header click while a text field is focused requests window move AND marks dirty.
        core.settings_view.focused_field = Some(crate::settings_view::FocusedField::PresetName);
        let outcome = core.settings_pointer_down(Point::new(10.0, 10.0), t0);
        assert!(outcome.start_window_move);
        assert_eq!(core.settings_view.focused_field, None);
        assert!(
            outcome
                .effects
                .contains(&AppEffect::MarkDirty(SurfaceTarget::Settings))
        );
    }
}
