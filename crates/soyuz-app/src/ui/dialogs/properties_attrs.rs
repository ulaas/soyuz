//! Attribute and permission editing shared by the Properties dialog and the bulk
//! "Attributes & timestamps" dialog: the egui side of
//! `crate::models::attrs_edit` (tri-state attribute flags, the unix mode grid with a
//! two-way octal field). The state, the octal / symbolic forms and the conversion of the
//! edits into `SetMeta` jobs live in the core.

use egui::{Align, Align2, Layout, Margin, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2};

use super::properties_widgets::{caption, check_cell, flag_row, hover_fill, show_focus, tri_check};
use crate::theme::palette;
use crate::ui::widgets::chip;

pub use crate::models::attrs_edit::{
    AttrEdit, MODE_BITS, MetaJob, ModeEdit, Tri, editable_attrs, info_attrs, mode_string, mode_to_octal, parse_octal,
    plan_jobs,
};

/// Draws an [`AttrEdit`].
pub trait AttrEditUi {
    fn show(&mut self, ui: &mut Ui);
}

impl AttrEditUi for AttrEdit {
    fn show(&mut self, ui: &mut Ui) {
        for (row, (_, label, hint)) in self.rows.iter_mut().zip(editable_attrs()) {
            flag_row(ui, &mut row.1, row.2, label, hint);
        }
    }
}

/// Modes one click away, next to the octal field.
const PRESETS: [&str; 4] = ["600", "644", "700", "755"];

/// Draws a [`ModeEdit`].
pub trait ModeEditUi {
    fn show(&mut self, ui: &mut Ui);
}

impl ModeEditUi for ModeEdit {
    fn show(&mut self, ui: &mut Ui) {
        let p = palette(ui.ctx());
        caption(ui, tr!("dialogs-mode-permissions"));
        let mut changed = mode_grid(ui, self);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            let labels = [tr!("dialogs-mode-setuid"), tr!("dialogs-mode-setgid"), tr!("dialogs-mode-sticky")];
            for (bit, label) in self.bits.iter_mut().zip(labels) {
                changed |= tri_check(ui, bit, label, true).clicked();
            }
        });
        ui.add_space(6.0);
        let mut beside = true;
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr!("dialogs-mode-octal")).color(p.text_secondary));
            let r = ui.add(
                TextEdit::singleline(&mut self.octal)
                    .desired_width(crate::theme::font::grow(56.0))
                    .font(crate::theme::font::mono(12.5))
                    .hint_text(tr!("dialogs-mode-mixed"))
                    .margin(Margin::symmetric(8, 4)),
            );
            crate::ui::a11y::name(&r, tr!("dialogs-mode-octal"));
            self.octal_focus = r.has_focus();
            if r.changed() {
                let text = self.octal.clone();
                self.set_octal(&text);
            }
            if self.octal_bad() {
                let corner = crate::theme::tokens::radius::same(crate::theme::tokens::radius::CONTROL);
                ui.painter().rect_stroke(r.rect, corner, Stroke::new(1.0, p.danger), StrokeKind::Outside);
            } else if let Some(m) = self.uniform() {
                ui.label(RichText::new(mode_string(m)).font(crate::theme::font::mono(12.5)).color(p.text_secondary));
            }
            if self.changed() {
                ui.label(
                    RichText::new(tr!("dialogs-props-changed")).font(crate::theme::font::ui(10.5)).color(p.accent),
                );
            }
            // Beside the octal field when they fit (large text or a long translation).
            beside = ui.available_width() >= crate::theme::font::grow(192.0);
            if beside {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| changed |= presets(ui, self, true));
            }
        });
        if !beside {
            ui.horizontal(|ui| changed |= presets(ui, self, false));
        }
        if changed {
            self.sync_octal();
        }
    }
}

/// The [`PRESETS`] buttons (`reversed` in a right-to-left row). Returns whether one was used.
fn presets(ui: &mut Ui, m: &mut ModeEdit, reversed: bool) -> bool {
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut used = false;
    for i in 0..PRESETS.len() {
        let text = PRESETS[if reversed { PRESETS.len() - 1 - i } else { i }];
        let mode = parse_octal(text);
        let tip = mode.map(mode_string).unwrap_or_default();
        if chip(ui, None, text, mode == m.uniform()).on_hover_text(tip).clicked() {
            used |= m.set_octal(text);
        }
    }
    used
}

