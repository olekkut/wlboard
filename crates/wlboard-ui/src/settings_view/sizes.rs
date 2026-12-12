//! Sizes & Fonts tab renderer: independent font/label scales, font weight, icon scales,
//! and global master typography scale.

use wlboard_core::Rect;

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::{SliderSpec, TabRenderCtx};
use super::{ControlHit, SettingsView, SliderId};

impl SettingsView {
    pub(super) fn render_sizes_tab(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        self.render_font_sizes_card(ctx, x, w, y);
        self.render_icon_sizes_card(ctx, x, w, y);
        self.render_master_scale_card(ctx, x, w, *y);
    }

    fn render_font_sizes_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: &mut f32) {
        let state = ctx.state;
        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let scale = ctx.scale;
        let inner_w = w - 28.0;

        // Card 1: Independent Font & Label Sizes
        let font_card = Rect::new(x, *y, w, 214.0);
        ctx.draw_card(font_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx,
                SliderSpec {
                    rect: Rect::new(x + 14.0, sy, inner_w, 36.0),
                    id,
                    label,
                    value_str: &value_str,
                    fraction: frac,
                },
            );
        }

        let wt_y = *y + 172.0;
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx.pixmap,
                wr,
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
    }

    fn render_icon_sizes_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: &mut f32) {
        let state = ctx.state;
        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let scale = ctx.scale;
        let inner_w = w - 28.0;

        // Card 2: Independent Icon Sizes
        let icon_card = Rect::new(x, *y, w, 150.0);
        ctx.draw_card(icon_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
                ctx,
                SliderSpec {
                    rect: Rect::new(x + 14.0, sy, inner_w, 36.0),
                    id,
                    label,
                    value_str: &value_str,
                    fraction: frac,
                },
            );
        }
        ctx.renderer.draw_text(
            ctx.pixmap,
            "Each category scales independently and clamps cleanly inside its keycap bounds.",
            Rect::new(x + 14.0, *y + 122.0, inner_w, 18.0),
            10.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        *y += icon_card.h + 12.0;
    }

    fn render_master_scale_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: f32) {
        let state = ctx.state;
        let app = &state.config.appearance;
        let pal = app.resolved_palette();
        let scale = ctx.scale;
        let inner_w = w - 28.0;

        // Card 3: Global Master Scale & Reset
        let master_card = Rect::new(x, y, w, 108.0);
        ctx.draw_card(master_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
            "Master Typography Scale",
            Rect::new(x + 14.0, y + 8.0, 260.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        let value_str = format!("{}%", (app.font_scale * 100.0).round() as u32);
        self.draw_slider(
            ctx,
            SliderSpec {
                rect: Rect::new(x + 14.0, y + 34.0, inner_w, 36.0),
                id: SliderId::FontScale,
                label: "Overall Text Multiplier",
                value_str: &value_str,
                fraction: (app.font_scale - 0.75) / 0.85,
            },
        );
        let reset_sz_r = Rect::new(x + w - 184.0, y + 72.0, 170.0, 26.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, reset_sz_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, reset_sz_r, 6.0, 1.0, ctx.card_border, scale);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
}
