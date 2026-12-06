//! This PC's details panel (`[sidebar] drive_details`): the selected drive's sections from
//! `models::drive_details::view` (Volume, Drive, Health beside each other while they fit;
//! the S.M.A.R.T. table or the NVMe health log below), the Eject button and a read-again
//! button.

use egui::{Align, Color32, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::cmd::Cmd;
use crate::models::drive_details::{self, Section, Table, Tone};
use crate::theme::font::semibold;
use crate::theme::tokens::radius;
use crate::theme::{Palette, icons as ticons, icons::ph, palette};
use crate::ui::widgets::{Btn, caption_upper, pill_button_on, spinner, trunc_galley};
use soyuz_fs::VolumeInfo;

/// Narrowest column of the side-by-side sections.
const SECTION_W: f32 = 300.0;

fn card<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = palette(ui.ctx());
    Frame::new()
        .fill(p.bg_window)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(crate::theme::tokens::radius::same(radius::CARD))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui)
        })
        .inner
}

fn tone_color(p: &Palette, t: Tone) -> Color32 {
    match t {
        Tone::Plain => p.text_primary,
        Tone::Good => p.success,
        Tone::Warning => p.warning,
        Tone::Bad => p.danger,
        Tone::Muted => p.text_tertiary,
    }
}

/// No drive selected yet.
pub fn hint(ui: &mut Ui) {
    let p = palette(ui.ctx());
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(ph::INFO).font(ticons::font(15.0)).color(p.text_tertiary));
            ui.label(
                egui::RichText::new(tr!("drives-select-hint"))
                    .font(crate::theme::font::ui(12.5))
                    .color(p.text_tertiary),
            );
        });
    });
}

/// The panel of `vol`.
pub fn panel(ui: &mut Ui, vol: &VolumeInfo, cmds: &mut Vec<Cmd>) {
    let p = palette(ui.ctx());
    let dv = drive_details::view(vol);
    card(ui, |ui| {
        // Header: glyph, the volume's name, "Drive details"; Eject and read again on the right.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(super::computer::volume_glyph(vol)).font(ticons::font_fill(18.0)).color(p.info),
            );
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(egui::RichText::new(&dv.title).font(semibold(14.0)).color(p.text_primary));
                ui.label(
                    egui::RichText::new(tr!("drives-panel-title"))
                        .font(crate::theme::font::ui(11.5))
                        .color(p.text_tertiary),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let again = crate::ui::dialogs::properties_widgets::small_icon_button(
                    ui,
                    ph::ARROW_CLOCKWISE,
                    tr!("drives-refresh"),
                );
                if again.clicked() {
                    drive_details::refresh(&vol.mount);
                    ui.ctx().request_repaint();
                }
                if dv.ejectable {
                    let label = if dv.ejecting { tr!("drives-ejecting") } else { tr!("app-device-eject") };
                    let b = pill_button_on(ui, Some(ph::EJECT_SIMPLE), label, Btn::Secondary, !dv.ejecting);
                    if b.clicked() {
                        cmds.push(drive_details::eject_cmd(vol));
                    }
                }
            });
        });
        ui.add_space(10.0);
        let (side, below): (Vec<&Section>, Vec<&Section>) =
            dv.sections.iter().partition(|s| s.table.is_none() && s.title != tr!("drives-section-nvme"));
        let n =
            ((ui.available_width() + 16.0) / (SECTION_W + 16.0)).floor().clamp(1.0, side.len().max(1) as f32) as usize;
        if n <= 1 {
            for s in &side {
                section(ui, s, crate::theme::font::grow(150.0));
            }
        } else {
            for chunk in side.chunks(n) {
                ui.columns(n, |cols| {
                    for (c, s) in cols.iter_mut().zip(chunk) {
                        section(c, s, crate::theme::font::grow(150.0));
                    }
                });
            }
        }
        for s in &below {
            section(ui, s, crate::theme::font::grow(240.0));
        }
        if let Some(status) = &dv.status {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if dv.loading {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    spinner(ui, r.center(), 6.0, p.accent);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                }
                ui.label(egui::RichText::new(status).font(crate::theme::font::ui(12.0)).color(p.text_tertiary));
            });
        }
    });
}

fn caption(ui: &mut Ui, text: &str) {
    let p = palette(ui.ctx());
    ui.add_space(6.0);
    ui.label(egui::RichText::new(caption_upper(text)).font(crate::theme::font::ui(10.5)).color(p.text_tertiary));
    ui.add_space(2.0);
}

