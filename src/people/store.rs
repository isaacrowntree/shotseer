//! People per library, in SQLite (`<library>/.shotseer/people.db`, beside the AI index): the
//! faces found in each photo (box, the aligned crop, the identity vector and which model made
//! it), the persons they're grouped into, and the user's corrections. Photos are only read.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The database's layout: a different one is rebuilt from scratch (ADR 0001).
const SCHEMA: &str = "people-1";
pub const DB: &str = "people.db";

pub struct Store {
    pub(super) conn: rusqlite::Connection,
    root: PathBuf,
}

/// A face as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceRow {
    pub id: i64,
    pub rel: String,
    /// Box as fractions of the upright picture.
    pub rect: [f32; 4],
    /// Inter-ocular distance in the analysed pixels, and detector confidence: the face's quality.
    pub eye_px: f32,
    pub score: f32,
    pub model: String,
    pub vec: Option<Vec<f32>>,
    pub person: Option<i64>,
    /// Put there by the user (merge, move, name): kept through re-clustering.
    pub pinned: bool,
}

impl FaceRow {
    /// How good a face this is for showing and for seeding a person.
    pub fn quality(&self) -> f32 {
        self.eye_px.min(80.0) * self.score
    }
}

/// One photo's faces as they travel to another library (`photo_state::People`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhotoFaces {
    pub detector: String,
    pub faces: Vec<TravellingFace>,
}

/// A face as it travels: no ids (they're this library's), the person by name.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TravellingFace {
    pub rect: [f32; 4],
    pub eye_px: f32,
    pub score: f32,
    #[serde(with = "crate::photo_state::b64")]
    pub crop: Vec<u8>,
    pub model: String,
    #[serde(with = "crate::photo_state::b64")]
    pub vec: Vec<u8>,
    /// The person's name, when they have one.
    pub person: Option<String>,
    pub pinned: bool,
}

/// A new face to store.
pub struct NewFace {
    pub rect: [f32; 4],
    pub eye_px: f32,
    pub score: f32,
    /// The aligned 112×112 crop, JPEG.
    pub crop: Vec<u8>,
    pub vec: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PersonRow {
    pub id: i64,
    pub name: Option<String>,
    pub hidden: bool,
    pub cover: Option<i64>,
}

pub(super) fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

pub(super) fn unblob(b: &[u8]) -> Option<Vec<f32>> {
    if b.is_empty() || !b.len().is_multiple_of(4) {
        return None;
    }
    let v: Vec<f32> = b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    v.iter().all(|x| x.is_finite()).then_some(v)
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

fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    let i = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    i / (a[2] * a[3] + b[2] * b[3] - i).max(1e-9)
}

const FACE_COLS: &str = "id, rel, x, y, w, h, eye_px, score, model, vec, person, pinned";

fn face_row(r: &rusqlite::Row) -> rusqlite::Result<FaceRow> {
    Ok(FaceRow {
        id: r.get(0)?,
        rel: r.get(1)?,
        rect: [r.get::<_, f64>(2)? as f32, r.get::<_, f64>(3)? as f32, r.get::<_, f64>(4)? as f32, r.get::<_, f64>(5)? as f32],
        eye_px: r.get::<_, f64>(6)? as f32,
        score: r.get::<_, f64>(7)? as f32,
        model: r.get(8)?,
        vec: r.get::<_, Option<Vec<u8>>>(9)?.and_then(|b| unblob(&b)),
        person: r.get(10)?,
        pinned: r.get::<_, i64>(11)? != 0,
    })
}

impl Store {
    pub fn path(library: &Path) -> PathBuf {
        library.join(crate::library::STATE_DIR).join(DB)
    }

