//! Appearance tab renderer: Presets, Theme Base & Accents, 7-slot HSV/Hex Palette,
//! and Borders & Window Geometry.

use wlboard_core::{ACCENT_SWATCHES, AppConfig, Color, ColorSlot, IconId, Rect, ThemeBase};

use crate::canvas::{TextAlign, UiRenderer};
use crate::text_field::TextFieldStyle;

use super::widgets::{
    SettingsTextFieldSpec, SliderSpec, TabRenderCtx, draw_toggle_pill, render_hsv_hue_bar,
    render_hsv_sv_square,
};
use super::{ControlHit, FocusedField, SettingsView, SliderId, ToggleId};

impl SettingsView {
    pub(super) fn render_appearance_tab(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        self.render_presets_card(ctx, x, w, y);
        self.render_theme_base_card(ctx, x, w, y);
        self.render_color_palette_card(ctx, x, w, y);
        self.render_geometry_card(ctx, x, w, y);
    }

    fn render_presets_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: &mut f32) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // Card 1: My Presets
        let preset_card = Rect::new(x, *y, w, 92.0);
        ctx.draw_card(preset_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
            "My Presets",
            Rect::new(x + 12.0, *y + 8.0, 140.0, 18.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let open_presets_r = Rect::new(x + w - 114.0, *y + 6.0, 102.0, 21.0);
        UiRenderer::fill_rounded_rect(
            ctx.pixmap,
            open_presets_r,
            5.0,
            pal.colors.modifier_bg,
            scale,
        );
        UiRenderer::stroke_rounded_rect(
            ctx.pixmap,
            open_presets_r,
            5.0,
            1.0,
            ctx.card_border,
            scale,
        );
        ctx.renderer.draw_icon(
            ctx.pixmap,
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
        ctx.renderer.draw_text(
            ctx.pixmap,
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
        if ctx.state.presets.is_empty() {
            ctx.renderer.draw_text(
                ctx.pixmap,
                "No saved presets yet — customize colors below and save your own preset.",
                Rect::new(px, py, w - 24.0, 22.0),
                11.5,
                400,
                pal.muted_text,
                TextAlign::Left,
                scale,
            );
        } else {
            for preset in &ctx.state.presets {
                let pw = (preset.name.len() as f32 * 7.5 + 22.0).clamp(64.0, 150.0);
                if px + pw > x + w - 12.0 {
                    break;
                }
                let pr = Rect::new(px, py, pw, 22.0);
                let active =
                    ctx.state.config.active_preset.as_deref() == Some(preset.name.as_str());
                UiRenderer::fill_rounded_rect(
                    ctx.pixmap,
                    pr,
                    6.0,
                    if active {
                        pal.colors.accent
                    } else {
                        pal.colors.key_bg
                    },
                    scale,
                );
                ctx.renderer.draw_text(
                    ctx.pixmap,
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
            ctx,
            SettingsTextFieldSpec {
                field: FocusedField::PresetName,
                rect: Rect::new(x + 12.0, row_y, input_w, 26.0),
                placeholder: Some("Preset name (e.g. Midnight Cyan)"),
                style: TextFieldStyle {
                    bg: pal.colors.window_bg,
                    border: ctx.card_border,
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
        );

        let copy_name_r = Rect::new(input_rect.x + input_rect.w + 6.0, row_y, copy_w, 26.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, copy_name_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, copy_name_r, 6.0, 1.0, ctx.card_border, scale);
        ctx.renderer.draw_icon(
            ctx.pixmap,
            IconId::Copy,
            copy_name_r,
            13.5,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((copy_name_r, ControlHit::CopyPresetName));

        let save_rect = Rect::new(copy_name_r.x + copy_name_r.w + 7.0, row_y, save_w, 26.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, save_rect, 6.0, pal.colors.accent, scale);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
        UiRenderer::fill_rounded_rect(ctx.pixmap, del_rect, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, del_rect, 6.0, 1.0, ctx.card_border, scale);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
    }

    fn render_theme_base_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: &mut f32) {
        let app = &ctx.state.config.appearance;
        let pal = app.resolved_palette();
        let scale = ctx.scale;
        let active_base = app.base;
        let active_accent = app.colors.accent;

        // Card 2: Theme Base & Quick Accents
        let base_card = Rect::new(x, *y, w, 92.0);
        ctx.draw_card(base_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
            let active = active_base == base;
            UiRenderer::fill_rounded_rect(
                ctx.pixmap,
                br,
                6.0,
                if active {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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

        ctx.renderer.draw_text(
            ctx.pixmap,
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
            UiRenderer::fill_circle(ctx.pixmap, cx, cy, 9.5, sw.color, scale);
            if active_accent == sw.color {
                UiRenderer::stroke_rounded_rect(
                    ctx.pixmap,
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
    }

    fn render_color_palette_card(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        let state = ctx.state;
        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let scale = ctx.scale;

        // Card 3: 7 Custom Color Slots + Inline HSV/Hex Picker
        let color_card = Rect::new(x, *y, w, 174.0);
        ctx.draw_card(color_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx.pixmap,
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
                ctx.pixmap,
                sr,
                6.0,
                if selected { 1.8 } else { 1.0 },
                if selected {
                    pal.colors.accent
                } else {
                    ctx.card_border
                },
                scale,
            );
            let swatch = Rect::new(sr.x + 6.0, sr.y + 5.0, sr.w - 12.0, 12.0);
            UiRenderer::fill_rounded_rect(ctx.pixmap, swatch, 3.0, app.colors.get(slot), scale);
            UiRenderer::stroke_rounded_rect(ctx.pixmap, swatch, 3.0, 0.8, ctx.card_border, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
        render_hsv_sv_square(ctx.pixmap, sv_rect, self.hsv.0, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, sv_rect, 4.0, 1.0, ctx.card_border, scale);
        let sv_hx = sv_rect.x + self.hsv.1 * sv_rect.w;
        let sv_hy = sv_rect.y + (1.0 - self.hsv.2) * sv_rect.h;
        UiRenderer::fill_circle(
            ctx.pixmap,
            sv_hx,
            sv_hy,
            5.5,
            Color::rgb(255, 255, 255),
            scale,
        );
        UiRenderer::fill_circle(
            ctx.pixmap,
            sv_hx,
            sv_hy,
            3.5,
            app.colors.get(self.selected_slot),
            scale,
        );
        self.hits.push((sv_rect, ControlHit::SvSquare(sv_rect)));

        let hue_rect = Rect::new(x + 12.0, *y + 148.0, 240.0, 16.0);
        render_hsv_hue_bar(ctx.pixmap, hue_rect, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, hue_rect, 4.0, 1.0, ctx.card_border, scale);
        let hue_hx = hue_rect.x + (self.hsv.0 / 360.0) * hue_rect.w;
        UiRenderer::fill_circle(
            ctx.pixmap,
            hue_hx,
            hue_rect.y + hue_rect.h * 0.5,
            7.0,
            Color::rgb(255, 255, 255),
            scale,
        );
        UiRenderer::fill_circle(
            ctx.pixmap,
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
        ctx.renderer.draw_text(
            ctx.pixmap,
            &format!("Editing: {}", self.selected_slot.label()),
            Rect::new(info_x, *y + 76.0, info_w, 20.0),
            12.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        let preview_box = Rect::new(info_x, *y + 100.0, 56.0, 28.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, preview_box, 6.0, active_color, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, preview_box, 6.0, 1.2, ctx.card_border, scale);

        let hex_rect = self.draw_text_field(
            ctx,
            SettingsTextFieldSpec {
                field: FocusedField::HexColor,
                rect: Rect::new(info_x + 66.0, *y + 100.0, (info_w - 102.0).min(126.0), 28.0),
                placeholder: None,
                style: TextFieldStyle {
                    bg: pal.colors.window_bg,
                    border: ctx.card_border,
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
        );

        let copy_hex_r = Rect::new(hex_rect.x + hex_rect.w + 6.0, *y + 100.0, 28.0, 28.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, copy_hex_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, copy_hex_r, 6.0, 1.0, ctx.card_border, scale);
        ctx.renderer.draw_icon(
            ctx.pixmap,
            IconId::Copy,
            copy_hex_r,
            13.5,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((copy_hex_r, ControlHit::CopyHex));

        ctx.renderer.draw_text(
            ctx.pixmap,
            "Drag square/hue, click Copy, or Ctrl+C / Ctrl+V.",
            Rect::new(info_x, *y + 136.0, info_w, 26.0),
            10.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        *y += color_card.h + 10.0;
    }

    fn render_geometry_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: &mut f32) {
        let state = ctx.state;
        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let scale = ctx.scale;

        // Card 4: Borders & Window Geometry (font/icon sliders moved to dedicated Sizes & Fonts tab)
        let geom_card = Rect::new(x, *y, w, 152.0);
        ctx.draw_card(geom_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx,
                SliderSpec {
                    rect: Rect::new(sx, sy, col_w, 34.0),
                    id,
                    label,
                    value_str: &value_str,
                    fraction: frac,
                },
            );
        }

        let bot_y = *y + 114.0;
        let key_spacing_label = format!("{} px", app.key_spacing.round() as u32);
        let key_spacing_frac = (app.key_spacing - 1.0) / 7.0;
        let keycap_shadow = app.keycap_shadow;
        self.draw_slider(
            ctx,
            SliderSpec {
                rect: Rect::new(col1_x, bot_y - 4.0, col_w, 34.0),
                id: SliderId::KeySpacing,
                label: "Key Spacing",
                value_str: &key_spacing_label,
                fraction: key_spacing_frac,
            },
        );

        ctx.renderer.draw_text(
            ctx.pixmap,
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
            ctx.pixmap,
            sh_switch,
            keycap_shadow,
            pal.colors.accent,
            pal.colors.modifier_bg,
            scale,
        );
        self.hits
            .push((sh_switch, ControlHit::Toggle(ToggleId::KeycapShadow)));

        let reset_rect = Rect::new(x + w - 122.0, bot_y + 2.0, 110.0, 24.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, reset_rect, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, reset_rect, 6.0, 1.0, ctx.card_border, scale);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
}