fn section(ui: &mut Ui, s: &Section, label_w: f32) {
    let p = palette(ui.ctx());
    caption(ui, &s.title);
    for r in &s.rows {
        ui.horizontal_top(|ui| {
            let h = crate::theme::font::height(20.0, 12.0);
            let (lr, _) = ui.allocate_exact_size(vec2(label_w, h), Sense::hover());
            let g = trunc_galley(ui.painter(), &r.label, crate::theme::font::ui(12.0), p.text_tertiary, label_w - 8.0);
            ui.painter().galley(pos2(lr.left(), lr.center().y - g.size().y / 2.0), g, p.text_tertiary);
            ui.vertical(|ui| {
                ui.set_min_height(h);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&r.value).font(crate::theme::font::ui(12.0)).color(tone_color(&p, r.tone)),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
        });
    }
    if let Some(t) = &s.table {
        table(ui, t);
    }
    ui.add_space(8.0);
}

/// The widest the attribute table grows (before font growth).
const TABLE_MAX_W: f32 = 980.0;

/// The S.M.A.R.T. attribute table: fixed figure columns, the name takes the rest; the
/// status cell carries the row's tone.
fn table(ui: &mut Ui, t: &Table) {
    let p = palette(ui.ctx());
    let g = crate::theme::font::growth();
    // Wide windows: keep the figures near their names instead of across the screen.
    let w = ui.available_width().min(TABLE_MAX_W * g);
    // ID, attribute, current, worst, threshold, raw, status.
    let fixed = [40.0, 0.0, 62.0, 56.0, 70.0, 190.0, 110.0].map(|x: f32| x * g);
    let flex = (w - fixed.iter().sum::<f32>() - 8.0 * 7.0).max(120.0);
    let widths: Vec<f32> = fixed.iter().enumerate().map(|(i, x)| if i == 1 { flex } else { *x }).collect();
    let row_h = crate::theme::font::height(22.0, 12.0);
    let cell = |ui: &mut Ui, r: Rect, texts: &[String], colors: &[Color32], font: egui::FontId| {
        let mut x = r.left() + 8.0;
        for (i, text) in texts.iter().enumerate() {
            let cw = widths.get(i).copied().unwrap_or(60.0);
            let right = t.columns.get(i).is_some_and(|c| c.right);
            let color = colors.get(i).copied().unwrap_or(p.text_primary);
            let gal = trunc_galley(ui.painter(), text, font.clone(), color, cw);
            let gx = if right { x + cw - gal.size().x } else { x };
            ui.painter().galley(pos2(gx, r.center().y - gal.size().y / 2.0), gal, color);
            x += cw + 8.0;
        }
    };
    // Header.
    let (hr, _) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
    let labels: Vec<String> = t.columns.iter().map(|c| c.label.clone()).collect();
    cell(ui, hr, &labels, &[p.text_tertiary; 7], crate::theme::font::ui(11.0));
    ui.painter().line_segment(
        [pos2(hr.left(), hr.bottom() - 0.5), pos2(hr.right(), hr.bottom() - 0.5)],
        Stroke::new(1.0, p.border_subtle),
    );
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, row) in t.rows.iter().enumerate() {
        let (r, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::hover());
        if resp.hovered() {
            ui.painter().rect_filled(r, crate::theme::tokens::radius::same(radius::ROW), p.bg_surface2);
        } else if i % 2 == 1 {
            ui.painter().rect_filled(
                r,
                crate::theme::tokens::radius::same(radius::ROW),
                p.bg_surface1.gamma_multiply(0.6),
            );
        }
        let mut colors =
            vec![p.text_tertiary, p.text_primary, p.text_primary, p.text_secondary, p.text_secondary, p.text_primary];
        colors.push(tone_color(&p, row.tone));
        // A dot before the status.
        let status_x = r.left() + 8.0 + widths[..6].iter().map(|w| w + 8.0).sum::<f32>();
        let mut cells = row.cells.clone();
        if let Some(last) = cells.last_mut() {
            *last = format!("    {last}");
        }
        cell(ui, r, &cells, &colors, crate::theme::font::ui(12.0));
        ui.painter().circle_filled(pos2(status_x + 4.0, r.center().y), 3.5, tone_color(&p, row.tone));
    }
    ui.add_space(4.0);
}
