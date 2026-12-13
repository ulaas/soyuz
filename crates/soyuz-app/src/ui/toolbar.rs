//! Toolbar above the panes: back / forward (right-click for history) / up, the
//! omnibar, the live filter, and the view / sort / dual-pane controls. Acts on the
//! focused pane.

use egui::{
    Align2, Frame, Id, Key, Margin, Panel, Popup, Rect, RectAlign, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder,
    pos2, vec2,
};
use soyuz_core::config::Action;
use soyuz_core::{Location, ViewMode};

use crate::app::SoyuzApp;
use crate::cmd::Cmd;
use crate::keys::chord_label;
use crate::services::search::KindFilter;
use crate::theme::tokens::{Rail, radius, size};
use crate::theme::{icons, icons::ph, palette};
use crate::ui::breadcrumb::{self, OmnibarCtx};
use crate::ui::context_menu::{group_items, sort_items, view_mode_items};
use crate::ui::views::computer::volume_label;
use crate::ui::widgets::{menu_caption, menu_check, menu_item, menu_separator, rail_button, submenu};

/// The filter field's width, and the least it shrinks to (default text size).
const FILTER_W: f32 = 210.0;
const FILTER_MIN: f32 = 110.0;
/// What the path field keeps before the filter folds (default text size).
const OMNI_MIN: f32 = 120.0;
/// Narrower than this the path field shows nothing useful, so it is not drawn.
const OMNI_DRAWN: f32 = 48.0;
const FILTER_GAP: f32 = 8.0;
/// The toolbar's buttons on the right: settings, system monitor, panes, preview, search, palette,
/// sort, view.
const RIGHT_BUTTONS: f32 = 8.0;

/// The filter field's width in `middle` points shared with the path field, or `None` when it
/// folds into a button. A filter in use stays a field, whatever it costs the path.
fn filter_width(middle: f32, omni_min: f32, min: f32, max: f32, in_use: bool) -> Option<f32> {
    let spare = middle - omni_min - FILTER_GAP;
    if spare >= min {
        Some(spare.min(max))
    } else if in_use {
        Some(min.min(middle).max(0.0))
    } else {
        None
    }
}

fn tip(app: &SoyuzApp, label: &str, action: &Action) -> String {
    match chord_label(&app.core.keymap, action) {
        Some(k) => format!("{label}  ({k})"),
        None => label.to_string(),
    }
}

