//! `[viewers]`: the built-in format viewers (CAD drawings, 3D meshes, documents,
//! spreadsheets and CSV, certificates, torrents, calendars and contacts). They open in
//! the editor panel as read-only tabs (F4, or Enter with `[open] viewers_on_enter`); the
//! preview pane shows the same models (`[preview] cad` / `data` / `info`).
//!
//! The caps bound every parser: a file over `max_file_mib`, or with more than
//! `max_entities` drawing entities / triangles, `max_cells` spreadsheet cells or nesting
//! deeper than `max_depth`, stops with a "too large" card instead of eating the memory, and
//! a parse that runs past `parse_timeout_secs` is abandoned.

use serde::{Deserialize, Serialize};

/// `[viewers]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Viewers {
    /// DXF drawings (and the version facts of DWG files) open in the CAD viewer; off = as
    /// text / hex.
    pub cad: bool,
    /// STL, OBJ, glTF / GLB, PLY, 3MF, OFF and FBX models open in the 3D viewer; off = as
    /// text / hex.
    pub mesh: bool,
    /// DOCX, ODT, RTF and Markdown open in the document viewer; off = as text / hex.
    pub documents: bool,
    /// XLSX, XLSM, XLSB, XLS and ODS open in the spreadsheet viewer; off = as hex.
    pub spreadsheets: bool,
    /// CSV and TSV files open as a table; off = in the text editor.
    pub csv_grid: bool,
    /// Certificates, PEM bundles, certificate requests and SSH public keys open in the
    /// certificate viewer; off = as text / hex.
    pub certificates: bool,
    /// `.torrent` files open in the torrent viewer; off = as hex.
    pub torrents: bool,
    /// iCalendar (`.ics`) and vCard (`.vcf`) files open as events / contacts; off = as text.
    pub calendar_contacts: bool,
    /// PowerPoint (`.pptx`) and OpenDocument (`.odp`) presentations open as slides; off =
    /// the default app.
    pub slides: bool,
    /// EPUB e-books open in the reader; off = the default app.
    pub ebooks: bool,
    /// Mail messages (`.eml`, Outlook `.msg`) open with their headers, body and
    /// attachments; off = as text / hex.
    pub mail: bool,
    /// Jupyter notebooks (`.ipynb`) open as rendered cells; off = as JSON text.
    pub notebooks: bool,
    /// SQLite databases open read-only as tables; off = as hex.
    pub sqlite: bool,
    /// GPX, KML / KMZ and GeoJSON open as a track view with statistics; off = as text.
    pub geo: bool,
    /// MIDI files open as a piano roll; off = as hex.
    pub midi: bool,
    /// Executables and libraries (PE, ELF, Mach-O) open as a fact card (headers, sections,
    /// imports); off = as hex.
    pub executables: bool,
    /// Files larger than this are not parsed (MiB, 1–16384).
    pub max_file_mib: u64,
    /// Most drawing entities, triangles or vertices a model may have (10 000–50 000 000).
    pub max_entities: u64,
    /// Most spreadsheet cells read from one sheet (10 000–100 000 000).
    pub max_cells: u64,
    /// Deepest nesting a parser follows (blocks in blocks, XML / JSON depth; 8–256).
    pub max_depth: u32,
    /// A parse taking longer than this is abandoned (seconds, 2–300).
    pub parse_timeout_secs: u64,
    /// Clicking a web link in a document (http, https and mailto only): `ask` first, `open`
    /// at once, or `off` (ignored).
    pub external_links: ViewerLinks,
    /// The 3D viewer.
    pub mesh_view: ViewersMesh,
    /// The CAD viewer.
    pub cad_view: ViewersCad,
    /// The spreadsheet / CSV viewer.
    pub grid: ViewersGrid,
    /// The SQLite database viewer.
    pub sqlite_view: ViewersSqlite,
}

/// `viewers.external_links`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewerLinks {
    /// Ask before opening the link.
    #[default]
    Ask,
    /// Open the link at once (default browser or mail program).
    Open,
    /// Links do nothing.
    Off,
}

/// `[viewers.mesh_view]`: the 3D viewer, and 3D models in Quick Look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewersMesh {
    /// `auto` draws on the GPU when the wgpu renderer runs and the model has at most
    /// `gpu_max_triangles`, else on the CPU; `gpu` / `cpu` force one (`gpu` still falls back
    /// to the CPU without wgpu).
    pub renderer: MeshRenderer,
    /// How a model is drawn when it opens: `shaded`, `wireframe` or `both`.
    pub display: MeshDisplay,
    /// Models with more triangles than this are drawn decimated on the CPU (10 000–
    /// 50 000 000).
    pub gpu_max_triangles: u64,
    /// Which axis points up for formats that do not say (STL, OBJ, PLY, OFF): `z` (CAD and
    /// 3D printing) or `y`. glTF is always Y-up, 3MF always Z-up, and an FBX file names its
    /// own up axis.
    pub up_axis: UpAxis,
    /// Draw the axis gizmo and the ground grid.
    pub show_axes: bool,
    /// Multisample anti-aliasing of the GPU view (1, 2, 4 or 8 samples).
    pub msaa: u32,
}

