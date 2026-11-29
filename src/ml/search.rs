//! Searching a library's embeddings without loading them (T14: < 200 ms at 50k, no memory spike).
//!
//! The SQLite store stays the source of truth. Next to it, `.siftshot/vectors.f16` is a flat copy
//! of every usable vector in half precision (1.5 KB a shot, 75 MB at 50k), rebuilt whenever the
//! store's generation (bumped by triggers on every write) moves on. A query streams that file in
//! fixed 1 MB chunks through a top-k heap: memory per query is the chunk plus k hits, whatever the
//! library's size. Where the file can't be written (a read-only drive), the same scan runs straight
//! over the store's rows.

use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};

const MAGIC: &[u8; 8] = b"SSVEC1\0\0";
const FILE: &str = "vectors.f16";
/// Bytes per streamed chunk (a whole number of rows).
const CHUNK_ROWS: usize = 680; // 680 × 1536 B ≈ 1 MB

/// One search result: the file (library-relative, `/` separators) and its score (cosine).
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub rel: String,
    pub score: f32,
}

/// The best `k` (score, row) pairs seen, kept in a min-heap.
struct TopK {
    k: usize,
    heap: BinaryHeap<Reverse<(Score, usize)>>,
}

#[derive(Clone, Copy, PartialEq)]
struct Score(f32);
impl Eq for Score {}
impl PartialOrd for Score {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Score {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

impl TopK {
    fn new(k: usize) -> TopK {
        TopK { k, heap: BinaryHeap::with_capacity(k + 1) }
    }
    #[inline]
    fn floor(&self) -> f32 {
        if self.heap.len() < self.k { f32::NEG_INFINITY } else { self.heap.peek().map_or(f32::NEG_INFINITY, |r| r.0.0.0) }
    }
    #[inline]
    fn push(&mut self, s: f32, row: usize) {
        if self.k == 0 || s <= self.floor() {
            return;
        }
        self.heap.push(Reverse((Score(s), row)));
        if self.heap.len() > self.k {
            self.heap.pop();
        }
    }
    /// Best first (ties: earlier row first).
    fn into_sorted(self) -> Vec<(f32, usize)> {
        let mut v: Vec<(f32, usize)> = self.heap.into_iter().map(|Reverse((s, r))| (s.0, r)).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        v
    }
}

/// What a search is for.
#[derive(Debug, Clone)]
pub struct Query {
    /// A shot scores its best cosine against any of these (unit vectors, [`DIM`] long).
    pub vectors: Vec<Vec<f32>>,
    /// At most this many hits.
    pub k: usize,
    /// Only shots scoring at least this.
    pub min: f32,
    /// Leave this file out (find similar: the photo itself).
    pub exclude: Option<String>,
}

#[inline]
pub(super) fn dot(a: &[f32], b: &[f32]) -> f32 {
    // Eight lanes: the compiler vectorises this on every target.
    let mut acc = [0f32; 8];
    let (ca, ra) = a.as_chunks::<8>();
    let (cb, rb) = b.as_chunks::<8>();
    for (x, y) in ca.iter().zip(cb) {
        for l in 0..8 {
            acc[l] += x[l] * y[l];
        }
    }
    let mut s: f32 = acc.iter().sum();
    for (x, y) in ra.iter().zip(rb) {
        s += x * y;
    }
    s
}

fn score(q: &Query, v: &[f32]) -> f32 {
    q.vectors.iter().map(|w| dot(w, v)).fold(f32::NEG_INFINITY, f32::max)
}

/// The header of `vectors.f16`.
struct Header {
    stamp: String,
    n: usize,
    /// Byte offset of the first vector.
    data: u64,
}

fn read_header(r: &mut impl Read) -> Option<Header> {
    let mut m = [0u8; 8];
    r.read_exact(&mut m).ok()?;
    if &m != MAGIC {
        return None;
    }
    let mut b8 = [0u8; 8];
    r.read_exact(&mut b8).ok()?;
    let n = u64::from_le_bytes(b8) as usize;
    let mut b4 = [0u8; 4];
    r.read_exact(&mut b4).ok()?;
    if u32::from_le_bytes(b4) as usize != DIM {
        return None;
    }
    r.read_exact(&mut b4).ok()?;
    let len = u32::from_le_bytes(b4) as usize;
    if len > 4096 {
        return None;
    }
    let mut s = vec![0u8; len];
    r.read_exact(&mut s).ok()?;
    let data = (8 + 8 + 4 + 4 + len) as u64;
    Some(Header { stamp: String::from_utf8(s).ok()?, n, data })
}

impl Store {
    /// What the stored vectors are as of now: this database's id, its write generation and the model.
    /// Any write (put, prune, rename) changes it.
    pub fn stamp(&self) -> String {
        let q = |k: &str| self.conn.query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get::<_, String>(0)).unwrap_or_default();
        format!("{}:{}:{EMBED_VERSION}", q("id"), q("gen"))
    }