pub fn show(root: &mut Ui, app: &mut SoyuzApp) {
    let p = palette(root.ctx());
    Panel::top("soyuz.toolbar")
        .exact_size(crate::theme::font::height(size::TOOLBAR, 13.0))
        .show_separator_line(false)
        .frame(Frame::new().fill(p.bg_window).inner_margin(Margin { left: 6, right: 8, top: 4, bottom: 4 }))
        .show(root, |ui| {
            let full = ui.available_rect_before_wrap();
            let pane_id = app.core.ws.pane().id;
            let (can_back, can_fwd, can_up) = {
                let pane = app.core.ws.pane();
                (pane.history.can_back(), pane.history.can_forward(), pane.location.parent().is_some())
            };
            // Navigation buttons (larger in touch mode).
            let bsz = (ui.spacing().interact_size.y + 6.0).max(30.0);
            let mut x = full.left();
            let nav = |ui: &mut Ui, x: &mut f32, glyph: &str, tip: String, enabled: bool| {
                let r = Rect::from_min_size(pos2(*x, full.center().y - bsz / 2.0), vec2(bsz, bsz));
                *x += bsz + 2.0;
                ui.scope_builder(UiBuilder::new().max_rect(r), |ui| rail_button(ui, glyph, &tip, enabled, false)).inner
            };
            let back = nav(ui, &mut x, ph::ARROW_LEFT, tip(app, tr!("app-toolbar-back"), &Action::Back), can_back);
            let fwd = nav(ui, &mut x, ph::ARROW_RIGHT, tip(app, tr!("app-toolbar-forward"), &Action::Forward), can_fwd);
            let up = nav(ui, &mut x, ph::ARROW_UP, tip(app, tr!("app-toolbar-up"), &Action::Up), can_up);
            if back.clicked() {
                app.core.cmds.push(Cmd::PaneAction(pane_id, Action::Back));
            }
            if fwd.clicked() {
                app.core.cmds.push(Cmd::PaneAction(pane_id, Action::Forward));
            }
            if up.clicked() {
                app.core.cmds.push(Cmd::PaneAction(pane_id, Action::Up));
            }
            history_menu(ui, &back, app, true);
            history_menu(ui, &fwd, app, false);
            x += 6.0;

            // In a narrow window the filter shrinks, then folds into a button until it is used.
            // Keep the address usable by folding secondary commands first.
            let available = full.right() - 6.0 - x;
            let compact =
                available - RIGHT_BUTTONS * (bsz + 2.0) < crate::theme::font::grow(OMNI_MIN + FILTER_MIN) + FILTER_GAP;
            let middle = available - (if compact { 3.0 } else { RIGHT_BUTTONS }) * (bsz + 2.0);
            let in_use = app.core.ui.filter_focus
                || app.core.ws.pane().filter_active()
                || ui.memory(|m| m.has_focus(Id::unique("soyuz.filter")));
            // A monitor pane has its own filter box for processes.
            let on_monitor = matches!(app.core.ws.pane().location, soyuz_core::Location::Monitor);
            let filter_field = if on_monitor || (app.core.ui.address.editing && compact) {
                None
            } else {
                use crate::theme::font::grow;
                // Give longer filters room for their type prefix without crowding
                // the breadcrumb when the field is idle.
                let max = if app.core.ws.pane().filter.len() > 12 { 320.0 } else { FILTER_W };
                filter_width(middle, grow(OMNI_MIN), grow(FILTER_MIN), grow(max), in_use)
            };
            // Right side controls (laid out right to left).
            let mut rx = full.right();
            let mut right_btn = |ui: &mut Ui, glyph: &str, tip: &str, on: bool| {
                let r = Rect::from_min_size(pos2(rx - bsz, full.center().y - bsz / 2.0), vec2(bsz, bsz));
                rx -= bsz + 2.0;
                ui.scope_builder(UiBuilder::new().max_rect(r), |ui| rail_button(ui, glyph, tip, true, on)).inner
            };
            if compact {
                let more = right_btn(ui, ph::DOTS_THREE, tr!("app-ctx-more"), false);
                compact_menu(&more, app);
            } else {
                let settings_on = app.gui.settings.is_open();
                if right_btn(ui, ph::GEAR_SIX, &tip(app, tr!("app-toolbar-settings"), &Action::Settings), settings_on)
                    .clicked()
                {
                    app.core.cmds.push(Cmd::Action(Action::Settings));
                }
                if right_btn(ui, ph::PULSE, &tip(app, tr!("app-toolbar-monitor"), &Action::OpenMonitor), on_monitor)
                    .clicked()
                {
                    app.core.cmds.push(Cmd::Action(Action::OpenMonitor));
                }
                let dual_on = app.core.ws.tab().dual;
                let glyph = if app.core.ws.tab().shown() == 4 { ph::SQUARES_FOUR } else { ph::SQUARE_SPLIT_HORIZONTAL };
                let dual_tip = tip(app, tr!("app-toolbar-dual-pane"), &Action::ToggleDualPane);
                let dual = right_btn(ui, glyph, &dual_tip, dual_on);
                if dual.clicked() {
                    app.core.cmds.push(Cmd::Action(Action::ToggleDualPane));
                }
                dual_menu(ui, &dual, app);
                let preview_on = app.core.ui.preview.open;
                if right_btn(
                    ui,
                    ph::SIDEBAR_SIMPLE,
                    &tip(app, tr!("app-toolbar-preview-pane"), &Action::TogglePreviewPane),
                    preview_on,
                )
                .clicked()
                {
                    app.core.cmds.push(Cmd::Action(Action::TogglePreviewPane));
                }
                let search_on = app.core.ui.search.open;
                if right_btn(ui, ph::MAGNIFYING_GLASS, &tip(app, tr!("app-toolbar-search"), &Action::Search), search_on)
                    .clicked()
                {
                    if search_on {
                        app.core.ui.search.open = false;
                    } else {
                        app.core.cmds.push(Cmd::Action(Action::Search));
                    }
                }
                let palette_on = app.core.palette.open;
                if right_btn(
                    ui,
                    ph::COMMAND,
                    &tip(app, tr!("app-toolbar-command-palette"), &Action::CommandPalette),
                    palette_on,
                )
                .clicked()
                {
                    app.core.cmds.push(Cmd::Action(Action::CommandPalette));
                }
            }
            let sort = right_btn(ui, ph::SORT_ASCENDING, tr!("app-toolbar-sort"), false);
            let mode = app.core.ws.pane().view.mode;
            let mode_glyph = match mode {
                ViewMode::Details => ph::LIST,
                ViewMode::List => ph::LIST_DASHES,
                ViewMode::Grid => ph::SQUARES_FOUR,
                ViewMode::Gallery => ph::IMAGES,
                ViewMode::Miller => ph::COLUMNS,
            };
            let view = right_btn(ui, mode_glyph, tr!("app-toolbar-view"), false);
            view_menu(ui, &view, app);
            sort_menu(ui, &sort, app);
            if filter_field.is_none()
                && !on_monitor
                && right_btn(ui, ph::FUNNEL_SIMPLE, &tip(app, tr!("app-toolbar-filter"), &Action::Filter), false)
                    .clicked()
            {
                app.core.ui.filter_focus = true;
            }
            rx -= 6.0;

            // Filter field.
            if let Some(w) = filter_field {
                let fr = Rect::from_min_size(pos2(rx - w, full.center().y - 16.0), vec2(w, 32.0));
                filter(ui, fr, app);
                rx = fr.left() - FILTER_GAP;
            }

            // Omnibar fills the middle.
            let omni = Rect::from_min_max(pos2(x, full.center().y - 16.0), pos2(rx.max(x), full.center().y + 16.0));
            if omni.width() < OMNI_DRAWN {
                return;
            }
            let root_label = {
                let pane = app.core.ws.pane();
                match &pane.location {
                    Location::Dir(path) => app
                        .core
                        .ui
                        .volumes
                        .iter()
                        .filter(|v| path.starts_with(&v.mount))
                        .max_by_key(|v| v.mount.as_os_str().len())
                        .map(volume_label),
                    _ => None,
                }
            };
            let (location, loading) = {
                let pane = app.core.ws.pane();
                (&pane.location, pane.is_loading() || pane.refreshing)
            };
            let mut ctx = OmnibarCtx {
                pane: pane_id,
                location,
                services: &mut app.core.services,
                cmds: &mut app.core.cmds,
                address: &mut app.core.ui.address,
                root_label,
                loading,
            };
            breadcrumb::show(ui, omni, &mut ctx);
        });
}

