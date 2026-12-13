//! Settings window (Ctrl+,): a large modal with a sectioned sidebar covering every
//! `config.toml` section. Edits apply live (theme, keys, views …) and are written back
//! to `config.toml` shortly after the last change; external edits to the file (hot
//! reload) refresh the window. Search filters rows across all sections.

mod ai;
mod ai_connections;
mod appearance;
mod density_gallery;
mod editor;
mod external_terminal;
mod fonts;
mod keybindings;
mod lists;
mod media;
mod monitor;
mod pages;
mod system;
mod themes_ui;
mod viewers;
pub mod widgets;

use crate::theme::WindowAnim as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use egui::emath::TSTransform;
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Id, Key, LayerId, Layout, Margin, Modal, Modifiers, Order, Rect,
    RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, pos2, vec2,
};
use soyuz_core::config::{self, Config, Keymap};

use crate::app::SoyuzApp;
use crate::theme::icons::ph;
use crate::theme::{Palette, icons, palette};
use crate::ui::dialogs::keybind_record::{RecordOutcome, RecordTarget, Recorder};
use crate::ui::toasts::Toast;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickPurpose {
    Export,
    Import,
    ThemeExport,
    ThemeImport,
    /// `[media] ffmpeg_dir`: the folder of the picked library file.
    FfmpegDir,
    /// The program of the default-app rule at this index.
    DefaultAppProgram(usize),
}

/// Preferred width of the settings sidebar.
fn nav_w() -> f32 {
    crate::theme::font::grow(236.0)
}

pub use crate::models::settings::Section;

/// Icon of a settings section.
pub fn section_icon(sec: Section) -> &'static str {
    match sec {
        Section::General => ph::GEAR_SIX,
        Section::Appearance => ph::PALETTE,
        Section::Fonts => ph::TEXT_AA,
        Section::Views => ph::LAYOUT,
        Section::Behaviour => ph::CURSOR_CLICK,
        Section::Jobs => ph::COPY,
        Section::Terminal => ph::TERMINAL_WINDOW,
        Section::TerminalUi => ph::TERMINAL,
        Section::Preview => ph::EYE,
        Section::Editor => ph::NOTE_PENCIL,
        Section::Viewers => ph::CUBE,
        Section::Monitor => ph::PULSE,
        Section::Keyboard => ph::KEYBOARD,
        Section::Commands => ph::LIGHTNING,
        Section::Bookmarks => ph::BOOKMARK_SIMPLE,
        Section::Scripts => ph::CODE,
        Section::Automations => ph::ROBOT,
        Section::Ai => ph::SPARKLE,
        Section::Advanced => ph::FILE_CODE,
        Section::About => ph::PLANET,
    }
}

/// Sections the Simple mode leaves out of the list: the pages only someone tuning Soyuz
/// looks for. A section that is open stays listed whatever the mode.
fn section_advanced(sec: Section) -> bool {
    matches!(
        sec,
        Section::TerminalUi
            | Section::Viewers
            | Section::Monitor
            | Section::Commands
            | Section::Scripts
            | Section::Automations
            | Section::Advanced
    )
}

/// The sections the navigation column lists, in order.
fn visible_sections(s: &SettingsState) -> Vec<Section> {
    let all = s.draft.general.advanced_settings;
    Section::ALL.into_iter().filter(|sec| all || !section_advanced(*sec) || *sec == s.section).collect()
}

/// A thin divider goes above these sections: the list reads as a few short groups.
fn starts_group(sec: Section, listed: &[Section]) -> bool {
    match sec {
        Section::Behaviour | Section::Terminal | Section::Keyboard | Section::Advanced => true,
        Section::About => !listed.contains(&Section::Advanced),
        _ => false,
    }
}

/// Widest the page content gets (a resized window keeps labels near their controls).
const CONTENT_MAX_W: f32 = 820.0;

/// Effective key map of the draft, rebuilt only when key-related config changes.
struct KeyCache {
    keys: config::Keys,
    bookmarks: Vec<config::Bookmark>,
    commands: Vec<config::CustomCommand>,
    scripts: u64,
    keymap: Keymap,
    warnings: Vec<String>,
    conflicts: Vec<crate::keys::conflicts::Conflict>,
}

pub struct SettingsState {
    open: bool,
    pub section: Section,
    pub(crate) draft: Config,
    applied: Config,
    query: String,
    opened_at: f64,
    focus_search: bool,
    confirm_reset: Option<Section>,
    recorder: Option<Recorder>,
    key_cache: Option<Arc<KeyCache>>,
    // Page-local UI state.
    keys_filter: String,
    keys_conflicts_only: bool,
    keys_modified_only: bool,
    /// Export / import file picker (drawn on top of the settings window).
    picker: Option<(PickPurpose, crate::ui::path_picker::PathPicker)>,
    scale_temp: Option<f32>,
    args_text: Vec<String>,
    scroll_top: bool,
    /// AI page state (connection tests, credential operations, usage ledger).
    ai: ai::AiPageState,
    /// AI → Connections (MCP) page state.
    connections: ai_connections::ConnectionsState,
}

impl Default for SettingsState {
    fn default() -> Self {
        SettingsState {
            open: false,
            section: Section::General,
            draft: Config::default(),
            applied: Config::default(),
            query: String::new(),
            opened_at: 0.0,
            focus_search: false,
            confirm_reset: None,
            recorder: None,
            key_cache: None,
            keys_filter: String::new(),
            keys_conflicts_only: false,
            keys_modified_only: false,
            picker: None,
            scale_temp: None,
            args_text: Vec::new(),
            scroll_top: false,
            ai: ai::AiPageState::default(),
            connections: Default::default(),
        }
    }
}

