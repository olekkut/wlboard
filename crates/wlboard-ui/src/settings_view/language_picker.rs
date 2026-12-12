//! Paginated searchable language picker overlay rendered inside the Layout tab.

use wlboard_core::{Color, Rect};

use crate::canvas::{TextAlign, UiRenderer};
use crate::text_field::TextFieldStyle;

use super::widgets::{SettingsTextFieldSpec, TabRenderCtx};
use super::{ControlHit, FocusedField, LANG_PICKER_PAGE_SIZE, SettingsView};

impl SettingsView {
    pub(super) fn render_language_picker(&mut self, ctx: &mut TabRenderCtx<'_>, area: Rect) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        ctx.draw_card(area);

        let all_codes = self.filtered_languages(state);
        let total_pages = all_codes.len().div_ceil(LANG_PICKER_PAGE_SIZE).max(1);
        if self.lang_picker_page >= total_pages {
            self.lang_picker_page = total_pages.saturating_sub(1);
        }

        ctx.renderer.draw_text(
            ctx.pixmap,
            &format!("Add or Remove Languages ({} matching)", all_codes.len()),
            Rect::new(area.x + 14.0, area.y + 10.0, area.w - 130.0, 24.0),
            13.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let done_btn = Rect::new(area.x + area.w - 94.0, area.y + 10.0, 80.0, 26.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, done_btn, 6.0, pal.colors.accent, scale);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
            ctx,
            SettingsTextFieldSpec {
                field: FocusedField::LanguageSearch,
                rect: Rect::new(area.x + 14.0, area.y + 44.0, area.w - 28.0, 30.0),
                placeholder: Some(
                    "Filter languages (e.g. German, French, Spanish, Greek, Hebrew)...",
                ),
                style: TextFieldStyle {
                    bg: pal.colors.window_bg,
                    border: ctx.card_border,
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
        );

        self.render_language_picker_grid(ctx, area, &all_codes);
        self.render_language_picker_footer(ctx, area, total_pages);
    }

    fn render_language_picker_grid(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        area: Rect,
        all_codes: &[String],
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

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

            UiRenderer::fill_rounded_rect(ctx.pixmap, item_r, 8.0, pal.colors.key_bg, scale);
            UiRenderer::stroke_rounded_rect(
                ctx.pixmap,
                item_r,
                8.0,
                if added { 1.5 } else { 1.0 },
                if added {
                    pal.colors.accent
                } else {
                    ctx.card_border
                },
                scale,
            );

            // Language code badge
            let badge_r = Rect::new(rx + 8.0, ry + 11.0, 38.0, 32.0);
            UiRenderer::fill_rounded_rect(
                ctx.pixmap,
                badge_r,
                6.0,
                if added {
                    pal.colors.accent
                } else {
                    pal.colors.modifier_bg
                },
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            ctx.renderer.draw_text(
                ctx.pixmap,
                &def.display_name,
                Rect::new(text_x, ry + 9.0, text_w, 19.0),
                11.5,
                600,
                pal.colors.text_icon,
                TextAlign::Left,
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
                ctx.pixmap,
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
                    ctx.pixmap,
                    act_r,
                    6.0,
                    1.0,
                    Color::rgb(0xEF, 0x44, 0x44),
                    scale,
                );
            }
            ctx.renderer.draw_text(
                ctx.pixmap,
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
    }

    fn render_language_picker_footer(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        area: Rect,
        total_pages: usize,
    ) {
        let pal = ctx.state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // Pagination footer
        let foot_y = area.y + area.h - 38.0;
        let prev_r = Rect::new(area.x + 14.0, foot_y, 84.0, 26.0);
        let next_r = Rect::new(area.x + area.w - 98.0, foot_y, 84.0, 26.0);
        if self.lang_picker_page > 0 {
            UiRenderer::fill_rounded_rect(ctx.pixmap, prev_r, 6.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(ctx.pixmap, prev_r, 6.0, 1.0, ctx.card_border, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
        ctx.renderer.draw_text(
            ctx.pixmap,
            &format!("Page {} of {}", self.lang_picker_page + 1, total_pages),
            Rect::new(area.x + 110.0, foot_y, area.w - 220.0, 26.0),
            11.0,
            600,
            pal.muted_text,
            TextAlign::Center,
            scale,
        );
        if self.lang_picker_page + 1 < total_pages {
            UiRenderer::fill_rounded_rect(ctx.pixmap, next_r, 6.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(ctx.pixmap, next_r, 6.0, 1.0, ctx.card_border, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
}
