//! Shared rendering context and reusable widget primitives for Settings tabs.

use tiny_skia::{Pixmap, Transform};
use wlboard_core::{Color, KeyboardState, Rect};

use crate::canvas::{TextAlign, UiRenderer};
use crate::text_field::{TextFieldRender, TextFieldStyle, render_text_field};

use super::{ControlHit, FocusedField, SettingsView, SliderId, ToggleId};

/// Shared per-frame drawing context passed into Settings tab and card renderers.
pub(super) struct TabRenderCtx<'a> {
    pub renderer: &'a mut UiRenderer,
    pub pixmap: &'a mut Pixmap,
    pub state: &'a KeyboardState,
    pub card_bg: Color,
    pub card_border: Color,
    pub scale: f32,
}

impl TabRenderCtx<'_> {
    pub(super) fn draw_card(&mut self, rect: Rect) {
        UiRenderer::fill_rounded_rect(self.pixmap, rect, 10.0, self.card_bg, self.scale);
        UiRenderer::stroke_rounded_rect(self.pixmap, rect, 10.0, 1.0, self.card_border, self.scale);
    }
}

pub(super) struct SettingsTextFieldSpec<'a> {
    pub field: FocusedField,
    pub rect: Rect,
    pub placeholder: Option<&'a str>,
    pub style: TextFieldStyle,
    pub hit: ControlHit,
}

pub(super) struct SliderSpec<'a> {
    pub rect: Rect,
    pub id: SliderId,
    pub label: &'a str,
    pub value_str: &'a str,
    pub fraction: f32,
}

pub(super) struct ToggleRowSpec<'a> {
    pub rect: Rect,
    pub id: ToggleId,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub value: bool,
}

impl SettingsView {
    pub(super) fn draw_text_field(
        &mut self,
        ctx: &mut TabRenderCtx<'_>,
        spec: SettingsTextFieldSpec<'_>,
    ) -> Rect {
        let fallback = self.field_value(spec.field);
        let focused = self.focused_field == Some(spec.field);
        let active = self
            .active_edit
            .as_ref()
            .filter(|edit| focused && edit.field == spec.field && edit.text.text() == fallback)
            .map(|edit| &edit.text);
        let render = TextFieldRender::from_active_or_fallback(
            spec.rect,
            fallback,
            active,
            focused,
            self.selection_all,
            spec.placeholder,
            spec.style,
        );
        let hit_rect = render_text_field(ctx.renderer, ctx.pixmap, &render, ctx.scale);
        self.hits.push((hit_rect, spec.hit));
        hit_rect
    }

    pub(super) fn draw_slider(&mut self, ctx: &mut TabRenderCtx<'_>, spec: SliderSpec<'_>) {
        let pal = ctx.state.config.appearance.resolved_palette();
        let frac = spec.fraction.clamp(0.0, 1.0);
        let rect = spec.rect;
        let scale = ctx.scale;

        ctx.renderer.draw_text(
            ctx.pixmap,
            spec.label,
            Rect::new(rect.x, rect.y, rect.w * 0.65, 16.0),
            11.0,
            500,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
            spec.value_str,
            Rect::new(rect.x + rect.w * 0.65, rect.y, rect.w * 0.35, 16.0),
            11.0,
            600,
            pal.colors.accent,
            TextAlign::Right,
            scale,
        );

        let track = Rect::new(rect.x, rect.y + 21.0, rect.w, 6.0);
        UiRenderer::fill_rounded_rect(ctx.pixmap, track, 3.0, pal.colors.modifier_bg, scale);
        let filled = Rect::new(track.x, track.y, (track.w * frac).max(6.0), track.h);
        UiRenderer::fill_rounded_rect(ctx.pixmap, filled, 3.0, pal.colors.accent, scale);

        let knob_x = track.x + track.w * frac;
        let knob_y = track.y + track.h * 0.5;
        UiRenderer::fill_circle(ctx.pixmap, knob_x, knob_y, 7.0, pal.colors.text_icon, scale);
        UiRenderer::fill_circle(ctx.pixmap, knob_x, knob_y, 4.5, pal.colors.accent, scale);

        let hit_rect = Rect::new(track.x - 4.0, track.y - 8.0, track.w + 8.0, 22.0);
        self.hits
            .push((hit_rect, ControlHit::Slider(spec.id, track)));
    }

