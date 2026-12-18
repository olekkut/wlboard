//! Layout & Panels tab renderer: active panel switcher, keycap label style,
//! keyboard language list, and toolbar/KDE integration toggles.

use wlboard_core::{AppConfig, Color, IconId, KeycapStyle, Rect};

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::{TabRenderCtx, ToggleRowSpec};
use super::{ControlHit, SettingsView, ToggleId};

impl SettingsView {
    pub(super) fn render_layout_tab(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        self.render_panels_and_keycap_card(ctx, x, w, y);
        self.render_languages_card(ctx, x, w, y);
        self.render_toolbars_and_kde_card(ctx, x, w, y);
    }

    fn render_panels_and_keycap_card(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // --- Card 1: Panels & Keycap Label Style ---
        let panel_card = Rect::new(x, *y, w, 118.0);
        ctx.draw_card(panel_card);

        ctx.renderer.draw_text(
            ctx.pixmap,
            "Active Panel & Visual Layout Editor",
            Rect::new(x + 14.0, *y + 8.0, 280.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let editor_btn = Rect::new(x + w - 198.0, *y + 6.0, 184.0, 26.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, editor_btn, 7.0, pal.colors.accent, scale);
        ctx.renderer.draw_icon(
            ctx.pixmap,
            IconId::Panels,
            Rect::new(editor_btn.x + 10.0, editor_btn.y, 18.0, 26.0),
            13.5,
            pal.accent_text,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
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
        UiRenderer::fill_rounded_rect(
            ctx.pixmap,
            panels_dir_btn,
            7.0,
            pal.colors.modifier_bg,
            scale,
        );
        UiRenderer::stroke_rounded_rect(
            ctx.pixmap,
            panels_dir_btn,
            7.0,
            1.0,
            ctx.card_border,
            scale,
        );
        ctx.renderer.draw_icon(
            ctx.pixmap,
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
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx.pixmap,
                r,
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
    }

    fn render_languages_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: &mut f32) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // --- Card 2: Keyboard Languages (Add / Delete / Reorder any of 28+ built-in languages) ---
        let lang_card = Rect::new(x, *y, w, 146.0);
        ctx.draw_card(lang_card);

        let vis_list = state.config.layout.visible_languages.clone();
        let total_avail = state.registry.available().len();
        ctx.renderer.draw_text(
            ctx.pixmap,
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
        UiRenderer::fill_rounded_rect(ctx.pixmap, add_lang_btn, 7.0, pal.colors.accent, scale);
        ctx.renderer.draw_icon(
            ctx.pixmap,
            IconId::Plus,
            Rect::new(add_lang_btn.x + 8.0, add_lang_btn.y, 16.0, 26.0),
            13.0,
            pal.accent_text,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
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

        let grid_y = *y + 40.0;
        let inner_w = w - 28.0;

        if vis_list.len() <= 6 {
            self.render_languages_single_row(ctx, &vis_list, x, grid_y, inner_w);
        } else {
            self.render_languages_compact_grid(ctx, &vis_list, x, grid_y, inner_w);
        }

        *y += lang_card.h + 8.0;
    }

    fn render_languages_single_row(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        vis_list: &[String],
        x: f32,
        grid_y: f32,
        inner_w: f32,
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;
        let can_delete = vis_list.len() > 1;

        // Single generous row: click tile to activate; bottom strip has < | Trash | >
        let cols = vis_list.len().clamp(1, 6);
        let gap = 8.0;
        let tile_w = ((inner_w - gap * (cols.saturating_sub(1) as f32)) / cols as f32).min(138.0);
        for (pos, code) in vis_list.iter().enumerate() {
            let def = state.registry.get(code);
            let tx = x + 14.0 + pos as f32 * (tile_w + gap);
            let is_active = state.config.layout.active == def.code;

            let top_r = Rect::new(tx, grid_y, tile_w, 54.0);
            UiRenderer::fill_rounded_rect(
                ctx.pixmap,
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
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(ctx.pixmap, bar_r, 6.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(ctx.pixmap, bar_r, 6.0, 1.0, ctx.card_border, scale);

            let btn_w = tile_w / 3.0;
            let left_r = Rect::new(tx, bar_r.y, btn_w, bar_r.h);
            let del_r = Rect::new(tx + btn_w, bar_r.y, btn_w, bar_r.h);
            let right_r = Rect::new(tx + btn_w * 2.0, bar_r.y, btn_w, bar_r.h);

            if pos > 0 {
                ctx.renderer.draw_icon(
                    ctx.pixmap,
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
                ctx.renderer.draw_icon(
                    ctx.pixmap,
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
                ctx.renderer.draw_icon(
                    ctx.pixmap,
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
    }

    fn render_languages_compact_grid(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        vis_list: &[String],
        x: f32,
        grid_y: f32,
        inner_w: f32,
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;
        let can_delete = vis_list.len() > 1;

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
                ctx.pixmap,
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
            ctx.renderer.draw_text(
                ctx.pixmap,
                &def.short_label,
                Rect::new(tx + 8.0, ty + 4.0, main_r.w - 8.0, 17.0),
                11.5,
                700,
                fg,
                TextAlign::Left,
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
                ctx.renderer
                    .draw_icon(ctx.pixmap, IconId::ArrowLeft, left_r, 10.0, fg, scale);
                self.hits
                    .push((left_r, ControlHit::MoveVisibleLang(def.code.clone(), -1)));
            }
            if pos + 1 < vis_list.len() {
                ctx.renderer
                    .draw_icon(ctx.pixmap, IconId::ArrowRight, right_r, 10.0, fg, scale);
                self.hits
                    .push((right_r, ControlHit::MoveVisibleLang(def.code.clone(), 1)));
            }
            if can_delete {
                ctx.renderer.draw_icon(
                    ctx.pixmap,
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

    fn render_toolbars_and_kde_card(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // --- Card 3: Toolbars & KDE Integration ---
        let tb_card = Rect::new(x, *y, w, 232.0);
        ctx.draw_card(tb_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx,
                ToggleRowSpec {
                    rect: Rect::new(x + 14.0, ry, w - 28.0, 31.0),
                    id,
                    title,
                    subtitle,
                    value,
                },
            );
        }

        *y += tb_card.h + 8.0;
    }
}
