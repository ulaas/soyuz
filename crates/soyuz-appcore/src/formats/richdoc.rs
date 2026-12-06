//! Family **RichDoc**: flowing documents (wave 1: DOCX, ODT, Markdown, RTF).
//!
//! Owned by the documents agent (`docs/VIEWERS-CONTRACT.md`). One block model for every
//! source format, so the painters (`soyuz-app` `ui::editors::view::doc`, `soyuz-tui`
//! `view::editor::view::doc`) handle styles, lists, tables, images, links, footnotes, the
//! outline and find once. `services::preview_office` keeps feeding the Office preview
//! until this family is [`READY`]. Links are untrusted: they open only through
//! `[viewers] external_links` (http, https, mailto).

use super::{Caps, Format, Input, LoadCtl, LoadError};

/// The family's parsers and painters are finished ([`super::Family::ready`]). Flip when
/// done.
pub const READY: bool = false;

/// Inline run style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub superscript: bool,
    pub subscript: bool,
}

/// A run of text with one style (and an optional link target).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

/// A block of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// A heading (level 1–6).
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph {
        spans: Vec<Span>,
    },
    /// A list item at `depth` (0 = top); `ordered` lists number their items.
    ListItem {
        depth: u8,
        ordered: bool,
        spans: Vec<Span>,
    },
    /// Rows of cells, each cell a list of blocks.
    Table {
        rows: Vec<Vec<Vec<Block>>>,
    },
    /// Preformatted text (code blocks).
    Code {
        text: String,
    },
    Quote {
        blocks: Vec<Block>,
    },
    /// An embedded picture: index into [`RichDoc::images`].
    Image {
        index: usize,
        alt: String,
    },
    Rule,
}

/// An embedded picture, still encoded (decoded and size-capped by the painter's loader).
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// A loaded document.
#[derive(Clone, Debug, PartialEq)]
pub struct RichDoc {
    pub format: Format,
    pub title: Option<String>,
    pub blocks: Vec<Block>,
    pub images: Vec<Image>,
    /// Footnote / endnote bodies by their reference label.
    pub notes: Vec<(String, Vec<Block>)>,
    /// Facts for the info card / preview (author, words, pages).
    pub facts: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

/// Parse `input` as `format` ([`Format::Docx`], [`Format::Odt`], [`Format::Markdown`],
/// [`Format::Rtf`]).
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<RichDoc, LoadError> {
    let _ = (input, caps);
    ctl.check()?;
    Err(LoadError::Unsupported(format))
}
