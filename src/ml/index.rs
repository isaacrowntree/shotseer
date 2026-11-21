//! Indexing a library (in the background, resumable) and training the taste model.

use super::*;

// ---------- library indexing + taste training ----------

/// One analysable file per shot (RAW preferred), newest day folders first.
pub fn library_shots(library: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(library)
        .min_depth(1)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_dir())
        .map(|e| e.into_path())
        .collect();
    dirs.sort();
    dirs.reverse();
    let mut out = vec![];
    for d in dirs {
        let mut by_stem: std::collections::BTreeMap<String, PathBuf> = Default::default();
        for f in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()) {
            let k = crate::media::classify(&f);
            if !matches!(k, Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg)) {
                continue;
            }
            let stem = f.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            let raw = k == Some(crate::media::Kind::Raw);
            match by_stem.get(&stem) {
                Some(prev) if crate::media::classify(prev) == Some(crate::media::Kind::Raw) || !raw => {}
                _ => {
                    by_stem.insert(stem, f);
                }
            }
        }
        out.extend(by_stem.into_values());
    }
    out
}

/// Embed whatever isn't cached yet. `progress(done, total)` is called per batch.
pub fn index_library(library: &Path, limit: Option<usize>, mut progress: impl FnMut(usize, usize)) -> Result<(usize, Backend)> {
    // One indexer per library at a time (the app and the CLI may both try).
    let lock = library.join(crate::library::STATE_DIR).join("index.lock");
    let _guard = match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
        Ok(_) => LockGuard(lock),
        Err(_) if lock.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default().as_secs() > 6 * 3600) => {
            let _ = std::fs::remove_file(&lock); // stale lock from a crash
            std::fs::File::create(&lock)?;
            LockGuard(lock)
        }
        Err(_) => bail!("another siftshot is already indexing this library"),
    };
    let store = Store::open(library)?;
    let mut todo: Vec<PathBuf> = library_shots(library).into_iter().filter(|p| store.get(p).is_none()).collect();
    if let Some(l) = limit {
        todo.truncate(l);
    }
    let mut emb = Embedder::load()?;
    let backend = emb.backend.clone();
    let mut done = 0;
    // Decode the next batch on the CPU while the GPU runs this one.
    const BATCH: usize = 16;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Batch>(2);
    let paths = todo.clone();
    let producer = std::thread::spawn(move || {
        for chunk in paths.chunks(BATCH) {
            if tx.send(prepare(chunk)).is_err() {
                break;
            }
        }
    });
    for (chunk, batch) in todo.chunks(BATCH).zip(rx.iter()) {
        let vecs = emb.infer(batch)?;
        store.conn.execute_batch("BEGIN")?;
        for (p, v) in chunk.iter().zip(vecs) {
            if let Some(v) = v {
                store.put(p, &v)?;
            }
        }
        store.conn.execute_batch("COMMIT")?;
        done += chunk.len();
        progress(done, todo.len());
    }
    drop(rx);
    let _ = producer.join();
    Ok((done, backend))
}

/// Train the taste model from your picks: exported originals and P flags are positives,
/// X flags and unpicked shots from the same days are negatives. Returns (model, held-out top-k precision, random).
pub fn train_taste(library: &Path, picked: &std::collections::HashSet<PathBuf>) -> Result<(Taste, f32, f32)> {
    let store = Store::open(library)?;
    let flags = crate::library::load_flags(library);
    let flag_of = |p: &Path| flags.get(&p.strip_prefix(library).ok()?.to_string_lossy().replace('\\', "/")).cloned();
    let shots = library_shots(library);
    let mut by_day: std::collections::BTreeMap<PathBuf, Vec<(PathBuf, bool)>> = Default::default();
    for p in shots {
        let f = flag_of(&p);
        let is_pick = f.as_deref() == Some("pick") || (f.as_deref() != Some("reject") && picked.contains(&p));
        by_day.entry(p.parent().unwrap().to_path_buf()).or_default().push((p, is_pick));
    }
    // Only days you actually culled teach anything.
    let days: Vec<_> = by_day.into_iter().filter(|(_, v)| v.iter().any(|x| x.1) && !v.iter().all(|x| x.1)).collect();
    let mut x = vec![];
    let mut y = vec![];
    let mut day_of = vec![];
    let mut skipped_siblings = 0usize;
    for (di, (_, v)) in days.iter().enumerate() {
        // Embeddings + shot times for the day.
        let rows: Vec<(Vec<f32>, bool, i64)> = v
            .iter()
            .filter_map(|(p, pk)| {
                let e = store.get(p)?;
                let m = crate::media::read_meta(p);
                let t = m
                    .as_ref()
                    .and_then(|m| m.taken)
                    .map(|t| t.and_utc().timestamp_millis() + m.as_ref().and_then(|m| m.subsec_ms).unwrap_or(0) as i64)
                    .unwrap_or(0);
                Some((e, *pk, t))
            })
            .collect();
        let picks: Vec<&(Vec<f32>, bool, i64)> = rows.iter().filter(|r| r.1).collect();
        for r in &rows {
            if !r.1 {
                // Choosing one frame of a moment doesn't mean its near-identical siblings were bad:
                // only frames from moments you skipped count as "not chosen".
                let sibling = picks.iter().any(|p| (p.2 - r.2).abs() <= 3000 || cosine(&p.0, &r.0) >= 0.92);
                if sibling {
                    skipped_siblings += 1;
                    continue;
                }
            }
            x.push(r.0.clone());
            y.push(r.1);
            day_of.push(di);
        }
    }
    let _ = skipped_siblings;
    if y.iter().filter(|v| **v).count() < 20 {
        bail!("need at least 20 picks with embeddings to learn your taste (have {})", y.iter().filter(|v| **v).count());
    }
    // Hold out every 5th day to report honest quality.
    let test: Vec<bool> = day_of.iter().map(|d| d % 5 == 4).collect();
    let (xt, yt): (Vec<_>, Vec<_>) = x.iter().zip(&y).zip(&test).filter(|(_, t)| !**t).map(|((a, b), _)| (a.clone(), *b)).unzip();
    let m = Taste::train(&xt, &yt);
    let (mut hit, mut tot, mut base) = (0f32, 0f32, 0f32);
    for d in (0..days.len()).filter(|d| d % 5 == 4) {
        let idx: Vec<usize> = (0..x.len()).filter(|&i| day_of[i] == d).collect();
        let k = idx.iter().filter(|&&i| y[i]).count();
        if k == 0 || k == idx.len() {
            continue;
        }
        let mut ranked = idx.clone();
        ranked.sort_by(|&a, &b| m.score(&x[b]).partial_cmp(&m.score(&x[a])).unwrap());
        hit += ranked[..k].iter().filter(|&&i| y[i]).count() as f32;
        tot += k as f32;
        base += k as f32 * k as f32 / idx.len() as f32;
    }
    let full = Taste::train(&x, &y);
    full.save(library)?;
    Ok((full, if tot > 0.0 { hit / tot } else { 0.0 }, if tot > 0.0 { base / tot } else { 0.0 }))
}

struct LockGuard(PathBuf);
impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
