//! Dedicated 3-pane visual **Panel Editor** (`960×590` resizable `xdg_toplevel` window)
//! with a 0.5-unit snap-grid canvas, drag-to-move, drag-to-resize, and full Key Inspector.

mod canvas;
mod inspector;
mod sidebar;
mod toolbar;
mod widgets;

use std::path::PathBuf;

use tiny_skia::Pixmap;
use wlboard_core::{
    Color, CompactPage, GridKeyAction, GridKeySpec, IconId, KeyCode, KeyRole, KeyboardState,
    ModifierKind, PANEL_COMPACT_TV, PANEL_NUMPAD_NAV, PANEL_SHORTCUTS_MEDIA, PANEL_STANDARD,
    PanelDefinition, PanelStore, Point, Rect, build_compact_tv_panel, build_numpad_nav_panel,
    build_shortcuts_media_panel, build_standard_panel,
};

use crate::canvas::UiRenderer;
use crate::text_field::{
    CommitResult, KeyInputEvent, KeyText, TextField, TextFieldConfig, TextFieldOutcome,
};

use self::widgets::{HEADER_HEIGHT, PaneLayout, RenderContext};

pub const PANEL_EDITOR_DEFAULT_WIDTH: u32 = 960;
pub const PANEL_EDITOR_DEFAULT_HEIGHT: u32 = 590;

/// Ordered picker keycode table cycled in the Key Inspector.
const INSPECTOR_KEYCODES: &[KeyCode] = &[
    KeyCode::A,
    KeyCode::B,
    KeyCode::C,
    KeyCode::D,
    KeyCode::E,
    KeyCode::F,
    KeyCode::G,
    KeyCode::H,
    KeyCode::I,
    KeyCode::J,
    KeyCode::K,
    KeyCode::L,
    KeyCode::M,
    KeyCode::N,
    KeyCode::O,
    KeyCode::P,
    KeyCode::Q,
    KeyCode::R,
    KeyCode::S,
    KeyCode::T,
    KeyCode::U,
    KeyCode::V,
    KeyCode::W,
    KeyCode::X,
    KeyCode::Y,
    KeyCode::Z,
    KeyCode::KEY_1,
    KeyCode::KEY_2,
    KeyCode::KEY_3,
    KeyCode::KEY_4,
    KeyCode::KEY_5,
    KeyCode::KEY_6,
    KeyCode::KEY_7,
    KeyCode::KEY_8,
    KeyCode::KEY_9,
    KeyCode::KEY_0,
    KeyCode::SPACE,
    KeyCode::ENTER,
    KeyCode::BACKSPACE,
    KeyCode::DELETE,
    KeyCode::TAB,
    KeyCode::ESC,
    KeyCode::INSERT,
    KeyCode::HOME,
    KeyCode::END,
    KeyCode::PAGEUP,
    KeyCode::PAGEDOWN,
    KeyCode::UP,
    KeyCode::DOWN,
    KeyCode::LEFT,
    KeyCode::RIGHT,
    KeyCode::LEFTSHIFT,
    KeyCode::CAPSLOCK,
    KeyCode::LEFTCTRL,
    KeyCode::LEFTALT,
    KeyCode::RIGHTALT,
    KeyCode::LEFTMETA,
    KeyCode::F1,
    KeyCode::F2,
    KeyCode::F3,
    KeyCode::F4,
    KeyCode::F5,
    KeyCode::F6,
    KeyCode::F7,
    KeyCode::F8,
    KeyCode::F9,
    KeyCode::F10,
    KeyCode::F11,
    KeyCode::F12,
    KeyCode::BRIGHTNESSDOWN,
    KeyCode::BRIGHTNESSUP,
    KeyCode::PREVIOUSSONG,
    KeyCode::PLAYPAUSE,
    KeyCode::NEXTSONG,
    KeyCode::MUTE,
    KeyCode::VOLUMEDOWN,
    KeyCode::VOLUMEUP,
    KeyCode::SYSRQ,
];

/// Inline text inputs inside the Panel Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorField {
    PanelName,
    KeyLabel,
    KeyShiftLabel,
    SnippetText,
}

/// Actions emitted by `PanelEditorView` back to the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelEditorAction {
    None,
    Redraw,
    /// User pressed an empty header or chrome region — initiate native compositor window move.
    StartWindowMove,
    PanelsChanged,
    CopyText(String),
    OpenFolder(PathBuf),
    CloseEditor,
}

#[derive(Debug, Clone, Copy)]
enum CanvasDrag {
    Move {
        key_idx: usize,
        offset_cols: f32,
        offset_rows: f32,
    },
    Resize {
        key_idx: usize,
    },
}

#[derive(Debug, Clone)]
enum EditorHit {
    CloseButton,
    AddKey,
    DeleteKey,
    ResetBuiltin,
    OpenPanelsFolder,
    NewPanel,
    DuplicatePanel,
    DeletePanel,
    SelectPanel(String),
    PanelNameInput,
    GridColsStep(f32),
    GridRowsStep(f32),
    CanvasKey(usize),
    CanvasKeyResize(usize),
    KeyLabelInput,
    KeyShiftInput,
    SnippetInput,
    ActionKind(u8),
    KeycodeStep(isize),
    ShortcutModToggle(ModifierKind),
    TargetPanelSelect(String),
    GeomStep { field: u8, delta: f32 },
    RoleSelect(KeyRole),
    ColorOverride(Option<Color>),
}

/// Buffered inline text editing state for a single `EditorField`, backed by the shared [`TextField`].
///
/// Keeps live draft edits separate from persisted `PanelDefinition` fields so typing
/// (including spaces or temporarily clearing a panel name) never trims or saves mid-edit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveTextEdit {
    field: EditorField,
    text: TextField,
}

impl ActiveTextEdit {
    fn new(field: EditorField, initial: String) -> Self {
        let config = match field {
            EditorField::PanelName => TextFieldConfig::panel_name(),
            EditorField::KeyLabel | EditorField::KeyShiftLabel | EditorField::SnippetText => {
                TextFieldConfig::panel_key_text()
            }
        };
        Self {
            field,
            text: TextField::new(initial, config),
        }
    }
}

