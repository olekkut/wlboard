//! Right pane rendering for the Panel Editor: Key Inspector with label inputs,
//! action-type switcher & context editor, 0.5u geometry steppers, role pills, and color swatches.

use tiny_skia::Pixmap;
use wlboard_core::{
    ACCENT_SWATCHES, GridKeyAction, GridKeySpec, KeyRole, KeyboardState, ModifierKind, Rect,
};

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::{EditorTextFieldSpec, RenderContext, StepperSpec};
use super::{EditorField, EditorHit, PanelEditorView};

impl PanelEditorView {
    pub(super) fn render_inspector(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        right_rect: Rect,
        ctx: &RenderContext,
    ) {
        let pal = &ctx.pal;
        let scale = ctx.scale;

        UiRenderer::fill_rounded_rect(pixmap, right_rect, 10.0, ctx.card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, right_rect, 10.0, 1.0, ctx.border, scale);

        renderer.draw_text(
            pixmap,
            "Key Inspector",
            Rect::new(
                right_rect.x + 12.0,
                right_rect.y + 10.0,
                right_rect.w - 24.0,
                20.0,
            ),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let Some(sel_idx) = self.selected_key_idx else {
            renderer.draw_text(
                pixmap,
                "Select any key on the grid canvas to edit its label, size, action, or color.",
                Rect::new(
                    right_rect.x + 12.0,
                    right_rect.y + 42.0,
                    right_rect.w - 24.0,
                    60.0,
                ),
                11.0,
                400,
                pal.muted_text,
                TextAlign::Left,
                scale,
            );
            return;
        };
        let Some(k) = self.editing_panel.keys.get(sel_idx).cloned() else {
            return;
        };

        let ix = right_rect.x + 12.0;
        let iw = right_rect.w - 24.0;
        let mut iy = right_rect.y + 38.0;

        // Label & Sub-label inputs
        let label_placeholder = if k.role == KeyRole::Space {
            Some("Auto (active layout)")
        } else {
            None
        };
        self.draw_text_field(
            renderer,
            pixmap,
            ctx,
            EditorTextFieldSpec {
                field: EditorField::KeyLabel,
                x: ix,
                y: iy,
                w: iw,
                label: "Label",
                fallback: &k.label,
                placeholder: label_placeholder,
                hit: EditorHit::KeyLabelInput,
            },
        );
        iy += 46.0;

        self.draw_text_field(
            renderer,
            pixmap,
            ctx,
            EditorTextFieldSpec {
                field: EditorField::KeyShiftLabel,
                x: ix,
                y: iy,
                w: iw,
                label: "Sub / Shift Label",
                fallback: &k.shift_label,
                placeholder: None,
                hit: EditorHit::KeyShiftInput,
            },
        );
        iy += 48.0;

        iy =
            self.render_action_editor(renderer, pixmap, state, &k, Rect::new(ix, iy, iw, 0.0), ctx);
        iy = self.render_geometry_steppers(renderer, pixmap, &k, Rect::new(ix, iy, iw, 0.0), ctx);
        self.render_role_and_color_section(renderer, pixmap, &k, Rect::new(ix, iy, iw, 0.0), ctx);
    }

    fn render_action_editor(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        k: &GridKeySpec,
        origin: Rect,
        ctx: &RenderContext,
    ) -> f32 {
        let pal = &ctx.pal;
        let scale = ctx.scale;
        let ix = origin.x;
        let iw = origin.w;
        let mut iy = origin.y;

        // Action Type pills
        renderer.draw_text(
            pixmap,
            "Action Type",
            Rect::new(ix, iy, iw, 16.0),
            10.5,
            600,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );
        iy += 18.0;

        let kinds = [
            (0u8, "Layout"),
            (1u8, "Fixed"),
            (2u8, "Combo"),
            (3u8, "Text"),
            (4u8, "Panel"),
        ];
        let active_kind: u8 = match k.action {
            GridKeyAction::LayoutKey { .. } => 0,
            GridKeyAction::FixedKey { .. } => 1,
            GridKeyAction::Shortcut { .. } => 2,
            GridKeyAction::TextSnippet { .. } => 3,
            GridKeyAction::SwitchPanel { .. } | GridKeyAction::ToggleCompactPage => 4,
        };
        let kw_pill = (iw - 12.0) / 5.0;
        for (i, (kid, lbl)) in kinds.iter().enumerate() {
            let kr = Rect::new(ix + i as f32 * (kw_pill + 3.0), iy, kw_pill, 24.0);
            let act = active_kind == *kid;
            UiRenderer::fill_rounded_rect(
                pixmap,
                kr,
                5.0,
                if act {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                lbl,
                kr,
                9.5,
                if act { 700 } else { 500 },
                if act {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );
            self.hits.push((kr, EditorHit::ActionKind(*kid)));
        }
        iy += 32.0;

        // Context-specific action editor
        match &k.action {
            GridKeyAction::LayoutKey { keycode } | GridKeyAction::FixedKey { keycode } => {
                self.draw_stepper(
                    renderer,
                    pixmap,
                    ctx,
                    StepperSpec {
                        rect: Rect::new(ix, iy, iw, 26.0),
                        label: "Key",
                        value: keycode.short_name(),
                        dec_hit: EditorHit::KeycodeStep(-1),
                        inc_hit: EditorHit::KeycodeStep(1),
                    },
                );
                iy += 36.0;
            }
            GridKeyAction::Shortcut { modifiers, keycode } => {
                let mods = [
                    ModifierKind::Ctrl,
                    ModifierKind::Shift,
                    ModifierKind::Alt,
                    ModifierKind::Super,
                ];
                let mw = (iw - 9.0) / 4.0;
                for (i, m) in mods.iter().enumerate() {
                    let mr = Rect::new(ix + i as f32 * (mw + 3.0), iy, mw, 24.0);
                    let on = modifiers.contains(m);
                    UiRenderer::fill_rounded_rect(
                        pixmap,
                        mr,
                        5.0,
                        if on {
                            pal.colors.accent
                        } else {
                            pal.colors.key_bg
                        },
                        scale,
                    );
                    renderer.draw_text(
                        pixmap,
                        m.label(),
                        mr,
                        10.0,
                        if on { 700 } else { 500 },
                        if on {
                            pal.accent_text
                        } else {
                            pal.colors.text_icon
                        },
                        TextAlign::Center,
                        scale,
                    );
                    self.hits.push((mr, EditorHit::ShortcutModToggle(*m)));
                }
                iy += 30.0;
                self.draw_stepper(
                    renderer,
                    pixmap,
                    ctx,
                    StepperSpec {
                        rect: Rect::new(ix, iy, iw, 24.0),
                        label: "Key",
                        value: keycode.short_name(),
                        dec_hit: EditorHit::KeycodeStep(-1),
                        inc_hit: EditorHit::KeycodeStep(1),
                    },
                );
                iy += 32.0;
            }
            GridKeyAction::TextSnippet { text } => {
                self.draw_text_field(
                    renderer,
                    pixmap,
                    ctx,
                    EditorTextFieldSpec {
                        field: EditorField::SnippetText,
                        x: ix,
                        y: iy,
                        w: iw,
                        label: "Text to Type",
                        fallback: text,
                        placeholder: None,
                        hit: EditorHit::SnippetInput,
                    },
                );
                iy += 48.0;
            }
            GridKeyAction::SwitchPanel { panel_id } => {
                renderer.draw_text(
                    pixmap,
                    "Target Panel",
                    Rect::new(ix, iy, iw, 16.0),
                    10.5,
                    600,
                    pal.muted_text,
                    TextAlign::Left,
                    scale,
                );
                iy += 18.0;
                let mut tx = ix;
                for p in state.panels.iter().take(4) {
                    let pw = (iw - 6.0) * 0.5;
                    let pr = Rect::new(tx, iy, pw, 22.0);
                    let on = panel_id == &p.id;
                    UiRenderer::fill_rounded_rect(
                        pixmap,
                        pr,
                        5.0,
                        if on {
                            pal.colors.accent
                        } else {
                            pal.colors.key_bg
                        },
                        scale,
                    );
                    renderer.draw_text(
                        pixmap,
                        &p.name,
                        pr.inset(2.0),
                        9.5,
                        if on { 700 } else { 500 },
                        if on {
                            pal.accent_text
                        } else {
                            pal.colors.text_icon
                        },
                        TextAlign::Center,
                        scale,
                    );
                    self.hits
                        .push((pr, EditorHit::TargetPanelSelect(p.id.clone())));
                    if (tx - ix).abs() < 1.0 {
                        tx = ix + pw + 6.0;
                    } else {
                        tx = ix;
                        iy += 26.0;
                    }
                }
                if (tx - ix).abs() > 1.0 {
                    iy += 26.0;
                }
                iy += 4.0;
            }
            GridKeyAction::ToggleCompactPage => {
                renderer.draw_text(
                    pixmap,
                    "Toggles Compact TV ABC / 123",
                    Rect::new(ix, iy, iw, 22.0),
                    10.5,
                    400,
                    pal.muted_text,
                    TextAlign::Left,
                    scale,
                );
                iy += 30.0;
            }
        }

        iy
    }

    fn render_geometry_steppers(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        k: &GridKeySpec,
        origin: Rect,
        ctx: &RenderContext,
    ) -> f32 {
        let ix = origin.x;
        let iw = origin.w;
        let mut iy = origin.y;

        renderer.draw_text(
            pixmap,
            "Grid Position & Size (0.5u)",
            Rect::new(ix, iy, iw, 16.0),
            10.5,
            600,
            ctx.pal.muted_text,
            TextAlign::Left,
            ctx.scale,
        );
        iy += 20.0;

        let half_w = (iw - 8.0) * 0.5;
        let x_val = format!("{:.1}", k.x);
        self.draw_stepper(
            renderer,
            pixmap,
            ctx,
            StepperSpec {
                rect: Rect::new(ix, iy, half_w, 24.0),
                label: "X",
                value: &x_val,
                dec_hit: EditorHit::GeomStep {
                    field: 0,
                    delta: -0.5,
                },
                inc_hit: EditorHit::GeomStep {
                    field: 0,
                    delta: 0.5,
                },
            },
        );
        let y_val = format!("{:.1}", k.y);
        self.draw_stepper(
            renderer,
            pixmap,
            ctx,
            StepperSpec {
                rect: Rect::new(ix + half_w + 8.0, iy, half_w, 24.0),
                label: "Y",
                value: &y_val,
                dec_hit: EditorHit::GeomStep {
                    field: 1,
                    delta: -0.5,
                },
                inc_hit: EditorHit::GeomStep {
                    field: 1,
                    delta: 0.5,
                },
            },
        );
        iy += 28.0;

        let w_val = format!("{:.1}", k.w);
        self.draw_stepper(
            renderer,
            pixmap,
            ctx,
            StepperSpec {
                rect: Rect::new(ix, iy, half_w, 24.0),
                label: "W",
                value: &w_val,
                dec_hit: EditorHit::GeomStep {
                    field: 2,
                    delta: -0.5,
                },
                inc_hit: EditorHit::GeomStep {
                    field: 2,
                    delta: 0.5,
                },
            },
        );
        let h_val = format!("{:.1}", k.h);
        self.draw_stepper(
            renderer,
            pixmap,
            ctx,
            StepperSpec {
                rect: Rect::new(ix + half_w + 8.0, iy, half_w, 24.0),
                label: "H",
                value: &h_val,
                dec_hit: EditorHit::GeomStep {
                    field: 3,
                    delta: -0.5,
                },
                inc_hit: EditorHit::GeomStep {
                    field: 3,
                    delta: 0.5,
                },
            },
        );
        iy + 34.0
    }

    fn render_role_and_color_section(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        k: &GridKeySpec,
        origin: Rect,
        ctx: &RenderContext,
    ) {
        let pal = &ctx.pal;
        let scale = ctx.scale;
        let ix = origin.x;
        let iw = origin.w;
        let mut iy = origin.y;

        // Key Role selector
        renderer.draw_text(
            pixmap,
            "Key Style Role",
            Rect::new(ix, iy, iw, 16.0),
            10.5,
            600,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );
        iy += 18.0;
        let roles = [
            (KeyRole::Character, "Key"),
            (KeyRole::Action, "Action"),
            (KeyRole::Modifier(ModifierKind::Shift), "Mod"),
            (KeyRole::Media, "Media"),
        ];
        let rw_p = (iw - 9.0) / 4.0;
        for (i, (r_val, lbl)) in roles.iter().enumerate() {
            let rr = Rect::new(ix + i as f32 * (rw_p + 3.0), iy, rw_p, 24.0);
            let on = std::mem::discriminant(&k.role) == std::mem::discriminant(r_val);
            UiRenderer::fill_rounded_rect(
                pixmap,
                rr,
                5.0,
                if on {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                lbl,
                rr,
                10.0,
                if on { 700 } else { 500 },
                if on {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Center,
                scale,
            );
            self.hits.push((rr, EditorHit::RoleSelect(*r_val)));
        }
        iy += 32.0;

        // Key Color Override swatches
        renderer.draw_text(
            pixmap,
            "Key Color Tint",
            Rect::new(ix, iy, iw, 16.0),
            10.5,
            600,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );
        iy += 20.0;
        let auto_r = Rect::new(ix, iy, 40.0, 22.0);
        let auto_on = k.color_override.is_none();
        UiRenderer::fill_rounded_rect(
            pixmap,
            auto_r,
            5.0,
            if auto_on {
                pal.colors.accent
            } else {
                pal.colors.key_bg
            },
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Auto",
            auto_r,
            9.5,
            600,
            if auto_on {
                pal.accent_text
            } else {
                pal.colors.text_icon
            },
            TextAlign::Center,
            scale,
        );
        self.hits.push((auto_r, EditorHit::ColorOverride(None)));

        let swatch_area = (iw - 46.0).max(112.0);
        let swatch_step = (swatch_area / 7.0).min(26.0);
        let swatch_radius = if swatch_step < 23.0 { 7.5 } else { 8.5 };
        for (i, sw) in ACCENT_SWATCHES.iter().take(7).enumerate() {
            let sx = ix + 48.0 + swatch_radius + i as f32 * swatch_step;
            let sy = iy + 11.0;
            UiRenderer::fill_circle(pixmap, sx, sy, swatch_radius, sw.color, scale);
            if k.color_override == Some(sw.color) {
                let ring = swatch_radius + 2.0;
                UiRenderer::stroke_rounded_rect(
                    pixmap,
                    Rect::new(sx - ring, sy - ring, ring * 2.0, ring * 2.0),
                    ring,
                    1.8,
                    pal.colors.text_icon,
                    scale,
                );
            }
            self.hits.push((
                Rect::new(sx - 10.0, sy - 10.0, 20.0, 20.0),
                EditorHit::ColorOverride(Some(sw.color)),
            ));
        }
    }
}
