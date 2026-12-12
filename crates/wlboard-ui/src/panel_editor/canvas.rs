//! Center pane rendering for the Panel Editor: interactive 0.5u snap-grid blueprint canvas,
//! resolved keycaps, selection ring & corner resize handle, and status/tip footer.

use tiny_skia::Pixmap;
use wlboard_core::{Color, KeyRole, KeyboardState, KeycapStyle, Rect, ResolvedGridKey};

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::RenderContext;
use super::{EditorHit, PanelEditorView};

impl PanelEditorView {
    pub(super) fn render_canvas(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        center_outer: Rect,
        ctx: &RenderContext,
    ) {
        let pal = &ctx.pal;
        let scale = ctx.scale;

        UiRenderer::fill_rounded_rect(pixmap, center_outer, 10.0, ctx.card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, center_outer, 10.0, 1.0, ctx.border, scale);

        // Fit panel aspect ratio comfortably inside center pane
        let pad = 18.0;
        let avail_w = (center_outer.w - pad * 2.0).max(120.0);
        let avail_h = (center_outer.h - pad * 2.0 - 28.0).max(120.0);
        let desired_aspect =
            (self.editing_panel.cols / self.editing_panel.rows.max(1.0)).clamp(1.2, 4.2);
        let (cw, ch) = if avail_w / avail_h > desired_aspect {
            (avail_h * desired_aspect, avail_h)
        } else {
            (avail_w, avail_w / desired_aspect)
        };
        let cx = center_outer.x + (center_outer.w - cw) * 0.5;
        let cy = center_outer.y + (center_outer.h - 24.0 - ch) * 0.5;
        self.canvas_rect = Rect::new(cx, cy, cw, ch);

        // Subtle canvas heading
        renderer.draw_text(
            pixmap,
            "Blueprint Canvas (0.5u snap grid)",
            Rect::new(
                center_outer.x + 14.0,
                center_outer.y + 10.0,
                center_outer.w - 28.0,
                18.0,
            ),
            11.0,
            600,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );

        // Blueprint grid background + subtle 0.5u & 1.0u lines
        let frame_rect = Rect::new(cx - 8.0, cy - 8.0, cw + 16.0, ch + 16.0);
        UiRenderer::fill_rounded_rect(pixmap, frame_rect, 10.0, pal.colors.window_bg, scale);
        UiRenderer::stroke_rounded_rect(
            pixmap,
            frame_rect,
            10.0,
            1.8,
            pal.colors.window_outline.with_alpha(0.75),
            scale,
        );

        let cols = self.editing_panel.cols.max(1.0);
        let rows = self.editing_panel.rows.max(1.0);
        let steps_x = (cols * 2.0).round() as usize;
        let steps_y = (rows * 2.0).round() as usize;
        for sx in 0..=steps_x {
            let gx = cx + (sx as f32 * 0.5 / cols) * cw;
            let major = sx % 2 == 0;
            let col = pal
                .colors
                .key_border
                .with_alpha(if major { 0.45 } else { 0.22 });
            UiRenderer::fill_rounded_rect(pixmap, Rect::new(gx, cy, 1.0, ch), 0.0, col, scale);
        }
        for sy in 0..=steps_y {
            let gy = cy + (sy as f32 * 0.5 / rows) * ch;
            let major = sy % 2 == 0;
            let col = pal
                .colors
                .key_border
                .with_alpha(if major { 0.45 } else { 0.22 });
            UiRenderer::draw_hline(pixmap, cx, cx + cw, gy, 1.0, col, scale);
        }

        // Draw every key on the canvas
        let gap = 3.5;
        let unit_w = (cw + gap) / cols;
        let unit_h = (ch + gap) / rows;
        let layout = state.active_layout();
        let use_symbols = state.config.layout.keycap_style == KeycapStyle::Symbols;

        for (idx, k) in self.editing_panel.keys.iter().enumerate() {
            let kr = Rect::new(
                cx + k.x * unit_w,
                cy + k.y * unit_h,
                (k.w * unit_w - gap).max(10.0),
                (k.h * unit_h - gap).max(10.0),
            );
            let selected = self.selected_key_idx == Some(idx);
            let fill = if let Some(custom) = k.color_override {
                custom
            } else if matches!(k.role, KeyRole::Character | KeyRole::Space) {
                pal.colors.key_bg
            } else {
                pal.colors.modifier_bg
            };
            let fg = if let Some(custom) = k.color_override {
                custom.contrasting_text()
            } else {
                pal.colors.text_icon
            };

            let r = (state.config.appearance.corner_radius * 0.75).min(kr.h * 0.35);
            UiRenderer::fill_rounded_rect(pixmap, kr, r, fill, scale);
            UiRenderer::stroke_rounded_rect(
                pixmap,
                kr,
                r,
                if selected { 2.2 } else { 1.0 },
                if selected {
                    pal.colors.accent
                } else {
                    pal.colors.key_border
                },
                scale,
            );

            let resolved = ResolvedGridKey::resolve(k.clone(), layout);
            let chosen_icon = if use_symbols {
                k.symbol_icon.or(k.icon)
            } else {
                k.icon
            };
            if let Some(icon_id) = chosen_icon {
                renderer.draw_icon(
                    pixmap,
                    icon_id,
                    kr,
                    (kr.h * 0.52).clamp(9.0, 17.0),
                    fg,
                    scale,
                );
            } else {
                let lbl = if k.role == KeyRole::Space && resolved.normal.is_empty() {
                    "Space"
                } else {
                    resolved.normal.as_str()
                };
                renderer.draw_text(
                    pixmap,
                    lbl,
                    kr.inset(2.0),
                    (kr.h * 0.35).clamp(8.5, 16.0),
                    500,
                    fg,
                    TextAlign::Center,
                    scale,
                );
            }

            self.hits.push((kr, EditorHit::CanvasKey(idx)));

            if selected {
                let handle = Rect::new(kr.x + kr.w - 9.0, kr.y + kr.h - 9.0, 10.0, 10.0);
                UiRenderer::fill_rounded_rect(pixmap, handle, 2.5, pal.colors.accent, scale);
                UiRenderer::stroke_rounded_rect(
                    pixmap,
                    handle,
                    2.5,
                    1.2,
                    Color::rgb(255, 255, 255),
                    scale,
                );
                self.hits.push((
                    Rect::new(handle.x - 4.0, handle.y - 4.0, 18.0, 18.0),
                    EditorHit::CanvasKeyResize(idx),
                ));
            }
        }

        // Canvas tip / status footer
        let tip = self
            .status_message
            .as_deref()
            .unwrap_or("Click key to inspect  |  Drag to move (0.5u snap)  |  Drag corner to resize  |  Auto-saved");
        renderer.draw_text(
            pixmap,
            tip,
            Rect::new(
                center_outer.x + 12.0,
                center_outer.y + center_outer.h - 24.0,
                center_outer.w - 24.0,
                18.0,
            ),
            10.0,
            400,
            if self.status_message.is_some() {
                pal.colors.accent
            } else {
                pal.muted_text
            },
            TextAlign::Center,
            scale,
        );
    }
}