    fn index_path(&self) -> PathBuf {
        self.root().join(crate::library::STATE_DIR).join(FILE)
    }

    /// Write `vectors.f16` from the store's rows (streamed: memory stays flat while it builds).
    /// Returns the number of vectors.
    pub fn build_index(&self) -> Result<usize> {
        let path = self.index_path();
        let tmp = path.with_extension(format!("f16.{}-{:?}.tmp", std::process::id(), std::thread::current().id()));
        let r = (|| -> Result<usize> {
            let stamp = self.stamp();
            let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp)?);
            w.write_all(MAGIC)?;
            w.write_all(&0u64.to_le_bytes())?; // n, filled in at the end
            w.write_all(&(DIM as u32).to_le_bytes())?;
            w.write_all(&(stamp.len() as u32).to_le_bytes())?;
            w.write_all(stamp.as_bytes())?;
            let mut rels: Vec<u8> = Vec::new();
            let mut n = 0u64;
            let mut st = self.conn.prepare("SELECT rel, vec FROM embeddings WHERE model = ?1 AND length(vec) = ?2 ORDER BY rel")?;
            let mut rows = st.query(rusqlite::params![EMBED_VERSION, (DIM * 4) as i64])?;
            let mut half = vec![half::f16::ZERO; DIM];
            let mut f = vec![0f32; DIM];
            while let Some(row) = rows.next()? {
                let rel: String = row.get(0)?;
                let blob = row.get_ref(1)?.as_blob()?;
                for (o, c) in f.iter_mut().zip(blob.as_chunks::<4>().0) {
                    *o = f32::from_le_bytes(*c);
                }
                if !f.iter().all(|x| x.is_finite()) {
                    continue;
                }
                half::slice::HalfFloatSliceExt::convert_from_f32_slice(&mut half[..], &f);
                for h in &half {
                    w.write_all(&h.to_le_bytes())?;
                }
                rels.extend_from_slice(rel.as_bytes());
                rels.push(b'\n');
                n += 1;
            }
            w.write_all(&rels)?;
            let mut file = w.into_inner().map_err(|e| e.into_error())?;
            file.seek(SeekFrom::Start(8))?;
            file.write_all(&n.to_le_bytes())?;
            file.sync_all()?;
            drop(file);
            // The stamp may have moved while building: the file then carries the older stamp and is rebuilt next time.
            std::fs::rename(&tmp, &path)?;
            Ok(n as usize)
        })();
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r
    }

    /// Search every stored vector: best `q.k` shots by score. Uses `vectors.f16`, built or rebuilt
    /// first when it's missing or stale; scans the rows directly when it can't be written.
    pub fn search(&self, q: &Query) -> Result<Vec<Hit>> {
        let stamp = self.stamp();
        let fresh = |p: &Path| std::fs::File::open(p).ok().and_then(|mut f| read_header(&mut f)).is_some_and(|h| h.stamp == stamp);
        if !fresh(&self.index_path()) && self.build_index().is_err() {
            return self.search_rows(q);
        }
        match search_file(&self.index_path(), q) {
            Some(h) => Ok(h),
            None => self.search_rows(q),
        }
    }

    /// The same search straight over the database rows (no index file).
    pub fn search_rows(&self, q: &Query) -> Result<Vec<Hit>> {
        let mut top = TopK::new(q.k);
        let mut rels: Vec<String> = Vec::new();
        let mut st = self.conn.prepare("SELECT rel, vec FROM embeddings WHERE model = ?1 AND length(vec) = ?2 ORDER BY rel")?;
        let mut rows = st.query(rusqlite::params![EMBED_VERSION, (DIM * 4) as i64])?;
        let mut f = vec![0f32; DIM];
        let mut kept: std::collections::HashMap<usize, String> = Default::default();
        let mut i = 0usize;
        while let Some(row) = rows.next()? {
            let blob = row.get_ref(1)?.as_blob()?;
            for (o, c) in f.iter_mut().zip(blob.as_chunks::<4>().0) {
                *o = f32::from_le_bytes(*c);
            }
            if f.iter().all(|x| x.is_finite()) {
                let rel = row.get_ref(0)?.as_str()?;
                if q.exclude.as_deref() != Some(rel) {
                    let s = score(q, &f);
                    if s >= q.min && s > top.floor() {
                        top.push(s, i);
                        kept.insert(i, rel.to_string());
                        if kept.len() > 4 * q.k.max(64) {
                            let live: std::collections::HashSet<usize> = top.heap.iter().map(|r| r.0.1).collect();
                            kept.retain(|k, _| live.contains(k));
                        }
                    }
                }
            }
            i += 1;
        }
        rels.clear();
        Ok(top.into_sorted().into_iter().filter_map(|(s, r)| Some(Hit { rel: kept.remove(&r)?, score: s })).collect())
    }
}

