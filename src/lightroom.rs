//! Keep a Lightroom Classic catalog pointing at files siftshot moves.
//!
//! Lightroom stores each photo as `AgLibraryFile` (name) → `AgLibraryFolder`
//! (path relative to a root) → `AgLibraryRootFolder` (absolute path, forward
//! slashes, trailing slash). Moving files outside Lightroom marks them missing;
//! [`relink`] rewrites those three tables in one transaction so every photo,
//! with its edits, ratings, keywords and collections, is found at its new path.
//!
//! Safety: refuses to run while Lightroom has the catalog open (`.lrcat.lock`),
//! backs the catalog up first, and verifies every relinked path afterwards.

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// "D:\\Photos\\Library" → "D:/Photos/Library/" (Lightroom's root format).
pub fn lr_dir(p: &Path) -> String {
    let mut s = p.to_string_lossy().replace('\\', "/");
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}

fn key(dir: &str, name: &str) -> String {
    format!("{}{}", dir, name).to_lowercase()
}

pub struct Catalog {
    pub path: PathBuf,
    conn: Connection,
    /// lower(absolute folder + file name) → file id_local
    files: HashMap<String, i64>,
}

#[derive(Debug, Default)]
pub struct RelinkReport {
    pub relinked: usize,
    pub not_in_catalog: usize,
    pub new_folders: usize,
    pub new_roots: usize,
    pub backup: Option<PathBuf>,
}

pub fn lock_file(catalog: &Path) -> PathBuf {
    let mut s = catalog.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

impl Catalog {
    /// Open read-only (for dry runs and counting).
    pub fn open_read_only(path: &Path) -> Result<Catalog> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {}", path.display()))?;
        Self::load(path, conn)
    }

    /// Open for writing. Fails if Lightroom has it open.
    pub fn open_for_relink(path: &Path) -> Result<Catalog> {
        if lock_file(path).exists() {
            bail!("Lightroom has this catalog open ({} exists). Quit Lightroom first.", lock_file(path).display());
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::load(path, conn)
    }

    fn load(path: &Path, conn: Connection) -> Result<Catalog> {
        let mut files = HashMap::new();
        {
            let mut st = conn.prepare(
                "SELECT f.id_local, r.absolutePath || fo.pathFromRoot, f.idx_filename
                 FROM AgLibraryFile f
                 JOIN AgLibraryFolder fo ON f.folder = fo.id_local
                 JOIN AgLibraryRootFolder r ON fo.rootFolder = r.id_local",
            )?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (id, dir, name) = row?;
                files.insert(key(&dir, &name), id);
            }
        }
        Ok(Catalog { path: path.to_path_buf(), conn, files })
    }

    /// Root folders to relink `files` under: the catalog's own roots that hold them, else each
    /// file's folder (a new root, as Lightroom adds when importing from there).
    pub fn roots_for<'a>(&self, files: impl Iterator<Item = &'a Path>) -> Vec<PathBuf> {
        let existing: Vec<String> = self
            .conn
            .prepare("SELECT absolutePath FROM AgLibraryRootFolder")
            .and_then(|mut st| st.query_map([], |r| r.get::<_, String>(0))?.collect())
            .unwrap_or_default();
        let mut out: Vec<PathBuf> = vec![];
        for f in files {
            let Some(dir) = f.parent() else { continue };
            let d = lr_dir(dir).to_lowercase();
            let root = existing
                .iter()
                .filter(|r| d.starts_with(&r.to_lowercase()))
                .max_by_key(|r| r.len())
                .map(|r| PathBuf::from(r.trim_end_matches('/')))
                .unwrap_or_else(|| dir.to_path_buf());
            if !out.contains(&root) {
                out.push(root);
            }
        }
        out
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Is this file (by absolute path) in the catalog?
    pub fn contains(&self, file: &Path) -> bool {
        self.lookup(file).is_some()
    }

    fn lookup(&self, file: &Path) -> Option<i64> {
        let dir = lr_dir(file.parent()?);
        let name = file.file_name()?.to_string_lossy();
        self.files.get(&key(&dir, &name)).copied()
    }

    /// Absolute path Lightroom currently has for a file id.
    fn path_of(&self, id: i64) -> Result<String> {
        Ok(self.conn.query_row(
            "SELECT r.absolutePath || fo.pathFromRoot || f.idx_filename FROM AgLibraryFile f
             JOIN AgLibraryFolder fo ON f.folder = fo.id_local JOIN AgLibraryRootFolder r ON fo.rootFolder = r.id_local
             WHERE f.id_local = ?1",
            [id],
            |r| r.get(0),
        )?)
    }
}

/// Copy the catalog next to itself before changing it.
pub fn backup(catalog: &Path) -> Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let stem = catalog.file_stem().unwrap_or_default().to_string_lossy();
    let dst = catalog.with_file_name(format!("{stem}.before-siftshot-{stamp}.lrcat"));
    std::fs::copy(catalog, &dst).with_context(|| format!("backing up catalog to {}", dst.display()))?;
    Ok(dst)
}

