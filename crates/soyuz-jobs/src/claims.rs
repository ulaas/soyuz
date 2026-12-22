//! What a job reads and writes, and when two jobs may not run together.
//!
//! Two jobs clash where one writes at, above or below a path the other reads or writes.
//! Reading the same files, or writing different names into the same folder, is no clash:
//! every copy lands under a temporary name and is published without replacing anything.
//! Extraction and folder sync do not know their target names up front, so they claim the
//! whole folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::job::{JobKind, RemoteOp, TRASH_ROOT, is_remote_root, is_synthetic_root};

const READ: u8 = 1;
const WRITE: u8 = 2;

/// How a job waiting to start looks at the claims of the jobs before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caution {
    /// Any clash holds it back.
    Full,
    /// An instant attribute change: only other instant jobs (their order matters).
    InstantOnly,
    /// An instant new folder, file or link: only an instant job on that very path.
    SamePathOnly,
}

impl Caution {
    pub fn of(kind: &JobKind) -> Caution {
        match kind {
            JobKind::Create { .. } | JobKind::Remote(RemoteOp::Mkdir { .. }) => Caution::SamePathOnly,
            JobKind::SetMeta { .. } => Caution::InstantOnly,
            _ => Caution::Full,
        }
    }
}

/// The paths a job reads and writes, indexed so that checking two jobs with thousands of
/// items each stays cheap (the scheduler does it under the engine lock).
#[derive(Clone, Debug, Default)]
pub(crate) struct Claims {
    /// Access by path.
    exact: HashMap<Vec<String>, u8>,
    /// Access anywhere strictly below a path.
    below: HashMap<Vec<String>, u8>,
}

/// Comparable parts of a path: server and parts for remote ones, normalized (and
/// case-folded on Windows) for local ones. The first part keeps the kinds apart (the key of
/// `/` would be empty otherwise, and a prefix of everything).
fn key(p: &Path) -> Vec<String> {
    if is_synthetic_root(p) {
        return vec!["trash".into(), TRASH_ROOT.to_string()];
    }
    if is_remote_root(p) {
        return match soyuz_vfs::RemoteUri::from_path(p) {
            Some(u) => ["remote".to_string(), u.conn_key()]
                .into_iter()
                .chain(u.path.split('/').filter(|s| !s.is_empty()).map(str::to_string))
                .collect(),
            None => vec!["remote".into(), p.to_string_lossy().into_owned()],
        };
    }
    let mut k = soyuz_fs::path_key(p);
    k.insert(0, "local".into());
    k
}

impl Claims {
    fn add(&mut self, p: &Path, access: u8) {
        let k = key(p);
        // From the nearest parent up, until one that already knows (then all above it do).
        for n in (0..k.len()).rev() {
            match self.below.get_mut(&k[..n]) {
                Some(m) if *m & access == access => break,
                Some(m) => *m |= access,
                None => {
                    self.below.insert(k[..n].to_vec(), access);
                }
            }
        }
        *self.exact.entry(k).or_default() |= access;
    }

    pub fn write(&mut self, p: &Path) {
        self.add(p, WRITE);
    }

    fn read(&mut self, p: &Path) {
        self.add(p, READ);
    }

    /// Everything in `paths` is written (undo jobs).
    pub fn writes(paths: &[PathBuf]) -> Claims {
        let mut c = Claims::default();
        paths.iter().for_each(|p| c.write(p));
        c
    }

    pub fn of(kind: &JobKind) -> Claims {
        let mut c = Claims::default();
        // The names the sources get in the destination folder.
        let targets = |c: &mut Claims, sources: &[PathBuf], dest: &Path, rename_to: Option<&str>| {
            for s in sources {
                let name = rename_to.map(std::ffi::OsString::from).or_else(|| s.file_name().map(Into::into));
                match name {
                    Some(n) => c.write(&join(dest, &n)),
                    None => c.write(dest), // a whole drive or server: names unknown
                }
            }
        };
        match kind {
            JobKind::Copy { sources, dest_dir, rename_to } => {
                sources.iter().for_each(|s| c.read(s));
                targets(&mut c, sources, dest_dir, rename_to.as_deref());
            }
            JobKind::Move { sources, dest_dir, rename_to } => {
                sources.iter().for_each(|s| c.write(s));
                targets(&mut c, sources, dest_dir, rename_to.as_deref());
            }
            JobKind::Remote(RemoteOp::Transfer { sources, dest_dir, mv }) => {
                sources.iter().for_each(|s| if *mv { c.write(s) } else { c.read(s) });
                targets(&mut c, sources, dest_dir, None);
            }
            JobKind::Hash { paths, .. } => paths.iter().for_each(|p| c.read(p)),
            JobKind::Extract { archive, dest_dir, .. } => {
                c.read(archive);
                c.write(dest_dir);
            }
            JobKind::Compress { sources, dest, .. } => {
                sources.iter().for_each(|s| c.read(s));
                c.write(dest);
            }
            JobKind::EditArchive { archive, edits, .. } => {
                c.write(archive);
                for e in edits {
                    if let soyuz_archive::ZipEdit::Add { sources, .. } = e {
                        sources.iter().for_each(|s| c.read(s));
                    }
                }
            }
            JobKind::Media { src, dest, .. } => {
                c.read(src);
                c.write(dest);
            }
            JobKind::Delete { .. }
            | JobKind::Rename { .. }
            | JobKind::Create { .. }
            | JobKind::SetMeta { .. }
            | JobKind::RestoreTrash { .. }
            | JobKind::EmptyTrash
            | JobKind::PurgeTrash { .. }
            | JobKind::Sync { .. }
            | JobKind::Remote(_) => kind.touched_roots().iter().for_each(|p| c.write(p)),
        }
        c
    }

