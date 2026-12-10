//! "This PC": volume cards with free-space bars and, when known, the drive's health
//! (`models::disk_health`: a coloured dot and a line; every figure in the tooltip).
//!
//! A click selects a card, a double click (or Enter) opens the drive; `[sidebar]
//! drive_single_click_opens` brings back opening on one click. The arrow keys move the
//! selection ([`handle_keys`]). Under the cards, the selected drive's details panel
//! (`[sidebar] drive_details`, `models::drive_details`, drawn in [`super::computer_details`])
//! and an Eject button for removable drives; removable cards also get a small eject icon.

use egui::{Align2, Key, Modifiers, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use soyuz_core::config::MiddleClick;
use soyuz_core::{Location, SizeStyle, format_size};
use soyuz_fs::{VolumeInfo, VolumeKind};

use super::ViewCtx;
use crate::cmd::Cmd;
use crate::models::{disk_health, drive_details};
use crate::state::pane::{Pane, PaneId};
use crate::theme::font::semibold;
use crate::theme::tokens::radius;
use crate::theme::{icons as ticons, icons::ph, palette};
use crate::ui::widgets::{focus_ring, spinner, trunc_galley, usage_bar};

pub fn volume_glyph(v: &VolumeInfo) -> &'static str {
    match v.kind {
        VolumeKind::Removable => ph::USB,
        VolumeKind::Network => ph::GLOBE,
        VolumeKind::Optical => ph::DISC,
        _ => ph::HARD_DRIVE,
    }
}

pub use soyuz_appcore::services::places::{volume_kind_label, volume_label};

/// Where the cards' column count of a pane is kept between frames (the arrow keys move a
/// row up / down by it).
fn cols_id(pane: PaneId) -> egui::Id {
    egui::Id::unique(("soyuz.computer.cols", pane.0))
}

fn open(cmds: &mut Vec<Cmd>, pane: PaneId, vol: &VolumeInfo) {
    cmds.push(Cmd::FocusPane(pane));
    cmds.push(Cmd::Navigate { pane, location: Location::Dir(vol.mount.clone()), select: None });
}

pub fn show(ui: &mut Ui, rect: Rect, pane: &mut Pane, v: &mut ViewCtx<'_>) {
    let p = palette(ui.ctx());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(20.0, 16.0))));
    let selected = drive_details::selected(pane.id);
    let panel_on = v.config.sidebar.drive_details;
    let click_opens = drive_details::click_opens(&v.config.sidebar);
    // The page's background: the system's tools (cards drawn on top take their own clicks).
    let bg = ui.interact(rect, egui::Id::unique(("soyuz.computer.bg", pane.id.0)), Sense::click());
    ScrollArea::vertical().id_salt(("soyuz.computer", pane.id.0)).auto_shrink([false, false]).show(&mut child, |ui| {
        ui.label(egui::RichText::new(tr!("views-computer-title")).font(semibold(15.0)).color(p.text_primary));
        ui.add_space(12.0);
        // Cards grow a line once a drive's health is known.
        let health_on =
            v.volumes.iter().any(|vol| disk_health::get(&vol.mount).is_some() || disk_health::stuck(&vol.mount));
        let card = vec2(280.0, if health_on { 96.0 } else { 78.0 });
        let cols = ((ui.available_width() + 12.0) / (card.x + 12.0)).floor().max(1.0) as usize;
        ui.ctx().data_mut(|d| d.insert_temp(cols_id(pane.id), cols));
        for row in v.volumes.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for vol in row {
                    card_ui(ui, card, pane.id, vol, selected.as_deref() == Some(vol.mount.as_path()), click_opens, v);
                }
            });
            ui.add_space(12.0);
        }
        if v.volumes.is_empty() {
            ui.label(egui::RichText::new(tr!("views-computer-looking")).color(p.text_tertiary));
        } else if panel_on {
            ui.add_space(4.0);
            match selected.as_ref().and_then(|m| v.volumes.iter().find(|vol| vol.mount == *m)) {
                Some(vol) => super::computer_details::panel(ui, vol, v.cmds),
                None => super::computer_details::hint(ui),
            }
        }
    });
    if v.config.open.system_tools {
        let (cfg, keymap, id) = (v.config, v.keymap, pane.id);
        let cmds = &mut *v.cmds;
        crate::ui::native::popup::context_menu(&bg, |ui| {
            ui.set_width(250.0);
            crate::ui::context_menu::draw_entries(ui, crate::models::system_tools::menu(cfg, keymap, id, false), cmds);
        });
    }
}

