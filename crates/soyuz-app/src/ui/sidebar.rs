//! Left sidebar: a mini icon bar on top switches between the places sections and the
//! full-height disk tree (`[sidebar] mode`). The places view has Favorites (user-ordered,
//! drag to reorder, plus config bookmarks), Devices (volumes with free-space bars), Portal
//! (folders pinned by dropping them, see `ui::portal`), Tags, Other (Recent, Timeline,
//! Trash), Network, Cloud folders and Smart folders, in collapsible sections ordered by
//! `[sidebar] sections`.

use crate::theme::WindowAnim as _;
use std::path::{Path, PathBuf};

use egui::{Align2, CursorIcon, Frame, Margin, Panel, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use soyuz_core::config::{Bookmark, PortalPin, SidebarMode, SidebarSection};
use soyuz_core::{Location, SizeStyle, format_size};
use soyuz_fs::VolumeInfo;

pub use crate::models::devices::{DeviceCmd, unlock_device};
pub use crate::models::sidebar::{Place, SidebarState, standard_places};

use crate::cmd::Cmd;
use crate::models::devices::{
    self, Work, candidate_badge, candidate_name, candidate_tip, device_at, eject_device, eject_plan, mount_device,
};
use crate::models::sidebar::{PlaceRole, section_name};
use crate::state::pane::PaneId;
use crate::theme::font::semibold;
use crate::theme::tokens::size;
use crate::theme::{icons::ph, palette};
use crate::ui::icons::glyph;
use crate::ui::views::computer::{volume_glyph, volume_label};
use crate::ui::widgets::{NavRow, collapsible_header, menu_separator, trunc_galley};

/// Glyph of a standard place.
pub fn place_glyph(role: PlaceRole) -> &'static str {
    glyph(crate::models::sidebar::place_icon(role))
}

/// Glyph for a favorite path (standard places get their own icons).
pub fn favorite_glyph(path: &Path) -> &'static str {
    glyph(crate::models::sidebar::favorite_icon(path))
}

fn bookmark_glyph(name: &str) -> &'static str {
    match name.trim().to_ascii_lowercase().as_str() {
        "code" | "source" | "dev" => ph::CODE,
        "star" => ph::STAR,
        "home" => ph::HOUSE,
        "download" | "downloads" => ph::DOWNLOAD_SIMPLE,
        "music" => ph::MUSIC_NOTES,
        "image" | "pictures" | "photos" => ph::IMAGE,
        "video" | "film" => ph::FILM_STRIP,
        "cloud" => ph::CLOUD,
        "terminal" => ph::TERMINAL_WINDOW,
        "archive" => ph::PACKAGE,
        "database" => ph::DATABASE,
        _ => ph::FOLDER_SIMPLE_STAR,
    }
}

/// Inputs for one sidebar frame.
pub struct SidebarCtx<'a> {
    pub bookmarks: &'a [Bookmark],
    pub volumes: &'a [VolumeInfo],
    pub cloud: &'a [(String, PathBuf)],
    pub sections: &'a [SidebarSection],
    pub current: &'a Location,
    pub pane: PaneId,
    pub cmds: &'a mut Vec<Cmd>,
    pub width: f32,
    /// Saved search names (config ones first) and how many come from the config.
    pub saved_searches: &'a [String],
    pub saved_config: usize,
    /// Draw the logo row at the top (off when the custom title bar shows it).
    pub brand: bool,
    /// The settings window is open (highlights the footer row).
    pub settings_open: bool,
    /// Shortcut of `Action::Settings`, shown in the footer row.
    pub settings_key: Option<String>,
    /// Folder tree state and options (`[sidebar] mode` decides where it shows).
    pub tree: crate::ui::tree::TreeArgs<'a>,
    /// Folders pinned to the Portal section (`[[sidebar.portal]]`).
    pub portal: &'a [PortalPin],
    /// Shortcut of `Action::ToggleTreeSidebar`, shown in the icon bar's tooltips.
    pub tree_key: Option<String>,
    /// `[sidebar]` (unmounted devices, hidden devices, GTK bookmarks).
    pub config: &'a soyuz_core::config::Sidebar,
    /// The whole config and key map (the This PC row's menu of system tools).
    pub app_config: &'a soyuz_core::config::Config,
    pub keymap: &'a soyuz_core::config::Keymap,
}

