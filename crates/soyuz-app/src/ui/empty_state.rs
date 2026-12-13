//! Centered empty-state illustration used by the content area.

use egui::{Align, Color32, Layout, RichText, Sense, TextStyle, Ui, vec2};

use crate::theme::apply::{CAPTION, DISPLAY};
use crate::theme::palette;
use crate::ui::widgets::{Btn, pill_button};

pub struct EmptyState<'a> {
    pub glyph: &'a str,
    pub glyph_color: Option<Color32>,
    pub title: &'a str,
    pub subtitle: &'a str,
    /// `(shortcut, description)` hints shown under the subtitle.
    pub hints: &'a [(&'a str, &'a str)],
}

impl EmptyState<'_> {
    pub fn show(self, ui: &mut Ui) {
        self.show_actions(ui);
    }

    /// Return the activated hint so the owning pane dispatches its normal command.
    pub fn show_actions(self, ui: &mut Ui) -> Option<usize> {
        let mut clicked = None;
        let compact = ui.available_height() < 290.0 || ui.available_width() < 300.0;
        let side = if compact { 52.0 } else { 88.0 };
        let p = palette(ui.ctx());
        let block_height = side + 92.0 + self.hints.len() as f32 * 34.0;
        let top = ((ui.available_height() - block_height) / 2.0 - 24.0).max(16.0);
        ui.add_space(top);
        ui.with_layout(Layout::top_down(Align::Center), |ui| {
            // Glyph on a soft disc.
            let (rect, _) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
            let tint = self.glyph_color.unwrap_or(p.accent);
            ui.painter().rect_filled(
                rect,
                crate::theme::tokens::radius::same(if compact { 16 } else { 26 }),
                tint.gamma_multiply(0.12),
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                self.glyph,
                crate::theme::icons::font_fill(side * 0.5),
                tint,
            );
            ui.add_space(if compact { 6.0 } else { 14.0 });
            ui.label(RichText::new(self.title).text_style(TextStyle::Name(DISPLAY.into())).color(p.text_primary));
            ui.add_space(4.0);
            ui.label(RichText::new(self.subtitle).text_style(TextStyle::Name(CAPTION.into())).color(p.text_secondary));
            ui.add_space(if compact { 6.0 } else { 16.0 });
            for (i, &(keys, what)) in self.hints.iter().enumerate() {
                let label = if keys.is_empty() || compact { what.to_owned() } else { format!("{what}    {keys}") };
                let kind = if i == 0 { Btn::AccentSoft } else { Btn::Secondary };
                let mut resp = pill_button(ui, None, &label, kind);
                if compact && !keys.is_empty() {
                    resp = resp.on_hover_text(keys);
                }
                if resp.clicked() {
                    clicked = Some(i);
                }
                ui.add_space(4.0);
            }
        });
        clicked
    }
}
