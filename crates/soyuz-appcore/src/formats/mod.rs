//! The built-in format viewers' shared contract (plan: `docs/VIEWERS-CONTRACT.md`).
//!
//! * [`Format`]: every format a viewer reads, grouped into five render [`Family`]s
//!   (2D scenes, meshes, rich documents, grids, info cards). Each family has one model
//!   module here ([`scene2d`], [`mesh`], [`richdoc`], [`grid`], [`info`]), one GUI painter
//!   (`soyuz-app` `ui::editors::view`) and one terminal renderer (`soyuz-tui`
//!   `view::editor::view`), shared by the viewer tab (`editors::view`) and the preview pane
//!   (`services::preview_rich`, `RichKind::View`).
//! * [`route`] picks the format from the name and the first bytes (magic first: CSV, ICS and
//!   PEM files look like text and must win over the text sniff, so the callers route
//!   before it).
//! * [`Caps`] (from `[viewers]`) bound every parser; [`load`] dispatches to the family's
//!   `load`, and [`load_guarded`] runs it on a guarded thread ([`crate::services::guard`])
//!   with `[viewers] parse_timeout_secs`. File contents are untrusted: parsers check every
//!   length, depth and count against the caps and never panic on purpose (a panic is caught
//!   and shown as an error card anyway).
//! * A family that is not finished yet keeps its `READY` const `false`: its formats are
//!   then not routed automatically ([`Family::ready`]), so the old previews (Office, 3D)
//!   and the text / hex editors keep handling them. `Want::View` (devscript `view:<path>`)
//!   forces the viewer for development.

pub mod grid;
pub mod info;
pub mod mesh;
pub mod richdoc;
pub mod scene2d;

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use soyuz_core::config::Viewers;

use crate::icon::IconId;
use crate::services::guard::{self, GuardError};
use crate::services::preview::Kind as PreviewKind;

/// A format one of the viewers reads (wave 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    // Meshes.
    Stl,
    Obj,
    Gltf,
    Glb,
    Ply,
    ThreeMf,
    Off,
    /// Autodesk FBX, binary or ASCII.
    Fbx,
    // CAD.
    Dxf,
    /// Only the version facts (no drawing).
    Dwg,
    // Grids.
    Xlsx,
    Xlsm,
    Xlsb,
    Xls,
    Ods,
    Csv,
    Tsv,
    // Rich documents.
    Docx,
    Odt,
    Markdown,
    Rtf,
    // Info cards.
    /// A DER-encoded X.509 certificate (`.cer` / `.crt` / `.der`).
    CertDer,
    /// PEM text: certificates (bundles), keys, requests.
    Pem,
    /// A certificate signing request (PEM or DER).
    Csr,
    /// An OpenSSH public key (`.pub`, `authorized_keys` style lines).
    SshPublicKey,
    Torrent,
    /// iCalendar.
    Ics,
    /// vCard.
    Vcf,
    // Wave 2. Rich documents: slides, e-books, mail, notebooks.
    /// PowerPoint (`.pptx`): slides as sections.
    Pptx,
    /// OpenDocument presentation.
    Odp,
    /// EPUB e-book (reader).
    Epub,
    /// An RFC 5322 mail message (`.eml`): headers, body, attachments.
    Eml,
    /// An Outlook message (`.msg`, OLE compound file).
    Msg,
    /// A Jupyter notebook (`.ipynb`).
    Ipynb,
    // Wave 2. Grids.
    /// A SQLite database (read-only, immutable).
    Sqlite,
    // Wave 2. 2D scenes.
    /// GPS exchange format tracks / routes / waypoints.
    Gpx,
    /// Keyhole Markup Language (`.kml`; `.kmz` is zipped KML).
    Kml,
    Kmz,
    /// GeoJSON features.
    GeoJson,
    /// A Standard MIDI File, drawn as a piano roll.
    Midi,
    // Wave 2. Info cards.
    /// A PE / ELF / Mach-O executable or library.
    Executable,
}

/// The five render families.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    /// 2D vector scenes: CAD drawings, GPS tracks and maps, MIDI piano rolls.
    Scene2D,
    /// Triangle meshes.
    Mesh,
    /// Flowing documents: paragraphs, lists, tables, images, links (also slides, e-books,
    /// mail, notebooks).
    RichDoc,
    /// Tables: spreadsheets, delimited text, SQLite ([`grid::GridSource`]).
    Grid,
    /// Fact cards: certificates, keys, torrents, calendars, contacts, executables.
    Info,
}

impl Family {
    pub const ALL: [Family; 5] = [Family::Scene2D, Family::Mesh, Family::RichDoc, Family::Grid, Family::Info];

    /// The family's model and painters are finished: its formats are routed to the viewer
    /// and the preview automatically. Each family module owns its `READY` const.
    pub fn ready(self) -> bool {
        match self {
            Family::Scene2D => scene2d::READY,
            Family::Mesh => mesh::READY,
            Family::RichDoc => richdoc::READY,
            Family::Grid => grid::READY,
            Family::Info => info::READY,
        }
    }

    /// Stable id (`scene2d`, `mesh`, `richdoc`, `grid`, `info`): devscript and logs.
    pub fn id(self) -> &'static str {
        match self {
            Family::Scene2D => "scene2d",
            Family::Mesh => "mesh",
            Family::RichDoc => "richdoc",
            Family::Grid => "grid",
            Family::Info => "info",
        }
    }
}