pub fn show(root: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    let p = palette(root.ctx());
    devices::start(&crate::host::EguiHost::new(root.ctx()));
    if s.refresh_favorites() {
        root.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    Panel::left("soyuz.sidebar")
        .resizable(true)
        .default_size(c.width.clamp(size::SIDEBAR_MIN, size::SIDEBAR_MAX))
        .size_range(size::SIDEBAR_MIN..=size::SIDEBAR_MAX)
        .show_separator_line(false)
        .frame(Frame::new().fill(p.bg_window).inner_margin(Margin { left: 8, right: 4, top: 0, bottom: 6 }))
        .show(root, |ui| {
            if c.brand {
                brand(ui);
            } else {
                ui.add_space(2.0);
            }
            // Set again while the Portal section is drawn (OS drops over it pin).
            s.portal.rect = None;
            view_bar(ui, c);
            Panel::bottom("soyuz.sidebar.footer")
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin { left: 0, right: 0, top: 6, bottom: 0 }))
                .show(ui, |ui| footer(ui, c));
            if c.tree.mode == SidebarMode::Tree {
                // Tree only: the filter stays on top, the rows scroll.
                crate::ui::tree::filter_box(ui, c.tree.state);
                ScrollArea::vertical().id_salt("soyuz.sidebar.tree").auto_shrink([false, false]).show(ui, |ui| {
                    tree_rows(ui, c);
                    ui.add_space(8.0);
                });
                return;
            }
            let tree_listed = c.sections.contains(&SidebarSection::Tree);
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut drawn: Vec<Drawn> = Vec::new();
                for &sec in c.sections {
                    crate::ui::widgets::take_last_header();
                    let top = ui.cursor().top();
                    match sec {
                        SidebarSection::Tree if c.tree.mode == SidebarMode::Both => tree_section(ui, s, c),
                        SidebarSection::Favorites => favorites(ui, s, c),
                        SidebarSection::Devices => devices(ui, s, c),
                        SidebarSection::Portal => portal(ui, s, c),
                        SidebarSection::Cloud if !c.cloud.is_empty() => cloud(ui, s, c),
                        SidebarSection::Trash => other(ui, s, c),
                        SidebarSection::Network => {
                            crate::ui::remote::sidebar_section(ui, &mut s.collapsed, c.current, c.pane, c.cmds)
                        }
                        SidebarSection::Tags => {
                            crate::ui::tools::tags_ui::sidebar_section(ui, &mut s.collapsed, c.current, c.pane, c.cmds)
                        }
                        SidebarSection::Smart => {
                            crate::ui::smart::sidebar_section(ui, &mut s.collapsed, c.current, c.cmds, true)
                        }
                        _ => {}
                    }
                    note_drawn(ui, &mut drawn, sec, top, true);
                }
                // Drawn without being listed: no place in the list to move (menu: show only).
                if !tree_listed && c.tree.mode == SidebarMode::Both {
                    crate::ui::widgets::take_last_header();
                    let top = ui.cursor().top();
                    tree_section(ui, s, c);
                    note_drawn(ui, &mut drawn, SidebarSection::Tree, top, false);
                }
                if !c.sections.contains(&SidebarSection::Smart) {
                    crate::ui::widgets::take_last_header();
                    let top = ui.cursor().top();
                    crate::ui::smart::sidebar_section(ui, &mut s.collapsed, c.current, c.cmds, false);
                    note_drawn(ui, &mut drawn, SidebarSection::Smart, top, false);
                }
                crate::ui::search::sidebar_section(ui, c.saved_searches, &mut s.collapsed, c.cmds, c.saved_config);
                crate::ui::widgets::take_last_header();
                section_headers(ui, s, c, &drawn);
                ui.add_space(8.0);
            });
        });
    crate::ui::a11y::panel_splitter(root, "soyuz.sidebar", tr!("app-a11y-resize-sidebar"));
}

/// The mini icon bar above the sections: Places (sections) | Disk tree (full height).
/// `both` counts as Places (the tree is then a section at the bottom).
fn view_bar(ui: &mut Ui, c: &mut SidebarCtx<'_>) {
    let tree = c.tree.mode == SidebarMode::Tree;
    let items = [
        (false, ph::BOOKMARKS_SIMPLE, tr!("app-sidebar-view-places"), tr!("app-sidebar-view-places-tip")),
        (true, ph::TREE_STRUCTURE, tr!("app-sidebar-view-tree"), tr!("app-sidebar-view-tree-tip")),
    ];
    let bar = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(4.0);
        let width = ((ui.available_width() - 8.0) / 2.0).max(28.0);
        let labels = items.iter().all(|(_, _, label, _)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), crate::theme::font::semibold(12.0), egui::Color32::WHITE)
                .size()
                .x
                + 34.0
                <= width
        });
        for (is_tree, glyph, name, tip) in items {
            let on = is_tree == tree;
            let tip = match &c.tree_key {
                Some(k) => tr!("app-sidebar-view-tip-key", tip = tip, key = k),
                None => tip.to_string(),
            };
            if view_button(ui, glyph, name, &tip, on, width, labels).clicked() && !on {
                let mode = if is_tree { SidebarMode::Tree } else { SidebarMode::Places };
                c.cmds.push(Cmd::SetSidebarMode(mode));
            }
        }
    });
    crate::ui::a11y::container(ui.ctx(), bar.response.id, egui::accesskit::Role::Toolbar, tr!("app-sidebar-view-bar"));
    ui.add_space(2.0);
}

/// One compact icon toggle of the view bar (subtle accent fill when active).
fn view_button(ui: &mut Ui, glyph: &str, name: &str, tip: &str, on: bool, width: f32, labels: bool) -> egui::Response {
    let p = palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 31.0), Sense::click());
    crate::ui::a11y::toggle(&resp, name, on);
    if ui.is_rect_visible(rect) {
        let rounding = crate::theme::tokens::radius::same(crate::theme::tokens::radius::CONTROL);
        let hover = ui.ctx().anim_bool(resp.id.with("h"), resp.hovered(), crate::theme::anim(ui.ctx(), 0.10));
        if on {
            ui.painter().rect_filled(rect, rounding, p.accent_subtle);
        } else if hover > 0.0 {
            ui.painter().rect_filled(rect, rounding, p.bg_surface2.gamma_multiply(hover));
        }
        let color = if on {
            p.accent
        } else if hover > 0.5 {
            p.text_primary
        } else {
            p.text_tertiary
        };
        let font = if on { crate::theme::icons::font_fill(15.0) } else { crate::theme::icons::font(15.0) };
        let mut center = rect.center();
        if labels {
            let ink = if on { p.text_primary } else { p.text_secondary };
            let g = ui.painter().layout_no_wrap(name.to_owned(), crate::theme::font::semibold(12.0), ink);
            center.x -= (g.size().x + 6.0) / 2.0;
            ui.painter().galley(pos2(center.x + 14.0, center.y - g.size().y / 2.0), g, ink);
        }
        ui.painter().text(center, Align2::CENTER_CENTER, glyph, font, color);
        if resp.has_focus() {
            crate::ui::widgets::focus_ring(ui, rect);
        }
    }
    resp.on_hover_text(tip)
}