impl SettingsState {
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// Open the settings (optionally at a section).
pub fn open(app: &mut SoyuzApp, section: Option<Section>) {
    let s = &mut app.gui.settings;
    if !s.open {
        s.draft = app.core.config.clone();
        s.applied = app.core.config.clone();
        s.opened_at = f64::NAN;
        s.query.clear();
        s.focus_search = false;
        s.confirm_reset = None;
        s.args_text.clear();
    }
    s.open = true;
    app.core.ui.settings_open = true;
    if let Some(sec) = section {
        s.section = sec;
        s.query.clear();
        s.scroll_top = true;
    }
}

pub fn close(app: &mut SoyuzApp) {
    app.gui.settings.open = false;
    app.core.ui.settings_open = false;
    app.gui.settings.recorder = None;
    flush_save(app);
}

fn flush_save(app: &mut SoyuzApp) {
    crate::models::settings::save_in_background(&mut app.core);
}

fn key_cache(s: &mut SettingsState) -> Arc<KeyCache> {
    let stale = match &s.key_cache {
        Some(k) => {
            k.keys != s.draft.keys
                || k.bookmarks != s.draft.bookmarks
                || k.commands != s.draft.custom_commands
                || k.scripts != crate::automation::scripts::generation()
        }
        None => true,
    };
    if stale {
        let (mut keymap, warnings) = config::keymap(&s.draft);
        if let Some(set) = crate::automation::scripts::current() {
            crate::automation::bind_hotkeys_into(&mut keymap, &s.draft.keys, &set, |_, _, _| {});
        }
        let conflicts = crate::keys::conflicts::analyze(&keymap);
        s.key_cache = Some(Arc::new(KeyCache {
            keys: s.draft.keys.clone(),
            bookmarks: s.draft.bookmarks.clone(),
            commands: s.draft.custom_commands.clone(),
            scripts: crate::automation::scripts::generation(),
            keymap,
            warnings,
            conflicts,
        }));
    }
    Arc::clone(s.key_cache.as_ref().expect("just built"))
}

/// Draw the window when open; applies and saves edits.
pub fn show(ctx: &egui::Context, app: &mut SoyuzApp) {
    if !app.gui.settings.open {
        pump_save(ctx, app);
        return;
    }
    // External change (hot reload) while open: start over from the new config.
    if app.core.config != app.gui.settings.applied {
        app.gui.settings.draft = app.core.config.clone();
        app.gui.settings.applied = app.core.config.clone();
    }
    let p = palette(ctx);
    let now = ctx.input(|i| i.time);
    if app.gui.settings.opened_at.is_nan() {
        app.gui.settings.opened_at = now;
    }
    let t = if app.core.ui.reduced_motion {
        1.0
    } else {
        ((now - app.gui.settings.opened_at) / 0.18).clamp(0.0, 1.0) as f32
    };
    let ease = 1.0 - (1.0 - t).powi(3);
    if t < 1.0 {
        ctx.request_repaint();
    }

    if crate::ui::native::active(ctx) {
        show_native(ctx, app, &p);
        return;
    }
    if window_keys(ctx, app) {
        return;
    }
    in_window(ctx, app, &p, ease);
}

/// Recorder / window keys (Esc closes, Ctrl+F searches, Ctrl+PgUp/PgDn switch
/// sections). Returns `true` when the window was closed.
fn window_keys(ctx: &egui::Context, app: &mut SoyuzApp) -> bool {
    // Recorder on top (owns the keyboard while open).
    if app.gui.settings.recorder.is_some() {
        let cmd_is_ctrl = app.gui.settings.draft.keys.cmd_is_ctrl;
        let cache = key_cache(&mut app.gui.settings);
        let outcome = app.gui.settings.recorder.as_mut().map(|r| r.show(ctx, &cache.keymap, cmd_is_ctrl));
        match outcome {
            Some(RecordOutcome::Save(binding)) => {
                let target = app.gui.settings.recorder.take().map(|r| r.target);
                if let Some(target) = target {
                    apply_recorded(&mut app.gui.settings, target, binding);
                }
            }
            Some(RecordOutcome::Cancel) => app.gui.settings.recorder = None,
            _ => {}
        }
    } else if app.gui.settings.picker.is_none() && !crate::ui::widgets::dropdown::any_open(ctx) {
        // Window keys: Esc closes, Ctrl+F searches, Ctrl+PgUp/PgDn switch sections.
        let (esc, find, prev, next) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::COMMAND, Key::F),
                i.consume_key(Modifiers::COMMAND, Key::PageUp) || i.consume_key(Modifiers::ALT, Key::ArrowUp),
                i.consume_key(Modifiers::COMMAND, Key::PageDown) || i.consume_key(Modifiers::ALT, Key::ArrowDown),
            )
        });
        if esc {
            if app.gui.settings.confirm_reset.take().is_some() {
                return false;
            }
            app.gui.settings.scroll_top = true;
            if app.gui.settings.query.is_empty() {
                close(app);
                return true;
            }
            app.gui.settings.query.clear();
        }
        if find {
            app.gui.settings.focus_search = true;
        }
        if prev || next {
            app.gui.settings.query.clear();
            let listed = visible_sections(&app.gui.settings);
            let i = listed.iter().position(|s| *s == app.gui.settings.section).unwrap_or(0);
            let n = listed.len();
            app.gui.settings.section = listed[if next { (i + 1) % n } else { (i + n - 1) % n }];
            app.gui.settings.scroll_top = true;
        }
    }
    false
}