/// State & renderer for the built-in 3-pane visual **Panel Editor** window.
#[derive(Debug, Clone)]
pub struct PanelEditorView {
    pub width: f32,
    pub height: f32,
    pub editing_panel: PanelDefinition,
    pub selected_key_idx: Option<usize>,
    pub focused_field: Option<EditorField>,
    pub selection_all: bool,
    pub status_message: Option<String>,
    active_edit: Option<ActiveTextEdit>,
    canvas_rect: Rect,
    drag: Option<CanvasDrag>,
    hits: Vec<(Rect, EditorHit)>,
}

impl PanelEditorView {
    #[must_use]
    pub fn new(state: &KeyboardState) -> Self {
        let panel = state.active_panel_def();
        let selected = if panel.keys.is_empty() { None } else { Some(0) };
        Self {
            width: PANEL_EDITOR_DEFAULT_WIDTH as f32,
            height: PANEL_EDITOR_DEFAULT_HEIGHT as f32,
            editing_panel: panel,
            selected_key_idx: selected,
            focused_field: None,
            selection_all: false,
            status_message: None,
            active_edit: None,
            canvas_rect: Rect::default(),
            drag: None,
            hits: Vec::new(),
        }
    }

    pub fn load_panel(&mut self, panel: PanelDefinition) {
        self.selected_key_idx = if panel.keys.is_empty() { None } else { Some(0) };
        self.editing_panel = panel;
        self.active_edit = None;
        self.sync_edit_focus_fields();
        self.drag = None;
    }

    fn sync_edit_focus_fields(&mut self) {
        match &self.active_edit {
            Some(edit) => {
                self.focused_field = Some(edit.field);
                self.selection_all = edit.text.is_all_selected();
            }
            None => {
                self.focused_field = None;
                self.selection_all = false;
            }
        }
    }

    /// True if an inline text field is currently focused or holds an uncommitted draft.
    #[must_use]
    pub fn has_active_text_edit(&self) -> bool {
        self.active_edit.is_some() || self.focused_field.is_some()
    }

    /// Return the live draft text when `field` is actively being edited, or its stored value otherwise.
    #[must_use]
    pub fn field_text(&self, field: EditorField) -> Option<&str> {
        if let Some(ref edit) = self.active_edit
            && edit.field == field
        {
            return Some(edit.text.text());
        }
        self.stored_field_text(field)
    }

    fn ensure_active_edit(&mut self) -> Option<&mut ActiveTextEdit> {
        let field = self.focused_field?;
        let needs_init = self
            .active_edit
            .as_ref()
            .is_none_or(|edit| edit.field != field);
        if needs_init {
            let initial = self.stored_field_text(field)?.to_owned();
            let mut edit = ActiveTextEdit::new(field, initial);
            if self.selection_all {
                edit.text.select_all();
            }
            self.active_edit = Some(edit);
        } else if let Some(ref mut edit) = self.active_edit {
            if self.selection_all && !edit.text.is_all_selected() {
                edit.text.select_all();
            } else if !self.selection_all && edit.text.is_all_selected() {
                edit.text.clear_selection();
            }
        }
        self.active_edit.as_mut()
    }

    /// Focus `field` for buffered inline text editing, committing any previously focused field first.
    pub fn begin_text_edit(
        &mut self,
        field: EditorField,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        if let Some(ref mut edit) = self.active_edit
            && edit.field == field
        {
            edit.text.clear_selection();
            self.sync_edit_focus_fields();
            return PanelEditorAction::Redraw;
        }
        let prior_commit = self.commit_text_edit(state, panel_store);
        if let Some(initial) = self.stored_field_text(field).map(ToOwned::to_owned) {
            self.active_edit = Some(ActiveTextEdit::new(field, initial));
            self.sync_edit_focus_fields();
        }
        if prior_commit == PanelEditorAction::PanelsChanged {
            PanelEditorAction::PanelsChanged
        } else {
            PanelEditorAction::Redraw
        }
    }

    /// Commit and persist any active inline text draft (trimming `PanelName`, reverting if empty),
    /// then clear text focus. Safe to call on Enter, focus loss, or window close.
    pub fn commit_text_edit(
        &mut self,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        let Some(mut edit) = self.active_edit.take() else {
            let had_focus = self.focused_field.take().is_some();
            self.selection_all = false;
            return if had_focus {
                PanelEditorAction::Redraw
            } else {
                PanelEditorAction::None
            };
        };
        self.sync_edit_focus_fields();

        match edit.text.commit() {
            CommitResult::RevertedEmpty { original } => {
                if let Some(slot) = self.stored_field_mut(edit.field) {
                    *slot = original;
                }
                self.status_message = Some("Panel name cannot be empty — reverted".to_owned());
                PanelEditorAction::Redraw
            }
            CommitResult::Committed { value, changed } => {
                if let Some(slot) = self.stored_field_mut(edit.field) {
                    *slot = value;
                }
                if changed {
                    self.save_current(state, panel_store)
                } else {
                    PanelEditorAction::Redraw
                }
            }
        }
    }

    /// Discard the active inline text draft, restore the original value, and clear text focus.
    pub fn cancel_text_edit(&mut self) -> PanelEditorAction {
        let Some(mut edit) = self.active_edit.take() else {
            let had_focus = self.focused_field.take().is_some();
            self.selection_all = false;
            return if had_focus {
                PanelEditorAction::Redraw
            } else {
                PanelEditorAction::None
            };
        };
        let original = edit.text.revert();
        if let Some(slot) = self.stored_field_mut(edit.field) {
            *slot = original;
        }
        self.sync_edit_focus_fields();
        PanelEditorAction::Redraw
    }

    fn save_current(
        &mut self,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        self.editing_panel.sanitize();
        match panel_store.save(&self.editing_panel) {
            Ok(saved) => {
                self.editing_panel = saved.clone();
                state.reload_panels(panel_store);
                state.set_panel(&saved.id);
                PanelEditorAction::PanelsChanged
            }
            Err(err) => {
                self.status_message = Some(format!("Save error: {err}"));
                PanelEditorAction::Redraw
            }
        }
    }