/// `viewers.mesh_view.renderer`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MeshRenderer {
    /// The GPU when available and the model fits, else the CPU.
    #[default]
    Auto,
    /// The GPU (the CPU without the wgpu renderer).
    Gpu,
    /// Always the CPU rasterizer.
    Cpu,
}

/// `viewers.mesh_view.display`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MeshDisplay {
    /// Lit, filled surfaces.
    #[default]
    Shaded,
    /// Edges only.
    Wireframe,
    /// Shaded with the edges drawn over it.
    Both,
}

/// `viewers.mesh_view.up_axis`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpAxis {
    /// +Z points up.
    #[default]
    Z,
    /// +Y points up.
    Y,
}

/// `[viewers.cad_view]`: the CAD viewer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewersCad {
    /// Drawing background: `theme` (the app's surface colour), `dark` (black, as in most
    /// CAD programs) or `light` (white paper).
    pub background: CadBackground,
    /// Fill solid hatches (off = their outlines only).
    pub hatch_fill: bool,
    /// Draw entity line weights (off = every line one pixel wide).
    pub lineweights: bool,
}

/// `viewers.cad_view.background`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CadBackground {
    /// The app theme's surface colour.
    #[default]
    Theme,
    /// Black.
    Dark,
    /// White.
    Light,
}

/// `[viewers.grid]`: the spreadsheet / CSV viewer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewersGrid {
    /// Keep the first row in view while scrolling (when it looks like a header).
    pub frozen_header: bool,
    /// Widest a column grows to fit its contents (points, 60–1200).
    pub max_col_width: f32,
}

/// `[viewers.sqlite_view]`: the SQLite database viewer (read-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewersSqlite {
    /// Rows read at a time while scrolling a table or view (100–100 000; fewer when the
    /// table is wide: `max_cells` caps one page).
    pub max_rows_per_page: u32,
    /// List SQLite's own tables (`sqlite_sequence`, `sqlite_stat1`, …) next to the user's.
    pub show_system_tables: bool,
}

impl Default for Viewers {
    fn default() -> Self {
        Viewers {
            cad: true,
            mesh: true,
            documents: true,
            spreadsheets: true,
            csv_grid: true,
            certificates: true,
            torrents: true,
            calendar_contacts: true,
            slides: true,
            ebooks: true,
            mail: true,
            notebooks: true,
            sqlite: true,
            geo: true,
            midi: true,
            executables: true,
            max_file_mib: 256,
            max_entities: 2_000_000,
            max_cells: 5_000_000,
            max_depth: 64,
            parse_timeout_secs: 20,
            external_links: ViewerLinks::Ask,
            mesh_view: ViewersMesh::default(),
            cad_view: ViewersCad::default(),
            grid: ViewersGrid::default(),
            sqlite_view: ViewersSqlite::default(),
        }
    }
}

impl Default for ViewersMesh {
    fn default() -> Self {
        ViewersMesh {
            renderer: MeshRenderer::Auto,
            display: MeshDisplay::Shaded,
            gpu_max_triangles: 5_000_000,
            up_axis: UpAxis::Z,
            show_axes: true,
            msaa: 4,
        }
    }
}

impl Default for ViewersCad {
    fn default() -> Self {
        ViewersCad { background: CadBackground::Theme, hatch_fill: true, lineweights: true }
    }
}

impl Default for ViewersGrid {
    fn default() -> Self {
        ViewersGrid { frozen_header: true, max_col_width: 360.0 }
    }
}

impl Default for ViewersSqlite {
    fn default() -> Self {
        ViewersSqlite { max_rows_per_page: 2000, show_system_tables: false }
    }
}

impl ViewersSqlite {
    pub const MAX_ROWS_PER_PAGE_MIN: u32 = 100;
    pub const MAX_ROWS_PER_PAGE_MAX: u32 = 100_000;

    pub fn max_rows_per_page_clamped(&self) -> u32 {
        self.max_rows_per_page.clamp(Self::MAX_ROWS_PER_PAGE_MIN, Self::MAX_ROWS_PER_PAGE_MAX)
    }
}

