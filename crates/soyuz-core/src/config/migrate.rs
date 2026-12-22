//! Versioned `config.toml` migrations.
//!
//! The schema version lives in the top-level `schema` key (`version` is accepted as an
//! alias; a file without either is version 1, the first released schema). When Soyuz
//! starts with a file older than [`SCHEMA_VERSION`], [`migrate_file`] copies it to
//! `config.toml.bak-v<N>` (N = the old version, never overwriting an existing backup) and
//! rewrites it through every [`Migration`] step in order, editing the document with
//! `toml_edit` so comments and layout survive. A file *newer* than this build is left alone
//! (loading reports [`ConfigError::Schema`]).
//!
//! Adding a migration: bump [`SCHEMA_VERSION`], append a `Migration { from: old, .. }` to
//! [`MIGRATIONS`] that turns an `old` document into an `old + 1` one, and add a test.

use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, value};

use super::{ConfigError, SCHEMA_VERSION};

/// One step: turns a document of schema `from` into schema `from + 1`. The framework
/// updates the version key itself afterwards.
#[derive(Clone, Copy)]
pub struct Migration {
    pub from: u32,
    pub describe: &'static str,
    pub apply: fn(&mut DocumentMut) -> Result<(), String>,
}

impl std::fmt::Debug for Migration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Migration").field("from", &self.from).field("describe", &self.describe).finish()
    }
}

/// The registered migrations (schema 1 is the first released schema).
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        from: 1,
        describe: "sidebar: portal section, new section order, disk tree as its own view",
        apply: sidebar_portal_v2,
    },
    Migration {
        from: 2,
        describe: "media: [preview] video_ffmpeg is [preview] video, ffmpeg_path is gone ([media] section)",
        apply: media_v3,
    },
    Migration {
        from: 3,
        describe: "general: moving to the trash no longer asks first (confirm_delete = false)",
        apply: trash_confirm_v4,
    },
    Migration {
        from: 4,
        describe: "fonts: the code font (text previews, editor) defaults to Hack instead of Cascadia Mono",
        apply: code_font_v5,
    },
    Migration {
        from: 5,
        describe: "fonts: LCD text with normal hinting and gamma 0.8 replaces crisp hinting and gamma 0.45",
        apply: lcd_text_v6,
    },
    Migration {
        from: 6,
        describe: "updates: the opt-in weekly check is the daily check, on by default (auto_check)",
        apply: updates_auto_check_v7,
    },
    Migration {
        from: 7,
        describe: "jobs: the activity panel no longer opens by itself (auto_open_activity = false)",
        apply: activity_stays_closed_v8,
    },
    Migration {
        from: 8,
        describe: "jobs: `max_parallel` jobs run at once on one drive too (per_device_serial = false)",
        apply: parallel_on_one_drive_v9,
    },
];

/// v8 → v9: one drive runs up to `max_parallel` jobs. Saved configs carry every key, so the
/// old default `per_device_serial = true` is indistinguishable from a choice and is turned
/// off; it stays a setting.
fn parallel_on_one_drive_v9(doc: &mut DocumentMut) -> Result<(), String> {
    turn_off(doc, "jobs", "per_device_serial")
}

/// Set `[section] key` to false where it is true, keeping its comments.
fn turn_off(doc: &mut DocumentMut, section: &str, key: &str) -> Result<(), String> {
    let Some(table) = doc.get_mut(section).and_then(|t| t.as_table_like_mut()) else { return Ok(()) };
    let Some(item) = table.get_mut(key) else { return Ok(()) };
    if !item.is_bool() {
        return Err(format!("`[{section}] {key}` must be true or false"));
    }
    if item.as_bool() == Some(true)
        && let Some(v) = item.as_value_mut()
    {
        let decor = v.decor().clone();
        *v = toml_edit::Value::from(false);
        *v.decor_mut() = decor;
    }
    Ok(())
}

/// v7 → v8: a running job glows in the status bar instead of opening the activity panel.
/// Saved configs carry every key, so the old default `auto_open_activity = true` is
/// indistinguishable from a choice and is turned off; it stays a setting.
fn activity_stays_closed_v8(doc: &mut DocumentMut) -> Result<(), String> {
    turn_off(doc, "jobs", "auto_open_activity")
}

