//! Settings → Terminal → External terminal: the program "Open external terminal here"
//! starts (`[terminal] external`: the system's own, a detected terminal or any program)
//! and its arguments (`[terminal] external_args`).

use egui::Ui;
use soyuz_core::config::Terminal;

use super::widgets::{code, dd, group, text_choice};
use crate::services::terminals;
use crate::theme::icons::ph;

/// What "System default" tries, shown next to it.
fn auto_hint() -> &'static str {
    if cfg!(windows) {
        "Windows Terminal → PowerShell"
    } else if cfg!(target_os = "macos") {
        "Terminal.app"
    } else {
        "xdg-terminal-exec → $TERMINAL"
    }
}

/// The card; returns whether anything was drawn.
pub(super) fn card(ui: &mut Ui, q: &str, ctx: &str, t: &mut Terminal) -> bool {
    group(ui, q, ctx, tr!("settings-terminal-external-group"), |r| {
        r.row_kw(
            tr!("settings-terminal-external"),
            tr!("settings-terminal-external-desc"),
            "external terminal emulator wt windows terminal wezterm alacritty beacon konsole ghostty kitty open here",
            |ui| program_choice(ui, &mut t.external),
        );
        r.adv().row_kw(
            tr!("settings-terminal-external-args"),
            tr!("settings-terminal-external-args-desc"),
            "external terminal arguments working directory dir",
            |ui| {
                let mut s = crate::commands::join_args(&t.external_args);
                if code(ui, &mut s, "--cwd {dir}", 220.0).changed() {
                    t.external_args = crate::commands::split_args(&s);
                }
            },
        );
    })
}

/// `[terminal] external`: the system's own, the detected terminals, or a custom program.
fn program_choice(ui: &mut Ui, external: &mut String) {
    let c = ui.ctx().clone();
    let found = terminals::detected(move || c.request_repaint());
    let list = found.unwrap_or_default();
    let is_auto = external.trim().is_empty() || external.trim().eq_ignore_ascii_case("auto");
    // "" = the system's own, else a detected entry's program, else the typed program.
    let mut value = if is_auto {
        String::new()
    } else {
        terminals::matching(list, external).map_or_else(|| external.clone(), |t| t.program.clone())
    };
    let mut items = vec![
        dd::Item::new(String::new(), tr!("settings-terminal-external-auto"))
            .secondary(auto_hint())
            .icon(ph::MAGIC_WAND),
    ];
    let detected = tr!("settings-terminal-detected");
    for t in list {
        items.push(
            dd::Item::new(t.program.clone(), t.label.clone())
                .secondary(t.path.display().to_string())
                .icon(ph::TERMINAL_WINDOW)
                .group(detected),
        );
    }
    if found.is_none() {
        items.push(
            dd::Item::new("?".to_string(), tr!("settings-terminal-external-detecting"))
                .group(detected)
                .disabled(Some(tr!("settings-terminal-external-detecting").to_string())),
        );
    }
    let before = value.clone();
    let hint = if cfg!(windows) { r"wt, C:\…\terminal.exe" } else { "kitty, /usr/bin/foot" };
    if text_choice(ui, "terminal_external", &mut value, &items, 200.0, hint) || value != before {
        *external = value;
    }
}