/// Point the catalog at moved files. `roots` are the destination roots siftshot owns
/// (library, exports); each moved file must land under one of them.
pub fn relink(cat: &mut Catalog, moves: &[(PathBuf, PathBuf)], roots: &[PathBuf]) -> Result<RelinkReport> {
    let mut report = RelinkReport::default();
    let tx = cat.conn.transaction()?;
    let mut next: i64 = tx
        .query_row("SELECT value FROM Adobe_variablesTable WHERE name = 'Adobe_entityIDCounter'", [], |r| r.get::<_, f64>(0))
        .optional()?
        .map(|v| v as i64)
        .unwrap_or(0);
    let max_id: i64 = tx.query_row(
        "SELECT max(m) FROM (SELECT max(id_local) m FROM AgLibraryFolder UNION ALL SELECT max(id_local) FROM AgLibraryRootFolder UNION ALL SELECT max(id_local) FROM AgLibraryFile)",
        [],
        |r| r.get(0),
    )?;
    next = next.max(max_id) + 1;
    let mut alloc = || {
        let id = next;
        next += 1;
        id
    };
    let uuid = || uuid::Uuid::new_v4().to_string().to_uppercase();

    // Roots (existing or new).
    let mut root_ids: Vec<(String, i64)> = vec![];
    for r in roots {
        let abs = lr_dir(r);
        let existing: Option<i64> = tx
            .query_row("SELECT id_local FROM AgLibraryRootFolder WHERE lower(absolutePath) = lower(?1)", [&abs], |r| r.get(0))
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                let id = alloc();
                let name = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                tx.execute(
                    "INSERT INTO AgLibraryRootFolder (id_local, id_global, absolutePath, name, relativePathFromCatalog) VALUES (?1, ?2, ?3, ?4, NULL)",
                    params![id, uuid(), abs, name],
                )?;
                report.new_roots += 1;
                id
            }
        };
        root_ids.push((abs, id));
    }

    let mut folders: HashMap<(i64, String), i64> = HashMap::new();
    let mut ensure_folder = |tx: &rusqlite::Transaction,
                             root: i64,
                             rel: &str,
                             report: &mut RelinkReport,
                             alloc: &mut dyn FnMut() -> i64|
     -> Result<i64> {
        // Lightroom keeps a row for every level: "", "2026/", "2026/2026-11-08/".
        let mut levels = vec![String::new()];
        let mut acc = String::new();
        for part in rel.split('/').filter(|p| !p.is_empty()) {
            acc.push_str(part);
            acc.push('/');
            levels.push(acc.clone());
        }
        let mut last = 0;
        for lvl in levels {
            if let Some(id) = folders.get(&(root, lvl.clone())) {
                last = *id;
                continue;
            }
            let existing: Option<i64> = tx
                .query_row("SELECT id_local FROM AgLibraryFolder WHERE rootFolder = ?1 AND pathFromRoot = ?2", params![root, lvl], |r| {
                    r.get(0)
                })
                .optional()?;
            let id = match existing {
                Some(id) => id,
                None => {
                    let id = alloc();
                    tx.execute(
                        "INSERT INTO AgLibraryFolder (id_local, id_global, parentId, pathFromRoot, rootFolder, visibility) VALUES (?1, ?2, NULL, ?3, ?4, NULL)",
                        params![id, uuid(), lvl, root],
                    )?;
                    report.new_folders += 1;
                    id
                }
            };
            folders.insert((root, lvl), id);
            last = id;
        }
        Ok(last)
    };

    let mut done: Vec<(i64, String)> = vec![];
    for (from, to) in moves {
        let Some(id) = cat_lookup(&cat.files, from) else {
            report.not_in_catalog += 1;
            continue;
        };
        let to_dir = lr_dir(to.parent().context("no parent")?);
        let Some((root_abs, root_id)) =
            root_ids.iter().filter(|(abs, _)| to_dir.to_lowercase().starts_with(&abs.to_lowercase())).max_by_key(|(abs, _)| abs.len())
        else {
            bail!("{} is not under a siftshot root", to.display());
        };
        let rel = &to_dir[root_abs.len()..];
        let folder = ensure_folder(&tx, *root_id, rel, &mut report, &mut alloc)?;
        let name = to.file_name().unwrap().to_string_lossy().into_owned();
        let (base, ext) = match name.rsplit_once('.') {
            Some((b, e)) => (b.to_string(), e.to_string()),
            None => (name.clone(), String::new()),
        };
        tx.execute(
            "UPDATE AgLibraryFile SET folder = ?1, baseName = ?2, extension = ?3, idx_filename = ?4, lc_idx_filename = ?5, lc_idx_filenameExtension = ?6 WHERE id_local = ?7",
            params![folder, base, ext, name, name.to_lowercase(), ext.to_lowercase(), id],
        )?;
        done.push((id, format!("{to_dir}{name}")));
    }
    tx.execute("UPDATE Adobe_variablesTable SET value = ?1 WHERE name = 'Adobe_entityIDCounter'", [next as f64])?;
    tx.commit()?;

    // Verify: every relinked file now resolves to exactly where it was moved.
    for (id, want) in &done {
        let got = cat.path_of(*id)?;
        if !got.eq_ignore_ascii_case(want) {
            bail!("catalog verification failed for file {id}: has {got}, expected {want}");
        }
    }
    let ok: String = cat.conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if ok != "ok" {
        bail!("catalog integrity check failed: {ok}");
    }
    report.relinked = done.len();
    Ok(report)
}

fn cat_lookup(files: &HashMap<String, i64>, file: &Path) -> Option<i64> {
    let dir = lr_dir(file.parent()?);
    let name = file.file_name()?.to_string_lossy();
    files.get(&key(&dir, &name)).copied()
}
