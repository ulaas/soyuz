//! The Run box (`FrontendCmd::RunDialog`, `models::system_tools`): a line to run (a
//! program with arguments, a folder, a document or an address), "Run as administrator",
//! and the lines run before (Up / Down step through them, a click picks one, a double-click
//! runs it). Running queues `SystemCmd::Run`, which resolves and starts the line on a
//! worker.

use egui::{Key, Margin, RichText, Sense, TextEdit, Ui};

use super::{Dialog, DialogCtx, footer};
use crate::cmd::Cmd;
use crate::models::system_tools::{SystemCmd, elevation_available};
use crate::theme::icons::ph;
use crate::theme::palette;
use crate::theme::tokens::radius;

/// Rows of history shown under the field.
const SHOWN: usize = 8;

pub struct RunDialog {
    text: String,
    elevated: bool,
    history: Vec<String>,
    /// The history entry Up / Down last put in the field.
    step: Option<usize>,
    focus: bool,
}

impl RunDialog {
    pub fn new(elevated: bool, history: Vec<String>) -> Self {
        let text = history.first().cloned().unwrap_or_default();
        RunDialog { text, elevated: elevated && elevation_available(), history, step: None, focus: true }
    }

    fn run(&self, ctx: &mut DialogCtx<'_>) {
        let pane = ctx.ws.pane().id;
        ctx.cmds.push(Cmd::System(SystemCmd::Run { line: self.text.clone(), elevated: self.elevated, pane }));
    }

    /// Up (`back`) / Down through the history.
    fn step(&mut self, back: bool) {
        if self.history.is_empty() {
            return;
        }
        let last = self.history.len() - 1;
        self.step = Some(match (self.step, back) {
            (None, true) => usize::from(self.history.first() == Some(&self.text)).min(last),
            (None, false) => return,
            (Some(i), true) => (i + 1).min(last),
            (Some(0), false) => {
                self.step = None;
                self.text.clear();
                return;
            }
            (Some(i), false) => i - 1,
        });
        if let Some(i) = self.step {
            self.text = self.history[i].clone();
        }
    }
}

impl Dialog for RunDialog {
    fn title(&self) -> &str {
        if self.elevated { tr!("system-run-title-admin") } else { tr!("system-run-title") }
    }

    fn icon(&self) -> Option<&'static str> {
        Some(if self.elevated { ph::SHIELD_CHECK } else { ph::COMMAND })
    }

    fn width(&self) -> f32 {
        460.0
    }

    fn show(&mut self, ui: &mut Ui, ctx: &mut DialogCtx<'_>) -> bool {
        let p = palette(ui.ctx());
        ui.label(RichText::new(tr!("system-run-hint")).color(p.text_secondary));
        ui.add_space(10.0);
        // Up / Down step through the history before the field sees them.
        let (up, down) = ui.input_mut(|i| {
            (i.consume_key(egui::Modifiers::NONE, Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, Key::ArrowDown))
        });
        if up {
            self.step(true);
        } else if down {
            self.step(false);
        }
        let r = ui.add(
            TextEdit::singleline(&mut self.text)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(10, 7))
                .font(egui::TextStyle::Monospace),
        );
        if self.focus {
            r.request_focus();
            if let Some(mut st) = TextEdit::load_state(ui.ctx(), r.id) {
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(self.text.chars().count()),
                );
                st.cursor.set_char_range(Some(all));
                st.store(ui.ctx(), r.id);
            }
            self.focus = false;
        }
        if r.changed() {
            self.step = None;
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let mut run_now = false;
        if !self.history.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new(tr!("system-run-recent")).small().color(p.text_tertiary));
            ui.add_space(2.0);
            for line in self.history.iter().take(SHOWN) {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
                let current = *line == self.text;
                if resp.hovered() || current {
                    let fill = if current { p.accent_subtle } else { p.bg_surface2 };
                    ui.painter().rect_filled(rect, radius::same(radius::ROW), fill);
                }
                ui.painter().text(
                    rect.left_center() + egui::vec2(8.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    format!("{}  {line}", ph::CLOCK_COUNTER_CLOCKWISE),
                    egui::FontId::monospace(12.5),
                    if current { p.text_primary } else { p.text_secondary },
                );
                let resp = resp.on_hover_text(line);
                if resp.double_clicked() {
                    self.text = line.clone();
                    run_now = true;
                } else if resp.clicked() {
                    self.text = line.clone();
                    self.focus = true;
                }
            }
        }
        if elevation_available() {
            ui.add_space(10.0);
            ui.checkbox(&mut self.elevated, tr!("system-run-elevated"));
        }
        let (ok, cancel) = footer(ui, tr!("system-run-open"), tr!("common-cancel"));
        if (ok || enter || run_now) && !self.text.trim().is_empty() {
            self.run(ctx);
            return false;
        }
        !cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_steps_up_and_down() {
        let mut d = RunDialog::new(false, vec!["a".into(), "b".into(), "c".into()]);
        assert_eq!(d.text, "a", "starts on the last line run");
        d.step(true);
        assert_eq!(d.text, "b", "the first Up skips the line already shown");
        d.step(true);
        d.step(true);
        assert_eq!(d.text, "c", "stops at the oldest");
        d.step(false);
        assert_eq!(d.text, "b");
        d.step(false);
        d.step(false);
        assert_eq!(d.text, "", "Down past the newest clears the field");
        let mut empty = RunDialog::new(true, vec![]);
        empty.step(true);
        assert_eq!(empty.text, "");
        assert_eq!(empty.elevated, elevation_available());
    }
}