/// v6 → v7: the update check runs by itself once a day unless `[updates] auto_check` is
/// off; `weekly_check` is gone. Saved configs carry every key, so the old default
/// `weekly_check = false` is indistinguishable from a choice and is dropped (the new
/// default, on, applies; Settings → About & updates turns it off). `weekly_check = true`
/// becomes `auto_check = true`; an `auto_check` already in the file wins.
fn updates_auto_check_v7(doc: &mut DocumentMut) -> Result<(), String> {
    let Some(updates) = doc.get_mut("updates").and_then(|u| u.as_table_like_mut()) else { return Ok(()) };
    let Some(old) = updates.get("weekly_check") else { return Ok(()) };
    let Some(weekly) = old.as_bool() else { return Err("`[updates] weekly_check` must be true or false".into()) };
    let keep_new = updates.contains_key("auto_check");
    // Re-insert every key in place so a renamed one keeps its position and comments.
    let entries: Vec<(toml_edit::Key, toml_edit::Item)> =
        updates.iter().map(|(k, v)| (updates.key(k).cloned().unwrap_or_else(|| k.into()), v.clone())).collect();
    updates.clear();
    for (key, item) in entries {
        let name = match key.get() {
            "weekly_check" if keep_new || !weekly => continue,
            "weekly_check" => "auto_check",
            other => other,
        };
        updates.insert(name, item);
        if let Some(mut k) = updates.key_mut(name) {
            *k.leaf_decor_mut() = key.leaf_decor().clone();
        }
    }
    Ok(())
}

/// v5 → v6: the new text look. Saved configs carry every key, so a file still holding the
/// old defaults moves to the new ones; other values were chosen, and stay.
fn lcd_text_v6(doc: &mut DocumentMut) -> Result<(), String> {
    let Some(fonts) = doc.get_mut("fonts").and_then(|f| f.as_table_like_mut()) else { return Ok(()) };
    if fonts.get("hinting_strength").and_then(|v| v.as_str()) == Some("crisp") {
        fonts.insert("hinting_strength", value("normal"));
    }
    if fonts.get("text_gamma_dark").and_then(|v| v.as_float()).is_some_and(|g| (g - 0.45).abs() < 1e-6) {
        fonts.insert("text_gamma_dark", value(0.8));
    }
    Ok(())
}

/// v4 → v5: the code role (text / code previews, the editor, other monospace text)
/// defaults to the embedded Hack. Saved configs carry every key, so a `[fonts.code]
/// family` still at the old default `"Cascadia Mono"` becomes `"Hack"`; the terminal and
/// hex view keep Cascadia Mono, and a picked font stays.
fn code_font_v5(doc: &mut DocumentMut) -> Result<(), String> {
    let Some(code) = doc
        .get_mut("fonts")
        .and_then(|f| f.as_table_like_mut())
        .and_then(|f| f.get_mut("code"))
        .and_then(|c| c.as_table_like_mut())
    else {
        return Ok(());
    };
    let Some(item) = code.get_mut("family") else { return Ok(()) };
    let Some(v) = item.as_value_mut() else { return Err("`[fonts.code] family` must be a string".into()) };
    let Some(family) = v.as_str() else { return Err("`[fonts.code] family` must be a string".into()) };
    let norm = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    if norm(family) == norm("Cascadia Mono") {
        // Keep the key's decor (comments) by editing the value in place.
        let decor = v.decor().clone();
        *v = toml_edit::Value::from("Hack");
        *v.decor_mut() = decor;
    }
    Ok(())
}

/// v3 → v4: Delete moves to the trash without asking (it can be undone; permanent deletes
/// still ask). Saved configs carry every key, so the old default `confirm_delete = true`
/// is indistinguishable from a choice and is turned off; it stays a setting.
fn trash_confirm_v4(doc: &mut DocumentMut) -> Result<(), String> {
    let Some(general) = doc.get_mut("general").and_then(|g| g.as_table_like_mut()) else { return Ok(()) };
    let Some(item) = general.get_mut("confirm_delete") else { return Ok(()) };
    if !item.is_bool() {
        return Err("`[general] confirm_delete` must be true or false".into());
    }
    if item.as_bool() == Some(true) {
        // Keep the key's decor (comments) by editing the value in place.
        if let Some(v) = item.as_value_mut() {
            let decor = v.decor().clone();
            *v = toml_edit::Value::from(false);
            *v.decor_mut() = decor;
        }
    }
    Ok(())
}

/// The schema 1 default `[sidebar] sections`.
const SIDEBAR_V1_DEFAULT: [&str; 8] = ["favorites", "smart", "devices", "cloud", "tags", "network", "trash", "tree"];
/// The schema 2 default `[sidebar] sections`.
const SIDEBAR_V2_DEFAULT: [&str; 8] = ["favorites", "devices", "portal", "tags", "trash", "network", "cloud", "smart"];

