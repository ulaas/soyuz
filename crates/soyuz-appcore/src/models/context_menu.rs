//! The file list's context menus as data: what the GUI's right-click menu and the
//! terminal UI's popup menu (Shift+F10, right click) show and run.
//!
//! [`pane_menu`] builds the entries for a pane: the items menu when the menu targets the
//! selection ([`ContextTarget::Items`] with a non-empty selection), else the background
//! menu of the folder. Each frontend draws the [`Entry`] tree its own way (the GUI with its
//! menu widgets and Phosphor glyphs, the terminal UI with `widgets::Menu`) and hands an
//! activated entry's [`Run`] to [`run`]. The GUI's toolbar reuses the View / Sort /
//! Group-by sections ([`view_mode_entries`], [`sort_entries`], [`group_entries`]).
//!
//! Two entries depend on the frontend and are left to it: [`Entry::OpenWith`] (the
//! "Open with" submenu: the app lookup is slow and cached per frontend) and
//! [`Entry::FolderColor`] (colour swatches and emblems).
//!
//! `[context_menu] hide` (action names, [`MENU_ACTIONS`]) leaves the matching action
//! entries out. The rest of `[context_menu]` shapes the pane menus: `quick_bar` (an
//! [`Entry::Strip`] of icon buttons on top), `grouped` (Copy as / Send to / Terminal /
//! Tools / Paste special / Media submenus), `compact` + `extended` (those actions go to a
//! "More" submenu unless the menu was opened with Shift+right-click:
//! `Pane::context_full`), `contextual_first`, `inline_tags` (a strip of tag dots) and
//! `collapse_commands`.

use std::path::PathBuf;

use soyuz_core::config::{Action, CommandContext, Config, Keymap, SidebarSection};
use soyuz_core::{Column, HashAlgo, Location, SortDir, ViewMode};

use crate::actions::GROUPS;
use crate::cmd::Cmd;
use crate::icon::IconId;
use crate::keys::chord_label;
use crate::models::tools::ToolCmd;
use crate::ops::fileops::FileOps;
use crate::services::folder_colors::FolderColor;
use crate::state::pane::{ContextTarget, Pane, PaneId};

/// The icon of an entry: a core [`IconId`], a few glyphs only menus use, or a colour tag
/// dot (drawn by the frontend).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuIcon {
    None,
    Id(IconId),
    ChartPieSlice,
    Check,
    CheckCircle,
    DotsThree,
    Files,
    Hash,
    ArrowsMerge,
    ArrowsSplit,
    Package,
    Prohibit,
    SlidersHorizontal,
    TrayArrowDown,
    Plus,
    PushPinSlash,
    X,
    ArrowLineRight,
    /// Disconnect (a server).
    Plugs,
    /// Eject a drive (device menus).
    Eject,
    /// Unlock an encrypted volume (device menus).
    LockOpen,
    /// No glyph, but the icon column stays (unticked rows of a ticked list).
    Blank,
    /// A dot of tag colour `0..8` (tab groups).
    Dot(u8),
    /// Colour tag `tag` (0-based), with a check mark when every selected item has it.
    Tag {
        tag: u8,
        checked: bool,
    },
}

/// How an item is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemStyle {
    /// Icon, label, chord.
    Plain,
    /// A check box row (label, chord), no icon.
    Check(bool),
}

/// What activating an entry does ([`run`]).
#[derive(Clone, Debug)]
pub enum Run {
    /// Queue a core command.
    Cmd(Cmd),
    /// Queue a tool command (`models::tools::queue`).
    Tool(ToolCmd),
    /// Clear the recent-files list, then refresh `pane`.
    ClearRecent(PaneId),
    /// Set (or clear) the colour of folders.
    FolderColor(Vec<PathBuf>, Option<FolderColor>),
    /// A terminal session tab's command ([`terminal_tab`]): queued for the frontend that
    /// drew the strip ([`take_terminal_tab_cmds`], [`apply_terminal_tab`]).
    Terminal(TermTabCmd),
}

/// A clickable row.
#[derive(Clone, Debug)]
pub struct Item {
    pub icon: MenuIcon,
    pub label: String,
    /// The key that runs it anyway (or a script / command hotkey hint).
    pub chord: Option<String>,
    pub enabled: bool,
    pub style: ItemStyle,
    /// `None`: activating it only closes the menu.
    pub run: Option<Run>,
    /// Activating it keeps the menu open (column toggles).
    pub keep_open: bool,
    /// Why it is disabled, or what it does: the GUI's hover text (`None`: none).
    pub tip: Option<&'static str>,
}

/// Which submenu (frontends size them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmenuKind {
    View,
    SortBy,
    GroupBy,
    Extract,
    Tags,
    Ai,
    Checksum,
    /// "Add to group" (tab menu).
    TabGroups,
    /// "Move to window" (tab menu).
    Windows,
    /// Copy path / name.
    CopyAs,
    /// Other pane, shelf, quick share, favourites.
    SendTo,
    /// Terminal here / external terminal.
    Terminal,
    /// Disk usage, duplicates, compare, split, attributes, checksums.
    Tools,
    /// The media tools (Phase V).
    Media,
    /// Paste as link / paste and verify.
    PasteSpecial,
    /// Custom commands and script actions (`[context_menu] collapse_commands`).
    Commands,
    /// The `[context_menu] extended` rows of a compact menu.
    More,
    /// The system's tools on This PC (`models::system_tools`).
    System,
    /// "Show section" (sidebar section header): the hidden sidebar sections.
    SidebarSections,
}

/// What a [`Entry::Strip`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripKind {
    /// Icon buttons for the common actions (`[context_menu] quick_bar`).
    QuickBar,
    /// Colour tag dots, then "Clear tags" (`[context_menu] inline_tags`).
    Tags,
}

/// A submenu row.
#[derive(Clone, Debug)]
pub struct Submenu {
    pub kind: SubmenuKind,
    pub icon: MenuIcon,
    pub label: String,
    pub items: Vec<Entry>,
}

/// A menu row.
#[derive(Clone, Debug)]
pub enum Entry {
    Item(Item),
    Submenu(Submenu),
    Separator,
    /// A heading row (not clickable).
    Caption(String),
    /// "Open with" for this file: the frontend lists the apps it found.
    OpenWith(PathBuf),
    /// "Folder color" for these folders (swatches, emblems).
    FolderColor(Vec<PathBuf>),
    /// A row of icon items side by side (a frontend that only draws lists shows them as
    /// rows: the terminal UI).
    Strip(StripKind, Vec<Item>),
}

/// What the menus depend on besides the pane.
pub struct MenuCtx<'a> {
    pub config: &'a Config,
    pub keymap: &'a Keymap,
    /// Something to paste (Soyuz's clipboard or files on the system clipboard).
    pub has_clip: bool,
    /// Dual pane is shown (copy / move to the other pane).
    pub dual: bool,
    pub show_hidden: bool,
    pub checkbox_mode: bool,
    /// The frontend can start programs elevated ("Run as administrator"; not the terminal
    /// UI, whose screen the elevation prompt would fight for).
    pub can_elevate: bool,
}

/// Whether Paste has something to paste: Soyuz's own clipboard, or files or a picture on
/// the system clipboard.
pub fn has_clip(fileops: &FileOps) -> bool {
    use crate::services::os_clipboard as os;
    !fileops.clipboard.is_empty() || os::has_files() || os::has_image()
}

/// Carry out an activated entry.
pub fn run(r: Run, cmds: &mut Vec<Cmd>) {
    match r {
        Run::Cmd(c) => cmds.push(c),
        Run::Tool(t) => crate::models::tools::queue(t),
        Run::ClearRecent(pane) => {
            crate::services::recent::clear();
            cmds.push(Cmd::PaneAction(pane, Action::Refresh));
        }
        Run::FolderColor(dirs, color) => crate::services::folder_colors::set_color(&dirs, color),
        Run::Terminal(c) => TERM_TAB_QUEUE.with_borrow_mut(|q| q.push(c)),
    }
}

/// `[context_menu] hide`: whether `a` is left out.
fn is_hidden(config: &Config, a: &Action) -> bool {
    config.context_menu.hide.iter().any(|n| n.trim().parse::<Action>().is_ok_and(|h| &h == a))
}

/// `[context_menu] extended`: whether `a` only shows in the full menu.
fn is_extended(config: &Config, a: &Action) -> bool {
    config.context_menu.extended.iter().any(|n| n.trim().parse::<Action>().is_ok_and(|h| &h == a))
}

/// Parse `[context_menu] hide`; returns warnings for unknown names.
pub fn hide_warnings(names: &[String]) -> Vec<String> {
    names_warnings("hide", names)
}

/// Parse `[context_menu] hide` and `extended`; returns warnings for unknown names.
pub fn config_warnings(cm: &soyuz_core::config::ContextMenu) -> Vec<String> {
    let mut w = names_warnings("hide", &cm.hide);
    w.extend(names_warnings("extended", &cm.extended));
    w
}

fn names_warnings(key: &str, names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| n.trim().parse::<Action>().is_err())
        .map(|n| format!("[context_menu] {key}: unknown action '{n}'"))
        .collect()
}

/// The actions the pane menus can show as rows `[context_menu] hide` and `extended`
/// apply to (the Settings table lists them). Other rows (tools, AI, media, checksums,
/// favourites, the shelf, …) always show.
pub const MENU_ACTIONS: &[Action] = &[
    Action::Open,
    Action::OpenInNewTab,
    Action::OpenWith,
    Action::OpenInEditor,
    Action::RunElevated,
    Action::Cut,
    Action::Copy,
    Action::Paste,
    Action::PasteAsLink,
    Action::PasteAndVerify,
    Action::PreviousVersions,
    Action::Rename,
    Action::Duplicate,
    Action::NewSymlink,
    Action::Delete,
    Action::DeletePermanent,
    Action::CopyPath,
    Action::CopyName,
    Action::CopyToOtherPane,
    Action::MoveToOtherPane,
    Action::QuickShare,
    Action::OpenInTerminal,
    Action::OpenTerminalHere,
    Action::RevealInSystem,
    Action::NewFolder,
    Action::NewFile,
    Action::Refresh,
    Action::SelectAll,
    Action::FolderSize,
    Action::Properties,
];

fn plain(icon: MenuIcon, label: impl Into<String>, chord: Option<String>, enabled: bool, run: Option<Run>) -> Item {
    Item { icon, label: label.into(), chord, enabled, style: ItemStyle::Plain, run, keep_open: false, tip: None }
}

