//! Settings page "Viewers": `[viewers]` (formats, limits, links), `[viewers.mesh_view]`,
//! `[viewers.cad_view]`, `[viewers.grid]`, plus `[open] viewers_on_enter` and
//! `[preview] cad / data / info`.

use egui::Ui;
use soyuz_core::config::{
    CadBackground, MeshDisplay, MeshRenderer, UpAxis, ViewerLinks, Viewers, ViewersGrid, ViewersMesh, ViewersSqlite,
};

use super::widgets::{group, number, segmented, switch};
use crate::app::SoyuzApp;

/// The page: every viewer key in five groups.
pub fn page(ui: &mut Ui, app: &mut SoyuzApp, q: &str) -> bool {
    let d = &mut app.gui.settings.draft;
    let ctx = "Viewers viewer formats cad 3d model spreadsheet document certificate";
    let mut any = false;
    any |= group(ui, q, ctx, tr!("settings-viewers-formats"), |r| {
        let v = &mut d.viewers;
        r.block("", tr!("settings-viewers-formats-desc"), |_| {});
        for (on, label, desc, kw) in [
            (&mut v.cad, tr!("settings-viewers-cad"), tr!("settings-viewers-cad-desc"), "dxf dwg autocad drawing"),
            (
                &mut v.mesh,
                tr!("settings-viewers-mesh"),
                tr!("settings-viewers-mesh-desc"),
                "stl obj gltf glb ply 3mf off fbx",
            ),
            (
                &mut v.documents,
                tr!("settings-viewers-documents"),
                tr!("settings-viewers-documents-desc"),
                "docx odt rtf word",
            ),
            (
                &mut v.spreadsheets,
                tr!("settings-viewers-spreadsheets"),
                tr!("settings-viewers-spreadsheets-desc"),
                "xlsx xls ods excel",
            ),
            (&mut v.csv_grid, tr!("settings-viewers-csv"), tr!("settings-viewers-csv-desc"), "csv tsv table"),
            (
                &mut v.certificates,
                tr!("settings-viewers-certificates"),
                tr!("settings-viewers-certificates-desc"),
                "x509 pem der csr ssh key",
            ),
            (
                &mut v.torrents,
                tr!("settings-viewers-torrents"),
                tr!("settings-viewers-torrents-desc"),
                "torrent bittorrent",
            ),
            (
                &mut v.calendar_contacts,
                tr!("settings-viewers-calendar"),
                tr!("settings-viewers-calendar-desc"),
                "ics vcf vcard calendar",
            ),
            (
                &mut v.slides,
                tr!("settings-viewers-slides"),
                tr!("settings-viewers-slides-desc"),
                "pptx odp powerpoint slides",
            ),
            (&mut v.ebooks, tr!("settings-viewers-ebooks"), tr!("settings-viewers-ebooks-desc"), "epub ebook book"),
            (&mut v.mail, tr!("settings-viewers-mail"), tr!("settings-viewers-mail-desc"), "eml msg mail outlook"),
            (
                &mut v.notebooks,
                tr!("settings-viewers-notebooks"),
                tr!("settings-viewers-notebooks-desc"),
                "ipynb jupyter notebook",
            ),
            (&mut v.sqlite, tr!("settings-viewers-sqlite"), tr!("settings-viewers-sqlite-desc"), "sqlite database db"),
            (
                &mut v.geo,
                tr!("settings-viewers-geo"),
                tr!("settings-viewers-geo-desc"),
                "gpx kml kmz geojson gps map track",
            ),
            (&mut v.midi, tr!("settings-viewers-midi"), tr!("settings-viewers-midi-desc"), "midi mid music piano"),
            (
                &mut v.executables,
                tr!("settings-viewers-executables"),
                tr!("settings-viewers-executables-desc"),
                "exe dll elf mach-o binary pe",
            ),
        ] {
            r.row_kw(label, desc, kw, |ui| {
                switch(ui, on);
            });
        }
    });
    any |= group(ui, q, ctx, tr!("settings-viewers-open"), |r| {
        r.row_kw(
            tr!("settings-viewers-on-enter"),
            tr!("settings-viewers-on-enter-desc"),
            "enter double click open",
            |ui| {
                switch(ui, &mut d.open.viewers_on_enter);
            },
        );
        r.row_kw(tr!("settings-viewers-preview-cad"), "", "preview dxf drawing", |ui| {
            switch(ui, &mut d.preview.cad);
        });
        r.row_kw(
            tr!("settings-viewers-preview-data"),
            tr!("settings-viewers-preview-data-desc"),
            "preview csv table",
            |ui| {
                switch(ui, &mut d.preview.data);
            },
        );
        r.row_kw(
            tr!("settings-viewers-preview-info"),
            tr!("settings-viewers-preview-info-desc"),
            "preview certificate",
            |ui| {
                switch(ui, &mut d.preview.info);
            },
        );
        r.row_kw(
            tr!("settings-viewers-links"),
            tr!("settings-viewers-links-desc"),
            "links web url browser mailto",
            |ui| {
                segmented(
                    ui,
                    &mut d.viewers.external_links,
                    &[
                        (ViewerLinks::Ask, tr!("settings-pdf-links-ask")),
                        (ViewerLinks::Open, tr!("settings-pdf-links-open")),
                        (ViewerLinks::Off, tr!("settings-pdf-links-off")),
                    ],
                );
            },
        );
    });
    any |= group(ui, q, ctx, tr!("settings-viewers-limits"), |r| {
        let v = &mut d.viewers;
        r.row_kw(tr!("settings-viewers-max-file"), tr!("settings-viewers-max-file-desc"), "size limit large", |ui| {
            number(ui, &mut v.max_file_mib, Viewers::MAX_FILE_MIB_MIN..=Viewers::MAX_FILE_MIB_MAX, " MiB");
        });
        r.row_kw(
            tr!("settings-viewers-max-entities"),
            tr!("settings-viewers-max-entities-desc"),
            "entities triangles",
            |ui| {
                number(ui, &mut v.max_entities, Viewers::MAX_ENTITIES_MIN..=Viewers::MAX_ENTITIES_MAX, "");
            },
        );
        r.row_kw(tr!("settings-viewers-max-cells"), "", "cells rows spreadsheet", |ui| {
            number(ui, &mut v.max_cells, Viewers::MAX_CELLS_MIN..=Viewers::MAX_CELLS_MAX, "");
        });
        r.row_kw(tr!("settings-viewers-max-depth"), tr!("settings-viewers-max-depth-desc"), "nesting depth", |ui| {
            number(ui, &mut v.max_depth, Viewers::MAX_DEPTH_MIN..=Viewers::MAX_DEPTH_MAX, "");
        });
        r.row_kw(tr!("settings-viewers-timeout"), tr!("settings-viewers-timeout-desc"), "timeout time slow", |ui| {
            number(ui, &mut v.parse_timeout_secs, Viewers::PARSE_TIMEOUT_MIN..=Viewers::PARSE_TIMEOUT_MAX, " s");
        });
    });
    any |= group(ui, q, ctx, tr!("settings-viewers-mesh-group"), |r| {
        let m = &mut d.viewers.mesh_view;
        r.row_kw(tr!("settings-viewers-renderer"), tr!("settings-viewers-renderer-desc"), "gpu cpu wgpu", |ui| {
            segmented(
                ui,
                &mut m.renderer,
                &[
                    (MeshRenderer::Auto, tr!("settings-viewers-renderer-auto")),
                    (MeshRenderer::Gpu, tr!("settings-viewers-renderer-gpu")),
                    (MeshRenderer::Cpu, tr!("settings-viewers-renderer-cpu")),
                ],
            );
        });
        r.row_kw(tr!("settings-viewers-display"), "", "shaded wireframe", |ui| {
            segmented(
                ui,
                &mut m.display,
                &[
                    (MeshDisplay::Shaded, tr!("settings-viewers-display-shaded")),
                    (MeshDisplay::Wireframe, tr!("settings-viewers-display-wireframe")),
                    (MeshDisplay::Both, tr!("settings-viewers-display-both")),
                ],
            );
        });
        r.row_kw(tr!("settings-viewers-gpu-max"), tr!("settings-viewers-gpu-max-desc"), "triangles budget", |ui| {
            number(
                ui,
                &mut m.gpu_max_triangles,
                ViewersMesh::GPU_MAX_TRIANGLES_MIN..=ViewersMesh::GPU_MAX_TRIANGLES_MAX,
                "",
            );
        });
        r.row_kw(tr!("settings-viewers-up-axis"), tr!("settings-viewers-up-axis-desc"), "z y up", |ui| {
            segmented(ui, &mut m.up_axis, &[(UpAxis::Z, "Z"), (UpAxis::Y, "Y")]);
        });
        r.row_kw(tr!("settings-viewers-axes"), "", "axes grid ground", |ui| {
            switch(ui, &mut m.show_axes);
        });
        r.row_kw(tr!("settings-viewers-msaa"), tr!("settings-viewers-msaa-desc"), "msaa antialiasing", |ui| {
            segmented(ui, &mut m.msaa, &[(1, "1×"), (2, "2×"), (4, "4×"), (8, "8×")]);
        });
    });
    any |= group(ui, q, ctx, tr!("settings-viewers-cad-group"), |r| {
        let c = &mut d.viewers.cad_view;
        r.row_kw(tr!("settings-viewers-background"), "", "background dark light", |ui| {
            segmented(
                ui,
                &mut c.background,
                &[
                    (CadBackground::Theme, tr!("settings-viewers-background-theme")),
                    (CadBackground::Dark, tr!("settings-viewers-background-dark")),
                    (CadBackground::Light, tr!("settings-viewers-background-light")),
                ],
            );
        });
        r.row_kw(tr!("settings-viewers-hatch"), tr!("settings-viewers-hatch-desc"), "hatch fill", |ui| {
            switch(ui, &mut c.hatch_fill);
        });
        r.row_kw(
            tr!("settings-viewers-lineweights"),
            tr!("settings-viewers-lineweights-desc"),
            "line weight width",
            |ui| {
                switch(ui, &mut c.lineweights);
            },
        );
    });
    any |= group(ui, q, ctx, tr!("settings-viewers-grid-group"), |r| {
        let g = &mut d.viewers.grid;
        r.row_kw(
            tr!("settings-viewers-frozen-header"),
            tr!("settings-viewers-frozen-header-desc"),
            "header freeze",
            |ui| {
                switch(ui, &mut g.frozen_header);
            },
        );
        r.row_kw(tr!("settings-viewers-max-col"), tr!("settings-viewers-max-col-desc"), "column width", |ui| {
            number(ui, &mut g.max_col_width, ViewersGrid::MAX_COL_WIDTH_MIN..=ViewersGrid::MAX_COL_WIDTH_MAX, " px");
        });
    });
    any |= group(ui, q, ctx, tr!("settings-viewers-sqlite-group"), |r| {
        let s = &mut d.viewers.sqlite_view;
        r.row_kw(
            tr!("settings-viewers-sqlite-page"),
            tr!("settings-viewers-sqlite-page-desc"),
            "sqlite rows page",
            |ui| {
                number(
                    ui,
                    &mut s.max_rows_per_page,
                    ViewersSqlite::MAX_ROWS_PER_PAGE_MIN..=ViewersSqlite::MAX_ROWS_PER_PAGE_MAX,
                    "",
                );
            },
        );
        r.row_kw(
            tr!("settings-viewers-sqlite-system"),
            tr!("settings-viewers-sqlite-system-desc"),
            "sqlite system tables sqlite_sequence",
            |ui| {
                switch(ui, &mut s.show_system_tables);
            },
        );
    });
    any
}

#[cfg(test)]
mod tests {
    /// Every `[viewers]` key (and its sub-tables) has a row on this page.
    #[test]
    fn every_viewer_key_has_a_row() {
        let src = include_str!("viewers.rs");
        let body = &src[..src.find("#[cfg(test)]").unwrap()];
        let top = toml::Table::try_from(soyuz_core::config::Viewers::default()).unwrap();
        for (key, val) in &top {
            if let Some(sub) = val.as_table() {
                for k in sub.keys() {
                    // `let m = &mut d.viewers.mesh_view;` → `&mut m.renderer`, …
                    let var = &key[..1];
                    assert!(body.contains(&format!("&mut {var}.{k}")), "[viewers.{key}] {k} has no row");
                }
            } else {
                assert!(
                    body.contains(&format!("&mut v.{key}")) || body.contains(&format!("&mut d.viewers.{key}")),
                    "[viewers] {key} has no row"
                );
            }
        }
        for (section, key) in
            [("preview", "cad"), ("preview", "data"), ("preview", "info"), ("open", "viewers_on_enter")]
        {
            assert!(body.contains(&format!("&mut d.{section}.{key}")), "[{section}] {key} has no row");
        }
    }
}
