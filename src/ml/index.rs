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
    // An OS lock: released by the OS if this process dies, so a crash never blocks indexing.
    std::fs::create_dir_all(library.join(crate::library::STATE_DIR))?;
    let Some(_held) = crate::util::try_lock_file(&library.join(crate::library::STATE_DIR).join("index.lock"))? else {
        bail!("another siftshot is already indexing this library");
    };
    // Photos moved outside Siftshot keep their vectors (and everything else) before the prune.
    let _ = crate::photo_state::reattach::run(library, crate::photo_state::reattach::Mode::Apply);
    let store = Store::open(library)?;
    // A failed prune rolls back and costs nothing but stale rows; indexing goes on.
    let _ = store.prune();
    let mut todo: Vec<PathBuf> = library_shots(library).into_iter().filter(|p| !store.done(p)).collect();
    if let Some(l) = limit {
        todo.truncate(l);
    }
    if todo.is_empty() {
        // Nothing to do: don't load (or require) the model at all.
        return Ok((0, Backend { name: "none needed".into() }));
    }
    let mut emb = Embedder::load()?;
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
        // A GPU that fails mid-run (out of memory, a library that only fails to load now) falls
        // back inside infer(); emb.backend then says where the rest ran.
        let vecs = emb.infer(batch)?;
        store.put_batch(chunk, vecs)?;
        done += chunk.len();
        progress(done, todo.len());
    }
    drop(rx);
    // The decoder side ending early (it catches per-file panics, so this is a bug) must not look
    // like a finished run: the same file would stop every run there, silently.
    let decoder = producer.join();
    if decoder.is_err() || done < todo.len() {
        bail!("indexing stopped after {done} of {} shots: the photo decoder crashed", todo.len());
    }
    Ok((done, emb.backend))
}

/// Train the taste model from your picks: exported originals and P flags are positives,
/// X flags and unpicked shots from the same days are negatives. Returns (model, held-out top-k precision, random).
pub fn train_taste(library: &Path, picked: &std::collections::HashSet<PathBuf>) -> Result<(Taste, f32, f32)> {
    train_taste_with(library, picked, crate::library::load_flags(library))
}

/// [`train_taste`] with the flags to learn from (stream E: a reset profile counts only newer ones).
pub fn train_taste_with(
    library: &Path,
    picked: &std::collections::HashSet<PathBuf>,
    flags: std::collections::HashMap<String, String>,
) -> Result<(Taste, f32, f32)> {
    let store = Store::open(library)?;
    let flag_of = |p: &Path| flags.get(&p.strip_prefix(library).ok()?.to_string_lossy().replace('\\', "/")).cloned();
    let shots = library_shots(library);
    let mut by_day: std::collections::BTreeMap<PathBuf, Vec<(PathBuf, bool)>> = Default::default();
    for p in shots {
        let f = flag_of(&p);
        let is_pick = f.as_deref() == Some("pick") || (f.as_deref() != Some("reject") && picked.contains(&p));
        let Some(day) = p.parent() else { continue };
        by_day.entry(day.to_path_buf()).or_default().push((p, is_pick));
    }
    // Only days you actually culled teach anything.
    let days: Vec<_> = by_day.into_iter().filter(|(_, v)| v.iter().any(|x| x.1) && !v.iter().all(|x| x.1)).collect();
    let mut x = vec![];
    let mut y = vec![];
    let mut day_of = vec![];
    for (di, (_, v)) in days.iter().enumerate() {
        // Embeddings + shot times for the day.
        let rows: Vec<DayShot> = v
            .iter()
            .filter_map(|(p, pk)| {
                let e = store.get(p)?;
                let m = crate::media::read_meta(p);
                let t = m
                    .as_ref()
                    .and_then(|m| m.taken)
                    .map(|t| t.and_utc().timestamp_millis() + m.as_ref().and_then(|m| m.subsec_ms).unwrap_or(0) as i64);
                Some((e, *pk, t))
            })
            .collect();
        for i in teaching_shots(&rows) {
            x.push(rows[i].0.clone());
            y.push(rows[i].1);
            day_of.push(di);
        }
    }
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
        ranked.sort_by(|&a, &b| m.score(&x[b]).total_cmp(&m.score(&x[a])));
        hit += ranked[..k].iter().filter(|&&i| y[i]).count() as f32;
        tot += k as f32;
        base += k as f32 * k as f32 / idx.len() as f32;
    }
    let full = Taste::train(&x, &y);
    full.save(library)?;
    Ok((full, if tot > 0.0 { hit / tot } else { 0.0 }, if tot > 0.0 { base / tot } else { 0.0 }))
}
