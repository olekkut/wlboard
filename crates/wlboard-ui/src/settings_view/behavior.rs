//! System / Behavior tab renderer: input & startup toggles, display/KDE lockscreen/SDDM
//! setup diagnostics and controls, and About/Quit card.

use wlboard_core::{AppConfig, Color, IconId, Rect};

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::{TabRenderCtx, ToggleRowSpec};
use super::{ControlHit, SettingsView, ToggleId};

impl SettingsView {
    pub(super) fn render_behavior_tab(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        self.render_input_behavior_card(ctx, x, w, y);
        self.render_lockscreen_and_sddm_card(ctx, x, w, y);
        self.render_about_card(ctx, x, w, *y);
    }

    fn render_input_behavior_card(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // Card 1: Typing Behavior
        let beh_card = Rect::new(x, *y, w, 114.0);
        ctx.draw_card(beh_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
            "Input & Startup Behavior",
            Rect::new(x + 14.0, *y + 8.0, 240.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        self.draw_toggle_row(
            ctx,
            ToggleRowSpec {
                rect: Rect::new(x + 14.0, *y + 32.0, w - 28.0, 36.0),
                id: ToggleId::StickyModifierLock,
                title: "Sticky Modifier Lock (Double-Tap)",
                subtitle: "Double-tap Shift, Ctrl, Alt, or AltGr to lock active until tapped again",
                value: state.config.behavior.sticky_modifier_lock,
            },
        );
        self.draw_toggle_row(
            ctx,
            ToggleRowSpec {
                rect: Rect::new(x + 14.0, *y + 72.0, w - 28.0, 36.0),
                id: ToggleId::StartMinimized,
                title: "Start Minimized to System Tray",
                subtitle: "Launch quietly into the StatusNotifier tray until toggled",
                value: state.config.behavior.start_minimized,
            },
        );
        *y += beh_card.h + 10.0;
    }

    fn render_lockscreen_and_sddm_card(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        x: f32,
        w: f32,
        y: &mut f32,
    ) {
        let state = ctx.state;
        let pal = state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // Card 2: Display, KDE Lockscreen & SDDM Login Screen (1-Click Safe Setup)
        let diag_card = Rect::new(x, *y, w, 224.0);
        ctx.draw_card(diag_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
            ctx.renderer.draw_text(
                ctx.pixmap,
                k,
                Rect::new(x + 14.0, ry, 114.0, 20.0),
                11.0,
                600,
                pal.muted_text,
                TextAlign::Left,
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(ctx.pixmap, enable_r, 7.0, pal.colors.accent, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(
                ctx.pixmap,
                dis_lock_r,
                7.0,
                pal.colors.modifier_bg,
                scale,
            );
            UiRenderer::stroke_rounded_rect(
                ctx.pixmap,
                dis_lock_r,
                7.0,
                1.0,
                ctx.card_border,
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(ctx.pixmap, en_sddm_r, 7.0, pal.colors.accent, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(
                ctx.pixmap,
                dis_sddm_r,
                7.0,
                pal.colors.modifier_bg,
                scale,
            );
            UiRenderer::stroke_rounded_rect(
                ctx.pixmap,
                dis_sddm_r,
                7.0,
                1.0,
                ctx.card_border,
                scale,
            );
            ctx.renderer.draw_text(
                ctx.pixmap,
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
            UiRenderer::fill_rounded_rect(ctx.pixmap, touch_r, 7.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(ctx.pixmap, touch_r, 7.0, 1.0, ctx.card_border, scale);
            ctx.renderer.draw_text(
                ctx.pixmap,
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
    }

    fn render_about_card(&mut self, ctx: &mut TabRenderCtx<'_>, x: f32, w: f32, y: f32) {
        let pal = ctx.state.config.appearance.resolved_palette();
        let scale = ctx.scale;

        // Card 3: About, Config Folder & Quit
        let about_card = Rect::new(x, y, w, 114.0);
        ctx.draw_card(about_card);
        ctx.renderer.draw_text(
            ctx.pixmap,
            "About wlboard",
            Rect::new(x + 14.0, y + 8.0, 200.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
            concat!(
                "wlboard v",
                env!("CARGO_PKG_VERSION"),
                " — Native Wayland & X11 virtual keyboard, 28 languages & Panel Editor in Rust"
            ),
            Rect::new(x + 14.0, y + 32.0, w - 28.0, 20.0),
            11.2,
            500,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
            "Author: Aleksander Kutycki (olekkut)   |   License: GPL-3.0-or-later   |   github.com/olekkut/wlboard",
            Rect::new(x + 14.0, y + 52.0, w - 28.0, 18.0),
            10.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        let open_cfg_r = Rect::new(x + 14.0, y + 76.0, 152.0, 28.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, open_cfg_r, 7.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(ctx.pixmap, open_cfg_r, 7.0, 1.0, ctx.card_border, scale);
        ctx.renderer.draw_icon(
            ctx.pixmap,
            IconId::Folder,
            Rect::new(open_cfg_r.x + 10.0, open_cfg_r.y, 16.0, open_cfg_r.h),
            13.5,
            pal.colors.text_icon,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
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

        let quit_rect = Rect::new(x + w - 134.0, y + 76.0, 120.0, 28.0);
        let danger = Color::rgb(0xDC, 0x26, 0x26);
        UiRenderer::fill_rounded_rect(ctx.pixmap, quit_rect, 7.0, danger, scale);
        ctx.renderer.draw_text(
            ctx.pixmap,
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
}