fn item(icon: MenuIcon, label: impl Into<String>, chord: Option<String>, enabled: bool, run: Option<Run>) -> Entry {
    Entry::Item(plain(icon, label, chord, enabled, run))
}

fn check(on: bool, label: impl Into<String>, chord: Option<String>, run: Option<Run>) -> Entry {
    Entry::Item(Item {
        icon: MenuIcon::None,
        label: label.into(),
        chord,
        enabled: true,
        style: ItemStyle::Check(on),
        run,
        keep_open: false,
        tip: None,
    })
}

fn cmd_item(icon: impl Into<MenuIcon>, label: impl Into<String>, c: Cmd) -> Entry {
    item(icon.into(), label, None, true, Some(Run::Cmd(c)))
}

impl From<IconId> for MenuIcon {
    fn from(id: IconId) -> MenuIcon {
        MenuIcon::Id(id)
    }
}

/// Builds rows that run actions on one pane.
struct B<'a> {
    cx: &'a MenuCtx<'a>,
    pane: PaneId,
    /// `[context_menu] extended` actions stay inline (`compact` off, or Shift+right-click).
    full: bool,
    out: Vec<Entry>,
    /// The quick bar's buttons (`[context_menu] quick_bar`).
    bar: Vec<Item>,
    /// The `extended` rows a compact menu leaves out: its "More" submenu.
    more: Vec<Entry>,
}

impl<'a> B<'a> {
    fn new(cx: &'a MenuCtx<'a>, pane: &Pane) -> B<'a> {
        let full = !cx.config.context_menu.compact || pane.context_full;
        B { cx, pane: pane.id, full, out: Vec::new(), bar: Vec::new(), more: Vec::new() }
    }

    fn sub(&self) -> B<'a> {
        B { cx: self.cx, pane: self.pane, full: self.full, out: Vec::new(), bar: Vec::new(), more: Vec::new() }
    }

    fn push(&mut self, e: Entry) {
        self.out.push(e);
    }

    fn sep(&mut self) {
        self.out.push(Entry::Separator);
    }

    fn run(&self, a: Action) -> Option<Run> {
        Some(Run::Cmd(Cmd::PaneAction(self.pane, a)))
    }

    /// An action row with its chord, unless `[context_menu] hide` lists the action; an
    /// `extended` one goes to "More" in a compact menu.
    fn action(&mut self, icon: impl Into<MenuIcon>, label: impl Into<String>, a: Action) {
        debug_assert!(MENU_ACTIONS.contains(&a), "{a:?} is missing from MENU_ACTIONS");
        if is_hidden(self.cx.config, &a) {
            return;
        }
        let more = !self.full && is_extended(self.cx.config, &a);
        let chord = chord_label(self.cx.keymap, &a);
        let row = item(icon.into(), label, chord, true, self.run(a));
        if more { self.more.push(row) } else { self.out.push(row) }
    }

    /// [`Self::action`] as a quick bar button (`[context_menu] quick_bar`), else a row.
    fn bar_action(&mut self, icon: impl Into<MenuIcon>, label: impl Into<String>, a: Action) {
        if !self.cx.config.context_menu.quick_bar {
            return self.action(icon, label, a);
        }
        debug_assert!(MENU_ACTIONS.contains(&a), "{a:?} is missing from MENU_ACTIONS");
        if is_hidden(self.cx.config, &a) {
            return;
        }
        let chord = chord_label(self.cx.keymap, &a);
        let run = self.run(a);
        self.bar_item(plain(icon.into(), label, chord, true, run));
    }

    /// A quick bar button, else a row.
    fn bar_item(&mut self, it: Item) {
        if self.cx.config.context_menu.quick_bar {
            self.bar.push(it);
        } else {
            self.out.push(Entry::Item(it));
        }
    }

    /// An action row with its chord (never hidden).
    fn plain_action(&mut self, icon: impl Into<MenuIcon>, label: impl Into<String>, a: Action) {
        let chord = chord_label(self.cx.keymap, &a);
        let run = self.run(a);
        self.out.push(item(icon.into(), label, chord, true, run));
    }

    /// An action row without a chord (never hidden).
    fn bare_action(&mut self, icon: impl Into<MenuIcon>, label: impl Into<String>, a: Action) {
        let run = self.run(a);
        self.out.push(item(icon.into(), label, None, true, run));
    }

    fn submenu(&mut self, kind: SubmenuKind, icon: impl Into<MenuIcon>, label: impl Into<String>, items: Vec<Entry>) {
        self.out.push(Entry::Submenu(Submenu { kind, icon: icon.into(), label: label.into(), items }));
    }

    /// The rows of `s` as a submenu (`[context_menu] grouped`, two rows or more), else
    /// inline.
    fn group(&mut self, kind: SubmenuKind, icon: impl Into<MenuIcon>, label: impl Into<String>, s: B<'a>) {
        self.more.extend(s.more);
        let rows = s.out.iter().filter(|e| !matches!(e, Entry::Separator)).count();
        if rows > 1 && self.cx.config.context_menu.grouped {
            self.submenu(kind, icon, label, s.out);
        } else {
            self.out.extend(s.out);
        }
    }

    /// The rows a compact menu left out, as "More" here.
    fn more_here(&mut self) {
        if self.more.is_empty() {
            return;
        }
        let more = std::mem::take(&mut self.more);
        self.sep();
        self.submenu(SubmenuKind::More, MenuIcon::DotsThree, tr!("app-ctx-more"), more);
    }

    /// The quick bar, then the rows (separators tidied).
    fn finish(mut self) -> Vec<Entry> {
        self.more_here();
        let mut out = Vec::new();
        if !self.bar.is_empty() {
            out.push(Entry::Strip(StripKind::QuickBar, self.bar));
        }
        out.extend(self.out);
        tidy(out)
    }
}

/// `entries` without leading, trailing or repeated separators and empty submenus (also
/// inside submenus).
fn tidy(entries: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
    for e in entries {
        match e {
            Entry::Separator if matches!(out.last(), None | Some(Entry::Separator)) => {}
            Entry::Submenu(mut s) => {
                s.items = tidy(s.items);
                if !s.items.is_empty() {
                    out.push(Entry::Submenu(s));
                }
            }
            e => out.push(e),
        }
    }
    if matches!(out.last(), Some(Entry::Separator)) {
        out.pop();
    }
    out
}

/// The context menu of `pane`: items (when it targets a non-empty selection) or
/// background.
pub fn pane_menu(cx: &MenuCtx<'_>, pane: &Pane) -> Vec<Entry> {
    match pane.context {
        ContextTarget::Items if !pane.selection.is_empty() => items_menu(cx, pane),
        _ => background_menu(cx, pane),
    }
}

/// `[sync] previous_versions` has a backend on this OS.
fn versions_supported() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

/// The menu of the selected items: quick bar; open; rows for the file's type
/// (`contextual_first`); edit; copy as / send to / terminal; tags, colour, AI, tools,
/// commands; "More" (compact); properties.
pub fn items_menu(cx: &MenuCtx<'_>, pane: &Pane) -> Vec<Entry> {
    use IconId as I;
    let cm = &cx.config.context_menu;
    let mut b = B::new(cx, pane);
    let sel = pane.selected_entries();
    let single = sel.len() == 1;
    let all_dirs = sel.iter().all(|e| e.is_dir_like());
    let first = sel.first().map(|e| (e.path.clone(), e.is_dir_like()));
    let single_dir = single && all_dirs;
    let single_file = single && !all_dirs;
    let in_dir = matches!(pane.location, Location::Dir(_));

    b.action(if all_dirs { I::FolderOpen } else { I::ArrowSquareOut }, tr!("app-ctx-open"), Action::Open);
    if all_dirs {
        b.action(I::Browsers, tr!("app-ctx-open-in-new-tab"), Action::OpenInNewTab);
        if single && let Some((path, _)) = &first {
            b.push(cmd_item(
                I::SquareSplitHorizontal,
                tr!("app-ctx-open-in-other-pane"),
                Cmd::OpenInOtherPane(Location::Dir(path.clone())),
            ));
        }
    }
    if single
        && !is_hidden(cx.config, &Action::OpenWith)
        && let Some((path, false)) = &first
    {
        b.push(Entry::OpenWith(path.clone()));
    }
    if single_file {
        b.action(I::NotePencil, tr!("app-ctx-edit-in-soyuz"), Action::OpenInEditor);
    }
    if cm.contextual_first {
        b.sep();
        contextual_entries(&mut b, pane, &sel);
    }

    b.sep();
    b.bar_action(I::Scissors, tr!("app-ctx-cut"), Action::Cut);
    b.bar_action(I::Copy, tr!("app-ctx-copy"), Action::Copy);
    if single
        && cx.has_clip
        && let Some((path, true)) = &first
    {
        let run = Some(Run::Cmd(Cmd::FileOp(crate::ops::fileops::FileOpCmd::PasteInto(path.clone()))));
        b.bar_item(plain(I::Clipboard.into(), tr!("app-ctx-paste-into-folder"), None, true, run));
    }
    if single && cx.config.sync.previous_versions && versions_supported() && in_dir {
        b.action(I::ClockCounterClockwise, tr!("app-ctx-previous-versions"), Action::PreviousVersions);
    }
    b.bar_action(I::PencilSimple, tr!("app-ctx-rename"), Action::Rename);
    b.bar_action(I::CopySimple, tr!("app-ctx-duplicate"), Action::Duplicate);
    b.action(I::Link, tr!("app-ctx-create-link"), Action::NewSymlink);
    b.bar_action(I::Trash, tr!("app-ctx-move-to-trash"), Action::Delete);
    b.action(I::XCircle, tr!("app-ctx-delete-permanently"), Action::DeletePermanent);

    b.sep();
    let mut s = b.sub();
    s.action(
        I::ClipboardText,
        if single { tr!("app-ctx-copy-path") } else { tr!("app-ctx-copy-paths") },
        Action::CopyPath,
    );
    s.action(I::TextAa, if single { tr!("app-ctx-copy-name") } else { tr!("app-ctx-copy-names") }, Action::CopyName);
    b.group(SubmenuKind::CopyAs, I::ClipboardText, tr!("app-ctx-copy-as"), s);
    let paths: Vec<PathBuf> = sel.iter().map(|e| e.path.clone()).collect();
    let mut s = b.sub();
    if cx.dual {
        s.action(I::CopySimple, tr!("app-ctx-copy-to-other-pane"), Action::CopyToOtherPane);
        s.action(I::ArrowBendDownRight, tr!("app-ctx-move-to-other-pane"), Action::MoveToOtherPane);
    }
    s.push(item(
        MenuIcon::TrayArrowDown,
        tr!("tools-menu-add-to-shelf"),
        None,
        true,
        Some(Run::Tool(ToolCmd::ShelfAdd(paths.clone()))),
    ));
    if !matches!(pane.location, Location::Remote(_)) {
        s.action(I::QrCode, tr!("tools-menu-quick-share"), Action::QuickShare);
    }
    if single_dir && let Some((path, _)) = &first {
        s.push(cmd_item(I::Star, tr!("app-ctx-add-to-favorites"), Cmd::AddFavorite(path.clone())));
    }
    b.group(SubmenuKind::SendTo, I::ArrowBendUpRight, tr!("app-ctx-send-to"), s);
    if single_dir && let Some((path, _)) = &first {
        let mut s = b.sub();
        s.action(I::TerminalWindow, tr!("app-ctx-open-terminal-here"), Action::OpenInTerminal);
        s.push(cmd_item(I::ArrowSquareOut, tr!("app-ctx-open-external-terminal"), Cmd::TerminalAt(path.clone())));
        b.group(SubmenuKind::Terminal, I::TerminalWindow, tr!("app-ctx-terminal"), s);
    }
    if single {
        b.action(I::ArrowSquareUpRight, tr!("app-ctx-reveal-in-system"), Action::RevealInSystem);
    }
    if matches!(pane.location, Location::Recent) {
        b.push(item(
            I::ClockCounterClockwise.into(),
            tr!("tools-menu-remove-from-recent"),
            None,
            true,
            Some(Run::Tool(ToolCmd::ForgetRecent(paths.clone()))),
        ));
    }
    if !cm.contextual_first {
        contextual_entries(&mut b, pane, &sel);
    }
    if in_dir {
        b.bare_action(MenuIcon::Package, tr!("views-archive-compress-menu"), Action::CreateArchive);
    }

    b.sep();
    tag_entries(&mut b, &paths);
    if all_dirs && in_dir {
        b.push(Entry::FolderColor(paths.clone()));
    }
    ai_entries(&mut b, true, single_dir);
    let sel_paths: Vec<(PathBuf, bool)> = sel.iter().map(|e| (e.path.clone(), e.is_dir_like())).collect();
    tool_item_entries(&mut b, &sel_paths);
    let kinds = crate::commands::kinds_for(&pane.location, !all_dirs, sel.iter().any(|e| e.is_dir_like()), false);
    command_and_script_entries(&mut b, &kinds, pane.location.as_fs_path().map(|p| p.to_path_buf()), &paths);
    b.more_here();
    b.sep();
    b.bar_action(I::Info, tr!("app-ctx-properties"), Action::Properties);
    b.finish()
}