/// The Portal section: folders pinned by dropping them on it (see `ui::portal`).
fn portal(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    let mut open = s.is_open(SidebarSection::Portal);
    let resp = collapsible_header(ui, section_name(SidebarSection::Portal), &mut open);
    s.set_open(SidebarSection::Portal, open);
    let mut pc = crate::ui::portal::PortalCtx { pins: c.portal, current: c.current, pane: c.pane, cmds: &mut *c.cmds };
    crate::ui::portal::section(ui, &mut s.portal, resp.rect, open, &mut pc);
}

/// The "Disk tree" section (`mode = "both"`): filter box and tree rows.
fn tree_section(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    if !header(ui, s, SidebarSection::Tree) {
        return;
    }
    crate::ui::tree::filter_box(ui, c.tree.state);
    tree_rows(ui, c);
}

fn tree_rows(ui: &mut Ui, c: &mut SidebarCtx<'_>) {
    let mut io = crate::ui::tree::TreeIo { volumes: c.volumes, current: c.current, pane: c.pane, cmds: &mut *c.cmds };
    crate::ui::tree::show(ui, &mut c.tree, &mut io);
}

fn brand(ui: &mut Ui) {
    let p = palette(ui.ctx());
    let (r, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), crate::theme::font::height(size::TAB_STRIP, 13.0)),
        Sense::hover(),
    );
    let c = pos2(r.left() + 18.0, r.center().y);
    ui.painter().circle_stroke(c, 7.0, Stroke::new(2.0, p.accent));
    ui.painter().circle_filled(c, 2.5, p.accent);
    ui.painter().circle_filled(c + vec2(5.2, -5.2), 2.6, p.glyph_folder);
    ui.painter().text(
        pos2(r.left() + 34.0, r.center().y),
        Align2::LEFT_CENTER,
        "Soyuz",
        semibold(14.0),
        p.text_primary,
    );
}

/// Bottom of the sidebar: a separator and the Settings row (gear + shortcut).
fn footer(ui: &mut Ui, c: &mut SidebarCtx<'_>) {
    let p = palette(ui.ctx());
    let top = ui.max_rect().top() - 3.0;
    let x = ui.max_rect().x_range();
    ui.painter().hline(x.min + 4.0..=x.max - 4.0, top, Stroke::new(1.0, p.border_subtle));
    let resp = NavRow {
        icon: ph::GEAR_SIX,
        label: tr!("app-sidebar-settings"),
        active: c.settings_open,
        icon_color: None,
        usage: None,
    }
    .show(ui);
    if let Some(k) = &c.settings_key
        && ui.is_rect_visible(resp.rect)
    {
        ui.painter().text(
            pos2(resp.rect.right() - 10.0, resp.rect.center().y),
            Align2::RIGHT_CENTER,
            k,
            crate::theme::font::ui(11.0),
            p.text_tertiary,
        );
    }
    let tip = match &c.settings_key {
        Some(k) => tr!("app-sidebar-settings-tip", key = k),
        None => tr!("app-sidebar-settings").to_string(),
    };
    if resp.on_hover_text(tip).clicked() {
        c.cmds.push(Cmd::Action(soyuz_core::config::Action::Settings));
    }
}

/// Section header; returns whether the section is open.
fn header(ui: &mut Ui, s: &mut SidebarState, sec: SidebarSection) -> bool {
    let mut open = s.is_open(sec);
    collapsible_header(ui, section_name(sec), &mut open);
    s.set_open(sec, open);
    open
}

/// A section the places view drew this frame.
struct Drawn {
    sec: SidebarSection,
    /// Its header (from [`crate::ui::widgets::take_last_header`]).
    header: egui::Response,
    /// Header and rows (from the gap above the header down to the next section).
    rect: Rect,
    /// `[sidebar] sections` lists it, so it can move (not: drawn anyway, at the end).
    listed: bool,
}

/// Note the section just drawn from `top`, if it drew a header.
fn note_drawn(ui: &Ui, drawn: &mut Vec<Drawn>, sec: SidebarSection, top: f32, listed: bool) {
    let Some(header) = crate::ui::widgets::take_last_header() else { return };
    let bottom = ui.cursor().top().max(header.rect.bottom());
    let rect = Rect::from_x_y_ranges(header.rect.x_range(), top..=bottom);
    drawn.push(Drawn { sec, header, rect, listed });
}

/// Temp data: the section header that had the keyboard focus last frame.
fn header_focus_key() -> egui::Id {
    egui::Id::unique("soyuz.sidebar.section_focus")
}

/// Temp data: the section header whose menu the keyboard asked for.
fn header_menu_key() -> egui::Id {
    egui::Id::unique("soyuz.sidebar.section_menu")
}

/// `ContextMenu` (Shift+F10) while a section header has the keyboard focus: open that
/// header's menu (below it) instead of the pane's. Returns whether it did.
pub fn open_header_menu_by_keyboard(ctx: &egui::Context) -> bool {
    let Some(id) = ctx.data(|d| d.get_temp::<egui::Id>(header_focus_key())) else { return false };
    if !ctx.memory(|m| m.has_focus(id)) {
        return false;
    }
    ctx.data_mut(|d| d.insert_temp(header_menu_key(), id));
    ctx.request_repaint();
    true
}

