//! Contextual actions for a single local directory. Keep the same commands in
//! the overflow menu when the window is too narrow for their shortcuts.
use crate::app::SoyuzApp;
use crate::cmd::Cmd;
use crate::state::pane::ListingStatus;
use crate::theme::{
    font::semibold,
    icons::{self, ph},
    palette,
};
use crate::ui::widgets::{self, Btn};
use egui::{Align, Align2, Layout, Rect, Ui, UiBuilder, pos2, vec2};
use soyuz_core::{Location, config::Action};

pub fn show(ui: &mut Ui, area: Rect, app: &mut SoyuzApp) -> Rect {
    let pane = app.core.ws.pane();
    let Location::Dir(path) = &pane.location else { return area };
    let height = crate::theme::font::grow(52.0);
    if !app.core.config.layout.folder_bar
        || crate::models::focus_mode::active(&app.core)
        || area.height() < height + 190.0
        || area.width() < 310.0
        || !matches!(pane.status, ListingStatus::Ready | ListingStatus::Loading { .. })
    {
        return area;
    }
    let bar = Rect::from_min_size(area.min, vec2(area.width(), height)).shrink2(vec2(6.0, 0.0));
    let p = palette(ui.ctx());
    let n = pane.selection_stats().0;
    let tools = if n == 0 {
        [
            (Action::NewFolder, ph::FOLDER_PLUS, tr!("app-ctx-new-folder")),
            (Action::NewFile, ph::FILE_PLUS, tr!("app-ctx-new-file")),
            (Action::Paste, ph::CLIPBOARD, tr!("app-ctx-paste")),
            (Action::OpenTerminalHere, ph::TERMINAL_WINDOW, tr!("app-ctx-open-terminal-here")),
            (Action::SelectAll, ph::CHECKS, tr!("app-ctx-select-all")),
        ]
    } else {
        [
            (Action::Copy, ph::COPY, tr!("app-ctx-copy")),
            (Action::Cut, ph::SCISSORS, tr!("app-ctx-cut")),
            (Action::Rename, ph::PENCIL_SIMPLE, tr!("app-ctx-rename")),
            (Action::QuickLook, ph::EYE, tr!("action-quick-look")),
            (Action::CopyPath, ph::LINK, tr!("app-ctx-copy-path")),
        ]
    };
    let mut row = ui.new_child(
        UiBuilder::new().id_salt(("folder_bar", pane.id.0)).max_rect(bar).layout(Layout::right_to_left(Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 4.0;
    let more = widgets::icon_button(&mut row, ph::DOTS_THREE, tr!("app-ctx-more"), true);
    let favorite = app.core.ui.sidebar.favorites.iter().any(|f| f.path == *path);
    let star = if favorite { tr!("app-sidebar-remove-favorite") } else { tr!("app-ctx-add-to-favorites") };
    let toggle = || if favorite { Cmd::RemoveFavorite(path.clone()) } else { Cmd::AddFavorite(path.clone()) };
    crate::ui::native::popup::Menu::menu(&more).align(egui::RectAlign::BOTTOM_END).show(|ui| {
        ui.set_width(250.0);
        for (action, icon, label) in &tools {
            let key = crate::keys::chord_label(&app.core.keymap, action);
            if widgets::menu_item(ui, Some(icon), label, key.as_deref(), true).clicked() {
                app.core.cmds.push(Cmd::PaneAction(pane.id, action.clone()));
                ui.close();
            }
        }
        widgets::menu_separator(ui);
        if widgets::menu_item(ui, Some(ph::LINK), tr!("app-ctx-copy-folder-path"), None, true).clicked() {
            app.core.cmds.push(Cmd::CopyText(pane.location.display()));
            ui.close();
        }
        if widgets::menu_item(ui, Some(ph::STAR), star, None, true).clicked() {
            app.core.cmds.push(toggle());
            ui.close();
        }
    });
    let primary = widgets::pill_width(&row, tools[0].2) + 26.0;
    let reserve = primary + 220.0;
    if row.available_width() > reserve + 50.0 {
        if widgets::icon_toggle(&mut row, ph::STAR, star, true, favorite).clicked() {
            app.core.cmds.push(toggle());
        }
        row.add_space(6.0);
    }
    let extra = (((row.available_width() - reserve) / 38.0) as usize).min(tools.len() - 1);
    for (action, icon, label) in tools[1..=extra].iter().rev() {
        if widgets::icon_button(&mut row, icon, label, true).clicked() {
            app.core.cmds.push(Cmd::PaneAction(pane.id, action.clone()));
        }
    }
    let (action, icon, label) = &tools[0];
    let button = if row.available_width() > primary + 175.0 {
        widgets::pill_button(&mut row, Some(icon), label, Btn::Primary)
    } else {
        widgets::icon_button(&mut row, icon, label, true)
    };
    if button.clicked() {
        app.core.cmds.push(Cmd::PaneAction(pane.id, action.clone()));
    }

    let painter = ui.painter_at(bar);
    let cy = bar.center().y;
    let color = crate::ui::looks::folder_color_of(path, &p).unwrap_or(p.glyph_folder);
    painter.text(pos2(bar.left() + 14.0, cy), Align2::CENTER_CENTER, ph::FOLDER_OPEN, icons::font_fill(25.0), color);
    let left = bar.left() + 36.0;
    let room = (button.rect.left() - left - 14.0).max(0.0);
    let count = if n == 0 {
        tr!("app-status-items", count = pane.visible.len())
    } else {
        tr!("app-status-selected", count = n)
    };
    let ink = if n == 0 { p.text_secondary } else { p.accent };
    let badge = painter.layout_no_wrap(count, semibold(11.5), ink);
    let width = badge.size().x + 16.0;
    let show_count = room > width + 110.0;
    let title = crate::state::crumbs::location_title(&pane.location);
    let g = widgets::fit::ends(
        &painter,
        &title,
        semibold(18.0),
        p.text_primary,
        room - if show_count { width + 12.0 } else { 0.0 },
    )
    .galley;
    let x = left + g.size().x + 12.0;
    painter.galley(pos2(left, cy - g.size().y / 2.0), g, p.text_primary);
    if show_count {
        let rect = Rect::from_min_size(pos2(x, cy - badge.size().y / 2.0 - 3.0), badge.size() + vec2(16.0, 6.0));
        painter.rect_filled(
            rect,
            crate::theme::tokens::radius::same(10),
            if n == 0 { p.bg_surface2 } else { p.accent_subtle },
        );
        painter.galley(rect.min + vec2(8.0, 3.0), badge, ink);
    }
    Rect::from_min_max(area.min + vec2(0.0, height), area.max)
}
