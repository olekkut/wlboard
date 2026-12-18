//! Left sidebar rendering for the Panel Editor: Panels collection list, quick-action buttons,
//! panel name input, Cols/Rows grid steppers, and Delete/Built-in panel action.

use tiny_skia::Pixmap;
use wlboard_core::{Color, IconId, KeyboardState, Rect};

use crate::canvas::{TextAlign, UiRenderer};

use super::widgets::{EditorTextFieldSpec, RenderContext, StepperSpec};
use super::{EditorField, EditorHit, PanelEditorView};

impl PanelEditorView {
    pub(super) fn render_sidebar(
        &mut self,
        renderer: &mut UiRenderer,
        pixmap: &mut Pixmap,
        state: &KeyboardState,
        left_rect: Rect,
        ctx: &RenderContext,
    ) {
        let pal = &ctx.pal;
        let scale = ctx.scale;

        UiRenderer::fill_rounded_rect(pixmap, left_rect, 10.0, ctx.card_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, left_rect, 10.0, 1.0, ctx.border, scale);

        renderer.draw_text(
            pixmap,
            "Panels",
            Rect::new(left_rect.x + 10.0, left_rect.y + 10.0, 56.0, 20.0),
            12.5,
            700,
            pal.colors.text_icon,
            TextAlign::Left,
            scale,
        );

        let folder_p_rect = Rect::new(
            left_rect.x + left_rect.w - 92.0,
            left_rect.y + 8.0,
            24.0,
            24.0,
        );
        UiRenderer::fill_rounded_rect(pixmap, folder_p_rect, 6.0, pal.colors.key_bg, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Folder,
            folder_p_rect,
            13.0,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((folder_p_rect, EditorHit::OpenPanelsFolder));

        let new_p_rect = Rect::new(
            left_rect.x + left_rect.w - 64.0,
            left_rect.y + 8.0,
            24.0,
            24.0,
        );
        UiRenderer::fill_rounded_rect(pixmap, new_p_rect, 6.0, pal.colors.accent, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Plus,
            new_p_rect,
            13.5,
            pal.accent_text,
            scale,
        );
        self.hits.push((new_p_rect, EditorHit::NewPanel));

        let dup_p_rect = Rect::new(
            left_rect.x + left_rect.w - 34.0,
            left_rect.y + 8.0,
            24.0,
            24.0,
        );
        UiRenderer::fill_rounded_rect(pixmap, dup_p_rect, 6.0, pal.colors.key_bg, scale);
        renderer.draw_icon(
            pixmap,
            IconId::Copy,
            dup_p_rect,
            13.0,
            pal.colors.text_icon,
            scale,
        );
        self.hits.push((dup_p_rect, EditorHit::DuplicatePanel));

        let mut py = left_rect.y + 40.0;
        for panel in &state.panels {
            if py + 30.0 > left_rect.y + left_rect.h - 148.0 {
                break;
            }
            let pr = Rect::new(left_rect.x + 10.0, py, left_rect.w - 20.0, 28.0);
            let active = self.editing_panel.id == panel.id;
            UiRenderer::fill_rounded_rect(
                pixmap,
                pr,
                6.0,
                if active {
                    pal.colors.accent
                } else {
                    pal.colors.key_bg
                },
                scale,
            );
            renderer.draw_text(
                pixmap,
                &panel.name,
                Rect::new(pr.x + 8.0, pr.y, pr.w - 16.0, pr.h),
                11.5,
                if active { 700 } else { 500 },
                if active {
                    pal.accent_text
                } else {
                    pal.colors.text_icon
                },
                TextAlign::Left,
                scale,
            );
            self.hits
                .push((pr, EditorHit::SelectPanel(panel.id.clone())));
            py += 33.0;
        }

        // Bottom of Left Pane: Panel Name + Grid Cols/Rows + Delete Panel
        let cfg_y = left_rect.y + left_rect.h - 140.0;
        UiRenderer::draw_hline(
            pixmap,
            left_rect.x + 10.0,
            left_rect.x + left_rect.w - 10.0,
            cfg_y,
            1.0,
            ctx.border,
            scale,
        );
        let pname_fallback = self.editing_panel.name.clone();
        self.draw_text_field(
            renderer,
            pixmap,
            ctx,
            EditorTextFieldSpec {
                field: EditorField::PanelName,
                x: left_rect.x + 10.0,
                y: cfg_y + 8.0,
                w: left_rect.w - 20.0,
                label: "Panel Name",
                fallback: &pname_fallback,
                placeholder: None,
                hit: EditorHit::PanelNameInput,
            },
        );

        let cols_val = format!("{:.1}", self.editing_panel.cols);
        self.draw_stepper(
            renderer,
            pixmap,
            ctx,
            StepperSpec {
                rect: Rect::new(left_rect.x + 10.0, cfg_y + 56.0, left_rect.w - 20.0, 22.0),
                label: "Cols",
                value: &cols_val,
                dec_hit: EditorHit::GridColsStep(-0.5),
                inc_hit: EditorHit::GridColsStep(0.5),
            },
        );
        let rows_val = format!("{:.1}", self.editing_panel.rows);
        self.draw_stepper(
            renderer,
            pixmap,
            ctx,
            StepperSpec {
                rect: Rect::new(left_rect.x + 10.0, cfg_y + 82.0, left_rect.w - 20.0, 22.0),
                label: "Rows",
                value: &rows_val,
                dec_hit: EditorHit::GridRowsStep(-0.5),
                inc_hit: EditorHit::GridRowsStep(0.5),
            },
        );

        let del_panel_r = Rect::new(left_rect.x + 10.0, cfg_y + 110.0, left_rect.w - 20.0, 24.0);
        UiRenderer::fill_rounded_rect(pixmap, del_panel_r, 6.0, pal.colors.modifier_bg, scale);
        UiRenderer::stroke_rounded_rect(pixmap, del_panel_r, 6.0, 1.0, ctx.border, scale);
        renderer.draw_text(
            pixmap,
            if self.editing_panel.built_in {
                "Built-in Panel"
            } else {
                "Delete Panel"
            },
            del_panel_r,
            10.5,
            500,
            if self.editing_panel.built_in {
                pal.muted_text
            } else {
                Color::rgb(0xEF, 0x44, 0x44)
            },
            TextAlign::Center,
            scale,
        );
        self.hits.push((del_panel_r, EditorHit::DeletePanel));
    }
}