/// The settings window as its own OS window (`[appearance] native_dialogs`).
fn show_native(ctx: &egui::Context, app: &mut SoyuzApp, p: &Palette) {
    let mut w = crate::ui::native::dialog::DialogWindow::new(
        Id::unique("soyuz.settings.native"),
        Id::unique("soyuz.settings"),
        tr!("settings-title"),
    );
    // The navigation column carries the icon and the title: the bar stays empty and the
    // page reaches up under it.
    w.show_title = false;
    w.resizable = Some(vec2(1000.0, 700.0 + crate::ui::native::dialog::TITLE_H));
    w.margin = 0.0;
    w.fill = p.bg_surface1;
    let shown = w.show(ctx, |ui| {
        let ctx = ui.ctx().clone();
        if window_keys(&ctx, app) {
            return true;
        }
        let rect = ui.max_rect();
        let rect = Rect::from_min_max(pos2(rect.left(), rect.top() - crate::ui::native::dialog::TITLE_H), rect.max);
        let close_now = body(ui, app, p, rect, Id::unique("soyuz.settings"), false);
        show_picker(&ctx, app);
        close_now
    });
    if shown.close || shown.inner == Some(true) {
        if app.gui.settings.open {
            close(app);
        }
        return;
    }
    apply_and_save(ctx, app);
}

/// Live apply + debounced save.
fn apply_and_save(ctx: &egui::Context, app: &mut SoyuzApp) {
    if app.gui.settings.draft != app.gui.settings.applied {
        let draft = app.gui.settings.draft.clone();
        crate::services::config_watch::apply_config(&mut app.core, &crate::host::EguiHost::new(ctx), draft.clone());
        app.gui.settings.applied = draft;
        app.core.config_save.schedule();
    }
    pump_save(ctx, app);
}

/// Navigation column, content and (with `own_close`) the close button inside `rect`.
/// Returns `true` to close.
fn body(ui: &mut Ui, app: &mut SoyuzApp, p: &Palette, rect: Rect, id: Id, own_close: bool) -> bool {
    let mut close_now = false;
    let nav = Rect::from_min_size(rect.min, vec2(nav_w().min((rect.width() * 0.31).max(192.0)), rect.height()));
    let content = Rect::from_min_max(pos2(nav.right(), rect.top()), rect.max);
    let r = if own_close { crate::theme::tokens::radius::scaled(14) } else { 0 };
    ui.painter().rect_filled(
        nav,
        CornerRadius { nw: r, sw: crate::theme::tokens::radius::scaled(if own_close { 14 } else { 8 }), ne: 0, se: 0 },
        p.bg_window,
    );
    ui.painter().line_segment(
        [pos2(nav.right(), nav.top()), pos2(nav.right(), nav.bottom())],
        Stroke::new(1.0, p.border_subtle),
    );
    let mut nav_ui =
        ui.new_child(UiBuilder::new().max_rect(nav.shrink2(vec2(12.0, 14.0))).layout(Layout::top_down(Align::Min)));
    if sidebar(&mut nav_ui, app, p) {
        close_now = true;
    }
    widgets::set_show_advanced(ui.ctx(), app.gui.settings.draft.general.advanced_settings);
    let mut inner = content.shrink2(vec2(if content.width() < 540.0 { 14.0 } else { 28.0 }, 18.0));
    inner.max.x = inner.max.x.min(inner.min.x + CONTENT_MAX_W);
    // Room for the close button in the top right corner (ours, or the title bar's).
    let close_w =
        if own_close { 30.0 } else { (crate::ui::titlebar::CONTROL_W - (content.right() - inner.right())).max(0.0) };
    let mut c_ui = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
    content_area(&mut c_ui, app, p, close_w);
    if own_close {
        let cr = Rect::from_center_size(pos2(rect.right() - 22.0, rect.top() + 22.0), vec2(26.0, 26.0));
        let cresp = ui.interact(cr, id.with("close"), Sense::click()).on_hover_text(tr!("settings-close-tooltip"));
        crate::ui::a11y::button(&cresp, tr!("settings-close"));
        if cresp.has_focus() {
            crate::ui::widgets::focus_ring(ui, cr);
        }
        if cresp.hovered() {
            ui.painter().rect_filled(cr, crate::theme::tokens::radius::same(6), p.bg_surface3);
        }
        ui.painter().text(cr.center(), Align2::CENTER_CENTER, ph::X, icons::font(14.0), p.text_secondary);
        if cresp.clicked() {
            close_now = true;
        }
    }
    close_now
}

/// The settings window drawn inside the app window (an egui modal).
fn in_window(ctx: &egui::Context, app: &mut SoyuzApp, p: &Palette, ease: f32) {
    let screen = ctx.content_rect();
    let size = vec2((screen.width() - 48.0).clamp(560.0, 1000.0), (screen.height() - 48.0).clamp(400.0, 700.0));
    let id = Id::unique("soyuz.settings");
    let frame = Frame::new()
        .fill(p.bg_surface1)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(crate::theme::tokens::radius::same(14))
        .inner_margin(Margin::ZERO)
        .shadow(p.shadow(crate::theme::tokens::shadow::OVERLAY));
    let mut close_now = false;
    let resp = Modal::new(id)
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(((if p.dark { 130.0 } else { 80.0 }) * ease) as u8))
        .show(ctx, |ui| {
            ui.set_opacity(ease);
            crate::ui::a11y::container(ui.ctx(), ui.unique_id(), egui::accesskit::Role::Dialog, tr!("settings-title"));
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            close_now = body(ui, app, p, rect, id, true);
        });
    let s = 0.98 + 0.02 * ease;
    let c = screen.center();
    ctx.set_transform_layer(LayerId::new(Order::Foreground, id), TSTransform::new(c.to_vec2() * (1.0 - s), s));
    if (resp.backdrop_response.clicked() && app.gui.settings.recorder.is_none() && app.gui.settings.picker.is_none())
        || close_now
    {
        close(app);
        return;
    }
    show_picker(ctx, app);
    apply_and_save(ctx, app);
}

