# Configuration reference

<!-- Generated from crates/soyuz-core/src/config (schema, doc comments, Config::default()) and the
     comments in docs/config.example.toml by crates/soyuz-app/tests/docs_sync.rs. Do not edit by hand:
     run `SOYUZ_BLESS_DOCS=1 cargo test -p soyuz-app --test docs_sync`. -->

Everything Soyuz does is configured in one TOML file, `config.toml`. Every key is optional:
a missing key takes the default shown here, unknown keys are reported as warnings, and the file
is hot-reloaded (edits apply within a second; a parse error keeps the previous settings and
shows the line and column). The Settings window (<kbd>Ctrl</kbd>+<kbd>,</kbd>) edits the same
file and keeps your comments. An annotated sample is [config.example.toml](config.example.toml).

| OS | Location |
|---|---|
| Windows | `%APPDATA%\soyuz\config\config.toml` |
| Linux | `~/.config/soyuz/config.toml` |
| macOS | `~/Library/Application Support/soyuz/config.toml` |
| Portable | `portable-data\config.toml` next to the executable when an empty file named `portable` sits beside it |

Secrets never go in this file: API keys, remote passwords and MCP tokens live in the OS
credential store, and config values only reference them (`credential:<name>`).

Types: *string*, *integer*, *float*, *boolean*, arrays (`["a", "b"]`) and tables. A type
written as a list of quoted values is an enumeration: use one of them.

## Sections

