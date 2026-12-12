//! Shared rendering context, 3-pane layout calculation, and compact widget helpers
//! (labeled text fields and numeric steppers) for the Panel Editor submodules.

use tiny_skia::Pixmap;
use wlboard_core::{Color, KeyboardState, Rect, ResolvedPalette};

use crate::canvas::{TextAlign, UiRenderer};
use crate::text_field::{
    TextFieldLabel, TextFieldRender, TextFieldStyle, render_labeled_text_field,
};

use super::{EditorField, EditorHit, PanelEditorView};

pub(super) const HEADER_HEIGHT: f32 = 52.0;

/// Theme colors and logical viewport geometry shared across a single Panel Editor frame.
pub(super) struct RenderContext {
    pub(super) pal: ResolvedPalette,
    pub(super) card_bg: Color,
    pub(super) border: Color,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) scale: f32,
}

impl RenderContext {
    pub(super) fn new(state: &KeyboardState, w: f32, h: f32, scale: f32) -> Self {
        let pal = state.config.appearance.resolved_palette();
        let card_bg = if pal.is_light {
            pal.colors.window_bg.adjust_brightness(0.35)
        } else {
            pal.colors.window_bg.adjust_brightness(0.05)
        };
        let border = pal.colors.key_border.with_alpha(0.65);
        Self {
            pal,
            card_bg,
            border,
            w,
            h,
            scale,
        }
    }
}

/// Responsive 3-pane bounds beneath the top toolbar.
#[derive(Debug, Clone, Copy)]
pub(super) struct PaneLayout {
    pub(super) left: Rect,
    pub(super) center: Rect,
    pub(super) right: Rect,
}

impl PaneLayout {
    pub(super) fn compute(w: f32, h: f32) -> Self {
        let body_y = HEADER_HEIGHT + 10.0;
        let body_h = (h - body_y - 12.0).max(200.0);
        let left_w = (w * 0.19).clamp(164.0, 200.0);
        let right_w = (w * 0.25).clamp(228.0, 268.0);
        let center_x = 12.0 + left_w + 10.0;
        let center_w = (w - center_x - right_w - 22.0).max(240.0);
        let right_x = center_x + center_w + 10.0;
        Self {
            left: Rect::new(12.0, body_y, left_w, body_h),
            center: Rect::new(center_x, body_y, center_w, body_h),
            right: Rect::new(right_x, body_y, right_w, body_h),
        }
    }
}

pub(super) struct EditorTextFieldSpec<'a> {
    pub(super) field: EditorField,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) label: &'a str,
    pub(super) fallback: &'a str,
    pub(super) placeholder: Option<&'a str>,
    pub(super) hit: EditorHit,
}

pub(super) struct StepperSpec<'a> {
    pub(super) rect: Rect,
    pub(super) label: &'a str,
    pub(super) value: &'a str,
    pub(super) dec_hit: EditorHit,
    pub(super) inc_hit: EditorHit,
}

impl PanelEditorView {
    pub(super) fn draw_text_field(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        ctx: &RenderContext,
        spec: EditorTextFieldSpec<'_>,
    ) {
        let active = self
            .active_edit
            .as_ref()
            .filter(|edit| edit.field == spec.field)
            .map(|edit| &edit.text);
        let style = TextFieldStyle {
            bg: ctx.pal.colors.window_bg,
            border: ctx.border,
            focused_border: ctx.pal.colors.accent,
            selection_bg: ctx.pal.colors.accent.with_alpha(0.32),
            text_color: ctx.pal.colors.text_icon,
            placeholder_color: ctx.pal.muted_text,
            corner_radius: 5.0,
            border_width: 1.0,
            focused_border_width: 1.8,
            font_size: 11.0,
            font_weight: 500,
            placeholder_weight: 400,
            padding_left: 7.0,
            padding_right: 5.0,
            full_box_selection_tint: false,
        };
        let render = TextFieldRender::from_active_or_fallback(
            Rect::new(spec.x, spec.y + 18.0, spec.w, 24.0),
            spec.fallback,
            active,
            self.focused_field == Some(spec.field),
            self.selection_all,
            spec.placeholder,
            style,
        );
        let hit_rect = render_labeled_text_field(
            renderer,
            pixmap,
            TextFieldLabel {
                text: spec.label,
                rect: Rect::new(spec.x, spec.y, spec.w, 16.0),
                color: ctx.pal.muted_text,
                font_size: 10.5,
                font_weight: 600,
            },
            &render,
            ctx.scale,
        );
        self.hits.push((hit_rect, spec.hit));
    }

    pub(super) fn draw_stepper(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        ctx: &RenderContext,
        spec: StepperSpec<'_>,
    ) {
        let rect = spec.rect;
        let lbl_w = if spec.label.len() <= 1 {
            16.0
        } else {
            (rect.w * 0.34).clamp(24.0, 44.0)
        };
        renderer.draw_text(
            pixmap,
            spec.label,
            Rect::new(rect.x, rect.y, lbl_w, rect.h),
            10.5,
            500,
            ctx.pal.muted_text,
            TextAlign::Left,
            ctx.scale,
        );
        let btn_w = 22.0;
        let dec_r = Rect::new(rect.x + lbl_w, rect.y, btn_w, rect.h);
        let inc_r = Rect::new(rect.x + rect.w - btn_w, rect.y, btn_w, rect.h);
        let val_r = Rect::new(
            dec_r.x + btn_w + 2.0,
            rect.y,
            (inc_r.x - (dec_r.x + btn_w) - 4.0).max(20.0),
            rect.h,
        );

        UiRenderer::fill_rounded_rect(pixmap, dec_r, 5.0, ctx.pal.colors.key_bg, ctx.scale);
        renderer.draw_text(
            pixmap,
            "-",
            dec_r,
            12.0,
            700,
            ctx.pal.colors.text_icon,
            TextAlign::Center,
            ctx.scale,
        );
        self.hits.push((dec_r, spec.dec_hit));

        renderer.draw_text(
            pixmap,
            spec.value,
            val_r,
            10.5,
            600,
            ctx.pal.colors.text_icon,
            TextAlign::Center,
            ctx.scale,
        );

        UiRenderer::fill_rounded_rect(pixmap, inc_r, 5.0, ctx.pal.colors.key_bg, ctx.scale);
        renderer.draw_text(
            pixmap,
            "+",
            inc_r,
            12.0,
            700,
            ctx.pal.colors.text_icon,
            TextAlign::Center,
            ctx.scale,
        );
        self.hits.push((inc_r, spec.inc_hit));
    }
}