impl Format {
    pub const ALL: [Format; 41] = [
        Format::Stl,
        Format::Obj,
        Format::Gltf,
        Format::Glb,
        Format::Ply,
        Format::ThreeMf,
        Format::Off,
        Format::Fbx,
        Format::Dxf,
        Format::Dwg,
        Format::Xlsx,
        Format::Xlsm,
        Format::Xlsb,
        Format::Xls,
        Format::Ods,
        Format::Csv,
        Format::Tsv,
        Format::Docx,
        Format::Odt,
        Format::Markdown,
        Format::Rtf,
        Format::CertDer,
        Format::Pem,
        Format::Csr,
        Format::SshPublicKey,
        Format::Torrent,
        Format::Ics,
        Format::Vcf,
        Format::Pptx,
        Format::Odp,
        Format::Epub,
        Format::Eml,
        Format::Msg,
        Format::Ipynb,
        Format::Sqlite,
        Format::Gpx,
        Format::Kml,
        Format::Kmz,
        Format::GeoJson,
        Format::Midi,
        Format::Executable,
    ];

    pub fn family(self) -> Family {
        use Format as F;
        match self {
            F::Stl | F::Obj | F::Gltf | F::Glb | F::Ply | F::ThreeMf | F::Off | F::Fbx => Family::Mesh,
            F::Dxf | F::Dwg | F::Gpx | F::Kml | F::Kmz | F::GeoJson | F::Midi => Family::Scene2D,
            F::Xlsx | F::Xlsm | F::Xlsb | F::Xls | F::Ods | F::Csv | F::Tsv | F::Sqlite => Family::Grid,
            F::Docx | F::Odt | F::Markdown | F::Rtf | F::Pptx | F::Odp | F::Epub | F::Eml | F::Msg | F::Ipynb => {
                Family::RichDoc
            }
            F::CertDer | F::Pem | F::Csr | F::SshPublicKey | F::Torrent | F::Ics | F::Vcf | F::Executable => {
                Family::Info
            }
        }
    }

    /// Stable snake_case id (`stl`, `three_mf`, `ssh_public_key`): devscript, fuzz targets
    /// and the Fluent keys `format-<id with dashes>`.
    pub fn id(self) -> &'static str {
        use Format as F;
        match self {
            F::Stl => "stl",
            F::Obj => "obj",
            F::Gltf => "gltf",
            F::Glb => "glb",
            F::Ply => "ply",
            F::ThreeMf => "three_mf",
            F::Off => "off",
            F::Fbx => "fbx",
            F::Dxf => "dxf",
            F::Dwg => "dwg",
            F::Xlsx => "xlsx",
            F::Xlsm => "xlsm",
            F::Xlsb => "xlsb",
            F::Xls => "xls",
            F::Ods => "ods",
            F::Csv => "csv",
            F::Tsv => "tsv",
            F::Docx => "docx",
            F::Odt => "odt",
            F::Markdown => "markdown",
            F::Rtf => "rtf",
            F::CertDer => "cert_der",
            F::Pem => "pem",
            F::Csr => "csr",
            F::SshPublicKey => "ssh_public_key",
            F::Torrent => "torrent",
            F::Ics => "ics",
            F::Vcf => "vcf",
            F::Pptx => "pptx",
            F::Odp => "odp",
            F::Epub => "epub",
            F::Eml => "eml",
            F::Msg => "msg",
            F::Ipynb => "ipynb",
            F::Sqlite => "sqlite",
            F::Gpx => "gpx",
            F::Kml => "kml",
            F::Kmz => "kmz",
            F::GeoJson => "geo_json",
            F::Midi => "midi",
            F::Executable => "executable",
        }
    }

    /// The format by [`Format::id`].
    pub fn from_id(id: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.id() == id)
    }

    /// Display name ("STL", "Certificate", "Calendar").
    pub fn label(self) -> &'static str {
        // i18n-dynamic: format-
        crate::i18n::t_dyn(&format!("format-{}", self.id().replace('_', "-")))
    }

    /// The file is text a person may want to edit: the viewer offers "Edit as text".
    pub fn is_textual(self) -> bool {
        use Format as F;
        matches!(
            self,
            F::Obj
                | F::Off
                | F::Dxf
                | F::Csv
                | F::Tsv
                | F::Markdown
                | F::Rtf
                | F::Pem
                | F::SshPublicKey
                | F::Ics
                | F::Vcf
                | F::Eml
                | F::Ipynb
                | F::Gpx
                | F::Kml
                | F::GeoJson
        )
    }

    /// The preview pane's category.
    pub fn preview_kind(self) -> PreviewKind {
        use Format as F;
        match self.family() {
            Family::Scene2D => PreviewKind::Drawing,
            Family::Mesh => PreviewKind::Model,
            Family::RichDoc => PreviewKind::Document,
            Family::Grid if matches!(self, F::Csv | F::Tsv) => PreviewKind::Data,
            Family::Grid => PreviewKind::Spreadsheet,
            Family::Info => PreviewKind::Info,
        }
    }

    /// Icon of the viewer tab / preview card.
    pub fn icon(self) -> IconId {
        use Format as F;
        match self.family() {
            Family::Scene2D => match self {
                F::Gpx | F::Kml | F::Kmz | F::GeoJson => IconId::MapTrifold,
                F::Midi => IconId::MusicNotes,
                _ => IconId::CompassTool,
            },
            Family::Mesh => IconId::Cube,
            Family::RichDoc => match self {
                F::Pptx | F::Odp => IconId::FilePpt,
                F::Epub => IconId::BookOpen,
                F::Eml | F::Msg => IconId::Envelope,
                F::Ipynb => IconId::Notebook,
                _ => IconId::FileDoc,
            },
            Family::Grid if matches!(self, F::Csv | F::Tsv) => IconId::Table,
            Family::Grid if self == F::Sqlite => IconId::Database,
            Family::Grid => IconId::FileXls,
            Family::Info => match self {
                F::Executable => IconId::Binary,
                F::Torrent => IconId::DownloadSimple,
                F::Ics => IconId::Calendar,
                F::Vcf => IconId::AddressBook,
                _ => IconId::SealCheck,
            },
        }
    }
}