- [`Top level`](#top-level)
- [`[general]`](#general)
- [`[appearance]`](#appearance)
- [`[fonts]`](#fonts)
- [`[fonts.ui]`](#fontsui)
- [`[fonts.ui_semibold]`](#fontsui_semibold)
- [`[fonts.terminal]`](#fontsterminal)
- [`[fonts.code]`](#fontscode)
- [`[fonts.hex]`](#fontshex)
- [`[fonts.numbers]`](#fontsnumbers)
- [`[theme]`](#theme)
- [`[layout]`](#layout)
- [`[workspace]`](#workspace)
- [`[toolbar]`](#toolbar)
- [`[context_menu]`](#context_menu)
- [`[sidebar]`](#sidebar)
- [`[[sidebar.portal]]`](#sidebarportal)
- [`[tags]`](#tags)
- [`[columns]`](#columns)
- [`[behaviour]`](#behaviour)
- [`[open]`](#open)
- [`[[open.default_apps]]`](#opendefault_apps)
- [`[[open.programs]]`](#openprograms)
- [`[jobs]`](#jobs)
- [`[terminal]`](#terminal)
- [`[archive]`](#archive)
- [`[search]`](#search)
- [`[[search.saved]]`](#searchsaved)
- [`[search.index]`](#searchindex)
- [`[search.disk_usage]`](#searchdisk_usage)
- [`[preview]`](#preview)
- [`[media]`](#media)
- [`[editor]`](#editor)
- [`[pdf]`](#pdf)
- [`[viewers]`](#viewers)
- [`[viewers.mesh_view]`](#viewersmesh_view)
- [`[viewers.cad_view]`](#viewerscad_view)
- [`[viewers.grid]`](#viewersgrid)
- [`[viewers.sqlite_view]`](#viewerssqlite_view)
- [`[git]`](#git)
- [`[sync]`](#sync)
- [`[updates]`](#updates)
- [`[performance]`](#performance)
- [`[remote]`](#remote)
- [`[linux]`](#linux)
- [`[tui]`](#tui)
- [`[monitor]`](#monitor)
- [`[[monitor.columns]]`](#monitorcolumns)
- [`[[monitor.saved_filters]]`](#monitorsaved_filters)
- [`[keys]`](#keys)
- [`[ai]`](#ai)
- [`[[ai.profiles]]`](#aiprofiles)
- [`[ai.tasks]`](#aitasks)
- [`[ai.tasks.fast]`](#aitasksfast)
- [`[ai.tasks.strong]`](#aitasksstrong)
- [`[ai.scope]`](#aiscope)
- [`[[ai.prices]]`](#aiprices)
- [`[ai.mcp]`](#aimcp)
- [`[[ai.mcp_clients]]`](#aimcp_clients)
- [`[[ai.mcp_servers]]`](#aimcp_servers)
- [`[ai.agent]`](#aiagent)
- [`[[ai.folders]]`](#aifolders)
- [`[[bookmarks]]`](#bookmarks)
- [`[[custom_commands]]`](#custom_commands)
- [`[scripting]`](#scripting)
- [`[automation]`](#automation)
- [`[[automation.rules]]`](#automationrules)
- [`[cli]`](#cli)

## `Top level`

| Key | Type | Default | Description |
|---|---|---|---|
| `schema` | integer | `9` | Schema version (`version` is accepted as an alias); see `config::migrate`. |

## `[general]`

| Key | Type | Default | Description |
|---|---|---|---|
| `start_location` | string | `"home"` | `"home"` \| `"last"` \| `"<path>"`. |
| `open_folders_in` | `"same_tab"` \| `"new_tab"` | `"same_tab"` | Open folders in the `same_tab` or a `new_tab`. |
| `single_click_open` | boolean | `false` | Open files and folders with a single click instead of a double click. |
| `confirm_delete` | boolean | `false` | Ask before moving to the trash (off: Delete trashes at once; it can be undone). |
| `confirm_permanent_delete` | boolean | `true` | Confirm before deleting permanently (Shift+Del). |
| `show_hidden` | boolean | `false` | Show hidden files and folders (also toggled with Ctrl+H). |
| `honour_dot_hidden` | boolean | `true` | Also hide the names listed in a folder's `.hidden` file (the GNOME / KDE convention). |
| `show_system` | boolean | `false` | Windows system files. |
| `show_extensions` | boolean | `true` | Show file name extensions. |
| `natural_sort` | boolean | `true` | Natural sort: `file2` before `file10`. |
| `case_insensitive_sort` | boolean | `true` | Sort names without regard to letter case. |
| `folders_first` | boolean | `true` | List folders before files. |
| `size_style` | `"binary"` \| `"decimal"` \| `"bytes"` | `"binary"` | `binary`: 1024-based: KiB, MiB, ...; `decimal`: 1000-based: kB, MB, ...; `bytes`: Exact byte count with thousands separators. |
| `date_format` | string | `"relative"` | relative \| short \| long \| iso \| "%Y-%m-%d %H:%M" |
| `default_view` | `"details"` \| `"grid"` \| `"list"` \| `"miller"` \| `"gallery"` | `"details"` | View for folders without a remembered view. |
| `gallery_subfolders` | boolean | `true` | The gallery view also shows the files inside every subfolder, as one wall of thumbnails (off: only the folder's own items). |
| `gallery_media_only` | boolean | `true` | The gallery's subfolder view lists only media: images, video, audio, 3D models, drawings and PDF (off: every file). Hidden files and folders are never listed there. |
| `double_click_speed_ms` | integer | `400` | Longest gap between the two clicks of a double click (ms). |
| `language` | string | `"auto"` | UI language: `"auto"` (the OS display language), `"en-US"` or `"tr-TR"`. Switches live. |
| `strict_windows_names` | boolean | `false` | Apply Windows file-name rules on every OS (see `validate_name_with`). |
| `advanced_settings` | boolean | `false` | The settings window shows every setting (`false`: the everyday ones; a search still finds the rest). |

## `[appearance]`

| Key | Type | Default | Description |
|---|---|---|---|
| `theme` | string | `"system"` | `"system"` \| `"dark"` \| `"light"` \| `"<name>"` (user theme in `themes/`). |
| `density` | `"compact"` \| `"cozy"` \| `"comfortable"` \| `"touch"` | `"cozy"` | Row and control height: `compact`, `cozy`, `comfortable` or `touch`. (`touch`: Large touch targets (rows, buttons and menu items grow to finger size)) |
| `ui_scale` | float | `1.0` | Interface zoom factor (Ctrl+= / Ctrl+- / Ctrl+0 change it). |
| `font` | string | — | Legacy (schema 1): read and moved into `[fonts.ui]` on load, never written. |
| `mono_font` | string | — | Legacy (schema 1): moved into `[fonts.terminal]` / `code` / `hex` on load. |
| `font_size` | float | `13.0` | Base UI text size in points. |
| `reduced_motion` | boolean | `false` | Turn off animations (transitions and springs jump to their end state). |
| `kinetic_scrolling` | boolean | `true` | Lists keep coasting after a touch drag or a trackpad flick, slowing down (off, or `reduced_motion`: they stop where the finger leaves). |
| `rubber_band` | boolean | `true` | Trackpad / touch scrolling stretches past the start and end of a list and springs back (off, or `reduced_motion`: it stops hard at the edge). Mouse wheels never do. |
| `toast_time_scale` | float | `0.5` | How long notifications stay up, as a multiple of their standard time (info 4 s, warning 6 s, error 8 s): 0.5 = half as long. Hovering one pauses its timer. |
| `merge_toasts` | boolean | `true` | Operations of the same kind (to the same destination) share one notification that counts them ("Moving 7/12 items to the trash") and whose Undo covers them all. Off: one notification per operation. |
| `high_contrast` | boolean | `false` | High-contrast palette (stronger text, borders and focus rings). |
| `icon_style` | `"colored"` \| `"mono"` | `"colored"` | `colored` file-type icons or `mono` (single color; folder colors stay). |
| `show_thumbnails` | boolean | `true` | Picture and video thumbnails in the grid and gallery views. |
| `thumbnail_size` | integer | `96` | Default thumbnail edge in the grid view (points). |
| `list_end_space` | integer | `64` | Blank space below the last item of a folder listing (points), so a full folder still has empty room to right-click for the folder menu (New folder, Paste, …). |
| `sidebar_width` | float | `220.0` | Sidebar width in points (dragging its edge updates it). |
| `custom_titlebar` | boolean | `true` | Soyuz draws its own title bar with the tabs in it; off = the system title bar. |
| `backdrop` | `"none"` \| `"mica"` \| `"acrylic"` | `"none"` | Windows 11 window backdrop behind translucent surfaces (no-op elsewhere; read at start). (`none`: Opaque theme colors; `mica`: Mica: the desktop wallpaper, heavily blurred and tinted; `acrylic`: Acrylic: a blur of whatever is behind the window) |
| `snap_layouts` | boolean | `true` | Windows 11 Snap Layouts flyout when hovering the maximize button (custom title bar). |
| `native_dialogs` | boolean | `true` | Dialogs, the settings window and menus that do not fit the window open as their own OS windows (movable outside the main window and onto other monitors); off = drawn inside the window (menus are then clipped to it). |
| `fallback_fonts` | `"auto"` \| `"startup"` \| `"off"` | `"auto"` | System fallback fonts for scripts Inter lacks (CJK, Hangul, emoji, Arabic / Hebrew). (`auto`: When a file name needs them (loaded on a background thread); `startup`: All of them in the background right after startup (also covers terminal output); `off`: Never (missing glyphs render as boxes)) |
| `color_emoji` | boolean | `true` | Emoji in colour (the system's colour emoji font: Segoe UI Emoji, Noto Color Emoji); off = a monochrome symbol font (Segoe UI Symbol, Noto Emoji). |
| `color_theme` | string | `"orbit"` | Color theme family: a built-in id (`orbit`, `nord`, `solarized`, `rose-pine`, `high-contrast`) or the file stem of a user theme in `themes/*.toml`. Each theme has a dark and a light variant; `theme` picks which one shows. |
| `accent` | string | `"theme"` | `"theme"` (the theme's own accent) \| `"system"` (the OS accent color, followed live) \| `"#RRGGBB"`. |
| `extension_badges` | boolean | `true` | Extension label badges on file icons in the grid / gallery views. |
| `folder_thumbnails` | boolean | `true` | 2×2 mosaic of the first images inside folders (grid / gallery views). |
| `video_thumbnails` | boolean | `true` | First-frame video thumbnails through the FFmpeg libraries (`[media]`). |
| `pdf_thumbnails` | boolean | `true` | First-page PDF thumbnails, rendered by `[preview] pdf_engine` (hayro is built in, so every PDF gets one); off = PDFs keep their icon. |
| `model_thumbnails` | boolean | `true` | 3D models (STL, OBJ, PLY, OFF, 3MF, glTF / GLB, FBX) show a rendered thumbnail: a lit 3/4 view (a 3MF's own picture when it has one); off = they keep their icon. |
| `drawing_thumbnails` | boolean | `true` | CAD drawings show a rendered thumbnail: DXF drawn on the paper of `[viewers.cad_view] background`, DWG only when the file carries a preview picture; off = their icon. |
| `program_icons` | boolean | `true` | Programs (`.exe`, `.scr`) show the icon stored in their own resources instead of the generic program glyph, in every file view. |
| `os_thumbnail_cache` | boolean | `true` | Reuse the thumbnails the system already made (Windows: Explorer's `thumbcache_*.db`; Linux: the shared freedesktop cache in `~/.cache/thumbnails`; read-only) before decoding a file ourselves. |
| `write_os_thumbnails` | boolean | `true` | Linux / BSD: write the thumbnails Soyuz makes itself into the shared freedesktop cache (`~/.cache/thumbnails`), so file managers and file choosers reuse them. Ignored on Windows and macOS. |
| `icon_pack` | string | `""` | File icon pack: `""` = the built-in Phosphor glyphs, `"flat"` = the built-in generated pack, else the folder name of a user pack in `icons/<name>/pack.toml`. |
| `thumb_disk_cache_mib` | integer | `256` | On-disk thumbnail cache in `thumbs/` (MiB; 0 = off). Thumbnails survive restarts. |
| `name_truncation` | `"keep_extension"` \| `"middle"` \| `"end"` | `"keep_extension"` | How names and paths too long for their space are cut: `keep_extension`, `middle` or `end`. (`keep_extension`: File names keep their start and extension (`report-fin….pdf`); folders and paths are cut in the middle; `middle`: Everything is cut in the middle (`report-…al-v3.pdf`); `end`: Everything is cut at the end (`report-final…`)) |
| `name_tooltips` | boolean | `true` | Hovering a file whose name was cut shows the whole name. |
| `welcome_tips` | boolean | `true` | New profiles start with the card of first steps (the palette's Welcome tips brings it back either way). |

## `[fonts]`

| Key | Type | Default | Description |
|---|---|---|---|
| `hinting` | boolean | `true` | TrueType hinting: snap stems to the pixel grid (crisper text at small sizes). |
| `subpixel_positioning` | boolean | `true` | Sub-pixel glyph positioning: more even letter spacing, slightly softer stems. |
| `hinting_strength` | `"crisp"` \| `"normal"` \| `"light"` | `"normal"` | How hard hinting snaps the outlines to the pixel grid (with `hinting = true`). (`crisp`: Snap stems horizontally and vertically: the sharpest text at 100 % scaling; `normal`: egui's default: snap vertically, keep the unhinted letter widths; `light`: Only snap heights (FreeType's "light" mode): truest shapes, softer stems) |
| `text_antialiasing` | `"lcd"` \| `"lcd_bgr"` \| `"grayscale"` | `"lcd"` | How glyph edges are smoothed: per colour stripe of an LCD panel (sharper at 100 % scaling), or grayscale. A GPU or renderer without per-channel blending uses grayscale. (`lcd`: LCD subpixel smoothing for panels with red, green, blue stripes (most of them); `lcd_bgr`: LCD subpixel smoothing for panels with blue, green, red stripes; `grayscale`: One coverage per pixel: no colour at glyph edges) |
| `text_gamma_dark` | float | `0.8` | Text weight on dark themes: the gamma that maps glyph coverage to opacity (lower = heavier, 1.0 = linear; 0 = egui's built-in `2c - c²` curve, close to 0.5). |
| `text_gamma_light` | float | `0.8` | Text weight on light themes (same scale; 1.0 = linear coverage, egui's default). |

## `[fonts.ui]`

One role's font.

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | string | `"Inter"` | Embedded or installed family name, or a font file path. Empty: `ui_semibold` uses the semibold face of the `ui` family, `numbers` uses Inter Tabular while the `ui` font is Inter and the `ui` font otherwise, other roles their default. |
| `embedded` | boolean | `false` | Only embedded fonts: the one `family` names when it is embedded, else the role's embedded default (Inter / Inter SemiBold / Cascadia Mono / Hack). Never reads system fonts. |
| `size_offset` | float | `0.0` | Points added to the role's text size (−4 … +8). |

## `[fonts.ui_semibold]`

One role's font.

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | string | `""` | Embedded or installed family name, or a font file path. Empty: `ui_semibold` uses the semibold face of the `ui` family, `numbers` uses Inter Tabular while the `ui` font is Inter and the `ui` font otherwise, other roles their default. |
| `embedded` | boolean | `false` | Only embedded fonts: the one `family` names when it is embedded, else the role's embedded default (Inter / Inter SemiBold / Cascadia Mono / Hack). Never reads system fonts. |
| `size_offset` | float | `0.0` | Points added to the role's text size (−4 … +8). |

## `[fonts.terminal]`

One role's font.

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | string | `"Cascadia Mono"` | Embedded or installed family name, or a font file path. Empty: `ui_semibold` uses the semibold face of the `ui` family, `numbers` uses Inter Tabular while the `ui` font is Inter and the `ui` font otherwise, other roles their default. |
| `embedded` | boolean | `false` | Only embedded fonts: the one `family` names when it is embedded, else the role's embedded default (Inter / Inter SemiBold / Cascadia Mono / Hack). Never reads system fonts. |
| `size_offset` | float | `0.0` | Points added to the role's text size (−4 … +8). |

## `[fonts.code]`

One role's font.

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | string | `"Hack"` | Embedded or installed family name, or a font file path. Empty: `ui_semibold` uses the semibold face of the `ui` family, `numbers` uses Inter Tabular while the `ui` font is Inter and the `ui` font otherwise, other roles their default. |
| `embedded` | boolean | `false` | Only embedded fonts: the one `family` names when it is embedded, else the role's embedded default (Inter / Inter SemiBold / Cascadia Mono / Hack). Never reads system fonts. |
| `size_offset` | float | `0.0` | Points added to the role's text size (−4 … +8). |

## `[fonts.hex]`

One role's font.

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | string | `"Cascadia Mono"` | Embedded or installed family name, or a font file path. Empty: `ui_semibold` uses the semibold face of the `ui` family, `numbers` uses Inter Tabular while the `ui` font is Inter and the `ui` font otherwise, other roles their default. |
| `embedded` | boolean | `false` | Only embedded fonts: the one `family` names when it is embedded, else the role's embedded default (Inter / Inter SemiBold / Cascadia Mono / Hack). Never reads system fonts. |
| `size_offset` | float | `0.0` | Points added to the role's text size (−4 … +8). |

## `[fonts.numbers]`

One role's font.

| Key | Type | Default | Description |
|---|---|---|---|
| `family` | string | `""` | Embedded or installed family name, or a font file path. Empty: `ui_semibold` uses the semibold face of the `ui` family, `numbers` uses Inter Tabular while the `ui` font is Inter and the `ui` font otherwise, other roles their default. |
| `embedded` | boolean | `false` | Only embedded fonts: the one `family` names when it is embedded, else the role's embedded default (Inter / Inter SemiBold / Cascadia Mono / Hack). Never reads system fonts. |
| `size_offset` | float | `0.0` | Points added to the role's text size (−4 … +8). |

## `[theme]`

`[theme.colors]`: design token name (e.g. `"accent"`, `"bg.window"`) → hex.

| Key | Type | Default | Description |
|---|---|---|---|
| `colors` | table: name → string | `{}` | optional overrides, hex strings, same names as the design tokens |

## `[layout]`

| Key | Type | Default | Description |
|---|---|---|---|
| `sidebar` | boolean | `true` | Show the sidebar. |
| `preview_pane` | boolean | `false` | Show the preview pane. |
| `dual_pane` | boolean | `false` | Start new tabs with two panes. |
| `dual_pane_orientation` | `"vertical"` \| `"horizontal"` | `"vertical"` | Side by side (`vertical` split) or stacked (`horizontal`). |
| `status_bar` | boolean | `true` | Show the status bar. |
| `folder_bar` | boolean | `true` | Show the folder title and quick actions in single-pane desktop windows. |
| `tab_strip` | `"always"` \| `"multiple"` | `"always"` | Show the tab strip `always` or only with `multiple` tabs. |
| `terminal_height` | float | `260.0` | Height of the terminal / bottom panel in points (120-720). |
| `min_file_list_width` | float | `320.0` | Width in points the file list keeps when panels docked on the right (editor, assistant, preview, activity, shelf) are open; they stop growing there. 0 = no limit. |
| `activity_panel` | `"right"` \| `"bottom"` \| `"floating"` | `"right"` | Where the activity (jobs) panel docks. |
| `focus_mode_hides` | array of strings | `["sidebar", "status_bar", "preview", "bottom_panel", "activity", "ai_panel", "tabs"]` | What focus mode (`toggle_focus_mode`) hides: `sidebar`, `status_bar`, `preview`, `bottom_panel`, `activity`, `ai_panel`, `tabs`. The toolbar and the listing stay. |

## `[workspace]`

`[workspace]`: windows, tab groups, saved workspaces, synchronized browsing, the per-tab history graph and the timeline.

| Key | Type | Default | Description |
|---|---|---|---|
| `new_window` | `"in_process"` \| `"process"` | `"in_process"` | What "New window" (Ctrl+N) opens. (`in_process`: Another window of this Soyuz (shares jobs, services and settings); `process`: A separate Soyuz process (`soyuz --new-window`)) |
| `launch` | `"new_window"` \| `"new_tab"` \| `"new_process"` | `"new_window"` | Starting `soyuz` while a window already runs: `new_window` / `new_tab` hand the request to the running Soyuz, `new_process` starts another process (next start). (`new_window`: The running Soyuz opens a new window (one process; no second copy in memory); `new_tab`: The running Soyuz opens a tab in its focused window; `new_process`: Start a separate Soyuz process every time) |
| `tear_off` | boolean | `true` | Drag a tab out of the tab strip to open it in its own window. |
| `tear_off_distance` | float | `48.0` | How far (points) a tab has to be dragged away from the strip to tear off. |
| `close_window_tabs` | `"ask"` \| `"merge"` \| `"close"` | `"ask"` | Closing a window that still has tabs. (`ask`: Ask whether to move the tabs to another window or close them; `merge`: Move them to another window; `close`: Close them) |
| `main_window_takeover` | `"auto"` \| `"move"` \| `"in_place"` | `"auto"` | Closing the main window while other windows are open: whether the window that stays also moves to the place, size and maximized state of the window whose tabs it takes over (`auto` \| `move` \| `in_place`). (`auto`: `in_place` where the window manager places the windows itself (a tiling window manager, any Wayland session), `move` elsewhere; `move`: …that window's place, size and maximized state, so it looks as if the main window closed; `in_place`: …nothing else: its own place, size and state stay as the window manager has them) |
| `restore_windows` | boolean | `true` | Reopen the other windows (with their positions) when the session is restored. |
| `panels_follow_window` | boolean | `true` | The editors, the assistant panel, the drop shelf and the tool windows open in the window that asks for them (and move to another window that invokes them); `false`: always in the main window. |
| `sync_relative` | boolean | `true` | Synchronized browsing follows any relative move (sibling folders, several levels), not only "into a child" / "up one level". |
| `history_graph_limit` | integer | `200` | Places remembered per tab in the "where was I" history graph. |
| `timeline_days` | integer | `7` | The timeline covers this many days (today, yesterday, this week, …). |
| `timeline_scan_folders` | integer | `40` | Recently visited folders scanned (one level) for changed files. |
| `timeline_max_items` | integer | `1000` | Most files the timeline lists. |
| `timeline_use_index` | boolean | `true` | Ask the search index (when one is available) for changed files too. |

## `[toolbar]`

Editable toolbar: action names plus `"|"` (separator), `"spacer"`, `"breadcrumb"`, `"view_menu"`, `"sort_menu"`, `"activity"`.

| Key | Type | Default | Description |
|---|---|---|---|
| `items` | array of strings | `["back", "forward", "up", "\|", "breadcrumb", "spacer", "filter", "view_menu", "s…` | Toolbar items, left to right. |

## `[context_menu]`

| Key | Type | Default | Description |
|---|---|---|---|
| `hide` | array of strings | `[]` | Action names to hide. |
| `order` | array of strings | `[]` | Optional explicit order; unknown names ignored. |
| `quick_bar` | boolean | `true` | A row of icon buttons at the top (cut, copy, paste, rename, duplicate, trash, properties; new folder / file, refresh, select all on the background); those actions then don't repeat as rows. |
| `grouped` | boolean | `true` | Related rows go into submenus (Copy as, Send to, Terminal, Tools, Paste special, Media); off = every row in one list. |
| `compact` | boolean | `true` | The actions in `extended` only show in the full menu: Shift+right-click, or "Show all" at the end of the menu; off = always the full menu. |
| `extended` | array of strings | `["delete_permanent", "new_symlink", "previous_versions", "reveal_in_system"]` | Action names shown only in the full menu (`compact`). |
| `contextual_first` | boolean | `true` | Rows for the selected file's type (run as administrator, extract, media tools, PDF password, join parts) come right after Open; off = further down. |
| `inline_tags` | boolean | `true` | Colour tags are one row of dots in the menu; off = a Tags submenu. |
| `collapse_commands` | integer | `3` | Custom commands and script actions go into a Commands submenu when there are more than this many (0 = never). |

## `[sidebar]`

| Key | Type | Default | Description |
|---|---|---|---|
| `sections` | array of `"favorites"` \| `"devices"` \| `"portal"` \| `"cloud"` \| `"tags"` \| `"network"` \| `"trash"` \| `"tree"` \| `"smart"` | `["favorites", "devices", "portal", "tags", "trash", "network", "cloud", "smart"]` | Sidebar sections in display order; leave one out to hide it. |
| `mode` | `"places"` \| `"tree"` \| `"both"` | `"places"` | `places` \| `tree` \| `both`. (`places`: Favorites, devices, portal, tags … (no disk tree); `tree`: Only the disk tree (drives + home), filling the sidebar; `both`: The places sections with the disk tree as the `tree` section) |
| `tree_follow` | boolean | `true` | Expand the tree to the active pane's folder and highlight it. |
| `tree_drag_expand_ms` | integer | `700` | Hovering a drag over a collapsed tree folder expands it after this delay (milliseconds; 0 = never). |
| `gtk_bookmarks` | boolean | `true` | Linux: show the GTK bookmarks (`~/.config/gtk-3.0/bookmarks`, shared with Nautilus and other GTK file managers) under Favorites. |
| `system_folders` | boolean | `true` | System folders (AppData, ProgramData, `~/.config`, …) below the favorites, after a divider (its hide button turns this off). |
| `system_folder_list` | array of strings | `["appdata", "local_appdata", "programdata", "temp", "xdg_config", "xdg_data", "xdg_cache"]` | Which system folders show (those that exist on this OS, in a fixed order). Windows: `appdata`, `local_appdata`, `locallow`, `programdata`, `program_files`, `program_files_x86`, `temp`, `public`, `start_menu`, `startup`, `fonts`, `hosts`, `windows`, `soyuz_config`. Linux: `xdg_config`, `xdg_data`, `xdg_cache`, `xdg_state`, `local_bin`, `applications`, `autostart`, `flatpak_apps`, `temp`, `etc`, `opt`, `var_log`, `soyuz_config`. |
| `unmounted_devices` | `"all"` \| `"removable"` \| `"off"` | `"all"` | Linux: unmounted disks and partitions listed under Devices (click to mount, or to unlock BitLocker / LUKS): `all` \| `removable` \| `off`. (`all`: Every mountable or unlockable disk and partition, internal ones included; `removable`: Only removable media (USB, SD cards); `off`: None: only mounted volumes are listed) |
| `hidden_devices` | array of strings | `[]` | Linux: devices hidden from the Devices section ("Hide from sidebar"): filesystem UUIDs or device paths (`/dev/sdb1`). |
| `appimage_mounts` | boolean | `false` | Linux: list the FUSE mounts of running AppImage programs (`/tmp/.mount_…`) as drives under Devices and on This PC. Off by default: they are a program's own read-only files, not storage. |
| `disk_health` | boolean | `true` | This PC's drive cards show each drive's health (SMART / NVMe: temperature, wear, bad sectors), and a drive that reports failing raises a warning. |
| `drive_details` | boolean | `true` | This PC shows a details panel under the drive cards for the selected drive: volume, model, serial, firmware, bus, health and the full SMART / NVMe health table. |
| `drive_single_click_opens` | boolean | `false` | A single click on a drive card on This PC opens the drive (the old behaviour); off, a click selects it (its details show in the panel) and a double click or Enter opens it. |
| `drive_timeout_secs` | integer | `10` | Seconds a drive may take to answer This PC's background queries (health, details, eject check, free space) before it is shown as not responding (2–120). A hung or failing drive never stalls the window: its query keeps waiting on its own thread and is not asked again until it answers. |

## `[[sidebar.portal]]`

A `[[sidebar.portal]]` entry: a folder pinned to the Portal section.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `path` | string | — | The pinned folder. |
| `name` | string | — | Label shown in the sidebar; empty = the folder's name. |

## `[tags]`

`[tags]`: display names of the eight color tags. Membership is stored by color, so renaming a tag never touches the tagged items.

| Key | Type | Default | Description |
|---|---|---|---|
| `names` | array of strings | `["", "", "", "", "", "", "", ""]` | Custom names in color order (red, orange, yellow, green, cyan, blue, purple, gray). An empty entry (or a missing one) shows the translated color name; names are trimmed and cut at 40 characters. |
| `sync_xdg_tags` | boolean | `true` | Linux: mirror color tags to the `user.xdg.tags` extended attribute, so Dolphin and other apps that read it see them (no effect elsewhere). |

## `[columns]`

| Key | Type | Default | Description |
|---|---|---|---|
| `details` | array of `"name"` \| `"size"` \| `"kind"` \| `"modified"` \| `"created"` \| `"accessed"` \| `"attributes"` \| `"mode"` \| `"owner"` \| `"extension"` \| `"path"` \| `"tags"` \| `"git_status"` \| `"dimensions"` \| `"duration"` \| `"link_target"` \| `"checksum"` \| `"item_count"` \| `"script1"` \| `"script2"` \| `"script3"` \| `"script4"` | `["name", "size", "kind", "modified"]` | Columns of the details view, in order. |
| `widths` | table: name → float | 4 entries | Column name (`snake_case`) → width in points. |

## `[behaviour]`

| Key | Type | Default | Description |
|---|---|---|---|
| `rename_selects` | `"stem"` \| `"all"` | `"stem"` | Inline rename preselects the name `stem` (without extension) or `all`. |
| `cursor_after_delete` | `"next"` \| `"previous"` \| `"none"` | `"next"` | Where the cursor goes when the item under it is deleted. (`next`: The next item, or the previous one at the end of the list; `previous`: The previous item, or the next one at the start of the list; `none`: No item: the next arrow key starts from the top) |
| `paste_conflict` | `"ask"` \| `"overwrite"` \| `"skip"` \| `"keep_both"` | `"ask"` | Default answer when a pasted name already exists (`ask` shows the conflict dialog). |
| `paste_images` | boolean | `true` | Paste with a picture on the system clipboard (a screenshot, a copied image) saves it into the folder as a PNG file, selected for renaming. Copied files still win. |
| `clipboard_history` | integer | `10` | File sets copied or cut in Soyuz kept for *Clipboard history* (0 = off). |
| `drag_default` | `"auto"` \| `"copy"` \| `"move"` \| `"ask"` | `"auto"` | Drag and drop default operation. (`auto`: Same device = move, otherwise copy) |
| `remember_folder_views` | boolean | `true` | Remember view, sort and columns per folder (`views.toml`). |
| `restore_session` | boolean | `true` | Reopen the tabs, panes and windows of the last session at startup. |
| `auto_refresh` | boolean | `true` | Watch open folders and refresh them when files change. |
| `watch_debounce_ms` | integer | `250` | Collect file-system change events for this long before refreshing (ms). |
| `watch_poll_interval_ms` | integer | `2000` | When the system's change-notification limit is used up (Linux: inotify `fs.inotify.max_user_watches`), open folders are polled this often instead (ms). |
| `type_ahead` | `"jump"` \| `"filter"` | `"jump"` | Typing in the file list `jump`s to the first match or `filter`s the list. |
| `middle_click` | `"new_tab"` \| `"other_pane"` \| `"nothing"` | `"new_tab"` | Middle-clicking a folder opens it in a `new_tab`, the `other_pane`, or does `nothing`. |
| `spring_loaded_folders` | boolean | `true` | Hovering a folder during a drag opens it (Explorer / Finder "spring-loaded folders"). |
| `spring_load_delay_ms` | integer | `700` | Hover time before a spring-loaded folder opens (ms). |
| `drag_out` | boolean | `true` | Dragging items out of the window hands them to other apps (desktop, Explorer, editors) as files (Windows OLE drag and drop). |

## `[open]`

`[open]`: the applications Soyuz opens files with instead of the system's default (Enter, double-click, Open, `soyuz open`). Set from Open with… ("Always use this app") or Settings → Behaviour.

| Key | Type | Default | Description |
|---|---|---|---|
| `remember_choice` | boolean | `true` | Open with… preselects the application last chosen for the same file type. |
| `choose_when_unknown` | boolean | `true` | A file no application is registered for (an unknown type, or one without an extension) opens Open with… on Enter / double-click instead of an error; off = the error notification. |
| `always_for_unknown` | boolean | `true` | Open with… for a type no application is registered for starts with "Always use this app" ticked, so the program you pick opens that type from then on; off = it starts unticked and every file of the type asks again. |
| `run_binaries` | boolean | `true` | Enter / double-click on a native program (Linux: an executable ELF binary or AppImage) runs it, in its own folder, ahead of `default_apps`; off = it opens like any other file. Executable scripts and shared libraries are never run. |
| `store_apps_via_explorer` | boolean | `true` | Windows: a file whose default app is a Store app Soyuz cannot start itself (Photos, …) is handed to Explorer, which opens it in that app; off = it opens with the first registered program Soyuz can start (or Open with… when there is none). |
| `elevate_when_required` | boolean | `true` | Windows: Enter / double-click on a program that needs administrator rights (its manifest asks for them, e.g. most installers) starts it through the UAC prompt; off = it fails with an error and only "Run as administrator" starts it. |
| `palette_apps` | boolean | `true` | The command palette also lists the applications installed on the system (the Start menu and Store apps on Windows, desktop entries on Linux, the Applications folders on macOS): type a name to start one, or `!` to list only apps; off = neither. |
| `system_tools` | boolean | `true` | Right-clicking "This PC" (Linux / macOS: "Computer") in the sidebar or on its page lists the system's own tools: on Windows those of the Start button's right-click menu (Event Viewer, Device Manager, Disk Management, Terminal, Task Manager, …) and more administrative tools, on Linux the desktop's Settings, System Monitor, Disks, Logs, …, on macOS System Settings and the Utilities; each can also run as administrator. Plus Run… and "Shut down or sign out". Off = only Open remains. |
| `pdf_in_viewer` | boolean | `false` | Enter / double-click (Open) on a PDF opens it in Soyuz's PDF viewer instead of the default application; off = the default application (F4 opens the viewer either way). |
| `viewers_on_enter` | boolean | `false` | Enter / double-click (Open) on a file a built-in viewer shows (`[viewers]`: drawings, 3D models, documents, spreadsheets, certificates, …) opens it in that viewer instead of the default application; off = the default application (F4 opens the viewer either way). |
| `last_used` | table: name → string | `{}` | The application last chosen in Open with…, by extension (its `id`, else its program path; `"."` for files without an extension). Written by Soyuz. |

## `[[open.default_apps]]`

One `[[open.default_apps]]` rule.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `extensions` | array of strings | — | Extensions without the dot, any case (`["mp4", "mkv"]`); `"tar.gz"` matches the end of the name; `"."` matches files without an extension (`README`, `.bashrc`). |
| `name` | string | — | The application's name (shown in Settings and Open with…). |
| `program` | string | — | The program: an absolute path (macOS: the `.app` bundle). |
| `args` | array of strings | — | Arguments; `%1` is replaced by the file (appended when no argument has a placeholder). On Windows, command-line fragments as the registry has them. |
| `id` | string | — | The registered application it came from (ProgId / desktop entry / bundle id); empty for a program chosen by path. |

## `[[open.programs]]`

One `[[open.default_apps]]` rule.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `extensions` | array of strings | — | Extensions without the dot, any case (`["mp4", "mkv"]`); `"tar.gz"` matches the end of the name; `"."` matches files without an extension (`README`, `.bashrc`). |
| `name` | string | — | The application's name (shown in Settings and Open with…). |
| `program` | string | — | The program: an absolute path (macOS: the `.app` bundle). |
| `args` | array of strings | — | Arguments; `%1` is replaced by the file (appended when no argument has a placeholder). On Windows, command-line fragments as the registry has them. |
| `id` | string | — | The registered application it came from (ProgId / desktop entry / bundle id); empty for a program chosen by path. |

## `[jobs]`

| Key | Type | Default | Description |
|---|---|---|---|
| `max_parallel` | integer | `4` | Jobs that may run at the same time (instant ones do not count). |
| `per_device_serial` | boolean | `false` | Queue jobs that touch the same drive one after another, whatever `max_parallel` says (faster on spinning disks). |
| `instant` | array of `"create"` \| `"rename"` \| `"attributes"` \| `"trash"` \| `"restore"` \| `"move"` \| `"remote"` | `["create", "rename", "attributes", "trash", "restore", "move", "remote"]` | Your own quick operations that start at once instead of queueing, undo and redo included: `create` (folder, file, link), `rename`, `attributes`, `trash`, `restore`, `move` (within one drive), `remote` (new folder and rename on a server). They only wait for a job that is using the same items. |
| `reset_apply_all_between_jobs` | boolean | `true` | "Apply to all" in a conflict dialog lasts for one job only; off = it carries over to the following jobs. |
| `show_blocking_programs` | boolean | `true` | When an item cannot be moved, renamed or deleted because a program has it (or something inside it) open, name that program and offer to close it (Windows). |
| `end_blocking_programs` | boolean | `true` | Also offer to end such a program at once, which loses its unsaved work; off = it can only be asked to close. |
| `when_item_gone` | `"cancel"` \| `"skip"` \| `"wait"` | `"cancel"` | A job waits for an answer about an item (a conflict, an error) and the item disappears meanwhile: `cancel` the job, `skip` the item and go on, or `wait` for an answer anyway. |
| `verify_after_copy` | boolean | `false` | Hash-compare every copied file with its source (BLAKE3) after the copy. |
| `copy_buffer_mib` | integer | `8` | Copy buffer size (MiB). |
| `unbuffered_threshold_mib` | integer | `256` | Files larger than this are copied with unbuffered I/O, bypassing the OS cache (MiB). |
| `preserve` | array of `"times"` \| `"attrs"` \| `"xattr"` \| `"acl"` \| `"owner"` \| `"sparse"` | `["times", "attrs", "xattr"]` | Metadata copied along with file data. |
| `reflink` | `"auto"` \| `"never"` \| `"always"` | `"auto"` | Copy-on-write clones (ReFS block cloning, btrfs / APFS reflinks): `auto`, `never` or `always`. |
| `copy_duplicates` | `"copy"` \| `"clone"` \| `"link"` | `"clone"` | Files a copy job copies more than once (same content): `clone` them from the first copy where the destination can (ReFS / Dev Drive, btrfs, XFS, APFS), hard-`link` them to it (the copies then change together), or `copy` each. |
| `history_limit` | integer | `500` | Finished jobs kept in the history (for undo / redo). |
| `trash_unsupported` | `"ask"` \| `"permanent"` \| `"skip"` | `"ask"` | When a volume has no trash: `ask`, delete `permanent`ly (still asking while `general.confirm_permanent_delete` is on) or `skip`. |
| `auto_open_activity` | boolean | `false` | Open the activity panel when a job runs for more than a second. Off: the job count glows in the status bar while jobs run, and a click on it opens the panel. |
| `io_stats` | boolean | `true` | A job's details start with "Why is this slow?": its speeds, where the time went (moving, stalled, counting, queued, paused, waiting for an answer) and what holds it back. |
| `offer_elevated_retry` | boolean | `true` | When an item fails with access denied, its error prompt offers "Retry as administrator": that item (only the failing ones) goes to a helper started with administrator rights (one UAC prompt on Windows, polkit on Linux). |
| `elevated_retry_scope` | `"job"` \| `"item"` | `"job"` | After one "Retry as administrator", the job's later access-denied items: `job` = go to the helper without asking again, `item` = ask for every item. (`job`: One "Retry as administrator" covers the rest of the job; `item`: Every access-denied item asks again) |
| `elevated_helper_idle_secs` | integer | `60` | The administrator helper quits after this many seconds with nothing to do; the next "Retry as administrator" then asks for approval again (10-1800). |

## `[terminal]`

| Key | Type | Default | Description |
|---|---|---|---|
| `shell` | string | `""` | Empty = auto-detect. |
| `args` | array of strings | `[]` | Arguments for the shell. |
| `follow_navigation` | boolean | `true` | The terminal changes directory when the focused pane navigates. |
| `cd_on_tab_switch` | boolean | `true` | With one shared terminal, switching tabs also changes its directory. |
| `shell_integration` | boolean | `true` | Inject prompt hooks so the shell reports its working directory (OSC 7). |
| `escape_returns_focus` | boolean | `true` | Esc on an empty prompt line returns keyboard focus to the file list. |
| `scrollback` | integer | `10000` | Lines of scrollback per terminal. |
| `font_size` | float | `13.0` | Terminal font size in points. |
| `theme` | string | `"auto"` | `"auto"` (derive from app theme) \| `"<name>"`. |
| `per_tab` | boolean | `false` | One terminal set per tab (`true`) or one shared by all tabs (`false`). |
| `follow_shell` | boolean | `false` | Reverse sync: when the shell reports a new cwd, navigate the focused pane there. |
| `osc52` | `"ask"` \| `"allow"` \| `"deny"` | `"ask"` | What to do when a program asks to set the clipboard (OSC 52). Clipboard reads are always denied. (`ask`: Show a prompt (Allow once / Always for this session / Deny)) |
| `close_window_with_sessions` | `"ask"` \| `"kill"` | `"ask"` | Closing a window (and its tabs) that still has terminals with running shells. (`ask`: Ask before closing the terminals; `kill`: Close them (their shells and programs end)) |
| `external` | string | `""` | The terminal program "Open external terminal here" starts: empty = automatic (the system's own: Windows Terminal, else PowerShell; `xdg-terminal-exec` / `$TERMINAL` on Linux; Terminal.app on macOS), else a program name or path (`wt`, `wezterm`, `C:\Tools\beacon.exe`; macOS: an app name or bundle). |
| `external_args` | array of strings | `[]` | Arguments for the external terminal; `{dir}` stands for the folder. Empty: known terminals get their own working-directory flag, any other program is started in the folder. |

## `[archive]`

`[archive]`: extraction safety.

| Key | Type | Default | Description |
|---|---|---|---|
| `preserve_special_bits` | boolean | `false` | Keep setuid / setgid / sticky bits from archive entries (unix). Off: modes are masked to `0o777`. |
| `bomb_ratio` | integer | `100` | Decompression-bomb guard: total extracted bytes may reach `bomb_ratio` × the archive's size (0 = no ratio limit) ... |
| `bomb_floor_mib` | integer | `1024` | ... but never less than this many MiB. |
| `max_entries` | integer | `1000000` | Most entries one extraction may write (0 = unlimited). |
| `max_entry_mib` | integer | `32768` | Largest single entry in MiB (0 = unlimited). |
| `edit_level` | integer | `6` | Compression level (0 = store, 1-9) for files added while editing inside an archive (zip, tar.*, 7z; a tar.* or 7z is recompressed whole at this level). |
| `nested_max_mib` | integer | `2048` | Archives inside archives or on servers are fetched to a private temp copy to browse, preview and extract them, up to this many MiB (0 = never). |

## `[search]`

| Key | Type | Default | Description |
|---|---|---|---|
| `threads` | integer | `0` | 0 = auto. |
| `respect_gitignore` | boolean | `false` | Skip files ignored by `.gitignore` / `.ignore` when searching. |
| `content_max_mib` | integer | `8` | Content search skips files larger than this (MiB). |
| `document_text` | boolean | `true` | Content search and the index's content words also read the text of PDFs (through pdfium when it is installed, else the built-in reader), for files up to `[preview] max_document_mib`. |

## `[[search.saved]]`

A `[[search.saved]]` entry. `query` is kept as a raw TOML table and deserialized into `soyuz_search::SearchQuery` by the search crate / app (core cannot depend on search).

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Name shown in the sidebar and palette. |
| `query` | table | — | The search query (the fields of the search panel). |

## `[search.index]`

`[search.index]`: the optional background file index (SQLite + FTS5) that makes searches over the indexed roots instant and powers smart folders.

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | boolean | `false` | Build and use the background index. |
| `roots` | array of strings | `["~"]` | Folders to index; `~` is the home folder. |
| `exclude` | array of strings | `["node_modules", ".git", ".hg", ".svn", "target", "__pycache__", ".cache", "$REC…` | Names (`node_modules`, `*.tmp`) or path endings (`AppData/Local/Temp`) to skip. On Linux and macOS a pattern starting with `/` or `~/` is anchored there (`/proc`, `~/snap`) instead of matching any path ending. |
| `linux_exclude` | array of strings | `[".local/share/Trash", ".var/app/*/cache", ".local/share/containers", ".local/sh…` | Extra patterns (same syntax as `exclude`) used only on Linux: caches, the trash, container and game stores, and the kernel's pseudo file systems. |
| `content` | boolean | `false` | Also index the words of small text files (`content:` queries). |
| `content_max_kib` | integer | `1024` | Largest file whose contents are indexed (KiB). |
| `content_extensions` | array of strings | `["txt", "md", "markdown", "rst", "org", "log", "csv", "json", "toml", "yaml", "y…` | Extensions whose contents are indexed. |
| `usn_journal` | boolean | `true` | On NTFS, catch up with changes made while Soyuz was closed by reading the change journal (needs administrator rights; otherwise the roots are re-crawled). |
| `throttle_ms` | integer | `2` | Pause after every 1000 crawled entries (ms); higher is gentler on the disk. |
| `smart_refresh_secs` | integer | `2` | Smart folders refresh at most this often while the index changes (seconds). |
| `use_for_search` | boolean | `true` | Searches use the index when it covers the folder (off = always walk the disk). |
| `rescan_interval_secs` | integer | `600` | When a root can't be watched for changes (Linux: the inotify watch limit `fs.inotify.max_user_watches` is used up), re-check its folders this often instead (seconds; only folders whose modification time changed are re-read). |

## `[search.disk_usage]`

`[search.disk_usage]`: what Analyze disk usage leaves out when it scans a folder. Mounts and paths are only skipped below the scanned folder: analyzing `/mnt/usb` itself still measures that drive.

| Key | Type | Default | Description |
|---|---|---|---|
| `skip_system_mounts` | boolean | `true` | Skip kernel and memory filesystems mounted below the scanned folder (`/proc`, `/sys`, `/dev`, `/run`, tmpfs, overlay and squashfs images, automount points). |
| `skip_network_mounts` | boolean | `true` | Skip network shares mounted below the scanned folder (NFS, SMB, SSHFS, …). |
| `skip_drive_mounts` | boolean | `true` | Skip other drives mounted below the scanned folder: removable media and anything mounted under `/mnt`, `/media` or `/run/media`. |
| `one_filesystem` | boolean | `false` | Stay on the scanned folder's filesystem: skip every mount of another device, like `du -x` (btrfs subvolumes of the same filesystem are still measured). |
| `exclude` | array of strings | `["/proc", "/sys", "/dev", "/run", "/.snapshots"]` | Folders never measured: absolute paths (`/proc`, `~/.cache`); `~` is the home folder. Matched exactly, so a folder of the same name elsewhere is still measured. |

## `[preview]`

| Key | Type | Default | Description |
|---|---|---|---|
| `max_text_kib` | integer | `512` | Text previews read at most this much of a file (KiB). |
| `max_image_mp` | integer | `40` | Largest image the preview decodes (megapixels). |
| `syntax_theme` | string | `"auto"` | Syntax highlighting theme for code previews (`auto` follows the app theme). |
| `pdf` | boolean | `true` | PDF previews in the preview pane and Quick Look: first page, document facts and text. Off = PDFs show a plain card (and their raw bytes on request). |
| `pdf_engine` | `"hayro"` \| `"pdfium"` | `"hayro"` | Which engine renders PDFs in the preview pane, Quick Look, thumbnails and document text: `hayro` (built in) or `pdfium` (used when its library loads, see `pdfium_dir`; else hayro). The PDF viewer always uses hayro. (`hayro`: The built-in pure-Rust renderer; `pdfium`: pdfium when its library is found (`[preview] pdfium_dir`), else hayro) |
| `thumb_cache_mib` | integer | `64` | Memory budget of decoded thumbnails (MiB of graphics memory, counting each texture's alignment and per-texture overhead). |
| `thumb_idle_trim_secs` | integer | `60` | Free thumbnails not drawn for this many seconds, even while the app is idle (0 = keep them until the memory budget needs the room). |
| `preview_cache_mib` | integer | `96` | Memory budget of decoded previews (images, text, media) (MiB). |
| `pdfium_dir` | string | `""` | Folder holding `pdfium.dll` / `libpdfium.so` / `libpdfium.dylib`; empty = next to the executable, then the config dir. Never downloaded. |
| `office` | boolean | `true` | docx / xlsx / pptx / odt / ods / odp structure and text. |
| `epub` | boolean | `true` | EPUB title, author, cover and table of contents. |
| `fonts` | boolean | `true` | Font specimens (ttf / otf / ttc / woff). |
| `models` | boolean | `true` | 3D model quick render (glTF / GLB, STL, OBJ, PLY, 3MF, OFF, FBX). |
| `cad` | boolean | `true` | CAD drawings (DXF, and the version facts of DWG files) in the preview pane and Quick Look. |
| `data` | boolean | `true` | Tables in the preview pane and Quick Look: CSV / TSV files and the built-in spreadsheet viewer's sheets. |
| `info` | boolean | `true` | Certificates, SSH public keys, torrents, calendars and contacts as fact cards in the preview pane and Quick Look. |
| `model_turntable` | boolean | `true` | Slowly spin 3D models until they are dragged (off with reduced motion too). |
| `audio_waveform` | boolean | `true` | Decode audio for a waveform image. |
| `audio_playback` | boolean | `true` | Play / pause / seek audio in the preview. |
| `video` | boolean | `true` | Video previews: container metadata, and a poster frame when the FFmpeg libraries are loaded (`[media]`). |
| `diff` | boolean | `true` | Side-by-side / unified diff when exactly two text files are selected. |
| `max_document_mib` | integer | `64` | Office / EPUB / PDF files (and each part inside them) larger than this are not parsed (MiB). |
| `sheet_rows` | integer | `200` | Spreadsheet preview: rows read from the first sheet. |
| `max_model_mib` | integer | `128` | 3D model files larger than this are not loaded (MiB). |
| `max_audio_mib` | integer | `512` | Audio files larger than this get no waveform (MiB). |
| `max_diff_kib` | integer | `1024` | Each side of a diff is read up to this size (KiB). |
| `folder_notes` | boolean | `true` | A folder's preview shows its notes file (the first of `folder_notes_files` it holds, Markdown rendered) with an Edit button. |
| `folder_notes_files` | array of strings | `["README.md", "README.markdown", "README.txt", "README", "NOTES.md", ".notes.md"]` | File names looked for, in order (case-insensitive). |

## `[media]`

`[media]`: the FFmpeg libraries (loaded at run time, never linked), the in-app video player and the media tools (Convert, Extract audio, Trim, Save frame).

| Key | Type | Default | Description |
|---|---|---|---|
| `ffmpeg` | boolean | `true` | Use the FFmpeg libraries when they are found (bundled, `ffmpeg_dir`, the config dir's `ffmpeg/` folder, or the system's). Off: metadata-only video previews, Symphonia audio, no player or media tools. |
| `ffmpeg_dir` | string | `""` | Folder searched first for the libraries (`avcodec-63.dll` / `libavcodec.so.63` / `libavcodec.63.dylib` and the other four); empty = next to the executable, then `<config dir>/ffmpeg`, then the system folders. A change applies to the next load (after a restart once libraries were loaded). |
| `threads` | integer | `0` | Decoder threads per file (the player, and the decoders and video encoders of the media tools); 0 = one per core. |
| `hw_decode` | `"auto"` \| `"off"` \| `"d3d11va"` \| `"vaapi"` \| `"videotoolbox"` | `"auto"` | Hardware video decoding (`auto` picks the platform's decoder when the codec has one; any failure falls back to software decoding). (`auto`: The platform's decoder (D3D11VA, VAAPI, VideoToolbox) when the codec has one; `off`: Software decoding only; `d3d11va`: Windows; `vaapi`: Linux; `videotoolbox`: macOS) |
| `gpu_yuv` | boolean | `false` | Convert video frames from YUV on the GPU (GPU renderer only): pictures up to 1.5 × `max_px` are uploaded as decoded and scaled by the GPU, with the stream's own colour matrix and range, and HDR (PQ / HLG) tone-mapped to SDR. Off: frames are converted to RGB on the CPU. |
| `audio_backend` | `"auto"` \| `"ffmpeg"` \| `"symphonia"` | `"auto"` | Which decoder plays and analyses audio: `auto` = FFmpeg when loaded, else Symphonia. (`auto`: FFmpeg when its libraries are loaded, Symphonia otherwise; `ffmpeg`: Always the FFmpeg libraries (no audio preview without them); `symphonia`: Always the pure-Rust decoder (mp3, flac, wav, ogg, aac, alac, …)) |
| `player` | boolean | `true` | Play videos in the preview pane and Quick Look (off: poster frame only). |
| `autoplay` | boolean | `false` | Start playing as soon as a video is previewed. |
| `quicklook_space_plays` | boolean | `false` | In Quick Look, Space plays / pauses a video or audio file (Esc closes); off: Space closes Quick Look as on every other file (P / K play and pause either way). |
| `loop` | boolean | `false` | Restart from the beginning at the end. |
| `volume` | integer | `80` | Player volume, 0–100 (written back when changed in the player). |
| `muted` | boolean | `false` | Player muted (written back when changed in the player). |
| `seek_step_secs` | float | `5.0` | Seconds the player skips on ←/→. |
| `max_px` | integer | `1280` | Longest edge of video frames decoded for the preview pane and Quick Look (pixels); bigger sources are scaled down while decoding. |
| `tui_fps` | integer | `8` | Frames per second drawn as terminal images by the terminal UI's player. |
| `poster_secs` | float | `0.0` | The poster frame is taken this many seconds in (clamped to the duration); 0 = a tenth of the duration, at most 5 s. |
| `tools` | boolean | `true` | Show the media tools (Convert…, Extract audio…, Trim…, Save frame…) in menus. |
| `faststart` | boolean | `true` | MP4 / MOV / M4A files written by the media tools get their index in front of the samples ("faststart"), so they start playing before they are fully downloaded. |

## `[editor]`

`[editor]`: the built-in text / hex / image editors ("Edit in Soyuz", F4).

| Key | Type | Default | Description |
|---|---|---|---|
| `dock` | `"right"` \| `"bottom"` | `"right"` | Where the editor panel docks. |
| `font_size` | float | `13.0` | Text editor font size (points). |
| `tab_width` | integer | `4` | Columns per tab stop. |
| `wrap` | boolean | `false` | Soft-wrap long lines. |
| `show_whitespace` | boolean | `false` | Draw spaces and tabs as faint dots / arrows. |
| `max_text_mib` | integer | `20` | Text files larger than this open read-only in the hex editor. |
| `backup_to_trash` | boolean | `true` | Before overwriting a file, put a copy of the previous version (`<name>.bak`) in the trash. |
| `jpeg_quality` | integer | `92` | JPEG quality when an edited JPEG is saved (always a lossy re-encode). |
| `max_image_mp` | integer | `200` | Largest image the image editor decodes (megapixels). |

## `[pdf]`

`[pdf]`: the built-in PDF viewer (F4 on a PDF, or Enter with `[open] pdf_in_viewer`).

| Key | Type | Default | Description |
|---|---|---|---|
| `default_zoom` | `"fit_width"` \| `"fit_page"` \| `"actual"` | `"fit_width"` | Zoom of a newly opened document: `fit_width`, `fit_page` or `actual` (100 %). (`fit_width`: The page width fills the view; `fit_page`: The whole page fits in the view; `actual`: 100 %) |
| `sidebar` | `"none"` \| `"thumbnails"` \| `"outline"` | `"none"` | Sidebar shown when a document opens: `none`, `thumbnails` or `outline`. (`none`: No sidebar; `thumbnails`: Page thumbnails; `outline`: The document outline (bookmarks)) |
| `sidebar_width` | float | `180.0` | Sidebar width (points, 120–400). |
| `page_gap` | float | `12.0` | Gap between pages (points, 0–64). |
| `dark_pages` | `"off"` \| `"invert"` \| `"follow_theme"` | `"off"` | Dark pages when a document opens: `off`, `invert` (lightness inverted) or `follow_theme` (inverted under a dark theme). Toggling them in a tab does not change this setting. (`off`: Pages as printed; `invert`: Page lightness inverted (dark background, light text); `follow_theme`: Inverted while the app uses a dark theme) |
| `annotations` | boolean | `true` | Draw annotation appearances (form fields, stamps, comments). |
| `system_fonts` | boolean | `true` | Fonts a PDF does not embed are taken from the installed system fonts (CJK and others); off = the built-in standard fonts only. |
| `cache_mib` | integer | `256` | Memory budget of rendered page images (MiB, 32–4096). |
| `render_timeout_secs` | integer | `20` | A page render or text extraction taking longer than this is abandoned (seconds, 2–300). |
| `max_file_mib` | integer | `512` | Largest PDF the viewer opens (MiB, 16–16384). The whole file is read into memory. Previews, thumbnails and search keep `[preview] max_document_mib`. |
| `external_links` | `"ask"` \| `"open"` \| `"off"` | `"ask"` | Clicking a web link in a document (http, https and mailto only; other links never open): `ask` first, `open` at once, or `off` (ignored). (`ask`: Ask before opening the link; `open`: Open the link at once (default browser or mail program); `off`: Web links do nothing) |
| `remember_position` | boolean | `true` | Remember the page, zoom and rotation of each document for this session. |

## `[viewers]`

| Key | Type | Default | Description |
|---|---|---|---|
| `cad` | boolean | `true` | DXF drawings (and the version facts of DWG files) open in the CAD viewer; off = as text / hex. |
| `mesh` | boolean | `true` | STL, OBJ, glTF / GLB, PLY, 3MF, OFF and FBX models open in the 3D viewer; off = as text / hex. |
| `documents` | boolean | `true` | DOCX, ODT, RTF and Markdown open in the document viewer; off = as text / hex. |
| `spreadsheets` | boolean | `true` | XLSX, XLSM, XLSB, XLS and ODS open in the spreadsheet viewer; off = as hex. |
| `csv_grid` | boolean | `true` | CSV and TSV files open as a table; off = in the text editor. |
| `certificates` | boolean | `true` | Certificates, PEM bundles, certificate requests and SSH public keys open in the certificate viewer; off = as text / hex. |
| `torrents` | boolean | `true` | `.torrent` files open in the torrent viewer; off = as hex. |
| `calendar_contacts` | boolean | `true` | iCalendar (`.ics`) and vCard (`.vcf`) files open as events / contacts; off = as text. |
| `slides` | boolean | `true` | PowerPoint (`.pptx`) and OpenDocument (`.odp`) presentations open as slides; off = the default app. |
| `ebooks` | boolean | `true` | EPUB e-books open in the reader; off = the default app. |
| `mail` | boolean | `true` | Mail messages (`.eml`, Outlook `.msg`) open with their headers, body and attachments; off = as text / hex. |
| `notebooks` | boolean | `true` | Jupyter notebooks (`.ipynb`) open as rendered cells; off = as JSON text. |
| `sqlite` | boolean | `true` | SQLite databases open read-only as tables; off = as hex. |
| `geo` | boolean | `true` | GPX, KML / KMZ and GeoJSON open as a track view with statistics; off = as text. |
| `midi` | boolean | `true` | MIDI files open as a piano roll; off = as hex. |
| `executables` | boolean | `true` | Executables and libraries (PE, ELF, Mach-O) open as a fact card (headers, sections, imports); off = as hex. |
| `max_file_mib` | integer | `256` | Files larger than this are not parsed (MiB, 1–16384). |
| `max_entities` | integer | `2000000` | Most drawing entities, triangles or vertices a model may have (10 000–50 000 000). |
| `max_cells` | integer | `5000000` | Most spreadsheet cells read from one sheet (10 000–100 000 000). |
| `max_depth` | integer | `64` | Deepest nesting a parser follows (blocks in blocks, XML / JSON depth; 8–256). |
| `parse_timeout_secs` | integer | `20` | A parse taking longer than this is abandoned (seconds, 2–300). |
| `external_links` | `"ask"` \| `"open"` \| `"off"` | `"ask"` | Clicking a web link in a document (http, https and mailto only): `ask` first, `open` at once, or `off` (ignored). (`ask`: Ask before opening the link; `open`: Open the link at once (default browser or mail program); `off`: Links do nothing) |

## `[viewers.mesh_view]`

`[viewers.mesh_view]`: the 3D viewer, and 3D models in Quick Look.

| Key | Type | Default | Description |
|---|---|---|---|
| `renderer` | `"auto"` \| `"gpu"` \| `"cpu"` | `"auto"` | `auto` draws on the GPU when the wgpu renderer runs and the model has at most `gpu_max_triangles`, else on the CPU; `gpu` / `cpu` force one (`gpu` still falls back to the CPU without wgpu). (`auto`: The GPU when available and the model fits, else the CPU; `gpu`: The GPU (the CPU without the wgpu renderer); `cpu`: Always the CPU rasterizer) |
| `display` | `"shaded"` \| `"wireframe"` \| `"both"` | `"shaded"` | How a model is drawn when it opens: `shaded`, `wireframe` or `both`. (`shaded`: Lit, filled surfaces; `wireframe`: Edges only; `both`: Shaded with the edges drawn over it) |
| `gpu_max_triangles` | integer | `5000000` | Models with more triangles than this are drawn decimated on the CPU (10 000– 50 000 000). |
| `up_axis` | `"z"` \| `"y"` | `"z"` | Which axis points up for formats that do not say (STL, OBJ, PLY, OFF): `z` (CAD and 3D printing) or `y`. glTF is always Y-up, 3MF always Z-up, and an FBX file names its own up axis. (`z`: +Z points up; `y`: +Y points up) |
| `show_axes` | boolean | `true` | Draw the axis gizmo and the ground grid. |
| `msaa` | integer | `4` | Multisample anti-aliasing of the GPU view (1, 2, 4 or 8 samples). |

## `[viewers.cad_view]`

`[viewers.cad_view]`: the CAD viewer.

| Key | Type | Default | Description |
|---|---|---|---|
| `background` | `"theme"` \| `"dark"` \| `"light"` | `"theme"` | Drawing background: `theme` (the app's surface colour), `dark` (black, as in most CAD programs) or `light` (white paper). (`theme`: The app theme's surface colour; `dark`: Black; `light`: White) |
| `hatch_fill` | boolean | `true` | Fill solid hatches (off = their outlines only). |
| `lineweights` | boolean | `true` | Draw entity line weights (off = every line one pixel wide). |

## `[viewers.grid]`

`[viewers.grid]`: the spreadsheet / CSV viewer.

| Key | Type | Default | Description |
|---|---|---|---|
| `frozen_header` | boolean | `true` | Keep the first row in view while scrolling (when it looks like a header). |
| `max_col_width` | float | `360.0` | Widest a column grows to fit its contents (points, 60–1200). |

## `[viewers.sqlite_view]`

`[viewers.sqlite_view]`: the SQLite database viewer (read-only).

| Key | Type | Default | Description |
|---|---|---|---|
| `max_rows_per_page` | integer | `2000` | Rows read at a time while scrolling a table or view (100–100 000; fewer when the table is wide: `max_cells` caps one page). |
| `show_system_tables` | boolean | `false` | List SQLite's own tables (`sqlite_sequence`, `sqlite_stat1`, …) next to the user's. |

## `[git]`

| Key | Type | Default | Description |
|---|---|---|---|
| `status_column` | boolean | `true` | Show the git status column and badges inside repositories. |
| `refresh_secs` | integer | `15` | Re-read git status this often while the repository is on screen (seconds). A fallback: changes in an open folder or in the repository's git directory refresh it at once. |

## `[sync]`

`[sync]`: scheduled sync profiles, two-way sync state and previous versions.

| Key | Type | Default | Description |
|---|---|---|---|
| `scheduler` | boolean | `true` | Run sync profiles on their schedules while the app is open (no OS service). |
| `reports_kept` | integer | `20` | Run reports (dry runs and real runs) kept per profile. |
| `change_debounce_secs` | integer | `10` | "On change" schedules wait this long after the last change before running. |
| `scheduled_dry_run` | boolean | `false` | Scheduled runs only report what they would change (nothing is copied or deleted). |
| `previous_versions` | boolean | `true` | Previous versions: list Windows Volume Shadow Copies. |
| `shadow_probe_max` | integer | `64` | Previous versions: probe `HarddiskVolumeShadowCopy1..=N` when the kernel device directory can't be listed. |
| `treemap_diff_content` | boolean | `false` | "Compare as treemap" compares file contents byte for byte (slower) instead of dates and sizes. |

## `[updates]`

`[updates]`: the update check against GitHub Releases. Soyuz asks GitHub's public release API for the newest release (one request without identifiers; there is no telemetry) when you ask and, unless `auto_check` is off, once a day. Nothing is ever downloaded or installed without a click. Defaults: the official repository, the daily check on, stable releases only.

| Key | Type | Default | Description |
|---|---|---|---|
| `repo` | string | `"ulaas/soyuz"` | GitHub repository to check, `owner/name` or `https://github.com/owner/name`. Empty disables the update check. |
| `auto_check` | boolean | `true` | Check for a newer release in the background, at most once a day (on by default). A newer release only shows a notification: downloading and installing it needs a click. |
| `include_prereleases` | boolean | `false` | Offer pre-releases (release candidates, betas) too. |

## `[performance]`

`[performance]`: startup and rendering.

| Key | Type | Default | Description |
|---|---|---|---|
| `gpu_backend` | `"auto"` \| `"dx12"` \| `"vulkan"` \| `"gl"` | `"auto"` | Graphics API the GPU renderer uses (`auto` = Direct3D 12 on Windows, the platform default elsewhere). The `WGPU_BACKEND` environment variable and the Windows 11 backdrop (Direct3D 12 only) take precedence. Applies at the next start. (`dx12`: Direct3D 12 (Windows); `gl`: OpenGL / ANGLE through wgpu (compatibility)) |
| `gpu_memory` | `"low"` \| `"performance"` | `"low"` | How much GPU memory the renderer reserves up front. `low` lets the graphics allocator start with small blocks and caps the Direct3D 12 descriptor heap (an idle window commits ~140 MB instead of ~350 MB); `performance` reserves large blocks (fewer allocations while many thumbnails load). Applies at the next start. (`low`: Small allocator blocks, a smaller descriptor heap; `performance`: wgpu's defaults: 128 MB device / 64 MB host blocks) |

## `[remote]`

`[remote]`: remote locations. Saved connections live in `remote_connections.json` next to the config; passwords in the OS credential store.

| Key | Type | Default | Description |
|---|---|---|---|
| `cache_ttl_secs` | integer | `30` | Remote folder listings are reused for this long (Refresh always re-lists). |
| `poll_secs` | integer | `0` | Re-list visible remote folders this often to pick up changes (0 = never). |
| `connect_timeout_secs` | integer | `20` | Give up connecting to a server after this long (seconds). |
| `io_timeout_secs` | integer | `60` | Give up on a server that stops answering mid-operation after this long. |
| `preview_cache_mb` | integer | `512` | Remote files are downloaded for preview / open into a per-user temp cache of at most this size (oldest files are evicted). |
| `preview_max_mb` | integer | `64` | Larger remote files are not downloaded just for a preview. |
| `share_enumeration` | boolean | `true` | Typing `\\server` or `smb://server` lists its shares (Windows `NetShareEnum`; elsewhere srvsvc over SMB). |
| `discover` | boolean | `true` | Connect to server lists SFTP / WebDAV / FTP (and SMB off Windows) servers that announce themselves on the local network (mDNS / DNS-SD), while the dialog is open. |
| `share_minutes` | integer | `30` | Quick share stops by itself after this many minutes (0 = when its window closes). |
| `share_port` | integer | `0` | Quick share listens on this port (0 = any free port; fix it to allow it in a firewall). |

## `[linux]`

`[linux]`: Linux desktop integration. Ignored on Windows and macOS.

| Key | Type | Default | Description |
|---|---|---|---|
| `window_backend` | `"auto"` \| `"wayland"` \| `"x11"` | `"auto"` | Display server the window uses (`auto` = Wayland when available, else X11). `x11` runs through XWayland under a Wayland compositor, which makes drag and drop with X11 apps work. Applies at the next start. (`wayland`: Native Wayland; `x11`: X11 (XWayland under a Wayland compositor)) |
| `own_file_manager1` | boolean | `false` | While Soyuz runs, own `org.freedesktop.FileManager1` on the session bus, so "Show in folder" from browsers and other apps opens Soyuz. |
| `clipboard_fallback_tools` | boolean | `false` | When the built-in clipboard fails, fall back to running `wl-copy` / `xclip`. |

## `[tui]`

`[tui]`: the terminal UI started with `soyuz --tui`.

| Key | Type | Default | Description |
|---|---|---|---|
| `mouse` | boolean | `true` | Use the mouse (click to select, wheel to scroll). Off leaves the terminal's own text selection working. |
| `keyboard_protocol` | `"auto"` \| `"kitty"` \| `"legacy"` | `"auto"` | How keys are read: `auto` uses the kitty keyboard protocol where the terminal supports it (never on Windows), `kitty` always asks for it, `legacy` never does. |
| `color_mode` | `"auto"` \| `"truecolor"` \| `"ansi256"` \| `"ansi16"` \| `"mono"` | `"auto"` | Colors the terminal UI draws with. The numbers `256` and `16` are accepted as `ansi256` / `ansi16`. (`auto`: Detect from the environment (`COLORTERM`, `TERM`, `NO_COLOR`); `truecolor`: 24-bit color; `ansi256`: The 256-color palette; `ansi16`: The 16 basic ANSI colors; `mono`: No color (bold / reverse only)) |
| `icons` | `"nerd"` \| `"unicode"` \| `"ascii"` | `"unicode"` | Icons in front of file names. (`nerd`: Nerd Font glyphs (needs a Nerd Font in the terminal); `unicode`: Plain Unicode symbols that every font has; `ascii`: ASCII characters only) |
| `borders` | `"rounded"` \| `"plain"` \| `"ascii"` \| `"none"` | `"rounded"` | How panels are outlined. (`rounded`: Box-drawing lines with rounded corners; `plain`: Box-drawing lines with square corners; `ascii`: ASCII `+`, `-` and `\|`; `none`: No borders) |
| `sidebar_width` | integer | `28` | Width of the sidebar in terminal columns. Values outside 12–60 are clamped when read. |
| `osc52` | `"auto"` \| `"always"` \| `"never"` | `"auto"` | Copying text with OSC 52 (the terminal puts it on the clipboard of the machine it runs on, which also works over SSH): `auto` sends it next to setting the local clipboard, `always` too, `never` keeps copies on the local clipboard only. (`auto`: OSC 52 over SSH, or when the local clipboard could not take the text; `always`: Always send OSC 52; `never`: Never send OSC 52 (local clipboard only)) |
| `jobs_rows` | integer | `8` | Height of the bottom panel (jobs / activity) in terminal rows. Values outside 3–30 are clamped when read; the panel hides when the terminal is too short. |
| `images` | `"auto"` \| `"kitty"` \| `"sixel"` \| `"iterm2"` \| `"halfblocks"` \| `"off"` | `"auto"` | How images (previews, thumbnails) are drawn: `auto` asks the terminal, `kitty` / `sixel` / `iterm2` force a graphics protocol, `halfblocks` uses coloured text cells, `off` shows none. (`auto`: Ask the terminal which graphics protocol it speaks (half-blocks otherwise); `kitty`: The kitty graphics protocol; `sixel`: Sixel (Windows Terminal 1.22+, foot, WezTerm, mlterm, …); `iterm2`: iTerm2 inline images (iTerm2, WezTerm); `halfblocks`: Coloured half-block characters (works everywhere, low resolution); `off`: No images) |
| `cell_pixels` | string | `[10, 20]` | Size of one terminal cell in pixels, `[width, height]`, for sixel images when the terminal does not report it. Values outside 1–200 are clamped when read. |
| `preview_ratio` | float | `0.38` | Share of the width (or of the height, when stacked) the preview pane takes. Values outside 0.2–0.6 are clamped when read. |
| `shell_mode` | `"pane"` \| `"suspend"` | `"pane"` | What the terminal actions (toggle / focus the terminal, open a terminal here, run in terminal) do: `pane` shows the embedded terminal in the bottom panel, `suspend` leaves the terminal UI and runs your shell in the real terminal until you `exit`. (`pane`: The embedded terminal pane in the bottom panel; `suspend`: Leave the terminal UI and run the shell in the real terminal; `exit` returns) |
| `terminal_rows` | integer | `12` | Height of the embedded terminal pane in terminal rows. Values outside 3–40 are clamped when read; the pane hides when the terminal is too short. |
| `ai_ratio` | float | `0.4` | Share of the width the AI assistant panel takes beside the files. Values outside 0.25–0.6 are clamped when read; below 100 columns the panel takes the whole area. |
| `editor` | string | `""` | Program that "Edit config file" (and other text edits) runs in the terminal, with its arguments, e.g. `nvim` or `code --wait`. Empty: `$VISUAL`, then `$EDITOR`, then the first of nvim, vim, nano, micro, hx, vi (and edit on Windows) found on `PATH`. |
| `screen_reader` | boolean | `false` | Screen-reader mode: no box drawing, one pane at a time, plain-text markers, the terminal's cursor on the focused item and a status line that reads as a sentence, for Narrator, NVDA, Orca and VoiceOver. `soyuz --tui --screen-reader` turns it on for one run without saving it. |

## `[monitor]`

`[monitor]`: the system monitor (`monitor:` tabs, "System monitor" in the palette).

| Key | Type | Default | Description |
|---|---|---|---|
| `interval_ms` | integer | `1000` | Milliseconds between readings while a monitor tab is on screen. |
| `page` | `"overview"` \| `"processes"` \| `"cpu"` \| `"memory"` \| `"disks"` \| `"network"` \| `"gpu"` \| `"sensors"` \| `"connections"` \| `"services"` \| `"startup"` \| `"history"` \| `"snapshots"` | `"overview"` | Page shown when a monitor tab opens. |
| `sort_by` | `"name"` \| `"pid"` \| `"parent"` \| `"user"` \| `"state"` \| `"cpu"` \| `"cpu_time"` \| `"memory"` \| `"private"` \| `"shared"` \| `"virtual"` \| `"peak_memory"` \| `"memory_percent"` \| `"threads"` \| `"handles"` \| `"disk_read"` \| `"disk_write"` \| `"disk_read_total"` \| `"disk_write_total"` \| `"gpu"` \| `"gpu_memory"` \| `"page_faults"` \| `"priority"` \| `"nice"` \| `"session"` \| `"uptime"` \| `"started"` \| `"path"` \| `"command"` \| `"arch"` \| `"elevated"` \| `"cgroup"` \| `"description"` | `"cpu"` | Column the process table sorts by. |
| `sort_descending` | boolean | `true` | Sort largest first. |
| `view` | `"list"` \| `"tree"` \| `"by_name"` \| `"by_user"` | `"list"` | How the process table arranges its rows. (`list`: One flat, sorted list; `tree`: Parents above their children; `by_name`: Grouped by program name, with totals; `by_user`: Grouped by user, with totals) |
| `remember_filter` | boolean | `false` | Keep the process filter between sessions. |
| `filter` | string | `""` | The remembered process filter. Words match any text column; `/expr/` is a regular expression; `user:root`, `cpu>5`, `mem>100M` test one column. |
| `filter_regex` | boolean | `false` | Treat the whole filter as one regular expression. |
| `filter_keeps_parents` | boolean | `true` | Tree view: keep the parents of matching processes on screen, dimmed. |
| `show_kernel` | boolean | `false` | List kernel threads and OS-internal pseudo processes. |
| `show_other_users` | boolean | `true` | List other users' processes. |
| `cpu_scale` | `"machine"` \| `"per_core"` | `"machine"` | The scale of a process's CPU load. (`machine`: 100 % is the whole machine; `per_core`: 100 % is one logical CPU (a busy eight-thread program shows 800 %)) |
| `core_view` | `"graphs"` \| `"heat"` \| `"bars"` | `"graphs"` | How the CPU page draws its logical CPUs. (`graphs`: One small graph per logical CPU; `heat`: A compact heat grid; `bars`: One bar per logical CPU) |
| `graph_seconds` | integer | `120` | Seconds of history the live graphs show. |
| `details_panel` | boolean | `true` | Show the details panel under the process table. |
| `details_height` | float | `260.0` | Height of the details panel in points (the terminal UI divides by 18). |
| `process_icons` | boolean | `true` | Draw program icons in the process table (GUI). |
| `process_gpu` | boolean | `true` | Read per-process GPU use (the most expensive reading; refreshed every few seconds). |
| `split_gpu_columns` | boolean | `true` | With two or more GPUs, show the process table's GPU and GPU memory columns once per adapter. |
| `follow_selected` | boolean | `false` | Scroll to keep the selected process in view while rows reorder. Off: the selection stays on its process and the list stays put. |
| `snapshot_commands` | `"none"` \| `"redacted"` \| `"full"` | `"redacted"` | What of a process's command line goes into snapshots and exports. (`none`: Leave command lines out; `redacted`: Mask the values of flags that look like secrets (`--password x`, `user:pass@host`); `full`: Keep them whole) |
| `heat_cells` | boolean | `true` | Tint table cells by load, like a heat map. |
| `temperature_unit` | `"celsius"` \| `"fahrenheit"` | `"celsius"` | Temperature unit. |
| `confirm_kill` | boolean | `true` | Ask before ending, killing or suspending a process. |
| `delete_kills_at_once` | boolean | `true` | Delete in the process table kills at once, without asking (critical processes still ask). Off: Delete asks the program to close, like Alt+Delete. |
| `show_virtual_networks` | boolean | `false` | List virtual network interfaces (loopback, tunnels, bridges) on the Network page. |
| `collapsed_disks` | array of strings | `[]` | Disks drawn as one summary line on the Disks page (device ids, as the card's badge shows them). |
| `collapsed_networks` | array of strings | `[]` | Network interfaces drawn as one summary line on the Network page (interface names, as the card titles show them). |
| `collapsed_gpus` | array of strings | `[]` | Graphics adapters drawn as one summary line on the GPU page (adapter names, as the card titles show them). |
| `gpu_programs` | integer | `8` | Programs listed per graphics adapter on the GPU page, the busiest first (0 = no list, at most 30). |
| `show_all_sensors` | boolean | `false` | List every sensor the system has on the Sensors page, also raw codes and single points inside the chip that are otherwise summed up (Apple laptops running Linux have hundreds). |
| `collapsed_sensors` | array of strings | `[]` | Sensor groups and batteries drawn as one summary line on the Sensors page (names, as the card titles show them). |
| `background_history` | boolean | `false` | While recording, keep going at `background_interval_secs` with no monitor tab open. |
| `record_history` | boolean | `false` | Record history. Off: nothing is kept beyond the live graphs' recent minutes, and nothing is written. |
| `background_interval_secs` | integer | `10` | Seconds between readings when recording with no monitor tab open. |
| `history_persist` | boolean | `true` | Write history to disk, so it survives a restart. |
| `history_days` | integer | `7` | Days of history kept on disk. |
| `snapshots_kept` | integer | `50` | Snapshots kept before the oldest automatic ones are removed (manual ones are never removed). |
| `alert_cpu_percent` | integer | `0` | Raise a notification when total CPU stays above this percentage (0 = off). |
| `alert_memory_percent` | integer | `0` | Raise a notification when memory stays above this percentage (0 = off). |
| `alert_temperature_c` | integer | `0` | Raise a notification when any temperature sensor stays above this many °C (0 = off). |
| `alert_sustain_secs` | integer | `30` | How long a value must stay above its limit before the alert fires (seconds). |
| `alert_snapshot` | boolean | `true` | Take a snapshot automatically when an alert fires. |

## `[[monitor.columns]]`

A process-table column and its width.

A list of tables; 11 entries by default. The default column shows the first entry.

| Key | Type | Default | Description |
|---|---|---|---|
| `id` | `"name"` \| `"pid"` \| `"parent"` \| `"user"` \| `"state"` \| `"cpu"` \| `"cpu_time"` \| `"memory"` \| `"private"` \| `"shared"` \| `"virtual"` \| `"peak_memory"` \| `"memory_percent"` \| `"threads"` \| `"handles"` \| `"disk_read"` \| `"disk_write"` \| `"disk_read_total"` \| `"disk_write_total"` \| `"gpu"` \| `"gpu_memory"` \| `"page_faults"` \| `"priority"` \| `"nice"` \| `"session"` \| `"uptime"` \| `"started"` \| `"path"` \| `"command"` \| `"arch"` \| `"elevated"` \| `"cgroup"` \| `"description"` | `"name"` |  |
| `width` | float | `0.0` | Width in points in the GUI (the terminal UI divides by 8); 0 = the default. |

## `[[monitor.saved_filters]]`

A `[[monitor.saved_filters]]` entry: a process filter kept under a name, applied from the filter menu of the Processes page.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Name shown in the filter menu (unique, compared without case). |
| `query` | string | — | The filter, in the filter box's query language (`chrome cpu>5`, `user:root`, `/regex/`). |
| `regex` | boolean | — | Treat the whole query as one regular expression. |

## `[keys]`

| Key | Type | Default | Description |
|---|---|---|---|
| `preset` | `"explorer"` \| `"commander"` \| `"finder"` \| `"vim"` | `"explorer"` | Key binding preset (see docs/KEYBOARD.md). (`finder`: macOS Finder-style (Enter renames, Cmd+Up/Down, Cmd+1..4 views); `vim`: Vim / ranger-style letter keys and two-key sequences (`g g`, `y y`, `d d`)) |
| `cmd_is_ctrl` | boolean | `true` | Treat `Cmd` in bindings as `Ctrl` (on Windows and Linux). |
| `bindings` | table: name → array of strings | `{}` | Action string → chord strings; overrides the preset. A value with spaces is a key sequence (`"g g"`, `"Ctrl+K Ctrl+S"`). |
| `marks` | boolean | `false` | Ranger-style marks in the file list: `m<key>` sets a mark on the current folder, `'<key>` jumps to it (always on with the `vim` preset). |

## `[ai]`

AI providers; keys live in the OS credential store

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | boolean | `true` | Turn on the AI assistant and AI actions (nothing is sent anywhere while off). |
| `palette` | boolean | `true` | The command palette's `?` mode: a request in plain words becomes a task whose plans you review and edit before anything runs. |
| `default_profile` | string | `""` | Profile name used when a task names none. |
| `privacy` | `"none"` \| `"metadata_only"` \| `"contents"` | `"metadata_only"` | none \| metadata_only \| contents (file contents never leave the machine by default) (`none`: No file information at all; `metadata_only`: Names, sizes, dates and types only; file contents never leave the machine; `contents`: File contents may be sent (still subject to scopes and size caps)) |
| `request_timeout_secs` | integer | `60` | Seconds to wait for the response headers. |
| `idle_timeout_secs` | integer | `120` | Seconds without any streamed byte before the request is abandoned. |
| `max_retries` | integer | `3` | Retries for 429 / overloaded / 5xx before giving up (honours `retry-after`). |
| `budget_warn_percent` | integer | `80` | Warn when a profile's monthly spend reaches this percentage of its cap. |

## `[[ai.profiles]]`

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Profile name (referenced by `default_profile` and `[ai.tasks]`). |
| `kind` | `"anthropic"` \| `"openai"` \| `"openai_responses"` \| `"ollama"` \| `"lm_studio"` \| `"llama_cpp"` \| `"vllm"` \| `"localai"` \| `"gemini"` \| `"custom"` | — | Provider API. |
| `base_url` | string | — | Empty = the kind's default. |
| `model` | string | — | Model id sent to the provider. |
| `key` | string | — | `credential:<name>` \| `env:<VAR>` \| empty (no key). |
| `tool_mode` | `"auto"` \| `"native"` \| `"json"` | — | How tools are offered: `auto` probes the model, else native tool calling or the JSON fallback. (`auto`: Native tool calling when the capability probe says it works, else the JSON protocol; `json`: Constrained JSON tool protocol in plain text (for models without tool calling)) |
| `monthly_budget_usd` | float | — | Monthly spending cap in USD for this profile; 0 = no cap. |
| `headers` | table: name → string | — | Extra HTTP headers (custom profiles, proxies). Values are not secret. |
| `max_tokens` | integer | — | Most output tokens per model reply. |
| `vision` | boolean | — | The model accepts images (vision): "Suggest names" sends downscaled pictures from folders whose AI access is "contents". |

## `[ai.tasks]`

Only sub-tables (below).

## `[ai.tasks.fast]`

A `(profile, model)` pair for one kind of task; empty fields fall back to the default profile / that profile's model.

| Key | Type | Default | Description |
|---|---|---|---|
| `profile` | string | `""` | Profile name (empty = `default_profile`). |
| `model` | string | `""` | Model id override (empty = the profile's model). |

## `[ai.tasks.strong]`

A `(profile, model)` pair for one kind of task; empty fields fall back to the default profile / that profile's model.

| Key | Type | Default | Description |
|---|---|---|---|
| `profile` | string | `""` | Profile name (empty = `default_profile`). |
| `model` | string | `""` | Model id override (empty = the profile's model). |

## `[ai.scope]`

Which paths AI tools may touch.

| Key | Type | Default | Description |
|---|---|---|---|
| `allowed_roots` | array of strings | `[]` | Empty = the home folder. |
| `blocked` | array of strings | `[]` | Extra blocked glob patterns (matched against the full path, `/` separators). |
| `allow_sensitive` | boolean | `false` | Allow the built-in sensitive paths (`.ssh`, `.env`, keychains, browser profiles, wallets). Off by default. |
| `max_read_kib` | integer | `256` | Size cap for `read_text`, KiB. |

## `[[ai.prices]]`

One price-table row; `model` is a glob (`claude-opus-*`). Prices in USD per million tokens.

A list of tables; 7 entries by default. The default column shows the first entry.

| Key | Type | Default | Description |
|---|---|---|---|
| `model` | string | `"claude-fable-5*"` | Model id glob (`claude-opus-*`). |
| `input_per_mtok` | float | `10.0` | USD per million input tokens. |
| `output_per_mtok` | float | `50.0` | USD per million output tokens. |
| `cache_read_per_mtok` | float | `1.0` | USD per million cached input tokens read. |
| `cache_write_per_mtok` | float | `12.5` | USD per million input tokens written to the prompt cache. |

## `[ai.mcp]`

`[ai.mcp]`: the Soyuz MCP server.

| Key | Type | Default | Description |
|---|---|---|---|
| `server_enabled` | boolean | `true` | The running app listens on a local named pipe so `soyuz --mcp` can attach and show actions in the live window. Off = `soyuz --mcp` always runs headless. |
| `http_enabled` | boolean | `false` | Streamable HTTP transport on 127.0.0.1 (each client needs its own bearer token). |
| `http_port` | integer | `7863` | Port of the HTTP transport on 127.0.0.1. |
| `allowed_origins` | array of strings | `[]` | Extra browser origins allowed to call the HTTP endpoint (`http://localhost:<port>` and `http://127.0.0.1:<port>` are always allowed; requests without `Origin` too). |
| `register_unknown` | boolean | `true` | Register unknown stdio clients as "pending" (read-only until approved). Off = unknown clients are refused. |
| `approval_timeout_secs` | integer | `300` | Seconds an approval card waits for an answer before the call is refused. |
| `approval_ui` | `"panel"` \| `"dialog"` | `"panel"` | Where MCP approval cards appear. (`panel`: In the assistant panel's approvals area (the panel opens when a request arrives); `dialog`: A modal card over the window (same plan card, one request at a time)) |

## `[[ai.mcp_clients]]`

`[[ai.mcp_clients]]`: an MCP client allowed to use Soyuz.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Identity: the `--mcp-client <name>` argument (stdio) or the name reported by the client; HTTP clients are identified by their token. |
| `pending` | boolean | — | Registered automatically on first connect; read-only until approved in Settings. |
| `token` | string | — | Bearer token for the HTTP transport (`credential:<name>`); empty = stdio only. |
| `allowed_roots` | array of strings | — | Folders this client may use (empty = `[ai.scope] allowed_roots`). Always narrowed to the global AI scope. |
| `max_risk` | `"read"` \| `"write"` \| `"destructive"` | — | `read`: Read-only tools (listing, search, metadata, UI navigation); `write`: File changes through the jobs engine (copy, move, rename, create …); `destructive`: Trash, permanent delete, sync with deletions, custom commands. |
| `require_approval` | boolean | — | Write / destructive tools show an approval card in Soyuz first. Off = they run without asking (only within `max_risk`). |

## `[[ai.mcp_servers]]`

`[[ai.mcp_servers]]`: an external MCP server mounted as extra assistant tools.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Name shown in the assistant's tool list. |
| `enabled` | boolean | — | Connect to this server. |
| `command` | string | — | stdio transport: program to start (no shell is involved) and its arguments. |
| `args` | array of strings | — | Arguments for `command`. |
| `env` | table: name → string | — | Extra environment variables for `command` (values are not secret). |
| `url` | string | — | Streamable HTTP transport: endpoint URL (used instead of `command` when set). |
| `token` | string | — | Bearer token for `url` (`credential:<name>` \| `env:<VAR>` \| empty). |
| `risk` | `"read"` \| `"write"` \| `"destructive"` | — | Risk class of this server's tools (they can do anything the server can). (`read`: Read-only tools (listing, search, metadata, UI navigation); `write`: File changes through the jobs engine (copy, move, rename, create …); `destructive`: Trash, permanent delete, sync with deletions, custom commands) |
| `trust_annotations` | boolean | — | Treat tools the server marks `readOnlyHint` as read-only (only for servers you trust). |
| `require_approval` | boolean | — | Tools above read risk need approval in Soyuz before they run. |
| `timeout_secs` | integer | — | Per-request timeout in seconds. |

## `[ai.agent]`

in-app assistant harness (Ctrl+I)

| Key | Type | Default | Description |
|---|---|---|---|
| `max_steps` | integer | `24` | Model turns per task before the harness stops. |
| `token_budget` | integer | `400000` | Tokens (input + output, all turns) per task; 0 = unlimited. |
| `time_limit_secs` | integer | `600` | Wall-clock limit per task, seconds. |
| `max_auto_reads` | integer | `60` | Read tools the agent may run on its own per task. |
| `compact_after_kib` | integer | `96` | Summarise old tool results once the conversation is larger than this (KiB of text). |
| `keep_recent_results` | integer | `6` | Most recent tool results kept verbatim when compacting. |
| `approval` | `"always"` \| `"auto_write"` | `"always"` | always \| auto_write (conflict-free write plans run unasked, never after reading file contents; destructive always asks) (`always`: Every plan waits for the user (default); `auto_write`: Conflict-free plans of the *write* class run without asking, except when the plan was proposed right after the assistant read untrusted file contents. Destructive plans always ask) |
| `max_risk` | `"read"` \| `"write"` \| `"destructive"` | `"destructive"` | read \| write \| destructive: highest tool class offered to the model (`read`: Read and UI tools only; `write`: Plus copy / move / rename / create (always as plans); `destructive`: Plus trash / delete / sync (always need approval)) |
| `confirm_cost_usd` | float | `0.5` | Ask before starting a task whose estimated cost exceeds this (USD; 0 = never ask). |
| `listing_entries` | integer | `80` | Entries of the current folder summarised into the task context. |
| `redact_cloud` | boolean | `true` | Mask e-mail addresses, API keys and tokens in file data sent to cloud providers. |
| `name_excerpt_chars` | integer | `1500` | "Suggest names": characters of each text / document file sent to the model (only where the folder's AI access is "contents"; 0 = names and metadata only). |
| `vision_max_px` | integer | `768` | "Suggest names": longest side of the downscaled image sent to vision models (px; 0 = never send images). |
| `name_max_files` | integer | `40` | "Suggest names": most files looked at per request. |

## `[[ai.folders]]`

One `[[ai.folders]]` rule.

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `path` | string | — | Folder the rule applies to (and everything below it). |
| `access` | `"none"` \| `"metadata"` \| `"contents"` | — | What AI tools may see there. (`none`: The assistant cannot see the folder at all; `metadata`: Names, sizes, dates and types only; `contents`: File contents may be read (and sent to the model)) |

## `[[bookmarks]]`

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Label in menus and the palette. |
| `path` | string | — | Folder the bookmark opens. |
| `hotkey` | string | — | Chord string, empty = none. |
| `icon` | string | — | Icon name (e.g. `"code"`), empty = folder. |

## `[[custom_commands]]`

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Label in the context menu and palette. |
| `command` | string | — | Program to run (no shell is involved unless you start one). |
| `args` | array of strings | — | Placeholders: `%p` focused path, `%n` selected names, `%s` selected paths, `%d` current dir, `%o` other pane's dir, `%%` a literal `%` (legacy: `%P` paths, `%D` dir, `%N` name, `%E` ext, `%F` first selected). An argument that is exactly `%s` / `%n` / `%P` expands to one argument per selected item. |
| `context` | array of `"file"` \| `"dir"` \| `"background"` | — | Where the command appears: on a `file`, a `dir`, or the folder `background`. Empty = everywhere. |
| `hotkey` | string | — | Chord string that runs it (empty = none). |
| `terminal` | boolean | — | Run in the integrated terminal panel instead of as a detached process. |

## `[scripting]`

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | boolean | `true` | Load `scripts/*.rhai` (off = no script actions, columns or previewers). |
| `max_operations` | integer | `5000000` | Rhai operations one script call may run before it is stopped. |
| `timeout_ms` | integer | `3000` | Wall-clock limit of an action / rule script call, in milliseconds. |
| `cell_timeout_ms` | integer | `250` | Wall-clock limit of one column value or previewer call, in milliseconds. |
| `allow_read` | boolean | `true` | Scripts may read files (`read_text`, `list`, `stat`, `search`). Off = they only see the paths they are given. |
| `max_read_kib` | integer | `1024` | Largest `read_text` result, in KiB (longer files are cut). |
| `max_list_entries` | integer | `10000` | Most entries `list` / `search` return. |
| `approve_writes` | boolean | `true` | Show the planned jobs of a script action for approval before they run. Off = they are submitted directly (still visible in the activity panel and undoable). |
| `disabled` | array of strings | `[]` | Script file names (`tidy.rhai`) that are not loaded. |

## `[automation]`

| Key | Type | Default | Description |
|---|---|---|---|
| `enabled` | boolean | `true` | Run the rules while Soyuz is open. |
| `dry_run` | boolean | `false` | Global dry run: rules only log what they would do. |
| `log_entries` | integer | `200` | Run-log entries kept per rule (in memory). |

## `[[automation.rules]]`

A list of tables; empty by default. Defaults below are for a new entry's omitted keys.

| Key | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | Rule name (shown in the run log and job titles). |
| `enabled` | boolean | — | Run this rule. |
| `watch` | string | — | Folder to watch. |
| `recursive` | boolean | — | Include subfolders. |
| `glob` | string | — | Name globs separated by `;` (`"*.pdf;*.epub"`, empty = any name). |
| `regex` | string | — | Optional regular expression on the name (case-insensitive). |
| `kind` | `"files"` \| `"folders"` \| `"any"` | — | Match files, folders or both. |
| `min_size_kib` | integer | — | Lower size bound in KiB (0 = no bound). |
| `max_size_kib` | integer | — | Upper size bound in KiB (0 = no bound). |
| `min_age_minutes` | integer | — | Lower age bound by modification time, in minutes (0 = no bound). |
| `max_age_minutes` | integer | — | Upper age bound in minutes (0 = no bound). |
| `delay_secs` | integer | — | Wait this long after the last change before acting (lets downloads finish). |
| `apply_to_existing` | boolean | — | Also act on matching items already in the folder when the rule starts. |
| `dry_run` | boolean | — | Only log what would happen. |
| `conflict` | `"keep_both"` \| `"skip"` \| `"overwrite"` \| `"ask"` | — | Name conflicts at the target. (`keep_both`: Keep both (the new item gets a numbered name); `overwrite`: Replace the existing item (it goes to the undo history like any overwrite); `ask`: Ask in the activity panel) |
| `actions` | array of strings | — | Steps run on each match, in order. |

## `[cli]`

`[cli]`: the `soyuz cp|mv|rm|…` companion.

| Key | Type | Default | Description |
|---|---|---|---|
| `server_enabled` | boolean | `true` | The window accepts jobs from `soyuz cp\|mv\|rm\|trash\|open\|reveal\|jobs` over a local named pipe (current user only). Off = the CLI always runs its own engine. |