    /// Returns true if `p` hovers an empty header area suitable for showing a grab cursor.
    #[must_use]
    pub fn is_header_drag_area(&self, p: Point) -> bool {
        p.y <= HEADER_HEIGHT && !self.hits.iter().any(|(r, _)| r.contains(p))
    }

    /// Handle pointer press inside the Panel Editor window.
    pub fn pointer_down(
        &mut self,
        p: Point,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(p))
            .map(|(_, h)| h.clone());

        let Some(hit) = hit else {
            let committed = self.commit_text_edit(state, panel_store);
            if !self.canvas_rect.contains(p) {
                return PanelEditorAction::StartWindowMove;
            }
            return if committed == PanelEditorAction::PanelsChanged {
                PanelEditorAction::PanelsChanged
            } else {
                PanelEditorAction::Redraw
            };
        };
        self.status_message = None;

        match &hit {
            EditorHit::PanelNameInput => {
                return self.begin_text_edit(EditorField::PanelName, state, panel_store);
            }
            EditorHit::KeyLabelInput => {
                return self.begin_text_edit(EditorField::KeyLabel, state, panel_store);
            }
            EditorHit::KeyShiftInput => {
                return self.begin_text_edit(EditorField::KeyShiftLabel, state, panel_store);
            }
            EditorHit::SnippetInput => {
                return self.begin_text_edit(EditorField::SnippetText, state, panel_store);
            }
            EditorHit::DeletePanel | EditorHit::ResetBuiltin => {
                let _ = self.cancel_text_edit();
            }
            _ => {}
        }

        // Any other click moves focus out of the active text input: commit draft edits first.
        let prior_commit = if !matches!(hit, EditorHit::DeletePanel | EditorHit::ResetBuiltin) {
            self.commit_text_edit(state, panel_store)
        } else {
            PanelEditorAction::None
        };