fn history_menu(ui: &mut Ui, button: &egui::Response, app: &mut SoyuzApp, back: bool) {
    let id = Id::unique(("soyuz.history", back));
    if button.secondary_clicked() {
        Popup::open_id(ui.ctx(), id);
    }
    let pane = app.core.ws.pane();
    let pane_id = pane.id;
    crate::ui::native::popup::Menu::new(id, ui.ctx().clone(), button.rect, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .open_memory(None)
        .align(RectAlign::BOTTOM_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_width(240.0);
            menu_caption(ui, if back { tr!("app-toolbar-back") } else { tr!("app-toolbar-forward") });
            let entries: Vec<_> = if back {
                pane.history.back_entries().take(20).collect()
            } else {
                pane.history.forward_entries().take(20).collect()
            };
            if entries.is_empty() {
                menu_item(ui, None, tr!("app-toolbar-no-history"), None, false);
            }
            for (i, entry) in entries.iter().enumerate() {
                let title = crate::state::crumbs::location_title(&entry.location);
                let r = menu_item(ui, Some(ph::CLOCK_COUNTER_CLOCKWISE), &title, None, true).on_hover_ui(|ui| {
                    ui.label(entry.location.display());
                });
                if r.clicked() {
                    app.core.cmds.push(Cmd::HistoryJump { pane: pane_id, back, n: i + 1 });
                    ui.close();
                }
            }
        });
}