/// Stream `vectors.f16` through the heap. None if the file is unreadable or damaged.
fn search_file(path: &Path, q: &Query) -> Option<Vec<Hit>> {
    let mut f = BufReader::with_capacity(64 << 10, std::fs::File::open(path).ok()?);
    let h = read_header(&mut f)?;
    let row_bytes = DIM * 2;
    let mut top = TopK::new(q.k);
    let mut buf = vec![0u8; CHUNK_ROWS * row_bytes];
    let mut halfs = vec![half::f16::ZERO; DIM];
    let mut v = vec![0f32; DIM];
    let mut row = 0usize;
    // Exclusion needs the row's name; it's found after the scan, so take one more and drop it then.
    let want = if q.exclude.is_some() { q.k + 1 } else { q.k };
    top.k = want;
    while row < h.n {
        let rows = CHUNK_ROWS.min(h.n - row);
        let b = &mut buf[..rows * row_bytes];
        f.read_exact(b).ok()?;
        for r in 0..rows {
            let raw = &b[r * row_bytes..(r + 1) * row_bytes];
            for (o, c) in halfs.iter_mut().zip(raw.as_chunks::<2>().0) {
                *o = half::f16::from_le_bytes(*c);
            }
            half::slice::HalfFloatSliceExt::convert_to_f32_slice(&halfs[..], &mut v);
            let s = score(q, &v);
            if s >= q.min {
                top.push(s, row + r);
            }
        }
        row += rows;
    }
    // The names follow the vectors, one per line.
    f.seek(SeekFrom::Start(h.data + (h.n * row_bytes) as u64)).ok()?;
    let best = top.into_sorted();
    let mut wanted: std::collections::HashMap<usize, f32> = best.iter().map(|&(s, r)| (r, s)).collect();
    let mut found: std::collections::HashMap<usize, String> = Default::default();
    let mut line = Vec::new();
    use std::io::BufRead;
    for i in 0..h.n {
        line.clear();
        if f.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        if wanted.remove(&i).is_some() {
            found.insert(i, String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
            if wanted.is_empty() {
                break;
            }
        }
    }
    let mut out: Vec<Hit> = best
        .into_iter()
        .filter_map(|(s, r)| Some(Hit { rel: found.remove(&r)?, score: s }))
        .filter(|hit| q.exclude.as_deref() != Some(hit.rel.as_str()))
        .collect();
    out.truncate(q.k);
    Some(out)
}

/// SigLIP's probability that a text matches an image, from their cosine.
pub fn match_p(cos: f32) -> f32 {
    let (scale, bias) = logit_params();
    1.0 / (1.0 + (-(scale * cos + bias)).exp())
}

/// The cosine at which [`match_p`] reaches `p`.
pub fn cos_for_p(p: f32) -> f32 {
    let (scale, bias) = logit_params();
    ((p / (1.0 - p)).ln() - bias) / scale
}

/// Search the library for shots that match a free-text phrase's embedding: best first, at most
/// `k`, each at least a 0.1% SigLIP match.
pub fn search_text(store: &Store, text: &[f32], k: usize) -> Result<Vec<Hit>> {
    store.search(&Query { vectors: vec![text.to_vec()], k, min: cos_for_p(0.001), exclude: None })
}

/// Shots that look like `rel` (its own stored vector), most similar first.
pub fn similar(store: &Store, rel: &str, k: usize) -> Result<Vec<Hit>> {
    let p = store.root().join(rel);
    let v = store.vector(rel).or_else(|| store.get(&p)).with_context(|| format!("{rel} hasn't been analysed yet"))?;
    store.search(&Query { vectors: vec![v], k, min: 0.5, exclude: Some(rel.to_string()) })
}

/// Shots carrying a shown tag (the tag search without a text encoder): the shots with the highest
/// probability for the tag (or any tag merged into it), kept only where it's also one of the
/// photo's own describing tags. Returns (probability, rel), best first, at most `k`.
pub fn search_tag(store: &Store, tagger: &Tagger, shown: &str, k: usize) -> Result<Vec<(f32, String)>> {
    let vectors = tagger.vectors_for(shown);
    if vectors.is_empty() {
        return Ok(vec![]);
    }
    // Candidates by the tag's own score; describe() then checks the photo's other tags (cheap for a few thousand).
    let cand = store.search(&Query { vectors, k: (k * 4).max(256), min: cos_for_p(0.004), exclude: None })?;
    let mut out = Vec::new();
    for h in cand {
        let Some(v) = store.vector(&h.rel) else { continue };
        if let Some(t) = tagger.describe(&v).into_iter().find(|t| t.tag == shown) {
            out.push((t.p, h.rel));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.truncate(k);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(seed: u64) -> Vec<f32> {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut v: Vec<f32> = (0..DIM)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (s >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect();
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter_mut().for_each(|x| *x /= n);
        v
    }

    fn lib(n: usize) -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(d.path()).unwrap();
        let paths: Vec<PathBuf> = (0..n).map(|i| d.path().join(format!("day/{i:04}.jpg"))).collect();
        s.put_batch(&paths, (0..n).map(|i| Some(unit(i as u64))).collect()).unwrap();
        (d, s)
    }

    /// The plain answer: score every vector, sort.
    fn brute(s: &Store, q: &Query) -> Vec<(String, f32)> {
        let mut all: Vec<(String, f32)> =
            s.all().into_iter().filter(|(r, _)| q.exclude.as_deref() != Some(r)).map(|(r, v)| (r, score(q, &v))).collect();
        all.retain(|(_, sc)| *sc >= q.min);
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        all.truncate(q.k);
        all
    }

    #[test]
    fn top_k_matches_a_full_sort_through_the_file_and_the_rows() {
        let (_d, s) = lib(1500); // more than one streamed chunk
        let q = Query { vectors: vec![unit(7), unit(1234)], k: 25, min: -1.0, exclude: Some("day/0007.jpg".into()) };
        let want = brute(&s, &q);
        for got in [s.search(&q).unwrap(), s.search_rows(&q).unwrap()] {
            assert_eq!(got.len(), 25);
            assert_eq!(got.iter().map(|h| h.rel.clone()).collect::<Vec<_>>(), want.iter().map(|w| w.0.clone()).collect::<Vec<_>>());
            for (h, w) in got.iter().zip(&want) {
                assert!((h.score - w.1).abs() < 2e-3, "{} vs {}", h.score, w.1); // f16 storage
            }
        }
        // The other query vector itself is the best hit.
        assert_eq!(s.search(&q).unwrap()[0].rel, "day/1234.jpg");
    }

    #[test]
    fn index_rebuilds_after_any_write_and_never_serves_stale_rows() {
        let (d, s) = lib(50);
        let q = Query { vectors: vec![unit(3)], k: 1, min: 0.9, exclude: None };
        assert_eq!(s.search(&q).unwrap()[0].rel, "day/0003.jpg");
        let stamp = s.stamp();
        // A rename (an UPDATE) must change the stamp, as must a delete.
        std::fs::create_dir_all(d.path().join("day")).unwrap();
        s.rename_prefix("day", "day 2").unwrap();
        assert_ne!(s.stamp(), stamp);
        assert_eq!(s.search(&q).unwrap()[0].rel, "day 2/0003.jpg");
        let stamp = s.stamp();
        s.conn.execute("DELETE FROM embeddings WHERE rel = 'day 2/0003.jpg'", []).unwrap();
        assert_ne!(s.stamp(), stamp);
        assert!(s.search(&q).unwrap().is_empty());
        // Another process's store (same file) sees the same stamp.
        assert_eq!(Store::open(d.path()).unwrap().stamp(), s.stamp());
    }

    #[test]
    fn a_new_database_never_reuses_an_old_index_file() {
        let (d, s) = lib(10);
        s.search(&Query { vectors: vec![unit(1)], k: 3, min: -1.0, exclude: None }).unwrap();
        drop(s);
        // The database is replaced (deleted, restored from elsewhere): same generation number, new id.
        for f in ["index.db", "index.db-wal", "index.db-shm"] {
            let _ = std::fs::remove_file(d.path().join(".siftshot").join(f));
        }
        let s = Store::open(d.path()).unwrap();
        let p = d.path().join("other/x.jpg");
        s.put_batch(&[p], vec![Some(unit(1))]).unwrap();
        let hits = s.search(&Query { vectors: vec![unit(1)], k: 3, min: -1.0, exclude: None }).unwrap();
        assert_eq!(hits.iter().map(|h| h.rel.as_str()).collect::<Vec<_>>(), ["other/x.jpg"]);
    }

    #[test]
    fn damaged_index_file_falls_back_to_the_rows() {
        let (d, s) = lib(30);
        let q = Query { vectors: vec![unit(5)], k: 2, min: -1.0, exclude: None };
        let want = s.search(&q).unwrap();
        // Truncate the vectors (a full disk, a crash while copying the library).
        let p = d.path().join(".siftshot").join(FILE);
        let len = std::fs::metadata(&p).unwrap().len();
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_len(len / 2).unwrap();
        assert_eq!(s.search(&q).unwrap().iter().map(|h| &h.rel).collect::<Vec<_>>(), want.iter().map(|h| &h.rel).collect::<Vec<_>>());
    }

    #[test]
    fn similar_leaves_the_photo_itself_out() {
        let (d, s) = lib(20);
        // A near copy of shot 4.
        let mut v = unit(4);
        v[0] += 0.05;
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter_mut().for_each(|x| *x /= n);
        s.put_batch(&[d.path().join("day/copy.jpg")], vec![Some(v)]).unwrap();
        let hits = similar(&s, "day/0004.jpg", 5).unwrap();
        assert_eq!(hits.iter().map(|h| h.rel.as_str()).collect::<Vec<_>>(), ["day/copy.jpg"]);
    }

    #[test]
    fn logit_maths_round_trips() {
        for p in [0.001f32, 0.01, 0.5] {
            assert!((match_p(cos_for_p(p)) - p).abs() < 1e-4);
        }
    }
}