/// The rows for the selection's type: run as administrator (one program), extract (any
/// archive) or the rows of a browsed archive, PDF password, media tools, join parts.
fn contextual_entries(b: &mut B<'_>, pane: &Pane, sel: &[&soyuz_core::EntryInfo]) {
    use IconId as I;
    let file = match sel {
        [e] if !e.is_dir_like() => Some(*e),
        _ => None,
    };
    if let Some(e) = file
        && b.cx.can_elevate
        && matches!(pane.location, Location::Dir(_))
        && crate::ops::window::is_elevatable(&e.path, e.mode)
    {
        let label = if cfg!(windows) { tr!("app-ctx-run-as-admin") } else { tr!("app-ctx-run-as-root") };
        b.action(I::ShieldCheck, label, Action::RunElevated);
    }
    let any_archive = sel.iter().any(|e| !e.is_dir_like() && crate::services::archive::is_browsable(&e.path));
    let one_pdf = file.is_some_and(|e| crate::models::archive::is_pdf(&e.path));
    archive_entries(b, &pane.location, any_archive, !sel.is_empty(), one_pdf);
    media_entries(b, &pane.location, sel);
    if let Some(e) = file
        && crate::models::tools::is_part(&e.path)
    {
        b.plain_action(MenuIcon::ArrowsMerge, tr!("tools-menu-join-parts"), Action::JoinFiles);
    }
}

/// The menu of the folder background: quick bar; view / sort / group; paste and new
/// items; terminal, reveal, copy path, favourites, AI; tools; toggles; commands; "More"
/// (compact); properties.
pub fn background_menu(cx: &MenuCtx<'_>, pane: &Pane) -> Vec<Entry> {
    use IconId as I;
    let mut b = B::new(cx, pane);
    b.submenu(SubmenuKind::View, I::SquaresFour, tr!("app-ctx-view"), view_mode_entries(cx.keymap, pane));
    b.submenu(SubmenuKind::SortBy, I::SortAscending, tr!("app-ctx-sort-by"), sort_entries(pane));
    b.submenu(SubmenuKind::GroupBy, I::Rows, tr!("app-ctx-group-by"), group_entries(pane));
    b.sep();
    b.bar_action(I::ArrowClockwise, tr!("app-ctx-refresh"), Action::Refresh);
    if cx.has_clip {
        b.bar_action(I::Clipboard, tr!("app-ctx-paste"), Action::Paste);
        let mut s = b.sub();
        s.action(I::Link, tr!("app-ctx-paste-as-link"), Action::PasteAsLink);
        s.action(I::SealCheck, tr!("app-ctx-paste-and-verify"), Action::PasteAndVerify);
        b.group(SubmenuKind::PasteSpecial, I::Clipboard, tr!("app-ctx-paste-special"), s);
    } else if !is_hidden(cx.config, &Action::Paste) {
        let chord = chord_label(cx.keymap, &Action::Paste);
        b.bar_item(plain(I::Clipboard.into(), tr!("app-ctx-paste"), chord, false, None));
    }
    b.bar_action(I::FolderPlus, tr!("app-ctx-new-folder"), Action::NewFolder);
    b.bar_action(I::FilePlus, tr!("app-ctx-new-file"), Action::NewFile);
    b.action(I::Link, tr!("app-ctx-new-link"), Action::NewSymlink);
    b.sep();
    if let Location::Dir(dir) = &pane.location {
        let mut s = b.sub();
        s.action(I::TerminalWindow, tr!("app-ctx-open-terminal-here"), Action::OpenTerminalHere);
        s.push(cmd_item(I::ArrowSquareOut, tr!("app-ctx-open-external-terminal"), Cmd::TerminalAt(dir.clone())));
        b.group(SubmenuKind::Terminal, I::TerminalWindow, tr!("app-ctx-terminal"), s);
        b.action(I::ArrowSquareUpRight, tr!("app-ctx-reveal-in-system"), Action::RevealInSystem);
        b.action(I::ClipboardText, tr!("app-ctx-copy-folder-path"), Action::CopyPath);
        b.push(cmd_item(I::Star, tr!("app-ctx-add-to-favorites"), Cmd::AddFavorite(dir.clone())));
        ai_entries(&mut b, false, true);
        b.sep();
    }
    if matches!(pane.location, Location::Archive { .. }) {
        archive_entries(&mut b, &pane.location, false, false, false);
        b.sep();
    }
    tool_background_entries(&mut b, &pane.location, cx.dual);
    let hidden = b.run(Action::ToggleHidden);
    b.push(check(cx.show_hidden, tr!("app-ctx-show-hidden"), chord_label(cx.keymap, &Action::ToggleHidden), hidden));
    let boxes = b.run(Action::ToggleCheckboxes);
    b.push(check(cx.checkbox_mode, tr!("app-ctx-item-checkboxes"), None, boxes));
    b.bar_action(I::SelectionAll, tr!("app-ctx-select-all"), Action::SelectAll);
    command_and_script_entries(
        &mut b,
        &[CommandContext::Background],
        pane.location.as_fs_path().map(|p| p.to_path_buf()),
        &[],
    );
    b.more_here();
    b.sep();
    b.bar_action(I::Info, tr!("app-ctx-properties"), Action::Properties);
    b.finish()
}

/// The view modes: icon, action (menus, toolbar, status bar switcher).
pub const MODES: [(ViewMode, IconId, Action); 5] = [
    (ViewMode::Details, IconId::List, Action::ViewDetails),
    (ViewMode::List, IconId::ListDashes, Action::ViewList),
    (ViewMode::Grid, IconId::SquaresFour, Action::ViewGrid),
    (ViewMode::Gallery, IconId::Images, Action::ViewGallery),
    (ViewMode::Miller, IconId::Columns, Action::ViewMiller),
];

/// Translated name of a view mode (menus, status bar switcher).
pub fn mode_label(mode: ViewMode) -> &'static str {
    match mode {
        ViewMode::Details => tr!("app-view-details"),
        ViewMode::List => tr!("app-view-list"),
        ViewMode::Grid => tr!("app-view-icons"),
        ViewMode::Gallery => tr!("app-view-gallery"),
        ViewMode::Miller => tr!("app-view-columns"),
    }
}

/// The View submenu: one row per mode, the current one checked (its icon is a check).
pub fn view_mode_entries(km: &Keymap, pane: &Pane) -> Vec<Entry> {
    MODES
        .iter()
        .map(|(mode, icon, action)| {
            let checked = pane.view.mode == *mode;
            let icon = if checked { MenuIcon::Check } else { MenuIcon::Id(*icon) };
            let run = Some(Run::Cmd(Cmd::PaneAction(pane.id, action.clone())));
            item(icon, mode_label(*mode), chord_label(km, action), true, run)
        })
        .collect()
}

/// The columns the Sort submenu offers.
pub const SORT_COLUMNS: [Column; 7] =
    [Column::Name, Column::Modified, Column::Size, Column::Kind, Column::Extension, Column::Created, Column::Accessed];

/// The Sort submenu: columns, then the direction.
pub fn sort_entries(pane: &Pane) -> Vec<Entry> {
    let mut out = Vec::new();
    for col in SORT_COLUMNS {
        let on = pane.view.sort.column == col;
        let run = (!on).then_some(Run::Cmd(Cmd::PaneAction(pane.id, Action::SortBy(col))));
        out.push(check(on, crate::i18n::labels::column(col), None, run));
    }
    out.push(Entry::Separator);
    for (dir, label) in [(SortDir::Asc, tr!("app-sort-ascending")), (SortDir::Desc, tr!("app-sort-descending"))] {
        let on = pane.view.sort.dir == dir;
        let run = (!on).then_some(Run::Cmd(Cmd::PaneAction(pane.id, Action::ToggleSortDir)));
        out.push(check(on, label, None, run));
    }
    out
}