    pub fn open(library: &Path) -> Result<Store> {
        let dir = library.join(crate::library::STATE_DIR);
        std::fs::create_dir_all(&dir)?;
        let conn = rusqlite::Connection::open(dir.join(DB))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        let _ = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0));
        conn.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);")?;
        let schema: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0)).optional()?;
        if schema.as_deref() != Some(SCHEMA) {
            conn.execute_batch(
                "DROP TABLE IF EXISTS not_person; DROP TABLE IF EXISTS faces; DROP TABLE IF EXISTS persons; DROP TABLE IF EXISTS photos;
                 CREATE TABLE photos (rel TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, detector TEXT);
                 CREATE TABLE persons (id INTEGER PRIMARY KEY, name TEXT, hidden INTEGER NOT NULL DEFAULT 0, cover INTEGER);
                 CREATE TABLE faces (id INTEGER PRIMARY KEY, rel TEXT NOT NULL, x REAL, y REAL, w REAL, h REAL, eye_px REAL,
                     score REAL, crop BLOB, model TEXT NOT NULL, vec BLOB,
                     person INTEGER REFERENCES persons(id) ON DELETE SET NULL, pinned INTEGER NOT NULL DEFAULT 0);
                 CREATE INDEX faces_rel ON faces(rel);
                 CREATE INDEX faces_person ON faces(person);
                 CREATE TABLE not_person (face INTEGER REFERENCES faces(id) ON DELETE CASCADE,
                     person INTEGER REFERENCES persons(id) ON DELETE CASCADE, PRIMARY KEY (face, person));",
            )?;
            conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('schema', ?1)", [SCHEMA])?;
        }
        Ok(Store { conn, root: library.to_path_buf() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn rel(&self, p: &Path) -> String {
        let r = p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy();
        if cfg!(windows) { r.replace('\\', "/") } else { r.into_owned() }
    }

    /// A stored (library-relative, `/`-separated) path as a path on this computer.
    pub fn abs(&self, rel: &str) -> PathBuf {
        abs(&self.root, rel)
    }

    /// This photo, as it is now, has been looked at for faces.
    pub fn done(&self, p: &Path) -> bool {
        let (size, mt) = file_stamp(p);
        self.conn
            .query_row("SELECT 1 FROM photos WHERE rel = ?1 AND size = ?2 AND mtime = ?3", params![self.rel(p), size, mt], |_| Ok(()))
            .is_ok()
    }

    /// Record a photo's faces (replacing what was there: a changed photo is looked at again).
    /// Faces that were already there (same place) keep their person and the user's corrections.
    pub fn put_photo(&self, p: &Path, detector: &str, model: &str, faces: Vec<NewFace>) -> Result<Vec<i64>> {
        let rel = self.rel(p);
        let (size, mt) = file_stamp(p);
        let tx = self.conn.unchecked_transaction()?;
        let old: Vec<FaceRow> = {
            let mut st = tx.prepare(&format!("SELECT {FACE_COLS} FROM faces WHERE rel = ?1"))?;
            st.query_map([&rel], face_row)?.collect::<rusqlite::Result<_>>()?
        };
        let mut ids = Vec::new();
        for f in faces {
            let carried =
                old.iter().filter(|o| iou(&o.rect, &f.rect) >= 0.5).max_by(|a, b| iou(&a.rect, &f.rect).total_cmp(&iou(&b.rect, &f.rect)));
            tx.execute(
                "INSERT INTO faces (rel, x, y, w, h, eye_px, score, crop, model, vec, person, pinned) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    rel,
                    f.rect[0] as f64,
                    f.rect[1] as f64,
                    f.rect[2] as f64,
                    f.rect[3] as f64,
                    f.eye_px as f64,
                    f.score as f64,
                    f.crop,
                    model,
                    blob(&f.vec),
                    carried.and_then(|o| o.person),
                    carried.is_some_and(|o| o.pinned) as i64
                ],
            )?;
            let id = tx.last_insert_rowid();
            if let Some(o) = carried {
                tx.execute(
                    "INSERT OR IGNORE INTO not_person (face, person) SELECT ?1, person FROM not_person WHERE face = ?2",
                    params![id, o.id],
                )?;
                tx.execute("UPDATE persons SET cover = ?1 WHERE cover = ?2", params![id, o.id])?;
            }
            ids.push(id);
        }
        for o in &old {
            tx.execute("DELETE FROM faces WHERE id = ?1", [o.id])?;
        }
        tx.execute("INSERT OR REPLACE INTO photos (rel, size, mtime, detector) VALUES (?1, ?2, ?3, ?4)", params![rel, size, mt, detector])?;
        tx.commit()?;
        Ok(ids)
    }

    pub fn faces(&self) -> Result<Vec<FaceRow>> {
        let mut st = self.conn.prepare(&format!("SELECT {FACE_COLS} FROM faces ORDER BY id"))?;
        Ok(st.query_map([], face_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn face(&self, id: i64) -> Result<Option<FaceRow>> {
        Ok(self.conn.query_row(&format!("SELECT {FACE_COLS} FROM faces WHERE id = ?1"), [id], face_row).optional()?)
    }

    pub fn crop(&self, face: i64) -> Option<Vec<u8>> {
        self.conn.query_row("SELECT crop FROM faces WHERE id = ?1", [face], |r| r.get(0)).ok()
    }

    /// Faces whose vector came from another model (or none): (id, crop JPEG).
    pub fn stale(&self, model: &str) -> Result<Vec<(i64, Vec<u8>)>> {
        let mut st = self.conn.prepare("SELECT id, crop FROM faces WHERE model IS NOT ?1 OR vec IS NULL")?;
        Ok(st.query_map([model], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_vecs(&self, model: &str, rows: &[(i64, Vec<f32>)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (id, v) in rows {
            tx.execute("UPDATE faces SET vec = ?1, model = ?2 WHERE id = ?3", params![blob(v), model, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Assign faces to persons (None: no person), in one transaction.
    pub fn set_persons(&self, rows: &[(i64, Option<i64>)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (id, p) in rows {
            tx.execute("UPDATE faces SET person = ?1 WHERE id = ?2", params![p, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn new_person(&self) -> Result<i64> {
        self.conn.execute("INSERT INTO persons (name) VALUES (NULL)", [])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Make sure a person row exists with this id (re-clustering reuses old ids to keep names).
    pub fn ensure_person(&self, id: i64) -> Result<()> {
        self.conn.execute("INSERT OR IGNORE INTO persons (id) VALUES (?1)", [id])?;
        Ok(())
    }

    pub fn persons(&self) -> Result<Vec<PersonRow>> {
        let mut st = self.conn.prepare("SELECT id, name, hidden, cover FROM persons ORDER BY id")?;
        Ok(st
            .query_map([], |r| Ok(PersonRow { id: r.get(0)?, name: r.get(1)?, hidden: r.get::<_, i64>(2)? != 0, cover: r.get(3)? }))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn person(&self, id: i64) -> Result<Option<PersonRow>> {
        Ok(self
            .conn
            .query_row("SELECT id, name, hidden, cover FROM persons WHERE id = ?1", [id], |r| {
                Ok(PersonRow { id: r.get(0)?, name: r.get(1)?, hidden: r.get::<_, i64>(2)? != 0, cover: r.get(3)? })
            })
            .optional()?)
    }

    /// Faces the user said aren't this person: face id → persons.
    pub fn rejections(&self) -> Result<HashMap<i64, Vec<i64>>> {
        let mut st = self.conn.prepare("SELECT face, person FROM not_person")?;
        let mut m: HashMap<i64, Vec<i64>> = HashMap::new();
        for r in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (f, p) = r?;
            m.entry(f).or_default().push(p);
        }
        Ok(m)
    }

    pub fn rename(&self, person: i64, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        self.conn.execute("UPDATE persons SET name = ?1 WHERE id = ?2", params![name, person])?;
        // Naming someone confirms who they are: their faces stay with them through re-clustering.
        if name.is_some() {
            self.conn.execute("UPDATE faces SET pinned = 1 WHERE person = ?1", [person])?;
        }
        Ok(())
    }

    pub fn set_hidden(&self, person: i64, hidden: bool) -> Result<()> {
        self.conn.execute("UPDATE persons SET hidden = ?1 WHERE id = ?2", params![hidden as i64, person])?;
        Ok(())
    }

    pub fn set_cover(&self, person: i64, face: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE persons SET cover = ?1 WHERE id = ?2 AND EXISTS (SELECT 1 FROM faces WHERE id = ?1 AND person = ?2)",
            params![face, person],
        )?;
        Ok(())
    }

    /// Merge `from` persons into `into`: their faces move (pinned), their "not this person"
    /// marks follow, and a name is kept if `into` has none.
    pub fn merge(&self, into: i64, from: &[i64]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for &p in from.iter().filter(|&&p| p != into) {
            tx.execute("UPDATE faces SET person = ?1, pinned = 1 WHERE person = ?2", params![into, p])?;
            tx.execute("UPDATE OR IGNORE not_person SET person = ?1 WHERE person = ?2", params![into, p])?;
            tx.execute(
                "UPDATE persons SET name = (SELECT name FROM persons WHERE id = ?2) WHERE id = ?1 AND name IS NULL",
                params![into, p],
            )?;
            tx.execute("DELETE FROM persons WHERE id = ?1", [p])?;
        }
        tx.execute("UPDATE faces SET pinned = 1 WHERE person = ?1", [into])?;
        tx.commit()?;
        Ok(())
    }

    /// Move faces to a new person of their own (split); returns its id.
    pub fn split(&self, faces: &[i64]) -> Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("INSERT INTO persons (name) VALUES (NULL)", [])?;
        let id = tx.last_insert_rowid();
        for f in faces {
            // The faces aren't whoever they were with before.
            tx.execute(
                "INSERT OR IGNORE INTO not_person (face, person) SELECT id, person FROM faces WHERE id = ?1 AND person IS NOT NULL",
                [f],
            )?;
            tx.execute("UPDATE faces SET person = ?1, pinned = 1 WHERE id = ?2", params![id, f])?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// "Not this person": the faces leave the person and never join it again.
    pub fn not_person(&self, person: i64, faces: &[i64]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for f in faces {
            tx.execute("INSERT OR IGNORE INTO not_person (face, person) VALUES (?1, ?2)", params![f, person])?;
            tx.execute("UPDATE faces SET person = NULL, pinned = 0 WHERE id = ?1 AND person = ?2", params![f, person])?;
        }
        tx.execute("UPDATE persons SET cover = NULL WHERE id = ?1 AND cover IN (SELECT face FROM not_person WHERE person = ?1)", [person])?;
        tx.commit()?;
        Ok(())
    }

    /// Delete persons left without faces and without a name (a named person with no faces left
    /// is kept: names are the user's).
    pub fn drop_empty(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM persons WHERE name IS NULL AND id NOT IN (SELECT DISTINCT person FROM faces WHERE person IS NOT NULL)",
            [],
        )?)
    }

    /// Forget a person: their name, their grouping and their faces (vectors and crops) are
    /// deleted. The photos stay looked-at, so those faces aren't found again unless a photo changes.
    pub fn forget_person(&self, person: i64) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let n = tx.execute("DELETE FROM faces WHERE person = ?1", [person])?;
        tx.execute("DELETE FROM persons WHERE id = ?1", [person])?;
        tx.commit()?;
        Ok(n)
    }

    /// Forget photos no longer in the library (only while the library is there, so an unplugged
    /// drive never empties it).
    pub fn prune(&self) -> Result<usize> {
        if !self.root.join(crate::library::STATE_DIR).is_dir() {
            return Ok(0);
        }
        let rels: Vec<String> = {
            let mut st = self.conn.prepare("SELECT rel FROM photos")?;
            st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let tx = self.conn.unchecked_transaction()?;
        let mut n = 0;
        for r in rels.iter().filter(|r| !self.abs(r).exists()) {
            tx.execute("DELETE FROM faces WHERE rel = ?1", [r])?;
            n += tx.execute("DELETE FROM photos WHERE rel = ?1", [r])?;
        }
        tx.commit()?;
        Ok(n)
    }

    /// A folder was renamed: its faces follow.
    pub fn rename_prefix(&self, from_rel: &str, to_rel: &str) -> Result<usize> {
        let (f, t) = (format!("{from_rel}/"), format!("{to_rel}/"));
        let tx = self.conn.unchecked_transaction()?;
        let n =
            tx.execute("UPDATE faces SET rel = ?2 || substr(rel, length(?1) + 1) WHERE substr(rel, 1, length(?1)) = ?1", params![f, t])?;
        tx.execute(
            "UPDATE OR REPLACE photos SET rel = ?2 || substr(rel, length(?1) + 1) WHERE substr(rel, 1, length(?1)) = ?1",
            params![f, t],
        )?;
        tx.commit()?;
        Ok(n)
    }

    // ---------- the photo-state registry's side (`photo_state::People`) ----------

    /// Every photo looked at for faces.
    pub fn rels(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT rel FROM photos UNION SELECT rel FROM faces")?;
        Ok(st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Photos with at least one face (what's worth re-attaching: a photo with none is just looked
    /// at again).
    pub fn face_rels(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT DISTINCT rel FROM faces")?;
        Ok(st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Faces follow their photos (`old → new`, together, so swaps work). What was stored at a new
    /// path is replaced (the moved photo's faces, names and corrections win). A moved photo there
    /// with the stored size takes the file's time now, so it isn't looked at again.
    pub fn rekey(&self, pairs: &[(String, String)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (old, new) in pairs {
            tx.execute("UPDATE faces SET rel = char(1) || ?2 WHERE rel = ?1", params![old, new])?;
            tx.execute("UPDATE photos SET rel = char(1) || ?2 WHERE rel = ?1", params![old, new])?;
        }
        for (_, new) in pairs {
            tx.execute("DELETE FROM faces WHERE rel = ?1", [new])?;
            tx.execute("DELETE FROM photos WHERE rel = ?1", [new])?;
            tx.execute("UPDATE faces SET rel = ?1 WHERE rel = char(1) || ?1", [new])?;
            tx.execute("UPDATE photos SET rel = ?1 WHERE rel = char(1) || ?1", [new])?;
            let (size, mt) = file_stamp(&self.abs(new));
            tx.execute("UPDATE photos SET mtime = ?3 WHERE rel = ?1 AND size = ?2", params![new, size, mt])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn forget(&self, rels: &[String]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for r in rels {
            tx.execute("DELETE FROM faces WHERE rel = ?1", [r])?;
            tx.execute("DELETE FROM photos WHERE rel = ?1", [r])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A photo's faces as they travel: boxes, crops, vectors and the names of named people (an
    /// unnamed group means nothing in another library). `None`: never looked at.
    pub fn export_photo(&self, rel: &str) -> Result<Option<PhotoFaces>> {
        let detector: Option<Option<String>> =
            self.conn.query_row("SELECT detector FROM photos WHERE rel = ?1", [rel], |r| r.get(0)).optional()?;
        let Some(detector) = detector else { return Ok(None) };
        let mut st = self.conn.prepare(
            "SELECT f.x, f.y, f.w, f.h, f.eye_px, f.score, f.crop, f.model, f.vec, p.name, f.pinned
             FROM faces f LEFT JOIN persons p ON p.id = f.person WHERE f.rel = ?1 ORDER BY f.id",
        )?;
        let faces = st
            .query_map([rel], |r| {
                let name: Option<String> = r.get(9)?;
                Ok(TravellingFace {
                    rect: [r.get::<_, f64>(0)? as f32, r.get::<_, f64>(1)? as f32, r.get::<_, f64>(2)? as f32, r.get::<_, f64>(3)? as f32],
                    eye_px: r.get::<_, f64>(4)? as f32,
                    score: r.get::<_, f64>(5)? as f32,
                    crop: r.get::<_, Option<Vec<u8>>>(6)?.unwrap_or_default(),
                    model: r.get(7)?,
                    vec: r.get::<_, Option<Vec<u8>>>(8)?.unwrap_or_default(),
                    pinned: name.is_some() && r.get::<_, i64>(10)? != 0,
                    person: name,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Some(PhotoFaces { detector: detector.unwrap_or_default(), faces }))
    }

    /// Take in a photo's travelling faces (now at `rel`), only when this library hasn't looked at
    /// that photo yet. A named face joins the person of that name here (made if there's none).
    pub fn import_photo(&self, rel: &str, p: &PhotoFaces) -> Result<bool> {
        let seen: Option<i64> = self.conn.query_row("SELECT 1 FROM photos WHERE rel = ?1", [rel], |r| r.get(0)).optional()?;
        if seen.is_some() {
            return Ok(false);
        }
        let (size, mt) = file_stamp(&self.abs(rel));
        let tx = self.conn.unchecked_transaction()?;
        for f in &p.faces {
            let person = match f.person.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                None => None,
                Some(name) => {
                    let found: Option<i64> = tx
                        .query_row("SELECT id FROM persons WHERE name = ?1 COLLATE NOCASE ORDER BY id LIMIT 1", [name], |r| r.get(0))
                        .optional()?;
                    Some(match found {
                        Some(id) => id,
                        None => {
                            tx.execute("INSERT INTO persons (name) VALUES (?1)", [name])?;
                            tx.last_insert_rowid()
                        }
                    })
                }
            };
            let vec = (!f.vec.is_empty() && unblob(&f.vec).is_some()).then_some(&f.vec);
            tx.execute(
                "INSERT INTO faces (rel, x, y, w, h, eye_px, score, crop, model, vec, person, pinned) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    rel,
                    f.rect[0] as f64,
                    f.rect[1] as f64,
                    f.rect[2] as f64,
                    f.rect[3] as f64,
                    f.eye_px as f64,
                    f.score as f64,
                    f.crop,
                    f.model,
                    vec,
                    person,
                    (person.is_some() && f.pinned) as i64
                ],
            )?;
        }
        tx.execute("INSERT INTO photos (rel, size, mtime, detector) VALUES (?1, ?2, ?3, ?4)", params![rel, size, mt, p.detector])?;
        tx.commit()?;
        Ok(true)
    }

    /// Photos (library-relative) each person is in.
    pub fn photos_of(&self, person: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT DISTINCT rel FROM faces WHERE person = ?1 ORDER BY rel")?;
        Ok(st.query_map([person], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn counts(&self) -> Result<HashMap<i64, usize>> {
        let mut st = self.conn.prepare("SELECT person, count(DISTINCT rel) FROM faces WHERE person IS NOT NULL GROUP BY person")?;
        Ok(st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as usize)))?.collect::<rusqlite::Result<_>>()?)
    }
}

/// `library` + a stored relative path, with this system's separators (so it equals the paths
/// the library browser lists: `C:\\Photos\\2026\\…` on Windows).
pub fn abs(library: &Path, rel: &str) -> PathBuf {
    rel.split('/').filter(|c| !c.is_empty()).fold(library.to_path_buf(), |p, c| p.join(c))
}

/// Delete every face, vector, crop, person and name of this library: the whole database file
/// (and its journal), then nothing about faces is left on disk.
pub fn forget_all(library: &Path) -> Result<()> {
    let db = Store::path(library);
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let p = PathBuf::from(format!("{}{suffix}", db.display()));
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// A made-up photo file for tests.
#[cfg(test)]
pub(crate) fn tests_photo(d: &Path, rel: &str) -> PathBuf {
    let p = d.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, rel.as_bytes()).unwrap();
    p
}

#[cfg(test)]
mod tests {
    use super::tests_photo as photo;
    use super::*;

    fn face(x: f32, v: f32) -> NewFace {
        NewFace { rect: [x, 0.1, 0.2, 0.3], eye_px: 40.0, score: 0.9, crop: vec![1, 2, 3], vec: vec![v, 1.0 - v] }
    }

    #[test]
    fn corrections_survive_a_changed_photo_and_forget_all_leaves_nothing() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let p = photo(d.path(), "2026-01-01/a.jpg");
        assert!(!s.done(&p));
        let ids = s.put_photo(&p, "vision", "m1", vec![face(0.1, 0.2), face(0.6, 0.9)]).unwrap();
        assert!(s.done(&p));
        let maria = s.new_person().unwrap();
        s.set_persons(&[(ids[0], Some(maria))]).unwrap();
        s.rename(maria, Some("  Maria ")).unwrap();
        s.not_person(maria, &[ids[1]]).unwrap();
        // The photo changes (edited in place): it's looked at again; the face in the same place
        // keeps Maria, the other keeps its "not Maria".
        std::fs::write(&p, b"changed and longer").unwrap();
        assert!(!s.done(&p));
        let new = s.put_photo(&p, "vision", "m1", vec![face(0.11, 0.2), face(0.61, 0.9)]).unwrap();
        let f0 = s.face(new[0]).unwrap().unwrap();
        assert_eq!((f0.person, f0.pinned), (Some(maria), true));
        assert_eq!(s.rejections().unwrap()[&new[1]], vec![maria]);
        assert_eq!(s.faces().unwrap().len(), 2);
        assert_eq!(s.person(maria).unwrap().unwrap().name.as_deref(), Some("Maria"));
        assert_eq!(s.photos_of(maria).unwrap(), vec!["2026-01-01/a.jpg".to_string()]);
        // Folder renamed: faces follow.
        s.rename_prefix("2026-01-01", "2026-01-01 Beach").unwrap();
        assert_eq!(s.photos_of(maria).unwrap(), vec!["2026-01-01 Beach/a.jpg".to_string()]);
        drop(s);
        forget_all(d.path()).unwrap();
        assert!(!Store::path(d.path()).exists());
        assert!(
            std::fs::read_dir(d.path().join(".shotseer"))
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().starts_with("people"))
        );
        assert!(p.exists(), "photos are never touched");
        let s = Store::open(d.path()).unwrap();
        assert!(s.faces().unwrap().is_empty() && s.persons().unwrap().is_empty());
    }

    #[test]
    fn merge_split_and_forget() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let p = photo(d.path(), "day/a.jpg");
        let ids = s.put_photo(&p, "vision", "m1", vec![face(0.0, 0.1), face(0.3, 0.2), face(0.6, 0.3)]).unwrap();
        let (a, b) = (s.new_person().unwrap(), s.new_person().unwrap());
        s.set_persons(&[(ids[0], Some(a)), (ids[1], Some(b)), (ids[2], Some(b))]).unwrap();
        s.rename(b, Some("Juan")).unwrap();
        s.merge(a, &[b]).unwrap();
        assert!(s.person(b).unwrap().is_none());
        assert_eq!(s.person(a).unwrap().unwrap().name.as_deref(), Some("Juan"), "a name moves to an unnamed target");
        assert!(s.faces().unwrap().iter().all(|f| f.person == Some(a) && f.pinned));
        let c = s.split(&[ids[2]]).unwrap();
        assert_eq!(s.face(ids[2]).unwrap().unwrap().person, Some(c));
        assert_eq!(s.rejections().unwrap()[&ids[2]], vec![a]);
        assert_eq!(s.counts().unwrap()[&a], 1);
        assert_eq!(s.forget_person(c).unwrap(), 1);
        assert!(s.face(ids[2]).unwrap().is_none() && s.person(c).unwrap().is_none());
        assert!(s.done(&p), "a forgotten face isn't found again");
        s.set_cover(a, ids[0]).unwrap();
        assert_eq!(s.person(a).unwrap().unwrap().cover, Some(ids[0]));
        s.set_cover(a, ids[2]).unwrap(); // not one of a's faces: ignored
        assert_eq!(s.person(a).unwrap().unwrap().cover, Some(ids[0]));
    }

    #[test]
    fn prune_forgets_deleted_photos_only_while_the_library_is_there() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let p = photo(d.path(), "day/a.jpg");
        let q = photo(d.path(), "day/b.jpg");
        s.put_photo(&p, "v", "m", vec![face(0.1, 0.5)]).unwrap();
        s.put_photo(&q, "v", "m", vec![face(0.1, 0.5)]).unwrap();
        std::fs::remove_file(&q).unwrap();
        assert_eq!(s.prune().unwrap(), 1);
        assert_eq!(s.faces().unwrap().len(), 1);
    }
}
