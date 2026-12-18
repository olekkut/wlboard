//! Built-in themed Wayland `xdg_toplevel` **Customize wlboard** Settings & Presets window
//! rendered with the exact same `tiny-skia` + `cosmic-text` + `resvg` engine.

mod appearance;
mod behavior;
mod events;
mod language_picker;
mod layout_tab;
mod sizes;
mod widgets;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use tiny_skia::Pixmap;
use wlboard_core::{
    AppearanceSettings, Color, ColorSlot, IconId, KeyboardState, KeycapStyle, Rect, ThemeBase,
};
use wlboard_platform::{KdeLockscreenStatus, detect_kde_lockscreen_status};

use crate::canvas::{TextAlign, UiRenderer};
pub use crate::text_field::{KeyInputEvent, KeyText};
use crate::text_field::{TextField, TextFieldConfig};

use self::widgets::TabRenderCtx;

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
        let mut ctx = TabRenderCtx {
            renderer,
            pixmap,
            state,
            card_bg,
            card_border,
            scale,
        };
        self.render_header(&mut ctx, w, header_h);

        let content_x = 16.0;
        let content_w = (w - 32.0).max(200.0);
        let mut y = header_h + 10.0;

        if self.lang_picker_open && self.tab == SettingsTab::Layout {
            self.render_language_picker(
                &mut ctx,
                Rect::new(content_x, y, content_w, (h - y - 28.0).max(320.0)),
            );
        } else {
            match self.tab {
                SettingsTab::Appearance => {
                    self.render_appearance_tab(&mut ctx, content_x, content_w, &mut y);
                }
                SettingsTab::Sizes => {
                    self.render_sizes_tab(&mut ctx, content_x, content_w, &mut y);
                }
                SettingsTab::Layout => {
                    self.render_layout_tab(&mut ctx, content_x, content_w, &mut y);
                }
                SettingsTab::Behavior => {
                    self.render_behavior_tab(&mut ctx, content_x, content_w, &mut y);
                }
            }
        }

        self.render_status_bar(&mut ctx, content_x, content_w, h);

        UiRenderer::stroke_rounded_rect(
            ctx.pixmap,
            Rect::new(0.0, 0.0, w, h),
            0.0,
            1.5,
            pal.colors.window_outline.with_alpha(0.55),
            ctx.scale,
        );
    }

    fn render_header(&mut self, ctx: &mut TabRenderCtx<'_>, w: f32, header_h: f32) {
        let pal = ctx.state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        UiRenderer::fill_rounded_rect(
            ctx.pixmap,
            Rect::new(0.0, 0.0, w, header_h),
            0.0,
            pal.toolbar_bg,
            scale,
        );
        UiRenderer::draw_hline(ctx.pixmap, 0.0, w, header_h, 1.0, ctx.card_border, scale);

        ctx.renderer.draw_icon(
            ctx.pixmap,
            IconId::Settings,
            Rect::new(14.0, 13.0, 24.0, 24.0),
            19.0,
            pal.colors.accent,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
            "Customize wlboard",
            Rect::new(44.0, 0.0, 178.0, header_h),
            16.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let close_rect = Rect::new(w - 40.0, 11.0, 28.0, 28.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, close_rect, 7.0, pal.colors.modifier_bg, scale);
        ctx.renderer.draw_icon(
            ctx.pixmap,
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
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(ctx.pixmap, r, 7.0, bg, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
    }

    fn render_status_bar(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        content_x: f32,
        content_w: f32,
        h: f32,
    ) {
        let Some(ref msg) = self.status_message else {
            return;
        };
        let pal = ctx.state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        let folder_btn_w = if self.status_folder.is_some() {
            104.0
        } else {
            0.0
        };
        ctx.renderer.draw_text(
            ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(ctx.pixmap, open_r, 5.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(ctx.pixmap, open_r, 5.0, 1.0, ctx.card_border, scale);
            ctx.renderer.draw_icon(
                ctx.pixmap,
                IconId::Folder,
                Rect::new(open_r.x + 6.0, open_r.y, 14.0, open_r.h),
                11.5,
                pal.colors.text_icon,
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
}