/// v1 → v2: a `[sidebar] sections` list equal to the old default becomes the new default
/// (and `mode = "both"`, the old default, becomes `"places"`: the disk tree moved to its
/// own full-height view). A customized list gets `portal` after `devices` (or at the end)
/// and keeps the tree: a missing `mode` meant `both` in schema 1, so it is written out.
fn sidebar_portal_v2(doc: &mut DocumentMut) -> Result<(), String> {
    let Some(sidebar) = doc.get_mut("sidebar").and_then(|s| s.as_table_like_mut()) else { return Ok(()) };
    let Some(arr) = sidebar.get("sections").and_then(|i| i.as_array()) else { return Ok(()) };
    let names: Vec<String> = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if names.len() != arr.len() {
        return Err("`[sidebar] sections` must be a list of strings".into());
    }
    let mode = sidebar.get("mode").and_then(|m| m.as_str()).map(str::to_string);
    if names.iter().map(String::as_str).eq(SIDEBAR_V1_DEFAULT) {
        if let Some(a) = sidebar.get_mut("sections").and_then(|i| i.as_array_mut()) {
            a.clear();
            a.extend(SIDEBAR_V2_DEFAULT);
        }
        if mode.as_deref().is_none_or(|m| m == "both") {
            sidebar.insert("mode", value("places"));
        }
        return Ok(());
    }
    if !names.iter().any(|n| n == "portal") {
        let at = names.iter().position(|n| n == "devices").map_or(names.len(), |i| i + 1);
        if let Some(a) = sidebar.get_mut("sections").and_then(|i| i.as_array_mut()) {
            a.insert(at, "portal");
            a.fmt();
        }
    }
    if mode.is_none() {
        sidebar.insert("mode", value("both"));
    }
    Ok(())
}

/// v2 → v3: the `ffmpeg` program is no longer used (the FFmpeg libraries are loaded
/// instead, `[media]`): `[preview] video_ffmpeg` (video previews on / off) keeps its
/// meaning under the name `video`, and `[preview] ffmpeg_path` is dropped. An explicit
/// `video` key wins over an old `video_ffmpeg`.
fn media_v3(doc: &mut DocumentMut) -> Result<(), String> {
    let Some(preview) = doc.get_mut("preview").and_then(|p| p.as_table_like_mut()) else { return Ok(()) };
    if preview.contains_key("video_ffmpeg") {
        if !preview.get("video_ffmpeg").is_some_and(toml_edit::Item::is_bool) {
            return Err("`[preview] video_ffmpeg` must be true or false".into());
        }
        let keep_old = preview.contains_key("video");
        // Re-insert every key in place so the renamed one keeps its position and comments.
        let entries: Vec<(toml_edit::Key, toml_edit::Item)> =
            preview.iter().map(|(k, v)| (preview.key(k).cloned().unwrap_or_else(|| k.into()), v.clone())).collect();
        preview.clear();
        for (key, item) in entries {
            let name = match key.get() {
                "video_ffmpeg" if keep_old => continue,
                "video_ffmpeg" => "video",
                other => other,
            };
            preview.insert(name, item);
            if let Some(mut k) = preview.key_mut(name) {
                *k.leaf_decor_mut() = key.leaf_decor().clone();
            }
        }
    }
    preview.remove("ffmpeg_path");
    Ok(())
}

/// Result of a migration run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MigrateOutcome {
    /// The file is missing or already current (or newer: loading reports that).
    UpToDate,
    /// Migrated from `from` to `to`; the original was saved as `backup`.
    Migrated { from: u32, to: u32, backup: PathBuf },
}

/// Schema version of a parsed document (`schema`, alias `version`; missing = 1).
pub fn doc_version(doc: &DocumentMut) -> Result<u32, ConfigError> {
    let item = doc.get("schema").or_else(|| doc.get("version"));
    match item {
        None => Ok(1),
        Some(i) => i.as_integer().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| ConfigError::Parse {
            line: 0,
            col: 0,
            msg: "`schema` must be a positive integer".into(),
        }),
    }
}

