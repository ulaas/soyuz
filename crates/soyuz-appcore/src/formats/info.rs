//! Family **Info**: fact cards (wave 1: X.509 certificates in DER / PEM bundles, CSRs, SSH
//! public keys via `x509-cert`; torrents via an own bencode reader; ICS / VCF via own RFC
//! 5545 / 6350 readers).
//!
//! Owned by the info agent (`docs/VIEWERS-CONTRACT.md`). A document is a list of sections
//! (one per certificate, event or contact) of key / value rows with tones (an expired
//! certificate is [`Tone::Danger`]), plus an optional tree (a torrent's files). Untrusted
//! input: never show private key material (a PEM `PRIVATE KEY` block is listed as present,
//! nothing more), cap nesting at `[viewers] max_depth` and counts at `max_entities`, check
//! every length against the bytes that are left before using it. Every string the file
//! supplies goes through [`clean`] (hidden controls made visible) before it reaches a row.
//!
//! * [`x509`]: PEM blocks, certificates (chains), requests, revocation lists, public keys,
//!   OpenSSH public key lines.
//! * [`torrent`]: bencode and BitTorrent metainfo (v1, v2 and hybrid).
//! * [`ical`]: content lines (unfolding, parameters, escapes), iCalendar events / to-dos
//!   with time zones and readable recurrence, vCard 2.1 / 3.0 / 4.0 contacts.
//!
//! Labels are translated at load time (the model is rebuilt when the file is opened again).

pub mod exe;
pub mod ical;
pub mod torrent;
pub mod x509;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use std::time::SystemTime;

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished ([`super::Family::ready`]).
pub const READY: bool = true;

/// Longest source text kept for the "source" view (PEM, ICS, VCF, `.pub`).
pub const MAX_SOURCE_BYTES: usize = 2 << 20;

/// How a value should look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tone {
    #[default]
    Normal,
    /// Secondary detail.
    Muted,
    /// Valid, healthy.
    Good,
    /// Expires soon, weak key, private key present.
    Warning,
    /// Expired, not yet valid, damaged.
    Danger,
}

/// One row of a section.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoRow {
    pub key: String,
    /// May hold several lines (`\n`): lists of names, addresses.
    pub value: String,
    /// Draw the value in the monospace font (fingerprints, hashes, keys).
    pub mono: bool,
    pub tone: Tone,
    /// The value is a web link (`http(s)://`) the viewer can open (`[viewers]
    /// external_links`).
    pub link: bool,
}

impl InfoRow {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        InfoRow { key: key.into(), value: value.into(), ..InfoRow::default() }
    }

    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    pub fn tone(mut self, t: Tone) -> Self {
        self.tone = t;
        self
    }

    /// Mark the value as a link when it is an `http(s)` URL.
    pub fn linked(mut self) -> Self {
        self.link = is_web_link(&self.value);
        self
    }
}

/// `s` is a single `http://` / `https://` URL.
pub fn is_web_link(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    (l.starts_with("https://") || l.starts_with("http://")) && !s.trim().contains(char::is_whitespace)
}

/// What a section describes (its icon).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SectionKind {
    #[default]
    Summary,
    Certificate,
    Request,
    Revocations,
    PublicKey,
    PrivateKey,
    SshKey,
    Torrent,
    Files,
    Trackers,
    Calendar,
    Event,
    Todo,
    Contact,
    /// An executable's header (PE / ELF / Mach-O).
    Executable,
    /// Loader-enforced security features (ASLR, DEP / NX, CFG, RELRO).
    Security,
    /// A Windows version resource.
    Version,
    /// Sections or segments of a binary.
    Sections,
    /// Imported names (by library).
    Imports,
    /// Exported names.
    Exports,
    /// Linked libraries.
    Libraries,
    /// Mach-O load commands.
    LoadCommands,
}

/// A short status chip next to a section title ("Expired", "Valid").
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub text: String,
    pub tone: Tone,
}