fn view_menu(_ui: &mut Ui, button: &egui::Response, app: &mut SoyuzApp) {
    crate::ui::native::popup::Menu::menu(button).align(RectAlign::BOTTOM_END).show(|ui| {
        ui.set_width(250.0);
        let km = &app.core.keymap;
        let pane_id = app.core.ws.pane().id;
        menu_caption(ui, tr!("app-toolbar-layout"));
        view_mode_items(ui, km, &mut app.core.cmds, app.core.ws.pane());
        menu_separator(ui);
        let pane_ref = app.core.ws.pane();
        let cmds = &mut app.core.cmds;
        submenu(ui, Some(ph::ROWS), tr!("app-ctx-group-by"), |ui| {
            ui.set_width(200.0);
            group_items(ui, cmds, pane_ref);
        });
        menu_separator(ui);
        if menu_check(
            ui,
            app.core.ui.show_hidden,
            tr!("app-toolbar-hidden-files"),
            chord_label(km, &Action::ToggleHidden).as_deref(),
        )
        .clicked()
        {
            app.core.cmds.push(Cmd::PaneAction(pane_id, Action::ToggleHidden));
            ui.close();
        }
        if menu_check(ui, app.core.ui.checkbox_mode, tr!("app-ctx-item-checkboxes"), None).clicked() {
            app.core.cmds.push(Cmd::PaneAction(pane_id, Action::ToggleCheckboxes));
            ui.close();
        }
        if menu_check(
            ui,
            app.core.ui.sidebar_visible,
            tr!("app-toolbar-sidebar"),
            chord_label(km, &Action::ToggleSidebar).as_deref(),
        )
        .clicked()
        {
            app.core.cmds.push(Cmd::Action(Action::ToggleSidebar));
            ui.close();
        }
        menu_separator(ui);
        if menu_item(ui, Some(ph::COLUMNS_PLUS_RIGHT), tr!("app-toolbar-choose-columns"), None, true).clicked() {
            app.core.cmds.push(Cmd::PaneAction(pane_id, Action::ChooseColumns));
            ui.close();
        }
        let custom = app.core.views.has_custom(&app.core.ws.pane().location);
        if menu_item(ui, Some(ph::ARROW_COUNTER_CLOCKWISE), tr!("app-toolbar-reset-folder-view"), None, custom)
            .clicked()
        {
            app.core.cmds.push(Cmd::PaneAction(pane_id, Action::ResetFolderView));
            ui.close();
        }
        if menu_item(ui, Some(ph::STACK), tr!("app-toolbar-apply-view-to-all"), None, true).clicked() {
            app.core.cmds.push(Cmd::PaneAction(pane_id, Action::ApplyViewToAll));
            ui.close();
        }
    });
}

fn sort_menu(_ui: &mut Ui, button: &egui::Response, app: &mut SoyuzApp) {
    crate::ui::native::popup::Menu::menu(button).align(RectAlign::BOTTOM_END).show(|ui| {
        ui.set_width(220.0);
        menu_caption(ui, tr!("app-ctx-sort-by"));
        sort_items(ui, &mut app.core.cmds, app.core.ws.pane());
        menu_separator(ui);
        let id = app.core.ws.pane().id;
        let pane = app.core.ws.pane_mut();
        if menu_check(ui, pane.view.sort.folders_first, tr!("app-toolbar-folders-first"), None).clicked() {
            pane.view.sort.folders_first = !pane.view.sort.folders_first;
            pane.resort();
            app.core.cmds.push(Cmd::ViewChanged(id));
            ui.close();
        }
        if menu_check(ui, pane.view.sort.natural, tr!("app-toolbar-natural-order"), None).clicked() {
            pane.view.sort.natural = !pane.view.sort.natural;
            pane.resort();
            app.core.cmds.push(Cmd::ViewChanged(id));
            ui.close();
        }
    });
}