/// Lower-case extension of `name` (`"tar.gz"` → `"gz"`), empty without one.
fn ext_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// `head` starts with `m`, ignoring a UTF-8 byte-order mark and leading blank lines.
fn text_starts(head: &[u8], m: &[u8]) -> bool {
    let h = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let at = h.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(h.len());
    h[at..].len() >= m.len() && h[at..at + m.len()].eq_ignore_ascii_case(m)
}

/// `head` starts like a mail message: a header field (`Name: value`) or an mbox
/// `From ` line.
fn looks_like_mail(head: &[u8]) -> bool {
    let h = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let at = h.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(h.len());
    let h = &h[at..];
    if h.starts_with(b"From ") {
        return true;
    }
    let name = h.iter().take_while(|b| b.is_ascii_graphic() && **b != b':').count();
    name > 0 && h.get(name) == Some(&b':')
}

/// The PEM labels routed to the certificate viewer by content alone (any extension).
const PEM_MAGIC: &[&[u8]] = &[
    b"-----BEGIN CERTIFICATE-----",
    b"-----BEGIN TRUSTED CERTIFICATE-----",
    b"-----BEGIN X509 CRL-----",
    b"-----BEGIN PUBLIC KEY-----",
];
const CSR_MAGIC: &[&[u8]] = &[b"-----BEGIN CERTIFICATE REQUEST-----", b"-----BEGIN NEW CERTIFICATE REQUEST-----"];
/// The SQLite 3 database header.
pub const SQLITE_MAGIC: &[u8] = b"SQLite format 3\0";
/// OpenSSH public key line prefixes.
const SSH_MAGIC: &[&[u8]] = &[b"ssh-", b"ecdsa-sha2-", b"sk-ssh-", b"sk-ecdsa-"];

/// Pick the viewer format of a file from its `name` and first bytes (`head`, up to 8 KiB;
/// empty when only the name is known: then the ambiguous extensions that need their
/// content, such as `.pub`, are left out). Magic bytes and unambiguous text signatures
/// come first, then the extension. `None`: no viewer reads it.
pub fn route(name: &str, head: &[u8]) -> Option<Format> {
    use Format as F;
    let ext = ext_of(name);
    let e = ext.as_str();
    let known = !head.is_empty();
    // Magic first: these win over the extension and over the text sniff.
    if head.starts_with(b"glTF") {
        return Some(F::Glb);
    }
    if head.starts_with(SQLITE_MAGIC) {
        return Some(F::Sqlite);
    }
    if head.starts_with(b"AutoCAD Binary DXF") {
        return Some(F::Dxf);
    }
    if head.len() >= 6 && head.starts_with(b"AC10") && head[4..6].iter().all(u8::is_ascii_digit) {
        return Some(F::Dwg);
    }
    if head.starts_with(mesh::fbx::MAGIC) {
        return Some(F::Fbx);
    }
    if head.starts_with(b"ply\n") || head.starts_with(b"ply\r\n") {
        return Some(F::Ply);
    }
    if text_starts(head, b"{\\rtf") {
        return Some(F::Rtf);
    }
    if text_starts(head, b"BEGIN:VCALENDAR") {
        return Some(F::Ics);
    }
    if text_starts(head, b"BEGIN:VCARD") {
        return Some(F::Vcf);
    }
    if CSR_MAGIC.iter().any(|m| text_starts(head, m)) {
        return Some(F::Csr);
    }
    if PEM_MAGIC.iter().any(|m| text_starts(head, m)) {
        return Some(F::Pem);
    }
    // Executables and MIDI files by their content only: by name alone (Enter) they keep
    // launching / playing with the default application.
    if scene2d::midi::sniff(head) {
        return Some(F::Midi);
    }
    if info::exe::sniff(head).is_some() && info::exe::routed_name(name, e) {
        return Some(F::Executable);
    }
    let is_cfb = head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    let is_zip = head.starts_with(b"PK\x03\x04");
    // EPUB: a zip whose first entry is the stored `mimetype` (OCF), whatever the name.
    if is_zip && head.len() >= 58 && &head[30..38] == b"mimetype" && head[38..].starts_with(b"application/epub+zip") {
        return Some(F::Epub);
    }
    let texty = !known || crate::services::preview_text::looks_like_text(head);
    Some(match e {
        "stl" => F::Stl,
        // `.obj` is also a compiler object file: text only.
        "obj" if texty => F::Obj,
        "gltf" => F::Gltf,
        "glb" => F::Glb,
        "ply" => F::Ply,
        "3mf" if !known || is_zip => F::ThreeMf,
        "off" if !known || text_starts(head, b"OFF") || text_starts(head, b"COFF") || text_starts(head, b"NOFF") => {
            F::Off
        }
        "fbx" => F::Fbx,
        "dxf" => F::Dxf,
        "dwg" => F::Dwg,
        "xlsx" if !known || is_zip => F::Xlsx,
        "xlsm" if !known || is_zip => F::Xlsm,
        "xlsb" if !known || is_zip => F::Xlsb,
        "xls" if !known || is_cfb => F::Xls,
        "ods" if !known || is_zip => F::Ods,
        "csv" | "psv" if texty => F::Csv,
        "tsv" | "tab" if texty => F::Tsv,
        "docx" if !known || is_zip => F::Docx,
        "odt" if !known || is_zip => F::Odt,
        "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" if !known || is_zip => F::Pptx,
        "odp" | "otp" if !known || is_zip => F::Odp,
        "epub" if !known || is_zip => F::Epub,
        "md" | "markdown" | "mdown" | "mkd" if texty => F::Markdown,
        "rtf" => F::Rtf,
        "eml" if !known || (texty && looks_like_mail(head)) => F::Eml,
        "msg" if !known || is_cfb => F::Msg,
        "ipynb" if !known || (texty && text_starts(head, b"{")) => F::Ipynb,
        "pem" => F::Pem,
        "cer" | "crt" | "der" if known && text_starts(head, b"-----BEGIN") => F::Pem,
        "cer" | "crt" | "der" => F::CertDer,
        "csr" => F::Csr,
        "pub" if known && SSH_MAGIC.iter().any(|m| text_starts(head, m)) => F::SshPublicKey,
        "torrent" => F::Torrent,
        // Name only (Enter): the unambiguous SQLite extensions; `.db` (also Thumbs.db and
        // many other formats) only by its magic, which returned above.
        "sqlite" | "sqlite3" | "db3" if !known => F::Sqlite,
        "ics" | "ical" | "ifb" if texty => F::Ics,
        "vcf" | "vcard" if texty => F::Vcf,
        "gpx" if texty => F::Gpx,
        "kml" if texty => F::Kml,
        "kmz" if !known || is_zip => F::Kmz,
        "geojson" if texty => F::GeoJson,
        "json" if known && geojson_head(head) => F::GeoJson,
        _ => {
            if let Some(f) = geo_xml_root(head) {
                return Some(f);
            }
            if head.starts_with(b"d8:announce")
                || head.starts_with(b"d13:announce-list")
                || head.starts_with(b"d4:info")
            {
                return Some(F::Torrent);
            }
            return None;
        }
    })
}