/// A node of a section's tree (a torrent's files: folders have children, files a size).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoNode {
    pub name: String,
    pub size: Option<u64>,
    pub children: Vec<InfoNode>,
}

impl InfoNode {
    pub fn is_dir(&self) -> bool {
        !self.children.is_empty() || self.size.is_none()
    }

    /// Total size of the files under this node.
    pub fn total(&self) -> u64 {
        self.size.unwrap_or(0).saturating_add(self.children.iter().fold(0u64, |a, c| a.saturating_add(c.total())))
    }

    /// Number of files under this node (itself when it is a file).
    pub fn files(&self) -> u64 {
        if self.is_dir() { self.children.iter().map(InfoNode::files).sum() } else { 1 }
    }
}

/// A small decoded picture (a contact photo), RGBA8, straight alpha.
#[derive(Clone, Debug, PartialEq)]
pub struct Photo {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Largest photo side kept (decoded pictures are scaled down to this).
pub const PHOTO_PX: u32 = 128;

/// A titled group of rows, possibly nested (a certificate chain, a torrent's files).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoSection {
    pub title: String,
    pub kind: SectionKind,
    pub badge: Option<Badge>,
    pub rows: Vec<InfoRow>,
    pub children: Vec<InfoSection>,
    /// Shown as a warning (expired certificate, weak key).
    pub warning: Option<String>,
    /// A tree (a torrent's files).
    pub tree: Vec<InfoNode>,
    pub photo: Option<Photo>,
    /// The tree lists names (imports, libraries, symbols), not files: branches show their
    /// child count instead of a size, leaves show no size, and branches start folded.
    pub items: bool,
}

impl InfoSection {
    pub fn new(kind: SectionKind, title: impl Into<String>) -> Self {
        InfoSection { title: title.into(), kind, ..InfoSection::default() }
    }

    /// Add a row (`value` already cleaned). Empty values are skipped.
    pub fn row(&mut self, key: &str, value: impl Into<String>) -> &mut InfoRow {
        self.rows.push(InfoRow::new(key, value));
        self.rows.last_mut().expect("just pushed")
    }

    /// [`InfoSection::row`] unless `value` is empty.
    pub fn opt(&mut self, key: &str, value: impl Into<String>) -> Option<&mut InfoRow> {
        let v = value.into();
        if v.trim().is_empty() { None } else { Some(self.row(key, v)) }
    }

    /// Rows, children and tree nodes below this section (for counts).
    pub fn weight(&self) -> usize {
        self.rows.len() + self.children.iter().map(InfoSection::weight).sum::<usize>() + self.tree.len()
    }
}

/// A loaded info document.
#[derive(Clone, Debug, PartialEq)]
pub struct InfoDoc {
    pub format: Format,
    pub sections: Vec<InfoSection>,
    /// Facts for the preview's info section (translated labels).
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
    /// The file's own text for the source view (textual formats; private key bodies
    /// replaced, capped at [`MAX_SOURCE_BYTES`]).
    pub source: Option<String>,
}

impl InfoDoc {
    pub fn new(format: Format) -> Self {
        InfoDoc { format, sections: Vec::new(), facts: Vec::new(), warnings: Vec::new(), source: None }
    }
}

/// Parse `input` as `format`.
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    ctl.check()?;
    let data = input.read_capped(caps.max_file_bytes)?;
    let doc = match format {
        Format::CertDer | Format::Pem | Format::Csr => x509::load(format, &data, caps, ctl)?,
        Format::SshPublicKey => x509::load_ssh(&data, caps, ctl)?,
        Format::Torrent => torrent::load(&data, caps, ctl)?,
        Format::Ics => ical::load_ics(&data, caps, ctl, SystemTime::now())?,
        Format::Vcf => ical::load_vcf(&data, caps, ctl)?,
        Format::Executable => exe::load(&data, caps, ctl)?,
        other => return Err(LoadError::Unsupported(other)),
    };
    if doc.sections.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-info-empty").to_string()));
    }
    Ok(doc)
}

// ---- Shared helpers -------------------------------------------------------------------