fn dual_menu(ui: &mut Ui, button: &egui::Response, app: &mut SoyuzApp) {
    let id = Id::unique("soyuz.dual.menu");
    if button.secondary_clicked() {
        Popup::open_id(ui.ctx(), id);
    }
    crate::ui::native::popup::Menu::new(id, ui.ctx().clone(), button.rect, ui.layer_id())
        .kind(egui::PopupKind::Menu)
        .open_memory(None)
        .align(RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            pane_options(ui, app);
        });
}

fn compact_menu(button: &egui::Response, app: &mut SoyuzApp) {
    crate::ui::native::popup::Menu::menu(button).align(RectAlign::BOTTOM_END).show(|ui| {
        ui.set_width(256.0);
        for (icon, name, action) in [
            (ph::MAGNIFYING_GLASS, tr!("app-toolbar-search"), Action::Search),
            (ph::COMMAND, tr!("app-toolbar-command-palette"), Action::CommandPalette),
            (ph::SIDEBAR_SIMPLE, tr!("app-toolbar-preview-pane"), Action::TogglePreviewPane),
            (ph::SQUARE_SPLIT_HORIZONTAL, tr!("action-toggle-dual-pane"), Action::ToggleDualPane),
            (ph::PULSE, tr!("app-toolbar-monitor"), Action::OpenMonitor),
            (ph::GEAR_SIX, tr!("app-toolbar-settings"), Action::Settings),
        ] {
            let key = chord_label(&app.core.keymap, &action);
            if menu_item(ui, Some(icon), name, key.as_deref(), true).clicked() {
                if action == Action::Search && app.core.ui.search.open {
                    app.core.ui.search.open = false;
                } else {
                    app.core.cmds.push(Cmd::Action(action));
                }
                ui.close();
            }
            if icon == ph::SQUARE_SPLIT_HORIZONTAL {
                submenu(ui, Some(ph::SQUARES_FOUR), tr!("app-toolbar-layout"), |ui| pane_options(ui, app));
            }
        }
    });
}

fn pane_options(ui: &mut Ui, app: &mut SoyuzApp) {
    ui.set_width(250.0);
    let km = &app.core.keymap;
    // Single / dual (side by side, stacked) / quad layouts.
    let mut layout_cmds = Vec::new();
    crate::ui::workspaces::layout_menu(ui, app, &mut layout_cmds);
    app.core.cmds.extend(layout_cmds);
    let tab = app.core.ws.tab_mut();
    let dual = tab.dual;
    menu_separator(ui);
    let sync_key = chord_label(km, &Action::SyncNavigation);
    if menu_check(ui, tab.sync_nav, tr!("app-toolbar-sync-browsing"), sync_key.as_deref()).clicked() {
        app.core.cmds.push(Cmd::Action(Action::SyncNavigation));
    }
    if menu_item(
        ui,
        Some(ph::ARROWS_LEFT_RIGHT),
        tr!("app-toolbar-swap-panes"),
        chord_label(km, &Action::SwapPanes).as_deref(),
        dual,
    )
    .clicked()
    {
        app.core.cmds.push(Cmd::Action(Action::SwapPanes));
    }
    if menu_item(ui, Some(ph::COPY_SIMPLE), tr!("app-toolbar-mirror-pane"), None, true).clicked() {
        app.core.cmds.push(Cmd::Action(Action::MirrorPaneToOther));
    }
    if menu_item(
        ui,
        Some(ph::ARROW_SQUARE_RIGHT),
        tr!("app-toolbar-focus-other-pane"),
        chord_label(km, &Action::FocusOtherPane).as_deref(),
        dual,
    )
    .clicked()
    {
        app.core.cmds.push(Cmd::Action(Action::FocusOtherPane));
    }
}

/// Replace only the category token, preserving a name or glob already in the field.
fn with_kind(text: &str, kind: KindFilter) -> String {
    let (_, name) = KindFilter::split_filter(text);
    if kind == KindFilter::Any { name.to_owned() } else { format!("{} {name}", kind.prefix()) }
}

