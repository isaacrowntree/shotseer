//! Local AI and your picks (`index`, `picks`).

use crate::*;

pub fn index(library: PathBuf, exports: Option<PathBuf>, limit: Option<usize>, tag: Vec<PathBuf>) -> Result<()> {
    use siftshot::ml;
    if !ml::available() {
        bail!("local AI models are not installed in {}", ml::models_dir().display());
    }
    let t = std::time::Instant::now();
    let (n, backend) = ml::index_library(&library, limit, |d, total| {
        if d % 256 < 16 || d == total {
            print!("\r  embedded {d}/{total}   ");
            std::io::stdout().flush().ok();
        }
    })?;
    let secs = t.elapsed().as_secs_f32();
    println!("\nEmbedded {n} shots on {} in {:.0}s ({:.1}/s)", backend.name, secs, n as f32 / secs.max(0.001));
    // [stream V: taste retrain] Without --exports: retrain from the export record and flags when they changed.
    if exports.is_none() {
        match ml::retrain_if_stale(&library)? {
            Some(m) => println!(
                "Taste model retrained: {} shots, {} picks; you keep about {:.0}% of a day.",
                m.trained_on,
                m.picks,
                100.0 * m.keep_share.unwrap_or(ml::DEFAULT_KEEP_SHARE)
            ),
            None => println!("Taste model up to date (or not enough picks yet)."),
        }
    }
    if let Some(ex) = exports {
        let idx = siftshot::picks::index_originals(&library);
        let picked: std::collections::HashSet<PathBuf> =
            siftshot::picks::match_exports(&ex, &idx).into_iter().filter_map(|p| p.original).collect();
        let (m, prec, base) = ml::train_taste(&library, &picked)?;
        println!(
            "Taste model: {} shots, {} picks. Held-out days: {:.0}% of its top suggestions were your picks (random {:.0}%).",
            m.trained_on,
            m.picks,
            100.0 * prec,
            100.0 * base
        );
    }
    if !tag.is_empty() {
        let tagger = ml::Tagger::load()?;
        let mut emb = ml::Embedder::load()?;
        for (p, v) in tag.iter().zip(emb.embed(&tag)?) {
            let tags: Vec<String> =
                v.map(|v| tagger.describe(&v).into_iter().map(|t| format!("{} {:.1}%", t.tag, 100.0 * t.p)).collect()).unwrap_or_default();
            println!("  {}: {}", p.display(), tags.join(", "));
        }
    }
    Ok(())
}

pub fn picks(library: PathBuf, exports: PathBuf, json: Option<PathBuf>) -> Result<()> {
    let t = std::time::Instant::now();
    let idx = siftshot::picks::index_originals(&library);
    println!("Indexed {} originals in {:.0}s", idx.values().map(Vec::len).sum::<usize>(), t.elapsed().as_secs_f32());
    let picks = siftshot::picks::match_exports(&exports, &idx);
    let matched = picks.iter().filter(|p| p.original.is_some()).count();
    println!("{} exports, {} traced to an original ({:.0}%)", picks.len(), matched, 100.0 * matched as f32 / picks.len().max(1) as f32);
    let mut per: std::collections::BTreeMap<String, (usize, usize, std::collections::BTreeSet<String>)> = Default::default();
    for p in &picks {
        let e = per.entry(p.shoot.clone()).or_default();
        e.0 += 1;
        if let Some(o) = &p.original {
            e.1 += 1;
            if let Some(d) = o.parent().and_then(|d| d.file_name()) {
                e.2.insert(d.to_string_lossy().into_owned());
            }
        }
    }
    for (shoot, (n, m, days)) in &per {
        let d: Vec<_> = days.iter().take(4).cloned().collect();
        println!(
            "  {shoot:50} {m:>4}/{n:<4} {}{}",
            d.join(", "),
            if days.len() > 4 { format!(" +{}", days.len() - 4) } else { String::new() }
        );
    }
    if let Some(j) = json {
        std::fs::write(&j, serde_json::to_string_pretty(&picks).unwrap_or_default())?;
    }
    siftshot::picks::save_record(&library, &picks)?;
    println!("Saved the export record to {}", siftshot::picks::record_path(&library).display());
    Ok(())
}