        let action = match hit {
            EditorHit::CloseButton => PanelEditorAction::CloseEditor,
            EditorHit::OpenPanelsFolder => {
                self.status_message = Some(format!("Opened {}", panel_store.dir().display()));
                PanelEditorAction::OpenFolder(panel_store.dir().to_path_buf())
            }
            EditorHit::SelectPanel(id) => {
                if let Some(found) = state.panels.iter().find(|p| p.id == id).cloned() {
                    let resolved =
                        if found.id == PANEL_COMPACT_TV && !panel_store.has_override(&found.id) {
                            build_compact_tv_panel(state.active_layout(), CompactPage::Letters)
                        } else {
                            found
                        };
                    self.load_panel(resolved);
                    state.set_panel(&id);
                    return PanelEditorAction::PanelsChanged;
                }
                PanelEditorAction::Redraw
            }
            EditorHit::NewPanel => {
                let mut idx = 1;
                let (id, name) = loop {
                    let cand_id = format!("custom-panel-{idx}");
                    if !state.panels.iter().any(|p| p.id == cand_id) {
                        break (cand_id, format!("Custom Panel {idx}"));
                    }
                    idx += 1;
                };
                let mut panel = PanelDefinition {
                    id,
                    name,
                    cols: 10.0,
                    rows: 4.0,
                    keys: vec![
                        GridKeySpec {
                            id: "custom_1".to_owned(),
                            x: 0.0,
                            y: 0.0,
                            w: 2.0,
                            h: 1.0,
                            action: GridKeyAction::Shortcut {
                                modifiers: vec![ModifierKind::Ctrl],
                                keycode: KeyCode::C,
                            },
                            role: KeyRole::Action,
                            label: "Copy".to_owned(),
                            shift_label: "Ctrl+C".to_owned(),
                            icon: None,
                            symbol_icon: None,
                            color_override: None,
                        },
                        GridKeySpec {
                            id: "custom_2".to_owned(),
                            x: 2.0,
                            y: 0.0,
                            w: 2.0,
                            h: 1.0,
                            action: GridKeyAction::Shortcut {
                                modifiers: vec![ModifierKind::Ctrl],
                                keycode: KeyCode::V,
                            },
                            role: KeyRole::Action,
                            label: "Paste".to_owned(),
                            shift_label: "Ctrl+V".to_owned(),
                            icon: None,
                            symbol_icon: None,
                            color_override: None,
                        },
                        GridKeySpec {
                            id: "custom_back".to_owned(),
                            x: 0.0,
                            y: 3.0,
                            w: 2.0,
                            h: 1.0,
                            action: GridKeyAction::SwitchPanel {
                                panel_id: PANEL_STANDARD.to_owned(),
                            },
                            role: KeyRole::LayerToggle,
                            label: "ABC".to_owned(),
                            shift_label: String::new(),
                            icon: None,
                            symbol_icon: None,
                            color_override: None,
                        },
                    ],
                    built_in: false,
                };
                panel.sanitize();
                self.load_panel(panel);
                self.status_message = Some("Created new custom panel".to_owned());
                self.save_current(state, panel_store)
            }
            EditorHit::DuplicatePanel => {
                let mut dup = self.editing_panel.clone();
                dup.built_in = false;
                dup.name = format!("{} Copy", dup.name);
                dup.id = format!("{}-copy-{}", dup.id, state.panels.len() + 1);
                self.load_panel(dup);
                self.status_message = Some("Duplicated panel".to_owned());
                self.save_current(state, panel_store)
            }
            EditorHit::DeletePanel => {
                if self.editing_panel.built_in {
                    self.status_message =
                        Some("Built-in panels can be reset instead of deleted".to_owned());
                    return PanelEditorAction::Redraw;
                }
                let del_id = self.editing_panel.id.clone();
                let _ = panel_store.delete(&del_id);
                state.reload_panels(panel_store);
                state.set_panel(PANEL_STANDARD);
                self.load_panel(state.active_panel_def());
                self.status_message = Some("Deleted custom panel".to_owned());
                PanelEditorAction::PanelsChanged
            }
            EditorHit::ResetBuiltin => {
                let id = self.editing_panel.id.clone();
                let _ = panel_store.delete(&id);
                let fresh = match id.as_str() {
                    PANEL_COMPACT_TV => {
                        build_compact_tv_panel(state.active_layout(), CompactPage::Letters)
                    }
                    PANEL_NUMPAD_NAV => build_numpad_nav_panel(),
                    PANEL_SHORTCUTS_MEDIA => build_shortcuts_media_panel(),
                    _ => build_standard_panel(),
                };
                state.reload_panels(panel_store);
                self.load_panel(fresh);
                self.status_message = Some("Restored built-in panel default".to_owned());
                PanelEditorAction::PanelsChanged
            }
            EditorHit::AddKey => {
                let (fx, fy) = self.editing_panel.find_free_slot(1.0, 1.0);
                let new_id = self.editing_panel.next_key_id();
                self.editing_panel.keys.push(GridKeySpec {
                    id: new_id,
                    x: fx,
                    y: fy,
                    w: 1.0,
                    h: 1.0,
                    action: GridKeyAction::FixedKey {
                        keycode: KeyCode::DELETE,
                    },
                    role: KeyRole::Action,
                    label: "Del".to_owned(),
                    shift_label: String::new(),
                    icon: None,
                    symbol_icon: Some(IconId::ForwardDelete),
                    color_override: None,
                });
                self.selected_key_idx = Some(self.editing_panel.keys.len() - 1);
                self.status_message = Some("Added new key on 0.5u grid".to_owned());
                self.save_current(state, panel_store)
            }
            EditorHit::DeleteKey => {
                if let Some(idx) = self.selected_key_idx
                    && idx < self.editing_panel.keys.len()
                {
                    self.editing_panel.keys.remove(idx);
                    self.selected_key_idx = if self.editing_panel.keys.is_empty() {
                        None
                    } else {
                        Some(idx.min(self.editing_panel.keys.len() - 1))
                    };
                    self.status_message = Some("Removed selected key".to_owned());
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
            EditorHit::PanelNameInput
            | EditorHit::KeyLabelInput
            | EditorHit::KeyShiftInput
            | EditorHit::SnippetInput => PanelEditorAction::Redraw,
            EditorHit::GridColsStep(delta) => {
                self.editing_panel.cols =
                    PanelDefinition::snap_half(self.editing_panel.cols + delta).clamp(4.0, 24.0);
                self.save_current(state, panel_store)
            }
            EditorHit::GridRowsStep(delta) => {
                self.editing_panel.rows =
                    PanelDefinition::snap_half(self.editing_panel.rows + delta).clamp(2.0, 10.0);
                self.save_current(state, panel_store)
            }
            EditorHit::CanvasKeyResize(idx) => {
                self.selected_key_idx = Some(idx);
                self.drag = Some(CanvasDrag::Resize { key_idx: idx });
                PanelEditorAction::Redraw
            }
            EditorHit::CanvasKey(idx) => {
                self.selected_key_idx = Some(idx);
                if let Some(k) = self.editing_panel.keys.get(idx) {
                    let gx = ((p.x - self.canvas_rect.x) / self.canvas_rect.w.max(1.0))
                        * self.editing_panel.cols;
                    let gy = ((p.y - self.canvas_rect.y) / self.canvas_rect.h.max(1.0))
                        * self.editing_panel.rows;
                    self.drag = Some(CanvasDrag::Move {
                        key_idx: idx,
                        offset_cols: gx - k.x,
                        offset_rows: gy - k.y,
                    });
                }
                PanelEditorAction::Redraw
            }
            EditorHit::ActionKind(kind) => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                {
                    k.action = match kind {
                        0 => GridKeyAction::LayoutKey {
                            keycode: KeyCode::A,
                        },
                        1 => GridKeyAction::FixedKey {
                            keycode: KeyCode::DELETE,
                        },
                        2 => GridKeyAction::Shortcut {
                            modifiers: vec![ModifierKind::Ctrl],
                            keycode: KeyCode::C,
                        },
                        3 => GridKeyAction::TextSnippet {
                            text: "Hello!".to_owned(),
                        },
                        _ => GridKeyAction::SwitchPanel {
                            panel_id: PANEL_STANDARD.to_owned(),
                        },
                    };
                    if kind == 2 && k.shift_label.is_empty() {
                        k.shift_label = "Ctrl+C".to_owned();
                    }
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
            EditorHit::KeycodeStep(delta) => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                {
                    match &mut k.action {
                        GridKeyAction::LayoutKey { keycode }
                        | GridKeyAction::FixedKey { keycode } => {
                            let cur = INSPECTOR_KEYCODES
                                .iter()
                                .position(|c| c == keycode)
                                .unwrap_or(0) as isize;
                            let len = INSPECTOR_KEYCODES.len() as isize;
                            let next = ((cur + delta).rem_euclid(len)) as usize;
                            let next_code = INSPECTOR_KEYCODES[next];
                            *keycode = next_code;
                            k.label = next_code.short_name().to_owned();
                            return self.save_current(state, panel_store);
                        }
                        GridKeyAction::Shortcut { modifiers, keycode } => {
                            let cur = INSPECTOR_KEYCODES
                                .iter()
                                .position(|c| c == keycode)
                                .unwrap_or(0) as isize;
                            let len = INSPECTOR_KEYCODES.len() as isize;
                            let next = ((cur + delta).rem_euclid(len)) as usize;
                            let next_code = INSPECTOR_KEYCODES[next];
                            *keycode = next_code;
                            k.shift_label = format_shortcut_hint(modifiers, next_code);
                            return self.save_current(state, panel_store);
                        }
                        _ => {}
                    }
                }
                PanelEditorAction::Redraw
            }
            EditorHit::ShortcutModToggle(m) => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                    && let GridKeyAction::Shortcut { modifiers, keycode } = &mut k.action
                {
                    if let Some(pos) = modifiers.iter().position(|x| *x == m) {
                        modifiers.remove(pos);
                    } else {
                        modifiers.push(m);
                    }
                    k.shift_label = format_shortcut_hint(modifiers, *keycode);
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
            EditorHit::TargetPanelSelect(pid) => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                {
                    k.action = GridKeyAction::SwitchPanel { panel_id: pid };
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
            EditorHit::GeomStep { field, delta } => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                {
                    match field {
                        0 => k.x = PanelDefinition::snap_half(k.x + delta),
                        1 => k.y = PanelDefinition::snap_half(k.y + delta),
                        2 => k.w = PanelDefinition::snap_half(k.w + delta),
                        _ => k.h = PanelDefinition::snap_half(k.h + delta),
                    }
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
            EditorHit::RoleSelect(role) => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                {
                    k.role = role;
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
            EditorHit::ColorOverride(color) => {
                if let Some(idx) = self.selected_key_idx
                    && let Some(k) = self.editing_panel.keys.get_mut(idx)
                {
                    k.color_override = color;
                    return self.save_current(state, panel_store);
                }
                PanelEditorAction::Redraw
            }
        };

        if action == PanelEditorAction::Redraw && prior_commit == PanelEditorAction::PanelsChanged {
            PanelEditorAction::PanelsChanged
        } else {
            action
        }
    }

    /// Handle pointer motion for direct drag-to-move and drag-to-resize on the 0.5u snap grid!
    pub fn pointer_motion(&mut self, p: Point) -> PanelEditorAction {
        let Some(drag) = self.drag else {
            return PanelEditorAction::None;
        };
        let gx =
            ((p.x - self.canvas_rect.x) / self.canvas_rect.w.max(1.0)) * self.editing_panel.cols;
        let gy =
            ((p.y - self.canvas_rect.y) / self.canvas_rect.h.max(1.0)) * self.editing_panel.rows;

        match drag {
            CanvasDrag::Move {
                key_idx,
                offset_cols,
                offset_rows,
            } => {
                if let Some(k) = self.editing_panel.keys.get_mut(key_idx) {
                    let nx = PanelDefinition::snap_half(gx - offset_cols)
                        .clamp(0.0, (self.editing_panel.cols - k.w).max(0.0));
                    let ny = PanelDefinition::snap_half(gy - offset_rows)
                        .clamp(0.0, (self.editing_panel.rows - k.h).max(0.0));
                    if (nx - k.x).abs() > 0.01 || (ny - k.y).abs() > 0.01 {
                        k.x = nx;
                        k.y = ny;
                        return PanelEditorAction::Redraw;
                    }
                }
            }
            CanvasDrag::Resize { key_idx } => {
                if let Some(k) = self.editing_panel.keys.get_mut(key_idx) {
                    let nw = PanelDefinition::snap_half(gx - k.x)
                        .clamp(0.5, (self.editing_panel.cols - k.x).max(0.5));
                    let nh = PanelDefinition::snap_half(gy - k.y)
                        .clamp(0.5, (self.editing_panel.rows - k.y).max(0.5));
                    if (nw - k.w).abs() > 0.01 || (nh - k.h).abs() > 0.01 {
                        k.w = nw;
                        k.h = nh;
                        return PanelEditorAction::Redraw;
                    }
                }
            }
        }
        PanelEditorAction::None
    }

    pub fn pointer_up(
        &mut self,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        if self.drag.take().is_some() {
            return self.save_current(state, panel_store);
        }
        PanelEditorAction::None
    }

    /// Cancel an active canvas drag without saving (used on touch cancel or window close).
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// Feed raw evdev keyboard input into the focused inline field (`PanelName`, `KeyLabel`, `KeyShiftLabel`, `SnippetText`).
    /// Supports `Ctrl+A` (Select All), `Ctrl+C` (Copy), `Ctrl+X` (Cut), and `Ctrl+V` (Paste).
    /// Typing mutates only the live draft; changes are trimmed (for `PanelName`) and persisted on
    /// `Enter`, focus loss, or window close, while `Escape` reverts the draft cleanly.
    pub fn handle_key_input(
        &mut self,
        code: KeyCode,
        shift: bool,
        ctrl: bool,
        clipboard_text: Option<&str>,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        self.handle_key_event(
            KeyInputEvent {
                code,
                shift,
                ctrl,
                text: KeyText::FallbackUs,
                clipboard_text,
            },
            state,
            panel_store,
        )
    }

    /// Feed a keymap-decoded key event into the focused inline field (or Delete on canvas).
    pub fn handle_key_event(
        &mut self,
        event: KeyInputEvent<'_>,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> PanelEditorAction {
        if self.focused_field.is_none() && self.active_edit.is_none() {
            // Allow Delete key on physical keyboard to delete selected key on canvas!
            if event.code == KeyCode::DELETE
                && let Some(idx) = self.selected_key_idx
                && idx < self.editing_panel.keys.len()
            {
                self.editing_panel.keys.remove(idx);
                self.selected_key_idx = if self.editing_panel.keys.is_empty() {
                    None
                } else {
                    Some(idx.min(self.editing_panel.keys.len() - 1))
                };
                return self.save_current(state, panel_store);
            }
            return PanelEditorAction::None;
        }

        let Some(edit) = self.ensure_active_edit() else {
            return PanelEditorAction::None;
        };
        let outcome = edit.text.handle_key_event(event);
        self.sync_edit_focus_fields();

        match outcome {
            TextFieldOutcome::Ignored => PanelEditorAction::None,
            TextFieldOutcome::TextChanged | TextFieldOutcome::CursorOrSelectionChanged => {
                PanelEditorAction::Redraw
            }
            TextFieldOutcome::Copy(txt) => {
                if !txt.is_empty() {
                    self.status_message = Some(format!("Copied \"{txt}\" to clipboard"));
                    PanelEditorAction::CopyText(txt)
                } else {
                    PanelEditorAction::None
                }
            }
            TextFieldOutcome::Cut(txt) => {
                if !txt.is_empty() {
                    self.status_message = Some(format!("Cut \"{txt}\" to clipboard"));
                    PanelEditorAction::CopyText(txt)
                } else {
                    PanelEditorAction::Redraw
                }
            }
            TextFieldOutcome::Commit => self.commit_text_edit(state, panel_store),
            TextFieldOutcome::Cancel => self.cancel_text_edit(),
        }
    }

    fn stored_field_text(&self, field: EditorField) -> Option<&str> {
        match field {
            EditorField::PanelName => Some(self.editing_panel.name.as_str()),
            EditorField::KeyLabel => self
                .selected_key_idx
                .and_then(|i| self.editing_panel.keys.get(i))
                .map(|k| k.label.as_str()),
            EditorField::KeyShiftLabel => self
                .selected_key_idx
                .and_then(|i| self.editing_panel.keys.get(i))
                .map(|k| k.shift_label.as_str()),
            EditorField::SnippetText => self
                .selected_key_idx
                .and_then(|i| self.editing_panel.keys.get(i))
                .and_then(|k| match &k.action {
                    GridKeyAction::TextSnippet { text } => Some(text.as_str()),
                    _ => None,
                }),
        }
    }

    fn stored_field_mut(&mut self, field: EditorField) -> Option<&mut String> {
        match field {
            EditorField::PanelName => Some(&mut self.editing_panel.name),
            EditorField::KeyLabel => self
                .selected_key_idx
                .and_then(|i| self.editing_panel.keys.get_mut(i))
                .map(|k| &mut k.label),
            EditorField::KeyShiftLabel => self
                .selected_key_idx
                .and_then(|i| self.editing_panel.keys.get_mut(i))
                .map(|k| &mut k.shift_label),
            EditorField::SnippetText => self
                .selected_key_idx
                .and_then(|i| self.editing_panel.keys.get_mut(i))
                .and_then(|k| match &mut k.action {
                    GridKeyAction::TextSnippet { text } => Some(text),
                    _ => None,
                }),
        }
    }

    /// Render the complete 3-pane **Panel Editor** window into `pixmap` at HiDPI `scale`.
    pub fn render(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        panel_store: &PanelStore,
        scale: f32,
    ) {
        self.hits.clear();
        let ctx = RenderContext::new(state, self.width, self.height, scale);

        UiRenderer::fill_rounded_rect(
            pixmap,
            Rect::new(0.0, 0.0, ctx.w, ctx.h),
            0.0,
            ctx.pal.colors.window_bg,
            scale,
        );

        self.render_toolbar(renderer, pixmap, panel_store, &ctx);

        let panes = PaneLayout::compute(ctx.w, ctx.h);
        self.render_sidebar(renderer, pixmap, state, panes.left, &ctx);
        self.render_canvas(renderer, pixmap, state, panes.center, &ctx);
        self.render_inspector(renderer, pixmap, state, panes.right, &ctx);

        // Crisp 1.5px window outline
        UiRenderer::stroke_rounded_rect(
            pixmap,
            Rect::new(0.0, 0.0, ctx.w, ctx.h),
            0.0,
            1.5,
            ctx.pal.colors.window_outline.with_alpha(0.55),
            scale,
        );
    }
}

fn format_shortcut_hint(modifiers: &[ModifierKind], keycode: KeyCode) -> String {
    let mut parts: Vec<&str> = modifiers.iter().map(|m| m.label()).collect();
    parts.push(keycode.short_name());
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use wlboard_core::{AppConfig, PresetStore};

    use super::*;

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_editor_fixture(
        name: &str,
    ) -> (TempDirGuard, KeyboardState, PanelStore, PanelEditorView) {
        let dir = std::env::temp_dir().join(format!(
            "wlboard_panel_editor_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let preset_store = PresetStore::with_dir(dir.join("presets"));
        let panel_store = PanelStore::with_dir(dir.join("panels"));
        let state = KeyboardState::new(AppConfig::default(), &preset_store, &panel_store);
        let editor = PanelEditorView::new(&state);
        (TempDirGuard(dir), state, panel_store, editor)
    }

    fn type_ascii(
        editor: &mut PanelEditorView,
        text: &str,
        state: &mut KeyboardState,
        panel_store: &PanelStore,
    ) -> Vec<PanelEditorAction> {
        let mut actions = Vec::new();
        for ch in text.chars() {
            let (code, shift) = match ch {
                ' ' => (KeyCode::SPACE, false),
                'A'..='Z' => (ascii_letter_to_keycode(ch.to_ascii_lowercase()), true),
                'a'..='z' => (ascii_letter_to_keycode(ch), false),
                '0' => (KeyCode::KEY_0, false),
                '1' => (KeyCode::KEY_1, false),
                '2' => (KeyCode::KEY_2, false),
                '3' => (KeyCode::KEY_3, false),
                _ => panic!("unsupported test char {ch:?}"),
            };
            actions.push(editor.handle_key_input(code, shift, false, None, state, panel_store));
        }
        actions
    }

    fn ascii_letter_to_keycode(ch: char) -> KeyCode {
        match ch {
            'a' => KeyCode::A,
            'b' => KeyCode::B,
            'c' => KeyCode::C,
            'd' => KeyCode::D,
            'e' => KeyCode::E,
            'f' => KeyCode::F,
            'g' => KeyCode::G,
            'h' => KeyCode::H,
            'i' => KeyCode::I,
            'j' => KeyCode::J,
            'k' => KeyCode::K,
            'l' => KeyCode::L,
            'm' => KeyCode::M,
            'n' => KeyCode::N,
            'o' => KeyCode::O,
            'p' => KeyCode::P,
            'q' => KeyCode::Q,
            'r' => KeyCode::R,
            's' => KeyCode::S,
            't' => KeyCode::T,
            'u' => KeyCode::U,
            'v' => KeyCode::V,
            'w' => KeyCode::W,
            'x' => KeyCode::X,
            'y' => KeyCode::Y,
            'z' => KeyCode::Z,
            _ => panic!("unsupported letter {ch:?}"),
        }
    }

    #[test]
    fn panel_name_preserves_spaces_while_typing_and_trims_and_saves_on_enter() {
        let (_tmp, mut state, panel_store, mut editor) = make_editor_fixture("enter");
        let panel_id = editor.editing_panel.id.clone();

        assert_eq!(
            editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store),
            PanelEditorAction::Redraw
        );
        assert_eq!(
            editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store),
            PanelEditorAction::Redraw
        );

        let first = type_ascii(&mut editor, "  My ", &mut state, &panel_store);
        assert!(
            first.iter().all(|a| *a == PanelEditorAction::Redraw),
            "typing into panel name must only redraw draft, not save on every keystroke: {first:?}"
        );
        assert_eq!(
            editor.field_text(EditorField::PanelName),
            Some("  My "),
            "trailing space must stay intact in live draft while typing"
        );
        assert!(
            !panel_store.has_override(&panel_id),
            "panel must not be persisted before commit"
        );

        let second = type_ascii(&mut editor, "Panel  ", &mut state, &panel_store);
        assert!(second.iter().all(|a| *a == PanelEditorAction::Redraw));
        assert_eq!(
            editor.field_text(EditorField::PanelName),
            Some("  My Panel  ")
        );
        assert!(!panel_store.has_override(&panel_id));

        let commit =
            editor.handle_key_input(KeyCode::ENTER, false, false, None, &mut state, &panel_store);
        assert_eq!(commit, PanelEditorAction::PanelsChanged);
        assert_eq!(editor.focused_field, None);
        assert!(!editor.has_active_text_edit());
        assert_eq!(editor.editing_panel.name, "My Panel");
        assert!(panel_store.has_override(&panel_id));
        let loaded = panel_store.load_all(state.active_layout());
        assert!(
            loaded
                .iter()
                .any(|p| p.id == panel_id && p.name == "My Panel"),
            "saved panel name must be trimmed to 'My Panel', got: {loaded:?}"
        );
    }

    #[test]
    fn panel_name_commits_and_trims_on_focus_loss_field_switch_and_close() {
        let (_tmp, mut state, panel_store, mut editor) = make_editor_fixture("blur");
        let panel_id = editor.editing_panel.id.clone();

        // 1. Clicking outside active hits (focus loss on empty canvas) commits and trims.
        editor.canvas_rect = Rect::new(200.0, 100.0, 400.0, 300.0);
        editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store);
        type_ascii(&mut editor, "  My Panel 1  ", &mut state, &panel_store);
        assert!(!panel_store.has_override(&panel_id));

        let blur_action = editor.pointer_down(Point::new(250.0, 150.0), &mut state, &panel_store);
        assert_eq!(blur_action, PanelEditorAction::PanelsChanged);
        assert_eq!(editor.focused_field, None);
        assert_eq!(editor.editing_panel.name, "My Panel 1");
        assert!(panel_store.has_override(&panel_id));

        // 2. Switching focus from PanelName to KeyLabel commits PanelName first, then focuses KeyLabel.
        editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store);
        type_ascii(&mut editor, "  My Panel 2  ", &mut state, &panel_store);
        let switch_action = editor.begin_text_edit(EditorField::KeyLabel, &mut state, &panel_store);
        assert_eq!(switch_action, PanelEditorAction::PanelsChanged);
        assert_eq!(editor.editing_panel.name, "My Panel 2");
        assert_eq!(editor.focused_field, Some(EditorField::KeyLabel));

        // 3. Explicit commit on window close commits pending KeyLabel / PanelName draft.
        editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store);
        type_ascii(&mut editor, "My Key", &mut state, &panel_store);
        assert_eq!(editor.field_text(EditorField::KeyLabel), Some("My Key"));
        let close_commit = editor.commit_text_edit(&mut state, &panel_store);
        assert_eq!(close_commit, PanelEditorAction::PanelsChanged);
        assert_eq!(editor.focused_field, None);
        let sel = editor.selected_key_idx.expect("selected key");
        assert_eq!(editor.editing_panel.keys[sel].label, "My Key");
        let loaded = panel_store.load_all(state.active_layout());
        let saved = loaded
            .iter()
            .find(|p| p.id == panel_id)
            .expect("saved panel");
        assert_eq!(saved.name, "My Panel 2");
        assert_eq!(saved.keys[sel].label, "My Key");
    }

    #[test]
    fn panel_editor_escape_reverts_draft_and_empty_panel_name_reverts_cleanly() {
        let (_tmp, mut state, panel_store, mut editor) = make_editor_fixture("escape");
        let panel_id = editor.editing_panel.id.clone();
        let original_name = editor.editing_panel.name.clone();

        // Typing a draft and pressing Escape reverts cleanly without saving.
        editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store);
        type_ascii(&mut editor, "Temp Name", &mut state, &panel_store);
        assert_eq!(editor.field_text(EditorField::PanelName), Some("Temp Name"));

        let esc =
            editor.handle_key_input(KeyCode::ESC, false, false, None, &mut state, &panel_store);
        assert_eq!(esc, PanelEditorAction::Redraw);
        assert_eq!(editor.focused_field, None);
        assert_eq!(editor.editing_panel.name, original_name);
        assert!(!panel_store.has_override(&panel_id));

        // Clearing to whitespace-only and pressing Enter reverts to original name without failing.
        editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store);
        type_ascii(&mut editor, "   ", &mut state, &panel_store);
        let enter =
            editor.handle_key_input(KeyCode::ENTER, false, false, None, &mut state, &panel_store);
        assert_eq!(enter, PanelEditorAction::Redraw);
        assert_eq!(editor.focused_field, None);
        assert_eq!(editor.editing_panel.name, original_name);
        assert!(!panel_store.has_override(&panel_id));
    }