/// The section headers' menus (move up / down / to the top, hide, show a hidden one) and
/// header drags, after every section is drawn.
fn section_headers(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>, drawn: &[Drawn]) {
    let shown: Vec<SidebarSection> = drawn.iter().filter(|d| d.listed).map(|d| d.sec).collect();
    let ctx = ui.ctx().clone();
    let by_key = ctx.data_mut(|d| {
        d.remove::<egui::Id>(header_focus_key());
        let id = d.get_temp::<egui::Id>(header_menu_key());
        d.remove::<egui::Id>(header_menu_key());
        id
    });
    for d in drawn {
        if d.header.has_focus() {
            ctx.data_mut(|m| m.insert_temp(header_focus_key(), d.header.id));
        }
        let open_at = (by_key == Some(d.header.id)).then(|| d.header.rect.left_bottom() + vec2(8.0, 2.0));
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu_at(&d.header, open_at, |ui| {
            ui.set_width(200.0);
            let entries = crate::models::context_menu::sidebar_section_menu(c.sections, &shown, d.sec);
            crate::ui::context_menu::draw_entries(ui, entries, cmds);
        });
        if d.listed && d.header.drag_started() {
            s.section_drag = Some(d.sec);
        }
    }
    drag_section(ui, s, c, drawn);
}