impl Viewers {
    pub const MAX_FILE_MIB_MIN: u64 = 1;
    pub const MAX_FILE_MIB_MAX: u64 = 16_384;
    pub const MAX_ENTITIES_MIN: u64 = 10_000;
    pub const MAX_ENTITIES_MAX: u64 = 50_000_000;
    pub const MAX_CELLS_MIN: u64 = 10_000;
    pub const MAX_CELLS_MAX: u64 = 100_000_000;
    pub const MAX_DEPTH_MIN: u32 = 8;
    pub const MAX_DEPTH_MAX: u32 = 256;
    pub const PARSE_TIMEOUT_MIN: u64 = 2;
    pub const PARSE_TIMEOUT_MAX: u64 = 300;

    /// `max_file_mib` in bytes, clamped.
    pub fn max_file_bytes(&self) -> u64 {
        self.max_file_mib.clamp(Self::MAX_FILE_MIB_MIN, Self::MAX_FILE_MIB_MAX) << 20
    }

    pub fn max_entities_clamped(&self) -> u64 {
        self.max_entities.clamp(Self::MAX_ENTITIES_MIN, Self::MAX_ENTITIES_MAX)
    }

    pub fn max_cells_clamped(&self) -> u64 {
        self.max_cells.clamp(Self::MAX_CELLS_MIN, Self::MAX_CELLS_MAX)
    }

    pub fn max_depth_clamped(&self) -> u32 {
        self.max_depth.clamp(Self::MAX_DEPTH_MIN, Self::MAX_DEPTH_MAX)
    }

    pub fn parse_timeout_secs_clamped(&self) -> u64 {
        self.parse_timeout_secs.clamp(Self::PARSE_TIMEOUT_MIN, Self::PARSE_TIMEOUT_MAX)
    }
}

impl ViewersMesh {
    pub const GPU_MAX_TRIANGLES_MIN: u64 = 10_000;
    pub const GPU_MAX_TRIANGLES_MAX: u64 = 50_000_000;
    pub const MSAA_MIN: u32 = 1;
    pub const MSAA_MAX: u32 = 8;

    pub fn gpu_max_triangles_clamped(&self) -> u64 {
        self.gpu_max_triangles.clamp(Self::GPU_MAX_TRIANGLES_MIN, Self::GPU_MAX_TRIANGLES_MAX)
    }

    /// `msaa` as a sample count wgpu takes: 1, 2, 4 or 8 (rounded down to a power of two).
    pub fn msaa_samples(&self) -> u32 {
        let m = self.msaa.clamp(Self::MSAA_MIN, Self::MSAA_MAX);
        1 << (31 - m.leading_zeros())
    }
}

impl ViewersGrid {
    pub const MAX_COL_WIDTH_MIN: f32 = 60.0;
    pub const MAX_COL_WIDTH_MAX: f32 = 1200.0;

    pub fn max_col_width_clamped(&self) -> f32 {
        if self.max_col_width.is_finite() {
            self.max_col_width.clamp(Self::MAX_COL_WIDTH_MIN, Self::MAX_COL_WIDTH_MAX)
        } else {
            ViewersGrid::default().max_col_width
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip_and_clamps() {
        let v = Viewers::default();
        assert_eq!((v.max_file_mib, v.max_entities, v.max_cells, v.max_depth), (256, 2_000_000, 5_000_000, 64));
        assert_eq!(v.parse_timeout_secs, 20);
        assert_eq!(v.max_file_bytes(), 256 << 20);
        let s = toml::to_string(&v).unwrap();
        assert_eq!(toml::from_str::<Viewers>(&s).unwrap(), v, "{s}");
        let odd = Viewers { max_file_mib: 0, max_depth: 1, parse_timeout_secs: 9999, ..Viewers::default() };
        assert_eq!(odd.max_file_bytes(), 1 << 20);
        assert_eq!(odd.max_depth_clamped(), Viewers::MAX_DEPTH_MIN);
        assert_eq!(odd.parse_timeout_secs_clamped(), Viewers::PARSE_TIMEOUT_MAX);
        let m = |msaa| ViewersMesh { msaa, ..ViewersMesh::default() }.msaa_samples();
        assert_eq!((m(0), m(1), m(3), m(4), m(6), m(99)), (1, 1, 2, 4, 4, 8));
        let g = ViewersGrid { max_col_width: f32::NAN, ..ViewersGrid::default() };
        assert_eq!(g.max_col_width_clamped(), 360.0);
        let q = ViewersSqlite { max_rows_per_page: 1, ..ViewersSqlite::default() };
        assert_eq!(q.max_rows_per_page_clamped(), ViewersSqlite::MAX_ROWS_PER_PAGE_MIN);
        // An old config without the section loads with the defaults.
        let old: Viewers = toml::from_str("cad = false\n").unwrap();
        assert!(!old.cad && old.mesh);
        assert_eq!(old.mesh_view, ViewersMesh::default());
    }
}
