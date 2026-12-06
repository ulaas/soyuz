//! Bodies of the non-conflict job prompts: error (Retry / Skip / Skip all / Abort), not
//! enough space, trash unsupported (offer permanent delete), read-only item and archive
//! password, for a [`PromptModel`] (drawn by `super::conflict::show`).

use egui::{Align, Key, Layout, Margin, RichText, Sense, TextEdit, Ui, vec2};
use soyuz_core::{ErrorAction, format_size};
use soyuz_jobs::kinds::extract::ARCHIVE_LIMIT_OP;
use soyuz_jobs::{JobPrompt, PromptResponse};

use crate::models::dialogs::{PromptAnswer as Answer, PromptModel};
use crate::theme::Palette;
use crate::theme::icons::ph;
use crate::ui::widgets::{Btn, pill_button};

/// Display name for the messages (they add the quotes themselves).
fn name(p: &std::path::Path) -> String {
    crate::ui::widgets::shown_name(&soyuz_core::entry::display_name(p))
}

/// Path line in a sunken box.
fn path_box(ui: &mut Ui, path: &std::path::Path, p: &Palette) {
    egui::Frame::new()
        .fill(p.bg_sunken)
        .corner_radius(crate::theme::tokens::radius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(soyuz_fs::strip_verbatim(path).display().to_string())
                    .font(crate::theme::font::mono(11.5))
                    .color(p.text_secondary),
            );
        });
}