/// Drag a section header to a new place: an accent line marks the gap, Esc cancels, and
/// the list scrolls near its edges.
fn drag_section(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>, drawn: &[Drawn]) {
    let Some(sec) = s.section_drag else { return };
    let targets: Vec<&Drawn> = drawn.iter().filter(|d| d.listed).collect();
    let Some(dragged) = targets.iter().find(|d| d.sec == sec) else {
        s.section_drag = None;
        return;
    };
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.section_drag = None;
        return;
    }
    let p = palette(ui.ctx());
    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    let rounding = crate::theme::tokens::radius::same(crate::theme::tokens::radius::ROW);
    ui.painter().rect_stroke(
        dragged.header.rect.shrink2(vec2(2.0, 0.0)),
        rounding,
        Stroke::new(1.0, p.accent.gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let down = ui.input(|i| i.pointer.primary_down());
    // The gap before the first section whose middle is below the pointer.
    let at = pointer.map(|pos| targets.iter().position(|d| pos.y < d.rect.center().y).unwrap_or(targets.len()));
    if let (Some(at), Some(last)) = (at, targets.last()) {
        let y = match targets.get(at) {
            Some(d) => (d.rect.top() + d.header.rect.top()) / 2.0,
            None => last.rect.bottom() + 2.0,
        };
        let x = dragged.header.rect.x_range();
        ui.painter().line_segment([pos2(x.min + 6.0, y), pos2(x.max - 6.0, y)], Stroke::new(2.0, p.accent));
        ui.painter().circle_filled(pos2(x.min + 6.0, y), 3.0, p.accent);
    }
    if let Some(pos) = pointer {
        let clip = ui.clip_rect();
        let dy = if pos.y < clip.top() + 28.0 {
            8.0
        } else if pos.y > clip.bottom() - 28.0 {
            -8.0
        } else {
            0.0
        };
        if dy != 0.0 && down {
            ui.scroll_with_delta(vec2(0.0, dy));
            ui.ctx().request_repaint();
        }
    }
    if !down {
        let list = c.sections;
        let index = |sec: SidebarSection| list.iter().position(|s| *s == sec);
        let to = at.and_then(|at| match targets.get(at) {
            Some(d) => index(d.sec),
            None => targets.last().and_then(|d| index(d.sec)).map(|i| i + 1),
        });
        if let Some(to) = to {
            c.cmds.push(Cmd::SidebarSection(crate::models::sidebar::SectionCmd::MoveTo { section: sec, to }));
        }
        s.section_drag = None;
    }
}

fn is_current(c: &SidebarCtx<'_>, path: &Path) -> bool {
    matches!(c.current, Location::Dir(p) if p == path)
}

fn place_menu(ui: &mut Ui, cmds: &mut Vec<Cmd>, path: &Path, removable: bool) {
    ui.set_width(220.0);
    crate::ui::context_menu::draw_entries(ui, crate::models::context_menu::place_menu(path, removable), cmds);
}

fn row_clicks(resp: &egui::Response, c: &mut SidebarCtx<'_>, path: &Path) {
    if resp.clicked() {
        c.cmds.push(Cmd::FocusPane(c.pane));
        c.cmds.push(Cmd::Navigate { pane: c.pane, location: Location::Dir(path.to_path_buf()), select: None });
    }
    if resp.middle_clicked() {
        c.cmds.push(Cmd::OpenInNewTab { location: Location::Dir(path.to_path_buf()), activate: false });
    }
}

fn favorites(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    if !header(ui, s, SidebarSection::Favorites) {
        return;
    }
    let p = palette(ui.ctx());
    let mut rects: Vec<Rect> = Vec::with_capacity(s.favorites.len());
    for (i, f) in s.favorites.iter().enumerate() {
        let icon = favorite_glyph(&f.path);
        let tint = crate::ui::looks::folder_color_of(&f.path, &p).or_else(|| {
            (c.app_config.appearance.icon_style == soyuz_core::config::IconStyle::Colored).then_some(match icon {
                ph::HOUSE => p.accent,
                ph::DOWNLOAD_SIMPLE => p.success,
                ph::IMAGE => p.glyph_image,
                ph::MUSIC_NOTES => p.glyph_audio,
                ph::FILM_STRIP => p.glyph_video,
                ph::FILE_TEXT => p.glyph_doc,
                ph::DESKTOP => p.glyph_code,
                _ => p.glyph_folder,
            })
        });
        let r = NavRow {
            icon,
            label: &f.name,
            active: is_current(c, &f.path),
            // A folder color tints the favorite's icon.
            icon_color: tint,
            usage: None,
        }
        .show(ui);
        rects.push(r.rect);
        let r = r.on_hover_ui(|ui| {
            ui.label(soyuz_fs::strip_verbatim(&f.path).display().to_string());
        });
        row_clicks(&r, c, &f.path);
        crate::ui::dnd::target_open(ui, &r, &f.path, c.pane, c.cmds);
        if r.drag_started() {
            s.drag = Some(i);
        }
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu(&r, |ui| place_menu(ui, cmds, &f.path, true));
    }
    // Drag to reorder.
    if let Some(from) = s.drag {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let pointer = ui.input(|i| i.pointer.latest_pos());
        let down = ui.input(|i| i.pointer.primary_down());
        let to = pointer.map(|pos| rects.iter().position(|r| pos.y < r.center().y).unwrap_or(rects.len()));
        if let (Some(to), Some(first), Some(last)) = (to, rects.first(), rects.last()) {
            let y = if to < rects.len() { rects[to].top() - 0.5 } else { last.bottom() + 0.5 };
            let y = y.clamp(first.top() - 1.0, last.bottom() + 1.0);
            ui.painter()
                .line_segment([pos2(first.left() + 6.0, y), pos2(first.right() - 6.0, y)], Stroke::new(2.0, p.accent));
            ui.painter().circle_filled(pos2(first.left() + 6.0, y), 3.0, p.accent);
        }
        if !down {
            if let Some(to) = to
                && to != from
                && to != from + 1
            {
                c.cmds.push(Cmd::MoveFavorite { from, to });
            }
            s.drag = None;
        }
    }
    for b in c.bookmarks {
        let label = if b.name.is_empty() { soyuz_core::entry::display_name(&b.path) } else { b.name.clone() };
        let r = NavRow {
            icon: bookmark_glyph(&b.icon),
            label: &label,
            active: is_current(c, &b.path),
            icon_color: Some(p.accent),
            usage: None,
        }
        .show(ui);
        let tip = if b.hotkey.is_empty() {
            b.path.display().to_string()
        } else {
            format!("{}  ·  {}", b.path.display(), b.hotkey)
        };
        let r = r.on_hover_text(tip);
        row_clicks(&r, c, &b.path);
        crate::ui::dnd::target_open(ui, &r, &b.path, c.pane, c.cmds);
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu(&r, |ui| place_menu(ui, cmds, &b.path, false));
    }
    gtk_bookmarks(ui, s, c);
    system_folders(ui, s, c);
}

/// The system folders below the favorites (`[sidebar] system_folders`), after a divider.
fn system_folders(ui: &mut Ui, s: &SidebarState, c: &mut SidebarCtx<'_>) {
    let list = crate::models::system_folders::shown(c.config, &s.favorites);
    if list.is_empty() {
        return;
    }
    system_divider(ui, c.cmds);
    let p = palette(ui.ctx());
    for f in &list {
        let label = f.label();
        let r = NavRow {
            icon: glyph(f.icon),
            label: &label,
            active: is_current(c, &f.path),
            icon_color: Some(p.text_tertiary),
            usage: None,
        }
        .show(ui);
        let r = r.on_hover_ui(|ui| {
            ui.label(soyuz_fs::strip_verbatim(&f.path).display().to_string());
        });
        row_clicks(&r, c, &f.path);
        crate::ui::dnd::target_open(ui, &r, &f.path, c.pane, c.cmds);
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu(&r, |ui| {
            ui.set_width(220.0);
            crate::ui::context_menu::draw_entries(ui, crate::models::context_menu::system_folder_menu(&f.path), cmds);
        });
    }
}

/// The divider above the system folders: a small caption and a hairline. Hovering it
/// slides in a hide button (it asks first and says where to show them again); a right
/// click offers the same.
fn system_divider(ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let p = palette(ui.ctx());
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let id = egui::Id::unique("soyuz.sidebar.system_divider");
    // The row first, the button on top of it (the later interaction wins the pointer).
    let row = ui.interact(rect, id, Sense::click());
    let btn_rect = Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(20.0, 18.0));
    let btn = ui.interact(btn_rect, id.with("hide"), Sense::click());
    let tip = tr!("app-sysfolders-hide-tip");
    crate::ui::a11y::button(&btn, tip);
    let hot = row.hovered() || btn.hovered() || btn.has_focus();
    let a = ui.ctx().anim_value(id.with("hover"), if hot { 1.0 } else { 0.0 }, crate::theme::anim(ui.ctx(), 0.12));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let y = rect.center().y;
        let caption = crate::ui::widgets::caption_upper(tr!("app-sysfolders-section"));
        let color = if hot { p.text_secondary } else { p.text_tertiary };
        let g = painter.layout_no_wrap(caption, crate::theme::font::ui(10.0), color);
        let x0 = rect.left() + 10.0;
        let line_left = x0 + g.size().x + 8.0;
        painter.galley(pos2(x0, y - g.size().y / 2.0), g, color);
        // The hairline gives way to the button as it fades in.
        let line_right = rect.right() - 6.0 - a * 22.0;
        if line_right > line_left {
            painter.line_segment([pos2(line_left, y), pos2(line_right, y)], Stroke::new(1.0, p.border_subtle));
        }
        if a > 0.01 {
            if btn.hovered() {
                painter.rect_filled(btn_rect.shrink(1.0), 4.0, p.bg_surface2);
            }
            let ic = if btn.hovered() { p.text_primary } else { p.text_tertiary };
            painter.text(
                btn_rect.center(),
                Align2::CENTER_CENTER,
                ph::EYE_SLASH,
                crate::theme::icons::font(12.0),
                ic.gamma_multiply(a),
            );
        }
        if btn.has_focus() {
            crate::ui::widgets::focus_ring(ui, btn_rect);
        }
    }
    if btn.on_hover_text(tip).clicked() {
        cmds.push(Cmd::AskHideSystemFolders);
    }
    crate::ui::native::popup::context_menu(&row, |ui| {
        ui.set_width(220.0);
        crate::ui::context_menu::draw_entries(ui, vec![crate::models::context_menu::hide_system_folders_item()], cmds);
    });
}