fn card_ui(
    ui: &mut Ui,
    card: egui::Vec2,
    pane: PaneId,
    vol: &VolumeInfo,
    is_selected: bool,
    click_opens: bool,
    v: &mut ViewCtx<'_>,
) {
    let p = palette(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(card, Sense::click());
    crate::ui::a11y::toggle(&resp, &volume_label(vol), is_selected);
    let hover = resp.hovered();
    let corner = crate::theme::tokens::radius::same(radius::CARD);
    let fill = if is_selected {
        p.accent_subtle
    } else if hover {
        p.bg_surface2
    } else {
        p.bg_window
    };
    ui.painter().rect_filled(r, corner, fill);
    let stroke = if is_selected {
        Stroke::new(1.0, p.accent)
    } else {
        Stroke::new(1.0, if hover { p.border_strong } else { p.border_subtle })
    };
    ui.painter().rect_stroke(r, corner, stroke, StrokeKind::Inside);
    if is_selected && v.focused && v.list_focus {
        focus_ring(ui, r);
    }
    let icon_r = Rect::from_min_size(r.min + vec2(14.0, 17.0), vec2(44.0, 44.0));
    ui.painter().rect_filled(icon_r, crate::theme::tokens::radius::same(10), p.info.gamma_multiply(0.12));
    ui.painter().text(icon_r.center(), Align2::CENTER_CENTER, volume_glyph(vol), ticons::font_fill(24.0), p.info);
    let tx = icon_r.right() + 12.0;
    // Removable drives: a small eject button at the top right.
    let ejectable = drive_details::ejectable(&vol.mount);
    let label_room = r.right() - tx - if ejectable { 36.0 } else { 12.0 };
    let label = trunc_galley(ui.painter(), &volume_label(vol), semibold(13.0), p.text_primary, label_room);
    ui.painter().galley(pos2(tx, r.top() + 14.0), label, p.text_primary);
    let mut eject_hit = false;
    if ejectable {
        let br = Rect::from_center_size(pos2(r.right() - 20.0, r.top() + 21.0), vec2(24.0, 24.0));
        let er = ui.interact(br, resp.id.with("eject"), Sense::click());
        if drive_details::ejecting(&vol.mount) {
            spinner(ui, br.center(), 6.0, p.accent);
        } else {
            if er.hovered() {
                ui.painter().rect_filled(br, crate::theme::tokens::radius::same(radius::CONTROL), p.bg_surface3);
            }
            let color = if er.hovered() { p.text_primary } else { p.text_secondary };
            ui.painter().text(br.center(), Align2::CENTER_CENTER, ph::EJECT_SIMPLE, ticons::font(14.0), color);
            crate::ui::a11y::button(&er, tr!("app-device-eject"));
            let er = er.on_hover_text(tr!("app-device-eject"));
            if er.clicked() {
                eject_hit = true;
                v.cmds.push(drive_details::eject_cmd(vol));
            }
        }
    }
    if vol.total > 0 {
        let used = 1.0 - vol.free as f32 / vol.total as f32;
        let bar = Rect::from_min_size(pos2(tx, r.top() + 38.0), vec2(r.right() - tx - 14.0, 5.0));
        usage_bar(ui, &p, bar, used);
        let text = tr!(
            "views-computer-free-of",
            free = format_size(vol.free, SizeStyle::Decimal),
            total = format_size(vol.total, SizeStyle::Decimal)
        );
        ui.painter().text(
            pos2(tx, r.top() + 56.0),
            Align2::LEFT_CENTER,
            text,
            crate::theme::font::ui(11.5),
            p.text_secondary,
        );
    } else {
        let kind = if vol.fs.is_empty() { tr!("views-computer-drive").to_string() } else { vol.fs.clone() };
        ui.painter().text(
            pos2(tx, r.top() + 46.0),
            Align2::LEFT_CENTER,
            kind,
            crate::theme::font::ui(11.5),
            p.text_secondary,
        );
    }
    let mut resp = resp;
    if let Some(drives) = disk_health::get(&vol.mount) {
        let color = match disk_health::verdict(&drives) {
            soyuz_fs::health::Verdict::Good => p.success,
            soyuz_fs::health::Verdict::Warning => p.warning,
            soyuz_fs::health::Verdict::Failing => p.danger,
        };
        let y = r.top() + 76.0;
        ui.painter().circle_filled(pos2(tx + 3.5, y), 3.5, color);
        let line = trunc_galley(
            ui.painter(),
            &disk_health::summary(&drives),
            crate::theme::font::ui(11.5),
            p.text_secondary,
            r.right() - tx - 26.0,
        );
        ui.painter().galley(pos2(tx + 12.0, y - line.size().y / 2.0), line, p.text_secondary);
        resp = resp.on_hover_text(disk_health::details(&drives).join("\n"));
    } else if disk_health::stuck(&vol.mount) {
        // The health query has not answered: a failing or hung drive.
        let y = r.top() + 76.0;
        ui.painter().circle_filled(pos2(tx + 3.5, y), 3.5, p.warning);
        let line = trunc_galley(
            ui.painter(),
            tr!("views-health-not-responding"),
            crate::theme::font::ui(11.5),
            p.text_secondary,
            r.right() - tx - 26.0,
        );
        ui.painter().galley(pos2(tx + 12.0, y - line.size().y / 2.0), line, p.text_secondary);
    }
    if !eject_hit {
        if resp.double_clicked() || (resp.clicked() && click_opens) {
            open(v.cmds, pane, vol);
        } else if resp.clicked() || resp.secondary_clicked() {
            v.cmds.push(Cmd::FocusPane(pane));
            drive_details::select(pane, Some(vol.mount.clone()));
        }
        if resp.middle_clicked() {
            let location = Location::Dir(vol.mount.clone());
            match v.config.behaviour.middle_click {
                MiddleClick::NewTab => v.cmds.push(Cmd::OpenInNewTab { location, activate: false }),
                MiddleClick::OtherPane => v.cmds.push(Cmd::OpenInOtherPane(location)),
                MiddleClick::Nothing => {}
            }
        }
    }
    let cmds = &mut *v.cmds;
    crate::ui::native::popup::context_menu(&resp, |ui| {
        ui.set_width(230.0);
        crate::ui::context_menu::draw_entries(ui, drive_details::card_menu(pane, vol, None), cmds);
    });
}

/// The keys of a focused This PC pane: the arrows (and Home / End) move the selection,
/// Enter opens the selected drive. Runs before the key map, like the monitor's keys.
pub fn handle_keys(app: &mut crate::app::SoyuzApp, ctx: &egui::Context) {
    let core = &mut app.core;
    if core.ui.focus != crate::core::Focus::List || egui::Popup::is_any_open(ctx) {
        return;
    }
    let pane = core.ws.pane();
    if !matches!(pane.location, Location::Computer) {
        return;
    }
    let id = pane.id;
    let vols = crate::services::places::drive_volumes(&core.ui.volumes, &core.ui.cloud).into_owned();
    if vols.is_empty() {
        return;
    }
    let cols = ctx.data(|d| d.get_temp::<usize>(cols_id(id))).unwrap_or(1).max(1) as isize;
    let k = |key: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    // Every press of the frame (a key held down, or fast typing, gives several).
    loop {
        let step = if k(Key::ArrowRight) {
            Some(1)
        } else if k(Key::ArrowLeft) {
            Some(-1)
        } else if k(Key::ArrowDown) {
            Some(cols)
        } else if k(Key::ArrowUp) {
            Some(-cols)
        } else if k(Key::Home) {
            Some(isize::MIN)
        } else if k(Key::End) {
            Some(isize::MAX)
        } else {
            None
        };
        match step {
            Some(s) => {
                drive_details::move_selection(id, &vols, s);
                ctx.request_repaint();
            }
            None => break,
        }
    }
    if k(Key::Enter)
        && let Some(i) = drive_details::selected_index(id, &vols)
    {
        open(&mut core.cmds, id, &vols[i]);
    }
}