pub(crate) fn body(ui: &mut Ui, prompt: &JobPrompt, d: &mut PromptModel, p: &Palette) -> Option<Answer> {
    let mut out = None;
    match prompt {
        JobPrompt::Error { path, error, .. } if error.op == ARCHIVE_LIMIT_OP => {
            // Decompression-bomb guard: Continue lifts the limit, Abort (default) stops.
            ui.label(RichText::new(tr!("dialogs-prompt-archive-limit", name = name(path))).color(p.text_primary));
            ui.add_space(4.0);
            if !error.message.is_empty() {
                ui.label(RichText::new(&error.message).font(crate::theme::font::ui(12.0)).color(p.warning));
            }
            ui.label(
                RichText::new(tr!("dialogs-prompt-archive-limit-hint"))
                    .font(crate::theme::font::ui(11.5))
                    .color(p.text_tertiary),
            );
            ui.add_space(8.0);
            path_box(ui, path, p);
            ui.add_space(16.0);
            let respond = |a| Some(Answer::Respond(PromptResponse::Error { action: a, apply_to_all: false }));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if pill_button(ui, None, tr!("dialogs-prompt-abort"), Btn::Primary)
                    .on_hover_text(tr!("dialogs-prompt-abort-extract-tip"))
                    .clicked()
                {
                    out = respond(ErrorAction::Abort);
                }
                if pill_button(ui, None, tr!("dialogs-prompt-continue"), Btn::Secondary)
                    .on_hover_text(tr!("dialogs-prompt-continue-tip"))
                    .clicked()
                {
                    out = respond(ErrorAction::Skip);
                }
            });
            if out.is_none() && super::enter_default(ui) {
                out = respond(ErrorAction::Abort);
            }
        }
        JobPrompt::Error { path, error, retryable, in_use, .. } => {
            ui.label(RichText::new(tr!("dialogs-prompt-error", name = name(path))).color(p.text_primary));
            ui.add_space(4.0);
            if let (Some(u), Some(title)) = (in_use, d.in_use_title()) {
                // Who keeps it in use says more than the system's "access is denied".
                ui.label(RichText::new(title).color(p.danger));
                let lines = d.in_use_lines();
                // One program is named by the headline already: only what it has open.
                let several = lines.len() > 1;
                if several || lines.iter().any(|(_, what)| !what.is_empty()) {
                    ui.add_space(2.0);
                    for (who, what) in &lines {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if several {
                                ui.label(
                                    RichText::new(crate::ui::widgets::shown_name(who))
                                        .font(crate::theme::font::ui(12.0))
                                        .color(p.text_primary),
                                );
                            }
                            if !what.is_empty() {
                                ui.label(
                                    RichText::new(crate::ui::widgets::shown_name(what))
                                        .font(crate::theme::font::mono(11.5))
                                        .color(p.text_secondary),
                                );
                            }
                        });
                    }
                }
                if u.still_open {
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(tr!("dialogs-prompt-still-open"))
                            .font(crate::theme::font::ui(12.0))
                            .color(p.warning),
                    );
                }
                ui.add_space(2.0);
                let hint =
                    if u.complete { tr!("dialogs-prompt-in-use-hint") } else { tr!("dialogs-prompt-in-use-partial") };
                ui.label(RichText::new(hint).font(crate::theme::font::ui(11.5)).color(p.text_tertiary));
            } else {
                ui.label(RichText::new(capitalize(error.kind.describe())).color(p.danger));
                if let Some(detail) = d.error_detail() {
                    ui.label(RichText::new(detail).font(crate::theme::font::ui(12.0)).color(p.text_secondary));
                }
            }
            ui.add_space(8.0);
            path_box(ui, path, p);
            if let (Some(close), end) = d.close_labels() {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if pill_button(ui, None, &close, Btn::Secondary)
                        .on_hover_text(tr!("dialogs-prompt-close-tip"))
                        .clicked()
                    {
                        out = Some(d.close_programs());
                    }
                    if let Some(end) = end
                        && pill_button(ui, None, &end, Btn::Danger)
                            .on_hover_text(tr!("dialogs-prompt-end-tip"))
                            .clicked()
                    {
                        // The first click only asks to confirm.
                        out = d.end_programs();
                    }
                });
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if pill_button(ui, None, tr!("dialogs-prompt-abort"), Btn::Ghost)
                    .on_hover_text(tr!("dialogs-prompt-abort-tip"))
                    .clicked()
                {
                    out = Some(Answer::Respond(PromptResponse::Error {
                        action: ErrorAction::Abort,
                        apply_to_all: false,
                    }));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let respond = |a| Some(Answer::Respond(PromptResponse::Error { action: a, apply_to_all: false }));
                    // Right to left: the default (Retry, or Skip) is rightmost; "Retry as
                    // administrator" sits just before it and is never the default.
                    let primary = if *retryable {
                        (tr!("common-retry"), ErrorAction::Retry)
                    } else {
                        (tr!("common-skip"), ErrorAction::Skip)
                    };
                    if pill_button(ui, None, primary.0, Btn::Primary).clicked() {
                        out = respond(primary.1);
                    }
                    if d.can_elevate()
                        && pill_button(ui, Some(ph::SHIELD), tr!("dialogs-prompt-elevate"), Btn::Secondary)
                            .on_hover_text(d.elevate_tip())
                            .clicked()
                    {
                        out = d.elevate();
                    }
                    if *retryable && pill_button(ui, None, tr!("common-skip"), Btn::Secondary).clicked() {
                        out = respond(ErrorAction::Skip);
                    }
                    if pill_button(ui, None, tr!("dialogs-prompt-skip-all"), Btn::Secondary)
                        .on_hover_text(tr!("dialogs-prompt-skip-all-tip"))
                        .clicked()
                    {
                        out = respond(ErrorAction::SkipAll);
                    }
                });
            });
            if out.is_none() && super::enter_default(ui) {
                let a = if *retryable { ErrorAction::Retry } else { ErrorAction::Skip };
                out = Some(Answer::Respond(PromptResponse::Error { action: a, apply_to_all: false }));
            }
        }
        JobPrompt::NotEnoughSpace { needed, free, dest } => {
            ui.label(
                RichText::new(tr!(
                    "dialogs-prompt-space",
                    name = name(dest),
                    needed = format_size(*needed, d.size_style),
                    free = format_size(*free, d.size_style)
                ))
                .color(p.text_primary),
            );
            ui.add_space(10.0);
            // Needed vs free bar.
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
            ui.painter().rect_filled(r, crate::theme::tokens::radius::same(4), p.bg_sunken);
            let frac = if *needed == 0 { 1.0 } else { (*free as f32 / *needed as f32).clamp(0.0, 1.0) };
            let mut fr = r;
            fr.set_width((r.width() * frac).max(4.0));
            ui.painter().rect_filled(fr, crate::theme::tokens::radius::same(4), p.warning);
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr!("dialogs-prompt-space-hint"))
                    .font(crate::theme::font::ui(11.5))
                    .color(p.text_tertiary),
            );
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if pill_button(ui, None, tr!("dialogs-prompt-continue-anyway"), Btn::Primary).clicked() {
                    out = Some(Answer::Respond(PromptResponse::Space { proceed: true }));
                }
                if pill_button(ui, None, tr!("dialogs-prompt-cancel-op"), Btn::Secondary).clicked() {
                    out = Some(Answer::Respond(PromptResponse::Space { proceed: false }));
                }
            });
        }
        JobPrompt::TrashUnsupported { path, reason } => {
            ui.label(RichText::new(tr!("dialogs-prompt-trash", name = name(path))).color(p.text_primary));
            if !reason.is_empty() {
                ui.label(RichText::new(reason).font(crate::theme::font::ui(12.0)).color(p.text_secondary));
            }
            ui.add_space(6.0);
            ui.label(RichText::new(tr!("dialogs-prompt-trash-permanent")).color(p.danger));
            ui.add_space(10.0);
            ui.checkbox(&mut d.apply_all, tr!("dialogs-prompt-apply-all-items"));
            ui.add_space(14.0);
            let all = d.apply_all;
            ui.horizontal(|ui| {
                if pill_button(ui, None, tr!("dialogs-prompt-cancel-op"), Btn::Ghost).clicked() {
                    out = Some(Answer::CancelJob);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if pill_button(ui, None, tr!("dialogs-prompt-delete-permanently"), Btn::Danger).clicked() {
                        out = Some(Answer::Respond(PromptResponse::TrashUnsupported {
                            permanent: true,
                            apply_to_all: all,
                        }));
                    }
                    if pill_button(ui, None, tr!("common-skip"), Btn::Secondary).clicked() {
                        out = Some(Answer::Respond(PromptResponse::TrashUnsupported {
                            permanent: false,
                            apply_to_all: all,
                        }));
                    }
                });
            });
        }
        JobPrompt::ReadOnlyItem { path } => {
            ui.label(RichText::new(tr!("dialogs-prompt-read-only", name = name(path))).color(p.text_primary));
            ui.label(RichText::new(tr!("dialogs-prompt-read-only-ask")).color(p.text_secondary));
            ui.add_space(8.0);
            path_box(ui, path, p);
            ui.add_space(10.0);
            ui.checkbox(&mut d.apply_all, tr!("dialogs-prompt-apply-all-read-only"));
            ui.add_space(14.0);
            let all = d.apply_all;
            ui.horizontal(|ui| {
                if pill_button(ui, None, tr!("dialogs-prompt-cancel-op"), Btn::Ghost).clicked() {
                    out = Some(Answer::CancelJob);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if pill_button(ui, None, tr!("dialogs-prompt-change-anyway"), Btn::Danger).clicked() {
                        out = Some(Answer::Respond(PromptResponse::ReadOnly { force: true, apply_to_all: all }));
                    }
                    if pill_button(ui, None, tr!("common-skip"), Btn::Secondary).clicked() {
                        out = Some(Answer::Respond(PromptResponse::ReadOnly { force: false, apply_to_all: all }));
                    }
                });
            });
        }
        JobPrompt::Password { archive, wrong } => {
            ui.label(RichText::new(tr!("dialogs-prompt-encrypted", name = name(archive))).color(p.text_primary));
            if *wrong {
                ui.label(RichText::new(tr!("dialogs-prompt-wrong-password")).color(p.danger));
            }
            ui.add_space(8.0);
            let r = ui.add(
                TextEdit::singleline(&mut d.password)
                    .password(true)
                    .hint_text(tr!("dialogs-prompt-password"))
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 7)),
            );
            if d.focus_password {
                r.request_focus();
                d.focus_password = false;
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if (pill_button(ui, None, tr!("dialogs-prompt-unlock"), Btn::Primary).clicked() || enter)
                    && !d.password.is_empty()
                {
                    out = Some(Answer::Respond(PromptResponse::Password(Some(d.password.clone()))));
                }
                if pill_button(ui, None, tr!("common-cancel"), Btn::Secondary).clicked() {
                    out = Some(Answer::Respond(PromptResponse::Password(None)));
                }
            });
        }
        JobPrompt::Conflict(_) => {}
    }
    out
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
