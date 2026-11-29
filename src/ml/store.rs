//! Embeddings per library, in SQLite, keyed by file and model.

use super::*;

// ---------- embedding store (per library, SQLite) ----------

pub struct Store {
    pub(super) conn: rusqlite::Connection,
    root: PathBuf,
}

/// A stored vector, only if it's whole and sane (a damaged row is re-embedded, never used).
fn decode(blob: &[u8]) -> Option<Vec<f32>> {
    if blob.len() != DIM * 4 {
        return None;
    }
    let v: Vec<f32> = blob.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    v.iter().all(|x| x.is_finite()).then_some(v)
}

pub(super) fn file_stamp(p: &Path) -> (i64, i64) {
    let md = std::fs::metadata(p).ok();
    let size = md.as_ref().map(|m| m.len() as i64).unwrap_or(0);
    let mt = md
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (size, mt)
}

/// Is this folder on a network share (or another filesystem where SQLite's WAL, which needs
/// memory shared between processes, isn't safe)?
#[cfg(windows)]
fn on_network(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    match p.components().next() {
        Some(Component::Prefix(pre)) => match pre.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
                let root: Vec<u16> = format!("{}:\\\0", d as char).encode_utf16().collect();
                // 4 = DRIVE_REMOTE (a mapped network drive).
                // SAFETY: `root` is a NUL-terminated UTF-16 path alive for the call.
                unsafe { GetDriveTypeW(root.as_ptr()) == 4 }
            }
            _ => false,
        },
        _ => false,
    }
}

#[cfg(target_os = "macos")]
fn on_network(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return false };
    // SAFETY: statfs is plain integers and arrays: all-zero is a valid value.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a NUL-terminated path and `st` a writable statfs, both alive for the call.
    if unsafe { libc::statfs(c.as_ptr(), &mut st) } != 0 {
        return false;
    }
    st.f_flags & libc::MNT_LOCAL as u32 == 0
}

#[cfg(all(unix, not(target_os = "macos")))]
fn on_network(p: &Path) -> bool {
    let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    // The filesystem of the longest mount point holding the path.
    mounts
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let (_, mnt, fs) = (it.next()?, it.next()?, it.next()?);
            Some((unescape_mount(mnt), fs))
        })
        .filter(|(mnt, _)| p.starts_with(mnt))
        .max_by_key(|(mnt, _)| mnt.len())
        .is_some_and(|(_, fs)| network_fs(fs))
}

#[cfg(not(any(windows, unix)))]
fn on_network(_: &Path) -> bool {
    false
}

/// `/proc/self/mounts` writes spaces, tabs, newlines and backslashes as `\ooo`.
#[cfg(all(unix, not(target_os = "macos")))]
fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 4 <= b.len()
            && let Some(v) = s.get(i + 1..i + 4).and_then(|o| u8::from_str_radix(o, 8).ok())
        {
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Network (or host-shared) filesystems, by their Linux type name.
#[cfg(all(unix, not(target_os = "macos")))]
fn network_fs(fs: &str) -> bool {
    matches!(
        fs,
        "nfs" | "nfs4" | "cifs" | "smb3" | "smbfs" | "ncpfs" | "afs" | "9p" | "drvfs" | "ceph" | "glusterfs" | "davfs" | "virtiofs"
    ) || fs.strip_prefix("fuse.").is_some_and(|f| ["sshfs", "rclone", "s3fs", "gvfsd-fuse", "davfs"].contains(&f))
}

/// A SQLite database in a library's state folder (`dir`). WAL lets the app read while an index run
/// writes, but needs shared memory that network shares don't provide: there, and wherever WAL
/// can't be turned on, a rollback journal.
pub(super) fn open_db(dir: &Path, name: &str) -> Result<rusqlite::Connection> {
    let conn = rusqlite::Connection::open(dir.join(name))?;
    let wal = !on_network(dir)
        && conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0)).is_ok_and(|m| m.eq_ignore_ascii_case("wal"));
    if !wal {
        conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get::<_, String>(0))?;
    }
    Ok(conn)
}