fn pump_save(ctx: &egui::Context, app: &mut SoyuzApp) {
    crate::models::settings::pump(&mut app.core, &crate::host::EguiHost::new(ctx));
}

pub use crate::models::settings::update_config;

fn apply_recorded(s: &mut SettingsState, target: RecordTarget, binding: String) {
    match target {
        RecordTarget::Action(a) => {
            let km = &key_cache(s).keymap;
            let mut list = keybindings::current_bindings(km, &a);
            if !list.contains(&binding) {
                list.push(binding);
            }
            keybindings::set_override(&mut s.draft, &a, list);
        }
        RecordTarget::Bookmark(i) => {
            if let Some(b) = s.draft.bookmarks.get_mut(i) {
                b.hotkey = binding;
            }
        }
        RecordTarget::Command(i) => {
            if let Some(c) = s.draft.custom_commands.get_mut(i) {
                c.hotkey = binding;
            }
        }
    }
}

/// Left column: search, sections, file actions. Returns `true` to close.
fn sidebar(ui: &mut Ui, app: &mut SoyuzApp, p: &Palette) -> bool {
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        crate::ui::widgets::icon_label(ui, icons::icon(ph::GEAR_SIX, 18.0).color(p.accent));
        ui.label(RichText::new(tr!("settings-title")).font(crate::theme::font::heading(17.0)).color(p.text_primary));
    });
    ui.add_space(12.0);
    let s = &mut app.gui.settings;
    if mode_toggle(ui, p, &mut s.draft.general.advanced_settings) {
        if !s.draft.general.advanced_settings && section_advanced(s.section) {
            s.section = Section::General;
        }
        s.scroll_top = true;
        s.confirm_reset = None;
    }
    ui.add_space(8.0);
    let search_id = Id::unique("soyuz.settings.search");
    // Typing anywhere (with nothing focused) starts a search.
    let typing = ui.ctx().memory(|m| m.focused().is_none())
        && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if !t.trim().is_empty())));
    if s.focus_search || typing {
        ui.ctx().memory_mut(|m| m.request_focus(search_id));
        s.focus_search = false;
    }
    let can_clear = !s.query.is_empty();
    ui.horizontal(|ui| {
        let width = ui.available_width() - if can_clear { 26.0 + ui.spacing().item_spacing.x } else { 0.0 };
        let search = ui.add(
            TextEdit::singleline(&mut s.query)
                .id(search_id)
                .hint_text(
                    RichText::new(format!("{}  {}", ph::MAGNIFYING_GLASS, tr!("settings-search-hint")))
                        .color(p.text_tertiary),
                )
                .desired_width(width.max(40.0))
                .margin(Margin::symmetric(10, 7)),
        );
        crate::ui::a11y::name(&search, tr!("settings-search-hint"));
        if search.changed() {
            s.scroll_top = true;
        }
        if can_clear {
            let clear = widgets::small_button(ui, Some(ph::X), "", false).on_hover_text(tr!("settings-clear"));
            crate::ui::a11y::name(&clear, tr!("settings-clear"));
            if clear.clicked() {
                s.query.clear();
                s.scroll_top = true;
                search.request_focus();
            }
        }
    });
    ui.add_space(10.0);
    let searching = !s.query.trim().is_empty();
    // The section list scrolls when the window is too short for it, so it never runs
    // under the footer (status + "Edit config.toml").
    let advanced = s.draft.general.advanced_settings;
    let footer_h = if advanced { 68.0 } else { 30.0 };
    let listed = visible_sections(s);
    egui::ScrollArea::vertical()
        .id_salt("soyuz.settings.nav")
        .max_height((ui.available_height() - footer_h).max(64.0))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for sec in listed.iter().copied() {
                if starts_group(sec, &listed) {
                    ui.add_space(2.0);
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line.shrink2(vec2(10.0, 0.0)), 0.0, p.border_subtle);
                    ui.add_space(2.0);
                }
                let active = !searching && s.section == sec;
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                crate::ui::a11y::tab(&resp, sec.title(), active);
                if resp.has_focus() {
                    crate::ui::widgets::focus_ring(ui, r);
                }
                let hover = ui.ctx().anim_bool(resp.id.with("h"), resp.hovered(), crate::theme::anim(ui.ctx(), 0.1));
                if active {
                    if s.scroll_top {
                        resp.scroll_to_me(None);
                    }
                    ui.painter().rect_filled(r, crate::theme::tokens::radius::same(7), p.accent_subtle);
                    ui.painter().rect_filled(
                        Rect::from_min_size(pos2(r.left(), r.center().y - 8.0), vec2(3.0, 16.0)),
                        crate::theme::tokens::radius::same(2),
                        p.accent,
                    );
                } else if hover > 0.0 {
                    ui.painter().rect_filled(
                        r,
                        crate::theme::tokens::radius::same(7),
                        p.bg_surface3.gamma_multiply(hover),
                    );
                }
                let fg = if active { p.text_primary } else { p.text_secondary };
                let glyph_font = if active { icons::font_fill(15.0) } else { icons::font(15.0) };
                ui.painter().text(
                    pos2(r.left() + 14.0, r.center().y),
                    Align2::LEFT_CENTER,
                    section_icon(sec),
                    glyph_font,
                    if active { p.accent } else { p.text_tertiary },
                );
                ui.painter().text(
                    pos2(r.left() + 38.0, r.center().y),
                    Align2::LEFT_CENTER,
                    sec.title(),
                    crate::theme::font::ui(13.0),
                    fg,
                );
                if sec == Section::Keyboard {
                    let n = key_cache(s)
                        .conflicts
                        .iter()
                        .filter(|c| c.kind != crate::keys::conflicts::ConflictKind::Shadowed)
                        .count();
                    if n > 0 {
                        let badge = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(20.0, 16.0));
                        ui.painter().rect_filled(
                            badge,
                            crate::theme::tokens::radius::same(8),
                            p.danger.gamma_multiply(0.85),
                        );
                        ui.painter().text(
                            badge.center(),
                            Align2::CENTER_CENTER,
                            n.to_string(),
                            crate::theme::font::ui(10.0),
                            Color32::WHITE,
                        );
                    }
                }
                if resp.clicked() {
                    s.section = sec;
                    s.query.clear();
                    s.scroll_top = true;
                }
            }
        });
    // Bottom: save status + config file shortcuts.
    let mut close = false;
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        let status = if app.core.config_save.due.is_some() {
            (ph::CIRCLE_NOTCH, tr!("settings-status-saving"), p.text_tertiary)
        } else if app.core.config_save.flashed.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
            (ph::CHECK_CIRCLE, tr!("settings-status-saved"), p.success)
        } else {
            (ph::CHECK, tr!("settings-status-live"), p.text_tertiary)
        };
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            crate::ui::widgets::icon_label(ui, icons::icon(status.0, 12.0).color(status.2));
            ui.label(RichText::new(status.1).size(crate::theme::font::px(11.0)).color(status.2));
        });
        if advanced {
            ui.add_space(4.0);
            if nav_link(ui, p, ph::FILE_CODE, tr!("settings-edit-config")) {
                app.core.cmds.push(crate::cmd::Cmd::Action(soyuz_core::config::Action::EditConfigFile));
                close = true;
            }
        }
    });
    close
}