fn kind_menu(button: &egui::Response, pane: &mut crate::state::pane::Pane) {
    crate::ui::native::popup::Menu::menu(button).align(RectAlign::BOTTOM_START).show(|ui| {
        ui.set_width(crate::theme::font::grow(244.0));
        menu_caption(ui, tr!("app-toolbar-filter-kind"));
        let current = KindFilter::split_filter(&pane.filter).0;
        for kind in KindFilter::ALL {
            if kind == KindFilter::Images {
                menu_separator(ui);
            }
            let icon = match kind {
                KindFilter::Any => ph::FUNNEL_X,
                KindFilter::Files => ph::FILE,
                KindFilter::Folders => ph::FOLDER,
                KindFilter::Images => ph::IMAGES,
                KindFilter::Videos => ph::FILM_STRIP,
                KindFilter::Audio => ph::MUSIC_NOTES,
                KindFilter::Documents => ph::FILE_TEXT,
                KindFilter::Archives => ph::FILE_ZIP,
                KindFilter::Code => ph::CODE,
            };
            let selected = current == kind;
            if crate::ui::widgets::menu_item_marked(
                ui,
                Some(if selected { ph::CHECK } else { icon }),
                kind.label(),
                Some(kind.prefix()),
                true,
                selected,
            )
            .clicked()
            {
                pane.set_filter(&with_kind(&pane.filter, kind));
                ui.close();
            }
        }
    });
}