/// The Group-by submenu.
pub fn group_entries(pane: &Pane) -> Vec<Entry> {
    GROUPS
        .iter()
        .map(|&(g, _)| {
            check(
                pane.view.group == g,
                crate::palette::catalog::group_label(g),
                None,
                Some(Run::Cmd(Cmd::PaneAction(pane.id, Action::SetGroupBy(g)))),
            )
        })
        .collect()
}

/// Archive rows: extract (any archive selected), or extract / edit inside a browsed
/// archive; "PDF password…" for one PDF.
fn archive_entries(b: &mut B<'_>, location: &Location, any_archive: bool, has_selection: bool, one_pdf: bool) {
    use IconId as I;
    match location {
        Location::Archive { archive, .. } => {
            b.sep();
            b.bare_action(
                MenuIcon::TrayArrowDown,
                if has_selection { tr!("views-archive-extract-selected") } else { tr!("views-archive-extract-all") },
                Action::ExtractTo,
            );
            b.bare_action(I::ArrowLineDown, tr!("views-archive-extract-here"), Action::ExtractHere);
            if crate::models::archive::is_editable_name(archive) && soyuz_vfs::archive::is_local(archive) {
                b.sep();
                b.bare_action(I::FilePlus, tr!("views-archive-add-here"), Action::Paste);
                if has_selection {
                    b.bare_action(I::PencilSimple, tr!("views-archive-rename-menu"), Action::Rename);
                    b.bare_action(I::Trash, tr!("views-archive-delete-menu"), Action::DeletePermanent);
                }
            }
        }
        _ => {
            if any_archive {
                let mut s = b.sub();
                s.bare_action(I::ArrowLineDown, tr!("views-archive-extract-here"), Action::ExtractHere);
                s.bare_action(I::FolderSimple, tr!("views-archive-extract-to-folder"), Action::ExtractToFolder);
                s.bare_action(MenuIcon::TrayArrowDown, tr!("views-archive-extract-to"), Action::ExtractTo);
                s.sep();
                s.bare_action(MenuIcon::CheckCircle, tr!("views-archive-test"), Action::TestArchive);
                b.submenu(SubmenuKind::Extract, I::FileZip, tr!("views-archive-extract"), s.out);
            }
            if one_pdf {
                b.bare_action(I::LockSimple, tr!("views-archive-pdf-password-menu"), Action::PdfPassword);
            }
        }
    }
}

/// Media tool rows (Phase V) when every selected item is a video or audio file in a
/// folder and `[media] tools` is on: Convert and Extract audio for any number of files,
/// Trim and Save frame for one; Extract audio and Save frame only for videos. The rows
/// are disabled with a hint while the FFmpeg libraries are not loaded; a Media submenu
/// when grouped.
fn media_entries(b: &mut B<'_>, location: &Location, sel: &[&soyuz_core::EntryInfo]) {
    use crate::models::media_tools::{is_media_ext, is_video_ext};
    use IconId as I;
    if sel.is_empty() || !b.cx.config.media.tools || !matches!(location, Location::Dir(_)) {
        return;
    }
    let exts: Vec<String> =
        sel.iter().filter(|e| !e.is_dir_like()).filter_map(|e| e.extension().map(|x| x.to_ascii_lowercase())).collect();
    if exts.len() != sel.len() || !exts.iter().all(|x| is_media_ext(x)) {
        return;
    }
    let video = exts.iter().all(|x| is_video_ext(x));
    let single = sel.len() == 1;
    let loaded = crate::services::media::runtime().is_some();
    let mut s = b.sub();
    let mut row = |icon: IconId, a: Action| {
        let label = crate::palette::catalog::title(&a);
        if loaded {
            s.plain_action(icon, label, a);
        } else {
            let mut it = plain(icon.into(), label, chord_label(s.cx.keymap, &a), false, None);
            it.tip = Some(tr!("dialogs-media-no-runtime"));
            s.push(Entry::Item(it));
        }
    };
    row(I::FilmStrip, Action::MediaConvert);
    if video {
        row(I::MusicNotes, Action::MediaExtractAudio);
    }
    if single {
        row(I::Scissors, Action::MediaTrim);
        if video {
            row(I::Image, Action::MediaSaveFrame);
        }
    }
    b.group(SubmenuKind::Media, I::FilmStrip, tr!("app-ctx-media"), s);
}

/// Colour tags of `paths`: one row of dots (`[context_menu] inline_tags`) or a Tags
/// submenu, each with a check mark when every path has the tag, then "Clear tags".
fn tag_entries(b: &mut B<'_>, paths: &[PathBuf]) {
    use crate::services::tags::{self, TAG_COUNT};
    if paths.is_empty() {
        return;
    }
    let masks: Vec<u8> = paths.iter().map(|p| tags::tags_of(p)).collect();
    let mut row: Vec<Item> = (0..TAG_COUNT as u8)
        .map(|t| {
            let all = masks.iter().all(|m| m & (1 << t) != 0);
            plain(
                MenuIcon::Tag { tag: t, checked: all },
                tags::name(t),
                chord_label(b.cx.keymap, &Action::AddTag(t + 1)),
                true,
                Some(Run::Tool(ToolCmd::ToggleTag { paths: paths.to_vec(), tag: t })),
            )
        })
        .collect();
    let any = masks.iter().any(|m| *m != 0);
    let clear = plain(
        IconId::XCircle.into(),
        tr!("tools-tags-clear"),
        None,
        any,
        Some(Run::Tool(ToolCmd::ClearTags(paths.to_vec()))),
    );
    if b.cx.config.context_menu.inline_tags {
        row.push(clear);
        b.push(Entry::Strip(StripKind::Tags, row));
    } else {
        let mut s: Vec<Entry> = row.into_iter().map(Entry::Item).collect();
        s.push(Entry::Separator);
        s.push(Entry::Item(clear));
        b.submenu(SubmenuKind::Tags, IconId::Tag, tr!("tools-tags-menu"), s);
    }
}

/// The Tools rows of the items menu (a Tools submenu when grouped): folder sizes, disk
/// usage, duplicates, compare, split, batch rename, attributes, checksums.
fn tool_item_entries(b: &mut B<'_>, sel: &[(PathBuf, bool)]) {
    use IconId as I;
    if sel.is_empty() {
        return;
    }
    let dirs = sel.iter().filter(|(_, d)| *d).count();
    let all_dirs = dirs == sel.len();
    let mut s = b.sub();
    if all_dirs {
        s.action(I::ChartPie, tr!("app-ctx-folder-sizes"), Action::FolderSize);
    }
    if dirs == 1 && sel.len() == 1 {
        s.plain_action(MenuIcon::ChartPieSlice, tr!("tools-menu-analyze-disk-usage"), Action::DiskUsageTreemap);
    }
    if all_dirs {
        s.plain_action(MenuIcon::Files, tr!("tools-menu-find-duplicates"), Action::FindDuplicates);
    }
    if dirs == 2 && sel.len() == 2 {
        s.plain_action(I::GitDiff, tr!("tools-menu-compare-folders"), Action::CompareFolders);
        s.plain_action(MenuIcon::ChartPieSlice, tr!("tools-menu-compare-treemap"), Action::CompareTreemap);
    }
    if let [(p, false)] = sel
        && !crate::models::tools::is_part(p)
    {
        s.plain_action(MenuIcon::ArrowsSplit, tr!("tools-menu-split-file"), Action::SplitFile);
    }
    properties_entries(&mut s, sel.len() > 1, matches!(sel, [(_, false)]));
    b.group(SubmenuKind::Tools, I::PuzzlePiece, tr!("app-ctx-tools"), s);
}

/// Tool rows of the background menu (a Tools submenu when grouped).
fn tool_background_entries(b: &mut B<'_>, location: &Location, dual: bool) {
    use IconId as I;
    let mut s = b.sub();
    match location {
        Location::Dir(_) => {
            s.plain_action(MenuIcon::ChartPieSlice, tr!("tools-menu-analyze-disk-usage"), Action::DiskUsageTreemap);
            s.plain_action(MenuIcon::Files, tr!("tools-menu-find-duplicates"), Action::FindDuplicates);
            s.plain_action(
                I::GitDiff,
                if dual { tr!("tools-menu-compare-other-pane") } else { tr!("tools-menu-compare-folders-dialog") },
                Action::CompareFolders,
            );
            if dual {
                s.plain_action(
                    MenuIcon::ChartPieSlice,
                    tr!("tools-menu-compare-treemap-other-pane"),
                    Action::CompareTreemap,
                );
            }
        }
        Location::Recent => {
            let pane = b.pane;
            b.push(item(I::Broom.into(), tr!("tools-menu-clear-recent"), None, true, Some(Run::ClearRecent(pane))));
        }
        _ => {}
    }
    s.action(I::ChartPie, tr!("app-ctx-folder-sizes"), Action::FolderSize);
    b.group(SubmenuKind::Tools, I::PuzzlePiece, tr!("app-ctx-tools"), s);
    b.sep();
}

/// The AI assistant submenu.
fn ai_entries(b: &mut B<'_>, items: bool, single_dir: bool) {
    use IconId as I;
    let mut s = b.sub();
    if items {
        s.plain_action(I::TextT, tr!("ai-menu-suggest-names"), Action::AiSuggestNames);
        s.plain_action(I::Notepad, tr!("ai-menu-summarize"), Action::AiSummarize);
        s.plain_action(I::FlowArrow, tr!("ai-menu-find-related"), Action::AiFindRelated);
    }
    if !items || single_dir {
        s.plain_action(I::Question, tr!("ai-menu-explain-folder"), Action::AiExplainFolder);
    }
    s.plain_action(I::MagicWand, tr!("ai-menu-organize"), Action::AiOrganize);
    s.sep();
    s.plain_action(I::MagnifyingGlass, tr!("ai-menu-smart-search"), Action::AiSmartSearch);
    b.submenu(SubmenuKind::Ai, I::Sparkle, tr!("ai-menu-assistant"), s.out);
}

/// User-defined commands (`[[custom_commands]]`) and script actions for `kinds`: a
/// Commands submenu when there are more than `[context_menu] collapse_commands`.
fn command_and_script_entries(b: &mut B<'_>, kinds: &[CommandContext], dir: Option<PathBuf>, selected: &[PathBuf]) {
    let mut s = b.sub();
    command_entries(&mut s, kinds);
    script_entries(&mut s, kinds, dir, selected);
    let n = s.out.iter().filter(|e| matches!(e, Entry::Item(_))).count();
    if n == 0 {
        return;
    }
    b.sep();
    let limit = b.cx.config.context_menu.collapse_commands as usize;
    if limit > 0 && n > limit {
        b.submenu(SubmenuKind::Commands, IconId::Lightning, tr!("app-ctx-commands"), s.out);
    } else {
        b.out.extend(s.out);
    }
}