/// The Simple / Advanced switch above the search field: two halves of one
/// pill, the chosen one filled. Returns `true` when the mode changed.
fn mode_toggle(ui: &mut Ui, p: &Palette, advanced: &mut bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let round = crate::theme::tokens::radius::same(8);
    ui.painter().rect_filled(rect, round, p.bg_surface2);
    ui.painter().rect_stroke(rect, round, Stroke::new(1.0, p.border_subtle), StrokeKind::Inside);
    let half = (rect.width() - 4.0) / 2.0;
    let t = ui.ctx().anim_bool(Id::unique("soyuz.settings.mode.t"), *advanced, crate::theme::anim(ui.ctx(), 0.14));
    let thumb =
        Rect::from_min_size(pos2(rect.left() + 2.0 + half * t, rect.top() + 2.0), vec2(half, rect.height() - 4.0));
    ui.painter().rect_filled(thumb, crate::theme::tokens::radius::same(6), p.accent_subtle);
    ui.painter().rect_stroke(
        thumb,
        crate::theme::tokens::radius::same(6),
        Stroke::new(1.0, p.accent.gamma_multiply(0.5)),
        StrokeKind::Inside,
    );
    let mut changed = false;
    for (i, (value, label)) in
        [(false, tr!("settings-mode-simple")), (true, tr!("settings-mode-advanced"))].into_iter().enumerate()
    {
        let r = Rect::from_min_size(pos2(rect.left() + 2.0 + half * i as f32, rect.top() + 2.0), thumb.size());
        let resp = ui
            .interact(r, Id::unique(("soyuz.settings.mode", i)), Sense::click())
            .on_hover_text(tr!("settings-mode-tooltip"));
        let on = *advanced == value;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, label));
        if resp.has_focus() {
            crate::ui::widgets::focus_ring(ui, r);
        }
        let fg = if on {
            p.text_primary
        } else if resp.hovered() {
            p.text_secondary
        } else {
            p.text_tertiary
        };
        let font = if on { crate::theme::font::semibold(12.0) } else { crate::theme::font::ui(12.0) };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, label, font, fg);
        if resp.clicked() && !on {
            *advanced = value;
            changed = true;
        }
    }
    changed
}

fn nav_link(ui: &mut Ui, p: &Palette, glyph: &str, label: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    crate::ui::a11y::button(&resp, label);
    if resp.hovered() {
        ui.painter().rect_filled(r, crate::theme::tokens::radius::same(6), p.bg_surface3);
    }
    if resp.has_focus() {
        crate::ui::widgets::focus_ring(ui, r);
    }
    let fg = if resp.hovered() { p.accent } else { p.text_secondary };
    ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, glyph, icons::font(13.0), fg);
    ui.painter().text(
        pos2(r.left() + 36.0, r.center().y),
        Align2::LEFT_CENTER,
        label,
        crate::theme::font::ui(12.0),
        fg,
    );
    resp.clicked()
}

