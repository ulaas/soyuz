# Format viewers — wave 0 contract

Wave 0 laid down the shared skeleton for the wave-1 viewers. Five family agents now work in parallel, and each fills only the files it owns. The plumbing is already in place: routing, the viewer tab, preview, config, Settings, keys, locales, fuzz targets and the GPU slot. A family goes live when its agent sets `pub const READY: bool = true` in its model file. Until then:
- F4 / Enter / preview never route to it automatically.
- Forced opens (`view:<path>` in devscripts, the tab menu's "Open in viewer") show the family's "<format> viewer coming" placeholder.

## Wave-1 formats → family

| Family (`formats::Family`) | Formats (`formats::Format`) | Agent |
|---|---|---|
| `Scene2D` | `Dxf`, `Dwg` (version facts only) | CAD |
| `Mesh` | `Stl`, `Obj`, `Gltf`, `Glb`, `Ply`, `ThreeMf`, `Off`, `Fbx` | Mesh |
| `Grid` | `Xlsx`, `Xlsm`, `Xlsb`, `Xls`, `Ods`, `Csv`, `Tsv` | Grid |
| `RichDoc` | `Docx`, `Odt`, `Markdown`, `Rtf` | RichDoc |
| `Info` | `CertDer`, `Pem`, `Csr`, `SshPublicKey`, `Torrent`, `Ics`, `Vcf` | Info |

Detection is done by `formats::route(name, head)`: magic bytes first, then the extension, with content checks. Wave 0 owns it. If a family needs a routing change, keep it minimal and add a test in `formats/mod.rs`.

## Files each family agent owns

Paths are relative to `crates/`. Replace `<fam>` with the row below.

| Agent | Model + parser (soyuz-appcore) | Tab state (soyuz-appcore) | GUI painter (soyuz-app) | TUI (soyuz-tui) | Locale (both en-US and tr-TR) | Fuzz targets |
|---|---|---|---|---|---|---|
| CAD | `formats/scene2d.rs` (+ `formats/scene2d/*`) | `editors/view/cad.rs` | `ui/editors/view/cad.rs` | `view/editor/view/cad.rs` | `viewer-cad.ftl` | `dxf` |
| Mesh | `formats/mesh.rs` (+ `formats/mesh/*`) | `editors/view/mesh.rs` | `ui/editors/view/mesh.rs`, `mesh_gpu.rs`, `mesh_gpu.wgsl` | `view/editor/view/mesh.rs` | `viewer-mesh.ftl` | `mesh_stl`, `mesh_obj`, `mesh_ply`, `mesh_3mf`, `mesh_fbx`, `gltf` |
| Grid | `formats/grid.rs` (+ `formats/grid/*`) | `editors/view/grid.rs` | `ui/editors/view/grid.rs` | `view/editor/view/grid.rs` | `viewer-grid.ftl` | `xlsx`, `xls_biff`, `csv` |
| RichDoc | `formats/richdoc.rs` (+ `formats/richdoc/*`) | `editors/view/doc.rs` | `ui/editors/view/doc.rs` | `view/editor/view/doc.rs` | `viewer-doc.ftl` | `rtf`, `docx`, `odt` |
| Info | `formats/info.rs` (+ `formats/info/*`) | `editors/view/info.rs` | `ui/editors/view/info.rs` | `view/editor/view/info.rs` | `viewer-info.ftl` | `x509`, `bencode`, `ics_vcf` |

Fuzz targets live in `fuzz/fuzz_targets/<name>.rs`. Each one already calls the family's `load`, so extend it, don't rename it.

The following are shared and owned by wave 0. Family agents edit them only minimally and additively, and say so in their report:
- `formats/mod.rs`
- `editors/view/mod.rs`
- `ui/editors/view/mod.rs`
- `view/editor/view/mod.rs`
- `services/preview_rich.rs`
- `editors/io.rs`
- `formats.ftl`
- `soyuz-core/src/config/viewers.rs`
- the Settings page `ui/settings/viewers.rs`
- `Cargo.toml` files

Rules for the shared files:
- New dependencies go in the workspace `Cargo.toml` and `crates/soyuz-appcore/Cargo.toml`.
- Run `cargo deny check` after adding one.
- `calamine` (with zip / quick-xml deduped), `cfb` 0.16 (the version calamine uses) and `x509-cert` 0.3 (der 0.8) are already there.
- A new config key follows CLAUDE.md: schema, defaults, `docs/config.example.toml`, a Settings row, and a real reader.

## Signatures to fill

### Model and parser (`soyuz_appcore::formats::<fam>`)

Each family has this function:

```rust
pub const READY: bool = false; // set true when the family works end to end
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Model, LoadError>;
```

- `Model` is `Scene2D` / `MeshModel` / `GridModel` / `RichDoc` / `InfoDoc`. Their fields are in each file, and each has `format`, `facts: Vec<(String, String)>` and `warnings`. Extend the types freely; they belong to the family.
- `load` runs on a guarded worker (`formats::load_guarded`: catch_unwind, `[viewers] parse_timeout_secs`, cancel on tab close). It never runs on the UI thread.
- Read input with `input.read_capped(caps.max_file_bytes)`. `input.path()` gives sibling files, such as OBJ `.mtl` and glTF buffers; read only next to the file.
- Call `ctl.check()?` in long loops. It returns `LoadError::Cancelled` once the tab closes.
- Enforce `caps.max_entities`, `caps.max_cells` and `caps.max_depth`. Return `LoadError::Limit { key: "viewers.max_entities" }` and so on, or truncate and add a warning.
- File contents are untrusted:
  - no panics on hostile input
  - no unbounded allocation from header counts
  - zip-slip-safe names
  - strings shown in the UI pass through the frontends' sanitizers
- Errors: use `LoadError::Malformed(String)` for bad data; `Unsupported(format)` is the stub value.
- Grid only: `GridModel.source: Box<dyn GridSource>`. Implement `sheets()` and `cell(sheet, row, col)`. `load_sheet(sheet, caps, ctl)` may parse sheets lazily; the viewer calls it on a worker.
- Mesh only: the preview's existing parsers moved here. `services::preview_model` is a re-export shim (`Model`, `View`, `parse`, `project`, `stl`, `obj`, `kind_for_ext`, `DISPLAY_TRIS`), so the current 3D preview keeps working until `MeshModel` replaces it.

### Tab state (`soyuz_appcore::editors::view::<fam>`)

Each family's view struct (`CadView`, `MeshView`, `DocView`, `GridView`, `InfoView`) already has these methods. Fill them in:

```rust
pub fn new(cfg: &ViewCfg) -> Self;
pub fn set_config(&mut self, cfg: &ViewCfg);                  // every frame; [viewers] live edits
pub fn command(&mut self, a: &Action, model: Option<&Model>) -> Outcome; // Ignored / Done / Copy(text)
pub fn close_bars(&mut self) -> bool;                         // Esc: true if something closed
pub fn devscript(&mut self, cmd: &str, val: &str) -> bool;    // `editor:view=<cmd>[:<val>]`
pub field_focus: bool;                                        // a text field has the keyboard
```

- The commands are `Action::Viewer*`, in `KeyContext::Viewer` (default chords below).
- `Outcome::Copy(s)` puts `s` on the clipboard through the core.
- Mesh: `MeshView::wants_gpu(triangles)` applies `[viewers.mesh_view] renderer` and `gpu_max_triangles`.

### GUI painter (`soyuz_app::ui::editors::view::<fam>`)

```rust
pub fn show(view: &mut FamView, model: &Model, ui: &mut Ui, rect: Rect, env: &mut ViewEnv<'_>, out: &mut ViewOutput);
pub fn preview(ui: &mut Ui, rect: Rect, model: &Model, id: Id, p: &Palette, interactive: bool); // the preview panel, same painter
pub fn coming(ui: &Ui, rect: Rect, format: Format, p: &Palette);  // keep: shown while READY is false
```

- `ViewEnv` holds `{ p, focus, id, name, keymap }`.
- `ViewOutput` holds `{ open_text, open_hex, open_link: Option<String> }`. Links go out through `editors::open_viewer_link`, which respects `[viewers] external_links`.
- Use the design tokens (`theme::Palette`, `theme::font`), not stock egui looks.
- Mesh GPU:
  - `mesh_gpu::init` already registers `mesh_gpu::Resources` in `callback_resources`, next to `video_gpu`.
  - Fill in `ViewTargets` (one colour + depth target per view, MSAA from `[viewers.mesh_view] msaa`, clamped to `GpuInfo::max_samples`), `MeshCallback::{prepare, paint}` and `mesh_gpu.wgsl`.
  - `mesh_gpu::available()` is false on a non-wgpu renderer. Fall back to the CPU painter (`formats::mesh::project`).

### TUI (`soyuz_tui::view::editor::view::<fam>`)

```rust
pub fn lines(m: &Model) -> Vec<String>;   // the tab body and the preview body (text only)
pub fn coming(f: Format) -> Vec<String>;  // keep
```

## Config

Wave 0 added the config keys below. Each has a row on the Settings page "Viewers" and is read by the core.
- `[viewers]`:
  - `cad`, `mesh`, `documents`, `spreadsheets`, `csv_grid`, `certificates`, `torrents`, `calendar_contacts` (per-format toggles for the viewer tab)
  - `max_file_mib`, `max_entities`, `max_cells`, `max_depth`, `parse_timeout_secs` (→ `formats::Caps`)
  - `external_links` (ask / open / off)
- `[viewers.mesh_view]`: `renderer` (auto / gpu / cpu), `display` (shaded / wireframe / both), `gpu_max_triangles`, `up_axis` (z / y), `show_axes`, `msaa`.
- `[viewers.cad_view]`: `background` (theme / dark / light), `hatch_fill`, `lineweights`.
- `[viewers.grid]`: `frozen_header`, `max_col_width`.
- `[preview]`: `cad`, `data`, `info`. These sit alongside the existing `models` and `office`, which gate the 3D and document previews.
- `[open] viewers_on_enter`: Enter / double-click open viewer formats in Soyuz. F4 always does.

The sub-tables are named `mesh_view` / `cad_view` because TOML can't hold both the toggle `cad = true` and a `[viewers.cad]` table.

## Keys (`KeyContext::Viewer`, every preset)

| Action | Default |
|---|---|
| `ViewerZoomIn` / `ViewerZoomOut` | `+` / `-` |
| `ViewerFit` / `ViewerResetView` | `F` / `0` |
| `ViewerToggleSidebar` | `S` |
| `ViewerToggleWireframe` | `W` |
| `ViewerNextSheet` / `ViewerPrevSheet` | `]` / `[` |
| `ViewerToggleSource` | `U` |
| `ViewerCopy` | `Ctrl+C` |

Unmodified keys type into a field while `field_focus` is set.

# Wave 2 (2026-12-06)

The orchestrator's groundwork commit already contains the following, so agents don't re-add any of it:
- the `Format` variants `Pptx`, `Odp`, `Epub`, `Eml`, `Msg`, `Ipynb`, `Sqlite`, `Gpx`, `Kml`, `Kmz`, `GeoJson`, `Midi` and `Executable`, each with its family, id, label (`format-*` in `formats.ftl`), icon and `is_textual`
- the `[viewers]` switches `slides`, `ebooks`, `mail`, `notebooks`, `sqlite`, `geo`, `midi` and `executables`, with Settings rows, `Caps` fields and `Caps::allows`
- the dependencies `rusqlite` (in appcore), `mail-parser` and `goblin`
- stub fuzz targets `pptx_odp`, `epub`, `mail`, `ipynb`, `geo`, `midi` and `exe`

`route()` doesn't return the new formats yet. Each agent adds its own routing lines in `formats/mod.rs`, plus a test for them, and its own dispatch arm in the family's `load`. Both edits are one-liners.

| Agent | Formats | Owns (new files) | May also edit |
|---|---|---|---|
| S | Pptx, Odp, Epub | `formats/richdoc/{slides,epub}.rs`, `viewer-doc.ftl` additions | the RichDoc painter / view / TUI (`doc.rs` ×3): it is their owner in wave 2, for slide and chapter navigation |
| E | Eml, Msg, Ipynb | `formats/richdoc/{mail,ipynb}.rs` | doc painters: minimal and additive only (new `Block` variants plus their arms) |
| Q | Sqlite | `formats/grid/sqlite.rs`, `[viewers.sqlite]` | the grid painter / view / TUI |
| P | Gpx, Kml, Kmz, GeoJson | `formats/scene2d/geo.rs` | the CAD painter / view / TUI (track stats panel, elevation profile) |
| X | Executable, Midi | `formats/info/exe.rs`, `formats/scene2d/midi.rs` | info painters (`info.rs` ×3); CAD painters minimal and additive only |
| T | (wave 3) thumbnails for STL / OBJ / 3MF / PLY / glTF and DXF | the thumbnail service | — |