fn devices(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    if !header(ui, s, SidebarSection::Devices) {
        return;
    }
    let active = matches!(c.current, Location::Computer);
    let r = NavRow {
        icon: ph::DESKTOP_TOWER,
        label: if cfg!(windows) { tr!("app-sidebar-this-pc") } else { tr!("app-sidebar-computer") },
        active,
        icon_color: None,
        usage: None,
    }
    .show(ui);
    if r.clicked() {
        c.cmds.push(Cmd::FocusPane(c.pane));
        c.cmds.push(Cmd::Navigate { pane: c.pane, location: Location::Computer, select: None });
    }
    // The system's own tools (`[open] system_tools`), read in the background ahead of the
    // first right-click.
    if c.app_config.open.system_tools {
        crate::models::system_tools::warm();
    }
    let (cfg, keymap, pane) = (c.app_config, c.keymap, c.pane);
    crate::ui::native::popup::context_menu(&r, |ui| {
        ui.set_width(250.0);
        crate::ui::context_menu::draw_entries(ui, crate::models::system_tools::menu(cfg, keymap, pane, true), c.cmds);
    });
    let monitor_active = matches!(c.current, Location::Monitor);
    let r = NavRow {
        icon: ph::PULSE,
        label: tr!("ops-place-monitor"),
        active: monitor_active,
        icon_color: None,
        usage: None,
    }
    .show(ui);
    if r.clicked() {
        c.cmds.push(Cmd::Action(soyuz_core::config::Action::OpenMonitor));
    }
    let vols = c.volumes;
    let desk_devices = devices::block_devices();
    for v in vols {
        let usage = (v.total > 0).then_some(1.0 - v.free as f32 / v.total as f32);
        let label = volume_label(v);
        let active = matches!(c.current, Location::Dir(p) if p == &v.mount);
        let r = NavRow { icon: volume_glyph(v), label: &label, active, icon_color: None, usage }.show(ui);
        let r = r.on_hover_ui(|ui| {
            let tip = if v.total > 0 {
                tr!(
                    "app-sidebar-volume-tip",
                    path = v.mount.display().to_string(),
                    free = format_size(v.free, SizeStyle::Decimal),
                    total = format_size(v.total, SizeStyle::Decimal)
                )
            } else {
                v.mount.display().to_string()
            };
            ui.label(tip);
        });
        let dev = if desk_devices.is_empty() { None } else { device_at(&desk_devices, &v.mount) };
        let removable_dev = dev.as_ref().filter(|d| eject_plan(d, &desk_devices).is_some());
        // Other platforms: `models::drive_details` knows which volumes eject.
        let other_eject = dev.is_none() && crate::models::drive_details::ejectable(&v.mount);
        // Removable media: a small eject button on the right of the row.
        let eject_hit = removable_dev.and_then(|d| {
            let br = Rect::from_center_size(pos2(r.rect.right() - 14.0, r.rect.top() + 14.0), vec2(20.0, 20.0));
            let er = ui.interact(br, r.id.with("eject"), Sense::click());
            if ui.is_rect_visible(br) && (r.hovered() || er.hovered()) {
                let p = palette(ui.ctx());
                let color = if er.hovered() { p.text_primary } else { p.text_tertiary };
                ui.painter().text(
                    br.center(),
                    Align2::CENTER_CENTER,
                    ph::EJECT_SIMPLE,
                    crate::theme::icons::font(13.0),
                    color,
                );
            }
            let er = er.on_hover_text(tr!("app-device-eject"));
            er.clicked().then(|| d.clone())
        });
        let other_hit = other_eject && {
            let br = Rect::from_center_size(pos2(r.rect.right() - 14.0, r.rect.top() + 14.0), vec2(20.0, 20.0));
            let er = ui.interact(br, r.id.with("eject"), Sense::click());
            let busy = crate::models::drive_details::ejecting(&v.mount);
            if ui.is_rect_visible(br) && busy {
                let p = palette(ui.ctx());
                crate::ui::widgets::spinner(ui, br.center(), 5.0, p.accent);
            } else if ui.is_rect_visible(br) && (r.hovered() || er.hovered()) {
                let p = palette(ui.ctx());
                let color = if er.hovered() { p.text_primary } else { p.text_tertiary };
                ui.painter().text(
                    br.center(),
                    Align2::CENTER_CENTER,
                    ph::EJECT_SIMPLE,
                    crate::theme::icons::font(13.0),
                    color,
                );
            }
            let er = er.on_hover_text(tr!("app-device-eject"));
            er.clicked() && !busy
        };
        if let Some(d) = eject_hit {
            eject_device(&d, &desk_devices);
        } else if other_hit {
            c.cmds.push(crate::models::drive_details::eject_cmd(v));
        } else {
            row_clicks(&r, c, &v.mount);
        }
        crate::ui::dnd::target_open(ui, &r, &v.mount, c.pane, c.cmds);
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu(&r, |ui| {
            place_menu(ui, cmds, &v.mount, false);
            if let Some(d) = &dev {
                device_menu(ui, d, &desk_devices, &label, cmds);
            } else {
                let eject = crate::models::drive_details::eject_entries(v);
                if !eject.is_empty() {
                    menu_separator(ui);
                    crate::ui::context_menu::draw_entries(ui, eject, cmds);
                }
            }
        });
    }
    if cfg!(target_os = "linux") {
        unmounted_devices(ui, s, c);
    }
    if vols.is_empty() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let p = palette(ui.ctx());
        ui.painter().text(
            pos2(rect.left() + 34.0, rect.center().y),
            Align2::LEFT_CENTER,
            tr!("app-sidebar-scanning"),
            crate::theme::font::ui(12.0),
            p.text_tertiary,
        );
    }
}