fn content_area(ui: &mut Ui, app: &mut SoyuzApp, p: &Palette, close_w: f32) {
    let searching = !app.gui.settings.query.trim().is_empty();
    let sec = app.gui.settings.section;
    if searching || app.gui.settings.confirm_reset != Some(sec) {
        app.gui.settings.confirm_reset = None;
    }
    let compact = ui.available_width() < crate::theme::font::grow(490.0);
    // Header.
    ui.horizontal(|ui| {
        if searching {
            ui.set_max_width((ui.available_width() - close_w).max(60.0));
            ui.add(
                egui::Label::new(
                    RichText::new(tr!("settings-search-results", query = app.gui.settings.query.trim()))
                        .font(crate::theme::font::heading(19.0))
                        .color(p.text_primary),
                )
                .truncate(),
            );
        } else {
            crate::ui::widgets::icon_label(ui, icons::icon(section_icon(sec), 20.0).color(p.accent));
            ui.label(RichText::new(sec.title()).font(crate::theme::font::heading(19.0)).color(p.text_primary));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(close_w);
                if sec != Section::Advanced
                    && widgets::small_button(
                        ui,
                        Some(ph::ARROW_COUNTER_CLOCKWISE),
                        if compact { "" } else { tr!("settings-reset-section") },
                        false,
                    )
                    .on_hover_text(tr!("settings-reset-section-tooltip"))
                    .clicked()
                {
                    app.gui.settings.confirm_reset = Some(sec);
                }
            });
        }
    });
    if !searching {
        ui.label(RichText::new(sec.description()).size(crate::theme::font::px(12.0)).color(p.text_secondary));
    }
    if app.gui.settings.confirm_reset == Some(sec) {
        ui.add_space(6.0);
        Frame::new().fill(p.bg_surface2).corner_radius(crate::theme::tokens::radius::same(8)).inner_margin(10).show(
            ui,
            |ui| {
                ui.label(tr!("settings-confirm-reset", section = sec.title()));
                ui.horizontal_wrapped(|ui| {
                    if widgets::small_button(ui, None, tr!("common-cancel"), false).clicked() {
                        app.gui.settings.confirm_reset = None;
                    }
                    if widgets::small_button(ui, None, tr!("common-reset"), true).clicked() {
                        let s = &mut app.gui.settings;
                        let mode = s.draft.general.advanced_settings;
                        sec.reset(&mut s.draft);
                        s.draft.general.advanced_settings = mode;
                        s.confirm_reset = None;
                        s.scroll_top = true;
                        app.core.ui.toasts.push(Toast::info(tr!("settings-reset-section-done", section = sec.title())));
                    }
                });
            },
        );
    }
    ui.add_space(4.0);
    let scroll_top = std::mem::take(&mut app.gui.settings.scroll_top);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("soyuz.settings.scroll", sec as u8, searching))
        .auto_shrink([false, false]);
    if scroll_top {
        area = area.vertical_scroll_offset(0.0);
    }
    area.show(ui, |ui| {
        ui.set_width(ui.available_width() - 6.0);
        let q = app.gui.settings.query.trim().to_string();
        if searching {
            let mut any = false;
            for s in Section::ALL {
                ui.ctx().data_mut(|d| d.insert_temp(widgets::search_section_id(), s));
                any |= page(ui, app, s, &q);
            }
            ui.ctx().data_mut(|d| d.remove::<Section>(widgets::search_section_id()));
            if !any {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    crate::ui::widgets::icon_label(ui, icons::icon(ph::MAGNIFYING_GLASS, 28.0).color(p.text_tertiary));
                    ui.label(RichText::new(tr!("settings-search-empty")).color(p.text_secondary));
                });
            }
        } else {
            let _ = widgets::take_hidden(ui.ctx());
            page(ui, app, sec, "");
            let hidden = widgets::take_hidden(ui.ctx());
            if hidden > 0 && hidden_note(ui, p, hidden) {
                app.gui.settings.draft.general.advanced_settings = true;
            }
        }
        ui.add_space(24.0);
    });
}

/// The line under a page in Simple mode: how many advanced rows it leaves out, and a
/// button that switches to Advanced. Returns `true` when that button was clicked.
fn hidden_note(ui: &mut Ui, p: &Palette, hidden: usize) -> bool {
    ui.add_space(16.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.add_space(2.0);
        crate::ui::widgets::icon_label(ui, icons::icon(ph::SLIDERS_HORIZONTAL, 14.0).color(p.text_tertiary));
        ui.label(
            RichText::new(tr!("settings-hidden-advanced", count = hidden))
                .size(crate::theme::font::px(12.0))
                .color(p.text_tertiary),
        );
        widgets::small_button(ui, None, tr!("settings-show-advanced"), false).clicked()
    })
    .inner
}

/// Draw one section's groups (filtered by `q`); returns whether anything was drawn.
fn page(ui: &mut Ui, app: &mut SoyuzApp, sec: Section, q: &str) -> bool {
    match sec {
        Section::General => pages::general(ui, app, q) | system::file_manager(ui, app, q),
        Section::Appearance => appearance::page(ui, app, q),
        Section::Fonts => fonts::page(ui, app, q),
        Section::Views => pages::views(ui, app, q),
        Section::Behaviour => pages::behaviour(ui, app, q),
        Section::Jobs => pages::jobs(ui, app, q),
        Section::Terminal => pages::terminal(ui, app, q),
        Section::TerminalUi => pages::terminal_ui(ui, app, q),
        Section::Preview => pages::preview(ui, app, q),
        Section::Editor => editor::editor(ui, app, q),
        Section::Viewers => viewers::page(ui, app, q),
        Section::Monitor => monitor::page(ui, app, q),
        Section::Keyboard => keybindings::page(ui, app, q),
        Section::Commands => lists::commands(ui, app, q),
        Section::Bookmarks => lists::bookmarks(ui, app, q),
        Section::Scripts => crate::ui::automation::scripts_page::page(ui, app, q),
        Section::Automations => crate::ui::automation::rules_page::page(ui, app, q),
        Section::Ai => ai::page(ui, app, q),
        Section::Advanced => pages::advanced(ui, app, q),
        Section::About => system::about(ui, app, q),
    }
}

/// Start recording a shortcut.
fn record(app: &mut SoyuzApp, target: RecordTarget, title: String) {
    app.gui.settings.recorder = Some(Recorder::new(target, title));
}