/// A string from the file, made safe to show on one line: hidden controls (bidi
/// overrides, zero-width marks) become visible tokens, other control characters U+FFFD,
/// and it is cut at `max` characters.
pub fn clean(s: &str) -> String {
    clean_max(s, 4096)
}

/// [`clean`] with an explicit cap (an ellipsis marks the cut).
pub fn clean_max(s: &str, max: usize) -> String {
    let shown = soyuz_core::naming::reveal_controls(s);
    let mut out = String::with_capacity(shown.len().min(max * 4));
    for (n, c) in shown.chars().enumerate() {
        if n >= max {
            out.push('…');
            break;
        }
        out.push(if c.is_control() { '\u{fffd}' } else { c });
    }
    out
}

/// Several lines of untrusted text (descriptions, notes): each line [`clean`]ed, blank
/// runs squeezed, cut at `max` characters overall.
pub fn clean_text(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    let mut blank = false;
    for line in s.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank = true;
            continue;
        }
        if used >= max {
            out.push('…');
            break;
        }
        let part = clean_max(line, max - used);
        used += line.chars().count().min(max - used);
        if !out.is_empty() {
            out.push_str(if blank { "\n\n" } else { "\n" });
        }
        blank = false;
        out.push_str(&part);
    }
    out.trim_end().to_string()
}

/// `AB:CD:EF` (upper-case, colon separated).
pub fn hex_colon(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 3);
    for (i, x) in b.iter().enumerate() {
        if i > 0 {
            s.push(':');
        }
        s.push_str(&format!("{x:02X}"));
    }
    s
}

/// `abcdef` (lower-case, no separators).
pub fn hex_plain(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A date and time in the current locale (`Thu 10 Dec 2026 14:03`, Turkish names in
/// tr-TR); `time: false` leaves the clock out.
pub fn fmt_naive(dt: chrono::NaiveDateTime, time: bool) -> String {
    use chrono::{Datelike, Timelike};
    let l = soyuz_core::locale::current();
    let wd = soyuz_core::locale::weekday_abbr(l)[dt.weekday().num_days_from_monday() as usize];
    let mo = soyuz_core::locale::month_abbr(l)[dt.month0() as usize];
    let date = format!("{wd} {} {mo} {}", dt.day(), dt.year());
    if time { format!("{date} {:02}:{:02}", dt.hour(), dt.minute()) } else { date }
}

/// A moment in local time ([`fmt_naive`]).
pub fn fmt_system(t: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    fmt_naive(dt.naive_local(), true)
}

/// A unix timestamp in local time (`None` when out of range).
pub fn fmt_unix(secs: i64) -> Option<String> {
    let dt = chrono::DateTime::from_timestamp(secs, 0)?;
    Some(fmt_naive(dt.with_timezone(&chrono::Local).naive_local(), true))
}

/// Byte size for rows (binary units, the locale's separators) plus the exact count.
pub fn fmt_size(bytes: u64) -> String {
    let human = soyuz_core::size::format_size(bytes, soyuz_core::size::SizeStyle::Binary);
    if bytes < 1024 { human } else { format!("{human} ({})", tr!("viewer-info-bytes", count = bytes)) }
}

/// Keep at most `cap` sections; past it, a warning. `true` when sections were dropped.
pub(crate) fn cap_sections(doc: &mut InfoDoc, cap: u64) -> bool {
    let cap = usize::try_from(cap).unwrap_or(usize::MAX).max(1);
    if doc.sections.len() > cap {
        doc.sections.truncate(cap);
        doc.warnings.push(tr!("viewer-info-truncated", count = cap as u64));
        return true;
    }
    false
}

/// The file as text for the source view, capped.
pub(crate) fn source_text(data: &[u8]) -> String {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let cut = &data[..data.len().min(MAX_SOURCE_BYTES)];
    let mut s = String::from_utf8_lossy(cut).into_owned();
    if data.len() > MAX_SOURCE_BYTES {
        s.push_str("\n…");
    }
    s
}