// ---- Linux desktop: GTK bookmarks and UDisks2 devices ------------------------------------
//
// The refresher thread, the device operations and their results live in
// `models::devices`; here are the rows and menus.

/// Unmount / Lock / Eject entries of a mounted device's context menu (the core's
/// `devices::device_menu`, shared with the terminal UI).
fn device_menu(
    ui: &mut Ui,
    dev: &soyuz_fs::udisks::BlockDevice,
    all: &[soyuz_fs::udisks::BlockDevice],
    name: &str,
    cmds: &mut Vec<Cmd>,
) {
    menu_separator(ui);
    crate::ui::context_menu::draw_entries(ui, devices::device_menu(dev, all, name), cmds);
}

/// `FrontendCmd::UnlockDevice`: ask for the passphrase / recovery key of a locked container.
pub fn unlock_dialog(app: &mut crate::app::SoyuzApp, object: String, name: String, kind: String, pane: PaneId) {
    app.gui.dialogs.push(crate::ui::dialogs::unlock_volume::UnlockVolumeDialog::new(object, name, kind, pane))
}

/// Rows for devices that are not mounted (or locked): click mounts (and opens) or asks
/// for the passphrase. They look unlike mounted volumes: a dimmed outline glyph, a muted
/// label, a filesystem badge and a "Not mounted" / "Locked" line where mounted volumes
/// show their usage bar.
fn unmounted_devices(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    use soyuz_fs::udisks::CandidateState as S;
    let list = devices::candidates(&mut s.devices, c.config);
    if list.is_empty() {
        return;
    }
    let busy = devices::busy();
    for cand in &list {
        let name = candidate_name(cand);
        let work = busy.get(&cand.dev.object).copied();
        let (r, button) = candidate_row(ui, cand, &name, work);
        let r = r.on_hover_text(candidate_tip(cand, &name));
        let activate = (r.clicked() || button) && work.is_none();
        if activate {
            match cand.state {
                S::Unmounted => mount_device(&cand.dev, name.clone(), c.pane, false),
                S::Locked => c.cmds.push(Cmd::Device(DeviceCmd::Unlock {
                    object: cand.dev.object.clone(),
                    name: name.clone(),
                    kind: cand.dev.fs_type.clone(),
                })),
                S::Unsupported => {}
            }
        }
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu(&r, |ui| {
            // The core's `devices::candidate_menu`, shared with the terminal UI.
            ui.set_width(220.0);
            crate::ui::context_menu::draw_entries(ui, devices::candidate_menu(cand, &name, work.is_none()), cmds);
        });
    }
}

/// One unmounted / locked device row. Returns the row response and whether the hover
/// button (mount / unlock) was clicked.
fn candidate_row(
    ui: &mut Ui,
    cand: &soyuz_fs::udisks::Candidate,
    name: &str,
    work: Option<Work>,
) -> (egui::Response, bool) {
    use soyuz_fs::udisks::CandidateState as S;
    let p = palette(ui.ctx());
    let base = crate::theme::font::height(size::ROW_COZY, 13.0).max(ui.spacing().interact_size.y + 4.0);
    let height = base + 8.0;
    // Unsupported rows still take clicks: the context menu hides / copies them.
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    crate::ui::a11y::button(&resp, name);
    let mut button = false;
    let show_button = cand.state != S::Unsupported && work.is_none();
    let br = Rect::from_center_size(pos2(rect.right() - 14.0, rect.top() + base / 2.0), vec2(22.0, 22.0));
    let bresp = show_button.then(|| ui.interact(br, resp.id.with("mount"), Sense::click()));
    let hovered = resp.hovered() || bresp.as_ref().is_some_and(|b| b.hovered()) || resp.has_focus();
    if let Some(b) = &bresp {
        button = b.clicked();
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect.expand(3.0));
        let rounding = crate::theme::tokens::radius::same(crate::theme::tokens::radius::ROW);
        let hover = ui.ctx().anim_bool(resp.id.with("hover"), hovered, crate::theme::anim(ui.ctx(), 0.10));
        if hover > 0.0 && cand.state != S::Unsupported {
            painter.rect_filled(rect, rounding, p.bg_surface2.gamma_multiply(hover));
        }
        let text_y = rect.top() + base / 2.0;
        // Glyph: the drive outline, dimmed; a lock badge on locked containers.
        let glyph = if cand.dev.is_removable_media() { ph::USB } else { ph::HARD_DRIVE };
        let dim = if cand.state == S::Unsupported { p.text_tertiary.gamma_multiply(0.6) } else { p.text_tertiary };
        let icon_pos = pos2(rect.left() + 10.0, text_y);
        painter.text(icon_pos, Align2::LEFT_CENTER, glyph, crate::theme::icons::font(size::ICON), dim);
        if cand.state == S::Locked {
            let c = pos2(icon_pos.x + 14.0, text_y + 5.0);
            painter.circle_filled(c, 5.5, p.bg_window);
            painter.text(
                c,
                Align2::CENTER_CENTER,
                egui_phosphor::fill::LOCK_SIMPLE,
                crate::theme::icons::font_fill(9.5),
                p.warning,
            );
        }
        // Right side: the filesystem badge, or (hovered) the mount / unlock button.
        let mut right = rect.right() - 6.0;
        if let Some(b) = &bresp
            && hover > 0.5
        {
            let g = if cand.state == S::Locked { ph::LOCK_SIMPLE_OPEN } else { ph::ARROW_LINE_DOWN };
            if b.hovered() {
                painter.rect_filled(
                    br,
                    crate::theme::tokens::radius::same(crate::theme::tokens::radius::CONTROL),
                    p.bg_surface3,
                );
            }
            let color = if b.hovered() { p.accent } else { p.text_secondary };
            painter.text(br.center(), Align2::CENTER_CENTER, g, crate::theme::icons::font(14.0), color);
            right = br.left() - 4.0;
        } else {
            let badge = candidate_badge(cand);
            let font = crate::theme::font::ui(9.5);
            let g = painter.layout_no_wrap(badge, font, p.text_tertiary);
            let w = g.size().x + 10.0;
            let r = Rect::from_min_size(pos2(right - w, text_y - 7.5), vec2(w, 15.0));
            painter.rect_stroke(
                r,
                crate::theme::tokens::radius::same(4),
                Stroke::new(1.0, p.border_strong),
                egui::StrokeKind::Inside,
            );
            painter.galley(pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0), g, p.text_tertiary);
            right = r.left() - 6.0;
        }
        let label_color = if cand.state == S::Unsupported { p.text_tertiary } else { p.text_secondary };
        let max_w = right - (rect.left() + 34.0);
        let galley = trunc_galley(&painter, name, crate::theme::font::ui(13.0), label_color, max_w);
        painter.galley(pos2(rect.left() + 34.0, text_y - galley.size().y / 2.0), galley, label_color);
        // Second line, where mounted volumes show their usage bar.
        let status = devices::candidate_status(work, cand.state, cand.dev.size);
        let line_y = rect.bottom() - 8.0;
        let mut x = rect.left() + 34.0;
        if work.is_some() {
            crate::ui::widgets::spinner(ui, pos2(x + 4.0, line_y), 3.5, p.accent);
            x += 12.0;
        }
        let status_color = if work.is_some() { p.text_secondary } else { p.text_tertiary };
        let g = trunc_galley(&painter, &status, crate::theme::font::ui(10.5), status_color, rect.right() - 8.0 - x);
        painter.galley(pos2(x, line_y - g.size().y / 2.0), g, status_color);
        if resp.has_focus() {
            crate::ui::widgets::focus_ring(ui, rect);
        }
    }
    (resp, button)
}