/// First free `soyuz-config.toml`, `soyuz-config (2).toml`, … in `dir` (an export never
/// overwrites an earlier one).
fn export_path(dir: &std::path::Path) -> PathBuf {
    (1..1000)
        .map(|n| dir.join(if n == 1 { "soyuz-config.toml".to_string() } else { format!("soyuz-config ({n}).toml") }))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or_else(|| dir.join(format!("soyuz-config-{}.toml", chrono::Local::now().format("%Y%m%d-%H%M%S"))))
}

/// Default folder for export / import: Downloads, else home.
fn transfer_dir() -> PathBuf {
    let dir = soyuz_fs::home().join("Downloads");
    if dir.is_dir() { dir } else { soyuz_fs::home() }
}

/// Open the in-app save picker for exporting the configuration.
pub fn start_export(app: &mut SoyuzApp) {
    use crate::ui::path_picker::{PathPicker, PickMode};
    let dir = transfer_dir();
    let name = export_path(&dir).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let picker = PathPicker::new(tr!("settings-export-title"), PickMode::Save, dir, &name, &["toml"]);
    app.gui.settings.picker = Some((PickPurpose::Export, picker));
}

/// Open the in-app picker for importing a configuration file.
fn start_import(app: &mut SoyuzApp) {
    use crate::ui::path_picker::{PathPicker, PickMode};
    let picker = PathPicker::new(tr!("settings-import-title"), PickMode::Open, transfer_dir(), "", &["toml"]);
    app.gui.settings.picker = Some((PickPurpose::Import, picker));
}

/// Open the picker for importing a theme file (copied into the themes folder).
fn start_theme_import(app: &mut SoyuzApp) {
    use crate::ui::path_picker::{PathPicker, PickMode};
    let picker = PathPicker::new(tr!("settings-theme-import-title"), PickMode::Open, transfer_dir(), "", &["toml"]);
    app.gui.settings.picker = Some((PickPurpose::ThemeImport, picker));
}

/// Open the save picker for exporting the current colors as a theme file.
fn start_theme_export(app: &mut SoyuzApp) {
    use crate::ui::path_picker::{PathPicker, PickMode};
    let dir = crate::theme::library::themes_dir();
    let _ = std::fs::create_dir_all(&dir);
    let base = crate::theme::themes::slug(&app.gui.settings.draft.appearance.color_theme);
    let name = format!("{base}-custom.toml");
    let picker = PathPicker::new(tr!("settings-theme-export-title"), PickMode::Save, dir, &name, &["toml"]);
    app.gui.settings.picker = Some((PickPurpose::ThemeExport, picker));
}

/// Open the program browser for the default-app rule `rule`.
pub(super) fn start_default_app_pick(app: &mut SoyuzApp, rule: usize) {
    let picker = crate::ui::path_picker::PathPicker::programs(
        tr!("dialogs-openwith-browse-title"),
        crate::models::requests::open_with::browse_start(&app.gui.settings.draft.open),
    );
    app.gui.settings.picker = Some((PickPurpose::DefaultAppProgram(rule), picker));
}

/// Write the draft's resolved palettes (theme + accent + overrides) as a theme file.
fn export_theme(app: &mut SoyuzApp, path: &std::path::Path) {
    let d = &app.gui.settings.draft;
    let (mut dark, mut light, _) = crate::theme::resolve(&d.appearance);
    let _ = dark.apply_overrides(&d.theme.colors);
    let _ = light.apply_overrides(&d.theme.colors);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "custom".into());
    let def = crate::theme::themes::ThemeDef::from_palettes(&stem, &stem, &dark, &light);
    match soyuz_fs::write_atomic(path, def.to_toml().as_bytes()) {
        Ok(()) => {
            app.core.ui.toasts.push(Toast::success(tr!("settings-theme-exported")).body(path.display().to_string()));
        }
        Err(e) => {
            app.core.ui.toasts.push(Toast::error(tr!("settings-theme-export-failed")).body(e.to_string()));
        }
    }
}

/// Validate a theme file, copy it into the themes folder and select it.
fn import_theme(app: &mut SoyuzApp, path: &std::path::Path) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            app.core.ui.toasts.push(Toast::error(tr!("settings-theme-import-failed")).body(e.to_string()));
            return;
        }
    };
    match crate::theme::library::import(&text, &stem) {
        Ok((t, warnings)) => {
            app.gui.settings.draft.appearance.color_theme = t.id.clone();
            app.gui.settings.draft.appearance.high_contrast = false;
            let toast = if warnings.is_empty() {
                Toast::success(tr!("settings-theme-imported", name = &t.name))
            } else {
                Toast::warning(tr!("settings-theme-imported-warnings", name = &t.name)).body(warnings.join("\n"))
            };
            app.core.ui.toasts.push(toast);
        }
        Err(e) => {
            app.core.ui.toasts.push(Toast::error(tr!("settings-theme-invalid")).body(e));
        }
    }
}

/// Draw the export / import picker; act on its result.
fn show_picker(ctx: &egui::Context, app: &mut SoyuzApp) {
    use crate::ui::path_picker::PickResult;
    let Some((purpose, picker)) = app.gui.settings.picker.as_mut() else { return };
    let purpose = *purpose;
    match picker.show(ctx) {
        PickResult::Pending => {}
        PickResult::Cancelled => {
            log::debug!("export / import picker cancelled");
            app.gui.settings.picker = None
        }
        PickResult::Picked(path) => {
            let picked_name = picker.picked_name();
            app.gui.settings.picker = None;
            match purpose {
                PickPurpose::Export => {
                    export(app, path);
                }
                PickPurpose::Import => import(app, &path),
                PickPurpose::ThemeExport => export_theme(app, &path),
                PickPurpose::ThemeImport => import_theme(app, &path),
                PickPurpose::FfmpegDir => media::picked(app, &path),
                PickPurpose::DefaultAppProgram(i) => {
                    if let Some(rule) = app.gui.settings.draft.open.default_apps.get_mut(i) {
                        if rule.name.trim().is_empty() {
                            rule.name = picked_name.unwrap_or_else(|| {
                                path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
                            });
                        }
                        rule.id.clear();
                        rule.args.clear();
                        rule.program = path;
                    }
                }
            }
        }
    }
}