/// Migrate config text with an explicit migration table up to `target`. `Ok(None)` when no
/// change is needed (already at or past `target`).
pub fn migrate_text_with(
    text: &str,
    migrations: &[Migration],
    target: u32,
) -> Result<Option<(String, u32)>, ConfigError> {
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        let (line, col) = e.span().map(|s| super::line_col(text, s.start)).unwrap_or((0, 0));
        ConfigError::Parse { line, col, msg: e.message().to_string() }
    })?;
    let from = doc_version(&doc)?;
    if from >= target {
        return Ok(None);
    }
    let mut v = from;
    while v < target {
        let step = migrations.iter().find(|m| m.from == v).ok_or_else(|| ConfigError::Parse {
            line: 0,
            col: 0,
            msg: format!("no migration from config schema {v}"),
        })?;
        (step.apply)(&mut doc).map_err(|msg| ConfigError::Parse {
            line: 0,
            col: 0,
            msg: format!("migration {v} → {} ({}) failed: {msg}", v + 1, step.describe),
        })?;
        v += 1;
    }
    if doc.contains_key("version") && !doc.contains_key("schema") {
        doc.remove("version");
    }
    doc["schema"] = value(i64::from(v));
    Ok(Some((doc.to_string(), from)))
}

/// Backup path for a file of schema `version`: `<name>.bak-v<version>` (a numbered suffix
/// is added when that name is taken, so an older backup is never overwritten).
pub fn backup_path(path: &Path, version: u32) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "config.toml".into());
    let first = path.with_file_name(format!("{name}.bak-v{version}"));
    if !first.exists() {
        return first;
    }
    (2..1000).map(|n| path.with_file_name(format!("{name}.bak-v{version}.{n}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// [`migrate_file`] with an explicit migration table and target (tests, future tooling).
pub fn migrate_file_with(path: &Path, migrations: &[Migration], target: u32) -> Result<MigrateOutcome, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(MigrateOutcome::UpToDate),
        Err(e) => return Err(ConfigError::io("migrate_config", path, &e)),
    };
    let Some((new_text, from)) = migrate_text_with(&text, migrations, target)? else {
        return Ok(MigrateOutcome::UpToDate);
    };
    let backup = backup_path(path, from);
    std::fs::write(&backup, &text).map_err(|e| ConfigError::io("backup_config", &backup, &e))?;
    let tmp = path.with_extension(format!("toml.migrate-{}", std::process::id()));
    std::fs::write(&tmp, new_text).map_err(|e| ConfigError::io("migrate_config", &tmp, &e))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        ConfigError::io("migrate_config", path, &e)
    })?;
    Ok(MigrateOutcome::Migrated { from, to: target, backup })
}