/// The root element of an XML `head` is `<gpx>` or `<kml>` (after the declaration,
/// comments and processing instructions).
fn geo_xml_root(head: &[u8]) -> Option<Format> {
    let h = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let mut i = 0;
    loop {
        while i < h.len() && h[i].is_ascii_whitespace() {
            i += 1;
        }
        let rest = &h[i..];
        if rest.starts_with(b"<?") {
            i += rest.windows(2).position(|w| w == b"?>")? + 2;
        } else if rest.starts_with(b"<!--") {
            i += rest.windows(3).position(|w| w == b"-->")? + 3;
        } else if rest.starts_with(b"<!") {
            i += rest.iter().position(|&b| b == b'>')? + 1;
        } else {
            let tag = rest.strip_prefix(b"<")?;
            let end = tag.iter().position(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/').unwrap_or(tag.len());
            let name = &tag[..end];
            let local = name.rsplit(|&b| b == b':').next().unwrap_or(name);
            return match local {
                l if l.eq_ignore_ascii_case(b"gpx") => Some(Format::Gpx),
                l if l.eq_ignore_ascii_case(b"kml") => Some(Format::Kml),
                _ => None,
            };
        }
    }
}

/// A `.json` head is GeoJSON: an object whose `"type"` (within the first 4 KiB) is
/// `FeatureCollection` or `Feature`.
fn geojson_head(head: &[u8]) -> bool {
    let h = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    if h.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return false;
    }
    let h = &h[..h.len().min(4096)];
    let mut at = 0;
    while let Some(p) = h[at..].windows(6).position(|w| w == b"\"type\"") {
        let mut i = at + p + 6;
        while i < h.len() && h[i].is_ascii_whitespace() {
            i += 1;
        }
        if h.get(i) == Some(&b':') {
            i += 1;
            while i < h.len() && h[i].is_ascii_whitespace() {
                i += 1;
            }
            let v = &h[i..];
            if v.starts_with(b"\"FeatureCollection\"") || v.starts_with(b"\"Feature\"") {
                return true;
            }
        }
        at += p + 6;
    }
    false
}

/// Parser caps and the per-format switches, from `[viewers]`.
#[derive(Clone, Debug, PartialEq)]
pub struct Caps {
    /// Files larger than this are not parsed.
    pub max_file_bytes: u64,
    /// Most drawing entities / triangles / vertices.
    pub max_entities: u64,
    /// Most cells read from one sheet.
    pub max_cells: u64,
    /// Deepest nesting followed.
    pub max_depth: u32,
    /// Budget of one [`load_guarded`].
    pub parse_timeout: Duration,
    /// `[viewers]` per-format switches (the viewer tab).
    pub cad: bool,
    pub mesh: bool,
    pub documents: bool,
    pub spreadsheets: bool,
    pub csv_grid: bool,
    pub certificates: bool,
    pub torrents: bool,
    pub calendar_contacts: bool,
    pub slides: bool,
    pub ebooks: bool,
    pub mail: bool,
    pub notebooks: bool,
    pub sqlite: bool,
    pub geo: bool,
    pub midi: bool,
    pub executables: bool,
    /// `[viewers.sqlite_view] max_rows_per_page`: rows one SQLite page reads.
    pub sqlite_page_rows: u32,
    /// `[viewers.sqlite_view] show_system_tables`.
    pub sqlite_system_tables: bool,
}

impl Caps {
    pub fn from_config(v: &Viewers) -> Caps {
        Caps {
            max_file_bytes: v.max_file_bytes(),
            max_entities: v.max_entities_clamped(),
            max_cells: v.max_cells_clamped(),
            max_depth: v.max_depth_clamped(),
            parse_timeout: Duration::from_secs(v.parse_timeout_secs_clamped()),
            cad: v.cad,
            mesh: v.mesh,
            documents: v.documents,
            spreadsheets: v.spreadsheets,
            csv_grid: v.csv_grid,
            certificates: v.certificates,
            torrents: v.torrents,
            calendar_contacts: v.calendar_contacts,
            slides: v.slides,
            ebooks: v.ebooks,
            mail: v.mail,
            notebooks: v.notebooks,
            sqlite: v.sqlite,
            geo: v.geo,
            midi: v.midi,
            executables: v.executables,
            sqlite_page_rows: v.sqlite_view.max_rows_per_page_clamped(),
            sqlite_system_tables: v.sqlite_view.show_system_tables,
        }
    }