impl Store {
    pub fn open(library: &Path) -> Result<Store> {
        let dir = library.join(crate::library::STATE_DIR);
        std::fs::create_dir_all(&dir)?;
        let conn = open_db(&dir, "index.db")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS embeddings (rel TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, model TEXT, vec BLOB);
             CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
             INSERT OR IGNORE INTO meta (k, v) VALUES ('gen', '0');
             CREATE TRIGGER IF NOT EXISTS gen_insert AFTER INSERT ON embeddings BEGIN
               UPDATE meta SET v = CAST(v AS INTEGER) + 1 WHERE k = 'gen'; END;
             CREATE TRIGGER IF NOT EXISTS gen_update AFTER UPDATE ON embeddings BEGIN
               UPDATE meta SET v = CAST(v AS INTEGER) + 1 WHERE k = 'gen'; END;
             CREATE TRIGGER IF NOT EXISTS gen_delete AFTER DELETE ON embeddings BEGIN
               UPDATE meta SET v = CAST(v AS INTEGER) + 1 WHERE k = 'gen'; END;",
        )?;
        // This database's identity: a replaced database never matches an older search index file.
        conn.execute("INSERT OR IGNORE INTO meta (k, v) VALUES ('id', ?1)", [uuid::Uuid::new_v4().to_string()])?;
        // DNGs used to be embedded from their raw (camera-colour) data; redo them from the developed image.
        if conn.query_row("SELECT v FROM meta WHERE k = 'dng-developed'", [], |r| r.get::<_, String>(0)).is_err() {
            conn.execute("DELETE FROM embeddings WHERE lower(rel) LIKE '%.dng'", [])?;
            conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('dng-developed', '1')", [])?;
        }
        Ok(Store { conn, root: library.to_path_buf() })
    }

    /// The file's key: its path inside the library with `/` separators. Only Windows paths are
    /// converted (on macOS and Linux a backslash is an ordinary file name character).
    fn rel(&self, p: &Path) -> String {
        let r = p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy();
        if cfg!(windows) { r.replace('\\', "/") } else { r.into_owned() }
    }

    /// The stored row for this file as it is now (same size and mtime, this model): an empty
    /// blob marks a file that failed to decode.
    fn row(&self, p: &Path) -> Option<Vec<u8>> {
        let (size, mt) = file_stamp(p);
        self.conn
            .query_row(
                "SELECT vec FROM embeddings WHERE rel = ?1 AND size = ?2 AND mtime = ?3 AND model = ?4",
                rusqlite::params![self.rel(p), size, mt, EMBED_VERSION],
                |r| r.get(0),
            )
            .ok()
    }

    /// Cached embedding if the file hasn't changed (None for a file that couldn't be decoded).
    pub fn get(&self, p: &Path) -> Option<Vec<f32>> {
        decode(&self.row(p)?)
    }

    /// The stored vector for a library-relative path, whatever the file's state now (search
    /// results, offline drives).
    pub fn vector(&self, rel: &str) -> Option<Vec<f32>> {
        let b: Vec<u8> = self
            .conn
            .query_row("SELECT vec FROM embeddings WHERE rel = ?1 AND model = ?2", rusqlite::params![rel, EMBED_VERSION], |r| r.get(0))
            .ok()?;
        decode(&b)
    }

    /// Nothing left to do for this file as it is now: embedded, or known not to decode (tried
    /// again once the file changes). A damaged row isn't done.
    pub fn done(&self, p: &Path) -> bool {
        self.row(p).is_some_and(|b| b.is_empty() || decode(&b).is_some())
    }

    pub fn put(&self, p: &Path, v: &[f32]) -> Result<()> {
        if v.len() != DIM || !v.iter().all(|x| x.is_finite()) {
            return Ok(()); // a failed inference: leave it to be retried
        }
        let blob: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.put_blob(p, &blob)
    }

    /// The file couldn't be decoded: remember that (an empty vector) so it isn't retried on
    /// every run; a changed file (size or mtime) is tried again.
    pub fn put_failed(&self, p: &Path) -> Result<()> {
        self.put_blob(p, &[])
    }

    fn put_blob(&self, p: &Path, blob: &[u8]) -> Result<()> {
        let (size, mt) = file_stamp(p);
        self.conn.execute(
            "INSERT OR REPLACE INTO embeddings (rel, size, mtime, model, vec) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![self.rel(p), size, mt, EMBED_VERSION, blob],
        )?;
        Ok(())
    }

    /// A batch of results in one transaction: a vector, or a failure marker for None.
    pub fn put_batch(&self, paths: &[PathBuf], vecs: Vec<Option<Vec<f32>>>) -> Result<()> {
        // Rolled back on drop if anything fails, so the connection never stays mid-transaction.
        let tx = self.conn.unchecked_transaction()?;
        for (p, v) in paths.iter().zip(vecs) {
            match v {
                Some(v) => self.put(p, &v)?,
                None => self.put_failed(p)?,
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every cached embedding: (relpath, vector). Failure markers and damaged rows are skipped.
    pub fn all(&self) -> Vec<(String, Vec<f32>)> {
        let Ok(mut st) = self.conn.prepare("SELECT rel, vec FROM embeddings WHERE model = ?1 AND length(vec) > 0") else { return vec![] };
        st.query_map([EMBED_VERSION], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map(|rows| rows.flatten().filter_map(|(rel, b)| Some((rel, decode(&b)?))).collect())
            .unwrap_or_default()
    }

    /// Forget embeddings of files no longer in the library (deleted, freed after a sync) and
    /// those from another model build. Only while the library is actually there, so an
    /// unplugged drive never empties the index. All or nothing.
    pub fn prune(&self) -> Result<usize> {
        if !self.root.join(crate::library::STATE_DIR).is_dir() {
            return Ok(0);
        }
        let rels: Vec<String> = {
            let mut st = self.conn.prepare("SELECT rel FROM embeddings WHERE model = ?1")?;
            st.query_map([EMBED_VERSION], |r| r.get(0))?.flatten().collect()
        };
        let gone: Vec<&String> = rels.iter().filter(|r| !self.root.join(r.as_str()).exists()).collect();
        // Rolled back on drop if a DELETE fails, so the connection never stays mid-transaction.
        let tx = self.conn.unchecked_transaction()?;
        let mut n = tx.execute("DELETE FROM embeddings WHERE model IS NOT ?1", [EMBED_VERSION])?;
        for r in &gone {
            n += tx.execute("DELETE FROM embeddings WHERE rel = ?1", [r])?;
        }
        tx.commit()?;
        Ok(n)
    }

    /// A folder was renamed: keep its embeddings (paths are stored relative to the library).
    /// Rows already under the new name (left by an earlier folder there) are replaced.
    pub fn rename_prefix(&self, from_rel: &str, to_rel: &str) -> Result<usize> {
        let n = self.conn.execute(
            "UPDATE OR REPLACE embeddings SET rel = ?2 || substr(rel, length(?1) + 1) WHERE substr(rel, 1, length(?1)) = ?1",
            rusqlite::params![format!("{from_rel}/"), format!("{to_rel}/")],
        )?;
        Ok(n)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    // ---------- the photo-state registry's side (`photo_state::AiIndex`) ----------

    /// Every file with a row.
    pub fn rels(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT rel FROM embeddings")?;
        Ok(st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Rows follow their files (`old → new`, applied together, so swaps work); a row already at a
    /// new path is replaced. A moved row whose file is there with the stored size takes the file's
    /// time now (a move or copy doesn't change content), so it isn't embedded again.
    pub fn rekey(&self, pairs: &[(String, String)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (old, new) in pairs {
            tx.execute("UPDATE embeddings SET rel = char(1) || ?2 WHERE rel = ?1", rusqlite::params![old, new])?;
        }
        for (_, new) in pairs {
            tx.execute("DELETE FROM embeddings WHERE rel = ?1", [new])?;
            tx.execute("UPDATE embeddings SET rel = ?1 WHERE rel = char(1) || ?1", [new])?;
            let (size, mt) = file_stamp(&self.root.join(new));
            tx.execute("UPDATE embeddings SET mtime = ?3 WHERE rel = ?1 AND size = ?2", rusqlite::params![new, size, mt])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn forget(&self, rels: &[String]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for r in rels {
            tx.execute("DELETE FROM embeddings WHERE rel = ?1", [r])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A file's stored vector as it travels: (model, vector bytes), only a whole one.
    pub fn export_row(&self, rel: &str) -> Option<(String, Vec<u8>)> {
        let (model, blob): (String, Vec<u8>) =
            self.conn.query_row("SELECT model, vec FROM embeddings WHERE rel = ?1", [rel], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
        (model == EMBED_VERSION && decode(&blob).is_some()).then_some((model, blob))
    }

    /// Take in a vector that travelled with its file (now at `rel`): only for this model build, a
    /// whole vector, and when this library has no row for it yet. Returns whether it was added.
    pub fn import_row(&self, rel: &str, model: &str, blob: &[u8]) -> Result<bool> {
        if model != EMBED_VERSION || decode(blob).is_none() {
            return Ok(false);
        }
        let (size, mt) = file_stamp(&self.root.join(rel));
        Ok(self.conn.execute(
            "INSERT OR IGNORE INTO embeddings (rel, size, mtime, model, vec) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![rel, size, mt, model, blob],
        )? > 0)
    }

    /// Shots with a usable embedding from this model.
    pub fn count(&self) -> usize {
        self.conn
            .query_row(
                "SELECT count(*) FROM embeddings WHERE model = ?1 AND length(vec) = ?2",
                rusqlite::params![EMBED_VERSION, (DIM * 4) as i64],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize) -> Vec<f32> {
        let mut v = vec![0f32; DIM];
        v[i] = 1.0;
        v
    }

    fn lib() -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        (d, s)
    }

    fn file(d: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn raw_row(s: &Store, rel: &str, model: &str, blob: &[u8]) {
        s.conn
            .execute(
                "INSERT OR REPLACE INTO embeddings (rel, size, mtime, model, vec) VALUES (?1, 0, 0, ?2, ?3)",
                rusqlite::params![rel, model, blob],
            )
            .unwrap();
    }

    #[test]
    fn failure_rows_are_done_but_never_vectors() {
        let (d, s) = lib();
        let good = file(d.path(), "day/a.jpg", b"good");
        let bad = file(d.path(), "day/b.jpg", b"broken");
        s.put_batch(&[good.clone(), bad.clone()], vec![Some(unit(0)), None]).unwrap();
        assert!(s.done(&good) && s.done(&bad));
        assert_eq!(s.get(&good), Some(unit(0)));
        assert_eq!(s.get(&bad), None);
        assert_eq!(s.count(), 1);
        assert_eq!(s.all().len(), 1);
        assert_eq!(s.all()[0].0, "day/a.jpg");
        // The broken file changes (re-copied, fixed): it's tried again.
        std::fs::write(&bad, b"fixed and longer").unwrap();
        assert!(!s.done(&bad));
        // A damaged row isn't done.
        raw_row(&s, "day/c.jpg", EMBED_VERSION, &[1, 2, 3]);
        let c = file(d.path(), "day/c.jpg", b"");
        s.conn.execute("UPDATE embeddings SET mtime = ?1 WHERE rel = 'day/c.jpg'", [file_stamp(&c).1]).unwrap();
        assert!(!s.done(&c));
    }

    #[test]
    fn count_and_prune_only_keep_this_model() {
        let (d, s) = lib();
        let a = file(d.path(), "day/a.jpg", b"a");
        s.put(&a, &unit(1)).unwrap();
        raw_row(&s, "day/old.jpg", "some-older-model.onnx", &vec![0u8; DIM * 4]);
        raw_row(&s, "day/a2.jpg", "some-older-model.onnx", &vec![0u8; DIM * 4]);
        file(d.path(), "day/a2.jpg", b"still here");
        assert_eq!(s.count(), 1);
        raw_row(&s, "day/missing.jpg", EMBED_VERSION, &vec![0u8; DIM * 4]);
        assert_eq!(s.prune().unwrap(), 3);
        let left: i64 = s.conn.query_row("SELECT count(*) FROM embeddings", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 1);
        assert_eq!(s.count(), 1);
    }

    #[test]
    fn failed_prune_leaves_no_open_transaction() {
        let (_d, s) = lib();
        raw_row(&s, "day/missing.jpg", EMBED_VERSION, &vec![0u8; DIM * 4]);
        s.conn.execute_batch("CREATE TEMP TRIGGER no_delete BEFORE DELETE ON embeddings BEGIN SELECT RAISE(ABORT, 'nope'); END;").unwrap();
        assert!(s.prune().is_err());
        assert!(s.conn.is_autocommit(), "prune left a transaction open");
        // Later writes and a later prune still work.
        s.put_batch(&[], vec![]).unwrap();
        s.conn.execute_batch("DROP TRIGGER no_delete").unwrap();
        assert_eq!(s.prune().unwrap(), 1);
    }

    #[test]
    fn rename_prefix_replaces_rows_already_at_the_target() {
        let (d, s) = lib();
        let a = file(d.path(), "2026-01-01/a.jpg", b"a");
        let b = file(d.path(), "2026-01-01/b.jpg", b"b");
        s.put(&a, &unit(2)).unwrap();
        s.put(&b, &unit(3)).unwrap();
        // A stale row from an earlier folder under the new name.
        raw_row(&s, "2026-01-01 Beach/a.jpg", EMBED_VERSION, &vec![0u8; DIM * 4]);
        assert_eq!(s.rename_prefix("2026-01-01", "2026-01-01 Beach").unwrap(), 2);
        std::fs::rename(d.path().join("2026-01-01"), d.path().join("2026-01-01 Beach")).unwrap();
        let a2 = d.path().join("2026-01-01 Beach/a.jpg");
        assert_eq!(s.get(&a2), Some(unit(2)));
        let total: i64 = s.conn.query_row("SELECT count(*) FROM embeddings", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 2);
    }

    #[cfg(unix)]
    #[test]
    fn backslash_is_a_file_name_character_on_unix() {
        let (d, s) = lib();
        let p = file(d.path(), "day/a\\b.jpg", b"x");
        s.put(&p, &unit(4)).unwrap();
        assert_eq!(s.prune().unwrap(), 0);
        assert!(s.done(&p));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn mount_names_unescaped() {
        assert_eq!(unescape_mount("/mnt/My\\040Share"), "/mnt/My Share");
        assert!(network_fs("cifs") && network_fs("fuse.sshfs") && !network_fs("ext4") && !network_fs("fuseblk"));
    }
}
