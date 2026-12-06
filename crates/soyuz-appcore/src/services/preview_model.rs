//! 3D model previews: the parsers moved to [`crate::formats::mesh`] (the Mesh family of
//! the format viewers); this module re-exports them for the preview pane, Quick Look and
//! the terminal UI's still render until the Mesh family replaces the preview.

pub use crate::formats::mesh::{DISPLAY_TRIS, Model, View, kind_for_ext, obj, parse, project, stl};