/// User-defined commands (`[[custom_commands]]`) for `kinds`.
fn command_entries(b: &mut B<'_>, kinds: &[CommandContext]) {
    let list = crate::commands::context_entries(b.cx.config, kinds);
    if list.is_empty() {
        return;
    }
    b.sep();
    for c in list {
        let icon = if c.terminal { IconId::Terminal } else { IconId::Lightning };
        let hint = (!c.hotkey.trim().is_empty()).then(|| c.hotkey.clone());
        let run = b.run(Action::CustomCommand(c.name.clone()));
        b.push(item(icon.into(), c.name.clone(), hint, true, run));
    }
}

/// Script actions whose conditions hold for the selection.
fn script_entries(b: &mut B<'_>, kinds: &[CommandContext], dir: Option<PathBuf>, selected: &[PathBuf]) {
    let list = crate::automation::menu::context_entries(kinds, dir, selected);
    if list.is_empty() {
        return;
    }
    b.sep();
    for e in list {
        let hint = (!e.hotkey.trim().is_empty()).then(|| e.hotkey.clone());
        let run = b.run(Action::RunScript(e.id));
        b.push(item(IconId::Code.into(), e.title, hint, true, run));
    }
}

/// The checksum algorithms in menu order.
pub const CHECKSUM_ALGOS: [HashAlgo; 5] =
    [HashAlgo::Md5, HashAlgo::Sha1, HashAlgo::Sha256, HashAlgo::Blake3, HashAlgo::Crc32];

/// Batch rename, attributes, checksums.
fn properties_entries(b: &mut B<'_>, multi: bool, single_file: bool) {
    use IconId as I;
    if multi {
        b.plain_action(I::Textbox, tr!("dialogs-menu-batch-rename"), Action::BatchRename);
    }
    b.plain_action(MenuIcon::SlidersHorizontal, tr!("dialogs-menu-attributes"), Action::SetAttributes);
    if single_file {
        let mut s = b.sub();
        for a in CHECKSUM_ALGOS {
            s.plain_action(MenuIcon::Hash, a.label(), Action::Checksum(a));
        }
        s.plain_action(MenuIcon::CheckCircle, tr!("dialogs-menu-compare"), Action::CompareChecksum);
        b.submenu(SubmenuKind::Checksum, I::Fingerprint, tr!("dialogs-menu-checksum"), s.out);
    }
}

/// Translated name of colour tag `i` (`services::tags::TAG_NAMES` order).
pub fn color_name(i: usize) -> &'static str {
    match i {
        0 => tr!("app-color-red"),
        1 => tr!("app-color-orange"),
        2 => tr!("app-color-yellow"),
        3 => tr!("app-color-green"),
        4 => tr!("app-color-cyan"),
        5 => tr!("app-color-blue"),
        6 => tr!("app-color-purple"),
        _ => tr!("app-color-gray"),
    }
}

/// A plain "Folder color" submenu (frontends without swatches): one row per colour, the
/// current one checked, then "No color".
pub fn folder_color_entries(dirs: &[PathBuf]) -> Vec<Entry> {
    let current = dirs.first().and_then(|d| crate::services::folder_colors::style_of(d)).unwrap_or_default();
    let mut out: Vec<Entry> = (0..crate::services::tags::TAG_NAMES.len())
        .map(|i| {
            let color = FolderColor::Tag(i as u8);
            check(current.color == Some(color), color_name(i), None, Some(Run::FolderColor(dirs.to_vec(), Some(color))))
        })
        .collect();
    out.push(Entry::Separator);
    out.push(item(
        MenuIcon::Prohibit,
        tr!("app-looks-no-color"),
        None,
        current.color.is_some(),
        Some(Run::FolderColor(dirs.to_vec(), None)),
    ));
    out
}

// ---- sidebar places, tabs, the details header ----------------------------------------

/// The menu of a sidebar place at `path` (favourites, bookmarks, drives, cloud folders):
/// open in a new tab / the other pane, reveal, copy the path, and add to (or, for a
/// favourite, `removable`, remove from) the favourites.
pub fn place_menu(path: &std::path::Path, removable: bool) -> Vec<Entry> {
    use IconId as I;
    let loc = || Location::Dir(path.to_path_buf());
    let mut out = vec![
        cmd_item(I::Browsers, tr!("app-ctx-open-in-new-tab"), Cmd::OpenInNewTab { location: loc(), activate: true }),
        cmd_item(I::SquareSplitHorizontal, tr!("app-ctx-open-in-other-pane"), Cmd::OpenInOtherPane(loc())),
        cmd_item(I::ArrowSquareUpRight, tr!("app-ctx-reveal-in-system"), Cmd::RevealInSystem(path.to_path_buf())),
        cmd_item(
            I::ClipboardText,
            tr!("app-ctx-copy-path"),
            Cmd::CopyText(soyuz_fs::strip_verbatim(path).to_string_lossy().into_owned()),
        ),
        Entry::Separator,
    ];
    out.push(if removable {
        cmd_item(I::Star, tr!("app-sidebar-remove-favorite"), Cmd::RemoveFavorite(path.to_path_buf()))
    } else {
        cmd_item(I::Star, tr!("app-ctx-add-to-favorites"), Cmd::AddFavorite(path.to_path_buf()))
    });
    out
}

/// The menu of a system folder below the favorites: the place entries, then hiding the
/// system folders.
pub fn system_folder_menu(path: &std::path::Path) -> Vec<Entry> {
    let mut out = place_menu(path, false);
    out.push(Entry::Separator);
    out.push(hide_system_folders_item());
    out
}

/// The menu of a sidebar section header: move it up / down among the sections drawn
/// (`shown`, in order), hide it, and a submenu that shows the hidden ones again. A section
/// drawn without being listed (smart folders, the disk tree in "Both") only gets the
/// submenu, which leaves out the disk tree (the view bar switches to it). Writes `[sidebar] sections` (`models::sidebar::SectionCmd`).
pub fn sidebar_section_menu(list: &[SidebarSection], shown: &[SidebarSection], section: SidebarSection) -> Vec<Entry> {
    use crate::models::sidebar::{ALL_SECTIONS, SectionCmd, section_name, step_gap};
    use IconId as I;
    let run = |c: SectionCmd| Some(Run::Cmd(Cmd::SidebarSection(c)));
    let mut out = Vec::new();
    if list.contains(&section) {
        let up = step_gap(list, shown, section, false);
        let down = step_gap(list, shown, section, true);
        let to = |gap: Option<usize>| gap.and_then(|to| run(SectionCmd::MoveTo { section, to }));
        out.push(item(I::ArrowUp.into(), tr!("app-sidebar-section-up"), None, up.is_some(), to(up)));
        out.push(item(I::ArrowDown.into(), tr!("app-sidebar-section-down"), None, down.is_some(), to(down)));
        let first = shown.iter().position(|s| list.contains(s));
        let top = first.and_then(|i| list.iter().position(|s| *s == shown[i])).filter(|_| up.is_some());
        out.push(item(I::ArrowLineUp.into(), tr!("app-sidebar-section-top"), None, top.is_some(), to(top)));
        out.push(Entry::Separator);
        // Keep one listed section drawn (its header is where they come back from).
        let others = shown.iter().any(|s| *s != section && list.contains(s));
        out.push(item(
            I::EyeSlash.into(),
            tr!("app-sidebar-section-hide"),
            None,
            others,
            run(SectionCmd::Hide(section)),
        ));
    }
    let hidden: Vec<Entry> = ALL_SECTIONS
        .into_iter()
        // The disk tree has its own switch (the sidebar's view bar); listing it changes nothing shown.
        .filter(|s| !list.contains(s) && *s != SidebarSection::Tree)
        .map(|s| item(MenuIcon::None, section_name(s), None, true, run(SectionCmd::Show(s))))
        .collect();
    if !hidden.is_empty() {
        if !out.is_empty() {
            out.push(Entry::Separator);
        }
        out.push(Entry::Submenu(Submenu {
            kind: SubmenuKind::SidebarSections,
            icon: I::Eye.into(),
            label: tr!("app-sidebar-section-show").to_string(),
            items: hidden,
        }));
    }
    out
}

/// "Hide system folders…" (asks first).
pub fn hide_system_folders_item() -> Entry {
    cmd_item(IconId::EyeSlash, tr!("app-sysfolders-hide"), Cmd::AskHideSystemFolders)
}