/// Write the active config to `path` (keeps that file's comments when it exists).
fn export(app: &mut SoyuzApp, path: PathBuf) -> Option<PathBuf> {
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let text = match config::to_string_preserving(&existing, &app.core.config) {
        Ok(t) => t,
        Err(e) => {
            app.core.ui.toasts.push(Toast::error(tr!("settings-export-failed")).body(e.to_string()));
            return None;
        }
    };
    match soyuz_fs::write_atomic(&path, text.as_bytes()) {
        Ok(()) => {
            app.core.ui.toasts.push(Toast::success(tr!("settings-exported")).body(path.display().to_string()));
            Some(path)
        }
        Err(e) => {
            app.core.ui.toasts.push(Toast::error(tr!("settings-export-failed")).body(e.to_string()));
            None
        }
    }
}

/// Import a config file into the draft (applies live, saved shortly after).
fn import(app: &mut SoyuzApp, path: &std::path::Path) {
    match config::load(path) {
        Ok(loaded) => {
            app.gui.settings.draft = loaded.config;
            let mut t = Toast::success(tr!("settings-imported"));
            if !loaded.warnings.is_empty() {
                t = Toast::warning(tr!("settings-imported-warnings")).body(loaded.warnings.join("\n"));
            }
            app.core.ui.toasts.push(t);
        }
        Err(e) => {
            app.core.ui.toasts.push(Toast::error(tr!("settings-import-failed")).body(e.to_string()));
        }
    }
}

/// A pill showing a chord binding with a hover "×"; returns (clicked, remove clicked).
fn binding_chip(ui: &mut Ui, p: &Palette, binding: &str, conflict: bool, removable: bool) -> (bool, bool) {
    let w = crate::ui::palette::widgets::chips_width(ui, binding) + if removable { 18.0 } else { 6.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let hover = resp.hovered();
    let fill = if conflict {
        p.danger.gamma_multiply(0.18)
    } else if hover {
        p.bg_surface3
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, crate::theme::tokens::radius::same(7), fill);
    if conflict {
        ui.painter().rect_stroke(
            rect,
            crate::theme::tokens::radius::same(7),
            Stroke::new(1.0, p.danger.gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
    }
    let right = if removable { rect.right() - 16.0 } else { rect.right() - 3.0 };
    crate::ui::palette::widgets::paint_chips(ui, p, binding, right, rect.center().y, false);
    let mut removed = false;
    if removable {
        let xr = Rect::from_center_size(pos2(rect.right() - 9.0, rect.center().y), vec2(14.0, 14.0));
        let xresp = ui.interact(xr, resp.id.with("x"), Sense::click());
        let c = if xresp.hovered() {
            p.danger
        } else if hover {
            p.text_secondary
        } else {
            p.text_tertiary.gamma_multiply(0.6)
        };
        ui.painter().text(xr.center(), Align2::CENTER_CENTER, ph::X, icons::font(10.0), c);
        removed = xresp.clicked();
    }
    (resp.clicked() && !removed, removed)
}

#[cfg(test)]
mod mode_tests {
    use super::*;

    #[test]
    fn simple_mode_lists_the_everyday_sections_and_the_open_one() {
        let mut s = SettingsState::default();
        assert!(!s.draft.general.advanced_settings, "Simple is the default");
        let listed = visible_sections(&s);
        assert!(listed.contains(&Section::General) && listed.contains(&Section::Terminal));
        assert!(listed.contains(&Section::About));
        assert!(!listed.contains(&Section::Monitor) && !listed.contains(&Section::Advanced));
        // A section opened from elsewhere (the monitor's own settings button) stays listed.
        s.section = Section::Monitor;
        assert!(visible_sections(&s).contains(&Section::Monitor));
        // Advanced lists every section, in order.
        s.draft.general.advanced_settings = true;
        assert_eq!(visible_sections(&s), Section::ALL);
    }

    #[test]
    fn dividers_split_the_list_in_both_modes() {
        let mut s = SettingsState::default();
        let simple = visible_sections(&s);
        assert!(starts_group(Section::About, &simple), "About closes the list when Advanced is not listed");
        s.draft.general.advanced_settings = true;
        let all = visible_sections(&s);
        assert!(starts_group(Section::Advanced, &all) && !starts_group(Section::About, &all));
        assert!(!starts_group(Section::General, &all));
    }
}

#[cfg(test)]
mod export_tests {
    #[test]
    fn export_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let first = super::export_path(dir.path());
        assert_eq!(first, dir.path().join("soyuz-config.toml"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(super::export_path(dir.path()), dir.path().join("soyuz-config (2).toml"));
    }

    #[test]
    fn every_section_is_translated() {
        for s in super::Section::ALL {
            for l in [soyuz_core::Locale::EnUs, soyuz_core::Locale::TrTr] {
                let k = format!("settings-section-{}", s.id());
                assert!(crate::i18n::has_in(&k, l), "{k}");
                assert!(crate::i18n::has_in(&format!("{k}-desc"), l), "{k}-desc");
            }
        }
        assert_eq!(super::Section::Views.english_title(), "Views & layout");
    }
}