    /// Whether these claims (of a job that wants to start) clash with `held`.
    pub fn clash(&self, held: &Claims) -> bool {
        self.exact.iter().any(|(k, access)| {
            // A write clashes with any access, a read only with a write.
            let hits = |m: Option<&u8>| m.is_some_and(|m| if access & WRITE != 0 { *m != 0 } else { m & WRITE != 0 });
            hits(held.below.get(k)) || (0..=k.len()).any(|n| hits(held.exact.get(&k[..n])))
        })
    }

    /// Whether both write one same path.
    pub fn same_target(&self, held: &Claims) -> bool {
        self.exact.iter().any(|(k, a)| a & WRITE != 0 && held.exact.get(k).is_some_and(|m| m & WRITE != 0))
    }
}

/// `dest/name`; remote folders always join with `/`.
fn join(dest: &Path, name: &std::ffi::OsStr) -> PathBuf {
    if is_remote_root(dest) {
        PathBuf::from(format!("{}/{}", dest.to_string_lossy().trim_end_matches('/'), name.to_string_lossy()))
    } else {
        dest.join(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::CreateKind;

    fn copy(src: &str, dest: &str) -> Claims {
        Claims::of(&JobKind::Copy { sources: vec![src.into()], dest_dir: dest.into(), rename_to: None })
    }
    fn mv(src: &str, dest: &str) -> Claims {
        Claims::of(&JobKind::Move { sources: vec![src.into()], dest_dir: dest.into(), rename_to: None })
    }
    fn rename(a: &str, b: &str) -> Claims {
        Claims::of(&JobKind::Rename { pairs: vec![(a.into(), b.into())] })
    }

    /// `a` and `b` clash, whichever comes first.
    fn clash(a: &Claims, b: &Claims) -> bool {
        assert_eq!(a.clash(b), b.clash(a), "symmetric");
        a.clash(b)
    }

    #[test]
    fn only_real_clashes_count() {
        assert!(!clash(&copy("/s/a", "/d"), &copy("/t/b", "/d")), "other names in one folder");
        assert!(!clash(&copy("/s/a", "/d"), &copy("/s/a", "/e")), "one source, read twice");
        assert!(clash(&copy("/s/a", "/d"), &copy("/t/a", "/d")), "the same target");
        assert!(clash(&copy("/s/a", "/d"), &mv("/s/a", "/e")), "a source moved away");
        assert!(clash(&copy("/s/a", "/d"), &copy("/d/a", "/e")), "copying what is being written");
        assert!(clash(&copy("/s/a", "/d"), &rename("/s/a/x", "/s/a/y")), "inside a tree being read");
        assert!(clash(&copy("/s/a", "/d"), &rename("/d", "/f")), "the destination folder itself");
        assert!(!clash(&copy("/s/a", "/d"), &rename("/d/x", "/d/y")), "a neighbour in the destination");
        assert!(!clash(&copy("/s/a", "/d"), &rename("/s/ab", "/s/ac")), "a name prefix is no parent");
        let made = Claims::of(&JobKind::Create { path: "/d".into(), kind: CreateKind::Dir });
        assert!(clash(&made, &copy("/s/a", "/d")), "the folder first, then the copy into it");
    }

    #[test]
    fn remote_paths_clash_per_server() {
        assert!(clash(&copy("sftp://h/a", "/d"), &rename("sftp://h/a", "sftp://h/b")));
        assert!(!clash(&copy("sftp://h/a", "/d"), &rename("sftp://other/a", "sftp://other/b")));
        assert!(clash(&copy("/s/a", "sftp://h/d"), &copy("/t/a", "sftp://h/d")));
        assert!(!clash(&copy("/s/a", "sftp://h/d"), &copy("/t/b", "sftp://h/d")));
    }

    #[test]
    fn thousands_of_items_check_quickly() {
        let many = |from: &str| {
            Claims::of(&JobKind::Copy {
                sources: (0..5000).map(|i| PathBuf::from(format!("{from}/{from}{i}"))).collect(),
                dest_dir: "/shared".into(),
                rename_to: None,
            })
        };
        let (a, b) = (many("/x"), many("/y"));
        let t = std::time::Instant::now();
        assert!(!clash(&a, &b));
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
    }
}