/// Bring `path` up to [`SCHEMA_VERSION`] with the registered [`MIGRATIONS`] (backup first).
pub fn migrate_file(path: &Path) -> Result<MigrateOutcome, ConfigError> {
    migrate_file_with(path, MIGRATIONS, SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename_key(doc: &mut DocumentMut) -> Result<(), String> {
        // v1 → v2: `[general] old_name` became `[general] new_name`.
        let general = doc.get_mut("general").and_then(|g| g.as_table_like_mut()).ok_or("no [general]")?;
        if let Some(v) = general.remove("old_name") {
            general.insert("new_name", v);
        }
        Ok(())
    }

    fn add_section(doc: &mut DocumentMut) -> Result<(), String> {
        let mut t = toml_edit::Table::new();
        t.insert("enabled", value(true));
        doc.insert("extra", toml_edit::Item::Table(t));
        Ok(())
    }

    fn failing(_: &mut DocumentMut) -> Result<(), String> {
        Err("boom".into())
    }

    const TABLE: &[Migration] = &[
        Migration { from: 1, describe: "rename old_name", apply: rename_key },
        Migration { from: 2, describe: "add [extra]", apply: add_section },
    ];

    #[test]
    fn updates_v7_turns_the_weekly_check_into_the_daily_one() {
        let parse = |t: &str| super::super::parse_str(t).unwrap();
        // The old default (written out by every saved config) goes: the check is on.
        let text = "schema = 6\n[updates]\nrepo = \"me/soyuz\"\nweekly_check = false\ninclude_prereleases = true\n";
        let (out, from) = migrate_text_with(text, MIGRATIONS, 7).unwrap().unwrap();
        assert_eq!(from, 6);
        assert!(out.contains("schema = 7") && !out.contains("weekly_check") && !out.contains("auto_check"), "{out}");
        let l = parse(&out);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert!(l.config.updates.auto_check && l.config.updates.include_prereleases);
        assert_eq!(l.config.updates.repo, "me/soyuz");
        assert_eq!(migrate_text_with(&out, MIGRATIONS, 7).unwrap(), None, "done once");
        // Opted in: stays on under the new name, in place, with its comment.
        let text = "schema = 6\n[updates]\nweekly_check = true # yes\ninclude_prereleases = false\n";
        let (out, _) = migrate_text_with(text, MIGRATIONS, 7).unwrap().unwrap();
        assert!(out.contains("auto_check = true # yes") && !out.contains("weekly_check"), "{out}");
        assert!(out.find("auto_check") < out.find("include_prereleases"), "the key keeps its place: {out}");
        // An explicit new key wins (a choice made by hand stays).
        let text = "schema = 6\n[updates]\nauto_check = false\nweekly_check = true\n";
        let (out, _) = migrate_text_with(text, MIGRATIONS, 7).unwrap().unwrap();
        assert!(out.contains("auto_check = false") && !out.contains("weekly_check"), "{out}");
        assert!(!parse(&out).config.updates.auto_check);
        // No [updates], or no key: nothing to do. A bad value is an error.
        let (out, _) =
            migrate_text_with("schema = 6\n[general]\nshow_hidden = true\n", MIGRATIONS, 7).unwrap().unwrap();
        assert!(!out.contains("[updates]"), "{out}");
        assert!(migrate_text_with("schema = 6\n[updates]\nweekly_check = 1\n", MIGRATIONS, 7).is_err());
        // A key restored by hand after the migration is ignored without a warning.
        let l = parse("schema = 7\n[updates]\nweekly_check = false\n");
        assert!(l.warnings.is_empty() && l.config.updates.auto_check, "{:?}", l.warnings);
        // A new install, and an old file that never had the key: on.
        assert!(crate::config::Config::default().updates.auto_check);
        assert!(parse("").config.updates.auto_check);
    }

    #[test]
    fn one_drive_v9_runs_jobs_in_parallel() {
        let text = "schema = 8\n[jobs]\nmax_parallel = 6\nper_device_serial = true # hdd\n";
        let (out, _) = migrate_text_with(text, MIGRATIONS, 9).unwrap().unwrap();
        assert!(out.contains("per_device_serial = false # hdd") && out.contains("max_parallel = 6"), "{out}");
        let jobs = crate::config::Config::default().jobs;
        assert!(!jobs.per_device_serial);
        assert_eq!(jobs.instant, crate::config::InstantAction::ALL);
        assert!(migrate_text_with("schema = 8\n[jobs]\nper_device_serial = 1\n", MIGRATIONS, 9).is_err());
    }

    #[test]
    fn activity_v8_stops_opening_by_itself() {
        let text = "schema = 7\n[jobs]\nmax_parallel = 2\nauto_open_activity = true # panel\n";
        let (out, _) = migrate_text_with(text, MIGRATIONS, 8).unwrap().unwrap();
        assert!(out.contains("auto_open_activity = false # panel") && out.contains("max_parallel = 2"), "{out}");
        // No key: the default (off) applies. A bad value is an error.
        let (out, _) = migrate_text_with("schema = 7\n[jobs]\n", MIGRATIONS, 8).unwrap().unwrap();
        assert!(!out.contains("auto_open_activity"), "{out}");
        assert!(!crate::config::Config::default().jobs.auto_open_activity);
        assert!(migrate_text_with("schema = 7\n[jobs]\nauto_open_activity = 1\n", MIGRATIONS, 8).is_err());
        // Turned on again afterwards: it stays on.
        let on = "schema = 8\n[jobs]\nauto_open_activity = true\n";
        assert_eq!(migrate_text_with(on, MIGRATIONS, 8).unwrap(), None);
    }

    #[test]
    fn lcd_text_moves_old_defaults_only() {
        let step = [Migration { from: 5, describe: "lcd", apply: lcd_text_v6 }];
        let old = "schema = 5\n[fonts]\nhinting_strength = \"crisp\"\ntext_gamma_dark = 0.45\n";
        let (out, _) = migrate_text_with(old, &step, 6).unwrap().unwrap();
        assert!(out.contains("\"normal\"") && out.contains("text_gamma_dark = 0.8"), "{out}");
        let chosen = "schema = 5\n[fonts]\nhinting_strength = \"light\"\ntext_gamma_dark = 0.6\n";
        let (out, _) = migrate_text_with(chosen, &step, 6).unwrap().unwrap();
        assert!(out.contains("\"light\"") && out.contains("text_gamma_dark = 0.6"), "{out}");
        let (out, _) = migrate_text_with("schema = 5\n", &step, 6).unwrap().unwrap();
        assert_eq!(out, "schema = 6\n");
    }

    #[test]
    fn registered_table_is_consistent() {
        // Every version below the current one has exactly one step.
        let versions: Vec<u32> = (1..=SCHEMA_VERSION).collect();
        for &v in &versions[..versions.len() - 1] {
            assert_eq!(MIGRATIONS.iter().filter(|m| m.from == v).count(), 1, "migration from {v}");
        }
        assert!(MIGRATIONS.iter().all(|m| m.from < SCHEMA_VERSION));
        let current = format!("schema = {SCHEMA_VERSION}\n");
        assert_eq!(migrate_text_with(&current, MIGRATIONS, SCHEMA_VERSION).unwrap(), None);
    }

    #[test]
    fn version_key_and_alias() {
        assert_eq!(doc_version(&"".parse().unwrap()).unwrap(), 1);
        assert_eq!(doc_version(&"schema = 3".parse().unwrap()).unwrap(), 3);
        assert_eq!(doc_version(&"version = 2".parse().unwrap()).unwrap(), 2);
        assert!(doc_version(&"schema = \"x\"".parse().unwrap()).is_err());
        assert!(doc_version(&"schema = -1".parse().unwrap()).is_err());
    }

    #[test]
    fn chained_migrations_keep_comments() {
        let text = "# my settings\nschema = 1\n\n[general]\n# keep me\nother = 1\nold_name = 5\n";
        let (out, from) = migrate_text_with(text, TABLE, 3).unwrap().unwrap();
        assert_eq!(from, 1);
        assert!(out.contains("# my settings") && out.contains("# keep me"), "{out}");
        assert!(out.contains("new_name = 5") && !out.contains("old_name"), "{out}");
        assert!(out.contains("schema = 3"), "{out}");
        assert!(out.contains("[extra]") && out.contains("enabled = true"), "{out}");
        // Partial: only up to 2.
        let (out2, _) = migrate_text_with(text, TABLE, 2).unwrap().unwrap();
        assert!(out2.contains("schema = 2") && !out2.contains("[extra]"), "{out2}");
        // Already there / newer: nothing to do.
        assert_eq!(migrate_text_with("schema = 3", TABLE, 3).unwrap(), None);
        assert_eq!(migrate_text_with("schema = 9", TABLE, 3).unwrap(), None);
    }

    #[test]
    fn missing_step_and_failing_step_are_errors() {
        assert!(migrate_text_with("schema = 1", &TABLE[1..], 3).is_err());
        let bad = [Migration { from: 1, describe: "fails", apply: failing }];
        let e = migrate_text_with("schema = 1", &bad, 2).unwrap_err();
        assert!(e.to_string().contains("boom"), "{e}");
        assert!(migrate_text_with("[[[", TABLE, 3).is_err());
    }

    #[test]
    fn version_alias_is_replaced_by_schema() {
        let (out, from) = migrate_text_with("version = 2\n", TABLE, 3).unwrap().unwrap();
        assert_eq!(from, 2);
        assert!(out.contains("schema = 3") && !out.contains("version"), "{out}");
    }

    #[test]
    fn file_migration_writes_backup_once_per_version() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.toml");
        assert_eq!(migrate_file_with(&p, TABLE, 3).unwrap(), MigrateOutcome::UpToDate, "missing file");
        let original = "schema = 1\n[general]\nold_name = 1\n";
        std::fs::write(&p, original).unwrap();
        let out = migrate_file_with(&p, TABLE, 3).unwrap();
        let MigrateOutcome::Migrated { from: 1, to: 3, backup } = out else { panic!("{out:?}") };
        assert_eq!(backup, d.path().join("config.toml.bak-v1"));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
        assert!(std::fs::read_to_string(&p).unwrap().contains("schema = 3"));
        assert_eq!(migrate_file_with(&p, TABLE, 3).unwrap(), MigrateOutcome::UpToDate, "idempotent");
        // A second v1 file never overwrites the first backup.
        std::fs::write(&p, original).unwrap();
        let MigrateOutcome::Migrated { backup: b2, .. } = migrate_file_with(&p, TABLE, 3).unwrap() else { panic!() };
        assert_eq!(b2, d.path().join("config.toml.bak-v1.2"));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
        // A broken file is not touched.
        std::fs::write(&p, "schema = 1\n[[[").unwrap();
        assert!(migrate_file_with(&p, TABLE, 3).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "schema = 1\n[[[");
        // The migrated result loads as a config (unknown keys are only warnings).
        assert_eq!(migrate_file(&d.path().join("absent.toml")).unwrap(), MigrateOutcome::UpToDate);
    }

    #[test]
    fn loader_accepts_version_alias() {
        let l = super::super::parse_str("version = 1\n").unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.config.schema, 1);
    }

    fn migrate_sidebar(text: &str) -> super::super::Sidebar {
        let (out, from) = migrate_text_with(text, MIGRATIONS, 2).unwrap().unwrap();
        assert_eq!(from, 1);
        assert!(out.contains("schema = 2"), "{out}");
        // Running the migration again is a no-op (the schema key says it is done).
        assert_eq!(migrate_text_with(&out, MIGRATIONS, 2).unwrap(), None);
        let l = super::super::parse_str(&out).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        l.config.sidebar
    }

    #[test]
    fn sidebar_old_default_becomes_new_default() {
        use super::super::{Sidebar, SidebarMode};
        let text = "[sidebar]\nsections = [\"favorites\", \"smart\", \"devices\", \"cloud\", \"tags\", \"network\", \"trash\", \"tree\"]  # mine\nmode = \"both\"\ntree_follow = false\n";
        let s = migrate_sidebar(text);
        assert_eq!(s.sections, Sidebar::default().sections);
        assert_eq!(s.mode, SidebarMode::Places);
        assert!(!s.tree_follow, "other keys are kept");
        let (out, _) = migrate_text_with(text, MIGRATIONS, 2).unwrap().unwrap();
        assert!(out.contains("# mine"), "{out}");
        // An explicit non-default mode is kept.
        let s = migrate_sidebar(&text.replace("\"both\"", "\"tree\""));
        assert_eq!(s.mode, SidebarMode::Tree);
        // The default list with no mode key: the tree moves to its own view.
        let s = migrate_sidebar(&text.replace("mode = \"both\"\n", ""));
        assert_eq!(s.mode, SidebarMode::Places);
    }

    #[test]
    fn sidebar_custom_list_gets_portal_once() {
        use super::super::SidebarMode;
        use super::super::SidebarSection::*;
        let s = migrate_sidebar("[sidebar]\nsections = [\"devices\", \"favorites\", \"tree\"]\n");
        assert_eq!(s.sections, vec![Devices, Portal, Favorites, Tree]);
        assert_eq!(s.mode, SidebarMode::Both, "a missing mode meant both in schema 1");
        let s = migrate_sidebar("[sidebar]\nsections = [\"favorites\", \"tags\"]\nmode = \"tree\"\n");
        assert_eq!(s.sections, vec![Favorites, Tags, Portal]);
        assert_eq!(s.mode, SidebarMode::Tree);
        // Already listed: untouched.
        let s = migrate_sidebar("[sidebar]\nsections = [\"portal\", \"favorites\"]\nmode = \"places\"\n");
        assert_eq!(s.sections, vec![Portal, Favorites]);
        assert_eq!(s.mode, SidebarMode::Places);
        // The step itself is idempotent too.
        let mut doc: DocumentMut = "[sidebar]\nsections = [\"devices\"]\n".parse().unwrap();
        sidebar_portal_v2(&mut doc).unwrap();
        sidebar_portal_v2(&mut doc).unwrap();
        assert_eq!(doc["sidebar"]["sections"].as_array().unwrap().len(), 2, "{doc}");
    }

    #[test]
    fn media_v3_renames_video_and_drops_the_program() {
        let text = "schema = 2\n[preview]\n# posters\nvideo_ffmpeg = false\nffmpeg_path = \"C:/tools/ffmpeg.exe\"\npdf = true\n";
        let (out, from) = migrate_text_with(text, MIGRATIONS, 3).unwrap().unwrap();
        assert_eq!(from, 2);
        assert!(out.contains("schema = 3"), "{out}");
        assert!(out.contains("video = false") && out.contains("# posters") && out.contains("pdf = true"), "{out}");
        assert!(!out.contains("video_ffmpeg") && !out.contains("ffmpeg_path"), "{out}");
        assert!(out.find("video = false") < out.find("pdf = true"), "the key keeps its place: {out}");
        assert_eq!(migrate_text_with(&out, MIGRATIONS, 3).unwrap(), None, "done once");
        let l = super::super::parse_str(&out).unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert!(!l.config.preview.video);
        // A schema 1 file goes through both steps.
        let (out, from) =
            migrate_text_with("[preview]\nvideo_ffmpeg = true\n", MIGRATIONS, SCHEMA_VERSION).unwrap().unwrap();
        assert_eq!(from, 1);
        assert!(out.contains("video = true"), "{out}");
        // An explicit `video` wins; `ffmpeg_path` alone just disappears; no [preview] is fine.
        let (out, _) = migrate_text_with("schema = 2\n[preview]\nvideo = true\nvideo_ffmpeg = false\n", MIGRATIONS, 3)
            .unwrap()
            .unwrap();
        assert!(out.contains("video = true") && !out.contains("video_ffmpeg"), "{out}");
        let (out, _) =
            migrate_text_with("schema = 2\n[preview]\nffmpeg_path = \"ffmpeg\"\n", MIGRATIONS, 3).unwrap().unwrap();
        assert!(!out.contains("ffmpeg_path") && !out.contains("video"), "{out}");
        let (out, _) =
            migrate_text_with("schema = 2\n[general]\nshow_hidden = true\n", MIGRATIONS, 3).unwrap().unwrap();
        assert!(!out.contains("[preview]"), "{out}");
        assert!(migrate_text_with("schema = 2\n[preview]\nvideo_ffmpeg = \"yes\"\n", MIGRATIONS, 3).is_err());
    }

    #[test]
    fn trash_confirm_v4_turns_the_trash_prompt_off() {
        let text = "schema = 3\n[general]\nconfirm_delete = true # trash\nconfirm_permanent_delete = true\n";
        let (out, from) = migrate_text_with(text, MIGRATIONS, 4).unwrap().unwrap();
        assert_eq!(from, 3);
        assert!(out.contains("schema = 4"), "{out}");
        assert!(out.contains("confirm_delete = false # trash"), "comment kept: {out}");
        assert!(out.contains("confirm_permanent_delete = true"), "{out}");
        let l = super::super::parse_str(&out).unwrap();
        assert!(!l.config.general.confirm_delete && l.config.general.confirm_permanent_delete);
        assert_eq!(migrate_text_with(&out, MIGRATIONS, 4).unwrap(), None, "done once");
        // Already off, missing, or no [general]: nothing to do.
        let (out, _) =
            migrate_text_with("schema = 3\n[general]\nconfirm_delete = false\n", MIGRATIONS, 4).unwrap().unwrap();
        assert!(out.contains("confirm_delete = false"), "{out}");
        let (out, _) =
            migrate_text_with("schema = 3\n[general]\nshow_hidden = true\n", MIGRATIONS, 4).unwrap().unwrap();
        assert!(!out.contains("confirm_delete"), "{out}");
        assert!(migrate_text_with("schema = 3\n", MIGRATIONS, 4).unwrap().is_some());
        assert!(migrate_text_with("schema = 3\n[general]\nconfirm_delete = 1\n", MIGRATIONS, 4).is_err());
    }

    #[test]
    fn code_font_v5_moves_the_old_default_to_hack() {
        let text = "schema = 4
[fonts.terminal]
family = \"Cascadia Mono\"
                    [fonts.code]
family = \"Cascadia Mono\" # mono
size_offset = 1.0
";
        let (out, from) = migrate_text_with(text, MIGRATIONS, 5).unwrap().unwrap();
        assert_eq!(from, 4);
        assert!(out.contains("schema = 5"), "{out}");
        assert!(out.contains("family = \"Hack\" # mono"), "comment kept: {out}");
        let l = super::super::parse_str(&out).unwrap();
        assert_eq!(l.config.fonts.code.family, "Hack");
        assert_eq!(l.config.fonts.code.size_offset, 1.0);
        assert_eq!(l.config.fonts.terminal.family, "Cascadia Mono", "the terminal keeps its font");
        assert_eq!(migrate_text_with(&out, MIGRATIONS, 5).unwrap(), None, "done once");
        // A picked font, no [fonts.code] or no [fonts]: nothing to do.
        let (out, _) = migrate_text_with(
            "schema = 4
[fonts.code]
family = \"Consolas\"
",
            MIGRATIONS,
            5,
        )
        .unwrap()
        .unwrap();
        assert!(out.contains("family = \"Consolas\""), "{out}");
        let (out, _) = migrate_text_with(
            "schema = 4
[fonts]
hinting = true
",
            MIGRATIONS,
            5,
        )
        .unwrap()
        .unwrap();
        assert!(!out.contains("Hack"), "{out}");
        assert!(
            migrate_text_with(
                "schema = 4
",
                MIGRATIONS,
                5
            )
            .unwrap()
            .is_some()
        );
        assert!(
            migrate_text_with(
                "schema = 4
[fonts.code]
family = 1
",
                MIGRATIONS,
                5
            )
            .is_err()
        );
    }

    #[test]
    fn sidebar_without_sections_is_untouched() {
        let (out, _) = migrate_text_with("[general]\nshow_hidden = true\n", MIGRATIONS, 2).unwrap().unwrap();
        assert!(!out.contains("[sidebar]"), "{out}");
        let (out, _) = migrate_text_with("[sidebar]\ntree_follow = false\n", MIGRATIONS, 2).unwrap().unwrap();
        assert!(!out.contains("sections") && !out.contains("mode"), "{out}");
        assert!(migrate_text_with("[sidebar]\nsections = [1]\n", MIGRATIONS, 2).is_err());
    }
}
