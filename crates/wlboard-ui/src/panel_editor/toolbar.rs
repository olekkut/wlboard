//! Top toolbar rendering for the Panel Editor (window title, drag handle, adaptive subtitle,
//! Add Key / Delete Key / Reset Built-in actions, and Close button).

use tiny_skia::Pixmap;
use wlboard_core::{IconId, PanelStore, Rect};

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::{HEADER_HEIGHT, RenderContext};
use super::{EditorField, EditorHit, PanelEditorView};

impl PanelEditorView {
    pub(super) fn render_toolbar(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        panel_store: &PanelStore,
        ctx: &RenderContext,
    ) {
        let pal = &ctx.pal;
        let w = ctx.w;
        let scale = ctx.scale;

        UiRenderer::fill_rounded_rect(
            pixmap,
            Rect::new(0.0, 0.0, w, HEADER_HEIGHT),
            0.0,
            pal.toolbar_bg,
            scale,
        );
        UiRenderer::draw_hline(pixmap, 0.0, w, HEADER_HEIGHT, 1.0, ctx.border, scale);

        // Subtle centered drag-handle pill indicating the header drags the window
        UiRenderer::fill_rounded_rect(
            pixmap,
            Rect::new((w - 40.0) * 0.5, 4.0, 40.0, 4.0),
            2.0,
            pal.muted_text.with_alpha(0.45),
            scale,
        );

        renderer.draw_icon(
            pixmap,
            IconId::Panels,
            Rect::new(14.0, 14.0, 24.0, 24.0),
            19.0,
            pal.colors.accent,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Panel Editor",
            Rect::new(44.0, 0.0, 128.0, HEADER_HEIGHT),
            16.0,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        // Close button top-right
        let close_rect = Rect::new(w - 40.0, 12.0, 28.0, 28.0);
        UiRenderer::fill_rounded_rect(pixmap, close_rect, 7.0, pal.colors.modifier_bg, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Close,
            close_rect,
            14.0,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((close_rect, EditorHit::CloseButton));

        // Toolbar action buttons (+ Add Key, Delete Key, Reset Built-in)
        let mut bx = close_rect.x - 12.0;
        if self.editing_panel.built_in && panel_store.has_override(&self.editing_panel.id) {
            let r = Rect::new(bx - 102.0, 11.0, 102.0, 30.0);
            UiRenderer::fill_rounded_rect(pixmap, r, 7.0, pal.colors.modifier_bg, scale);
            UiRenderer::stroke_rounded_rect(pixmap, r, 7.0, 1.0, ctx.border, scale);
            renderer.draw_text(
                pixmap,
                "Reset Built-in",
                r,
                11.0,
                600,
                pal.colors.text_icon,
                TextAlign::Center,
                scale,
            );
            self.hits.push((r, EditorHit::ResetBuiltin));
            bx = r.x - 8.0;
        }

        let del_key_rect = Rect::new(bx - 110.0, 11.0, 110.0, 30.0);
        UiRenderer::fill_rounded_rect(pixmap, del_key_rect, 7.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, del_key_rect, 7.0, 1.0, ctx.border, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Trash,
            Rect::new(del_key_rect.x + 10.0, del_key_rect.y, 18.0, 30.0),
            13.5,
            pal.colors.text_icon,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Delete Key",
            Rect::new(
                del_key_rect.x + 28.0,
                del_key_rect.y,
                del_key_rect.w - 34.0,
                30.0,
            ),
            11.5,
            500,
            pal.colors.text_icon,
            TextAlign::Center,
            scale,
        );
        self.hits.push((del_key_rect, EditorHit::DeleteKey));

        let add_key_rect = Rect::new(del_key_rect.x - 114.0, 11.0, 106.0, 30.0);
        UiRenderer::fill_rounded_rect(pixmap, add_key_rect, 7.0, pal.colors.accent, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Plus,
            Rect::new(add_key_rect.x + 10.0, add_key_rect.y, 18.0, 30.0),
            14.0,
            pal.accent_text,
            scale,
        );
        renderer.draw_text(
            pixmap,
            "Add Key",
            Rect::new(
                add_key_rect.x + 28.0,
                add_key_rect.y,
                add_key_rect.w - 34.0,
                30.0,
            ),
            11.5,
            700,
            pal.accent_text,
            TextAlign::Center,
            scale,
        );
        self.hits.push((add_key_rect, EditorHit::AddKey));

        // Adaptive subtitle sized strictly between title and Add Key button so it never overlaps
        let subtitle_x = 166.0;
        let subtitle_w = (add_key_rect.x - subtitle_x - 12.0).max(80.0);
        let display_panel_name = self
            .field_text(EditorField::PanelName)
            .unwrap_or(&self.editing_panel.name);
        let subtitle = if subtitle_w >= 270.0 {
            format!(
                "{}  |  {:.1} x {:.1} grid (0.5u snap)",
                display_panel_name, self.editing_panel.cols, self.editing_panel.rows
            )
        } else {
            format!(
                "{} ({:.1} x {:.1})",
                display_panel_name, self.editing_panel.cols, self.editing_panel.rows
            )
        };
        renderer.draw_text(
            pixmap,
            &subtitle,
            Rect::new(subtitle_x, 0.0, subtitle_w, HEADER_HEIGHT),
            11.5,
            400,
            pal.muted_text,
            TextAlign::Left,
            scale,
        );
    }
}