/// The menu of tab `i`: new / duplicate / pin, close (others, to the right), reopen
/// closed; tab groups, move to a window, the tab's history.
pub fn tab_menu(core: &crate::core::AppCore, i: usize) -> Vec<Entry> {
    use crate::models::workspaces::WsCmd;
    use IconId as I;
    let Some(tab) = core.ws.tabs.get(i) else { return Vec::new() };
    let km = &core.keymap;
    let n = core.ws.tabs.len();
    let pinned = tab.pinned;
    let sc = |a: &Action| chord_label(km, a);
    let run = |c: Cmd| Some(Run::Cmd(c));
    let mut out = vec![
        item(MenuIcon::Plus, tr!("app-tabs-new"), sc(&Action::NewTab), true, run(Cmd::NewTabAfter(i))),
        item(
            I::CopySimple.into(),
            tr!("app-tabs-duplicate"),
            sc(&Action::DuplicateTab),
            true,
            run(Cmd::DuplicateTab(i)),
        ),
    ];
    let (pin_icon, pin_label) =
        if pinned { (MenuIcon::PushPinSlash, tr!("app-tabs-unpin")) } else { (I::PushPin.into(), tr!("app-tabs-pin")) };
    out.push(item(pin_icon, pin_label, sc(&Action::PinTab), true, run(Cmd::PinTab(i, !pinned))));
    out.push(Entry::Separator);
    out.push(item(MenuIcon::X, tr!("app-tabs-close"), sc(&Action::CloseTab), n > 1, run(Cmd::CloseTab(i))));
    out.push(item(I::XCircle.into(), tr!("app-tabs-close-others"), None, n > 1, run(Cmd::CloseOtherTabs(i))));
    out.push(item(
        MenuIcon::ArrowLineRight,
        tr!("app-tabs-close-right"),
        None,
        i + 1 < n,
        run(Cmd::CloseTabsToRight(i)),
    ));
    out.push(Entry::Separator);
    out.push(item(
        I::ArrowCounterClockwise.into(),
        tr!("app-tabs-reopen-closed"),
        sc(&Action::ReopenClosedTab),
        true,
        run(Cmd::Action(Action::ReopenClosedTab)),
    ));
    // Groups, windows, history (the GUI's `workspaces::tab_menu_extra`).
    out.push(Entry::Separator);
    if !pinned {
        out.push(cmd_item(
            I::RectangleDashed,
            tr!("workspaces-menu-add-new-group"),
            Cmd::Workspace(WsCmd::NewGroup(i)),
        ));
        let others: Vec<Entry> = core
            .ws
            .groups
            .iter()
            .filter(|g| Some(g.id) != tab.group)
            .map(|g| {
                let label =
                    if g.name.is_empty() { tr!("workspaces-unnamed-group").to_string() } else { g.name.clone() };
                cmd_item(MenuIcon::Dot(g.color), label, Cmd::Workspace(WsCmd::AddToGroup(i, g.id)))
            })
            .collect();
        if !others.is_empty() {
            out.push(Entry::Submenu(Submenu {
                kind: SubmenuKind::TabGroups,
                icon: I::Stack.into(),
                label: tr!("workspaces-menu-add-to-group").into(),
                items: others,
            }));
        }
        if tab.group.is_some() {
            out.push(cmd_item(
                I::Rectangle,
                tr!("workspaces-menu-remove-from-group"),
                Cmd::Workspace(WsCmd::RemoveFromGroup(i)),
            ));
        }
    }
    out.push(Entry::Separator);
    let can_move = n > 1;
    out.push(item(
        I::AppWindow.into(),
        tr!("workspaces-menu-move-new-window"),
        None,
        can_move,
        run(Cmd::Workspace(WsCmd::TabToNewWindow(i))),
    ));
    let here = core.workspaces.current;
    let others: Vec<Entry> = crate::models::windows::window_list(core)
        .into_iter()
        .filter(|(id, _)| *id != here)
        .map(|(id, title)| {
            item(I::AppWindow.into(), title, None, can_move, run(Cmd::Workspace(WsCmd::TabToWindow(i, id))))
        })
        .collect();
    if !others.is_empty() {
        out.push(Entry::Submenu(Submenu {
            kind: SubmenuKind::Windows,
            icon: I::Browsers.into(),
            label: tr!("workspaces-menu-move-to-window").into(),
            items: others,
        }));
    }
    out.push(item(
        I::GitFork.into(),
        tr!("workspaces-history-title"),
        sc(&Action::TabHistory),
        true,
        run(Cmd::Action(Action::TabHistory)),
    ));
    out
}

/// Show / hide a details column of a pane, or reset the columns (the header menu).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnCmd {
    Show { pane: PaneId, column: Column, visible: bool },
    Reset(PaneId),
}

/// The column chooser of `pane`'s details header: "Columns", a tick per column (Name
/// stays; activating a row keeps the menu open), "Reset columns".
pub fn column_menu(pane: &Pane) -> Vec<Entry> {
    use crate::models::requests::columns;
    let mut out = vec![Entry::Caption(tr!("app-ctx-columns").into())];
    for col in columns::choosable() {
        let on = columns::is_visible(pane, col);
        out.push(Entry::Item(Item {
            icon: if on { MenuIcon::Check } else { MenuIcon::Blank },
            label: columns::label(col),
            chord: None,
            enabled: columns::can_toggle(col),
            style: ItemStyle::Plain,
            run: Some(Run::Cmd(Cmd::Column(ColumnCmd::Show { pane: pane.id, column: col, visible: !on }))),
            keep_open: true,
            tip: None,
        }));
    }
    out.push(Entry::Separator);
    out.push(cmd_item(
        IconId::ArrowCounterClockwise,
        tr!("app-ctx-reset-columns"),
        Cmd::Column(ColumnCmd::Reset(pane.id)),
    ));
    out
}

/// Carry out a [`ColumnCmd`] (`Cmd::Column`); the view is remembered (`Cmd::ViewChanged`).
pub fn apply_column(app: &mut crate::core::AppCore, c: ColumnCmd) {
    let id = match c {
        ColumnCmd::Show { pane, column, visible } => {
            let Some(p) = app.ws.find_pane_mut(pane) else { return };
            if !crate::models::requests::columns::set_visible(p, column, visible) {
                return;
            }
            pane
        }
        ColumnCmd::Reset(pane) => {
            let columns = crate::state::view_memory::ViewState::from_config(&app.config).columns;
            let Some(p) = app.ws.find_pane_mut(pane) else { return };
            p.view.columns = columns;
            p.layout_sig = None;
            pane
        }
    };
    app.cmds.push(Cmd::ViewChanged(id));
}

/// What a terminal session tab's menu ([`terminal_tab`]) runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermTabCmd {
    /// Start renaming session `.0` (its label as the text).
    Rename(u64),
    /// A new session in the focused pane's folder.
    New,
    /// An external terminal in session `.0`'s folder.
    External(u64),
    /// Close (and kill) session `.0`.
    Close(u64),
}