/// The read / write / execute table: every box is centred under its column's title. A
/// click on a title switches its whole column or row. Returns whether a bit changed.
fn mode_grid(ui: &mut Ui, m: &mut ModeEdit) -> bool {
    let p = palette(ui.ctx());
    let heads = [tr!("dialogs-mode-read"), tr!("dialogs-mode-write"), tr!("dialogs-mode-execute")];
    let whos = [tr!("dialogs-mode-owner"), tr!("dialogs-mode-group"), tr!("dialogs-mode-others")];
    let label_w = crate::theme::font::grow(84.0);
    let col_w = ((ui.available_width() - label_w) / 3.0).max(40.0).floor();
    let row_h = crate::theme::font::height(26.0, 12.5);
    let mut changed = false;
    let all_on = |m: &ModeEdit, bits: [usize; 3]| bits.iter().all(|&i| m.bits[i] == Tri::On);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui.horizontal(|ui| {
            ui.allocate_exact_size(vec2(label_w, row_h), Sense::hover());
            for (col, head) in heads.iter().enumerate() {
                let bits = [3 + col, 6 + col, 9 + col];
                let (r, resp) = ui.allocate_exact_size(vec2(col_w, row_h), Sense::click());
                hover_fill(ui, r, &resp);
                let font = crate::theme::font::ui(11.5);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, *head, font, p.text_secondary);
                show_focus(ui, r.shrink(3.0), &resp);
                if resp.clicked() {
                    m.toggle_all(bits);
                    changed = true;
                }
                crate::ui::a11y::toggle(&resp, head, all_on(m, bits));
            }
        });
        for (row, who) in whos.iter().enumerate() {
            ui.horizontal(|ui| {
                let first = 3 + row * 3;
                let bits = [first, first + 1, first + 2];
                let (r, resp) = ui.allocate_exact_size(vec2(label_w, row_h), Sense::click());
                hover_fill(ui, r.expand2(vec2(6.0, 0.0)), &resp);
                let font = crate::theme::font::ui(12.5);
                ui.painter().text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, *who, font, p.text_primary);
                show_focus(ui, r.shrink(3.0), &resp);
                if resp.clicked() {
                    m.toggle_all(bits);
                    changed = true;
                }
                crate::ui::a11y::toggle(&resp, who, all_on(m, bits));
                for (i, head) in bits.into_iter().zip(heads) {
                    let name = format!("{who}: {head}");
                    changed |= check_cell(ui, vec2(col_w, row_h), &mut m.bits[i], &name).clicked();
                }
            });
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, PointerButton, RawInput, Rect};
    use soyuz_core::{EntryInfo, EntryKind};

    use super::*;

    const LABEL_W: f32 = 84.0;
    const COL_W: f32 = 100.0;
    const ROW_H: f32 = 26.0;

    /// One frame of the grid at the origin, exactly three columns of `COL_W` wide.
    fn frame(ctx: &egui::Context, m: &mut ModeEdit, events: Vec<Event>) {
        let input = RawInput { events, ..RawInput::default() };
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(LABEL_W + 3.0 * COL_W, 400.0));
        ctx.run_ui(input, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| mode_grid(ui, m));
        })
        .textures_delta
        .clear();
    }

    fn click(ctx: &egui::Context, m: &mut ModeEdit, pos: egui::Pos2) {
        let button =
            |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(ctx, m, vec![Event::PointerMoved(pos)]);
        frame(ctx, m, vec![button(true)]);
        frame(ctx, m, vec![button(false)]);
    }

    /// The boxes sit under their titles: a click at a title's x in a row flips that bit.
    #[test]
    fn boxes_line_up_with_their_titles() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::fonts::definitions());
        let mut e = EntryInfo::minimal("/a".into(), EntryKind::File);
        e.mode = Some(0);
        let mut m = ModeEdit::new(&[e]).unwrap();
        frame(&ctx, &mut m, Vec::new());
        let x = |col: usize| LABEL_W + COL_W * (col as f32 + 0.5);
        for row in 0..3 {
            for col in 0..3 {
                m.revert();
                click(&ctx, &mut m, pos2(x(col), ROW_H * (row as f32 + 1.5)));
                assert_eq!(m.uniform(), Some(MODE_BITS[3 + row * 3 + col]), "row {row}, column {col}");
            }
        }
        m.revert();
        click(&ctx, &mut m, pos2(x(2), ROW_H * 0.5));
        assert_eq!(m.uniform(), Some(0o111), "a title switches its column");
        m.revert();
        click(&ctx, &mut m, pos2(10.0, ROW_H * 1.5));
        assert_eq!(m.uniform(), Some(0o700), "a name switches its row");
    }

    /// Tab walks the titles, then a row's name and its boxes; Space ticks.
    #[test]
    fn the_grid_works_from_the_keyboard() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::fonts::definitions());
        let mut e = EntryInfo::minimal("/a".into(), EntryKind::File);
        e.mode = Some(0);
        let mut m = ModeEdit::new(&[e]).unwrap();
        let key = |key| {
            let ev =
                |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            vec![ev(true), ev(false)]
        };
        frame(&ctx, &mut m, Vec::new());
        // Read, Write, Execute, Owner, then the owner's read box.
        for _ in 0..5 {
            frame(&ctx, &mut m, key(egui::Key::Tab));
            frame(&ctx, &mut m, Vec::new());
        }
        frame(&ctx, &mut m, key(egui::Key::Space));
        assert_eq!(m.uniform(), Some(0o400));
    }
}