    pub(super) fn draw_toggle_row(&mut self, ctx: &mut TabRenderCtx<'_>, spec: ToggleRowSpec<'_>) {
        let pal = ctx.state.config.appearance.resolved_palette();
        let rect = spec.rect;
        let scale = ctx.scale;

        ctx.renderer.draw_text(
            ctx.pixmap,
            spec.title,
            Rect::new(rect.x, rect.y, rect.w - 58.0, 17.0),
            11.5,
            600,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );
        ctx.renderer.draw_text(
            ctx.pixmap,
            spec.subtitle,
            Rect::new(rect.x, rect.y + 17.0, rect.w - 58.0, 15.0),
            10.0,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        let switch_rect = Rect::new(rect.x + rect.w - 44.0, rect.y + 6.0, 42.0, 20.0);
        draw_toggle_pill(
            ctx.pixmap,
            switch_rect,
            spec.value,
            pal.colors.accent,
            pal.colors.modifier_bg,
            scale,
        );
        self.hits.push((rect, ControlHit::Toggle(spec.id)));
    }
}

pub(super) fn draw_toggle_pill(
    pixmap: &mut Pixmap,
    rect: Rect,
    enabled: bool,
    accent: Color,
    off_bg: Color,
    scale: f32,
) {
    let r = rect.h * 0.5;
    UiRenderer::fill_rounded_rect(
        pixmap,
        rect,
        r,
        if enabled { accent } else { off_bg },
        scale,
    );
    let knob_x = if enabled {
        rect.x + rect.w - r
    } else {
        rect.x + r
    };
    let knob_y = rect.y + r;
    UiRenderer::fill_circle(
        pixmap,
        knob_x,
        knob_y,
        (r - 2.5).max(4.0),
        Color::rgb(255, 255, 255),
        scale,
    );
}

pub(super) fn render_hsv_sv_square(pixmap: &mut Pixmap, rect: Rect, hue: f32, scale: f32) {
    let w = (rect.w * scale).round().max(1.0) as u32;
    let h = (rect.h * scale).round().max(1.0) as u32;
    let Some(mut sub) = Pixmap::new(w, h) else {
        return;
    };
    let data = sub.data_mut();
    for py in 0..h {
        let v = 1.0 - (py as f32 / (h.saturating_sub(1).max(1)) as f32);
        for px in 0..w {
            let s = px as f32 / (w.saturating_sub(1).max(1)) as f32;
            let c = Color::from_hsv(hue, s, v);
            let idx = ((py * w + px) * 4) as usize;
            data[idx] = c.r;
            data[idx + 1] = c.g;
            data[idx + 2] = c.b;
            data[idx + 3] = 255;
        }
    }
    pixmap.draw_pixmap(
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        sub.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

pub(super) fn render_hsv_hue_bar(pixmap: &mut Pixmap, rect: Rect, scale: f32) {
    let w = (rect.w * scale).round().max(1.0) as u32;
    let h = (rect.h * scale).round().max(1.0) as u32;
    let Some(mut sub) = Pixmap::new(w, h) else {
        return;
    };
    let data = sub.data_mut();
    for px in 0..w {
        let hue = (px as f32 / (w.saturating_sub(1).max(1)) as f32) * 360.0;
        let c = Color::from_hsv(hue, 1.0, 1.0);
        for py in 0..h {
            let idx = ((py * w + px) * 4) as usize;
            data[idx] = c.r;
            data[idx + 1] = c.g;
            data[idx + 2] = c.b;
            data[idx + 3] = 255;
        }
    }
    pixmap.draw_pixmap(
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        sub.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}