    #[test]
    fn snippet_and_key_text_fields_buffer_drafts_and_preserve_spaces() {
        let (_tmp, mut state, panel_store, mut editor) = make_editor_fixture("snippet");
        let panel_id = editor.editing_panel.id.clone();
        let sel = editor.selected_key_idx.expect("selected key");
        editor.editing_panel.keys[sel].action = GridKeyAction::TextSnippet {
            text: "Hi".to_owned(),
        };

        editor.begin_text_edit(EditorField::SnippetText, &mut state, &panel_store);
        let actions = type_ascii(&mut editor, " there ", &mut state, &panel_store);
        assert!(actions.iter().all(|a| *a == PanelEditorAction::Redraw));
        assert!(!panel_store.has_override(&panel_id));
        assert_eq!(
            editor.field_text(EditorField::SnippetText),
            Some("Hi there ")
        );

        let commit =
            editor.handle_key_input(KeyCode::ENTER, false, false, None, &mut state, &panel_store);
        assert_eq!(commit, PanelEditorAction::PanelsChanged);
        assert_eq!(
            editor.editing_panel.keys[sel].action,
            GridKeyAction::TextSnippet {
                text: "Hi there ".to_owned()
            }
        );
    }

    #[test]
    fn panel_editor_text_fields_decode_non_us_xkb_keymaps_and_us_fallback() {
        let (_tmp, mut state, panel_store, mut editor) = make_editor_fixture("non_us");
        let de_xkb = r#"
xkb_keymap {
xkb_keycodes "evdev" {
    <AD06> = 29; <AD11> = 34; <AB01> = 52; <AD01> = 24;
};
xkb_symbols "pc+de" {
    key <AD01> { symbols[Group1]= [ q, Q, at ] };
    key <AD06> { symbols[Group1]= [ z, Z ] };
    key <AD11> { symbols[Group1]= [ udiaeresis, Udiaeresis ] };
    key <AB01> { symbols[Group1]= [ y, Y ] };
};
};
"#;
        let de = wlboard_platform::ActiveKeymap::from_xkb_keymap(de_xkb);

        editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::A, false, true, None, &mut state, &panel_store);
        for (kc, shift, altgr) in [
            (KeyCode::Y, true, false),          // Z
            (KeyCode::Z, false, false),         // y
            (KeyCode::LEFTBRACE, false, false), // ü
            (KeyCode::Q, false, true),          // @
        ] {
            let ev = KeyInputEvent {
                code: kc,
                shift,
                ctrl: false,
                text: KeyText::from_keymap(Some(&de), kc, shift, false, altgr),
                clipboard_text: None,
            };
            assert_eq!(
                editor.handle_key_event(ev, &mut state, &panel_store),
                PanelEditorAction::Redraw
            );
        }
        assert_eq!(editor.field_text(EditorField::PanelName), Some("Zyü@"));
        assert_eq!(
            editor.commit_text_edit(&mut state, &panel_store),
            PanelEditorAction::PanelsChanged
        );
        assert_eq!(editor.editing_panel.name, "Zyü@");
    }

    #[test]
    fn panel_editor_text_fields_support_cursor_selection_clipboard_and_unicode() {
        let (_tmp, mut state, panel_store, mut editor) = make_editor_fixture("cursor_sel");
        editor.editing_panel.name = "Büro Panel".to_owned();

        editor.begin_text_edit(EditorField::PanelName, &mut state, &panel_store);
        // Shift+Left x 5 selects "Panel", Ctrl+X cuts it, Ctrl+V pastes "€1", Home+Right+Right inserts.
        for _ in 0..5 {
            assert_eq!(
                editor.handle_key_input(KeyCode::LEFT, true, false, None, &mut state, &panel_store),
                PanelEditorAction::Redraw
            );
        }
        assert_eq!(
            editor.handle_key_input(KeyCode::X, false, true, None, &mut state, &panel_store),
            PanelEditorAction::CopyText("Panel".to_owned())
        );
        assert_eq!(editor.field_text(EditorField::PanelName), Some("Büro "));

        assert_eq!(
            editor.handle_key_input(
                KeyCode::V,
                false,
                true,
                Some("€1"),
                &mut state,
                &panel_store
            ),
            PanelEditorAction::Redraw
        );
        assert_eq!(editor.field_text(EditorField::PanelName), Some("Büro €1"));

        // Move to start, step right over 'B' and 'ü' (2-byte UTF-8), delete 'r' forward.
        editor.handle_key_input(KeyCode::HOME, false, false, None, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::RIGHT, false, false, None, &mut state, &panel_store);
        editor.handle_key_input(KeyCode::RIGHT, false, false, None, &mut state, &panel_store);
        editor.handle_key_input(
            KeyCode::DELETE,
            false,
            false,
            None,
            &mut state,
            &panel_store,
        );
        assert_eq!(editor.field_text(EditorField::PanelName), Some("Büo €1"));
        assert_eq!(
            editor.commit_text_edit(&mut state, &panel_store),
            PanelEditorAction::PanelsChanged
        );
        assert_eq!(editor.editing_panel.name, "Büo €1");
    }

    #[test]
    fn panel_editor_render_populates_all_section_hits_and_canvas_bounds() {
        let (_tmp, state, panel_store, mut editor) = make_editor_fixture("render_hits");
        let mut renderer = UiRenderer::new();
        let mut pixmap =
            Pixmap::new(PANEL_EDITOR_DEFAULT_WIDTH, PANEL_EDITOR_DEFAULT_HEIGHT).expect("pixmap");
        editor.render(&mut renderer, &mut pixmap, &state, &panel_store, 1.0);

        assert!(pixmap.data().iter().any(|&b| b != 0));
        assert!(editor.canvas_rect.w > 100.0 && editor.canvas_rect.h > 100.0);
        assert!(
            editor
                .hits
                .iter()
                .any(|(_, h)| matches!(h, EditorHit::AddKey)),
            "toolbar hits missing"
        );
        assert!(
            editor
                .hits
                .iter()
                .any(|(_, h)| matches!(h, EditorHit::PanelNameInput)),
            "sidebar hits missing"
        );
        assert!(
            editor
                .hits
                .iter()
                .any(|(_, h)| matches!(h, EditorHit::CanvasKey(0))),
            "canvas key hits missing"
        );
        assert!(
            editor
                .hits
                .iter()
                .any(|(_, h)| matches!(h, EditorHit::KeyLabelInput)),
            "inspector hits missing"
        );
    }
}