    /// The `[viewers]` switch of `f` is on (the viewer tab opens it).
    pub fn allows(&self, f: Format) -> bool {
        use Format as F;
        match f {
            F::Dxf | F::Dwg => self.cad,
            F::Stl | F::Obj | F::Gltf | F::Glb | F::Ply | F::ThreeMf | F::Off | F::Fbx => self.mesh,
            F::Docx | F::Odt | F::Markdown | F::Rtf => self.documents,
            F::Xlsx | F::Xlsm | F::Xlsb | F::Xls | F::Ods => self.spreadsheets,
            F::Csv | F::Tsv => self.csv_grid,
            F::CertDer | F::Pem | F::Csr | F::SshPublicKey => self.certificates,
            F::Torrent => self.torrents,
            F::Ics | F::Vcf => self.calendar_contacts,
            F::Pptx | F::Odp => self.slides,
            F::Epub => self.ebooks,
            F::Eml | F::Msg => self.mail,
            F::Ipynb => self.notebooks,
            F::Sqlite => self.sqlite,
            F::Gpx | F::Kml | F::Kmz | F::GeoJson => self.geo,
            F::Midi => self.midi,
            F::Executable => self.executables,
        }
    }
}

impl Default for Caps {
    fn default() -> Self {
        Caps::from_config(&Viewers::default())
    }
}

/// [`route`] limited to what opens automatically: the `[viewers]` switch is on and the
/// family is [`Family::ready`] (`ready` is that check, so tests can pass their own).
pub fn route_enabled(name: &str, head: &[u8], caps: &Caps, ready: impl Fn(Family) -> bool) -> Option<Format> {
    route(name, head).filter(|f| caps.allows(*f) && ready(f.family()))
}

/// What a family's `load` reads: bytes already in memory (archive entries, the preview's
/// capped read, fuzzing) or a file on disk (the viewer tab; read lazily by families that
/// can, e.g. big sheets).
#[derive(Clone, Copy, Debug)]
pub enum Input<'a> {
    Bytes(&'a [u8]),
    Path(&'a Path),
}

impl Input<'_> {
    /// The whole input, refused past `cap` bytes ([`LoadError::TooLarge`]).
    pub fn read_capped(&self, cap: u64) -> Result<Cow<'_, [u8]>, LoadError> {
        match self {
            Input::Bytes(b) => {
                if b.len() as u64 > cap {
                    return Err(LoadError::TooLarge { len: b.len() as u64, cap });
                }
                Ok(Cow::Borrowed(b))
            }
            Input::Path(p) => {
                let len = std::fs::metadata(p).map_err(|e| LoadError::Io(e.to_string()))?.len();
                if len > cap {
                    return Err(LoadError::TooLarge { len, cap });
                }
                let mut buf = Vec::with_capacity(len as usize);
                let f = std::fs::File::open(p).map_err(|e| LoadError::Io(e.to_string()))?;
                std::io::Read::read_to_end(&mut std::io::Read::take(f, cap + 1), &mut buf)
                    .map_err(|e| LoadError::Io(e.to_string()))?;
                if buf.len() as u64 > cap {
                    return Err(LoadError::TooLarge { len: buf.len() as u64, cap });
                }
                Ok(Cow::Owned(buf))
            }
        }
    }

    /// The file on disk, when there is one (glTF side-car buffers, lazy sheets).
    pub fn path(&self) -> Option<&Path> {
        match self {
            Input::Path(p) => Some(p),
            Input::Bytes(_) => None,
        }
    }
}

/// Cooperative cancellation for long parse loops: call [`LoadCtl::check`] every few
/// thousand items.
pub struct LoadCtl<'a> {
    stale: &'a dyn Fn() -> bool,
}

impl<'a> LoadCtl<'a> {
    pub fn new(stale: &'a dyn Fn() -> bool) -> Self {
        LoadCtl { stale }
    }

    /// `Err(Cancelled)` once the caller no longer wants the result.
    pub fn check(&self) -> Result<(), LoadError> {
        if (self.stale)() { Err(LoadError::Cancelled) } else { Ok(()) }
    }

    pub fn is_stale(&self) -> bool {
        (self.stale)()
    }
}

impl Default for LoadCtl<'static> {
    fn default() -> Self {
        LoadCtl { stale: &|| false }
    }
}

/// Why a file could not be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The family's parser for this format is not written yet.
    Unsupported(Format),
    /// The file is larger than `[viewers] max_file_mib`.
    TooLarge {
        len: u64,
        cap: u64,
    },
    /// A `[viewers]` cap was hit (`key`: `max_entities`, `max_cells`, `max_depth`).
    Limit {
        key: &'static str,
    },
    /// Not this format, or damaged (the parser's own words, untrusted file text excluded).
    Malformed(String),
    /// The caller stopped waiting.
    Cancelled,
    /// Past `[viewers] parse_timeout_secs`.
    TimedOut,
    /// The parser panicked (caught).
    Panicked,
    Io(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            LoadError::Unsupported(fmt) => tr!("formats-error-unsupported", format = fmt.label()),
            LoadError::TooLarge { len, cap } => {
                tr!("formats-error-too-large", size = (len >> 20).to_string(), limit = (cap >> 20).to_string())
            }
            LoadError::Limit { key } => tr!("formats-error-limit", key = *key),
            LoadError::Malformed(why) => tr!("formats-error-malformed", detail = why.as_str()),
            LoadError::Cancelled => tr!("formats-error-cancelled").to_string(),
            LoadError::TimedOut => tr!("formats-error-timed-out").to_string(),
            LoadError::Panicked => tr!("formats-error-panicked").to_string(),
            LoadError::Io(e) => e.clone(),
        };
        f.write_str(&s)
    }
}

