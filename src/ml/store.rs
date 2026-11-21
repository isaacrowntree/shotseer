//! Embeddings per library, in SQLite, keyed by file and model.

use super::*;

// ---------- embedding store (per library, SQLite) ----------

pub struct Store {
    pub(super) conn: rusqlite::Connection,
    root: PathBuf,
}

fn file_stamp(p: &Path) -> (i64, i64) {
    let md = std::fs::metadata(p).ok();
    let size = md.as_ref().map(|m| m.len() as i64).unwrap_or(0);
    let mt = md
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    (size, mt)
}

impl Store {
    pub fn open(library: &Path) -> Result<Store> {
        let dir = library.join(crate::library::STATE_DIR);
        std::fs::create_dir_all(&dir)?;
        let conn = rusqlite::Connection::open(dir.join("index.db"))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS embeddings (rel TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, model TEXT, vec BLOB);
             CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);",
        )?;
        // DNGs used to be embedded from their raw (camera-colour) data; redo them from the developed image.
        if conn.query_row("SELECT v FROM meta WHERE k = 'dng-developed'", [], |r| r.get::<_, String>(0)).is_err() {
            conn.execute("DELETE FROM embeddings WHERE lower(rel) LIKE '%.dng'", [])?;
            conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('dng-developed', '1')", [])?;
        }
        Ok(Store { conn, root: library.to_path_buf() })
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }

    /// Cached embedding if the file hasn't changed.
    pub fn get(&self, p: &Path) -> Option<Vec<f32>> {
        let (size, mt) = file_stamp(p);
        let blob: Vec<u8> = self
            .conn
            .query_row(
                "SELECT vec FROM embeddings WHERE rel = ?1 AND size = ?2 AND mtime = ?3",
                rusqlite::params![self.rel(p), size, mt],
                |r| r.get(0),
            )
            .ok()?;
        Some(blob.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    }

    pub fn put(&self, p: &Path, v: &[f32]) -> Result<()> {
        let (size, mt) = file_stamp(p);
        let blob: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.conn.execute(
            "INSERT OR REPLACE INTO embeddings (rel, size, mtime, model, vec) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![self.rel(p), size, mt, MODEL_FILE, blob],
        )?;
        Ok(())
    }

    /// Every cached embedding: (relpath, vector).
    pub fn all(&self) -> Vec<(String, Vec<f32>)> {
        let mut st = match self.conn.prepare("SELECT rel, vec FROM embeddings") {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map(|rows| {
                rows.flatten()
                    .map(|(rel, b)| (rel, b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A folder was renamed: keep its embeddings (paths are stored relative to the library).
    pub fn rename_prefix(&self, from_rel: &str, to_rel: &str) -> Result<usize> {
        let n = self.conn.execute(
            "UPDATE embeddings SET rel = ?2 || substr(rel, length(?1) + 1) WHERE substr(rel, 1, length(?1)) = ?1",
            rusqlite::params![format!("{from_rel}/"), format!("{to_rel}/")],
        )?;
        Ok(n)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn count(&self) -> usize {
        self.conn.query_row("SELECT count(*) FROM embeddings", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize
    }
}