/// GTK bookmarks not already shown (favorites, config bookmarks).
fn gtk_bookmarks(ui: &mut Ui, s: &SidebarState, c: &mut SidebarCtx<'_>) {
    let marks = devices::gtk_bookmarks(c.config);
    if marks.is_empty() {
        return;
    }
    let p = palette(ui.ctx());
    for b in &marks {
        let loc = match &b.path {
            Some(path) => {
                if s.favorites.iter().any(|f| &f.path == path) || c.bookmarks.iter().any(|k| &k.path == path) {
                    continue;
                }
                Location::Dir(path.clone())
            }
            None if soyuz_core::location::looks_remote(&b.uri) => Location::Remote(b.uri.clone()),
            None => continue,
        };
        let label = b.display_name();
        let active = c.current == &loc;
        let icon = if b.path.is_some() { ph::BOOKMARK_SIMPLE } else { ph::GLOBE };
        let r = NavRow { icon, label: &label, active, icon_color: Some(p.text_secondary), usage: None }.show(ui);
        let tip = b.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| b.uri.clone());
        let r = r.on_hover_text(tip);
        if r.clicked() {
            c.cmds.push(Cmd::FocusPane(c.pane));
            c.cmds.push(Cmd::Navigate { pane: c.pane, location: loc.clone(), select: None });
        }
        if r.middle_clicked() {
            c.cmds.push(Cmd::OpenInNewTab { location: loc.clone(), activate: false });
        }
        if let Some(path) = &b.path {
            crate::ui::dnd::target_open(ui, &r, path, c.pane, c.cmds);
            let cmds = &mut *c.cmds;
            crate::ui::native::popup::context_menu(&r, |ui| place_menu(ui, cmds, path, false));
        }
    }
}

fn cloud(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    if !header(ui, s, SidebarSection::Cloud) {
        return;
    }
    let p = palette(ui.ctx());
    let items: Vec<(String, PathBuf)> = c.cloud.to_vec();
    for (name, path) in &items {
        let r =
            NavRow { icon: ph::CLOUD, label: name, active: is_current(c, path), icon_color: Some(p.info), usage: None }
                .show(ui);
        let r = r.on_hover_text(path.display().to_string());
        row_clicks(&r, c, path);
        crate::ui::dnd::target_open(ui, &r, path, c.pane, c.cmds);
        let cmds = &mut *c.cmds;
        crate::ui::native::popup::context_menu(&r, |ui| place_menu(ui, cmds, path, false));
    }
}

fn other(ui: &mut Ui, s: &mut SidebarState, c: &mut SidebarCtx<'_>) {
    if !header(ui, s, SidebarSection::Trash) {
        return;
    }
    crate::ui::tools::tags_ui::recent_row(ui, c.current, c.pane, c.cmds);
    crate::ui::workspaces::timeline_row(ui, c.current, c.pane, c.cmds);
    let active = matches!(c.current, Location::Trash);
    let r = NavRow { icon: ph::TRASH, label: tr!("app-sidebar-trash"), active, icon_color: None, usage: None }.show(ui);
    crate::ui::dnd::trash_target(ui, &r, c.cmds);
    if r.clicked() {
        c.cmds.push(Cmd::FocusPane(c.pane));
        c.cmds.push(Cmd::Navigate { pane: c.pane, location: Location::Trash, select: None });
    }
}