impl From<GuardError> for LoadError {
    fn from(e: GuardError) -> Self {
        match e {
            GuardError::Panicked => LoadError::Panicked,
            GuardError::TimedOut => LoadError::TimedOut,
            GuardError::Stale => LoadError::Cancelled,
            GuardError::Spawn(s) => LoadError::Io(s),
        }
    }
}

/// A loaded file, by family.
pub enum ViewModel {
    Scene2D(scene2d::Scene2D),
    Mesh(mesh::MeshModel),
    RichDoc(richdoc::RichDoc),
    Grid(grid::GridModel),
    Info(info::InfoDoc),
}

impl ViewModel {
    pub fn family(&self) -> Family {
        match self {
            ViewModel::Scene2D(_) => Family::Scene2D,
            ViewModel::Mesh(_) => Family::Mesh,
            ViewModel::RichDoc(_) => Family::RichDoc,
            ViewModel::Grid(_) => Family::Grid,
            ViewModel::Info(_) => Family::Info,
        }
    }

    pub fn format(&self) -> Format {
        match self {
            ViewModel::Scene2D(m) => m.format,
            ViewModel::Mesh(m) => m.format,
            ViewModel::RichDoc(m) => m.format,
            ViewModel::Grid(m) => m.format,
            ViewModel::Info(m) => m.format,
        }
    }

    /// Facts for the preview pane's info section (`(label, value)`).
    pub fn facts(&self) -> Vec<(String, String)> {
        let mut out = vec![(tr!("formats-fact-format").to_string(), self.format().label().to_string())];
        match self {
            ViewModel::Scene2D(m) => out.extend(m.facts.iter().cloned()),
            ViewModel::Mesh(m) => out.extend(m.facts.iter().cloned()),
            ViewModel::RichDoc(m) => out.extend(m.facts.iter().cloned()),
            ViewModel::Grid(m) => out.extend(m.facts.iter().cloned()),
            ViewModel::Info(m) => out.extend(m.facts.iter().cloned()),
        }
        out
    }
}

/// Parse `input` as `format` with its family's loader (on the calling thread: callers off
/// the UI thread only; see [`load_guarded`]).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<ViewModel, LoadError> {
    Ok(match format.family() {
        Family::Scene2D => ViewModel::Scene2D(scene2d::load(format, input, caps, ctl)?),
        Family::Mesh => ViewModel::Mesh(mesh::load(format, input, caps, ctl)?),
        Family::RichDoc => ViewModel::RichDoc(richdoc::load(format, input, caps, ctl)?),
        Family::Grid => ViewModel::Grid(grid::load(format, input, caps, ctl)?),
        Family::Info => ViewModel::Info(info::load(format, input, caps, ctl)?),
    })
}

/// An owned [`Input`] for [`load_guarded`] (moved to the guarded thread).
#[derive(Clone, Debug)]
pub enum OwnedInput {
    Bytes(Arc<[u8]>),
    Path(PathBuf),
}

