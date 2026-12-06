//! Family **Info**: fact cards (wave 1: X.509 certificates in DER / PEM bundles, CSRs, SSH
//! public keys via `x509-cert`; torrents via an own bencode reader; ICS / VCF via own RFC
//! 5545 / 6350 readers).
//!
//! Owned by the info agent (`docs/VIEWERS-CONTRACT.md`). A document is a list of sections
//! (one per certificate, event or contact) of key / value rows. Untrusted input: never
//! show private key material (a PEM `PRIVATE KEY` block is listed as present, nothing
//! more), cap nesting at `[viewers] max_depth` and counts at `max_entities`.

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished ([`super::Family::ready`]). Flip when
/// done.
pub const READY: bool = false;

/// One row of a section.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoRow {
    pub key: String,
    pub value: String,
    /// Draw the value in the monospace font (fingerprints, hashes, keys).
    pub mono: bool,
}

/// A titled group of rows, possibly nested (a certificate chain, a torrent's files).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InfoSection {
    pub title: String,
    pub rows: Vec<InfoRow>,
    pub children: Vec<InfoSection>,
    /// Shown as a warning (expired certificate, weak key).
    pub warning: Option<String>,
}

/// A loaded info document.
#[derive(Clone, Debug, PartialEq)]
pub struct InfoDoc {
    pub format: Format,
    pub sections: Vec<InfoSection>,
    /// Facts for the preview's info section.
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

/// Parse `input` as `format`.
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    let _ = (input, caps);
    ctl.check()?;
    Err(LoadError::Unsupported(format))
}