thread_local! {
    static TERM_TAB_QUEUE: std::cell::RefCell<Vec<TermTabCmd>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The menu of terminal session `id` (the session strip's right click): rename, new
/// session, external terminal, close. Activated entries queue a [`TermTabCmd`]
/// ([`run`]); the frontend takes them with [`take_terminal_tab_cmds`].
pub fn terminal_tab(id: u64) -> Vec<Entry> {
    let run = |c: TermTabCmd| Some(Run::Terminal(c));
    vec![
        item(IconId::PencilSimple.into(), tr!("common-rename"), None, true, run(TermTabCmd::Rename(id))),
        item(MenuIcon::Plus, tr!("panels-terminal-new"), None, true, run(TermTabCmd::New)),
        item(
            IconId::ArrowSquareOut.into(),
            tr!("panels-terminal-open-external"),
            None,
            true,
            run(TermTabCmd::External(id)),
        ),
        Entry::Separator,
        item(MenuIcon::X, tr!("common-close"), None, true, run(TermTabCmd::Close(id))),
    ]
}

/// The terminal tab commands activated since the last call (this thread's).
pub fn take_terminal_tab_cmds() -> Vec<TermTabCmd> {
    TERM_TAB_QUEUE.with_borrow_mut(std::mem::take)
}

/// Carry out a [`TermTabCmd`].
pub fn apply_terminal_tab(app: &mut crate::core::AppCore, host: &dyn crate::host::Host, c: TermTabCmd) {
    use crate::models::terminal as term;
    match c {
        TermTabCmd::Rename(id) => {
            if let Some(label) = app.ui.terminal.session(id).map(term::Session::label) {
                app.ui.terminal.renaming = Some((id, label));
                app.ui.terminal.focused = true;
            }
        }
        TermTabCmd::New => term::new_session(app, host),
        TermTabCmd::External(id) => term::open_external(app, id),
        TermTabCmd::Close(id) => term::close_session(app, id),
    }
}

// ---- sidebar locations: smart folders, saved searches, servers (Phase T5) -------------------

/// The menu of smart folder `i` (a sidebar row): open, open in a new tab, edit, delete
/// (the GUI's `ui::smart::sidebar_section`), then "New smart folder".
pub fn smart_folder(i: usize) -> Vec<Entry> {
    use crate::models::smart::SmartCmd;
    let mut out = smart_folder_row(i);
    out.push(Entry::Separator);
    out.push(cmd_item(MenuIcon::Plus, tr!("views-smart-new"), Cmd::Smart(SmartCmd::Edit(None))));
    out
}

/// The GUI's smart folder row menu: [`smart_folder`] without "New smart folder" (the GUI
/// has a "New smart folder" row right under the list).
pub fn smart_folder_row(i: usize) -> Vec<Entry> {
    use crate::models::smart::SmartCmd;
    use IconId as I;
    vec![
        cmd_item(I::FolderOpen, tr!("views-smart-open"), Cmd::Smart(SmartCmd::Open { index: i, new_tab: false })),
        cmd_item(
            MenuIcon::Plus,
            tr!("views-smart-open-new-tab"),
            Cmd::Smart(SmartCmd::Open { index: i, new_tab: true }),
        ),
        Entry::Separator,
        cmd_item(I::PencilSimple, tr!("views-smart-edit"), Cmd::Smart(SmartCmd::Edit(Some(i)))),
        cmd_item(I::Trash, tr!("views-smart-delete"), Cmd::Smart(SmartCmd::Delete(i))),
    ]
}

/// The menu of the smart folders section (its header, the "New smart folder" row): new
/// smart folder, the index settings, rebuild the index (not when the index failed) —
/// the GUI's index status chip menu.
pub fn smart_section(index_failed: bool) -> Vec<Entry> {
    use crate::models::smart::SmartCmd;
    use IconId as I;
    vec![
        cmd_item(MenuIcon::Plus, tr!("views-smart-new"), Cmd::Smart(SmartCmd::Edit(None))),
        Entry::Separator,
        cmd_item(I::GearSix, tr!("views-index-settings"), Cmd::Smart(SmartCmd::OpenSettings)),
        item(
            I::ArrowsClockwise.into(),
            tr!("views-index-rebuild"),
            None,
            !index_failed,
            (!index_failed).then_some(Run::Cmd(Cmd::Smart(SmartCmd::RebuildIndex))),
        ),
    ]
}

/// The menu of saved search `i` (a sidebar row): run, remove. The first `n_config`
/// searches come from `config.toml` and are removed there, not here.
pub fn saved_search(i: usize, n_config: usize) -> Vec<Entry> {
    let removable = i >= n_config;
    let mut remove = item(
        MenuIcon::X,
        tr!("views-search-remove"),
        None,
        removable,
        removable.then_some(Run::Cmd(Cmd::RemoveSavedSearch(i))),
    );
    if let Entry::Item(it) = &mut remove
        && !removable
    {
        it.tip = Some(tr!("views-search-defined-in-config"));
    }
    vec![cmd_item(IconId::MagnifyingGlass, tr!("views-search-run-saved"), Cmd::RunSavedSearch(i)), remove]
}

/// The menu of a saved connection `conn` (a sidebar "Network" row) at `uri` in `state`
/// (`saved`: stored, not a debug server): open in a new tab, edit, disconnect, copy the
/// address, remove from the sidebar (the GUI's `ui::remote::sidebar_section`).
pub fn remote_connection(
    conn: &crate::services::remote::SavedConn,
    uri: &soyuz_vfs::RemoteUri,
    state: &soyuz_vfs::ConnState,
    saved: bool,
) -> Vec<Entry> {
    use crate::models::remote::RemoteCmd;
    use IconId as I;
    let address = uri.display();
    let connected = crate::models::remote::can_disconnect(state);
    let edit = Cmd::Remote(RemoteCmd::ConnectDialog { uri: None, edit: Some(conn.id.clone()), note: None });
    let mut out = vec![
        cmd_item(
            I::Browsers,
            tr!("remote-open-new-tab"),
            Cmd::Remote(RemoteCmd::Open { uri: address.clone(), new_tab: true }),
        ),
        item(I::PencilSimple.into(), tr!("remote-edit-connection"), None, saved, saved.then_some(Run::Cmd(edit))),
        item(
            MenuIcon::Plugs,
            tr!("remote-disconnect"),
            None,
            connected,
            connected.then(|| Run::Cmd(Cmd::Remote(RemoteCmd::Disconnect(address.clone())))),
        ),
        cmd_item(I::ClipboardText, tr!("remote-copy-address"), Cmd::CopyText(address)),
    ];
    if saved {
        out.push(Entry::Separator);
        out.push(cmd_item(I::Trash, tr!("remote-remove"), Cmd::Remote(RemoteCmd::Remove(conn.id.clone()))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::view_memory::ViewState;

    fn labels(entries: &[Entry]) -> Vec<String> {
        entries
            .iter()
            .map(|e| match e {
                Entry::Item(i) => i.label.clone(),
                Entry::Submenu(s) => format!("{} >", s.label),
                Entry::Separator => "-".into(),
                Entry::Caption(c) => format!("# {c}"),
                Entry::OpenWith(_) => "open with".into(),
                Entry::FolderColor(_) => "folder color".into(),
                Entry::Strip(_, items) => {
                    format!("[{}]", items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>().join("|"))
                }
            })
            .collect()
    }

    /// Every label, submenus and strips included.
    fn all_labels(entries: &[Entry]) -> Vec<String> {
        let mut out = Vec::new();
        for e in entries {
            match e {
                Entry::Item(i) => out.push(i.label.clone()),
                Entry::Submenu(s) => {
                    out.push(format!("{} >", s.label));
                    out.extend(all_labels(&s.items));
                }
                Entry::Strip(_, items) => out.extend(items.iter().map(|i| i.label.clone())),
                _ => {}
            }
        }
        out
    }

    /// The layout of before the tidy-up: no bar, no submenus, everything inline.
    fn flat(config: &mut Config) {
        let cm = &mut config.context_menu;
        cm.quick_bar = false;
        cm.grouped = false;
        cm.compact = false;
        cm.inline_tags = false;
        cm.collapse_commands = 0;
    }

    /// A pane in the temp dir listing `names` (a trailing `/`: a folder; `.exe` files are
    /// executable), `selected` selected, its menu on the items.
    fn pane_with(config: &Config, names: &[&str], selected: &[&str]) -> Pane {
        let dir = std::env::temp_dir();
        let mut pane = Pane::new(Location::Dir(dir.clone()), ViewState::from_config(config));
        let entries = names
            .iter()
            .map(|n| {
                let kind = if n.ends_with('/') { soyuz_core::EntryKind::Dir } else { soyuz_core::EntryKind::File };
                let mut e = soyuz_core::EntryInfo::minimal(dir.join(n.trim_end_matches('/')), kind);
                // Programs are `.exe` here: executable on unix too (elevation goes by the
                // mode bits there, by the extension on Windows).
                e.mode = Some(if n.ends_with(".exe") || n.ends_with('/') { 0o755 } else { 0o644 });
                e
            })
            .collect();
        pane.set_entries_ordered(entries);
        for n in selected {
            pane.selection.insert(n.trim_end_matches('/').into());
        }
        pane.context = ContextTarget::Items;
        pane
    }

    fn ctx<'a>(config: &'a Config, km: &'a Keymap, has_clip: bool) -> MenuCtx<'a> {
        MenuCtx {
            config,
            keymap: km,
            has_clip,
            dual: false,
            show_hidden: false,
            checkbox_mode: false,
            can_elevate: true,
        }
    }

    #[test]
    fn background_menu_follows_the_clipboard_and_hide() {
        let mut config = Config::default();
        flat(&mut config);
        let km = Keymap::default();
        let pane = Pane::new(Location::Dir(std::env::temp_dir()), ViewState::from_config(&config));
        let without = background_menu(&ctx(&config, &km, false), &pane);
        let l = labels(&without);
        assert!(l[0].ends_with('>') && l[1].ends_with('>') && l[2].ends_with('>'), "{l:?}");
        let paste = without
            .iter()
            .find_map(|e| match e {
                Entry::Item(i) if i.label == tr!("app-ctx-paste") => Some(i),
                _ => None,
            })
            .expect("paste row");
        assert!(!paste.enabled && paste.run.is_none());
        let with = labels(&background_menu(&ctx(&config, &km, true), &pane));
        assert!(with.iter().any(|s| s == tr!("app-ctx-paste-as-link")));
        // `[context_menu] hide` drops the action rows.
        config.context_menu.hide = vec!["refresh".into()];
        let hidden = labels(&background_menu(&ctx(&config, &km, false), &pane));
        assert!(!hidden.iter().any(|s| s == tr!("app-ctx-refresh")));
        assert!(l.iter().any(|s| s == tr!("app-ctx-refresh")));
        assert_eq!(hide_warnings(&["refresh".into(), "nope".into()]).len(), 1);
    }

    #[test]
    fn run_as_admin_follows_the_selection_and_frontend() {
        let config = Config::default();
        let km = Keymap::default();
        let mut pane = pane_with(&config, &["setup.exe", "notes.txt"], &[]);
        let label = if cfg!(windows) { tr!("app-ctx-run-as-admin") } else { tr!("app-ctx-run-as-root") };
        let shows = |pane: &Pane, can_elevate: bool| {
            let cx = MenuCtx { can_elevate, ..ctx(&config, &km, false) };
            labels(&items_menu(&cx, pane)).iter().any(|s| s == label)
        };
        pane.selection.select_only("setup.exe".into());
        assert!(shows(&pane, true));
        assert!(!shows(&pane, false), "not in the terminal UI");
        pane.selection.select_only("notes.txt".into());
        assert!(!shows(&pane, true), "not for documents");
        pane.selection.insert("setup.exe".into());
        assert!(!shows(&pane, true), "one program at a time");
    }

    #[test]
    fn quick_bar_takes_the_common_rows() {
        let mut config = Config::default();
        let km = Keymap::default();
        let pane = pane_with(&config, &["a.txt"], &["a.txt"]);
        let menu = items_menu(&ctx(&config, &km, false), &pane);
        let Some(Entry::Strip(StripKind::QuickBar, bar)) = menu.first() else { panic!("{:?}", labels(&menu)) };
        let bar: Vec<&str> = bar.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            bar,
            [
                tr!("app-ctx-cut"),
                tr!("app-ctx-copy"),
                tr!("app-ctx-rename"),
                tr!("app-ctx-duplicate"),
                tr!("app-ctx-move-to-trash"),
                tr!("app-ctx-properties")
            ]
        );
        let rows = labels(&menu[1..]);
        assert!(!rows.iter().any(|l| l == tr!("app-ctx-cut") || l == tr!("app-ctx-properties")), "{rows:?}");
        // Hidden actions leave the bar too; without the bar they are rows again.
        config.context_menu.hide = vec!["cut".into()];
        let menu = items_menu(&ctx(&config, &km, false), &pane);
        assert!(!all_labels(&menu).iter().any(|l| l == tr!("app-ctx-cut")));
        config.context_menu.quick_bar = false;
        let menu = items_menu(&ctx(&config, &km, false), &pane);
        assert!(!matches!(menu.first(), Some(Entry::Strip(..))));
        assert!(labels(&menu).iter().any(|l| l == tr!("app-ctx-properties")));
        // The background bar: a disabled Paste without a clipboard.
        let config = Config::default();
        let mut bg = pane_with(&config, &["a.txt"], &[]);
        bg.context = ContextTarget::Background;
        let menu = background_menu(&ctx(&config, &km, false), &bg);
        let Some(Entry::Strip(StripKind::QuickBar, bar)) = menu.first() else { panic!("{:?}", labels(&menu)) };
        let paste = bar.iter().find(|i| i.label == tr!("app-ctx-paste")).expect("paste button");
        assert!(!paste.enabled && paste.run.is_none());
    }

    #[test]
    fn grouped_and_flat_menus_offer_the_same_rows() {
        let km = Keymap::default();
        let mut grouped = Config::default();
        grouped.context_menu.compact = false;
        let mut flat_cfg = grouped.clone();
        flat_cfg.context_menu.grouped = false;
        let cases: [(&[&str], &[&str]); 3] =
            [(&["a.txt"], &["a.txt"]), (&["d/"], &["d/"]), (&["d/", "e/"], &["d/", "e/"])];
        for (names, sel) in cases {
            let pane = pane_with(&grouped, names, sel);
            let g = items_menu(&MenuCtx { dual: true, ..ctx(&grouped, &km, true) }, &pane);
            let f = items_menu(&MenuCtx { dual: true, ..ctx(&flat_cfg, &km, true) }, &pane);
            let rows = |v: Vec<String>| {
                let mut v: Vec<String> = v.into_iter().filter(|l| !l.ends_with(" >")).collect();
                v.sort();
                v
            };
            let (gl, fl) = (all_labels(&g), all_labels(&f));
            let submenus = |l: &[String]| l.iter().filter(|l| l.ends_with(" >")).count();
            assert!(submenus(&gl) > submenus(&fl), "{gl:?}");
            assert_eq!(rows(gl), rows(fl));
            assert!(labels(&g).len() < labels(&f).len());
        }
        let pane = pane_with(&grouped, &["a.txt"], &["a.txt"]);
        let g = labels(&items_menu(&ctx(&grouped, &km, false), &pane));
        assert!(g.contains(&format!("{} >", tr!("app-ctx-copy-as"))), "{g:?}");
        assert!(g.contains(&format!("{} >", tr!("app-ctx-tools"))), "{g:?}");
    }

    #[test]
    fn compact_menus_move_extended_rows_to_more() {
        let config = Config::default();
        let km = Keymap::default();
        let mut pane = pane_with(&config, &["a.txt"], &["a.txt"]);
        let more = format!("{} >", tr!("app-ctx-more"));
        let compact = items_menu(&ctx(&config, &km, false), &pane);
        let top = labels(&compact);
        assert!(!top.iter().any(|l| l == tr!("app-ctx-delete-permanently")), "{top:?}");
        let m = compact
            .iter()
            .find_map(|e| match e {
                Entry::Submenu(s) if s.kind == SubmenuKind::More => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{top:?}"));
        let inside = labels(&m.items);
        assert!(inside.iter().any(|l| l == tr!("app-ctx-delete-permanently")));
        assert!(inside.iter().any(|l| l == tr!("app-ctx-reveal-in-system")));
        // The bar holds Properties, so "More" ends the menu.
        assert_eq!(top.last(), Some(&more));
        // Shift+right-click: everything inline, no "More".
        pane.context_full = true;
        let full = labels(&items_menu(&ctx(&config, &km, false), &pane));
        assert!(full.iter().any(|l| l == tr!("app-ctx-delete-permanently")));
        assert!(!full.contains(&more));
    }

    #[test]
    fn contextual_rows_come_right_after_open() {
        let mut config = Config::default();
        let km = Keymap::default();
        let pane = pane_with(&config, &["setup.exe"], &["setup.exe"]);
        let label = if cfg!(windows) { tr!("app-ctx-run-as-admin") } else { tr!("app-ctx-run-as-root") };
        let at = |config: &Config| {
            let l = labels(&items_menu(&ctx(config, &km, false), &pane));
            l.iter().position(|s| s == label).unwrap_or_else(|| panic!("{l:?}"))
        };
        let first = at(&config);
        config.context_menu.contextual_first = false;
        assert!(first <= 5, "after the bar, Open, Open with, Edit in Soyuz");
        assert!(at(&config) > first);
    }

    #[test]
    fn tags_inline_or_submenu() {
        let mut config = Config::default();
        let km = Keymap::default();
        let pane = pane_with(&config, &["a.txt"], &["a.txt"]);
        let menu = items_menu(&ctx(&config, &km, false), &pane);
        let tags = menu
            .iter()
            .find_map(|e| match e {
                Entry::Strip(StripKind::Tags, items) => Some(items),
                _ => None,
            })
            .expect("tag strip");
        assert_eq!(tags.len(), crate::services::tags::TAG_COUNT + 1);
        assert!(tags.last().is_some_and(|i| !i.enabled), "nothing to clear");
        config.context_menu.inline_tags = false;
        let menu = items_menu(&ctx(&config, &km, false), &pane);
        assert!(!menu.iter().any(|e| matches!(e, Entry::Strip(StripKind::Tags, _))));
        assert!(menu.iter().any(|e| matches!(e, Entry::Submenu(s) if s.kind == SubmenuKind::Tags)));
    }

    fn check_tidy(menu: &[Entry]) {
        assert!(!matches!(menu.first(), Some(Entry::Separator)));
        assert!(!matches!(menu.last(), Some(Entry::Separator)));
        for w in menu.windows(2) {
            assert!(!matches!(w, [Entry::Separator, Entry::Separator]));
        }
        for e in menu {
            if let Entry::Submenu(s) = e {
                assert!(!s.items.is_empty());
                check_tidy(&s.items);
            }
        }
    }

    #[test]
    fn separators_are_tidy() {
        let km = Keymap::default();
        let mut flat_cfg = Config::default();
        flat(&mut flat_cfg);
        let cases: [(&[&str], &[&str]); 3] = [(&["a.txt"], &["a.txt"]), (&["d/"], &["d/"]), (&["a.txt"], &[])];
        for config in [Config::default(), flat_cfg] {
            for (names, sel) in cases {
                let pane = pane_with(&config, names, sel);
                check_tidy(&pane_menu(&ctx(&config, &km, true), &pane));
            }
        }
    }

    #[test]
    fn config_warnings_name_the_key() {
        let mut cm = soyuz_core::config::ContextMenu::default();
        assert!(config_warnings(&cm).is_empty(), "the default extended names parse");
        cm.extended.push("nope".into());
        assert_eq!(config_warnings(&cm), vec!["[context_menu] extended: unknown action 'nope'".to_string()]);
    }

    #[test]
    fn sort_and_view_sections() {
        let config = Config::default();
        let km = Keymap::default();
        let pane = Pane::new(Location::Dir(std::env::temp_dir()), ViewState::from_config(&config));
        let view = view_mode_entries(&km, &pane);
        assert_eq!(view.len(), MODES.len());
        let checked = view.iter().filter(|e| matches!(e, Entry::Item(i) if i.icon == MenuIcon::Check)).count();
        assert_eq!(checked, 1);
        let sort = sort_entries(&pane);
        // The current column and direction are checked and run nothing.
        let on: Vec<&Item> = sort
            .iter()
            .filter_map(|e| match e {
                Entry::Item(i) if i.style == ItemStyle::Check(true) => Some(i),
                _ => None,
            })
            .collect();
        assert_eq!(on.len(), 2);
        assert!(on.iter().all(|i| i.run.is_none()));
        assert_eq!(group_entries(&pane).len(), GROUPS.len());
    }

    #[test]
    fn place_and_column_menus() {
        let p = std::env::temp_dir();
        let fav = labels(&place_menu(&p, true));
        assert_eq!(fav.last().map(String::as_str), Some(tr!("app-sidebar-remove-favorite")));
        assert_eq!(fav[0], tr!("app-ctx-open-in-new-tab"));
        let other = labels(&place_menu(&p, false));
        assert_eq!(other.last().map(String::as_str), Some(tr!("app-ctx-add-to-favorites")));
        let config = Config::default();
        let pane = Pane::new(Location::Dir(p), ViewState::from_config(&config));
        let cols = column_menu(&pane);
        assert!(matches!(&cols[0], Entry::Caption(c) if c == tr!("app-ctx-columns")));
        let name = crate::models::requests::columns::label(Column::Name);
        let row = cols
            .iter()
            .find_map(|e| match e {
                Entry::Item(i) if i.label == name => Some(i),
                _ => None,
            })
            .expect("Name");
        assert!(!row.enabled && row.keep_open && row.icon == MenuIcon::Check, "Name stays");
        let ticks = cols.iter().filter(|e| matches!(e, Entry::Item(i) if i.keep_open)).count();
        assert_eq!(ticks, crate::models::requests::columns::choosable().len());
        assert!(
            matches!(cols.last(), Some(Entry::Item(i)) if !i.keep_open && matches!(i.run, Some(Run::Cmd(Cmd::Column(ColumnCmd::Reset(_))))))
        );
    }

    #[test]
    fn run_queues_commands() {
        let mut cmds = Vec::new();
        run(Run::Cmd(Cmd::PaneAction(PaneId::next(), Action::Refresh)), &mut cmds);
        assert_eq!(cmds.len(), 1);
    }

    #[test]
    fn terminal_tab_menu_queues_its_commands() {
        let entries = terminal_tab(7);
        let runs: Vec<Run> = entries
            .into_iter()
            .filter_map(|e| match e {
                Entry::Item(it) => it.run,
                _ => None,
            })
            .collect();
        assert_eq!(runs.len(), 4);
        let mut cmds = Vec::new();
        for r in runs {
            run(r, &mut cmds);
        }
        assert!(cmds.is_empty());
        assert_eq!(
            take_terminal_tab_cmds(),
            vec![TermTabCmd::Rename(7), TermTabCmd::New, TermTabCmd::External(7), TermTabCmd::Close(7)]
        );
        assert!(take_terminal_tab_cmds().is_empty());
    }

    fn runs(entries: Vec<Entry>) -> Vec<Option<Run>> {
        entries
            .into_iter()
            .filter_map(|e| match e {
                Entry::Item(it) => Some(it.run),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn smart_and_saved_search_menus() {
        use crate::models::smart::SmartCmd;
        let l = labels(&smart_folder(2));
        assert_eq!(l[0], tr!("views-smart-open"));
        assert!(l.iter().any(|s| s == tr!("views-smart-delete")));
        let r = runs(smart_folder(2));
        assert!(matches!(&r[2], Some(Run::Cmd(Cmd::Smart(SmartCmd::Edit(Some(2)))))));
        assert!(matches!(&r[3], Some(Run::Cmd(Cmd::Smart(SmartCmd::Delete(2))))));
        let failed = runs(smart_section(true));
        assert!(failed.last().is_some_and(Option::is_none), "no rebuild while the index failed");
        assert!(runs(smart_section(false)).iter().all(Option::is_some));
        // Saved searches from config.toml cannot be removed here.
        let cfg = runs(saved_search(0, 1));
        assert!(matches!(&cfg[0], Some(Run::Cmd(Cmd::RunSavedSearch(0)))) && cfg[1].is_none());
        let own = runs(saved_search(1, 1));
        assert!(matches!(&own[1], Some(Run::Cmd(Cmd::RemoveSavedSearch(1)))));
        // The disabled remove row says why (the GUI's hover text).
        let tip = |e: &[Entry]| match &e[1] {
            Entry::Item(it) => it.tip,
            _ => None,
        };
        assert_eq!(tip(&saved_search(0, 1)), Some(tr!("views-search-defined-in-config")));
        assert_eq!(tip(&saved_search(1, 1)), None);
        // The GUI's row menu: the same rows without "New smart folder".
        let row = labels(&smart_folder_row(2));
        assert_eq!(row[..], labels(&smart_folder(2))[..row.len()]);
        assert!(!row.iter().any(|s| s == tr!("views-smart-new")));
    }

    #[test]
    fn remote_connection_menu() {
        use crate::models::remote::RemoteCmd;
        use crate::services::remote::{AuthKind, SavedConn};
        let uri = soyuz_vfs::RemoteUri::parse("sftp://me@example.org/home").unwrap();
        let conn = SavedConn {
            id: "c1".into(),
            name: "Box".into(),
            uri: uri.display(),
            auth: AuthKind::Password,
            key_file: None,
            has_secret: false,
        };
        let idle = remote_connection(&conn, &uri, &soyuz_vfs::ConnState::Idle, true);
        let l = labels(&idle);
        assert_eq!(l.last().map(String::as_str), Some(tr!("remote-remove")));
        let r = runs(idle);
        assert!(matches!(&r[0], Some(Run::Cmd(Cmd::Remote(RemoteCmd::Open { new_tab: true, .. })))));
        assert!(r[2].is_none(), "nothing to disconnect");
        assert!(matches!(&r[3], Some(Run::Cmd(Cmd::CopyText(a))) if a.starts_with("sftp://")));
        let live = runs(remote_connection(&conn, &uri, &soyuz_vfs::ConnState::Connected, false));
        assert!(r.len() > live.len(), "a debug server cannot be removed");
        assert!(live[1].is_none(), "nor edited");
        assert!(matches!(&live[2], Some(Run::Cmd(Cmd::Remote(RemoteCmd::Disconnect(_))))));
    }
}
