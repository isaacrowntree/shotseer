//! Which destination photo each local photo became (contract v1.2: replacing). Jobs keep a
//! `remote_id` per photo, but a finished job is forgotten; this keeps the answer after it:
//! `publish-records.json` beside the settings (beside `publish-jobs/`), one record per
//! (server, gallery, photo path) with the remote id and the idempotency key it went with.
//! Written after every batch for every photo that's in the gallery (sent, already there or
//! replaced), and by `publish nexxara match` for photos matched by file name. Never in the
//! library's `.siftshot` (it describes a website, not the photo), so it isn't a per-photo store:
//! a photo moved since is found again by its file name.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "publish-records.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Record {
    pub server: String,
    /// The gallery (Nexxara edition id).
    pub edition: String,
    /// The local photo (absolute path).
    pub photo: String,
    /// The destination's id for it.
    pub remote_id: String,
    /// The key it went with (`blake3:<hex>`): equal to the photo's key now means unchanged.
    pub content_hash: String,
    /// The name it went as ("DSC01019.jpg").
    pub file_name: String,
    /// Unix seconds.
    pub at: f64,
}

impl Record {
    pub fn new(server: &str, edition: &str, photo: &str, remote_id: &str, content_hash: &str, file_name: &str) -> Record {
        Record {
            server: server.trim_end_matches('/').to_string(),
            edition: edition.into(),
            photo: photo.into(),
            remote_id: remote_id.into(),
            content_hash: content_hash.into(),
            file_name: file_name.into(),
            at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0),
        }
    }
    fn same_slot(&self, o: &Record) -> bool {
        self.server == o.server && self.edition == o.edition && self.photo == o.photo
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    records: Vec<Record>,
}

/// `publish-records.json` beside a jobs folder (`<settings dir>/publish-jobs`).
pub fn path_beside(jobs: &Path) -> PathBuf {
    jobs.with_file_name(FILE)
}

/// The records file for the jobs folder Siftshot uses.
pub fn default_path() -> PathBuf {
    path_beside(&super::jobs_dir())
}

/// Every record (none when the file is missing or unreadable).
pub fn load(path: &Path) -> Vec<Record> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<File>(&b).ok()).map(|f| f.records).unwrap_or_default()
}

/// The records of one gallery on one server.
pub fn for_edition(path: &Path, server: &str, edition: &str) -> Vec<Record> {
    let server = server.trim_end_matches('/');
    load(path).into_iter().filter(|r| r.server == server && r.edition == edition).collect()
}

/// Add or update these records (one per server + gallery + photo), written atomically.
pub fn remember(path: &Path, new: Vec<Record>) -> Result<()> {
    if new.is_empty() {
        return Ok(());
    }
    let mut all = load(path);
    for r in new {
        match all.iter_mut().find(|o| o.same_slot(&r)) {
            Some(o) => *o = r,
            None => all.push(r),
        }
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    crate::records::write_atomic(path, &serde_json::to_vec_pretty(&File { version: 1, records: all })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_record_per_photo_and_gallery_updated_in_place() {
        let d = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let p = path_beside(&d.path().join("publish-jobs"));
        assert!(load(&p).is_empty());
        remember(&p, vec![Record::new("http://x/", "e1", "/a.ARW", "ph-1", "blake3:aa", "a.jpg")]).unwrap_or_else(|e| panic!("{e}"));
        remember(
            &p,
            vec![
                Record::new("http://x", "e1", "/a.ARW", "ph-1", "blake3:bb", "a.jpg"),
                Record::new("http://x", "e2", "/a.ARW", "ph-9", "blake3:bb", "a.jpg"),
            ],
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let e1 = for_edition(&p, "http://x/", "e1");
        assert_eq!(e1.len(), 1);
        assert_eq!(e1[0].content_hash, "blake3:bb");
        assert_eq!(for_edition(&p, "http://x", "e2")[0].remote_id, "ph-9");
        assert_eq!(load(&p).len(), 2);
    }
}