/// Live filter for the focused pane.
fn filter(ui: &mut Ui, r: Rect, app: &mut SoyuzApp) {
    let p = palette(ui.ctx());
    let id = Id::unique("soyuz.filter");
    let focused = ui.memory(|m| m.has_focus(id));
    let pane = app.core.ws.pane_mut();
    let button_rect = Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(26.0, 26.0));
    let button = ui
        .interact(button_rect, id.with(("kind", pane.id.0)), Sense::click())
        .on_hover_text(tr!("app-toolbar-filter-kind"))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    crate::ui::a11y::button(&button, tr!("app-toolbar-filter-kind"));
    kind_menu(&button, pane);
    let active = pane.filter_active();
    // Borderless field: hover and focus change the fill (high contrast keeps outlines).
    let hovered = ui.rect_contains_pointer(r);
    let fill = if focused {
        p.rail(Rail::FieldFocus)
    } else if hovered {
        p.rail(Rail::FieldHover)
    } else {
        p.rail(Rail::Field)
    };
    ui.painter().rect_filled(r, crate::theme::tokens::radius::same(radius::CARD), fill);
    if button.hovered() || button.has_focus() {
        ui.painter().rect_filled(button_rect, crate::theme::tokens::radius::same(radius::CONTROL), p.accent_subtle);
    }
    if button.has_focus() {
        crate::ui::widgets::focus_ring(ui, button_rect);
    }
    if p.high_contrast() || focused || active {
        let stroke = if !p.high_contrast() {
            Stroke::new(1.0, p.accent.gamma_multiply(if focused { 0.75 } else { 0.45 }))
        } else if focused {
            Stroke::new(2.0, p.accent)
        } else if active {
            Stroke::new(1.0, p.accent)
        } else {
            Stroke::new(1.0, p.border_subtle)
        };
        ui.painter().rect_stroke(r, crate::theme::tokens::radius::same(radius::CARD), stroke, StrokeKind::Inside);
    }
    ui.painter().text(
        pos2(r.left() + 16.0, r.center().y),
        Align2::CENTER_CENTER,
        ph::FUNNEL_SIMPLE,
        icons::font(14.0),
        if active || focused || button.hovered() { p.accent } else { p.text_tertiary },
    );
    let mut text = pane.filter.clone();
    // The text edit spans the field's full height and centers its row (typed text, hint
    // and cursor alike): with a custom frame egui ignores `margin`, so a shorter child
    // would pin the row to its top.
    // Filtering: how many of how many, beside the clear button (when there is room).
    let count_color = if pane.visible.is_empty() && !pane.is_loading() { p.warning } else { p.accent };
    let count = active.then(|| {
        let text = format!(
            "{} / {}",
            crate::ui::statusbar::group_thousands(pane.visible.len()),
            crate::ui::statusbar::group_thousands(pane.entries.len())
        );
        ui.painter().layout_no_wrap(text, crate::theme::font::numbers(11.0), count_color)
    });
    let count = count.filter(|g| r.width() - 58.0 - g.size().x - 6.0 >= 60.0);
    let count_w = count.as_ref().map_or(0.0, |g| g.size().x + 6.0);
    let inner = Rect::from_min_max(pos2(r.left() + 30.0, r.top()), pos2(r.right() - 28.0 - count_w, r.bottom()));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner));
    let esc = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    let resp = child.add(
        TextEdit::singleline(&mut text)
            .id(id)
            .hint_text(tr!("app-toolbar-filter"))
            .frame(Frame::NONE)
            .font(crate::theme::font::ui(13.0))
            .align(egui::Align2::LEFT_CENTER)
            .min_size(vec2(0.0, inner.height()))
            .desired_width(inner.width()),
    );
    crate::ui::a11y::name(&resp, tr!("app-toolbar-filter"));
    if app.core.ui.filter_focus {
        resp.request_focus();
        app.core.ui.filter_focus = false;
    }
    if resp.changed() {
        pane.set_filter(&text);
    }
    if esc {
        pane.set_filter("");
        resp.surrender_focus();
        app.core.ui.focus = crate::app::Focus::List;
    }
    if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        app.core.ui.focus = crate::app::Focus::List;
        // Enter in the filter selects the first match.
        if pane.cursor_pos().is_none() && !pane.visible.is_empty() {
            pane.move_cursor(0, false, false);
        }
    }
    if active {
        let cr = Rect::from_center_size(pos2(r.right() - 15.0, r.center().y), vec2(20.0, 20.0));
        let cresp = ui.interact(cr, id.with("clear"), Sense::click()).on_hover_text(tr!("action-clear-filter"));
        crate::ui::a11y::button(&cresp, tr!("action-clear-filter"));
        if cresp.has_focus() {
            crate::ui::widgets::focus_ring(ui, cr);
        }
        if cresp.hovered() {
            ui.painter().rect_filled(cr, crate::theme::tokens::radius::same(radius::CONTROL), p.bg_surface2);
        }
        ui.painter().text(cr.center(), Align2::CENTER_CENTER, ph::X, icons::font(12.0), p.text_tertiary);
        if cresp.clicked() {
            pane.set_filter("");
        }
        if let Some(g) = count {
            let at = pos2(cr.left() - 2.0 - g.size().x, r.center().y - g.size().y / 2.0);
            ui.painter().galley(at, g, count_color);
        }
    } else if !focused {
        let hint = chord_label(&app.core.keymap, &Action::Filter).unwrap_or_default();
        ui.painter().text(
            pos2(r.right() - 10.0, r.center().y),
            Align2::RIGHT_CENTER,
            hint,
            crate::theme::font::ui(11.0),
            p.text_tertiary,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::filter_width;

    const W: fn(f32, bool) -> Option<f32> = |middle, in_use| filter_width(middle, 120.0, 110.0, 210.0, in_use);

    #[test]
    fn changing_kind_preserves_the_name_query() {
        use super::{KindFilter, with_kind};
        assert_eq!(with_kind("summer trip", KindFilter::Images), "kind:images summer trip");
        assert_eq!(with_kind("kind:images *.jpg", KindFilter::Any), "*.jpg");
        assert_eq!(with_kind("kind:images", KindFilter::Folders), "kind:folders ");
    }

    #[test]
    fn the_filter_shrinks_before_it_folds() {
        assert_eq!(W(600.0, false), Some(210.0), "room for all of it");
        assert_eq!(W(278.0, false), Some(150.0), "the path keeps its least");
        assert_eq!(W(238.0, false), Some(110.0), "the least it shrinks to");
        assert_eq!(W(237.0, false), None, "then it folds");
    }

    #[test]
    fn a_filter_in_use_stays_a_field() {
        assert_eq!(W(150.0, true), Some(110.0));
        assert_eq!(W(80.0, true), Some(80.0), "never wider than the room");
        assert_eq!(W(-20.0, true), Some(0.0), "and never negative");
    }
}