/// [`load`] on a guarded thread: panics become [`LoadError::Panicked`], a parse past
/// `caps.parse_timeout` is abandoned ([`LoadError::TimedOut`]) and `stale()` (checked by
/// the waiting caller) cancels it. An abandoned parse sees [`LoadCtl::check`] fail and
/// stops at its next check.
pub fn load_guarded(
    format: Format,
    input: OwnedInput,
    caps: &Caps,
    stale: &dyn Fn() -> bool,
) -> Result<ViewModel, LoadError> {
    let c = caps.clone();
    let abandon = Arc::new(AtomicBool::new(false));
    let flag = abandon.clone();
    let r = guard::run_guarded("soyuz-viewer-parse", caps.parse_timeout, stale, move || {
        let gone = || flag.load(Ordering::Relaxed);
        let ctl = LoadCtl::new(&gone);
        match &input {
            OwnedInput::Bytes(b) => load(format, Input::Bytes(b), &c, &ctl),
            OwnedInput::Path(p) => load(format, Input::Path(p), &c, &ctl),
        }
    });
    if r.is_err() {
        abandon.store(true, Ordering::Relaxed);
    }
    r?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_by_extension_and_magic() {
        let r = |n: &str, h: &[u8]| route(n, h);
        assert_eq!(r("a.STL", b"solid x"), Some(Format::Stl));
        assert_eq!(r("a.obj", b"v 0 0 0\n"), Some(Format::Obj));
        assert_eq!(r("a.obj", &[0x4C, 0x01, 0, 0, 0, 0]), None, "a COFF object file");
        assert_eq!(r("scene", b"glTF\x02\0\0\0"), Some(Format::Glb));
        assert_eq!(r("m.ply", b"ply\nformat ascii 1.0\n"), Some(Format::Ply));
        assert_eq!(r("noext", b"ply\r\nformat"), Some(Format::Ply));
        assert_eq!(r("m.off", b"OFF\n3 1 0\n"), Some(Format::Off));
        assert_eq!(r("m.off", b"something else"), None);
        assert_eq!(r("scene.bin", b"Kaydara FBX Binary  \0\x1a\0"), Some(Format::Fbx));
        assert_eq!(r("scene.fbx", b"; FBX 7.3.0 project file\n"), Some(Format::Fbx));
        assert_eq!(r("scene.FBX", b""), Some(Format::Fbx));
        assert_eq!(r("d.dxf", b"  0\nSECTION\n"), Some(Format::Dxf));
        assert_eq!(r("x", b"AutoCAD Binary DXF\r\n\x1a\0"), Some(Format::Dxf));
        assert_eq!(r("x.bin", b"AC1032\0\0"), Some(Format::Dwg));
        assert_eq!(r("t.xlsx", b"PK\x03\x04"), Some(Format::Xlsx));
        assert_eq!(r("t.xlsx", b"plain text"), None, "not a zip");
        assert_eq!(r("t.xls", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]), Some(Format::Xls));
        assert_eq!(r("t.csv", b"a,b\n1,2\n"), Some(Format::Csv));
        assert_eq!(r("t.tsv", b"a\tb\n"), Some(Format::Tsv));
        assert_eq!(r("t.psv", b"a|b\n"), Some(Format::Csv));
        assert_eq!(r("README.md", b"# Title\n"), Some(Format::Markdown));
        assert_eq!(r("doc.txt", b"{\\rtf1\\ansi"), Some(Format::Rtf));
        assert_eq!(r("c.crt", b"-----BEGIN CERTIFICATE-----\n"), Some(Format::Pem));
        assert_eq!(r("c.crt", &[0x30, 0x82, 0x03, 0x00]), Some(Format::CertDer));
        assert_eq!(r("notes.txt", b"\xEF\xBB\xBF\n-----BEGIN CERTIFICATE-----\n"), Some(Format::Pem));
        assert_eq!(r("r.txt", b"-----BEGIN CERTIFICATE REQUEST-----"), Some(Format::Csr));
        assert_eq!(r("id_ed25519.pub", b"ssh-ed25519 AAAA user@host\n"), Some(Format::SshPublicKey));
        assert_eq!(r("book.pub", &[0xD0, 0xCF, 0x11, 0xE0]), None, "a Publisher file");
        assert_eq!(r("id.pub", b""), None, "needs its content");
        assert_eq!(r("x.torrent", b"d8:announce"), Some(Format::Torrent));
        assert_eq!(r("download", b"d4:infod"), Some(Format::Torrent));
        assert_eq!(r("cal.txt", b"BEGIN:VCALENDAR\r\n"), Some(Format::Ics));
        assert_eq!(r("card", b"begin:vcard\n"), Some(Format::Vcf));
        assert_eq!(r("main.rs", b"fn main() {}"), None);
        // Mail and notebooks (wave 2).
        assert_eq!(r("a.eml", b"Return-Path: <a@b.c>\r\nFrom: x\r\n"), Some(Format::Eml));
        assert_eq!(r("a.eml", b"\r\nFrom someone Mon Jan  1\n"), Some(Format::Eml));
        assert_eq!(r("a.eml", b"just some prose"), None);
        assert_eq!(r("a.eml", b""), Some(Format::Eml));
        assert_eq!(r("m.msg", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]), Some(Format::Msg));
        assert_eq!(r("m.msg", b"a gettext catalog"), None);
        assert_eq!(r("n.ipynb", b"{\n \"cells\": []"), Some(Format::Ipynb));
        assert_eq!(r("n.ipynb", b"garbage"), None);
        // Name-only routing (Enter): the extension decides.
        assert_eq!(r("m.3mf", b""), Some(Format::ThreeMf));
        assert_eq!(r("t.ods", b""), Some(Format::Ods));
    }

    #[test]
    fn routes_maps_and_tracks() {
        let r = |n: &str, h: &[u8]| route(n, h);
        assert_eq!(
            r(
                "hike.gpx",
                b"<?xml version=\"1.0\"?>
<gpx version=\"1.1\">"
            ),
            Some(Format::Gpx)
        );
        assert_eq!(r("hike.GPX", b""), Some(Format::Gpx));
        assert_eq!(
            r("export.xml", b"\xEF\xBB\xBF<?xml version=\"1.0\"?><!-- x --><gpx creator=\"a\">"),
            Some(Format::Gpx)
        );
        assert_eq!(
            r(
                "places.xml",
                b"<?xml version=\"1.0\"?>
<kml xmlns=\"http://www.opengis.net/kml/2.2\">"
            ),
            Some(Format::Kml)
        );
        assert_eq!(r("noext", b"<kml:kml>"), Some(Format::Kml));
        assert_eq!(r("pom.xml", b"<?xml version=\"1.0\"?><project>"), None);
        assert_eq!(r("a.kml", b"<kml>"), Some(Format::Kml));
        assert_eq!(r("a.kmz", b"PK"), Some(Format::Kmz));
        assert_eq!(r("a.kmz", b"<kml>"), Some(Format::Kml), "plain KML under a KMZ name");
        assert_eq!(r("a.kmz", b""), Some(Format::Kmz));
        assert_eq!(r("a.geojson", b"{\"type\": \"Point\"}"), Some(Format::GeoJson));
        assert_eq!(
            r(
                "a.json",
                b"{
  \"type\" : \"FeatureCollection\", \"features\": []}"
            ),
            Some(Format::GeoJson)
        );
        assert_eq!(r("a.json", b"{\"name\":\"x\",\"type\":\"Feature\"}"), Some(Format::GeoJson));
        assert_eq!(r("package.json", b"{\"name\":\"x\",\"type\":\"module\"}"), None);
        assert_eq!(r("a.json", b"[{\"type\":\"Feature\"}]"), None);
        assert_eq!(r("a.json", b""), None, "needs its content");
    }

    #[test]
    fn routes_sqlite() {
        let r = |n: &str, h: &[u8]| route(n, h);
        let magic = b"SQLite format 3\0\x10\0\x01\x01";
        for n in ["a.db", "a.sqlite", "a.sqlite3", "a.db3", "places", "x.bin", "a.csv"] {
            assert_eq!(r(n, magic), Some(Format::Sqlite), "{n}");
        }
        // Known content without the magic: not SQLite, whatever the name says.
        assert_eq!(r("Thumbs.db", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]), None);
        assert_eq!(r("a.sqlite", b"not a database"), None);
        assert_eq!(r("a.db3", b"SQLite format 2"), None);
        // Name only: the unambiguous extensions, never a bare `.db`.
        assert_eq!(r("a.sqlite", b""), Some(Format::Sqlite));
        assert_eq!(r("a.SQLITE3", b""), Some(Format::Sqlite));
        assert_eq!(r("a.db3", b""), Some(Format::Sqlite));
        assert_eq!(r("a.db", b""), None);
    }

    #[test]
    fn routes_slides_and_books() {
        let r = |n: &str, h: &[u8]| route(n, h);
        assert_eq!(r("deck.pptx", b"PK\x03\x04"), Some(Format::Pptx));
        assert_eq!(r("deck.PPSX", b"PK\x03\x04"), Some(Format::Pptx));
        assert_eq!(r("deck.pptx", b"not a zip"), None);
        assert_eq!(r("deck.odp", b"PK\x03\x04"), Some(Format::Odp));
        assert_eq!(r("deck.odp", b""), Some(Format::Odp));
        assert_eq!(r("book.epub", b"PK\x03\x04"), Some(Format::Epub));
        assert_eq!(r("book.epub", b""), Some(Format::Epub));
        assert_eq!(r("book.epub", b"plain"), None);
        // An OCF zip with its stored mimetype first is a book whatever its name.
        let mut head = b"PK\x03\x04".to_vec();
        head.resize(30, 0);
        head.extend_from_slice(b"mimetypeapplication/epub+zip");
        assert_eq!(r("download.bin", &head), Some(Format::Epub));
        assert_eq!(r("download.zip", b"PK\x03\x04"), None);
    }

    #[test]
    fn routes_executables_and_midi_by_content_only() {
        let r = |n: &str, h: &[u8]| route(n, h);
        let mut pe = vec![0u8; 0x80];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3C] = 0x40;
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        let elf = b"\x7FELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0";
        assert_eq!(r("app.exe", &pe), Some(Format::Executable));
        assert_eq!(r("lib.DLL", &pe), Some(Format::Executable));
        assert_eq!(r("ls", elf), Some(Format::Executable));
        assert_eq!(r("libc.so.6", elf), Some(Format::Executable));
        assert_eq!(r("x.dylib", b"\xCF\xFA\xED\xFE\x0C\0\0\x01"), Some(Format::Executable));
        assert_eq!(r("Main.class", b"\xCA\xFE\xBA\xBE\0\0\0\x34"), None, "Java, not a universal binary");
        assert_eq!(r("data.dat", &pe), None, "an unrelated extension stays with the hex editor");
        assert_eq!(r("notes.txt", b"MZ is a nice text"), None);
        // By name alone (Enter) programs launch and MIDI files play as before.
        assert_eq!(r("app.exe", b""), None);
        assert_eq!(r("song.mid", b""), None);
        assert_eq!(r("song.mid", b"MThd\0\0\0\x06"), Some(Format::Midi));
        assert_eq!(r("karaoke.kar", b"MThd\0\0\0\x06"), Some(Format::Midi));
        assert_eq!(r("x.rmi", b"RIFF\0\0\0\0RMIDdata"), Some(Format::Midi));
        assert_eq!(r("a.wav", b"RIFF\0\0\0\0WAVEfmt "), None);
    }

    #[test]
    fn families_ids_and_switches() {
        for f in Format::ALL {
            assert_eq!(Format::from_id(f.id()), Some(f));
            assert!(!f.label().is_empty() && !f.label().starts_with("format-"), "{f:?}");
            assert!(Caps::default().allows(f), "{f:?} on by default");
        }
        assert_eq!(Format::Dwg.family(), Family::Scene2D);
        assert_eq!(Format::Csv.preview_kind(), PreviewKind::Data);
        assert_eq!(Format::Torrent.preview_kind(), PreviewKind::Info);
        let v = Viewers { csv_grid: false, certificates: false, ..Viewers::default() };
        let caps = Caps::from_config(&v);
        assert!(!caps.allows(Format::Csv) && caps.allows(Format::Xlsx));
        assert!(!caps.allows(Format::Pem) && caps.allows(Format::Torrent));
        let all = |_: Family| true;
        assert_eq!(route_enabled("a.csv", b"a,b", &caps, all), None);
        assert_eq!(route_enabled("a.csv", b"a,b", &Caps::default(), all), Some(Format::Csv));
        assert_eq!(route_enabled("a.csv", b"a,b", &Caps::default(), |f| f != Family::Grid), None);
    }

    #[test]
    fn capped_reads_and_guarded_loads() {
        let caps = Caps { max_file_bytes: 4, ..Caps::default() };
        assert!(matches!(Input::Bytes(b"12345").read_capped(caps.max_file_bytes), Err(LoadError::TooLarge { .. })));
        assert_eq!(&*Input::Bytes(b"1234").read_capped(4).unwrap(), b"1234");
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("big.csv");
        std::fs::write(&p, b"0123456789").unwrap();
        assert!(matches!(Input::Path(&p).read_capped(4), Err(LoadError::TooLarge { len: 10, cap: 4 })));
        assert_eq!(&*Input::Path(&p).read_capped(64).unwrap(), b"0123456789");
        // Every family answers (a stub says "not supported yet") without panicking.
        for f in Format::ALL {
            let r = load_guarded(f, OwnedInput::Bytes(Arc::from(&b"x"[..])), &Caps::default(), &|| false);
            assert!(r.is_err() || r.as_ref().is_ok_and(|m| m.format() == f), "{f:?}");
        }
        let gone = || true;
        let ctl = LoadCtl::new(&gone);
        assert_eq!(ctl.check(), Err(LoadError::Cancelled));
        assert!(!LoadError::TimedOut.to_string().is_empty());
    }
}
